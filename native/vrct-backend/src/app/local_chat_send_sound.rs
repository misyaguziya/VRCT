//! Local feedback for a chatbox send, independent of VRChat's notification flag.

use crate::config::Config;
use anyhow::Result;
use serde_json::json;
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(test)]
use std::sync::atomic::AtomicUsize;
use std::sync::{mpsc, Arc, Mutex};

const SETTING: &str = "LOCAL_CHAT_SEND_SOUND";
const VOLUME: &str = "LOCAL_CHAT_SEND_SOUND_VOLUME";
const VARIANT: &str = "LOCAL_CHAT_SEND_SOUND_VARIANT";
const DEFAULT_WAV: &[u8] = include_bytes!("local_chat_send_sound.wav");
const POP_WAV: &[u8] = include_bytes!("local_chat_send_sound_pop.wav");
const TAP_WAV: &[u8] = include_bytes!("local_chat_send_sound_tap.wav");

fn configured_wav(config: &Config) -> Cow<'static, [u8]> {
    let wav = match config.get_str(VARIANT).as_str() {
        "pop" => POP_WAV,
        "tap" => TAP_WAV,
        _ => DEFAULT_WAV,
    };
    let volume = config.get(VOLUME).as_u64().unwrap_or(100) as i32;
    if volume == 100 {
        return Cow::Borrowed(wav);
    }
    let mut scaled = wav.to_vec();
    let Some(samples) = pcm16_data(&mut scaled) else {
        return Cow::Borrowed(&[]);
    };
    for sample in samples.chunks_exact_mut(2) {
        let amplitude = i32::from(i16::from_le_bytes([sample[0], sample[1]]));
        sample.copy_from_slice(&((amplitude * volume / 100) as i16).to_le_bytes());
    }
    Cow::Owned(scaled)
}

/// Preserve WAV headers and metadata and scale only signed little-endian PCM samples.
fn pcm16_data(wav: &mut [u8]) -> Option<&mut [u8]> {
    if wav.get(..4)? != b"RIFF" || wav.get(8..12)? != b"WAVE" {
        return None;
    }
    let mut chunks = wav.get_mut(12..)?;
    let mut pcm16 = false;
    while let Some((header, rest)) = chunks.split_at_mut_checked(8) {
        let size = u32::from_le_bytes(header[4..8].try_into().ok()?) as usize;
        let (payload, next) = rest.split_at_mut_checked(size)?;
        match &header[..4] {
            b"fmt " => pcm16 = payload.get(..2) == Some(&[1, 0]) && payload.get(14..16) == Some(&[16, 0]),
            b"data" if pcm16 && size % 2 == 0 => return Some(payload),
            _ => {}
        }
        chunks = next.get_mut(size % 2..)?;
    }
    None
}

#[derive(Default)]
pub(super) struct LocalChatSendSound {
    player: Mutex<Option<Playback>>,
    #[cfg(test)]
    count: AtomicUsize,
}

impl LocalChatSendSound {
    pub(super) fn play(&self, config: &Config) {
        // Share the lock with set_enabled so disabling can discard every request still waiting.
        let player = &mut *self.player.lock().unwrap();
        if !config.get_bool(SETTING) {
            return;
        }
        #[cfg(not(test))]
        if player.is_none() {
            let config = config.clone();
            *player = Playback::start(move || play_tone(&configured_wav(&config))).ok().map(|(player, _)| player);
        }
        #[cfg(test)]
        self.count.fetch_add(1, Ordering::Relaxed);
        if let Some(player) = player.as_ref() {
            player.enqueue();
        }
    }

    pub(super) fn set_enabled(&self, config: &Config, enabled: bool) -> Result<()> {
        let player = self.player.lock().unwrap();
        if let Some(player) = player.as_ref().filter(|_| !enabled) {
            player.cancel_pending();
        }
        if config.get(SETTING) == json!(!enabled) {
            config.set(SETTING, json!(enabled))?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn count(&self) -> usize {
        self.count.load(Ordering::Relaxed)
    }
}

struct Playback {
    wake: mpsc::SyncSender<()>,
    pending: Arc<AtomicBool>,
}

impl Playback {
    fn start(mut play: impl FnMut() + Send + 'static) -> std::io::Result<(Self, std::thread::JoinHandle<()>)> {
        let (wake, receiver) = mpsc::sync_channel(1);
        let pending = Arc::new(AtomicBool::new(false));
        let waiting = pending.clone();
        let thread = std::thread::Builder::new()
            .name("local-chat-send-sound".into())
            .spawn(move || {
                while receiver.recv().is_ok() {
                    if waiting.swap(false, Ordering::Relaxed) {
                        play();
                    }
                }
            })?;
        Ok((Self { wake, pending }, thread))
    }

    fn enqueue(&self) -> bool {
        if self.pending.swap(true, Ordering::Relaxed) {
            return false;
        }
        // A wake can remain in the channel after cancellation. It will serve the new request.
        match self.wake.try_send(()) {
            Ok(()) | Err(mpsc::TrySendError::Full(())) => true,
            Err(mpsc::TrySendError::Disconnected(())) => {
                self.cancel_pending();
                false
            }
        }
    }

    fn cancel_pending(&self) {
        self.pending.store(false, Ordering::Relaxed);
    }
}

#[cfg(not(test))]
fn play_tone(wav: &[u8]) {
    use windows_sys::Win32::Media::Audio::{PlaySoundA, SND_MEMORY, SND_NODEFAULT, SND_SYNC};

    if wav.is_empty() {
        return;
    }
    // Play on the default output and let the sound finish on the playback thread.
    // SAFETY: SND_MEMORY reads the embedded WAVE bytes, which remain valid for the entire call.
    unsafe { PlaySoundA(wav.as_ptr(), std::ptr::null_mut(), SND_MEMORY | SND_NODEFAULT | SND_SYNC) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const WAIT: Duration = Duration::from_secs(2);

    #[test]
    fn local_chat_send_sound_uses_selected_wav_at_selected_volume() {
        let app = crate::app::test_app(9);
        let (played, heard) = mpsc::channel();
        let config = app.config.clone();
        let (player, worker) = Playback::start(move || played.send(configured_wav(&config).into_owned()).unwrap()).unwrap();
        let sound = &app.local_chat_send_sound;
        *sound.player.lock().unwrap() = Some(player);
        sound.set_enabled(&app.config, true).unwrap();
        sound.play(&app.config);
        assert_eq!(heard.recv_timeout(WAIT).unwrap(), DEFAULT_WAV);
        app.config.set("LOCAL_CHAT_SEND_SOUND_VOLUME", json!(50)).unwrap();
        sound.play(&app.config);
        let quieter = heard.recv_timeout(WAIT).unwrap();
        let samples = |wav: &[u8]| wav[44..].chunks_exact(2)
            .map(|s| i16::from_le_bytes([s[0], s[1]])).collect::<Vec<_>>();
        assert_eq!(&quieter[..44], &DEFAULT_WAV[..44]);
        assert_eq!(samples(&quieter), samples(DEFAULT_WAV).into_iter().map(|s| s / 2).collect::<Vec<_>>());
        app.config.set("LOCAL_CHAT_SEND_SOUND_VOLUME", json!(100)).unwrap();
        for (variant, expected) in [("pop", POP_WAV), ("tap", TAP_WAV)] {
            app.config.set("LOCAL_CHAT_SEND_SOUND_VARIANT", json!(variant)).unwrap();
            sound.play(&app.config);
            assert_eq!(heard.recv_timeout(WAIT).unwrap(), expected);
        }
        app.config.set("LOCAL_CHAT_SEND_SOUND_VOLUME", json!(0)).unwrap();
        sound.play(&app.config);
        assert!(samples(&heard.recv_timeout(WAIT).unwrap()).iter().all(|&s| s == 0));
        drop(sound.player.lock().unwrap().take());
        worker.join().unwrap();
    }

    #[test]
    fn local_chat_send_sound_settings_default_and_reject_invalid_values() {
        let app = crate::app::test_app(9);
        let config = &app.config;
        std::fs::write(config.path_config(), br#"{"LOCAL_CHAT_SEND_SOUND":true}"#).unwrap();
        config.load();
        let routes = crate::app::routes::all_routes();
        let request = |path, data| {
            let route = &routes.iter().find(|(endpoint, _)| *endpoint == path).expect(path).1;
            (route.handler)(&app, data).unwrap()
        };
        let volume = "/get/data/local_chat_send_sound_volume";
        let variant = "/get/data/local_chat_send_sound_variant";
        assert_eq!(request(volume, None).result, json!(100));
        assert_eq!(request(variant, None).result, json!("default"));
        let set_volume = "/set/data/local_chat_send_sound_volume";
        let set_variant = "/set/data/local_chat_send_sound_variant";
        assert_eq!(request(set_volume, Some(json!(35))).result, json!(35));
        assert_eq!(request(set_variant, Some(json!("tap"))).result, json!("tap"));
        for invalid in [json!(null), json!(-1), json!(101), json!(true), json!("42"), json!(2.5)] {
            assert_ne!(request(set_volume, Some(invalid)).status, 200);
        }
        for invalid in [json!(null), json!("other.wav"), json!(2)] {
            assert_ne!(request(set_variant, Some(invalid)).status, 200);
        }
        assert_eq!(request(volume, None).result, json!(35));
        assert_eq!(request(variant, None).result, json!("tap"));
        config.save_to_file().unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(config.path_config()).unwrap()).unwrap();
        assert_eq!(saved["LOCAL_CHAT_SEND_SOUND_VOLUME"], json!(35));
        assert_eq!(saved["LOCAL_CHAT_SEND_SOUND_VARIANT"], json!("tap"));
    }

    #[test]
    fn local_chat_send_sound_ignores_invalid_values_from_disk() {
        let app = crate::app::test_app(9);
        std::fs::write(app.config.path_config(),
            br#"{"LOCAL_CHAT_SEND_SOUND_VOLUME":200,"LOCAL_CHAT_SEND_SOUND_VARIANT":"other.wav"}"#).unwrap();
        app.config.load();
        assert_eq!(app.config.get(VOLUME), json!(100));
        assert_eq!(app.config.get_str(VARIANT), "default");
    }

    #[test]
    fn local_chat_send_sound_limits_waiting_to_one() {
        let (started, heard) = mpsc::channel();
        let (finish, blocked) = mpsc::channel::<()>();
        let (player, worker) = Playback::start(move || {
            started.send(()).unwrap();
            let _ = blocked.recv();
        }).unwrap();

        assert!(player.enqueue());
        heard.recv_timeout(WAIT).unwrap();
        assert!(player.enqueue());
        let excess = player.enqueue();
        finish.send(()).unwrap();
        heard.recv_timeout(WAIT).unwrap();
        drop(finish);
        drop(player);
        worker.join().unwrap();

        assert!(!excess);
        assert!(heard.try_recv().is_err());
    }

    #[test]
    fn local_chat_send_sound_cancel_discards_pending_before_playback_resumes() {
        let (started, heard) = mpsc::channel();
        let (finish, blocked) = mpsc::channel::<()>();
        let (player, worker) = Playback::start(move || {
            started.send(()).unwrap();
            let _ = blocked.recv();
        }).unwrap();

        assert!(player.enqueue());
        heard.recv_timeout(WAIT).unwrap();
        assert!(player.enqueue());
        player.cancel_pending();
        drop(finish);
        drop(player);
        worker.join().unwrap();

        assert!(heard.try_recv().is_err());
    }

    #[test]
    fn local_chat_send_sound_toggle_does_not_restore_the_discarded_request() {
        let (started, heard) = mpsc::channel();
        let (finish, blocked) = mpsc::channel::<()>();
        let (player, worker) = Playback::start(move || {
            started.send(()).unwrap();
            let _ = blocked.recv();
        }).unwrap();
        let app = crate::app::test_app(9);
        let sound = &app.local_chat_send_sound;
        *sound.player.lock().unwrap() = Some(player);
        let enable = super::super::basic::set_enable_local_chat_send_sound;
        let disable = super::super::basic::set_disable_local_chat_send_sound;

        enable(&app, None).unwrap();
        sound.play(&app.config);
        heard.recv_timeout(WAIT).unwrap();
        sound.play(&app.config);
        disable(&app, None).unwrap();
        sound.play(&app.config);
        enable(&app, None).unwrap();
        drop(finish);
        drop(sound.player.lock().unwrap().take());
        worker.join().unwrap();

        assert!(heard.try_recv().is_err());
    }
}
