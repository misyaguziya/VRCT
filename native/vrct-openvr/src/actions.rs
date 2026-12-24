//! VRCT's controller actions and their default bindings, given to SteamVR as each connection is made:
//! SetActionManifestPath "must be made before the first call to UpdateActionState or
//! IVRSystem::PollNextEvent" (openvr.h), and events are read for as long as it is open, whoever made it.
//! The overlay reads the hands through them (vrct_overlay::input).
use super::{Error, Input};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;

/// The hands read, and held from the game (vrct_overlay::input)
pub const MAIN: &str = "/actions/main";
pub const HOLD: &str = "/actions/hold";

/// Each controller's inputs: (type, stick and its mode, grip mode, [the upper / lower face button]
/// of the left and right hand). The upper one is the application menu (the shortcut's).
struct Controller {
    kind: &'static str,
    stick: (&'static str, &'static str),
    grip_mode: &'static str,
    /// [left, right]: (upper, lower) face button, lower None when there is none
    buttons: [(&'static str, Option<&'static str>); 2],
}

const CONTROLLERS: [Controller; 6] = [
    Controller { kind: "oculus_touch", stick: ("joystick", "joystick"), grip_mode: "trigger", buttons: [("y", Some("x")), ("b", Some("a"))] },
    Controller { kind: "knuckles", stick: ("thumbstick", "joystick"), grip_mode: "grab", buttons: [("b", Some("a")), ("b", Some("a"))] },
    Controller { kind: "vive_controller", stick: ("trackpad", "trackpad"), grip_mode: "button",
                 buttons: [("application_menu", None), ("application_menu", None)] },
    Controller { kind: "holographic_controller", stick: ("joystick", "joystick"), grip_mode: "button", buttons: [("menu", None), ("menu", None)] },
    Controller { kind: "hpmotioncontroller", stick: ("joystick", "joystick"), grip_mode: "trigger", buttons: [("y", Some("x")), ("b", Some("a"))] },
    Controller { kind: "vive_cosmos_controller", stick: ("joystick", "joystick"), grip_mode: "button", buttons: [("y", Some("x")), ("b", Some("a"))] },
];

fn manifest() -> Value {
    let action = |name: &str, kind: &str| json!({"name": name, "type": kind, "requirement": "optional"});
    json!({
        "default_bindings": CONTROLLERS.iter()
            .map(|c| json!({"controller_type": c.kind, "binding_url": format!("bindings_{}.json", c.kind)})).collect::<Vec<_>>(),
        "actions": [
            action("/actions/main/in/trigger", "vector1"), action("/actions/main/in/trigger_click", "boolean"),
            action("/actions/main/in/grip", "boolean"), action("/actions/main/in/stick", "vector2"),
            action("/actions/main/in/stick_click", "boolean"), action("/actions/main/in/upper", "boolean"),
            action("/actions/main/in/lower", "boolean"),
            action("/actions/hold/in/trigger", "vector1"), action("/actions/hold/in/trigger_click", "boolean"),
            action("/actions/hold/in/grip", "boolean"),
            action("/actions/hold/in/upper", "boolean"), action("/actions/hold/in/lower", "boolean"),
        ],
        "action_sets": [{"name": MAIN, "usage": "leftright"}, {"name": HOLD, "usage": "leftright"}],
        "localization": [{
            "language_tag": "en_US",
            "/actions/main": "VRCT", "/actions/hold": "VRCT: held from the game while pointing at VRCT",
            "/actions/main/in/trigger": "Trigger", "/actions/main/in/trigger_click": "Press keys",
            "/actions/main/in/grip": "Grab windows", "/actions/main/in/stick": "Scroll / move a window nearer",
            "/actions/main/in/stick_click": "Shortcut (stick)", "/actions/main/in/upper": "Shortcut (menu)",
            "/actions/main/in/lower": "Lower button",
            "/actions/hold/in/trigger": "Trigger", "/actions/hold/in/trigger_click": "Press keys",
            "/actions/hold/in/grip": "Grab windows",
            "/actions/hold/in/upper": "Upper button", "/actions/hold/in/lower": "Lower button",
        }],
    })
}

fn bindings(c: &Controller) -> Value {
    let mut main = vec![];
    let mut hold = vec![];
    for (hand, (upper, lower)) in ["left", "right"].into_iter().zip(c.buttons) {
        let path = |input: &str| format!("/user/hand/{hand}/input/{input}");
        let out = |set: &str, name: &str| json!({"output": format!("{set}/in/{name}")});
        let button = |set: &str, input: &str, name: &str| json!({"path": path(input), "mode": "button", "inputs": {"click": out(set, name)}});
        main.push(json!({"path": path("trigger"), "mode": "trigger", "inputs": {"pull": out(MAIN, "trigger"), "click": out(MAIN, "trigger_click")}}));
        for (set, sources) in [(MAIN, &mut main), (HOLD, &mut hold)] {
            let grip = if c.grip_mode == "grab" { json!({"grab": out(set, "grip")}) } else { json!({"click": out(set, "grip")}) };
            sources.push(json!({"path": path("grip"), "mode": c.grip_mode, "inputs": grip}));
        }
        main.push(json!({"path": path(c.stick.0), "mode": c.stick.1, "inputs": {"position": out(MAIN, "stick"), "click": out(MAIN, "stick_click")}}));
        main.push(button(MAIN, upper, "upper"));
        hold.push(json!({"path": path("trigger"), "mode": "trigger", "inputs": {"pull": out(HOLD, "trigger"), "click": out(HOLD, "trigger_click")}}));
        hold.push(button(HOLD, upper, "upper"));
        if let Some(lower) = lower {
            main.push(button(MAIN, lower, "lower"));
            hold.push(button(HOLD, lower, "lower"));
        }
    }
    json!({"controller_type": c.kind, "bindings": {MAIN: {"sources": main}, HOLD: {"sources": hold}}})
}

/// The manifest and the default bindings written to the temporary folder; the manifest's path
fn write() -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join("VRCT");
    // (the tests: not over those of a VRCT running)
    #[cfg(any(test, feature = "fake"))]
    let dir = if super::fake::api().is_some() { dir.join("test") } else { dir };
    let dir = dir.join("input");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("actions.json");
    std::fs::write(&path, serde_json::to_string_pretty(&manifest())?)?;
    for c in &CONTROLLERS {
        std::fs::write(dir.join(format!("bindings_{}.json", c.kind)), serde_json::to_string_pretty(&bindings(c))?)?;
    }
    Ok(path)
}

/// The actions given to SteamVR, before any event is read
pub(super) fn register(input: &Input, gone: impl Fn() -> bool) -> Result<(), Error> {
    let path = write().map_err(|e| super::err(-1, &format!("the action manifest: {e}")))?;
    with_retries(|| input.set_action_manifest_path(&path), gone)
}

/// `gone`: SteamVR's server has ended, so there is no more to wait for
fn with_retries(mut register: impl FnMut() -> Result<(), Error>, gone: impl Fn() -> bool) -> Result<(), Error> {
    // SteamVR can finish loading the bindings after the client's IPC request timed out.
    // Retry the same path before polling events or updating actions, while registration is valid.
    const VR_INPUT_ERROR_IPC: i32 = 7;
    let mut result = register();
    for _ in 0..2 {
        if !matches!(&result, Err(error) if error.code == VR_INPUT_ERROR_IPC) {
            break;
        }
        // (15 x 50 ms)
        for _ in 0..15 {
            if gone() {
                return result;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        result = register();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_registration_recovers_after_a_late_steamvr_reply() {
        let timeout = Error { code: 7, message: "SetActionManifestPath".into() };
        let mut replies = [Err(timeout), Ok(())].into_iter();
        assert_eq!(with_retries(|| replies.next().unwrap(), || false), Ok(()));
        assert_eq!(replies.len(), 0);
    }

    #[test]
    fn manifest_registration_stops_on_a_permanent_error_or_repeated_timeouts() {
        for (code, expected_calls) in [(4, 1), (7, 3)] {
            let error = Error { code, message: "SetActionManifestPath".into() };
            let mut calls = 0;
            let result = with_retries(|| {
                calls += 1;
                assert!(calls <= expected_calls);
                Err(error.clone())
            }, || false);
            assert_eq!(result, Err(error));
            assert_eq!(calls, expected_calls);
        }
    }

    #[test]
    fn manifest_registration_stops_once_the_server_is_gone() {
        let mut calls = 0;
        let result = with_retries(|| {
            calls += 1;
            Err(super::super::err(7, "SetActionManifestPath"))
        }, || true);
        assert_eq!((result.unwrap_err().code, calls), (7, 1));
    }

    /// Every output names an action of the manifest, and each hand's trigger is in both sets
    #[test]
    fn bindings_use_the_manifests_actions() {
        let names: Vec<String> = manifest()["actions"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap().to_string()).collect();
        for c in &CONTROLLERS {
            let b = bindings(c);
            for set in [MAIN, HOLD] {
                let sources = b["bindings"][set]["sources"].as_array().unwrap();
                for source in sources {
                    for (_, out) in source["inputs"].as_object().unwrap() {
                        assert!(names.iter().any(|n| n == out["output"].as_str().unwrap()), "{} {out}", c.kind);
                    }
                }
                for hand in ["left", "right"] {
                    assert!(sources.iter().any(|s| s["path"] == format!("/user/hand/{hand}/input/trigger")), "{} {set} {hand}", c.kind);
                }
            }
            // Locomotion stays with the game; grip is read from the active set while grabbing.
            let held = b["bindings"][HOLD]["sources"].to_string();
            assert!(!held.contains("stick") && !held.contains("trackpad"), "{}", c.kind);
            for set in [MAIN, HOLD] {
                for hand in ["left", "right"] {
                    let grip = b["bindings"][set]["sources"].as_array().unwrap().iter()
                        .find(|s| s["path"] == format!("/user/hand/{hand}/input/grip")).unwrap();
                    assert_eq!(grip["mode"], c.grip_mode, "{}", c.kind);
                    let component = if c.grip_mode == "grab" { "grab" } else { "click" };
                    assert_eq!(grip["inputs"][component]["output"], format!("{set}/in/grip"));
                }
            }
        }
    }
}
