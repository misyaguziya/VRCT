//! OpenVR for VRCT: Valve's openvr_api 1.26.7 (`openvr_api.dll` next to the executable; the same
//! file pyopenvr 1.26.701 ships, so the interfaces are the Python backend's), called through the C
//! function tables (`FnTable:IVROverlay_027` ...) with only the functions VRCT uses, in safe wrappers.
//! Not the openvr / openvr_sys crates: those build SDK 2.x from source (CMake and libclang) and move
//! to newer interface versions.
//!
//! `acquire` is the process-wide, reference-counted session (models/openvr_session.py):
//! VR_Shutdown tears down the whole process's connection, so the overlay, OCR and the clipboard
//! share one and the last `Session` dropped shuts it down. Made, it is given VRCT's controller actions
//! (`actions`); while it is open, a thread of its own reads SteamVR's events: once SteamVR quits (or its server has ended), `Session::quitting` tells every
//! holder to let go. SteamVR ends the processes still connected 5 s after its quit.
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL};

#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod actions;
pub mod tables;

pub const MAX_TRACKED_DEVICE_COUNT: usize = 64;
pub const TRACKED_DEVICE_INDEX_HMD: u32 = 0;
pub const TRACKED_DEVICE_INDEX_INVALID: u32 = 0xFFFF_FFFF;

/// EVRApplicationType
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(i32)]
pub enum ApplicationType {
    Overlay = 2,
    Background = 3,
}

/// ETrackingUniverseOrigin
pub const TRACKING_UNIVERSE_STANDING: i32 = 1;
/// ETrackedControllerRole
pub const CONTROLLER_ROLE_LEFT_HAND: i32 = 1;
pub const CONTROLLER_ROLE_RIGHT_HAND: i32 = 2;
/// ETextureType / EColorSpace
pub const TEXTURE_TYPE_DIRECTX: i32 = 0;
pub const COLOR_SPACE_AUTO: i32 = 0;
pub const COLOR_SPACE_GAMMA: i32 = 1;
/// EVREventType
pub const EVENT_QUIT: u32 = 700;
/// EVRButtonId (bit numbers)
pub const BUTTON_APPLICATION_MENU: u32 = 1;
pub const BUTTON_GRIP: u32 = 2;
/// the stick / touchpad pressed
pub const BUTTON_AXIS0: u32 = 32;
pub const BUTTON_STEAMVR_TRIGGER: u32 = 33;
/// EDeviceActivityLevel
pub const ACTIVITY_UNKNOWN: i32 = -1;
pub const ACTIVITY_USER_INTERACTION: i32 = 1;
pub const ACTIVITY_USER_INTERACTION_TIMEOUT: i32 = 2;
/// ETrackedDeviceProperty / EVRApplicationProperty
pub const PROP_RENDER_MODEL_NAME_STRING: u32 = 1003;
pub const APPLICATION_PROPERTY_NAME_STRING: u32 = 0;
/// EVREye
pub const EYE_LEFT: i32 = 0;
pub const EYE_RIGHT: i32 = 1;

pub type HmdMatrix34 = [[f32; 4]; 3];

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct TrackedDevicePose {
    pub device_to_absolute_tracking: HmdMatrix34,
    pub velocity: [f32; 3],
    pub angular_velocity: [f32; 3],
    pub tracking_result: i32,
    pub pose_is_valid: bool,
    pub device_is_connected: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ControllerState {
    pub packet_num: u32,
    pub button_pressed: u64,
    pub button_touched: u64,
    pub axis: [[f32; 2]; 5],
}

/// VREvent_t: the data union is kept as raw bytes
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Event {
    pub event_type: u32,
    pub tracked_device_index: u32,
    pub event_age_seconds: f32,
    pub data: [u64; 6],
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Texture {
    pub handle: *mut c_void,
    pub texture_type: i32,
    pub color_space: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextureBounds {
    pub u_min: f32,
    pub v_min: f32,
    pub u_max: f32,
    pub v_max: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct IntersectionParams {
    pub source: [f32; 3],
    pub direction: [f32; 3],
    pub origin: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct IntersectionResults {
    pub point: [f32; 3],
    pub normal: [f32; 3],
    pub uvs: [f32; 2],
    pub distance: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ComponentState {
    pub tracking_to_component_render_model: HmdMatrix34,
    pub tracking_to_component_local: HmdMatrix34,
    pub properties: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ControllerModeState {
    pub scroll_wheel_visible: bool,
}

/// An OpenVR error code (EVRInitError, EVROverlayError, ...) with what it is called
#[derive(Clone, Debug, PartialEq)]
pub struct Error {
    pub code: i32,
    pub message: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (error number {})", self.message, self.code)
    }
}

impl std::error::Error for Error {}

fn err(code: impl Into<i64>, what: &str) -> Error {
    let code = code.into() as i32;
    Error { code, message: what.into() }
}

struct Api {
    init: unsafe extern "C" fn(*mut i32, i32, *const c_char) -> u32,
    shutdown: unsafe extern "C" fn(),
    interface: unsafe extern "C" fn(*const c_char, *mut i32) -> *mut c_void,
    init_error_description: unsafe extern "C" fn(i32) -> *const c_char,
}

static DLL_PATH: OnceLock<std::path::PathBuf> = OnceLock::new();

/// Another copy of the same DLL to load instead (before the first use): inside the Python backend,
/// pyopenvr's, so both use one connection. False when too late.
pub fn use_dll(path: std::path::PathBuf) -> bool {
    DLL_PATH.set(path).is_ok()
}

/// openvr_api.dll from the executable's folder or its `_internal` (or use_dll's), once
fn api() -> Result<&'static Api, Error> {
    #[cfg(any(test, feature = "fake"))]
    if let Some(api) = fake::api() {
        return Ok(api);
    }
    static API: OnceLock<Result<Api, Error>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let path = match DLL_PATH.get() {
            Some(path) => path.clone(),
            None => {
                let exe = std::env::current_exe().map_err(|e| err(-1, &e.to_string()))?;
                let dir = exe.parent().ok_or_else(|| err(-1, "no executable folder"))?;
                [dir.join("openvr_api.dll"), dir.join("_internal").join("openvr_api.dll")]
                    .into_iter().find(|p| p.is_file()).unwrap_or_else(|| dir.join("openvr_api.dll"))
            }
        };
        let wide: Vec<u16> = path.as_os_str().encode_wide_null();
        let module = LoadLibraryW(wide.as_ptr());
        if module.is_null() {
            return Err(err(-1, &format!("cannot load {}", path.display())));
        }
        let get = |name: &CStr| GetProcAddress(module, name.as_ptr() as *const u8).ok_or_else(|| err(-1, &format!("{name:?} missing")));
        Ok(Api {
            init: std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn(*mut i32, i32, *const c_char) -> u32>(get(c"VR_InitInternal2")?),
            shutdown: std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn()>(get(c"VR_ShutdownInternal")?),
            interface: std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn(*const c_char, *mut i32) -> *mut c_void>(
                get(c"VR_GetGenericInterface")?),
            init_error_description: std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn(i32) -> *const c_char>(
                get(c"VR_GetVRInitErrorAsEnglishDescription")?),
        })
    }).as_ref().map_err(Clone::clone)
}

trait WideNull {
    fn encode_wide_null(&self) -> Vec<u16>;
}

impl WideNull for std::ffi::OsStr {
    fn encode_wide_null(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().chain([0]).collect()
    }
}

/// SteamVR is running (vrmonitor.exe), from a Toolhelp snapshot (psutil's process list took ~2 s
/// on a PC with 460 processes, this ~15 ms). True when it cannot be told (see `is_process_running`).
pub fn is_steamvr_running() -> bool {
    is_process_running("vrmonitor.exe")
}

/// A process named `name` (case-insensitive) is running. True when the processes cannot be listed
/// that moment: a failed look is not taken for its end (SteamVR's quit closes the overlay and moves
/// the OCR capture and the paste off it)
pub fn is_process_running(name: &str) -> bool {
    !matches!(process_id(name), Ok(None))
}

/// The id of a process named `name` (case-insensitive): None when none runs, Err when the processes
/// cannot be listed
fn process_id(name: &str) -> Result<Option<u32>, ()> {
    process_ids(name).map(|ids| ids.first().copied())
}

fn process_ids(name: &str) -> Result<Vec<u32>, ()> {
    #[cfg(any(test, feature = "fake"))]
    if let Some(ids) = fake::process_ids(name) {
        return Ok(ids);
    }
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    let wanted = name.to_lowercase();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
            return Err(());
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut found = Process32FirstW(snapshot, &mut entry) != 0;
        let mut ids = vec![];
        while found {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            if String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase() == wanted {
                ids.push(entry.th32ProcessID);
            }
            found = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
        Ok(ids)
    }
}

/// One running process watched for its end: SteamVR's server, which may end without VREvent_Quit
/// (a crash, killed), leaving the connection dead
pub struct ProcessWatch(windows_sys::Win32::Foundation::HANDLE);

// the handle is only waited on (any thread)
unsafe impl Send for ProcessWatch {}

impl ProcessWatch {
    pub fn find(name: &str) -> Option<Self> {
        Self::open(process_id(name).ok()??)
    }

    /// The process with this id (None when it cannot be opened)
    pub fn open(id: u32) -> Option<Self> {
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, id) };
        (!handle.is_null()).then_some(Self(handle))
    }

    /// The process has ended (does not wait)
    pub fn exited(&self) -> bool {
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
    }
}

impl Drop for ProcessWatch {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

/// How often SteamVR's events are read (the overlay's idle frames did every 62 ms)
const QUIT_POLL: Duration = Duration::from_millis(50);
/// SteamVR's server is to have ended this long after its quit; one still there is logged
const SERVER_ENDS_WITHIN: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 30 });
/// The connection is to be shut down this long after SteamVR's quit; what it still waits for is logged
const LET_GO_WITHIN: Duration = Duration::from_secs(2);

/// One connection, from VR_Init to VR_Shutdown: what its holders and its reader share
struct Connection {
    /// IVRSystem's function table, for the events
    system: usize,
    /// whether SteamVR took VRCT's actions, given to it as this was made
    actions: Result<(), Error>,
    /// when the reader saw SteamVR quit, or its server gone: let go
    quit_at: OnceLock<Instant>,
    /// locked while the reader is in OpenVR; true once the connection is shut down: it calls no more
    closed: Mutex<bool>,
    /// VR_Shutdown has returned
    shut: AtomicBool,
}

impl Connection {
    /// Takes the events waiting (with `closed` locked, and not true): whether SteamVR quits
    fn read(&self) -> bool {
        let system = System(Table { functions: self.system as *const usize, _session: std::marker::PhantomData });
        let quit = std::iter::from_fn(|| system.poll_next_event()).any(|event| event.event_type == EVENT_QUIT);
        if quit {
            self.quit_at.get_or_init(Instant::now);
        }
        quit
    }
}

/// A vrserver: its id and a watch on it
type Server = (u32, ProcessWatch);

/// A SteamVR that quit, by its vrserver (None: that was not found, looked for by name), and when
struct Quit {
    server: Option<Server>,
    at: Instant,
}

impl Quit {
    /// Its server has ended, or hangs there while the next SteamVR's runs
    fn over(&self) -> bool {
        match &self.server {
            Some((id, watch)) => watch.exited() || process_ids("vrserver.exe").is_ok_and(|ids| ids.iter().any(|i| i != id)),
            None => !is_process_running("vrserver.exe"),
        }
    }
}

/// The process's session: its holders' names, and the vrserver it was made with (its id and a
/// watch on it; None when it was not found)
struct Shared {
    holders: Vec<&'static str>,
    connection: Option<Arc<Connection>>,
    server: Option<Server>,
    /// the last connection was let go as SteamVR quit
    quit: Option<Quit>,
    /// the vrserver of the last SteamVR that quit, if it hangs: not the one connected to next
    old_server: Option<u32>,
}

impl Shared {
    /// The vrserver the connection was made with has ended (a crash, killed): the connection is dead
    /// even when SteamVR's server runs again. It stays while someone holds it (VR_Shutdown would pull
    /// it from under them), so it is not handed out again
    fn stale(&self) -> bool {
        self.server.as_ref().is_some_and(|(_, watch)| watch.exited())
    }

    /// SteamVR is quitting: the connection is being let go, or was and its server has not ended yet
    fn quitting(&mut self) -> bool {
        if let Some(connection) = &self.connection {
            return connection.quit_at.get().is_some();
        }
        if self.quit.as_ref().is_some_and(Quit::over) {
            self.old_server = self.quit.take().and_then(|quit| quit.server).filter(|(_, watch)| !watch.exited()).map(|(id, _)| id);
        }
        self.quit.is_some()
    }

    /// The SteamVR that quit at `at` is still there, its connection let go
    fn waits_for(&mut self, at: Instant) -> bool {
        self.connection.is_none() && self.quitting() && self.quit.as_ref().is_some_and(|quit| quit.at == at)
    }

    fn refused(&mut self) -> Result<(), Error> {
        if self.stale() {
            return Err(err(-1, STALE));
        }
        if self.quitting() {
            return Err(err(-1, QUITTING));
        }
        Ok(())
    }
}

/// Held through VR_Init (and the registration of the actions) and VR_Shutdown, one at a time: these wait
/// on SteamVR, so SESSION is not held meanwhile (a paste, or whoever asks if SteamVR quits, goes on).
/// Locked before SESSION
static CONNECTING: Mutex<()> = Mutex::new(());
static SESSION: Mutex<Shared> = Mutex::new(Shared { holders: Vec::new(), connection: None, server: None, quit: None, old_server: None });

type Log = Box<dyn Fn(String) + Send + Sync>;
static LOG: OnceLock<Log> = OnceLock::new();

/// Where the letting go is logged (once per process; not logged without)
pub fn set_log(log: impl Fn(String) + Send + Sync + 'static) {
    let _ = LOG.set(Box::new(log));
}

fn log(text: String) {
    if let Some(log) = LOG.get() {
        log(text);
    }
}

/// A reference to the shared OpenVR session (openvr_session.acquire); dropping it releases it
pub struct Session {
    holder: &'static str,
    connection: Arc<Connection>,
}

const STALE: &str = "the SteamVR connection is to a server that has ended, still held elsewhere";
const QUITTING: &str = "SteamVR is quitting";

/// openvr.init(application_type) for the first caller, a new reference for the others (`holder`: who,
/// for the log). Err while SteamVR quits, until its server has ended, and while the connection held is
/// to a vrserver that has ended: it is made again once all have let it go
pub fn acquire(application_type: ApplicationType, holder: &'static str) -> Result<Session, Error> {
    // (refused before the wait for another one connecting or shutting down, and after it)
    SESSION.lock().unwrap().refused()?;
    let connecting = CONNECTING.lock().unwrap();
    let mut shared = SESSION.lock().unwrap();
    shared.refused()?;
    let connection = match shared.connection.clone() {
        Some(connection) => connection,
        None => {
            let old_server = shared.old_server;
            drop(shared);
            let (connection, server) = connect(application_type, old_server)?;
            shared = SESSION.lock().unwrap();
            shared.server = server;
            shared.connection = Some(connection.clone());
            connection
        }
    };
    shared.holders.push(holder);
    drop((shared, connecting));
    let session = Session { holder, connection };
    // SteamVR quit while the actions were registered: let go at once
    if session.quitting() {
        return Err(err(-1, QUITTING));
    }
    Ok(session)
}

/// VR_Init, VRCT's actions, then the thread that reads the events: the actions come before the first
/// one. SteamVR not taking them is no reason not to connect (Session::actions_registered)
fn connect(application_type: ApplicationType, old_server: Option<u32>) -> Result<(Arc<Connection>, Option<Server>), Error> {
    let api = api()?;
    let mut error = 0;
    unsafe { (api.init)(&mut error, application_type as i32, std::ptr::null()) };
    if error != 0 {
        let message = unsafe { CStr::from_ptr((api.init_error_description)(error)) }.to_string_lossy().into_owned();
        return Err(Error { code: error, message });
    }
    let system = match interface(tables::system::VERSION) {
        Ok(table) => table.functions as usize,
        Err(e) => {
            unsafe { (api.shutdown)() };
            return Err(e);
        }
    };
    let server = process_ids("vrserver.exe").unwrap_or_default().into_iter().find(|id| Some(*id) != old_server)
        .and_then(|id| Some((id, ProcessWatch::open(id)?)));
    let gone = || server.as_ref().is_some_and(|(_, watch)| watch.exited());
    let actions = interface(input::VERSION).and_then(|table| actions::register(&Input(table), gone));
    let connection = Arc::new(Connection { system, actions, quit_at: OnceLock::new(), closed: Mutex::new(false), shut: AtomicBool::new(false) });
    // (what came during the registration)
    connection.read();
    if let Err(e) = read_quit(connection.clone(), server.as_ref().and_then(|(id, _)| ProcessWatch::open(*id))) {
        // no one would know of SteamVR's quit: not connected
        unsafe { (api.shutdown)() };
        return Err(e);
    }
    Ok((connection, server))
}

/// The connection's reader, a thread for as long as it is open: it takes SteamVR's events (the holders
/// ask for states, none waits for an event), and sees its server end
fn read_quit(connection: Arc<Connection>, server: Option<ProcessWatch>) -> Result<(), Error> {
    std::thread::Builder::new().name("openvr_events".into()).spawn(move || {
        // as the overlay's, which read them before: the quit is seen on a busy PC too
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) };
        let (at, reason) = loop {
            {
                // told under the lock: a holder letting go meanwhile knows whether it is for a quit
                let closed = connection.closed.lock().unwrap();
                // (seen already as the connection was made, or by the last holder as it closed it)
                let quit = connection.quit_at.get().is_some() || (!*closed && connection.read());
                if !quit && *closed {
                    return;
                }
                if quit || server.as_ref().is_some_and(ProcessWatch::exited) {
                    let reason = if quit { "SteamVR の終了の合図を受けました" } else { "SteamVR (vrserver) が終了の知らせなしに終わりました" };
                    break (*connection.quit_at.get_or_init(Instant::now), reason);
                }
            }
            std::thread::sleep(QUIT_POLL);
        };
        log(format!("OpenVR: {reason}。接続を離します"));
        let mut late = false;
        while !connection.shut.load(SeqCst) {
            if !late && at.elapsed() >= LET_GO_WITHIN {
                late = true;
                // not cut off: what a holder is still using would be pulled from under it
                let holders = SESSION.lock().unwrap().holders.join(", ");
                let left = if holders.is_empty() { "接続を閉じる処理 (VR_Shutdown) が終わっていません".into() } else { format!("まだ離していません: {holders}") };
                log(format!("OpenVR: {:.1} 秒たっても{left}", at.elapsed().as_secs_f64()));
            }
            std::thread::sleep(QUIT_POLL);
        }
        // then for its server to end: no one connects before
        while SESSION.lock().unwrap().waits_for(at) {
            if at.elapsed() >= SERVER_ENDS_WITHIN {
                return log(format!("OpenVR: {:.0} 秒たっても SteamVR (vrserver) が終わっていません。終わるか、次の SteamVR が起動するまでつなぎません", at.elapsed().as_secs_f64()));
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }).map(|_| ()).map_err(|e| err(-1, &format!("cannot start the SteamVR event thread: {e}")))
}

pub fn is_active() -> bool {
    SESSION.lock().unwrap().connection.is_some()
}

/// SteamVR is quitting: no connection can be made before its server has ended
pub fn is_quitting() -> bool {
    SESSION.lock().unwrap().quitting()
}

/// A reference to the session already running (the overlay's), without starting SteamVR or changing
/// the application type. None when none runs (or it is still being made), SteamVR quits or it is to an
/// ended vrserver: a borrower never waits on SteamVR
pub fn acquire_existing(holder: &'static str) -> Option<Session> {
    let mut shared = SESSION.lock().unwrap();
    shared.refused().ok()?;
    let connection = shared.connection.clone()?;
    shared.holders.push(holder);
    Some(Session { holder, connection })
}

impl Drop for Session {
    fn drop(&mut self) {
        let connecting = CONNECTING.lock().unwrap();
        let mut shared = SESSION.lock().unwrap();
        if let Some(i) = shared.holders.iter().position(|h| *h == self.holder) {
            shared.holders.swap_remove(i);
        }
        let last = shared.holders.is_empty();
        if last {
            let mut closed = self.connection.closed.lock().unwrap();
            // a quit the reader has not come to yet: remembered, else SteamVR could be joined as it shuts down
            if !self.quitting() && !shared.stale() {
                self.connection.read();
            }
            // the reader is out of OpenVR from here on
            *closed = true;
            shared.connection = None;
            let server = shared.server.take();
            shared.quit = self.connection.quit_at.get().map(|&at| Quit { server, at });
        }
        drop(shared);
        if last && let Ok(api) = api() {
            unsafe { (api.shutdown)() };
            self.connection.shut.store(true, SeqCst);
        }
        drop(connecting);
        if let Some(at) = self.connection.quit_at.get() {
            let closed = if last { "。接続を閉じました" } else { "" };
            log(format!("OpenVR: {} が離しました ({:.2} 秒){closed}", self.holder, at.elapsed().as_secs_f64()));
        }
    }
}

/// An interface's function table (valid while a Session lives)
struct Table<'s> {
    functions: *const usize,
    _session: std::marker::PhantomData<&'s Session>,
}

impl Session {
    /// SteamVR quits or its server has ended: drop this session at once (what was made with it first).
    /// Its calls stay valid until then
    pub fn quitting(&self) -> bool {
        self.connection.quit_at.get().is_some()
    }

    /// Whether SteamVR took VRCT's actions as this connection was made (`actions`): else the hands are
    /// read the older way. It is not tried again on the same connection, whose events are being read
    pub fn actions_registered(&self) -> Result<(), Error> {
        self.connection.actions.clone()
    }

    /// Err once the connection's vrserver has ended: a holder (the OCR capture, the paste) then lets
    /// it go, so the next acquire makes a new one
    fn table(&self, version: &str) -> Result<Table<'_>, Error> {
        if SESSION.lock().unwrap().stale() {
            return Err(err(-1, STALE));
        }
        interface(version)
    }

    pub fn system(&self) -> Result<System<'_>, Error> {
        Ok(System(self.table(tables::system::VERSION)?))
    }

    pub fn overlay(&self) -> Result<Overlay<'_>, Error> {
        Ok(Overlay(self.table(tables::overlay::VERSION)?))
    }

    pub fn compositor(&self) -> Result<Compositor<'_>, Error> {
        Ok(Compositor(self.table(tables::compositor::VERSION)?))
    }

    pub fn applications(&self) -> Result<Applications<'_>, Error> {
        Ok(Applications(self.table(tables::applications::VERSION)?))
    }

    pub fn render_models(&self) -> Result<RenderModels<'_>, Error> {
        Ok(RenderModels(self.table(tables::render_models::VERSION)?))
    }

    pub fn input(&self) -> Result<Input<'_>, Error> {
        Ok(Input(self.table(input::VERSION)?))
    }
}

/// The function table of `version` (the connection is open)
fn interface<'s>(version: &str) -> Result<Table<'s>, Error> {
    let name = CString::new(format!("FnTable:{version}")).unwrap();
    let mut error = 0;
    let functions = unsafe { (api()?.interface)(name.as_ptr(), &mut error) } as *const usize;
    if error != 0 || functions.is_null() {
        return Err(err(error, &format!("{version} is not available")));
    }
    Ok(Table { functions, _session: std::marker::PhantomData })
}

impl Table<'_> {
    /// The function at `index`, as `F` (an `unsafe extern "C" fn` of the right signature)
    unsafe fn f<F: Copy>(&self, index: usize) -> F {
        unsafe {
            let address = *self.functions.add(index);
            std::mem::transmute_copy::<usize, F>(&address)
        }
    }
}

/// A string through the two-call pattern (size first, then the text)
fn read_string(call: impl Fn(*mut c_char, u32) -> u32) -> String {
    let size = call(std::ptr::null_mut(), 0);
    if size == 0 {
        return String::new();
    }
    let mut buf = vec![0u8; size as usize];
    call(buf.as_mut_ptr() as *mut c_char, size);
    CStr::from_bytes_until_nul(&buf).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

pub struct System<'s>(Table<'s>);

impl System<'_> {
    pub fn device_to_absolute_tracking_pose(&self, origin: i32, predicted_seconds: f32) -> Vec<TrackedDevicePose> {
        let mut poses = vec![TrackedDevicePose::default(); MAX_TRACKED_DEVICE_COUNT];
        unsafe {
            let f: unsafe extern "C" fn(i32, f32, *mut TrackedDevicePose, u32) = self.0.f(tables::system::GET_DEVICE_TO_ABSOLUTE_TRACKING_POSE);
            f(origin, predicted_seconds, poses.as_mut_ptr(), poses.len() as u32);
        }
        poses
    }

    pub fn tracked_device_index_for_controller_role(&self, role: i32) -> u32 {
        unsafe {
            let f: unsafe extern "C" fn(i32) -> u32 = self.0.f(tables::system::GET_TRACKED_DEVICE_INDEX_FOR_CONTROLLER_ROLE);
            f(role)
        }
    }

    pub fn controller_state(&self, index: u32) -> Option<ControllerState> {
        let mut state = ControllerState::default();
        let ok = unsafe {
            let f: unsafe extern "C" fn(u32, *mut ControllerState, u32) -> bool = self.0.f(tables::system::GET_CONTROLLER_STATE);
            f(index, &mut state, size_of::<ControllerState>() as u32)
        };
        ok.then_some(state)
    }

    /// A short vibration of the controller (`axis` 0, up to about 4 ms)
    pub fn trigger_haptic_pulse(&self, index: u32, axis: u32, duration_us: u16) {
        unsafe {
            let f: unsafe extern "C" fn(u32, u32, u16) = self.0.f(tables::system::TRIGGER_HAPTIC_PULSE);
            f(index, axis, duration_us)
        }
    }

    /// (read_quit's: an event taken here is gone for everyone else in the process)
    fn poll_next_event(&self) -> Option<Event> {
        let mut event = Event::default();
        let ok = unsafe {
            let f: unsafe extern "C" fn(*mut Event, u32) -> bool = self.0.f(tables::system::POLL_NEXT_EVENT);
            f(&mut event, size_of::<Event>() as u32)
        };
        ok.then_some(event)
    }

    pub fn string_tracked_device_property(&self, index: u32, property: u32) -> String {
        read_string(|buf, size| unsafe {
            let f: unsafe extern "C" fn(u32, u32, *mut c_char, u32, *mut i32) -> u32 =
                self.0.f(tables::system::GET_STRING_TRACKED_DEVICE_PROPERTY);
            let mut error = 0;
            f(index, property, buf, size, &mut error)
        })
    }

    pub fn tracked_device_activity_level(&self, index: u32) -> i32 {
        unsafe {
            let f: unsafe extern "C" fn(u32) -> i32 = self.0.f(tables::system::GET_TRACKED_DEVICE_ACTIVITY_LEVEL);
            f(index)
        }
    }

    pub fn is_tracked_device_connected(&self, index: u32) -> bool {
        unsafe {
            let f: unsafe extern "C" fn(u32) -> bool = self.0.f(tables::system::IS_TRACKED_DEVICE_CONNECTED);
            f(index)
        }
    }

    pub fn is_input_available(&self) -> bool {
        unsafe {
            let f: unsafe extern "C" fn() -> bool = self.0.f(tables::system::IS_INPUT_AVAILABLE);
            f()
        }
    }

    /// The DXGI adapter index of the headset (for the D3D11 device that shares textures with SteamVR)
    pub fn dxgi_output_info(&self) -> i32 {
        let mut adapter = -1;
        unsafe {
            let f: unsafe extern "C" fn(*mut i32) = self.0.f(tables::system::GET_DXGI_OUTPUT_INFO);
            f(&mut adapter);
        }
        adapter
    }
}

pub struct Overlay<'s>(Table<'s>);

/// EVROverlayError to Result
fn overlay_result(code: u32, what: &str) -> Result<(), Error> {
    if code == 0 { Ok(()) } else { Err(err(code, what)) }
}

impl Overlay<'_> {
    pub fn is_dashboard_visible(&self) -> bool {
        unsafe {
            let f: unsafe extern "C" fn() -> bool = self.0.f(tables::overlay::IS_DASHBOARD_VISIBLE);
            f()
        }
    }

    pub fn create_overlay(&self, key: &str, name: &str) -> Result<u64, Error> {
        let (key_c, name_c) = (CString::new(key).unwrap(), CString::new(name).unwrap());
        let mut handle = 0;
        let code = unsafe {
            let f: unsafe extern "C" fn(*const c_char, *const c_char, *mut u64) -> u32 = self.0.f(tables::overlay::CREATE_OVERLAY);
            f(key_c.as_ptr(), name_c.as_ptr(), &mut handle)
        };
        overlay_result(code, &format!("CreateOverlay {key}")).map(|()| handle)
    }

    pub fn find_overlay(&self, key: &str) -> Result<u64, Error> {
        let key_c = CString::new(key).unwrap();
        let mut handle = 0;
        let code = unsafe {
            let f: unsafe extern "C" fn(*const c_char, *mut u64) -> u32 = self.0.f(tables::overlay::FIND_OVERLAY);
            f(key_c.as_ptr(), &mut handle)
        };
        overlay_result(code, &format!("FindOverlay {key}")).map(|()| handle)
    }

    fn handle_call(&self, index: usize, handle: u64, what: &str) -> Result<(), Error> {
        let code = unsafe {
            let f: unsafe extern "C" fn(u64) -> u32 = self.0.f(index);
            f(handle)
        };
        overlay_result(code, what)
    }

    pub fn destroy_overlay(&self, handle: u64) -> Result<(), Error> {
        self.handle_call(tables::overlay::DESTROY_OVERLAY, handle, "DestroyOverlay")
    }

    pub fn show_overlay(&self, handle: u64) -> Result<(), Error> {
        self.handle_call(tables::overlay::SHOW_OVERLAY, handle, "ShowOverlay")
    }

    pub fn hide_overlay(&self, handle: u64) -> Result<(), Error> {
        self.handle_call(tables::overlay::HIDE_OVERLAY, handle, "HideOverlay")
    }

    pub fn clear_overlay_texture(&self, handle: u64) -> Result<(), Error> {
        self.handle_call(tables::overlay::CLEAR_OVERLAY_TEXTURE, handle, "ClearOverlayTexture")
    }

    pub fn is_overlay_visible(&self, handle: u64) -> bool {
        unsafe {
            let f: unsafe extern "C" fn(u64) -> bool = self.0.f(tables::overlay::IS_OVERLAY_VISIBLE);
            f(handle)
        }
    }

    pub fn set_overlay_texture(&self, handle: u64, texture: &Texture) -> Result<(), Error> {
        let code = unsafe {
            let f: unsafe extern "C" fn(u64, *const Texture) -> u32 = self.0.f(tables::overlay::SET_OVERLAY_TEXTURE);
            f(handle, texture)
        };
        overlay_result(code, "SetOverlayTexture")
    }

    /// RGBA pixels (`bytes_per_pixel` 4) copied into the overlay
    pub fn set_overlay_raw(&self, handle: u64, pixels: &[u8], width: u32, height: u32, bytes_per_pixel: u32) -> Result<(), Error> {
        assert_eq!(pixels.len(), (width * height * bytes_per_pixel) as usize);
        let code = unsafe {
            let f: unsafe extern "C" fn(u64, *const c_void, u32, u32, u32) -> u32 = self.0.f(tables::overlay::SET_OVERLAY_RAW);
            f(handle, pixels.as_ptr() as *const c_void, width, height, bytes_per_pixel)
        };
        overlay_result(code, "SetOverlayRaw")
    }

    fn handle_f32(&self, index: usize, handle: u64, value: f32, what: &str) -> Result<(), Error> {
        let code = unsafe {
            let f: unsafe extern "C" fn(u64, f32) -> u32 = self.0.f(index);
            f(handle, value)
        };
        overlay_result(code, what)
    }

    pub fn set_overlay_width_in_meters(&self, handle: u64, meters: f32) -> Result<(), Error> {
        self.handle_f32(tables::overlay::SET_OVERLAY_WIDTH_IN_METERS, handle, meters, "SetOverlayWidthInMeters")
    }

    pub fn set_overlay_alpha(&self, handle: u64, alpha: f32) -> Result<(), Error> {
        self.handle_f32(tables::overlay::SET_OVERLAY_ALPHA, handle, alpha, "SetOverlayAlpha")
    }

    pub fn set_overlay_color(&self, handle: u64, red: f32, green: f32, blue: f32) -> Result<(), Error> {
        let code = unsafe {
            let f: unsafe extern "C" fn(u64, f32, f32, f32) -> u32 = self.0.f(tables::overlay::SET_OVERLAY_COLOR);
            f(handle, red, green, blue)
        };
        overlay_result(code, "SetOverlayColor")
    }

    pub fn set_overlay_sort_order(&self, handle: u64, order: u32) -> Result<(), Error> {
        let code = unsafe {
            let f: unsafe extern "C" fn(u64, u32) -> u32 = self.0.f(tables::overlay::SET_OVERLAY_SORT_ORDER);
            f(handle, order)
        };
        overlay_result(code, "SetOverlaySortOrder")
    }

    pub fn set_overlay_transform_absolute(&self, handle: u64, origin: i32, transform: &HmdMatrix34) -> Result<(), Error> {
        let code = unsafe {
            let f: unsafe extern "C" fn(u64, i32, *const HmdMatrix34) -> u32 = self.0.f(tables::overlay::SET_OVERLAY_TRANSFORM_ABSOLUTE);
            f(handle, origin, transform)
        };
        overlay_result(code, "SetOverlayTransformAbsolute")
    }

    pub fn set_overlay_transform_tracked_device_relative(&self, handle: u64, device: u32, transform: &HmdMatrix34) -> Result<(), Error> {
        let code = unsafe {
            let f: unsafe extern "C" fn(u64, u32, *const HmdMatrix34) -> u32 =
                self.0.f(tables::overlay::SET_OVERLAY_TRANSFORM_TRACKED_DEVICE_RELATIVE);
            f(handle, device, transform)
        };
        overlay_result(code, "SetOverlayTransformTrackedDeviceRelative")
    }

    pub fn set_overlay_texture_bounds(&self, handle: u64, bounds: &TextureBounds) -> Result<(), Error> {
        let code = unsafe {
            let f: unsafe extern "C" fn(u64, *const TextureBounds) -> u32 = self.0.f(tables::overlay::SET_OVERLAY_TEXTURE_BOUNDS);
            f(handle, bounds)
        };
        overlay_result(code, "SetOverlayTextureBounds")
    }

    pub fn compute_overlay_intersection(&self, handle: u64, params: &IntersectionParams) -> Option<IntersectionResults> {
        let mut results = IntersectionResults::default();
        let hit = unsafe {
            let f: unsafe extern "C" fn(u64, *const IntersectionParams, *mut IntersectionResults) -> bool =
                self.0.f(tables::overlay::COMPUTE_OVERLAY_INTERSECTION);
            f(handle, params, &mut results)
        };
        hit.then_some(results)
    }
}

pub struct Compositor<'s>(Table<'s>);

impl Compositor<'_> {
    /// The compositor's mirror of `eye` as a shader resource view on `device`
    ///
    /// # Safety
    /// `device` is a live ID3D11Device*; the view is released with `release_mirror_texture_d3d11`.
    pub unsafe fn mirror_texture_d3d11(&self, eye: i32, device: *mut c_void) -> Result<*mut c_void, Error> {
        let mut view = std::ptr::null_mut();
        let code = unsafe {
            let f: unsafe extern "C" fn(i32, *mut c_void, *mut *mut c_void) -> u32 = self.0.f(tables::compositor::GET_MIRROR_TEXTURE_D3D11);
            f(eye, device, &mut view)
        };
        if code != 0 {
            return Err(err(code, "GetMirrorTextureD3D11"));
        }
        if view.is_null() {
            return Err(err(-1, "GetMirrorTextureD3D11 returned null"));
        }
        Ok(view)
    }

    /// # Safety
    /// `view` came from `mirror_texture_d3d11` and is released once.
    pub unsafe fn release_mirror_texture_d3d11(&self, view: *mut c_void) {
        unsafe {
            let f: unsafe extern "C" fn(*mut c_void) = self.0.f(tables::compositor::RELEASE_MIRROR_TEXTURE_D3D11);
            f(view)
        }
    }

    pub fn last_frame_renderer(&self) -> u32 {
        unsafe {
            let f: unsafe extern "C" fn() -> u32 = self.0.f(tables::compositor::GET_LAST_FRAME_RENDERER);
            f()
        }
    }

    pub fn current_scene_focus_process(&self) -> u32 {
        unsafe {
            let f: unsafe extern "C" fn() -> u32 = self.0.f(tables::compositor::GET_CURRENT_SCENE_FOCUS_PROCESS);
            f()
        }
    }
}

pub struct Applications<'s>(Table<'s>);

impl Applications<'_> {
    pub fn application_count(&self) -> u32 {
        unsafe {
            let f: unsafe extern "C" fn() -> u32 = self.0.f(tables::applications::GET_APPLICATION_COUNT);
            f()
        }
    }

    pub fn application_key_by_index(&self, index: u32) -> String {
        // the key buffer size comes from k_unMaxApplicationKeyLength
        let mut buf = vec![0u8; 128];
        unsafe {
            let f: unsafe extern "C" fn(u32, *mut c_char, u32) -> i32 = self.0.f(tables::applications::GET_APPLICATION_KEY_BY_INDEX);
            f(index, buf.as_mut_ptr() as *mut c_char, buf.len() as u32);
        }
        CStr::from_bytes_until_nul(&buf).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    }

    pub fn application_property_string(&self, key: &str, property: u32) -> String {
        let key_c = CString::new(key).unwrap();
        read_string(|buf, size| unsafe {
            let f: unsafe extern "C" fn(*const c_char, u32, *mut c_char, u32, *mut i32) -> u32 =
                self.0.f(tables::applications::GET_APPLICATION_PROPERTY_STRING);
            let mut error = 0;
            f(key_c.as_ptr(), property, buf, size, &mut error)
        })
    }
}

pub struct RenderModels<'s>(Table<'s>);

impl RenderModels<'_> {
    pub fn component_state(&self, model: &str, component: &str, state: &ControllerState, mode: &ControllerModeState)
                           -> Option<ComponentState> {
        let (model_c, component_c) = (CString::new(model).unwrap(), CString::new(component).unwrap());
        let mut result = ComponentState::default();
        let ok = unsafe {
            let f: unsafe extern "C" fn(*const c_char, *const c_char, *const ControllerState, *const ControllerModeState,
                                        *mut ComponentState) -> bool = self.0.f(tables::render_models::GET_COMPONENT_STATE);
            f(model_c.as_ptr(), component_c.as_ptr(), state, mode, &mut result)
        };
        ok.then_some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    /// The structures are laid out as pyopenvr's ctypes ones (tables::LAYOUTS)
    #[test]
    fn layouts_match_pyopenvr() {
        let ours: &[(&str, usize, Vec<usize>)] = &[
            ("HmdMatrix34_t", size_of::<HmdMatrix34>(), vec![0]),
            ("TrackedDevicePose_t", size_of::<TrackedDevicePose>(), vec![
                offset_of!(TrackedDevicePose, device_to_absolute_tracking), offset_of!(TrackedDevicePose, velocity),
                offset_of!(TrackedDevicePose, angular_velocity), offset_of!(TrackedDevicePose, tracking_result),
                offset_of!(TrackedDevicePose, pose_is_valid), offset_of!(TrackedDevicePose, device_is_connected)]),
            ("VRControllerState_t", size_of::<ControllerState>(), vec![
                offset_of!(ControllerState, packet_num), offset_of!(ControllerState, button_pressed),
                offset_of!(ControllerState, button_touched), offset_of!(ControllerState, axis)]),
            ("VREvent_t", size_of::<Event>(), vec![
                offset_of!(Event, event_type), offset_of!(Event, tracked_device_index),
                offset_of!(Event, event_age_seconds), offset_of!(Event, data)]),
            ("Texture_t", size_of::<Texture>(), vec![
                offset_of!(Texture, handle), offset_of!(Texture, texture_type), offset_of!(Texture, color_space)]),
            ("VRTextureBounds_t", size_of::<TextureBounds>(), vec![0, 4, 8, 12]),
            ("VROverlayIntersectionParams_t", size_of::<IntersectionParams>(), vec![
                offset_of!(IntersectionParams, source), offset_of!(IntersectionParams, direction), offset_of!(IntersectionParams, origin)]),
            ("VROverlayIntersectionResults_t", size_of::<IntersectionResults>(), vec![
                offset_of!(IntersectionResults, point), offset_of!(IntersectionResults, normal),
                offset_of!(IntersectionResults, uvs), offset_of!(IntersectionResults, distance)]),
            ("RenderModel_ComponentState_t", size_of::<ComponentState>(), vec![
                offset_of!(ComponentState, tracking_to_component_render_model),
                offset_of!(ComponentState, tracking_to_component_local), offset_of!(ComponentState, properties)]),
            ("RenderModel_ControllerMode_State_t", size_of::<ControllerModeState>(), vec![0]),
        ];
        for (name, size, offsets) in ours {
            let (_, expected_size, fields) = tables::LAYOUTS.iter().find(|l| l.0 == *name).unwrap();
            assert_eq!(size, expected_size, "{name} size");
            let expected: Vec<usize> = fields.iter().map(|f| f.1).collect();
            assert_eq!(offsets, &expected, "{name} offsets");
        }
    }
}

/// IVRInput_010 (SteamVR Input; not in pyopenvr's tables above): the indices of `VR_IVRInput_FnTable`
/// in openvr_capi.h of OpenVR 1.26.7, the version of openvr_api.dll
pub mod input {
    pub const VERSION: &str = "IVRInput_010";
    pub const LEN: usize = 32;
    pub const SET_ACTION_MANIFEST_PATH: usize = 0;
    pub const GET_ACTION_SET_HANDLE: usize = 1;
    pub const GET_ACTION_HANDLE: usize = 2;
    pub const GET_INPUT_SOURCE_HANDLE: usize = 3;
    pub const UPDATE_ACTION_STATE: usize = 4;
    pub const GET_DIGITAL_ACTION_DATA: usize = 5;
    pub const GET_ANALOG_ACTION_DATA: usize = 6;
    pub const OPEN_BINDING_UI: usize = 30;
    /// An action set at a priority in this range is overlay-global: what it binds reaches no app
    /// below it (the game) while it is active
    pub const OVERLAY_GLOBAL_PRIORITY_MIN: i32 = 0x0100_0000;
    pub const OVERLAY_GLOBAL_PRIORITY_MAX: i32 = 0x01FF_FFFF;
}

/// VRActiveActionSet_t
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ActiveActionSet {
    pub action_set: u64,
    pub restricted_to_device: u64,
    pub secondary_action_set: u64,
    pub padding: u32,
    pub priority: i32,
}

/// InputDigitalActionData_t
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct DigitalActionData {
    pub active: bool,
    pub active_origin: u64,
    pub state: bool,
    pub changed: bool,
    pub update_time: f32,
}

/// InputAnalogActionData_t
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct AnalogActionData {
    pub active: bool,
    pub active_origin: u64,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub delta_x: f32,
    pub delta_y: f32,
    pub delta_z: f32,
    pub update_time: f32,
}

pub struct Input<'s>(Table<'s>);

fn input_error(code: i32, what: &str) -> Result<(), Error> {
    if code == 0 { Ok(()) } else { Err(err(code, what)) }
}

impl Input<'_> {
    /// This process's controller bindings opened in SteamVR on the desktop (IVRInput_010). Ok only
    /// says the request was taken, not that a window showed
    pub fn open_binding_ui(&self) -> Result<(), Error> {
        let code = unsafe {
            let f: unsafe extern "system" fn(*const c_char, u64, u64, bool) -> i32 = self.0.f(input::OPEN_BINDING_UI);
            f(std::ptr::null(), 0, 0, true)
        };
        input_error(code, "OpenBindingUI")
    }

    /// The app's actions (the action manifest, a JSON file with the default bindings beside it)
    pub fn set_action_manifest_path(&self, path: &std::path::Path) -> Result<(), Error> {
        let path = CString::new(path.to_string_lossy().into_owned()).map_err(|_| err(-1, "manifest path"))?;
        let code = unsafe {
            let f: unsafe extern "C" fn(*const c_char) -> i32 = self.0.f(input::SET_ACTION_MANIFEST_PATH);
            f(path.as_ptr())
        };
        input_error(code, "SetActionManifestPath")
    }

    fn handle(&self, index: usize, name: &str) -> Result<u64, Error> {
        let name = CString::new(name).map_err(|_| err(-1, "action name"))?;
        let mut handle = 0u64;
        let code = unsafe {
            let f: unsafe extern "C" fn(*const c_char, *mut u64) -> i32 = self.0.f(index);
            f(name.as_ptr(), &mut handle)
        };
        input_error(code, "GetActionHandle").map(|_| handle)
    }

    /// A device by its path ("/user/hand/left"): an action set or an action's data restricted to it
    pub fn input_source_handle(&self, path: &str) -> Result<u64, Error> {
        self.handle(input::GET_INPUT_SOURCE_HANDLE, path)
    }

    pub fn action_set_handle(&self, name: &str) -> Result<u64, Error> {
        self.handle(input::GET_ACTION_SET_HANDLE, name)
    }

    pub fn action_handle(&self, name: &str) -> Result<u64, Error> {
        self.handle(input::GET_ACTION_HANDLE, name)
    }

    /// Once a frame: the action sets active now (none: the app's bindings let go)
    pub fn update_action_state(&self, sets: &mut [ActiveActionSet]) -> Result<(), Error> {
        let code = unsafe {
            let f: unsafe extern "C" fn(*mut ActiveActionSet, u32, u32) -> i32 = self.0.f(input::UPDATE_ACTION_STATE);
            f(sets.as_mut_ptr(), size_of::<ActiveActionSet>() as u32, sets.len() as u32)
        };
        input_error(code, "UpdateActionState")
    }

    /// `device`: from that device only (an input source handle), 0: any
    pub fn digital_action_data(&self, action: u64, device: u64) -> Result<DigitalActionData, Error> {
        let mut data = DigitalActionData::default();
        let code = unsafe {
            let f: unsafe extern "C" fn(u64, *mut DigitalActionData, u32, u64) -> i32 = self.0.f(input::GET_DIGITAL_ACTION_DATA);
            f(action, &mut data, size_of::<DigitalActionData>() as u32, device)
        };
        input_error(code, "GetDigitalActionData").map(|_| data)
    }

    pub fn analog_action_data(&self, action: u64, device: u64) -> Result<AnalogActionData, Error> {
        let mut data = AnalogActionData::default();
        let code = unsafe {
            let f: unsafe extern "C" fn(u64, *mut AnalogActionData, u32, u64) -> i32 = self.0.f(input::GET_ANALOG_ACTION_DATA);
            f(action, &mut data, size_of::<AnalogActionData>() as u32, device)
        };
        input_error(code, "GetAnalogActionData").map(|_| data)
    }
}

#[cfg(test)]
mod input_layout_tests {
    use super::*;

    #[test]
    fn binding_ui_uses_the_current_process_and_desktop_and_propagates_errors() {
        static ARGS: Mutex<Option<(bool, u64, u64, bool)>> = Mutex::new(None);
        unsafe extern "system" fn open(key: *const c_char, device: u64, set: u64, desktop: bool) -> i32 {
            *ARGS.lock().unwrap() = Some((key.is_null(), device, set, desktop));
            0
        }
        unsafe extern "system" fn fail(_: *const c_char, _: u64, _: u64, _: bool) -> i32 { 3 }
        // a table of our own: no DLL nor session
        let mut functions = [0usize; input::LEN];
        functions[input::OPEN_BINDING_UI] = open as *const () as usize;
        let call = |functions: &[usize]| Input(Table { functions: functions.as_ptr(), _session: std::marker::PhantomData::<&Session> }).open_binding_ui();
        assert!(call(&functions).is_ok());
        assert_eq!(*ARGS.lock().unwrap(), Some((true, 0, 0, true)));
        functions[input::OPEN_BINDING_UI] = fail as *const () as usize;
        assert_eq!(call(&functions).unwrap_err().code, 3);
    }

    /// The sizes openvr_capi.h makes them (pack 8 on Windows)
    #[test]
    fn input_structures_have_the_sdk_layout() {
        assert_eq!(size_of::<ActiveActionSet>(), 32);
        assert_eq!(size_of::<DigitalActionData>(), 24);
        assert_eq!(std::mem::offset_of!(DigitalActionData, state), 16);
        assert_eq!(size_of::<AnalogActionData>(), 48);
        assert_eq!(std::mem::offset_of!(AnalogActionData, x), 16);
    }
}

#[cfg(test)]
mod process_tests {
    use super::ProcessWatch;

    #[test]
    fn a_watched_process_is_seen_to_end() {
        assert!(ProcessWatch::find("no-such-process-0a9f3c.exe").is_none());
        let mut child = std::process::Command::new("cmd").args(["/c", "ping -n 30 127.0.0.1 >nul"]).spawn().unwrap();
        let watch = ProcessWatch::open(child.id()).unwrap();
        assert!(!watch.exited());
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(watch.exited());
    }
}

#[cfg(test)]
mod session_tests {
    use super::fake::{Setup, SteamVr};
    use super::*;

    const BACKGROUND: ApplicationType = ApplicationType::Background;

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let started = Instant::now();
        while !done() {
            assert!(started.elapsed() < Duration::from_secs(10), "{what} did not come");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Whoever holds it, all are told; nothing is cut off, and no one connects before the server ended
    #[test]
    fn a_quit_is_told_to_every_holder_and_the_next_steamvr_is_joined() {
        let steam = SteamVr::start(Setup::default());
        let ocr = acquire(BACKGROUND, "OCR").unwrap();
        let overlay = acquire(BACKGROUND, "overlay").unwrap();
        assert_eq!(steam.inits(), 1);
        assert!(!ocr.quitting() && !is_quitting());

        steam.quit();
        until("the quit", || ocr.quitting());
        assert!(overlay.quitting() && is_quitting());
        assert!(acquire(BACKGROUND, "OCR").is_err());
        assert!(acquire_existing("paste").is_none());
        // one still in use: the connection stays, its calls too
        drop(ocr);
        assert!(steam.connected());
        assert_eq!(overlay.system().unwrap().dxgi_output_info(), 0);
        drop(overlay);
        assert!(!steam.connected());

        // its server shuts down: not back into it
        assert!(acquire(BACKGROUND, "OCR").is_err());
        assert!(is_quitting());
        assert_eq!(steam.inits(), 1);
        steam.end();
        assert!(!is_quitting());
        assert_eq!(acquire(BACKGROUND, "OCR").err().unwrap().code, 121);
        steam.restart();
        let next = acquire(BACKGROUND, "OCR").unwrap();
        std::thread::sleep(QUIT_POLL * 3);
        assert!(!next.quitting());
        drop(next);
        assert!(acquire(BACKGROUND, "OCR").is_ok());
        assert_eq!(steam.wrong(), [""; 0]);
    }

    /// The quit comes as the last holder lets go for its own reason (the overlay turned off)
    #[test]
    fn a_quit_beside_the_last_release_is_not_missed() {
        let steam = SteamVr::start(Setup::default());
        for wait in 0..20 {
            let session = acquire(BACKGROUND, "overlay").unwrap();
            steam.quit();
            std::thread::sleep(Duration::from_millis(wait * 3));
            drop(session);
            assert!(!steam.connected());
            assert!(is_quitting(), "after {} ms", wait * 3);
            assert!(acquire(BACKGROUND, "OCR").is_err());
            steam.restart();
        }
        assert_eq!(steam.wrong(), [""; 0]);
    }

    /// The actions are given before any event is read, whoever connects first, tried again after a
    /// timeout; that long, no one but those who want to connect waits
    #[test]
    fn the_actions_are_registered_before_events_are_read() {
        let register = Duration::from_millis(700);
        let steam = SteamVr::start(Setup { register, register_errors: [7].into(), ..Setup::default() });
        let started = Instant::now();
        let connecting = std::thread::spawn(|| acquire(BACKGROUND, "OCR").unwrap());
        until("the registration", || steam.registrations() == 1);
        let asked = Instant::now();
        assert!(acquire_existing("paste").is_none());
        assert!(!is_quitting() && !is_active());
        assert!(asked.elapsed() < register, "{:?}", asked.elapsed());
        let session = connecting.join().unwrap();
        assert!(started.elapsed() > register * 2);
        assert_eq!((steam.registrations(), session.actions_registered()), (2, Ok(())));
        // the overlay beside it: the same connection, its actions there already
        assert_eq!(acquire(BACKGROUND, "overlay").unwrap().actions_registered(), Ok(()));
        assert_eq!(steam.registrations(), 2);
        std::thread::sleep(QUIT_POLL * 3);
        drop(session);
        assert_eq!(steam.wrong(), [""; 0]);
    }

    #[test]
    fn a_connection_stands_without_its_actions_and_a_dead_server_ends_their_registration() {
        let steam = SteamVr::start(Setup { register_errors: [4].into(), ..Setup::default() });
        let session = acquire(BACKGROUND, "OCR").unwrap();
        assert_eq!(session.actions_registered().unwrap_err().code, 4);
        assert!(session.system().is_ok() && !session.quitting());
        drop(session);
        assert_eq!(steam.wrong(), [""; 0]);
        drop(steam);

        let steam = SteamVr::start(Setup { register_errors: [7, 7].into(), ..Setup::default() });
        let connecting = std::thread::spawn(|| acquire(BACKGROUND, "OCR").unwrap());
        until("the registration", || steam.registrations() == 1);
        steam.end();
        let session = connecting.join().unwrap();
        assert_eq!((steam.registrations(), session.actions_registered().unwrap_err().code), (1, 7));
        until("the server's end", || session.quitting());
        drop(session);
        assert_eq!(steam.wrong(), [""; 0]);
    }

    /// Another holder (the OCR capture) keeps the session while its vrserver is killed: the overlay's
    /// next acquire, a borrower and the holder's own calls get nothing of the dead connection
    #[test]
    fn a_session_to_an_ended_server_is_not_handed_out() {
        let steam = SteamVr::start(Setup::default());
        let holder = acquire(BACKGROUND, "OCR").unwrap();
        drop(acquire(BACKGROUND, "overlay").unwrap());
        drop(acquire_existing("paste").unwrap());
        assert!(holder.system().is_ok());

        steam.end();
        assert!(acquire(BACKGROUND, "overlay").is_err());
        assert!(acquire_existing("paste").is_none());
        assert!(holder.system().is_err());
        until("the server's end", || holder.quitting());
        steam.restart();
        assert!(acquire(BACKGROUND, "overlay").is_err(), "the dead connection is still held");
        drop(holder);
        // SteamVR runs again: joined at once
        assert!(!acquire(BACKGROUND, "overlay").unwrap().quitting());
        assert_eq!(steam.wrong(), [""; 0]);
    }

    static LINES: Mutex<Vec<String>> = Mutex::new(vec![]);

    fn logged(text: &str) -> bool {
        LINES.lock().unwrap().iter().any(|line| line.contains(text))
    }

    /// The vrserver of a SteamVR that quit hangs: logged once, and the next SteamVR is joined beside it
    #[test]
    fn a_server_that_does_not_end_is_logged_and_the_next_steamvr_is_joined() {
        set_log(|line| LINES.lock().unwrap().push(line));
        let steam = SteamVr::start(Setup::default());
        let session = acquire(BACKGROUND, "OCR").unwrap();
        steam.quit();
        until("the quit", || session.quitting());
        drop(session);
        until("the line", || logged("SteamVR (vrserver) が終わっていません"));
        assert!(is_quitting() && acquire(BACKGROUND, "OCR").is_err());

        steam.restart_beside();
        assert!(!is_quitting());
        let session = acquire(BACKGROUND, "OCR").unwrap();
        std::thread::sleep(QUIT_POLL * 3);
        assert!(!session.quitting());
        // the one watched is the new one
        steam.end();
        until("the new server's end", || session.quitting());
        drop(session);
        assert_eq!(LINES.lock().unwrap().iter().filter(|line| line.contains("SteamVR (vrserver) が終わっていません")).count(), 1);
        assert_eq!(steam.wrong(), [""; 0]);
    }

    /// A VR_Shutdown that does not return in time is logged; whoever asks if SteamVR quits does not wait for it
    #[test]
    fn a_slow_shutdown_is_logged() {
        set_log(|line| LINES.lock().unwrap().push(line));
        let steam = SteamVr::start(Setup { shutdown: Duration::from_secs(4), ..Setup::default() });
        let session = acquire(BACKGROUND, "OCR").unwrap();
        steam.quit();
        until("the quit", || session.quitting());
        let letting_go = std::thread::spawn(|| drop(session));
        std::thread::sleep(Duration::from_millis(100));
        let asked = Instant::now();
        assert!(is_quitting() && acquire(BACKGROUND, "OCR").is_err() && acquire_existing("paste").is_none());
        assert!(asked.elapsed() < Duration::from_secs(2), "{:?}", asked.elapsed());
        until("the line", || logged("(VR_Shutdown) が終わっていません"));
        assert!(steam.connected());
        letting_go.join().unwrap();
        assert!(!steam.connected());
        assert_eq!(steam.wrong(), [""; 0]);
    }

    /// A holder that does not let go in time is named, and the connection is not shut under it
    #[test]
    fn a_late_holder_is_logged_and_not_cut_off() {
        set_log(|line| LINES.lock().unwrap().push(line));
        let steam = SteamVr::start(Setup::default());
        let late = acquire(BACKGROUND, "a late part").unwrap();
        drop(acquire(BACKGROUND, "a quick part").unwrap());
        steam.quit();
        until("the late holder's name", || logged("まだ離していません: a late part"));
        assert!(steam.connected());
        assert!(late.system().is_ok());
        drop(late);
        assert!(!steam.connected());
        assert!(logged("a late part が離しました"));
        assert_eq!(steam.wrong(), [""; 0]);
    }
}
