//! A local HTTP server VRCT starts and owns as a child process (speech.cpp and llama.cpp): a free port on 127.0.0.1, started without a window, put in a Windows job object
//! so that it dies with VRCT whatever way VRCT ends, and waited for until its health URL answers 200.
use anyhow::{anyhow, bail, Context, Result};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Between two asks of the health URL
const POLL_INTERVAL: Duration = Duration::from_millis(100);
/// One ask of the health URL
const ASK_TIMEOUT: Duration = Duration::from_secs(2);
/// A GPU's first run compiles its kernels
const SPEECH_READY_TIMEOUT: Duration = Duration::from_secs(120);
pub(crate) const LLAMA_READY_TIMEOUT: Duration = Duration::from_secs(120);

pub struct LocalServer {
    child: Child,
    /// the job object's handle (an integer: a raw handle would make this not `Send`)
    job: usize,
    port: u16,
}

/// A job object that kills its processes when its last handle closes, with `child` in it
fn kill_on_close_job(child: &Child) -> Result<usize> {
    unsafe {
        let job: HANDLE = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return Err(std::io::Error::last_os_error()).context("CreateJobObjectW");
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let done = SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const info).cast(),
                                           std::mem::size_of_val(&info) as u32) != 0
            && AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE) != 0;
        if !done {
            let e = std::io::Error::last_os_error();
            CloseHandle(job);
            return Err(e).context("job object");
        }
        Ok(job as usize)
    }
}

/// The status of `GET http://127.0.0.1:<port><path>` over a plain connection (the system proxy is
/// not involved), None when it cannot be asked
fn http_status(port: u16, path: &str) -> Option<u16> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&addr, ASK_TIMEOUT).ok()?;
    stream.set_read_timeout(Some(ASK_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(ASK_TIMEOUT)).ok()?;
    stream.write_all(format!("GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").as_bytes()).ok()?;
    // "HTTP/1.x NNN"
    let mut head = [0u8; 12];
    stream.read_exact(&mut head).ok()?;
    std::str::from_utf8(&head).ok()?.strip_prefix("HTTP/1.")?.get(2..)?.trim().parse().ok()
}

impl LocalServer {
    /// Starts `exe` with `args` (`{port}` replaced by a free port; the working folder is the exe's),
    /// its output appended to `log`, and returns once `GET <health_path>` answers 200. An error when
    /// the process ends first (with its exit status) or does not answer within `ready_timeout` (then
    /// it is killed).
    pub fn start(exe: &Path, args: &[String], health_path: &str, ready_timeout: Duration, log: &Path) -> Result<LocalServer> {
        Self::start_while(exe, args, health_path, ready_timeout, log, &|| true)
    }

    fn start_while(exe: &Path, args: &[String], health_path: &str, ready_timeout: Duration, log: &Path,
                   wanted: &dyn Fn() -> bool) -> Result<LocalServer> {
        anyhow::ensure!(wanted(), "server start cancelled");
        // ponytail: another process may take the port between here and the server's bind; the server then ends and the error says so
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).context("find a free port")?.local_addr()?.port();
        if let Some(parent) = log.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let log_file = std::fs::OpenOptions::new().create(true).append(true).open(log).with_context(|| log.display().to_string())?;
        let child = Command::new(exe)
            .args(args.iter().map(|a| a.replace("{port}", &port.to_string())))
            .current_dir(exe.parent().unwrap_or(Path::new(".")))
            .stdin(Stdio::null())
            .stdout(log_file.try_clone()?)
            .stderr(log_file)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .with_context(|| format!("start {}", exe.display()))?;
        // from here on a failure drops `server`, which kills the child
        let mut server = LocalServer { child, job: 0, port };
        server.job = kill_on_close_job(&server.child)?;
        let deadline = Instant::now() + ready_timeout;
        loop {
            anyhow::ensure!(wanted(), "server start cancelled");
            if let Some(status) = server.child.try_wait()? {
                bail!("{} ended before it was ready ({status})", exe.display());
            }
            if http_status(port, health_path) == Some(200) {
                return Ok(server);
            }
            if Instant::now() >= deadline {
                bail!("{} was not ready within {}s", exe.display(), ready_timeout.as_secs());
            }
            std::thread::sleep(POLL_INTERVAL);
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// The OpenAI-compatible API's base URL
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }

    /// false once the process has ended
    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// The process id (to see that it is gone)
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn stop(self) {}
}

impl Drop for LocalServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if self.job != 0 {
            unsafe { CloseHandle(self.job as HANDLE) };
        }
    }
}

/// speech.cpp's `serve` of the GGUF `model` on a free port, ready to answer /v1/audio/transcriptions.
/// `device` is speech.cpp's `--device` ("auto": the first GPU, else the CPU; "cpu").
pub fn start_speech_server(exe: &Path, model: &Path, device: &str, log: &Path) -> Result<LocalServer> {
    // ponytail: 4 threads, measured with VRChat running (it cut the worst-case delay); a CPU with fewer
    // performance cores gains nothing from more, a setting only if a machine shows otherwise
    let args = ["serve".to_string(), model.to_string_lossy().into_owned(), "--port".into(), "{port}".into(), "--device".into(),
                device.into(), "--threads".into(), "4".into()];
    LocalServer::start(exe, &args, "/health", SPEECH_READY_TIMEOUT, log).map_err(|e| anyhow!("speech.cpp server: {e:#}"))
}

fn llama_device_args(device: &str) -> &'static [&'static str] {
    if device == "cpu" {
        &["-ngl", "0", "--device", "none"]
    } else {
        // ponytail: let Vulkan pick the GPU. CT2 and Vulkan indices can differ on multi-GPU
        // systems. To pin an adapter, match hardware IDs and pass the matched llama --device.
        &["-ngl", "999"]
    }
}

pub fn start_llama_server(exe: &Path, model: &Path, device: &str, log: &Path, wanted: &dyn Fn() -> bool) -> Result<LocalServer> {
    let mut args = vec!["-m".into(), model.to_string_lossy().into_owned()];
    args.extend(["--host", "127.0.0.1", "--port", "{port}", "-c", "4096", "--threads", "4", "--no-webui"].map(String::from));
    args.extend(llama_device_args(device).iter().copied().map(String::from));
    LocalServer::start_while(exe, &args, "/health", LLAMA_READY_TIMEOUT, log, wanted).context("llama.cpp server")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_compute_device_selects_llama_offload() {
        assert_eq!(llama_device_args("cpu"), ["-ngl", "0", "--device", "none"]);
        for gpu in ["cuda", "amd"] {
            assert_eq!(llama_device_args(gpu), ["-ngl", "999"]);
        }
    }
}
