//! Compare Silero frame probabilities through the last chunk before Python first ended a segment.
//! The model is faster-whisper's: VRCT_SILERO_ASSETS, or the repository's .venv.
use serde_json::Value;
use std::path::{Path, PathBuf};
use vrct_audio::audioop::{self, Pcm16MonoNormalizer};
use vrct_audio::vad::FRAME_SAMPLES;
use vrct_ocr::silero::SileroVad;

fn native() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The samples of a PCM16 WAV file (the "data" chunk)
fn wav_data(path: &Path) -> Vec<u8> {
    let bytes = std::fs::read(path).unwrap();
    let mut pos = 12;
    while pos + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        if &bytes[pos..pos + 4] == b"data" {
            return bytes[pos + 8..pos + 8 + size].to_vec();
        }
        pos += 8 + size + size % 2;
    }
    panic!("no data chunk in {}", path.display());
}

#[test]
fn silero_probabilities_match_python_before_the_first_segment_end() {
    let assets = std::env::var_os("VRCT_SILERO_ASSETS").map(PathBuf::from)
        .unwrap_or_else(|| native().join("../.venv/Lib/site-packages/faster_whisper/assets"));
    if !["silero_encoder_v5.onnx", "silero_decoder_v5.onnx"].iter().all(|name| assets.join(name).is_file()) {
        eprintln!("SKIPPED: no Silero model in {}", assets.display());
        return;
    }
    let data: Value = serde_json::from_slice(&std::fs::read(native().join("testdata/audio/vad.json")).unwrap()).unwrap();
    let step = data["chunk_frames"].as_u64().unwrap() as usize * 4;
    for run in data["runs"].as_array().unwrap() {
        let label = format!("{} max {}", run["stream"], run["max_speech_frames"]);
        let mono: Vec<u8> = run["clips"].as_array().unwrap().iter()
            .flat_map(|c| wav_data(&native().join(format!("testdata/whisper/audio/{}.wav", c.as_str().unwrap()))))
            .collect();
        let up = audioop::ratecv(&mono, 2, 1, 16000, 48000, None, 1, 0).unwrap().0;
        let stereo: Vec<u8> = up.as_chunks::<2>().0.iter().flat_map(|s| [s[0], s[1], s[0], s[1]]).collect();
        // The old Python segmenter could reset Silero in the first ending chunk. Exclude that
        // entire chunk so both models have seen precisely the same uninterrupted stream.
        let first_end_chunk = run["segments"][0]["chunk"].as_u64().unwrap() as usize;
        let mut normalizer = Pcm16MonoNormalizer::new(48000, 2, 2);
        let prefix = normalizer.process(&stereo[..first_end_chunk * step]).unwrap();
        let mut silero = SileroVad::new(&assets).unwrap();
        let (frames, _) = prefix.as_chunks::<{ 2 * FRAME_SAMPLES }>();
        assert!(!frames.is_empty(), "{label}: empty probability prefix");
        for (i, frame) in frames.iter().enumerate() {
            let samples: Vec<f32> = frame.as_chunks::<2>().0.iter()
                .map(|&s| f32::from(i16::from_le_bytes(s)) / 32768.0).collect();
            let got = silero.probability(&samples).unwrap();
            assert_eq!(f64::from(got), run["probs"][i].as_f64().unwrap(), "{label}: frame {i}");
        }
    }
}
