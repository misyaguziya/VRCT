//! SteamVR quits while VRCT's parts are connected to it (a made-up one, vrct_openvr::fake; D3D11 on
//! the software adapter): all let go within 2 s, go on without it and join the next one. The times are
//! printed (--nocapture).
use super::{Backend, OcrCapture};
use crate::clipboard::AppName;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::thread::{sleep, JoinHandle};
use std::time::{Duration, Instant};
use vrct_openvr::fake::{Setup, SteamVr};
use vrct_overlay::overlay::{Overlay, Settings};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11ShaderResourceView, D3D11_BIND_SHADER_RESOURCE, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};

const LET_GO_WITHIN: Duration = Duration::from_secs(2);
const SIDE: usize = 16;

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

fn until(what: &str, done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < Duration::from_secs(20), "{what} did not come");
        sleep(ms(5));
    }
}

fn software_adapter() -> i32 {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().unwrap();
        (0..).map_while(|i| factory.EnumAdapters1(i).ok())
            .position(|a| a.GetDesc1().unwrap().Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0).expect("a software adapter") as i32
    }
}

fn pixels() -> Vec<u8> {
    (0..SIDE * SIDE * 4).map(|i| (i * 7 % 251) as u8).collect()
}

/// The headset's picture as SteamVR hands it out: a texture's view on the caller's device
fn mirror(device: *mut c_void) -> *mut c_void {
    let device = unsafe { ID3D11Device::from_raw_borrowed(&device) }.unwrap();
    let desc = D3D11_TEXTURE2D_DESC {
        Width: SIDE as u32, Height: SIDE as u32, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..Default::default()
    };
    let pixels = pixels();
    let data = D3D11_SUBRESOURCE_DATA { pSysMem: pixels.as_ptr().cast(), SysMemPitch: SIDE as u32 * 4, SysMemSlicePitch: 0 };
    let (mut texture, mut view) = (None, None);
    unsafe {
        device.CreateTexture2D(&desc, Some(&data), Some(&mut texture)).unwrap();
        device.CreateShaderResourceView(&texture.unwrap(), None, Some(&mut view)).unwrap();
    }
    view.unwrap().into_raw()
}

fn steamvr(frame: Duration, app: Duration) -> SteamVr {
    SteamVr::start(setup(frame, app))
}

fn setup(frame: Duration, app: Duration) -> Setup {
    let release = |view| drop(unsafe { ID3D11ShaderResourceView::from_raw(view) });
    Setup {
        adapter: software_adapter(), renderer: std::process::id(), frame, app,
        mirror: Some((Box::new(mirror), Box::new(release))), ..Default::default()
    }
}

/// The OCR as ocr_pipeline runs it: a frame, then its text recognition (`recognition`)
struct Ocr {
    stop: Arc<AtomicBool>,
    ticks: Arc<AtomicU32>,
    /// the frames from SteamVR's mirror
    frames: Arc<AtomicU32>,
    lines: Arc<Mutex<Vec<String>>>,
    thread: Option<JoinHandle<()>>,
}

impl Ocr {
    fn start(recognition: Duration) -> Self {
        let (stop, ticks, frames) = <(Arc<AtomicBool>, Arc<AtomicU32>, Arc<AtomicU32>)>::default();
        let lines = Arc::<Mutex<Vec<String>>>::default();
        let (s, t, f, l) = (stop.clone(), ticks.clone(), frames.clone(), lines.clone());
        let thread = std::thread::spawn(move || {
            let mut capture = OcrCapture::new("no window has this title 0a9f3c");
            let expected: Vec<u8> = pixels().as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
            while !s.load(SeqCst) {
                let frame = capture.get(&|line| l.lock().unwrap().push(line));
                if let Some(frame) = frame {
                    assert_eq!((frame.w, frame.h, capture.backend()), (SIDE, SIDE, Backend::OpenVrMirror));
                    assert!(frame.data == expected);
                    f.fetch_add(1, SeqCst);
                }
                t.fetch_add(1, SeqCst);
                sleep(recognition);
            }
            capture.close();
        });
        Self { stop, ticks, frames, lines, thread: Some(thread) }
    }

    fn reading(&self) {
        let before = self.frames.load(SeqCst);
        until("a frame of SteamVR's mirror", || self.frames.load(SeqCst) > before);
    }

    fn goes_on(&self) {
        let before = self.ticks.load(SeqCst);
        until("the OCR's next tick", || self.ticks.load(SeqCst) > before);
    }
}

impl Drop for Ocr {
    fn drop(&mut self) {
        self.stop.store(true, SeqCst);
        let ended = self.thread.take().unwrap().join();
        if !std::thread::panicking() {
            ended.unwrap();
        }
    }
}

fn overlay() -> Overlay {
    overlay_logging(|_| {})
}

fn overlay_logging(log: impl Fn(String) + Send + Sync + 'static) -> Overlay {
    let settings = Settings { position: [0.0; 6], tracker: "HMD".into(), opacity: 1.0, ui_scaling: 1.0, display_duration: 5.0,
                              fadeout_duration: 0.0, panel_size: None, locked: false };
    let mut overlay = Overlay::new(vec![("small".into(), settings)], Arc::new(log), Arc::new(|_| {}));
    overlay.start();
    overlay
}

fn shown(overlay: &Overlay) {
    until("the overlay in SteamVR", || overlay.shared().initialized);
}

/// Its thread takes the settings, with and without SteamVR
fn takes_settings(overlay: &Overlay) {
    static OPACITY: AtomicU32 = AtomicU32::new(1);
    let opacity = OPACITY.fetch_add(1, SeqCst) as f64 / 100.0;
    until("the overlay's settings", || {
        // (again: those its start finds waiting are taken, but published with the next only)
        overlay.update_opacity("small", opacity, false);
        sleep(ms(20));
        overlay.shared().settings[0].1.opacity == opacity
    });
}

/// SteamVR told to quit at `quit`: all have let go in time. It is still there, shutting down
fn let_go(steam: &SteamVr, quit: Instant, what: &str) {
    until("the connection's end", || !steam.connected());
    let took = steam.closed_at().unwrap().duration_since(quit);
    println!("{what}: let go after {} ms", took.as_millis());
    assert!(took < LET_GO_WITHIN, "{what}: {took:?}");
    assert_eq!((steam.overlays(), steam.mirrors()), (0, 0));
}

/// A while later no one has connected to the SteamVR shutting down
fn stays_off(steam: &SteamVr) {
    let inits = steam.inits();
    sleep(ms(300));
    assert!(!steam.connected());
    assert_eq!(steam.inits(), inits);
}

fn clean(steam: SteamVr) {
    until("the last release", || !steam.connected());
    assert_eq!(steam.wrong(), [""; 0]);
}

#[test]
fn ocr_alone_lets_go_between_two_frames() {
    let steam = steamvr(ms(0), ms(0));
    // a recognition longer than the time there is
    let ocr = Ocr::start(ms(3000));
    ocr.reading();
    let_go(&steam, steam.quit(), "OCR, recognizing");
    ocr.goes_on();
    stays_off(&steam);
    steam.restart();
    ocr.reading();
    drop(ocr);
    clean(steam);
}

#[test]
fn ocr_alone_lets_go_after_a_slow_frame() {
    let steam = steamvr(ms(1000), ms(0));
    let ocr = Ocr::start(ms(10));
    ocr.reading();
    // at the beginning of a frame: the whole of it is waited for
    let begun = steam.frames();
    until("a frame's beginning", || steam.frames() > begun);
    let_go(&steam, steam.quit(), "OCR, in a frame of 1 s");
    ocr.goes_on();
    stays_off(&steam);
    // told once, not at each tick
    let failures = ocr.lines.lock().unwrap().iter().filter(|l| l.contains("could not open")).count();
    assert!(failures <= 1, "{failures}");
    steam.restart();
    ocr.reading();
    drop(ocr);
    clean(steam);
}

#[test]
fn the_overlay_alone_lets_go() {
    let steam = steamvr(ms(0), ms(0));
    let overlay = overlay();
    shown(&overlay);
    let_go(&steam, steam.quit(), "overlay");
    until("the overlay told off", || !overlay.shared().initialized);
    takes_settings(&overlay);
    stays_off(&steam);
    steam.restart();
    shown(&overlay);
    takes_settings(&overlay);
    drop(overlay);
    clean(steam);
}

#[test]
fn the_overlay_and_a_slow_ocr_let_go() {
    let steam = steamvr(ms(1000), ms(0));
    let (overlay, ocr) = (overlay(), Ocr::start(ms(10)));
    shown(&overlay);
    ocr.reading();
    let begun = steam.frames();
    until("a frame's beginning", || steam.frames() > begun);
    let quit = steam.quit();
    // the overlay does not wait for the OCR
    until("the overlay's end", || steam.overlays() == 0);
    assert!(steam.connected());
    let_go(&steam, quit, "overlay and OCR, in a frame of 1 s");
    takes_settings(&overlay);
    ocr.goes_on();
    stays_off(&steam);
    steam.restart();
    shown(&overlay);
    ocr.reading();
    drop((overlay, ocr));
    clean(steam);
}

/// The OCR connects first: the overlay gets its actions all the same. SteamVR not taking them, both go
/// on, the overlay with the older way to read the hands
#[test]
fn the_actions_of_a_connection_the_ocr_made_reach_the_overlay() {
    for error in [None, Some(4)] {
        let steam = SteamVr::start(Setup { register_errors: error.into_iter().collect(), ..setup(ms(0), ms(0)) });
        let ocr = Ocr::start(ms(10));
        ocr.reading();
        let lines = Arc::<Mutex<Vec<String>>>::default();
        let l = lines.clone();
        let overlay = overlay_logging(move |line| l.lock().unwrap().push(line));
        shown(&overlay);
        ocr.reading();
        assert_eq!(steam.registrations(), 1);
        assert_eq!(lines.lock().unwrap().iter().any(|l| l.contains("手を古い読み方で読みます")), error.is_some());
        drop((overlay, ocr));
        clean(steam);
    }
}

#[test]
fn a_paste_beside_the_quit_lets_go() {
    let steam = steamvr(ms(0), ms(100));
    let overlay = overlay();
    shown(&overlay);
    let app = Arc::new(AppName::watch(|_| {}));
    until("the app's name", || app.get().as_deref() == Some("VRChat"));
    // the keyboard's paste: the name looked up in SteamVR as it quits
    let paste = std::thread::spawn({
        let app = app.clone();
        move || app.get()
    });
    sleep(ms(20));
    let_go(&steam, steam.quit(), "overlay, a paste under way");
    assert_eq!(paste.join().unwrap().as_deref(), Some("VRChat"));
    // pasted without SteamVR: the name found before
    assert_eq!(app.get().as_deref(), Some("VRChat"));
    takes_settings(&overlay);
    stays_off(&steam);
    steam.restart();
    shown(&overlay);
    drop(overlay);
    clean(steam);
}

#[test]
fn nothing_in_use_stays_so_and_the_next_steamvr_is_joined() {
    let steam = steamvr(ms(0), ms(0));
    steam.quit();
    stays_off(&steam);
    steam.restart();
    let overlay = overlay();
    shown(&overlay);
    takes_settings(&overlay);
    drop(overlay);
    clean(steam);
}

/// SteamVR quits as the overlay gets ready: while its actions are registered, and between its overlays
#[test]
fn an_overlay_getting_ready_lets_go() {
    let steam = SteamVr::start(Setup { register: ms(500), overlay: ms(400), ..setup(ms(0), ms(0)) });
    let overlay = overlay();
    until("the registration", || steam.registrations() == 1);
    let_go(&steam, steam.quit(), "overlay, registering its actions (0.5 s)");
    stays_off(&steam);
    assert_eq!(steam.inits(), 1);
    steam.restart();
    until("the first overlay", || steam.overlays() >= 1);
    let_go(&steam, steam.quit(), "overlay, making its overlays (0.4 s each)");
    stays_off(&steam);
    assert!(!overlay.shared().initialized);
    steam.restart();
    shown(&overlay);
    drop(overlay);
    clean(steam);
}

#[test]
fn an_overlay_turned_off_beside_the_quit_lets_go() {
    let steam = steamvr(ms(0), ms(0));
    let mut overlay = overlay();
    for (wait, before) in [(0, true), (0, false), (30, false), (60, false)] {
        shown(&overlay);
        if before {
            overlay.stop();
            assert!(!steam.connected());
            steam.quit();
        } else {
            let quit = steam.quit();
            sleep(ms(wait));
            overlay.stop();
            let_go(&steam, quit, &format!("overlay, turned off {wait} ms after"));
        }
        takes_settings_stopped(&mut overlay);
        steam.restart();
    }
    drop(overlay);
    clean(steam);
}

/// Turned on again: it takes what was asked for while off
fn takes_settings_stopped(overlay: &mut Overlay) {
    overlay.start();
    takes_settings(overlay);
}

#[test]
fn a_steamvr_that_dies_without_a_word_is_let_go() {
    let steam = steamvr(ms(0), ms(0));
    let (overlay, ocr) = (overlay(), Ocr::start(ms(3000)));
    shown(&overlay);
    ocr.reading();
    let killed = Instant::now();
    steam.end();
    until("the connection's end", || !steam.connected());
    println!("killed, overlay and OCR: let go after {} ms", steam.closed_at().unwrap().duration_since(killed).as_millis());
    takes_settings(&overlay);
    steam.restart();
    shown(&overlay);
    ocr.reading();
    drop((overlay, ocr));
    until("the last release", || !steam.connected());
    // the dead server's picture alone: there is no one left to give it back to (D3d11Mirror::close)
    assert_eq!(steam.wrong(), ["VR_Shutdown with 1 mirror textures left"]);
}
