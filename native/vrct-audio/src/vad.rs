//! Streaming speech.cpp-like speech regions from Silero probabilities on 16 kHz PCM.
use crate::audioop::Pcm16MonoNormalizer;
use std::collections::VecDeque;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

pub const TARGET_SAMPLE_RATE: u32 = 16000;
pub const FRAME_SAMPLES: usize = 512;
const FRAME_BYTES: usize = FRAME_SAMPLES * 2;
const SAMPLES_PER_MS: usize = TARGET_SAMPLE_RATE as usize / 1000;
const END_SILENCE: usize = 800 * SAMPLES_PER_MS;
const MIN_SPLIT_SILENCE: usize = 98 * SAMPLES_PER_MS;
const MIN_SPEECH: usize = 250 * SAMPLES_PER_MS;
const PAD: usize = 300 * SAMPLES_PER_MS;

/// One counter for the process, as audio_vad's itertools.count()
static SEGMENT_IDS: AtomicU64 = AtomicU64::new(0);

fn next_segment_id() -> u64 {
    SEGMENT_IDS.fetch_add(1, Ordering::Relaxed)
}

/// The speech probability of 512-sample frames (Silero VAD)
pub trait FrameProbability {
    fn probability(&mut self, frame: &[f32]) -> Result<f32, String>;
    fn reset(&mut self);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndReason {
    Silence,
    MaxDuration,
    Flush,
}

impl EndReason {
    pub fn as_str(self) -> &'static str {
        match self {
            EndReason::Silence => "silence",
            EndReason::MaxDuration => "max_duration",
            EndReason::Flush => "flush",
        }
    }
}

/// A finished segment: 16 kHz mono PCM16
#[derive(Debug)]
pub struct SpeechSegment {
    pub audio: Vec<u8>,
    /// First sample of the padded audio in the input stream.
    pub start_sample: usize,
    pub segment_id: u64,
    pub reason: EndReason,
}

impl SpeechSegment {
    pub fn duration_ms(&self) -> f64 {
        self.audio.len() as f64 / 2.0 / TARGET_SAMPLE_RATE as f64 * 1000.0
    }
}

pub struct VadSegmenter<P: FrameProbability> {
    pub probability: P,
    max_samples: usize,
    log: Option<Box<dyn FnMut(String) + Send>>,
    label: String,
    remainder: Vec<u8>,
    // Real PCM through `observed`, retained from the earliest possible padded start.
    audio: VecDeque<u8>,
    observed: usize,
    start: Option<usize>,
    low: Option<usize>,
    silences: Vec<Range<usize>>,
    segment_id: u64,
}

impl<P: FrameProbability> VadSegmenter<P> {
    pub fn new(probability: P, max_duration_ms: usize) -> Self {
        Self {
            probability,
            max_samples: max_duration_ms * SAMPLES_PER_MS,
            log: None,
            label: "vad".into(),
            remainder: Vec::with_capacity(FRAME_BYTES),
            audio: VecDeque::new(),
            observed: 0,
            start: None,
            low: None,
            silences: Vec::new(),
            segment_id: 0,
        }
    }

    pub fn with_log(mut self, label: &str, log: Box<dyn FnMut(String) + Send>) -> Self {
        self.label = label.into();
        self.log = Some(log);
        self
    }

    pub fn speaking(&self) -> bool {
        self.start.is_some()
    }

    /// 16 kHz mono PCM16 in, finished segments out, independent of input chunk boundaries.
    pub fn process(&mut self, mut pcm: &[u8]) -> Result<Vec<SpeechSegment>, String> {
        let mut segments = Vec::new();
        while !pcm.is_empty() {
            let (part, rest) = pcm.split_at(pcm.len().min(FRAME_BYTES - self.remainder.len()));
            self.remainder.extend_from_slice(part);
            pcm = rest;
            if self.remainder.len() < FRAME_BYTES {
                break;
            }
            let samples: [f32; FRAME_SAMPLES] = std::array::from_fn(|i| {
                f32::from(i16::from_le_bytes([self.remainder[2 * i], self.remainder[2 * i + 1]])) / 32768.0
            });
            let prob = self.probability.probability(&samples)?;
            let at = self.observed;
            self.audio.extend(self.remainder.drain(..));
            self.observed += FRAME_SAMPLES;
            if let Some(segment) = self.process_frame(at, prob) {
                segments.push(segment);
            }
            let keep_from = self.start.unwrap_or(self.observed).saturating_sub(PAD);
            let discard = keep_from - self.buffer_start();
            self.audio.drain(..2 * discard);
        }
        Ok(segments)
    }

    fn process_frame(&mut self, at: usize, prob: f32) -> Option<SpeechSegment> {
        let end = self.observed;
        let Some(start) = self.start else {
            if prob >= 0.5 {
                self.begin(at);
            }
            return None;
        };

        if prob < 0.35 {
            let low = *self.low.get_or_insert(at);
            if end - low >= END_SILENCE {
                let segment = self.emit(start, low, EndReason::Silence);
                self.start = None;
                self.low = None;
                self.silences.clear();
                return segment;
            }
        } else if let Some(low) = self.low.take() {
            if at - low > MIN_SPLIT_SILENCE {
                self.silences.push(low..at);
            }
        }

        let limit = start + self.max_samples;
        if end < limit {
            return None;
        }
        let active = self.low.map(|low| low..end);
        let silence = self.silences.iter().chain(active.iter())
            .filter(|s| s.len() > MIN_SPLIT_SILENCE)
            .max_by_key(|s| s.len()).cloned();
        let wait_for_onset = silence.is_some() && silence == active;
        let (cut, resume) = silence.map_or((limit, limit), |s| (s.start, s.end));
        let segment = self.emit(start, cut, EndReason::MaxDuration);
        if wait_for_onset {
            self.start = None;
            self.low = None;
        } else {
            self.begin(resume);
            self.low = self.low.map(|low| low.max(resume));
        }
        self.silences.retain(|s| s.start >= resume);
        segment
    }

    fn begin(&mut self, start: usize) {
        self.start = Some(start);
        self.segment_id = next_segment_id();
        if let Some(log) = &mut self.log {
            log(format!("[VAD][{}] speech_start segment_id={} start_sample={start}", self.label, self.segment_id));
        }
    }

    fn buffer_start(&self) -> usize {
        self.observed - self.audio.len() / 2
    }

    fn emit(&mut self, start: usize, end: usize, reason: EndReason) -> Option<SpeechSegment> {
        if end - start < MIN_SPEECH {
            return None;
        }
        let start_sample = start.saturating_sub(PAD);
        let end_sample = (end + PAD).min(self.observed);
        let base = self.buffer_start();
        let bytes = 2 * (start_sample - base)..2 * (end_sample - base);
        let segment = SpeechSegment {
            audio: self.audio.range(bytes).copied().collect(),
            start_sample,
            segment_id: self.segment_id,
            reason,
        };
        if let Some(log) = &mut self.log {
            log(format!("[VAD][{}] speech_end segment_id={} reason={} duration_ms={:.1}",
                        self.label, segment.segment_id, reason.as_str(), segment.duration_ms()));
        }
        Some(segment)
    }

    /// Finish an open region through the last real PCM16 sample, including a partial frame.
    pub fn flush(&mut self) -> Result<Option<SpeechSegment>, String> {
        let tail = self.remainder.len() / 2;
        self.audio.extend(self.remainder.drain(..2 * tail));
        self.observed += tail;
        let segment = self.start.and_then(|start| self.emit(start, self.observed, EndReason::Flush));
        self.clear_stream();
        Ok(segment)
    }

    fn clear_stream(&mut self) {
        self.start = None;
        self.low = None;
        self.silences.clear();
        self.remainder.clear();
        self.audio.clear();
        self.observed = 0;
    }

    pub fn reset(&mut self) {
        self.clear_stream();
        self.probability.reset();
    }
}

/// VadRecognizerAdapter: the device's PCM (any rate, width, channels) through the normalizer
/// into the segmenter
pub struct VadRecognizer<P: FrameProbability> {
    normalizer: Pcm16MonoNormalizer,
    pub segmenter: VadSegmenter<P>,
}

impl<P: FrameProbability> VadRecognizer<P> {
    pub fn new(sample_rate: u32, sample_width: usize, channels: usize, segmenter: VadSegmenter<P>) -> Self {
        Self { normalizer: Pcm16MonoNormalizer::new(sample_rate, sample_width, channels), segmenter }
    }

    pub fn process(&mut self, pcm: &[u8]) -> Result<Vec<SpeechSegment>, String> {
        let normalized = self.normalizer.process(pcm)?;
        if normalized.is_empty() {
            return Ok(vec![]);
        }
        self.segmenter.process(&normalized)
    }

    pub fn flush(&mut self) -> Result<Option<SpeechSegment>, String> {
        let result = self.segmenter.flush();
        self.normalizer.reset();
        result
    }

    pub fn reset(&mut self) {
        self.normalizer.reset();
        self.segmenter.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scripted {
        probabilities: VecDeque<f32>,
        resets: usize,
    }

    impl FrameProbability for Scripted {
        fn probability(&mut self, frame: &[f32]) -> Result<f32, String> {
            assert_eq!(frame.len(), FRAME_SAMPLES);
            Ok(self.probabilities.pop_front().expect("unexpected inference frame"))
        }

        fn reset(&mut self) {
            self.resets += 1;
        }
    }

    fn scripted(runs: &[(usize, f32)]) -> VadSegmenter<Scripted> {
        let probabilities = runs.iter().flat_map(|&(n, p)| std::iter::repeat_n(p, n)).collect();
        VadSegmenter::new(Scripted { probabilities, resets: 0 }, 10_000)
    }

    fn pcm(samples: Range<usize>) -> Vec<u8> {
        samples.flat_map(|i| (i as i16).to_le_bytes()).collect()
    }

    fn frames(vad: &mut VadSegmenter<Scripted>, range: Range<usize>) -> Vec<SpeechSegment> {
        vad.process(&pcm(range.start * FRAME_SAMPLES..range.end * FRAME_SAMPLES)).unwrap()
    }

    fn check(segment: &SpeechSegment, reason: EndReason, samples: Range<usize>) {
        assert_eq!(segment.reason, reason);
        assert_eq!(segment.start_sample, samples.start);
        assert_eq!(segment.audio, pcm(samples));
    }

    #[test]
    fn onset_and_uninterrupted_end_silence_with_real_padding() {
        let mut vad = scripted(&[(12, 0.49), (1, 0.5), (7, 0.35), (24, 0.34), (1, 0.35), (25, 0.34)]);
        assert!(frames(&mut vad, 0..12).is_empty());
        assert!(!vad.speaking());
        assert!(frames(&mut vad, 12..13).is_empty());
        assert!(vad.speaking());
        assert!(frames(&mut vad, 13..69).is_empty());
        let segments = frames(&mut vad, 69..70);
        assert_eq!(segments.len(), 1);
        check(&segments[0], EndReason::Silence, 12 * FRAME_SAMPLES - 4800..45 * FRAME_SAMPLES + 4800);
        assert!(!vad.speaking());
        assert_eq!(vad.probability.resets, 0);
    }

    #[test]
    fn short_region_is_dropped_before_padding() {
        let mut vad = scripted(&[(7, 0.5), (25, 0.0)]);
        assert!(frames(&mut vad, 0..32).is_empty());
        assert!(!vad.speaking());
        assert!(vad.flush().unwrap().is_none());
        assert_eq!(vad.probability.resets, 0);
    }

    #[test]
    fn flush_counts_only_observed_samples_including_the_partial_frame() {
        for length in [3999, 4000] {
            let mut vad = scripted(&[(7, 0.5)]);
            for part in pcm(0..length).chunks(317) {
                assert!(vad.process(part).unwrap().is_empty());
            }
            let segment = vad.flush().unwrap();
            if length < 4000 {
                assert!(segment.is_none());
            } else {
                check(&segment.unwrap(), EndReason::Flush, 0..length);
            }
            assert!(vad.flush().unwrap().is_none());
            assert_eq!(vad.probability.resets, 0);
        }
    }

    #[test]
    fn max_duration_uses_the_longest_completed_silence_and_retains_later_candidates() {
        // The first split chooses 40..54 over 190..199 and the active 309..313.
        // The second deadline is measured from 54 and still sees the 190..199 candidate.
        let mut vad = scripted(&[(40, 0.5), (14, 0.1), (136, 0.35), (9, 0.1),
                                 (110, 0.35), (4, 0.1), (54, 0.35)]);
        let first = frames(&mut vad, 0..313);
        assert_eq!(first.len(), 1);
        check(&first[0], EndReason::MaxDuration, 0..40 * FRAME_SAMPLES + 4800);
        assert!(frames(&mut vad, 313..366).is_empty());
        let second = frames(&mut vad, 366..367);
        assert_eq!(second.len(), 1);
        check(&second[0], EndReason::MaxDuration, 54 * FRAME_SAMPLES - 4800..190 * FRAME_SAMPLES + 4800);
        let last = vad.flush().unwrap().unwrap();
        check(&last, EndReason::Flush, 199 * FRAME_SAMPLES - 4800..367 * FRAME_SAMPLES);
        assert_ne!(first[0].segment_id, second[0].segment_id);
        assert_eq!(vad.probability.resets, 0);
    }

    #[test]
    fn max_duration_in_active_silence_waits_for_onset() {
        let mut vad = scripted(&[(50, 0.5), (6, 0.1), (245, 0.5), (12, 0.1), (10, 0.49), (8, 0.5)]);
        let segments = frames(&mut vad, 0..313);
        assert_eq!(segments.len(), 1);
        check(&segments[0], EndReason::MaxDuration, 0..301 * FRAME_SAMPLES + 4800);
        assert!(!vad.speaking());
        assert!(frames(&mut vad, 313..323).is_empty());
        assert!(!vad.speaking());
        assert!(frames(&mut vad, 323..331).is_empty());
        check(&vad.flush().unwrap().unwrap(), EndReason::Flush, 323 * FRAME_SAMPLES - 4800..331 * FRAME_SAMPLES);
    }

    #[test]
    fn hard_split_at_exactly_ten_seconds_clamps_post_padding_to_the_decision_frame() {
        // Neither the 96 ms gap nor the 64 ms active low qualifies for a silence split.
        let mut vad = scripted(&[(100, 0.5), (3, 0.0), (208, 0.5), (2, 0.0), (8, 0.35)]);
        let segments = frames(&mut vad, 0..321);
        assert_eq!(segments.len(), 1);
        check(&segments[0], EndReason::MaxDuration, 0..313 * FRAME_SAMPLES);
        check(&vad.flush().unwrap().unwrap(), EndReason::Flush, 160_000 - 4800..321 * FRAME_SAMPLES);
    }

    #[test]
    fn explicit_reset_clears_audio_and_resets_the_model() {
        let mut vad = scripted(&[(8, 0.5), (8, 0.5)]);
        assert!(frames(&mut vad, 0..8).is_empty());
        assert!(vad.process(&[1, 2, 3]).unwrap().is_empty());
        vad.reset();
        assert_eq!(vad.probability.resets, 1);
        assert!(!vad.speaking());
        let fresh = vec![42; 8 * FRAME_BYTES];
        assert!(vad.process(&fresh).unwrap().is_empty());
        let segment = vad.flush().unwrap().unwrap();
        assert_eq!(segment.start_sample, 0);
        assert_eq!(segment.audio, fresh);
        assert_eq!(vad.probability.resets, 1);
    }
}
