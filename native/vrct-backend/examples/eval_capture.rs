//! Replay a deterministic 48 kHz microphone recording through VRCT's capture paths.
//! Phrase bounds and decision times use microphone sample indices until JSON serialization.
use anyhow::{bail, ensure, Context, Result};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Async, FixedAsync, Resampler, SincInterpolationParameters};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;
use vrct_audio::audioop;
use vrct_audio::vad::{
    FrameProbability, SpeechSegment, VadRecognizer, VadSegmenter, FRAME_SAMPLES,
};
use vrct_audio::EnergyDetector;
use vrct_ct2::best_compute_type;
use vrct_ocr::silero::SileroVad;
use vrct_whisper::{TranscribeOptions, WhisperModel};

const MIC: usize = 48_000;
const ASR: usize = 16_000;
const RATIO: usize = MIC / ASR;
const CHUNK: usize = 1024;
const VARIANTS: [&str; 9] = [
    "energy-ratecv",
    "energy-fixed",
    "energy-sinc",
    "vad-current-ratecv",
    "vad-current-sinc",
    "vad-new-sinc",
    "vad-new-800",
    "vad-new-1000",
    "vad-new-800-ratecv",
];
const USAGE: &str = "eval_capture --data DIR --silero DIR --whisper DIR --device cuda|cpu --langs ja,en --n 30 --seed 1 --out FILE [--variants NAME,...] [--dump-wav DIR] [--prompt FILE]";

struct Args {
    data: PathBuf,
    silero: PathBuf,
    whisper: PathBuf,
    device: String,
    langs: Vec<String>,
    n: usize,
    seed: u64,
    out: PathBuf,
    dump: Option<PathBuf>,
    variants: Vec<String>,
    /// --prompt FILE: {"ja": "...", "en": "..."}, Whisper's initial prompt per language
    prompt: Option<Value>,
}

fn list(s: &str, allowed: &[&str]) -> Result<Vec<String>> {
    let mut result = Vec::new();
    for name in s.split(',').map(str::trim) {
        ensure!(
            allowed.contains(&name),
            "unknown choice {name:?} (choose from {})",
            allowed.join(", ")
        );
        ensure!(!result.iter().any(|v| v == name), "duplicate choice {name}");
        result.push(name.to_owned());
    }
    Ok(result)
}

fn args() -> Result<Args> {
    let mut flags = BTreeMap::new();
    let mut it = std::env::args().skip(1);
    while let Some(key) = it.next() {
        ensure!(
            matches!(
                key.as_str(),
                "--data"
                    | "--silero"
                    | "--whisper"
                    | "--device"
                    | "--langs"
                    | "--n"
                    | "--seed"
                    | "--out"
                    | "--variants"
                    | "--dump-wav"
                    | "--prompt"
            ),
            "{USAGE}"
        );
        let value = it
            .next()
            .filter(|v| !v.starts_with("--"))
            .with_context(|| format!("missing value for {key}"))?;
        ensure!(
            flags.insert(key.clone(), value).is_none(),
            "duplicate {key}"
        );
    }
    let required = |k: &str| {
        flags
            .get(k)
            .map(PathBuf::from)
            .with_context(|| format!("missing {k}\n{USAGE}"))
    };
    let value =
        |k: &str, default: &str| flags.get(k).cloned().unwrap_or_else(|| default.to_owned());
    let device = value("--device", "cuda");
    ensure!(
        matches!(device.as_str(), "cuda" | "cpu"),
        "expected --device cuda or cpu"
    );
    let n = value("--n", "30").parse().context("invalid --n")?;
    ensure!(n > 0, "--n must be positive");
    Ok(Args {
        data: required("--data")?,
        silero: required("--silero")?,
        whisper: required("--whisper")?,
        device,
        langs: list(&value("--langs", "ja,en"), &["ja", "en", "ko", "zh"])?,
        n,
        seed: value("--seed", "1").parse().context("invalid --seed")?,
        out: required("--out")?,
        dump: flags.get("--dump-wav").map(PathBuf::from),
        variants: list(&value("--variants", &VARIANTS.join(",")), &VARIANTS)?,
        prompt: flags.get("--prompt")
            .map(|p| -> Result<Value> { Ok(serde_json::from_slice(&std::fs::read(p).with_context(|| p.clone())?)?) })
            .transpose()?,
    })
}

fn seconds(samples: usize) -> f64 {
    samples as f64 / MIC as f64
}

fn bytes(samples: &[i16]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
}

fn floats(raw: &[u8]) -> Vec<f32> {
    raw.as_chunks::<2>().0.iter()
        .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0)
        .collect()
}

fn quantize(value: f32) -> i16 {
    (value * 32768.0).round() as i16
}

fn sinc(ratio: f64) -> Result<Async<f32>> {
    Ok(Async::new_sinc(
        ratio,
        1.0,
        &SincInterpolationParameters::default(),
        CHUNK,
        1,
        FixedAsync::Input,
    )?)
}

fn resample_clip(filter: &mut Async<f32>, samples: &[f32]) -> Result<Vec<f32>> {
    let input = InterleavedSlice::new(samples, 1, samples.len())?;
    Ok(filter.process_all(&input, samples.len(), None)?.take_data())
}

// A language has its own RNG so filtering/reordering --langs or --variants cannot change its stream.
struct Rng(u64);

impl Rng {
    fn new(seed: u64, lang: &str) -> Self {
        let state = lang
            .bytes()
            .fold(seed, |s, b| (s ^ u64::from(b)).wrapping_mul(0x100000001b3));
        Self(state.max(1))
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545f4914f6cdd1d)
    }

    fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + ((u128::from(self.next()) * (hi - lo + 1) as u128) >> 64) as usize
    }

    fn white(&mut self) -> f32 {
        (self.next() >> 40) as f32 * (2.0 / 16_777_216.0) - 1.0
    }
}

fn gap(stream: &mut Vec<f32>, events: &mut Vec<Value>, rng: &mut Rng) {
    let begin = stream.len();
    let len = rng.range(MIC * 3 / 2, MIC * 4);
    stream.resize(begin + len, 0.0);
    if rng.range(0, 1) == 0 {
        return;
    }

    let margin = MIC * 3 / 10;
    let (kind, sound) = match rng.range(0, 2) {
        0 => {
            let clicks = rng.range(3, 6);
            let width = MIC / 200;
            let mut train = Vec::new();
            let mut at = 0;
            for i in 0..clicks {
                train.resize(at, 0.0);
                train.extend((0..width).map(|_| 0.2512 * rng.white()));
                let left = clicks - i - 1;
                if left > 0 {
                    // Leave room for all remaining clicks in the shortest possible gap.
                    let max_step = len - 2 * margin - width - at - (left - 1) * (MIC / 10);
                    at += rng.range(MIC / 10, max_step.min(3 * MIC / 10));
                }
            }
            ("click", train)
        }
        1 => (
            "burst",
            (0..MIC * 3 / 10)
                .map(|_| 0.031623 * 3.0_f32.sqrt() * rng.white())
                .collect(),
        ),
        _ => (
            "tone",
            (0..MIC / 5)
                .map(|i| {
                    0.031623
                        * 2.0_f32.sqrt()
                        * (std::f32::consts::TAU * (i % 48) as f32 / 48.0).sin()
                })
                .collect(),
        ),
    };
    let start = begin + rng.range(margin, len - margin - sound.len());
    let end = start + sound.len();
    stream[start..end].copy_from_slice(&sound);
    events.push(json!({"kind":kind, "start":seconds(start), "end":seconds(end)}));
}

fn wav_path(data: &Path, lang: &str, id: &str) -> PathBuf {
    data.join(lang).join(format!("{id}.wav"))
}

fn build_stream(args: &Args, refs: &Value, ids: &[&str], lang: &str) -> Result<(Vec<i16>, Value)> {
    let mut up = sinc(RATIO as f64)?;
    let mut rng = Rng::new(args.seed, lang);
    let mut mix = Vec::new();
    let mut utterances = Vec::new();
    let mut events = Vec::new();
    for &id in ids {
        gap(&mut mix, &mut events, &mut rng);
        let path = wav_path(&args.data, lang, id);
        let (mut audio, rate) = read_wav(path.to_str().context("invalid WAV path")?)?;
        ensure!(!audio.is_empty(), "empty WAV: {}", path.display());
        // 20 ms windows of the clip, and that many mic samples each
        let window = rate / 50;
        let step = MIC / 50;
        // FLEURS levels range from -60 to -18 dBFS RMS. A talker at a mic: the clip's loudest
        // 20 ms windows (90th percentile) at -20 dBFS, varied by -8..+2 dB, never clipping.
        let mut windows: Vec<f32> = audio.chunks(window)
            .map(|w| (w.iter().map(|s| s * s).sum::<f32>() / w.len() as f32).sqrt()).collect();
        windows.sort_by(f32::total_cmp);
        let level = windows[windows.len() * 9 / 10].max(1e-6);
        let peak = audio.iter().fold(0.0f32, |m, s| m.max(s.abs())).max(1e-6);
        let target = 0.1 * 10f32.powf(rng.range(0, 10) as f32 / 20.0 - 0.4);
        let gain = (target / level).min(0.9 / peak);
        audio.iter_mut().for_each(|s| *s *= gain);
        let start = mix.len();
        if rate == MIC {
            mix.extend_from_slice(&audio);
        } else {
            mix.extend(resample_clip(&mut up, &audio)?);
        }
        let text = refs["text"][lang][id]
            .as_str()
            .with_context(|| format!("missing {lang}/{id} reference"))?;
        // FLEURS clips carry silence and room noise around the speech: the speech is the 20 ms
        // windows less than 25 dB below the clip's level (latency is measured from its end)
        let floor = level * gain * 0.056;
        let loud: Vec<usize> = audio.chunks(window).enumerate()
            .filter(|(_, w)| (w.iter().map(|s| s * s).sum::<f32>() / w.len() as f32).sqrt() > floor)
            .map(|(i, _)| i).collect();
        let speech = |i: usize| seconds(start + i * step);
        let (speech_start, speech_end) = match (loud.first(), loud.last()) {
            (Some(&a), Some(&b)) => (speech(a), speech(b + 1).min(seconds(mix.len()))),
            _ => (seconds(start), seconds(mix.len())),
        };
        utterances.push(json!({"id": id, "text": text, "start": seconds(start), "end": seconds(mix.len()),
                               "speech_start": speech_start, "speech_end": speech_end}));
    }
    gap(&mut mix, &mut events, &mut rng);
    // One-pole filtered white noise. For uniform [-1,1), Var(y) = gain² / (3 * (1 - pole²)).
    let pole = 0.94_f32;
    let gain = 0.0031623 * (3.0 * (1.0 - pole * pole)).sqrt();
    let mut bed = 0.0;
    // A short smoke recording and its full-length counterpart share the same bed.
    let mut noise_rng = Rng::new(!args.seed, lang);
    let info = json!({"seconds":seconds(mix.len()), "utterances":utterances, "events":events});
    Ok((
        mix.into_iter()
            .map(|s| {
                bed = pole * bed + gain * noise_rng.white();
                quantize(s + bed)
            })
            .collect(),
        info,
    ))
}

// Keep the association between delay-compensated 16 kHz samples and the 48 kHz device
// read that made them available. Both sinc VADs replay exactly these blocks.
struct SincStream {
    pcm: Vec<i16>,
    blocks: Vec<(usize, usize)>, // (cumulative output samples, cumulative input samples)
}

impl SincStream {
    fn new(mic: &[i16]) -> Result<Self> {
        let mut filter = sinc(1.0 / RATIO as f64)?;
        let mut skip = filter.output_delay();
        let target = mic.len().div_ceil(RATIO);
        let mut pcm = Vec::with_capacity(target);
        let mut blocks = Vec::new();
        let mut read = 0;
        while pcm.len() < target {
            let end = (read + CHUNK).min(mic.len());
            let mut input = [0.0; CHUNK];
            for (dst, &src) in input.iter_mut().zip(&mic[read..end]) {
                *dst = f32::from(src) / 32768.0;
            }
            read = end; // zero extension after EOF drains the filter without advancing the clock
            let block = InterleavedSlice::new(&input[..], 1, CHUNK)?;
            let out = filter.process(&block, None)?.take_data();
            let offset = skip.min(out.len());
            skip -= offset;
            pcm.extend(
                out[offset..]
                    .iter()
                    .take(target - pcm.len())
                    .map(|&s| quantize(s)),
            );
            blocks.push((pcm.len(), read));
        }
        Ok(Self { pcm, blocks })
    }

    /// The same blocks through the app's converter (audioop.ratecv, as Pcm16MonoNormalizer)
    fn ratecv(mic: &[i16]) -> Result<Self> {
        let (mut pcm, mut blocks, mut state, mut read) = (Vec::new(), Vec::new(), None, 0);
        for chunk in mic.chunks(CHUNK) {
            let (out, next) = audioop::ratecv(&bytes(chunk), 2, 1, MIC as u32, ASR as u32, state.as_ref(), 1, 0)
                .map_err(anyhow::Error::msg)?;
            state = Some(next);
            pcm.extend(out.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)));
            read += chunk.len();
            blocks.push((pcm.len(), read));
        }
        Ok(Self { pcm, blocks })
    }

    fn available_at(&self, end: usize) -> usize {
        self.blocks[self.blocks.partition_point(|&(out, _)| out < end)].1
    }
}

#[derive(Default)]
struct Phrase {
    start: usize,
    end: usize,
    decided_at: usize,
    pcm: Vec<u8>,
}

impl Phrase {
    fn append(&mut self, start: usize, end: usize, at: usize, pcm: Vec<u8>) {
        if self.pcm.is_empty() {
            self.start = start;
        }
        self.end = end;
        self.decided_at = at;
        self.pcm.extend(pcm);
    }
}

/// `fixed`: the pause is from the end of the speech in a piece to the start of the speech in the
/// next, and not while a piece is being recorded (transcriber.rs after the fix); else between
/// deliveries (before it).
fn energy(mic: &[i16], fixed: bool) -> Result<Vec<Phrase>> {
    let mut detector = EnergyDetector::new(
        MIC as u32, CHUNK, 300.0, false, 3.0, 3.0, 1.0, 0.8, 0.3, 0.5, 0.15, 1.5,
    )
    .map_err(anyhow::Error::msg)?;
    let mut phrases = Vec::new();
    let mut pending = Phrase::default();
    let mut read = 0;
    let mut last_loud_end = 0;
    let keep = (MIC / 2).div_ceil(CHUNK) * CHUNK;
    // fixed: the first loud chunk of the piece being recorded, the last loud chunk of pending
    let mut voice_start: Option<usize> = None;
    let mut spoken = 0;
    loop {
        if detector.waiting() {
            voice_start = None;
        }
        // transcribe_queue merges pieces. It concatenates only emitted PCM.
        let timer = if fixed { spoken } else { pending.decided_at };
        if !pending.pcm.is_empty() && read > timer + 3 * MIC && (!fixed || detector.waiting()) {
            pending.decided_at = timer + 3 * MIC + 1;
            phrases.push(std::mem::take(&mut pending));
        }
        let (action, piece) = detector
            .before_read(seconds(read))
            .map_err(anyhow::Error::msg)?;
        if let Some(pcm) = piece {
            // finish() trims quiet chunks beyond non_speaking_duration, including on a time split.
            let end = read.min(last_loud_end + keep);
            let start = voice_start.take().unwrap_or(read);
            if fixed && !pending.pcm.is_empty() && start > spoken + 3 * MIC {
                pending.decided_at = read;
                phrases.push(std::mem::take(&mut pending));
            }
            pending.append(end - pcm.len() / 2, end, read, pcm);
            spoken = last_loud_end;
            if pending.pcm.len() >= 15 * MIC * 2 {
                phrases.push(std::mem::take(&mut pending));
            }
        }
        if action != "READ" {
            continue;
        }
        if read == mic.len() {
            break;
        }
        let end = (read + CHUNK).min(mic.len());
        let level = detector
            .push(&bytes(&mic[read..end]), seconds(end))
            .map_err(anyhow::Error::msg)?;
        if level > 300 {
            voice_start.get_or_insert(read);
            last_loud_end = end;
        }
        read = end;
    }
    detector.cancel();
    if !pending.pcm.is_empty() {
        // The finite recording can end before the merge timer. Let that timer expire.
        pending.decided_at = if fixed { spoken } else { pending.decided_at } + 3 * MIC + 1;
        phrases.push(pending);
    }
    Ok(phrases)
}

struct Silero(SileroVad);

impl FrameProbability for Silero {
    fn probability(&mut self, frame: &[f32]) -> std::result::Result<f32, String> {
        self.0.probability(frame).map_err(|e| e.to_string())
    }
    fn reset(&mut self) {
        self.0.reset();
    }
}

fn current_vad(mic: &[i16], resampled: Option<&SincStream>, silero: &Path) -> Result<Vec<Phrase>> {
    let model = SileroVad::new(silero).map_err(anyhow::Error::from_boxed)?;
    let segmenter = VadSegmenter::new(Silero(model), 10_000);
    let rate = if resampled.is_some() { ASR } else { MIC };
    let mut vad = VadRecognizer::new(rate as u32, 2, 1, segmenter);
    let mut phrases = Vec::new();
    let mut record = |seg: SpeechSegment, read: usize| {
        let end = seg.start_sample + seg.audio.len() / 2;
        phrases.push(Phrase {
            start: seg.start_sample * RATIO,
            end: (end * RATIO).min(mic.len()),
            decided_at: read,
            pcm: seg.audio,
        });
    };

    let mut process = |chunk: &[i16], read: usize| -> Result<()> {
        for seg in vad.process(&bytes(chunk)).map_err(anyhow::Error::msg)? {
            record(seg, read);
        }
        Ok(())
    };
    if let Some(stream) = resampled {
        let mut prev = 0;
        for &(out, read) in &stream.blocks {
            process(&stream.pcm[prev..out], read)?;
            prev = out;
        }
    } else {
        let mut read = 0;
        for chunk in mic.chunks(CHUNK) {
            read += chunk.len();
            process(chunk, read)?;
        }
    }
    if let Some(seg) = vad.flush().map_err(anyhow::Error::msg)? {
        record(seg, mic.len());
    }
    Ok(phrases)
}

#[derive(Default)]
struct Regions {
    start: Option<usize>,
    low: Option<usize>,
    // Completed low-probability intervals eligible for a max-duration split.
    silences: Vec<std::ops::Range<usize>>,
    // (unpadded start, unpadded end, observed through), all at 16 kHz
    finished: Vec<(usize, usize, usize)>,
    // the silence that ends a region (speech.cpp: 500 ms)
    end_silence: usize,
}

impl Regions {
    fn emit(&mut self, start: usize, end: usize, observed: usize) {
        if end - start >= ASR / 4 {
            self.finished.push((start, end, observed));
        }
    }

    fn frame(&mut self, at: usize, end: usize, prob: f32) {
        let Some(start) = self.start else {
            if prob >= 0.5 {
                self.start = Some(at);
            }
            return;
        };
        const MIN_SPLIT_SILENCE: usize = 98 * ASR / 1000;
        if prob < 0.35 {
            let low = *self.low.get_or_insert(at);
            if end - low >= self.end_silence {
                self.emit(start, low, end);
                self.start = None;
                self.low = None;
                self.silences.clear();
                return;
            }
        } else if let Some(low) = self.low.take() {
            if at - low > MIN_SPLIT_SILENCE {
                self.silences.push(low..at);
            }
        }

        let limit = start + 10 * ASR;
        if end >= limit {
            let active_low = self.low.map(|low| low..end);
            let silence = self
                .silences
                .iter()
                .chain(active_low.iter())
                .filter(|s| s.len() > MIN_SPLIT_SILENCE)
                .max_by_key(|s| s.len())
                .cloned();
            let in_silence = silence.is_some() && silence == active_low;
            let (cut, resume) = silence.map_or((limit, limit), |s| (s.start, s.end));
            self.emit(start, cut, end);
            // A split in an ongoing silence waits for a new positive onset. For an earlier
            // split, retain the already-observed speech and candidate silences after it.
            self.start = (!in_silence).then_some(resume);
            self.silences.retain(|s| s.start >= resume);
            self.low = self
                .low
                .filter(|_| self.start.is_some())
                .map(|s| s.max(resume));
        }
    }
}

fn new_vad(stream: &SincStream, mic_len: usize, silero: &Path, end_silence_ms: usize) -> Result<Vec<Phrase>> {
    let mut vad = SileroVad::new(silero).map_err(anyhow::Error::from_boxed)?;
    let mut regions = Regions { end_silence: end_silence_ms * ASR / 1000, ..Regions::default() };
    for (i, samples) in stream.pcm.chunks(FRAME_SAMPLES).enumerate() {
        let mut frame = [0.0; FRAME_SAMPLES];
        for (dst, &s) in frame.iter_mut().zip(samples) {
            *dst = f32::from(s) / 32768.0;
        }
        let p = vad.probability(&frame).map_err(anyhow::Error::from_boxed)?;
        let at = i * FRAME_SAMPLES;
        regions.frame(at, at + samples.len(), p);
    }
    if let Some(start) = regions.start {
        regions.emit(start, stream.pcm.len(), stream.pcm.len());
    }
    let pad = 300 * ASR / 1000;
    Ok(regions
        .finished
        .into_iter()
        .map(|(start, end, observed)| {
            let start = start.saturating_sub(pad);
            // only what has been heard when the region ends, as the app's segmenter
            let end = (end + pad).min(observed);
            Phrase {
                start: start * RATIO,
                end: (end * RATIO).min(mic_len),
                decided_at: stream.available_at(end.max(observed)),
                pcm: bytes(&stream.pcm[start..end]),
            }
        })
        .collect())
}

// the config defaults (WHISPER: avg_logprob / no_speech_prob / no_repeat_ngram_size)
const AVG_LOGPROB: f64 = -0.8;
const NO_SPEECH_PROB: f64 = 0.6;

/// The samples of a 16 kHz mono 16 bit PCM WAVE file, as LocalWhisperProvider converts them
/// A clip at 16 kHz (FLEURS) or 48 kHz (JSUT, VCTK: the mic's own rate, nothing upsampled)
fn read_wav(path: &str) -> Result<(Vec<f32>, usize)> {
    let bytes = std::fs::read(path).with_context(|| path.to_string())?;
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        bail!("{path}: not a WAVE file");
    }
    let (mut at, mut format, mut data) = (12, None, None);
    while at + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into()?) as usize;
        let body = &bytes[at + 8..(at + 8 + size).min(bytes.len())];
        match &bytes[at..at + 4] {
            b"fmt " if body.len() >= 16 => format = Some(body[..16].to_vec()),
            b"data" => data = Some(body),
            _ => {}
        }
        at += 8 + size + (size & 1);
    }
    let (format, data) = (
        format.context("no fmt chunk")?,
        data.context("no data chunk")?,
    );
    let field = |at: usize, len: usize| {
        format[at..at + len]
            .iter()
            .rev()
            .fold(0u32, |v, b| v << 8 | u32::from(*b))
    };
    // PCM, 1 channel, 16000 or 48000 Hz, 16 bit
    let rate = field(4, 4) as usize;
    if (field(0, 2), field(2, 2), field(14, 2)) != (1, 1, 16) || !matches!(rate, ASR | MIC) {
        bail!("{path}: not 16 or 48 kHz mono 16 bit PCM");
    }
    Ok((data
        .as_chunks::<2>().0.iter()
        .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
        .collect(), rate))
}

/// transcriber.rs の Engine::Whisper と同じオプションと区間の除き方 (言語は指定する)
fn transcribe(model: &WhisperModel, audio: &[f32], language: &str, prompt: Option<&str>) -> Result<String> {
    let options = TranscribeOptions {
        language: Some(language.to_string()),
        log_prob_threshold: Some(AVG_LOGPROB),
        no_speech_threshold: Some(NO_SPEECH_PROB),
        without_timestamps: true,
        initial_prompt: prompt.map(String::from),
        ..Default::default()
    };
    let (segments, _) = model.transcribe(audio, &options)?;
    Ok(segments
        .iter()
        .filter(|s| !(s.avg_logprob < AVG_LOGPROB || f64::from(s.no_speech_prob) > NO_SPEECH_PROB))
        .map(|s| s.text.as_str())
        .collect())
}

fn whisper_audio(variant: &str, pcm: &[u8], down: &mut Async<f32>) -> Result<Vec<f32>> {
    match variant {
        "energy-ratecv" | "energy-fixed" => Ok(floats(
            &audioop::convert(pcm, MIC as u32, 2, ASR as u32, 2).map_err(anyhow::Error::msg)?,
        )),
        "energy-sinc" => Ok(resample_clip(down, &floats(pcm))?
            .into_iter()
            .map(|s| f32::from(quantize(s)) / 32768.0)
            .collect()),
        "vad-current-ratecv" | "vad-current-sinc" | "vad-new-sinc" | "vad-new-800" | "vad-new-1000"
        | "vad-new-800-ratecv" => Ok(floats(pcm)),
        _ => bail!("unknown variant {variant}"),
    }
}

fn main() -> Result<()> {
    let args = args()?;
    let manifest = args.data.join("refs.json");
    let refs: Value = serde_json::from_slice(
        &std::fs::read(&manifest).with_context(|| manifest.display().to_string())?,
    )?;
    let ids = refs["ids"].as_array().context("expected refs.ids array")?;
    ensure!(
        args.n <= ids.len(),
        "requested {} utterances, manifest contains {}",
        args.n,
        ids.len()
    );
    let ids: Vec<&str> = ids[..args.n]
        .iter()
        .map(|id| id.as_str().context("expected a string in refs.ids"))
        .collect::<Result<_>>()?;
    let whisper = WhisperModel::new(
        &args.whisper,
        &args.device,
        0,
        best_compute_type(&args.device, 0, ""),
    )?;
    let warm = wav_path(&args.data, &args.langs[0], ids[0]);
    let (warm, rate) = read_wav(warm.to_str().context("invalid warmup path")?)?;
    let warm = if rate == MIC { resample_clip(&mut sinc(1.0 / RATIO as f64)?, &warm)? } else { warm };
    transcribe(&whisper, &warm, &args.langs[0], None)?;

    let mut streams = BTreeMap::new();
    let mut runs = Vec::new();
    let mut down = sinc(1.0 / RATIO as f64)?;
    for lang in &args.langs {
        let (mic, info) = build_stream(&args, &refs, &ids, lang)?;
        streams.insert(lang, info);
        if let Some(dir) = &args.dump {
            std::fs::create_dir_all(dir)?;
            std::fs::write(
                dir.join(format!("{lang}.wav")),
                audioop::wav(&bytes(&mic), MIC as u32, 2),
            )?;
        }
        let needs_sinc = args
            .variants
            .iter()
            .any(|v| matches!(v.as_str(), "vad-current-sinc" | "vad-new-sinc" | "vad-new-800" | "vad-new-1000"));
        let normalized = needs_sinc.then(|| SincStream::new(&mic)).transpose()?;
        for variant in &args.variants {
            let phrases = match variant.as_str() {
                "energy-ratecv" | "energy-sinc" => energy(&mic, false)?,
                "energy-fixed" => energy(&mic, true)?,
                // "current": the app's segmenter (since 2026-11-25 the speech.cpp-like one, 800 ms)
                "vad-current-ratecv" => current_vad(&mic, None, &args.silero)?,
                "vad-current-sinc" => current_vad(&mic, normalized.as_ref(), &args.silero)?,
                "vad-new-sinc" | "vad-new-800" | "vad-new-1000" => new_vad(
                    normalized.as_ref().context("missing sinc stream")?,
                    mic.len(),
                    &args.silero,
                    match variant.as_str() { "vad-new-800" => 800, "vad-new-1000" => 1000, _ => 500 },
                )?,
                "vad-new-800-ratecv" => new_vad(&SincStream::ratecv(&mic)?, mic.len(), &args.silero, 800)?,
                _ => bail!("unknown variant {variant}"),
            };
            eprintln!("{lang}/{variant}: {} final phrases", phrases.len());
            let mut results = Vec::with_capacity(phrases.len());
            for phrase in phrases {
                let audio = whisper_audio(variant, &phrase.pcm, &mut down)?;
                let start = Instant::now();
                let text = transcribe(&whisper, &audio, lang, args.prompt.as_ref().and_then(|p| p[lang.as_str()].as_str()))?;
                let asr_ms = start.elapsed().as_secs_f64() * 1000.0;
                results.push(
                    json!({"start":seconds(phrase.start), "end":seconds(phrase.end),
                    "decided_at":seconds(phrase.decided_at), "text":text, "asr_ms":asr_ms}),
                );
            }
            runs.push(json!({"variant":variant, "lang":lang, "phrases":results}));
        }
    }
    if let Some(dir) = args.out.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(
        &args.out,
        serde_json::to_vec_pretty(&json!({"stream":streams, "runs":runs}))?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_sinc_matches_trimmed_clip_through_partial_last_read() -> Result<()> {
        let mut mic = vec![0; MIC + 17];
        let impulse = CHUNK * 7 + 13;
        mic[impulse] = i16::MAX;
        let stream = SincStream::new(&mic)?;
        let full = resample_clip(&mut sinc(1.0 / RATIO as f64)?, &floats(&bytes(&mic)))?;
        assert_eq!(
            stream.pcm,
            full.into_iter().map(quantize).collect::<Vec<_>>()
        );
        assert_eq!(stream.pcm.len(), mic.len().div_ceil(RATIO));
        let peak = stream
            .pcm
            .iter()
            .enumerate()
            .max_by_key(|(_, v)| v.unsigned_abs())
            .unwrap()
            .0;
        assert!(peak.abs_diff(impulse / RATIO) <= 1);
        assert!(stream.available_at(peak + 1) >= impulse);
        assert_eq!(stream.available_at(stream.pcm.len()), mic.len());
        Ok(())
    }

    #[test]
    fn retrospective_max_split_preserves_the_speech_after_the_longest_pause() {
        let mut regions = Regions::default();
        for i in 0..340 {
            let quiet = (50..54).contains(&i) || (120..127).contains(&i) || i >= 320;
            regions.frame(
                i * FRAME_SAMPLES,
                (i + 1) * FRAME_SAMPLES,
                if quiet { 0.0 } else { 1.0 },
            );
        }
        assert_eq!(
            regions.finished,
            vec![
                (0, 120 * FRAME_SAMPLES, 313 * FRAME_SAMPLES),
                (
                    127 * FRAME_SAMPLES,
                    320 * FRAME_SAMPLES,
                    336 * FRAME_SAMPLES
                ),
            ]
        );
    }
}
