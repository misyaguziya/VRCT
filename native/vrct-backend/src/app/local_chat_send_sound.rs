//! Local feedback for a chatbox send, independent of VRChat's notification flag.

use crate::config::Config;
use anyhow::Result;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(test)]
use std::sync::atomic::AtomicUsize;
use std::sync::{mpsc, Arc, Mutex};

const SETTING: &str = "LOCAL_CHAT_SEND_SOUND";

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
            *player = Playback::start(play_tone).ok().map(|(player, _)| player);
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
fn play_tone() {
    use windows_sys::Win32::Media::Audio::{PlaySoundA, SND_MEMORY, SND_NODEFAULT, SND_SYNC};

    // A short synthesized PCM tone. Play on the default output and let each sound finish
    // on the playback thread so consecutive sends don't interrupt each other.
    const TONE: &[u8] = include_bytes!("local_chat_send_sound.wav");
    // SAFETY: SND_MEMORY reads the embedded WAVE bytes, which remain valid for the entire call.
    unsafe { PlaySoundA(TONE.as_ptr(), std::ptr::null_mut(), SND_MEMORY | SND_NODEFAULT | SND_SYNC) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const WAIT: Duration = Duration::from_secs(2);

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
