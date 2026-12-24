//! A made-up SteamVR for the tests: the DLL's functions and its interfaces' tables, answered here,
//! and a process of its own as vrserver. Everything above (`acquire`, the reader, the holders) is the
//! real one. It counts what must not happen: a call into OpenVR while not connected, a VR_Shutdown
//! during a call, events read before the actions are registered (openvr.h: SetActionManifestPath
//! "must be made before the first call to UpdateActionState or IVRSystem::PollNextEvent").
use super::{input, tables, Api, EVENT_QUIT};
use std::collections::VecDeque;
use std::ffi::{c_char, c_void, CStr};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering::SeqCst};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

type Mirror = Box<dyn Fn(*mut c_void) -> *mut c_void + Send>;
type Release = Box<dyn Fn(*mut c_void) + Send>;

/// What this SteamVR answers
pub struct Setup {
    /// the DXGI adapter of the headset
    pub adapter: i32,
    /// the process shown in the headset
    pub renderer: u32,
    /// each frame asked for (the compositor's last frame renderer) takes this long
    pub frame: Duration,
    /// each look at the installed apps takes this long
    pub app: Duration,
    /// the mirror texture's view made on a device, and its release
    pub mirror: Option<(Mirror, Release)>,
    /// each overlay made takes this long
    pub overlay: Duration,
    /// each registration of the actions takes this long
    pub register: Duration,
    /// and fails with these (EVRInputError), one each, before it is done
    pub register_errors: VecDeque<i32>,
    /// VR_Shutdown takes this long
    pub shutdown: Duration,
    /// functions the caller answers itself: (the interface's version, the index in its table, the
    /// address). Those of the first made-up SteamVR of the process
    pub functions: Vec<(&'static str, usize, usize)>,
}

impl Default for Setup {
    fn default() -> Self {
        Self { adapter: 0, renderer: 0, frame: Duration::ZERO, app: Duration::ZERO, mirror: None, overlay: Duration::ZERO,
               register: Duration::ZERO, register_errors: VecDeque::new(), shutdown: Duration::ZERO, functions: vec![] }
    }
}

struct State {
    setup: Setup,
    server: Option<Child>,
    /// servers that hang since before it
    hung: Vec<Child>,
    events: VecDeque<u32>,
    /// since the last VR_Init: the actions given (or tried to), an event asked for
    registrations: usize,
    polled: bool,
    closed_at: Option<Instant>,
    wrong: Vec<String>,
}

static ON: AtomicBool = AtomicBool::new(false);
static CONNECTED: AtomicBool = AtomicBool::new(false);
static CALLS: AtomicI32 = AtomicI32::new(0);
static INITS: AtomicUsize = AtomicUsize::new(0);
static MIRRORS: AtomicI32 = AtomicI32::new(0);
static OVERLAYS: AtomicI32 = AtomicI32::new(0);
static FRAMES: AtomicU32 = AtomicU32::new(0);
static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(STATE.lock().unwrap().as_mut().expect("the made-up SteamVR is on"))
}

fn wrong(what: String) {
    if let Some(state) = STATE.lock().unwrap().as_mut() {
        state.wrong.push(what);
    }
}

/// A call into OpenVR, from its start to its drop
struct Call;

impl Call {
    fn new(what: &str) -> Self {
        CALLS.fetch_add(1, SeqCst);
        if !CONNECTED.load(SeqCst) {
            wrong(format!("{what} while not connected"));
        }
        Call
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        CALLS.fetch_sub(1, SeqCst);
    }
}

/// This made-up SteamVR, one test at a time; off again once dropped
pub struct SteamVr {
    _one: MutexGuard<'static, ()>,
}

impl SteamVr {
    /// It runs, no one connected
    pub fn start(setup: Setup) -> Self {
        static ONE: Mutex<()> = Mutex::new(());
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        *STATE.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(State { setup, server: Some(server()), hung: vec![], events: VecDeque::new(), registrations: 0, polled: false, closed_at: None, wrong: vec![] });
        INITS.store(0, SeqCst);
        MIRRORS.store(0, SeqCst);
        OVERLAYS.store(0, SeqCst);
        FRAMES.store(0, SeqCst);
        ON.store(true, SeqCst);
        Self { _one: one }
    }

    /// VREvent_Quit, behind an event of another kind. Its processes go on until `end`
    pub fn quit(&self) -> Instant {
        with(|s| s.events.extend([200, EVENT_QUIT, 201]));
        Instant::now()
    }

    /// Its processes end (without a `quit` before: it was killed)
    pub fn end(&self) {
        if let Some(mut server) = with(|s| s.server.take()) {
            let _ = server.kill();
            let _ = server.wait();
        }
    }

    /// It is started again
    pub fn restart(&self) {
        self.end();
        with(|s| {
            s.events.clear();
            s.server = Some(server());
        });
    }

    /// It is started again beside its old server, which hangs
    pub fn restart_beside(&self) {
        with(|s| {
            s.events.clear();
            let old = s.server.replace(server());
            s.hung.extend(old);
        });
    }

    pub fn connected(&self) -> bool {
        CONNECTED.load(SeqCst)
    }

    /// The VR_Init calls so far
    pub fn inits(&self) -> usize {
        INITS.load(SeqCst)
    }

    /// The overlays there are / the mirror textures not released
    pub fn overlays(&self) -> i32 {
        OVERLAYS.load(SeqCst)
    }

    pub fn mirrors(&self) -> i32 {
        MIRRORS.load(SeqCst)
    }

    /// The frames asked for so far (counted as the asking begins)
    pub fn frames(&self) -> u32 {
        FRAMES.load(SeqCst)
    }

    /// The last VR_Shutdown
    pub fn closed_at(&self) -> Option<Instant> {
        with(|s| s.closed_at)
    }

    /// The events not read
    pub fn events(&self) -> usize {
        with(|s| s.events.len())
    }

    /// The times the actions were given since the last VR_Init
    pub fn registrations(&self) -> usize {
        with(|s| s.registrations)
    }

    /// What was done that a real SteamVR could crash on
    pub fn wrong(&self) -> Vec<String> {
        with(|s| s.wrong.clone())
    }
}

impl Drop for SteamVr {
    fn drop(&mut self) {
        self.end();
        for mut server in with(|s| std::mem::take(&mut s.hung)) {
            let _ = server.kill();
            let _ = server.wait();
        }
        ON.store(false, SeqCst);
    }
}

fn server() -> Child {
    Command::new("ping").args(["-n", "600", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap()
}

/// The ids of SteamVR's processes, the oldest first (None: not its, or it is off)
pub(super) fn process_ids(name: &str) -> Option<Vec<u32>> {
    (ON.load(SeqCst) && ["vrserver.exe", "vrmonitor.exe"].contains(&name))
        .then(|| with(|s| s.hung.iter().chain(&s.server).map(Child::id).collect()))
}

pub(super) fn api() -> Option<&'static Api> {
    static API: Api = Api { init, shutdown, interface, init_error_description };
    ON.load(SeqCst).then_some(&API)
}

unsafe extern "C" fn init(error: *mut i32, _: i32, _: *const c_char) -> u32 {
    let running = with(|s| s.server.is_some());
    INITS.fetch_add(1, SeqCst);
    if running && CONNECTED.swap(true, SeqCst) {
        wrong("VR_Init while connected".into());
    }
    with(|s| (s.registrations, s.polled) = (0, false));
    unsafe { *error = if running { 0 } else { 121 } };
    1
}

unsafe extern "C" fn init_error_description(_: i32) -> *const c_char {
    c"the made-up SteamVR does not run".as_ptr()
}

unsafe extern "C" fn shutdown() {
    std::thread::sleep(with(|s| s.setup.shutdown));
    if !CONNECTED.swap(false, SeqCst) {
        wrong("VR_Shutdown while not connected".into());
    }
    if CALLS.load(SeqCst) != 0 {
        wrong("VR_Shutdown during a call".into());
    }
    for (left, what) in [(&MIRRORS, "mirror textures"), (&OVERLAYS, "overlays")] {
        // (counted anew for the next connection)
        let left = left.swap(0, SeqCst);
        if left != 0 {
            wrong(format!("VR_Shutdown with {left} {what} left"));
        }
    }
    with(|s| s.closed_at = Some(Instant::now()));
}

unsafe extern "C" fn interface(version: *const c_char, error: *mut i32) -> *mut c_void {
    let _call = Call::new("VR_GetGenericInterface");
    static TABLES: OnceLock<Vec<(String, Vec<usize>)>> = OnceLock::new();
    let tables = TABLES.get_or_init(|| {
        let own = with(|s| s.setup.functions.clone());
        [
            (tables::system::VERSION, tables::system::LEN, &[
                (tables::system::POLL_NEXT_EVENT, poll_next_event as *const () as usize),
                (tables::system::GET_DXGI_OUTPUT_INFO, dxgi_output_info as *const () as usize),
            ][..]),
            (tables::overlay::VERSION, tables::overlay::LEN, &[
                (tables::overlay::CREATE_OVERLAY, create_overlay as *const () as usize),
                (tables::overlay::DESTROY_OVERLAY, destroy_overlay as *const () as usize),
            ]),
            (tables::compositor::VERSION, tables::compositor::LEN, &[
                (tables::compositor::GET_LAST_FRAME_RENDERER, last_frame_renderer as *const () as usize),
                (tables::compositor::GET_CURRENT_SCENE_FOCUS_PROCESS, scene_focus_process as *const () as usize),
                (tables::compositor::GET_MIRROR_TEXTURE_D3D11, mirror_texture as *const () as usize),
                (tables::compositor::RELEASE_MIRROR_TEXTURE_D3D11, release_mirror_texture as *const () as usize),
            ]),
            (tables::applications::VERSION, tables::applications::LEN, &[
                (tables::applications::GET_APPLICATION_COUNT, application_count as *const () as usize),
                (tables::applications::GET_APPLICATION_KEY_BY_INDEX, application_key as *const () as usize),
                (tables::applications::GET_APPLICATION_PROPERTY_STRING, application_property as *const () as usize),
            ]),
            (tables::render_models::VERSION, tables::render_models::LEN, &[]),
            (input::VERSION, input::LEN, &[
                (input::SET_ACTION_MANIFEST_PATH, set_action_manifest_path as *const () as usize),
                (input::UPDATE_ACTION_STATE, update_action_state as *const () as usize),
            ]),
        ].into_iter().map(|(version, len, functions)| {
            // the rest answer 0: done / false / none
            let mut table = vec![other as *const () as usize; len];
            for &(index, function) in functions {
                table[index] = function;
            }
            for &(_, index, function) in own.iter().filter(|(of, ..)| *of == version) {
                table[index] = function;
            }
            (format!("FnTable:{version}"), table)
        }).collect()
    });
    let version = unsafe { CStr::from_ptr(version) }.to_string_lossy();
    let table = tables.iter().find(|(name, _)| *name == version);
    unsafe { *error = if table.is_some() { 0 } else { 105 } };
    table.map_or(std::ptr::null_mut(), |(_, table)| table.as_ptr() as *mut c_void)
}

unsafe extern "C" fn other() -> u64 {
    let _call = Call::new("a function");
    0
}

unsafe extern "C" fn poll_next_event(event: *mut super::Event, _: u32) -> bool {
    let _call = Call::new("PollNextEvent");
    if with(|s| !std::mem::replace(&mut s.polled, true) && s.registrations == 0) {
        wrong("PollNextEvent before SetActionManifestPath".into());
    }
    let Some(event_type) = with(|s| s.events.pop_front()) else { return false };
    unsafe { (*event).event_type = event_type };
    true
}

unsafe extern "C" fn set_action_manifest_path(_: *const c_char) -> i32 {
    let _call = Call::new("SetActionManifestPath");
    let (polled, took, error) = with(|s| {
        s.registrations += 1;
        (s.polled, s.setup.register, s.setup.register_errors.pop_front())
    });
    if polled {
        wrong("SetActionManifestPath after PollNextEvent".into());
    }
    std::thread::sleep(took);
    error.unwrap_or(0)
}

unsafe extern "C" fn update_action_state(_: *mut c_void, _: u32, _: u32) -> i32 {
    let _call = Call::new("UpdateActionState");
    if with(|s| s.registrations == 0) {
        wrong("UpdateActionState before SetActionManifestPath".into());
    }
    0
}

unsafe extern "C" fn dxgi_output_info(adapter: *mut i32) {
    let _call = Call::new("GetDXGIOutputInfo");
    unsafe { *adapter = with(|s| s.setup.adapter) };
}

unsafe extern "C" fn create_overlay(_: *const c_char, _: *const c_char, handle: *mut u64) -> u32 {
    let _call = Call::new("CreateOverlay");
    std::thread::sleep(with(|s| s.setup.overlay));
    unsafe { *handle = OVERLAYS.fetch_add(1, SeqCst) as u64 + 1 };
    0
}

unsafe extern "C" fn destroy_overlay(_: u64) -> u32 {
    let _call = Call::new("DestroyOverlay");
    OVERLAYS.fetch_sub(1, SeqCst);
    0
}

unsafe extern "C" fn last_frame_renderer() -> u32 {
    let _call = Call::new("GetLastFrameRenderer");
    let (renderer, frame) = with(|s| (s.setup.renderer, s.setup.frame));
    FRAMES.fetch_add(1, SeqCst);
    std::thread::sleep(frame);
    renderer
}

unsafe extern "C" fn scene_focus_process() -> u32 {
    let _call = Call::new("GetCurrentSceneFocusProcess");
    with(|s| s.setup.renderer)
}

unsafe extern "C" fn mirror_texture(_: i32, device: *mut c_void, view: *mut *mut c_void) -> u32 {
    let _call = Call::new("GetMirrorTextureD3D11");
    let made = with(|s| s.setup.mirror.as_ref().map(|(make, _)| make(device)));
    let Some(made) = made else { return 1 };
    MIRRORS.fetch_add(1, SeqCst);
    unsafe { *view = made };
    0
}

unsafe extern "C" fn release_mirror_texture(view: *mut c_void) {
    let _call = Call::new("ReleaseMirrorTextureD3D11");
    MIRRORS.fetch_sub(1, SeqCst);
    with(|s| if let Some((_, release)) = &s.setup.mirror { release(view) });
}

const APPS: [&CStr; 2] = [c"system.generated.overlay.exe", c"steam.app.438100"];

unsafe extern "C" fn application_count() -> u32 {
    let _call = Call::new("GetApplicationCount");
    APPS.len() as u32
}

unsafe extern "C" fn application_key(index: u32, key: *mut c_char, _: u32) -> i32 {
    let _call = Call::new("GetApplicationKeyByIndex");
    std::thread::sleep(with(|s| s.setup.app));
    let name = APPS[index as usize].to_bytes_with_nul();
    unsafe { std::ptr::copy_nonoverlapping(name.as_ptr().cast(), key, name.len()) };
    0
}

unsafe extern "C" fn application_property(_: *const c_char, _: u32, value: *mut c_char, size: u32, _: *mut i32) -> u32 {
    let _call = Call::new("GetApplicationPropertyString");
    let name = c"VRChat".to_bytes_with_nul();
    if size as usize >= name.len() {
        unsafe { std::ptr::copy_nonoverlapping(name.as_ptr().cast(), value, name.len()) };
    }
    name.len() as u32
}
