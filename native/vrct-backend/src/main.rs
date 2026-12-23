//! VRCT-sidecar: the backend the UI starts (mainloop.py), as a process of its own. Requests come on
//! stdin, answers and pushes go to stdout (stdio.rs); nothing is written to stderr (the UI takes any
//! line there for a fatal error).
mod stdio;

use anyhow::Result;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use vrct_backend::app::{init, Backend};
use vrct_backend::config::executable_dir;
use vrct_backend::{ipc, logs};

const WATCHDOG_TIMEOUT: Duration = Duration::from_secs(60);
const WATCHDOG_INTERVAL: Duration = Duration::from_secs(20);
/// After the UI stopped feeding the watchdog: the process ends this long after the shutdown began
const WATCHDOG_GRACE: Duration = Duration::from_secs(30);

/// A panic is logged (error.log, and crash_trace.log as faulthandler did), never printed to stderr
fn panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        let backtrace = std::backtrace::Backtrace::force_capture();
        let message = format!("panic in thread {thread}: {info}\n{backtrace}");
        logs::error("panic", &message);
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("crash_trace.log") {
            let _ = writeln!(f, "{message}");
        }
    }));
}

/// Add the installed native libraries to the process DLL search path.
fn add_dll_directory(dir: &std::path::Path) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{AddDllDirectory, SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS};
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
        AddDllDirectory(wide.as_ptr());
    }
}

fn main() -> Result<()> {
    // Physical px in every window API (vrct-overlay's window.rs: the VR panel's size, capture and
    // input). DPI-unaware, Windows would scale them to 96 DPI at any display scale but 100%.
    // A failure is logged once the working directory (where error.log is) is set
    let dpi_error = unsafe {
        use windows_sys::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
        (SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0).then(std::io::Error::last_os_error)
    };
    let local = executable_dir();
    let resources = local.join("_internal");
    add_dll_directory(&resources);
    // config.json, the logs and the weights are beside the executable, as the frozen Python build
    std::env::set_current_dir(&local)?;
    logs::PROCESS.clear();
    panic_hook();
    if let Some(e) = dpi_error {
        logs::error("SetProcessDpiAwarenessContext", &e);
    }
    // the UI is gone when nothing can be written any more
    let output = stdio::Output::start(std::io::stdout(), || std::process::exit(1));
    let messages = output.clone();
    ipc::set_output(move |message| messages.message(message));
    let backend = Backend::open(local, resources)?;
    let app = backend.context.clone();
    let me = app.me();
    let log_panic = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log_panic(info);
        if let Some(app) = me.upgrade() {
            app.model.telemetry.track_panic(info.location().map(|loc| (loc.file(), loc.line())));
        }
    }));
    let watchdog = Arc::<stdio::Watchdog>::default();
    stdio::start_receiver(stdio::PolledStdin::new(), backend.clone(), output, watchdog.clone());

    // escalateShutdown: once; the process ends after the shutdown, or WATCHDOG_GRACE at the latest
    let escalated = Arc::new(AtomicBool::new(false));
    let me = app.me();
    let escalate = move || {
        if escalated.swap(true, Ordering::SeqCst) {
            return;
        }
        std::thread::spawn(|| {
            std::thread::sleep(WATCHDOG_GRACE);
            std::process::exit(1);
        });
        let me = me.clone();
        std::thread::spawn(move || {
            if let Some(app) = me.upgrade() {
                let _ = init::shutdown(&app, None);
            }
            std::process::exit(0);
        });
    };
    watchdog.start(WATCHDOG_TIMEOUT, WATCHDOG_INTERVAL, escalate);
    // an exception out of Controller.init ended the Python process (the UI shows it closed)
    if let Err(e) = backend.initialize() {
        logs::error("init", &format!("{e:#}"));
        ipc::log(format!("Initialization failed: {e:#}"));
        app.model.telemetry.track_error("INIT_FAILED");
        app.model.telemetry.shutdown();
        std::process::exit(1);
    }
    loop {
        std::thread::sleep(Duration::from_secs(1));
    }
}
