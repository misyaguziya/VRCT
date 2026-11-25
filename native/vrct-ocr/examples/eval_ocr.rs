//! P6 の評価: 切り出した吹き出しの画像を、VRCT と同じ RapidOCR の読み方 (readtext_bgr、信頼度の下限 0) で読み、
//! 結果と時間を JSON で書く。配布物には入らない。
//!
//!     cargo run --release -p vrct-ocr --example eval_ocr -- <rapidocr models dir> <in.json> <out.json>
//!
//! 入力: [{"id", "png", "language"}] (language は VRCT の OCR の言語名、"auto" は PP-OCRv6 small)。
//! 出力: [{"id", "language", "lines": [{text, confidence, left, right, top, bottom}], "ms"}]。言語ごとに 1 回だけ空打ちで温める。
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;
use vrct_ocr::cv::Img;
use vrct_ocr::engine::{readtext_bgr, reader, resolve_model_spec};

fn read_bgr(path: &str) -> Img {
    let rgb = image::open(path).unwrap_or_else(|e| panic!("{path}: {e}")).to_rgb8();
    let (w, h) = (rgb.width() as usize, rgb.height() as usize);
    Img { w, h, c: 3, data: rgb.pixels().flat_map(|p| [p[2], p[1], p[0]]).collect() }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (models, input, output) = (Path::new(&a[0]), &a[1], &a[2]);
    vrct_ocr::init_ort().unwrap();
    let items: Vec<Value> = serde_json::from_slice(&std::fs::read(input).unwrap()).unwrap();
    let mut readers = HashMap::new();
    let mut out = vec![];
    for item in &items {
        let language = item["language"].as_str().unwrap();
        let crop = read_bgr(item["png"].as_str().unwrap());
        let r = readers.entry(language.to_string()).or_insert_with(|| {
            let mut r = reader(models, resolve_model_spec(language).unwrap_or_else(|| panic!("no model for {language}"))).unwrap();
            readtext_bgr(&mut r, &crop, 0.0).unwrap();
            r
        });
        let t = Instant::now();
        let lines = readtext_bgr(r, &crop, 0.0).unwrap();
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        // bottom is not serialized with Line (it is not in the Python reference); the scoring needs it
        let lines: Vec<Value> = lines.iter().map(|l| {
            let mut v = serde_json::to_value(l).unwrap();
            v["bottom"] = json!(l.bottom);
            v
        }).collect();
        out.push(json!({"id": item["id"], "language": language, "lines": lines, "ms": ms}));
    }
    std::fs::write(output, serde_json::to_vec_pretty(&out).unwrap()).unwrap();
}
