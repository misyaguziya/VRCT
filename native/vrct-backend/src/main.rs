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
use vrct_backend::{ipc, logs, platform};

const WATCHDOG_TIMEOUT: Duration = Duration::from_secs(60);
const WATCHDOG_INTERVAL: Duration = Duration::from_secs(20);
/// After the UI stopped feeding the watchdog: the process ends this long after the shutdown began
const WATCHDOG_GRACE: Duration = Duration::from_secs(30);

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

/// _quitApp: the process that started this one (the UI) is ended
fn terminate_parent() {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    let Some(pid) = platform::parent_process_id() else { return };
    unsafe {
        let process = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !process.is_null() {
            TerminateProcess(process, 1);
            CloseHandle(process);
        }
    }
}

fn main() -> Result<()> {
    let local = executable_dir();
    let resources = local.join("_internal");
    add_dll_directory(&resources);
    platform::prepare_process(&local)?;
    // the UI is gone when nothing can be written any more
    let output = stdio::Output::start(std::io::stdout(), || std::process::exit(1));
    let messages = output.clone();
    ipc::set_output(move |message| messages.message(message));
    ipc::set_quit(|| {
        terminate_parent();
        std::process::exit(0);
    });
    let backend = Backend::open(local, resources)?;
    let app = backend.context.clone();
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
