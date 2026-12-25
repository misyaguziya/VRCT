//! VRCT-sidecar: the backend the UI starts (mainloop.py), as a process of its own. Requests come on
//! stdin, answers and pushes go to stdout (stdio.rs); nothing is written to stderr (the UI takes any
//! line there for a fatal error).
mod stdio;

use anyhow::Result;
use std::time::Duration;
use vrct_backend::app::Backend;
use vrct_backend::config::executable_dir;
use vrct_backend::{ipc, logs, platform};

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
    stdio::start_receiver(stdio::PolledStdin::new(), backend.clone(), output);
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
