//! The OCR's onnxruntime threads (vrct_ocr::cpu_session): they, and no other thread of the process, are
//! below normal priority, and they end with their session. In a process of its own (one test): it
//! counts the process's threads.
use std::collections::HashSet;
use std::path::Path;
use vrct_backend::platform::thread_ids;
use vrct_ocr::cv::Img;
use vrct_ocr::detector::BubbleDetector;
use vrct_ocr::silero::SileroVad;
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{
    GetCurrentThreadId, GetThreadPriority, OpenThread, THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL, THREAD_QUERY_INFORMATION,
};

fn priority(id: u32) -> i32 {
    unsafe {
        let thread = OpenThread(THREAD_QUERY_INFORMATION, 0, id);
        assert!(!thread.is_null(), "thread {id}");
        let priority = GetThreadPriority(thread);
        CloseHandle(thread);
        priority
    }
}

#[test]
fn only_onnxruntimes_threads_of_the_ocr_are_lowered_and_they_end_with_it() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../data");
    let frame = Img { w: 320, h: 240, c: 3, data: vec![90; 320 * 240 * 3] };
    let detector = || {
        let mut detector = BubbleDetector::new(&data.join("ocr/chatbox_yolox_tiny.onnx")).unwrap();
        detector.detect(&frame).unwrap();
        detector
    };
    // what onnxruntime keeps for the process is made first
    drop(detector());
    let before = thread_ids();

    // the VAD (its models come with `cargo xtask fetch-native`): one thread, its caller's
    let models = data.join("../third_party/faster-whisper");
    let mut vad = models.is_dir().then(|| SileroVad::new(&models).unwrap());
    let mut listen = || match &mut vad {
        Some(vad) => drop(vad.probability(&[0.0; 512]).unwrap()),
        None => eprintln!("SKIPPED: no Silero model in {}", models.display()),
    };
    listen();
    assert_eq!(thread_ids(), before);

    let (stop, stopped) = std::sync::mpsc::channel::<()>();
    let (tell, told) = std::sync::mpsc::channel();
    // a thread of another part, made while the OCR gets ready
    let bystander = std::thread::spawn(move || {
        tell.send(unsafe { GetCurrentThreadId() }).unwrap();
        let _ = stopped.recv();
    });
    let other = told.recv().unwrap();
    let open = detector();
    let made: HashSet<u32> = thread_ids().difference(&before).copied().filter(|&id| id != other).collect();
    println!("{} threads for the detector", made.len());
    assert_eq!(made.len(), vrct_ocr::onnx_threads() - 1);
    assert!(made.iter().all(|&id| priority(id) == THREAD_PRIORITY_BELOW_NORMAL));
    listen();
    for id in before.iter().copied().chain([other, unsafe { GetCurrentThreadId() }]) {
        assert_eq!(priority(id), THREAD_PRIORITY_NORMAL, "thread {id}");
    }
    drop(open);
    drop(stop);
    bystander.join().unwrap();

    // the OCR turned off and on again and again
    for _ in 0..10 {
        drop(detector());
    }
    assert_eq!(thread_ids(), before);
}
