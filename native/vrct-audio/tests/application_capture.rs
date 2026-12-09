#![cfg(feature = "devices")]

use std::f64::consts::TAU;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};
use vrct_audio::devices::{list_apps, Capture, APPLICATION_SUFFIX};
use windows::core::PCSTR;
use windows::Win32::Media::Audio::{PlaySoundA, SND_MEMORY, SND_NODEFAULT, SND_SYNC};

const RATE: u32 = 48_000;
const TEST: &str = "captures_restarted_application_tree";

fn play_tone(hz: f64) {
    let frames = RATE * 4;
    let mut wav = Vec::from(*b"RIFF");
    wav.extend((36 + frames * 2).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes()); // PCM
    wav.extend(1u16.to_le_bytes()); // mono
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 2).to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend((frames * 2).to_le_bytes());
    for i in 0..frames {
        let phase = TAU * hz * f64::from(i) / f64::from(RATE);
        wav.extend(((phase.sin() * 1000.0) as i16).to_le_bytes());
    }
    assert!(unsafe { PlaySoundA(PCSTR(wav.as_ptr()), None, SND_MEMORY | SND_SYNC | SND_NODEFAULT) }.as_bool());
}

fn player(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.args(["--exact", TEST, "--ignored"]);
    cmd
}

// Amplitude of the expected tone in the left channel of a 100 ms stereo packet.
fn amplitude(pcm: &[u8], hz: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (i, frame) in pcm.chunks_exact(4).enumerate() {
        let sample = f64::from(i16::from_le_bytes([frame[0], frame[1]]));
        let (sin, cos) = (TAU * hz * i as f64 / f64::from(RATE)).sin_cos();
        re += sample * cos;
        im += sample * sin;
    }
    re.hypot(im) * 2.0 / (pcm.len() / 4) as f64
}

#[test]
#[ignore = "plays audio on the default Windows output and captures it via process loopback"]
fn captures_restarted_application_tree() {
    if let Ok(hz) = std::env::var("VRCT_TEST_LOOPBACK_HZ") {
        if let Some(exe) = std::env::var_os("VRCT_TEST_LOOPBACK_PLAYER") {
            // The selected root stays silent. Only its child renders the tone.
            assert!(player(Path::new(&exe)).env_remove("VRCT_TEST_LOOPBACK_PLAYER").status().unwrap().success());
        } else {
            play_tone(hz.parse().unwrap());
        }
        return;
    }

    let exe = std::env::current_exe().unwrap();
    let name = format!("vrct-loopback-test-{}.exe", std::process::id());
    let root = exe.with_file_name(&name);
    let device = format!("{name}{APPLICATION_SUFFIX}");
    let capture = Capture::open(Some(&device)).unwrap();
    assert_eq!((capture.sample_rate, capture.channels), (RATE, 2));
    assert!(capture.read(4800, Some(Duration::from_millis(200))).unwrap().is_none());
    std::fs::copy(&exe, &root).unwrap();

    let result = (|| -> Result<(), String> {
        for hz in [440, 1000] {
            let mut child = player(&root).env("VRCT_TEST_LOOPBACK_HZ", hz.to_string())
                .env("VRCT_TEST_LOOPBACK_PLAYER", &root).spawn().map_err(|e| e.to_string())?;
            let unrelated = std::thread::spawn(|| play_tone(1370.0));
            let start = Instant::now();
            let listed = loop {
                let apps = list_apps();
                if apps.as_ref().is_ok_and(|apps| apps.iter().any(|a| a.name == device && a.sample_rate == RATE && a.channels == 2)) {
                    break true;
                }
                if start.elapsed() >= Duration::from_secs(3) {
                    break false;
                }
                std::thread::sleep(Duration::from_millis(100));
            };
            // The queue holds 10 seconds. Waiting for exit also reaps the process on capture errors.
            let status = child.wait().map_err(|e| e.to_string())?;
            unrelated.join().unwrap();
            if !status.success() {
                return Err("the child could not play the test tone".into());
            }
            if !listed {
                return Err(format!("playing application missing from audio session list: {device}"));
            }
            let mut peak = 0.0_f64;
            let mut other = 0.0_f64;
            while let Some(pcm) = capture.read(4800, Some(Duration::from_millis(200)))? {
                peak = peak.max(amplitude(&pcm, f64::from(hz)));
                other = other.max(amplitude(&pcm, 1370.0));
            }
            if peak < 4.0 {
                return Err(format!("did not capture {hz} Hz from the child (amplitude {peak})"));
            }
            if other > peak * 0.1 {
                return Err(format!("captured unrelated 1370 Hz tone (amplitude {other}, child {peak})"));
            }
        }
        Ok(())
    })();
    drop(capture);
    std::fs::remove_file(root).unwrap();
    result.unwrap();
}
