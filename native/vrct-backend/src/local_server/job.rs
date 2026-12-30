//! Create the server inside its kill-on-close job. Assigning a running (or suspended)
//! process afterwards leaves a window in which the backend can die and orphan it.
use anyhow::{ensure, Context, Result};
use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::mem::{size_of, size_of_val};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::ExitStatusExt;
use std::path::Path;
use std::process::ExitStatus;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::JobObjects::{
    CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess, GetProcessIoCounters, InitializeProcThreadAttributeList, IO_COUNTERS,
    UpdateProcThreadAttribute, WaitForSingleObject, CREATE_NO_WINDOW, EXTENDED_STARTUPINFO_PRESENT, INFINITE,
    PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST, STARTF_USESTDHANDLES,
    STARTUPINFOEXW,
};

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn kill_on_close_job() -> Result<OwnedHandle> {
    unsafe {
        let raw = CreateJobObjectW(null(), null());
        if raw.is_null() { return Err(io::Error::last_os_error()).context("CreateJobObjectW"); }
        let job = OwnedHandle::from_raw_handle(raw);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        check(SetInformationJobObject(raw, JobObjectExtendedLimitInformation, (&raw const limits).cast(),
                                      size_of_val(&limits) as u32)).context("SetInformationJobObject")?;
        Ok(job)
    }
}

// The pointers installed by UpdateProcThreadAttribute must outlive this list.
struct SpawnAttributes(Vec<usize>);

impl SpawnAttributes {
    fn new() -> io::Result<Self> {
        let mut bytes = 0;
        unsafe { InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut bytes) };
        if bytes == 0 { return Err(io::Error::last_os_error()); }
        let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        check(unsafe { InitializeProcThreadAttributeList(storage.as_mut_ptr().cast(), 2, 0, &mut bytes) })?;
        Ok(Self(storage))
    }
}

impl Drop for SpawnAttributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast()) };
    }
}

fn wide(value: &OsStr) -> Result<Vec<u16>> {
    let mut units: Vec<_> = value.encode_wide().collect();
    ensure!(!units.contains(&0), "embedded NUL in server path or arguments");
    units.push(0);
    Ok(units)
}

// Quote a single argv entry for the Windows C runtime, including backslashes
// immediately before a quote or the end of the argument.
fn append_arg(line: &mut Vec<u16>, arg: &str) {
    let slash = u16::from(b'\\');
    let quote = u16::from(b'"');
    line.extend([u16::from(b' '), quote]);
    let mut slashes = 0;
    for c in arg.encode_utf16() {
        if c == slash {
            slashes += 1;
            continue;
        }
        line.extend(std::iter::repeat_n(slash, if c == quote { 2 * slashes + 1 } else { slashes }));
        line.push(c);
        slashes = 0;
    }
    line.extend(std::iter::repeat_n(slash, 2 * slashes));
    line.push(quote);
}

pub(super) struct ServerProcess {
    process: OwnedHandle,
    job: OwnedHandle,
    pub(super) pid: u32,
}

impl ServerProcess {
    pub(super) fn spawn(exe: &Path, args: impl Iterator<Item = String>, log: File, directory: Option<&Path>) -> Result<Self> {
        let exe = std::path::absolute(exe)?;
        let directory = std::path::absolute(directory.or_else(|| exe.parent()).context("server directory")?)?;
        let directory = wide(directory.as_os_str())?;
        let image = wide(exe.as_os_str())?;
        let mut line = vec![u16::from(b'"')];
        line.extend_from_slice(&image[..image.len() - 1]);
        line.push(u16::from(b'"'));
        for arg in args {
            ensure!(!arg.contains('\0'), "embedded NUL in server argument");
            append_arg(&mut line, &arg);
        }
        line.push(0);

        let job = kill_on_close_job()?;
        let jobs = [job.as_raw_handle()];
        let stdin = File::open("NUL")?;
        let stdio = [stdin.as_raw_handle(), log.as_raw_handle()];
        let mut attrs = SpawnAttributes::new()?;
        let list = attrs.0.as_mut_ptr().cast();
        unsafe {
            for handle in stdio {
                check(SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT))?;
            }
            for (attribute, handles) in [(PROC_THREAD_ATTRIBUTE_JOB_LIST, jobs.as_slice()),
                                         (PROC_THREAD_ATTRIBUTE_HANDLE_LIST, stdio.as_slice())] {
                check(UpdateProcThreadAttribute(list, 0, attribute as usize, handles.as_ptr().cast(),
                                                size_of_val(handles), null_mut(), null()))?;
            }
            let mut startup = STARTUPINFOEXW::default();
            startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            startup.StartupInfo.hStdInput = stdio[0];
            startup.StartupInfo.hStdOutput = stdio[1];
            startup.StartupInfo.hStdError = stdio[1];
            startup.lpAttributeList = list;
            let mut child = PROCESS_INFORMATION::default();
            check(CreateProcessW(image.as_ptr(), line.as_mut_ptr(), null(), null(), 1,
                                 CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT, null(), directory.as_ptr(),
                                 &startup.StartupInfo, &mut child)).context("CreateProcessW with server job")?;
            drop(OwnedHandle::from_raw_handle(child.hThread));
            Ok(Self { process: OwnedHandle::from_raw_handle(child.hProcess), job, pid: child.dwProcessId })
        }
    }

    pub(super) fn bytes_read(&self) -> Option<u64> {
        let mut counters = IO_COUNTERS::default();
        let ok = unsafe { GetProcessIoCounters(self.process.as_raw_handle(), &mut counters) };
        (ok != 0).then_some(counters.ReadTransferCount)
    }

    pub(super) fn try_wait(&self) -> io::Result<Option<ExitStatus>> {
        let process: HANDLE = self.process.as_raw_handle();
        unsafe {
            match WaitForSingleObject(process, 0) {
                WAIT_TIMEOUT => Ok(None),
                WAIT_OBJECT_0 => {
                    let mut code = 0;
                    check(GetExitCodeProcess(process, &mut code))?;
                    Ok(Some(ExitStatus::from_raw(code)))
                }
                _ => Err(io::Error::last_os_error()),
            }
        }
    }
}

impl Drop for ServerProcess {
    fn drop(&mut self) {
        unsafe {
            if TerminateJobObject(self.job.as_raw_handle(), 1) != 0 {
                WaitForSingleObject(self.process.as_raw_handle(), INFINITE);
            }
        }
    }
}
