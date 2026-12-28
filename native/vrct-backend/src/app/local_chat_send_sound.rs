//! Local feedback for a chatbox send, independent of VRChat's notification flag.

#[cfg(not(test))]
use std::sync::{mpsc, OnceLock};
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
pub(super) struct LocalChatSendSound {
    #[cfg(not(test))]
    player: OnceLock<Option<mpsc::Sender<()>>>,
    #[cfg(test)]
    count: AtomicUsize,
}

impl LocalChatSendSound {
    #[cfg(not(test))]
    pub(super) fn play(&self) {
        let player = self.player.get_or_init(|| {
            let (tx, rx) = mpsc::channel();
            std::thread::Builder::new()
                .name("local-chat-send-sound".into())
                .spawn(move || {
                    while rx.recv().is_ok() {
                        play_tone();
                    }
                })
                .ok()
                .map(|_| tx)
        });
        if let Some(player) = player {
            let _ = player.send(());
        }
    }

    #[cfg(test)]
    pub(super) fn play(&self) {
        self.count.fetch_add(1, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(super) fn count(&self) -> usize {
        self.count.load(Ordering::Relaxed)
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
