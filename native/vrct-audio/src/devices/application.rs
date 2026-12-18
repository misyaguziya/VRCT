//! WASAPI process loopback. The capture thread owns the apartment, audio client and wait handles.
use super::{DeviceInfo, Shared, APPLICATION_SUFFIX, MAX_BUFFERED_SECONDS};
use crate::endpoints::Com;
use std::collections::BTreeMap;
use std::mem::{size_of, ManuallyDrop};
use std::sync::{mpsc, Condvar, Mutex};
use std::time::Duration;
use windows::core::{implement, Error, Interface, Owned, Result as WinResult, HRESULT};
use windows::Win32::Foundation::{
    ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, E_ABORT, E_UNEXPECTED, HANDLE, WAIT_OBJECT_0,
    WAIT_TIMEOUT,
};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
};
use windows::Win32::System::Com::{CoCreateInstance, IAgileObject, IAgileObject_Impl, BLOB, CLSCTX_ALL};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    CreateEventW, OpenProcess, WaitForMultipleObjects, WaitForSingleObject, PROCESS_SYNCHRONIZE,
};
use windows::Win32::System::Variant::VT_BLOB;

pub(super) const RATE: u32 = 48000;
pub(super) const CHANNELS: u16 = 2;
const RETRY: Duration = Duration::from_secs(2);
const STOP_CHECK_MS: u32 = 100;

struct Process {
    pid: u32,
    parent: u32,
    exe: String,
}

fn processes() -> WinResult<Vec<Process>> {
    unsafe {
        let snapshot = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut result = Vec::new();
        let mut next = Process32FirstW(*snapshot, &mut entry);
        while next.is_ok() {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            result.push(Process {
                pid: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                exe: String::from_utf16_lossy(&entry.szExeFile[..len]),
            });
            next = Process32NextW(*snapshot, &mut entry);
        }
        match next {
            Err(e) if e.code() != ERROR_NO_MORE_FILES.to_hresult() => Err(e),
            _ => Ok(result),
        }
    }
}

fn root_pid(processes: &[Process], exe: &str) -> Option<u32> {
    let name = exe.to_lowercase();
    let matching: Vec<_> = processes.iter().filter(|p| p.exe.to_lowercase() == name).collect();
    matching.iter().filter(|p| !matching.iter().any(|parent| parent.pid == p.parent)).map(|p| p.pid).min()
}

/// Applications with sessions on any active output, including currently silent sessions.
pub fn list_apps() -> Result<Vec<DeviceInfo>, String> {
    // cpal can already own an STA on the caller. Enumerate audio sessions in an MTA.
    std::thread::Builder::new().name("audio-sessions".into()).spawn(|| {
        let _com = Com::init()?;
        sessions().map_err(|e| e.to_string())
    }).map_err(|e| e.to_string())?.join().map_err(|_| "audio session enumeration ended".to_string())?
}

fn sessions() -> WinResult<Vec<DeviceInfo>> {
    let processes = processes()?;
    let mut names = BTreeMap::new();
    unsafe {
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let outputs = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for i in 0..outputs.GetCount()? {
            let Ok(sessions) = outputs.Item(i)
                .and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None))
                .and_then(|m| m.GetSessionEnumerator()) else { continue };
            for j in 0..sessions.GetCount().unwrap_or(0) {
                let Ok(pid) = sessions.GetSession(j).and_then(|c| c.cast::<IAudioSessionControl2>())
                    .and_then(|c| c.GetProcessId()) else { continue };
                if pid != 0 && pid != std::process::id() {
                    if let Some(p) = processes.iter().find(|p| p.pid == pid) {
                        names.entry(p.exe.to_lowercase()).or_insert(&p.exe);
                    }
                }
            }
        }
    }
    Ok(names.values().map(|exe| DeviceInfo {
        name: format!("{exe}{APPLICATION_SUFFIX}"), sample_rate: RATE, channels: CHANNELS,
    }).collect())
}

#[implement(IActivateAudioInterfaceCompletionHandler, IAgileObject)]
struct Activated(mpsc::Sender<()>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Activated_Impl {
    fn ActivateCompleted(&self, _: windows_core::Ref<IActivateAudioInterfaceAsyncOperation>) -> WinResult<()> {
        let _ = self.0.send(());
        Ok(())
    }
}

impl IAgileObject_Impl for Activated_Impl {}

type Buffer = (Mutex<Shared>, Condvar);

fn activate(pid: u32, shared: &Buffer) -> WinResult<IAudioClient> {
    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };
    // The blob borrows params. Do not let PropVariantClear free its stack storage.
    let blob = BLOB { cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32, pBlobData: (&raw mut params).cast() };
    let variant = ManuallyDrop::new(PROPVARIANT { Anonymous: PROPVARIANT_0 {
        Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
            vt: VT_BLOB, Anonymous: PROPVARIANT_0_0_0 { blob }, ..Default::default()
        }),
    } });
    let (tx, rx) = mpsc::channel();
    let handler: IActivateAudioInterfaceCompletionHandler = Activated(tx).into();
    unsafe {
        let op = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&*variant), &handler)?;
        loop {
            match rx.recv_timeout(Duration::from_millis(STOP_CHECK_MS.into())) {
                Ok(()) => break,
                Err(mpsc::RecvTimeoutError::Timeout) if !shared.0.lock().unwrap().stopped => continue,
                Err(_) => return Err(E_ABORT.into()),
            }
        }
        let mut status = HRESULT::default();
        let mut object = None;
        op.GetActivateResult(&mut status, &mut object)?;
        status.ok()?;
        object.ok_or_else(|| Error::from(E_UNEXPECTED))?.cast()
    }
}

fn drain_packets(capture: &IAudioCaptureClient, shared: &Buffer) -> WinResult<()> {
    unsafe {
        while capture.GetNextPacketSize()? != 0 {
            let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
            capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
            let count = frames as usize * CHANNELS as usize;
            {
                let mut buffer = shared.0.lock().unwrap();
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    buffer.samples.extend(std::iter::repeat_n(0, count));
                } else if count > 0 {
                    buffer.samples.extend(std::slice::from_raw_parts(data.cast::<i16>(), count));
                }
                let over = buffer.samples.len().saturating_sub(MAX_BUFFERED_SECONDS * RATE as usize * CHANNELS as usize);
                buffer.samples.drain(..over);
            }
            capture.ReleaseBuffer(frames)?;
            shared.1.notify_all();
        }
    }
    Ok(())
}

fn record(pid: u32, process: HANDLE, shared: &Buffer) -> WinResult<()> {
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16, nChannels: CHANNELS, nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * u32::from(CHANNELS) * 2, nBlockAlign: CHANNELS * 2, wBitsPerSample: 16, cbSize: 0,
    };
    unsafe {
        let event = Owned::new(CreateEventW(None, false, false, None)?);
        let client = activate(pid, shared)?;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK |
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            2_000_000, 0, &format, None)?;
        client.SetEventHandle(*event)?;
        let capture = client.GetService()?;
        client.Start()?;
        while !shared.0.lock().unwrap().stopped {
            match WaitForMultipleObjects(&[process, *event], false, STOP_CHECK_MS) {
                WAIT_OBJECT_0 => break,
                result if result.0 == WAIT_OBJECT_0.0 + 1 => drain_packets(&capture, shared)?,
                WAIT_TIMEOUT => continue,
                _ => return Err(Error::from_win32()),
            }
        }
        client.Stop()
    }
}

fn open_root(exe: &str) -> WinResult<Option<(u32, Owned<HANDLE>)>> {
    let Some(pid) = root_pid(&processes()?, exe) else { return Ok(None) };
    let handle = match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
        Ok(h) => unsafe { Owned::new(h) },
        Err(e) if e.code() == ERROR_INVALID_PARAMETER.to_hresult() => return Ok(None),
        Err(e) => return Err(e),
    };
    // The PID might have been recycled before OpenProcess. Check again with the handle held.
    Ok((root_pid(&processes()?, exe) == Some(pid)).then_some((pid, handle)))
}

pub(super) fn capture(exe: &str, shared: &Buffer) -> Result<(), String> {
    let _com = Com::init()?;
    while !shared.0.lock().unwrap().stopped {
        if let Some((pid, process)) = open_root(exe).map_err(|e| format!("open {exe}: {e}"))? {
            if let Err(e) = record(pid, *process, shared) {
                // Exit can race activation, a packet read, or Stop.
                if unsafe { WaitForSingleObject(*process, 0) } != WAIT_OBJECT_0 {
                    return Err(format!("capture {exe} (PID {pid}): {e}"));
                }
            }
        }
        drop(shared.1.wait_timeout_while(shared.0.lock().unwrap(), RETRY, |s| !s.stopped).unwrap());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::application_exe;

    #[test]
    fn parses_application_device_names() {
        assert_eq!(application_exe("My Game.EXE [Application]"), Some("My Game.EXE"));
        for name in [" [Application]", "Game.exe", "Game [Loopback]", r"C:\Game.exe [Application]"] {
            assert_eq!(application_exe(name), None);
        }
    }

    #[test]
    fn chooses_a_root_by_image_name() {
        let process = |pid, parent, exe: &str| Process { pid, parent, exe: exe.into() };
        let tree = [
            process(10, 50, "GAME.exe"), process(50, 80, "Game.exe"), process(80, 1, "Launcher.exe"),
            process(99, 1, "game.exe"), process(12, 10, "game.exe"),
        ];
        assert_eq!(root_pid(&tree, "game.exe"), Some(50));
        assert_eq!(root_pid(&tree, "missing.exe"), None);
    }
}
