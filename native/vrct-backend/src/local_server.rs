//! A local HTTP server VRCT starts and owns as a child process (whisper.cpp, speech.cpp and llama.cpp): a free port on 127.0.0.1, started without a window, put in a Windows job object
//! so that it dies with VRCT whatever way VRCT ends, and waited for until its health URL answers 200.
mod job;

use anyhow::{anyhow, bail, Context, Result};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};
use job::ServerProcess;

/// Between two asks of the health URL
const POLL_INTERVAL: Duration = Duration::from_millis(100);
/// One ask of the health URL
const ASK_TIMEOUT: Duration = Duration::from_secs(2);
/// A GPU's first run compiles its kernels
const SPEECH_READY_TIMEOUT: Duration = Duration::from_secs(120);
// A 3 GB GGML file can take several minutes to load on a busy disk. Time out a stalled
// Whisper child separately from the absolute limit on one startup attempt.
pub(crate) const WHISPER_READY_LIMIT: Duration = Duration::from_secs(30 * 60);
pub(crate) const LLAMA_READY_TIMEOUT: Duration = Duration::from_secs(120);

pub struct LocalServer {
    child: ServerProcess,
    port: u16,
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
        Self::start_while(exe, args, health_path, ready_timeout, log, &|| true, None, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn start_while(exe: &Path, args: &[String], health_path: &str, ready_timeout: Duration, log: &Path,
                   wanted: &dyn Fn() -> bool, max_read_idle: Option<Duration>, directory: Option<&Path>) -> Result<LocalServer> {
        anyhow::ensure!(wanted(), "server start cancelled");
        // ponytail: another process may take the port between here and the server's bind; the server then ends and the error says so
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).context("find a free port")?.local_addr()?.port();
        if let Some(parent) = log.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let log_file = std::fs::OpenOptions::new().create(true).append(true).open(log).with_context(|| log.display().to_string())?;
        let port_arg = port.to_string();
        let child = ServerProcess::spawn(exe, args.iter().map(|a| a.replace("{port}", &port_arg)), log_file, directory)
            .with_context(|| format!("start {}", exe.display()))?;
        let server = LocalServer { child, port };
        let deadline = Instant::now() + ready_timeout;
        let mut last_read = (0, Instant::now());
        loop {
            anyhow::ensure!(wanted(), "server start cancelled");
            if let Some(status) = server.child.try_wait()? {
                bail!("{} ended before it was ready ({status})", exe.display());
            }
            if http_status(port, health_path) == Some(200) {
                return Ok(server);
            }
            if let Some(idle_limit) = max_read_idle {
                let bytes = server.child.bytes_read().unwrap_or(last_read.0);
                if bytes.saturating_sub(last_read.0) >= 1024 * 1024 {
                    last_read = (bytes, Instant::now());
                } else if last_read.1.elapsed() >= idle_limit {
                    bail!("{} was not ready and made no read progress for {}s", exe.display(), idle_limit.as_secs());
                }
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
        format!("{}/v1", self.origin())
    }

    pub fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// false once the process has ended
    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// The process id (to see that it is gone)
    pub fn pid(&self) -> u32 {
        self.child.pid
    }

    pub fn stop(self) {}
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

/// whisper-server v1.9.6 serves a single GGML model. The executable and its ggml DLLs are isolated.
pub(crate) fn start_whisper_server(exe: &Path, model: &Path, device: &str, log: &Path,
                                   wanted: &dyn Fn() -> bool) -> Result<LocalServer> {
    let mut args = vec!["-m".into(), model.to_string_lossy().into_owned()];
    args.extend(["--host", "127.0.0.1", "--port", "{port}", "--threads", "4", "--beam-size", "5",
                 "--no-timestamps", "--suppress-nst"].map(String::from));
    if device != "cpu" {
        match LocalServer::start_while(exe, &args, "/health", WHISPER_READY_LIMIT, log, wanted, Some(SPEECH_READY_TIMEOUT), None) {
            Ok(server) => return Ok(server),
            Err(e) if wanted() => crate::ipc::log(format!("whisper.cpp GPU startup failed; trying CPU: {e:#}")),
            Err(e) => return Err(e),
        }
    }
    args.push("--no-gpu".into());
    LocalServer::start_while(exe, &args, "/health", WHISPER_READY_LIMIT, log, wanted, Some(SPEECH_READY_TIMEOUT), None)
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
    LocalServer::start_while(exe, &args, "/health", LLAMA_READY_TIMEOUT, log, wanted, None, None).context("llama.cpp server")
}

pub(crate) fn start_nllb_server(dir: &Path, model: &Path, device: &str, log: &Path, wanted: &dyn Fn() -> bool) -> Result<LocalServer> {
    // nllb-server reads argv and paths through narrow Win32/CRT APIs. Give it the
    // catalog's ASCII file name and let CreateProcessW set the model directory.
    let model_dir = model.parent().context("NLLB model directory")?;
    let filename = model.file_name().and_then(|name| name.to_str()).filter(|name| name.is_ascii()).context("NLLB model filename")?;
    let mut args = vec!["-m".into(), filename.into()];
    args.extend(["--host", "127.0.0.1", "--port", "{port}", "--threads", "4", "--max-new-tokens", "160",
                 "--request-timeout", "120", "--backend"].map(String::from));
    if device != "cpu" {
        args.push("gpu".into());
        let exe = dir.join("nllb-server.exe");
        match LocalServer::start_while(&exe, &args, "/health", Duration::from_secs(45), log, wanted, None, Some(model_dir)) {
            Ok(server) => return Ok(server),
            Err(e) if wanted() => crate::ipc::log(format!("nllb.cpp Vulkan startup failed; trying CPU: {e:#}")),
            Err(e) => return Err(e),
        }
        args.pop();
    }
    args.push("cpu".into());
    // The Vulkan DLL imports vulkan-1.dll at process startup. A separate CPU build can
    // still start on Windows systems where that DLL is absent.
    let exe = dir.join("cpu/nllb-server.exe");
    LocalServer::start_while(&exe, &args, "/health", Duration::from_secs(70), log, wanted, None, Some(model_dir)).context("nllb.cpp CPU server")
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
