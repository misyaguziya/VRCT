//! The OCR's onnxruntime threads (vrct_ocr::cpu_session): they, and no other thread of the process, are
//! below normal priority, and they end with their session. In a process of its own (one test): it
//! looks at the process's threads.
use std::path::Path;
use vrct_backend::platform::thread_ids;
use vrct_ocr::cv::Img;
use vrct_ocr::detector::BubbleDetector;
use vrct_ocr::silero::SileroVad;
use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
use windows_sys::Win32::System::Threading::{
    GetThreadDescription, GetThreadPriority, OpenThread, THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL, THREAD_QUERY_INFORMATION,
};

/// Every thread's name and priority
fn threads() -> Vec<(String, i32)> {
    thread_ids().into_iter().filter_map(|id| unsafe {
        let thread = OpenThread(THREAD_QUERY_INFORMATION, 0, id);
        if thread.is_null() {
            return None; // it ended meanwhile
        }
        let priority = GetThreadPriority(thread);
        let mut text = std::ptr::null_mut();
        let named = GetThreadDescription(thread, &mut text) >= 0;
        CloseHandle(thread);
        let mut name = String::new();
        if named {
            let len = (0..).take_while(|&i| *text.add(i) != 0).count();
            name = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
            LocalFree(text.cast());
        }
        Some((name, priority))
    }).collect()
}

/// How many of the OCR's there are. They alone are lowered, and onnxruntime made none by itself
fn lowered() -> usize {
    let threads = threads();
    for (name, priority) in &threads {
        let wanted = if name == "ocr_onnx" { THREAD_PRIORITY_BELOW_NORMAL } else { THREAD_PRIORITY_NORMAL };
        assert_eq!(*priority, wanted, "{name:?} in {threads:?}");
        assert!(!name.contains("-op"), "{threads:?}");
    }
    threads.iter().filter(|(name, _)| name == "ocr_onnx").count()
}

#[test]
fn only_onnxruntimes_threads_of_the_ocr_are_lowered_and_they_end_with_it() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../data");
    // beside this test's exe (newer cargo versions run it from a folder of its own)
    let dll = std::env::current_exe().unwrap().with_file_name("onnxruntime.dll");
    if !dll.is_file() {
        std::fs::copy(data.join("../third_party/onnxruntime/onnxruntime.dll"), &dll).unwrap();
    }
    let frame = Img { w: 320, h: 240, c: 3, data: vec![90; 320 * 240 * 3] };
    let detector = || {
        let mut detector = BubbleDetector::new(&data.join("ocr/chatbox_yolox_tiny.onnx")).unwrap();
        detector.detect(&frame).unwrap();
        detector
    };

    // the VAD (its models come with `cargo xtask fetch-native`): no thread but its caller's
    let models = data.join("../third_party/faster-whisper");
    let mut vad = models.is_dir().then(|| SileroVad::new(&models).unwrap());
    let mut listen = || match &mut vad {
        Some(vad) => drop(vad.probability(&[0.0; 512]).unwrap()),
        None => eprintln!("SKIPPED: no Silero model in {}", models.display()),
    };
    listen();
    assert_eq!(lowered(), 0);

    // a thread of another part, made while the OCR gets ready
    let (stop, stopped) = std::sync::mpsc::channel::<()>();
    let bystander = std::thread::Builder::new().name("bystander".into()).spawn(move || {
        let _ = stopped.recv();
    }).unwrap();
    let open = detector();
    listen();
    assert_eq!(lowered(), vrct_ocr::onnx_threads() - 1);
    assert!(threads().iter().any(|(name, _)| name == "bystander"));
    drop(open);
    drop(stop);
    bystander.join().unwrap();

    // the OCR turned off and on again and again (Windows' own pool threads come and go)
    let before = threads();
    for _ in 0..10 {
        drop(detector());
        assert_eq!(lowered(), 0);
    }
    let after = threads();
    println!("threads before {before:?}\nafter {after:?}");
    assert!(after.len() < before.len() + 5);
}
