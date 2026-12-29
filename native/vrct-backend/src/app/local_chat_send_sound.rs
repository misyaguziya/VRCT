//! Local feedback for a chatbox send, independent of VRChat's notification flag.

use crate::config::Config;
use anyhow::Result;
use serde_json::json;
use std::borrow::Cow;
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};

mod wav;
use self::wav::{pcm16_data_range, ASSETS};

const SETTING: &str = "LOCAL_CHAT_SEND_SOUND";
const VOLUME: &str = "LOCAL_CHAT_SEND_SOUND_VOLUME";
const VARIANT: &str = "LOCAL_CHAT_SEND_SOUND_VARIANT";

fn wav_at_volume(wav: &[u8], volume: i32) -> Option<Cow<'_, [u8]>> {
    if volume == 100 {
        return Some(Cow::Borrowed(wav));
    }
    let range = pcm16_data_range(wav).ok()?;
    let mut scaled = wav.to_vec();
    for sample in scaled[range].chunks_exact_mut(2) {
        let amplitude = i32::from(i16::from_le_bytes([sample[0], sample[1]]));
        sample.copy_from_slice(&((amplitude * volume / 100) as i16).to_le_bytes());
    }
    Some(Cow::Owned(scaled))
}

#[derive(Clone, Copy)]
struct Sound {
    wav: &'static [u8],
    volume: i32,
}

impl Sound {
    fn configured(config: &Config) -> Self {
        let [volume, variant] = config.get_many([VOLUME, VARIANT]);
        let volume = volume.as_u64().unwrap_or(100) as i32;
        let variant = variant.as_str().unwrap_or_default();
        let (_, _, wav) = ASSETS.iter().find(|(id, _, _)| *id == variant).unwrap_or(&ASSETS[0]);
        Self { wav, volume }
    }
}

fn play_configured(config: &Config, request: Request, play: impl FnOnce(&[u8])) {
    let sound = match request {
        Request::Send => Sound::configured(config),
        Request::Preview(sound) => sound,
    };
    if sound.volume == 0 {
        return;
    }
    if let Some(wav) = wav_at_volume(sound.wav, sound.volume) {
        play(&wav);
    }
}

#[derive(Default)]
pub(super) struct LocalChatSendSound {
    player: Mutex<Option<Playback>>,
    #[cfg(test)]
    count: AtomicUsize,
}

impl LocalChatSendSound {
    pub(super) fn play(&self, config: &Config) {
        self.request(config, Request::Send);
    }

    pub(super) fn preview(&self, config: &Config) -> bool {
        self.request(config, Request::Preview(Sound::configured(config)))
    }

    fn request(&self, config: &Config, request: Request) -> bool {
        // Share the lock with set_enabled so disabling can discard every request still waiting.
        let player = &mut *self.player.lock().unwrap();
        if matches!(request, Request::Send) && !config.get_bool(SETTING) {
            return false;
        }
        #[cfg(not(test))]
        if player.is_none() {
            let config = config.clone();
            *player = Playback::start(move |request| play_configured(&config, request, play_tone)).ok().map(|(player, _)| player);
        }
        #[cfg(test)]
        if matches!(request, Request::Send) {
            self.count.fetch_add(1, Ordering::Relaxed);
        }
        player.as_ref().is_some_and(|player| player.enqueue(request))
    }

    pub(super) fn set_enabled(&self, config: &Config, enabled: bool) -> Result<()> {
        let player = self.player.lock().unwrap();
        if let Some(player) = player.as_ref().filter(|_| !enabled) {
            player.cancel_pending_send();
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
    state: Arc<Mutex<PlaybackState>>,
}

#[derive(Clone, Copy)]
enum Request {
    Send,
    Preview(Sound),
}

#[derive(Default)]
struct PlaybackState {
    pending: Option<Request>,
    playing: bool,
}

impl Playback {
    fn start(mut play: impl FnMut(Request) + Send + 'static) -> std::io::Result<(Self, std::thread::JoinHandle<()>)> {
        let (wake, receiver) = mpsc::sync_channel(1);
        let state = Arc::new(Mutex::new(PlaybackState::default()));
        let worker_state = state.clone();
        let thread = std::thread::Builder::new()
            .name("local-chat-send-sound".into())
            .spawn(move || {
                while receiver.recv().is_ok() {
                    let request = {
                        let mut state = worker_state.lock().unwrap();
                        let request = state.pending.take();
                        state.playing = request.is_some();
                        request
                    };
                    if let Some(request) = request {
                        play(request);
                        worker_state.lock().unwrap().playing = false;
                    }
                }
            })?;
        Ok((Self { wake, state }, thread))
    }

    fn enqueue(&self, request: Request) -> bool {
        let mut state = self.state.lock().unwrap();
        let busy = match request {
            Request::Preview(_) => state.pending.is_some() || state.playing,
            // A send takes priority over a preview that the worker has yet to claim.
            Request::Send => matches!(state.pending, Some(Request::Send)),
        };
        if busy {
            return false;
        }
        state.pending = Some(request);
        // A wake can remain in the channel after cancellation. It will serve the new request.
        match self.wake.try_send(()) {
            Ok(()) | Err(mpsc::TrySendError::Full(())) => true,
            Err(mpsc::TrySendError::Disconnected(())) => {
                state.pending = None;
                false
            }
        }
    }

    fn cancel_pending_send(&self) {
        let mut state = self.state.lock().unwrap();
        if matches!(state.pending, Some(Request::Send)) {
            state.pending = None;
        }
    }
}

#[cfg(not(test))]
fn play_tone(wav: &[u8]) {
    use windows_sys::Win32::Media::Audio::{PlaySoundA, SND_MEMORY, SND_NODEFAULT, SND_SYNC};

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
    fn local_chat_send_sound_at_zero_volume_skips_the_player() {
        let app = crate::app::test_app(9);
        app.config.set(VOLUME, json!(0)).unwrap();
        let config = app.config.clone();
        let (played, heard) = mpsc::channel();
        let (player, worker) = Playback::start(move |request| {
            play_configured(&config, request, |_| played.send(()).unwrap());
        }).unwrap();
        assert!(player.enqueue(Request::Send));
        drop(player);
        worker.join().unwrap();
        assert!(heard.try_recv().is_err(), "0% must not call the player");
    }

    #[test]
    fn local_chat_send_sound_uses_selected_wav_at_selected_volume() {
        let app = crate::app::test_app(9);
        let (played, heard) = mpsc::channel();
        let config = app.config.clone();
        let (player, worker) = Playback::start(move |request| {
            play_configured(&config, request, |wav| played.send(wav.to_vec()).unwrap());
        }).unwrap();
        let sound = &app.local_chat_send_sound;
        *sound.player.lock().unwrap() = Some(player);
        sound.set_enabled(&app.config, true).unwrap();
        sound.play(&app.config);
        assert_eq!(heard.recv_timeout(WAIT).unwrap(), ASSETS[0].2);
        app.config.set(VOLUME, json!(50)).unwrap();
        for (variant, file, original) in ASSETS {
            app.config.set(VARIANT, json!(variant)).unwrap();
            sound.play(&app.config);
            let quieter = heard.recv_timeout(WAIT).unwrap();
            let range = pcm16_data_range(original).unwrap_or_else(|reason| panic!("{file}: {reason}"));
            assert_eq!(pcm16_data_range(&quieter), Ok(range.clone()), "{file}");
            assert_eq!(&quieter[..range.start], &original[..range.start], "{file}");
            assert_eq!(&quieter[range.end..], &original[range.end..], "{file}");
            for (i, (out, input)) in quieter[range.clone()].chunks_exact(2)
                .zip(original[range].chunks_exact(2)).enumerate()
            {
                let out = i16::from_le_bytes([out[0], out[1]]);
                let input = i16::from_le_bytes([input[0], input[1]]);
                assert_eq!(out, input / 2, "{file}, sample {i}");
            }
        }
        drop(sound.player.lock().unwrap().take());
        worker.join().unwrap();
    }

    #[test]
    fn local_chat_send_sound_embedded_wavs_are_pcm16() {
        for (_, file, bytes) in ASSETS {
            pcm16_data_range(bytes).unwrap_or_else(|reason| panic!("{file}: {reason}"));
        }
    }

    #[test]
    fn local_chat_send_sound_scaling_preserves_padded_metadata() {
        let input = [1000i16, -1001].into_iter().flat_map(i16::to_le_bytes).collect::<Vec<_>>();
        let mut wav = vrct_audio::audioop::wav(&input, 24_000, 2);
        wav.splice(12..12, *b"JUNK\x03\0\0\0abc\0");
        let size = (wav.len() as u32 - 8).to_le_bytes();
        wav[4..8].copy_from_slice(&size);

        let range = wav.len() - input.len()..wav.len();
        assert_eq!(pcm16_data_range(&wav), Ok(range.clone()));
        let scaled = wav_at_volume(&wav, 50).unwrap();
        let expected = [500i16, -500].into_iter().flat_map(i16::to_le_bytes).collect::<Vec<_>>();
        assert_eq!(&scaled[..range.start], &wav[..range.start]);
        assert_eq!(&scaled[range], expected);
    }

    #[test]
    fn local_chat_send_sound_rejects_unsupported_or_malformed_wavs() {
        let mut extensible = vrct_audio::audioop::wav(&[0, 0], 24_000, 2);
        let fmt = extensible.windows(4).position(|tag| tag == b"fmt ").unwrap();
        extensible[fmt + 8..fmt + 10].copy_from_slice(&0xfffeu16.to_le_bytes());
        assert_eq!(pcm16_data_range(&extensible), Err("fmt must specify 16-bit WAVE_FORMAT_PCM (tag 1)"));

        let mut truncated = vrct_audio::audioop::wav(&[0, 0], 24_000, 2);
        truncated.pop();
        assert_eq!(pcm16_data_range(&truncated), Err("RIFF length does not match the file"));
        let size = (truncated.len() as u32 - 8).to_le_bytes();
        truncated[4..8].copy_from_slice(&size);
        assert_eq!(pcm16_data_range(&truncated), Err("truncated chunk"));

        let mut partial_frame = vrct_audio::audioop::wav(&[0, 0, 0], 24_000, 2);
        partial_frame.push(0);
        let size = (partial_frame.len() as u32 - 8).to_le_bytes();
        partial_frame[4..8].copy_from_slice(&size);
        assert_eq!(pcm16_data_range(&partial_frame), Err("data chunk must contain whole, nonempty PCM frames"));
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
        assert_eq!(request(variant, None).result, json!("message_pop"));
        let set_volume = "/set/data/local_chat_send_sound_volume";
        let set_variant = "/set/data/local_chat_send_sound_variant";
        assert_eq!(request(set_volume, Some(json!(35))).result, json!(35));
        assert_eq!(request(set_variant, Some(json!("ui_bubble"))).result, json!("ui_bubble"));
        for invalid in [json!(null), json!(-1), json!(101), json!(true), json!("42"), json!(2.5)] {
            assert_ne!(request(set_volume, Some(invalid)).status, 200);
        }
        for invalid in [json!(null), json!("other.wav"), json!(2), json!("default"), json!("pop"), json!("tap")] {
            assert_ne!(request(set_variant, Some(invalid)).status, 200);
        }
        assert_eq!(request(volume, None).result, json!(35));
        assert_eq!(request(variant, None).result, json!("ui_bubble"));
        config.save_to_file().unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(config.path_config()).unwrap()).unwrap();
        assert_eq!(saved["LOCAL_CHAT_SEND_SOUND_VOLUME"], json!(35));
        assert_eq!(saved["LOCAL_CHAT_SEND_SOUND_VARIANT"], json!("ui_bubble"));
    }

    #[test]
    fn local_chat_send_sound_ignores_invalid_values_from_disk() {
        for invalid in ["other.wav", "default", "pop", "tap"] {
            let app = crate::app::test_app(9);
            std::fs::write(app.config.path_config(), json!({
                "LOCAL_CHAT_SEND_SOUND_VOLUME": 200,
                "LOCAL_CHAT_SEND_SOUND_VARIANT": invalid,
            }).to_string()).unwrap();
            app.config.load();
            assert_eq!(app.config.get(VOLUME), json!(100));
            assert_eq!(app.config.get_str(VARIANT), "message_pop", "{invalid}");
        }
    }

    #[test]
    fn local_chat_send_sound_limits_waiting_to_one() {
        let (started, heard) = mpsc::channel();
        let (finish, blocked) = mpsc::channel::<()>();
        let (player, worker) = Playback::start(move |_| {
            started.send(()).unwrap();
            let _ = blocked.recv();
        }).unwrap();

        assert!(player.enqueue(Request::Send));
        heard.recv_timeout(WAIT).unwrap();
        assert!(player.enqueue(Request::Send));
        let excess = player.enqueue(Request::Send);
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
        let (player, worker) = Playback::start(move |_| {
            started.send(()).unwrap();
            let _ = blocked.recv();
        }).unwrap();

        assert!(player.enqueue(Request::Send));
        heard.recv_timeout(WAIT).unwrap();
        assert!(player.enqueue(Request::Send));
        player.cancel_pending_send();
        drop(finish);
        drop(player);
        worker.join().unwrap();

        assert!(heard.try_recv().is_err());
    }

    #[test]
    fn local_chat_send_sound_toggle_does_not_restore_the_discarded_request() {
        let (started, heard) = mpsc::channel();
        let (finish, blocked) = mpsc::channel::<()>();
        let (player, worker) = Playback::start(move |_| {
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

    #[test]
    fn local_chat_send_sound_preview_uses_current_sound_and_volume_without_osc() {
        for enabled in [false, true] {
            let osc = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
            osc.set_nonblocking(true).unwrap();
            let app = crate::app::test_app(osc.local_addr().unwrap().port());
            app.config.set(SETTING, json!(enabled)).unwrap();
            app.config.set(VOLUME, json!(50)).unwrap();
            app.config.set(VARIANT, json!("message_swoosh")).unwrap();
            let config = app.config.clone();
            let (played, heard) = mpsc::channel();
            let (player, worker) = Playback::start(move |request| {
                play_configured(&config, request, |wav| played.send(wav.to_vec()).unwrap());
            }).unwrap();
            *app.local_chat_send_sound.player.lock().unwrap() = Some(player);

            let (_, route) = crate::app::routes::all_routes().into_iter()
                .find(|(endpoint, _)| *endpoint == "/run/preview_local_chat_send_sound").unwrap();
            let reply = (route.handler)(&app, None).unwrap();
            assert_eq!(reply.result, json!(true));
            let actual = heard.recv_timeout(WAIT).unwrap();
            assert_eq!(actual, wav_at_volume(ASSETS[1].2, 50).unwrap().as_ref());
            drop(app.local_chat_send_sound.player.lock().unwrap().take());
            worker.join().unwrap();
            assert!(heard.try_recv().is_err());
            assert_eq!(osc.recv(&mut [0; 512]).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
        }
    }

    #[test]
    fn local_chat_send_sound_preview_never_waits_behind_active_playback() {
        let (started, heard) = mpsc::channel();
        let (finish, blocked) = mpsc::channel::<()>();
        let (player, worker) = Playback::start(move |_| {
            started.send(()).unwrap();
            let _ = blocked.recv();
        }).unwrap();
        let preview = Request::Preview(Sound { wav: ASSETS[0].2, volume: 100 });
        assert!(player.enqueue(preview));
        heard.recv_timeout(WAIT).unwrap();
        for _ in 0..5 {
            assert!(!player.enqueue(preview));
        }
        assert!(player.enqueue(Request::Send));
        assert!(!player.enqueue(preview));
        finish.send(()).unwrap();
        heard.recv_timeout(WAIT).unwrap();
        assert!(!player.enqueue(preview));
        drop(finish);
        drop(player);
        worker.join().unwrap();
        assert!(heard.try_recv().is_err());
    }

    #[test]
    fn local_chat_send_sound_preview_does_not_wait_in_paused_ipc() {
        let app = crate::app::test_app(9);
        let backend = crate::ipc::Dispatcher::new(app.clone(), crate::app::routes::all_routes());
        let (started, playing) = mpsc::channel();
        let (finish, blocked) = mpsc::channel::<()>();
        let (player, audio_worker) = Playback::start(move |_| {
            started.send(()).unwrap();
            let _ = blocked.recv();
        }).unwrap();
        *app.local_chat_send_sound.player.lock().unwrap() = Some(player);
        assert!(app.local_chat_send_sound.preview(&app.config));
        playing.recv_timeout(WAIT).unwrap();

        // A normal request really is waiting: there are no IPC workers yet.
        let (other_reply, other) = mpsc::channel();
        backend.request("/get/data/local_chat_send_sound_volume".into(), None,
            move |reply| other_reply.send(reply.result).unwrap());
        assert!(other.try_recv().is_err());
        let (replied, replies) = mpsc::channel();
        for _ in 0..5 {
            let replied = replied.clone();
            backend.request("/run/preview_local_chat_send_sound".into(), None,
                move |reply| { let _ = replied.send(reply.result); });
        }
        let rejected = (0..5).map(|_| replies.recv_timeout(WAIT)).collect::<std::result::Result<Vec<_>, _>>();

        drop(finish);
        backend.start_workers(1);
        assert_eq!(other.recv_timeout(WAIT).unwrap(), json!(100));
        drop(app.local_chat_send_sound.player.lock().unwrap().take());
        audio_worker.join().unwrap();
        assert_eq!(rejected, Ok(vec![json!(false); 5]));
        assert!(playing.try_recv().is_err());
    }

    #[test]
    fn local_chat_send_sound_send_replaces_unstarted_preview() {
        let (wake, _receiver) = mpsc::sync_channel(1);
        let player = Playback { wake, state: Arc::default() };
        assert!(player.enqueue(Request::Preview(Sound { wav: ASSETS[0].2, volume: 100 })));
        assert!(player.enqueue(Request::Send), "send must replace a preview that has not started");
        assert!(matches!(player.state.lock().unwrap().pending, Some(Request::Send)));
    }

    #[test]
    fn local_chat_send_sound_preview_keeps_the_settings_it_was_accepted_with() {
        let app = crate::app::test_app(9);
        app.config.set(VOLUME, json!(35)).unwrap();
        app.config.set(VARIANT, json!("message_swoosh")).unwrap();
        let config = app.config.clone();
        let (start, wait_to_play) = mpsc::channel();
        let (played, heard) = mpsc::channel();
        let (player, worker) = Playback::start(move |request| {
            wait_to_play.recv().unwrap();
            play_configured(&config, request, |wav| played.send(wav.to_vec()).unwrap());
        }).unwrap();
        *app.local_chat_send_sound.player.lock().unwrap() = Some(player);
        assert!(app.local_chat_send_sound.preview(&app.config));
        app.config.set(VOLUME, json!(80)).unwrap();
        app.config.set(VARIANT, json!("ui_bubble")).unwrap();
        start.send(()).unwrap();
        let wav = heard.recv_timeout(WAIT).unwrap();
        drop(app.local_chat_send_sound.player.lock().unwrap().take());
        worker.join().unwrap();
        assert!(wav == wav_at_volume(ASSETS[1].2, 35).unwrap().as_ref(), "preview settings changed before playback");
    }
}
