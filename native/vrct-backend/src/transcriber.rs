//! The transcriber (transcription_transcriber.py + transcription_providers.py): phrases from the
//! recorder are gathered until a phrase is complete, then sent to the engine (Google, Whisper on
//! this PC, a speech.cpp model on this PC, a Whisper API, Deepgram) once per candidate language,
//! the most confident kept. A speech.cpp model hears one language: the first candidate it knows.
use crate::asr::{self, ApiError, AsrError, Deepgram, Languages, WhisperApi};
use crate::net::Http;
use crate::recorder::{Failure, Recorder};
use std::collections::VecDeque;
use std::time::{Duration, Instant};
use vrct_audio::audioop;
use vrct_whisper::{TranscribeOptions, WhisperModel};

const MAX_PHRASE_DURATION_SECONDS: f64 = 15.0;
/// Phrases skipped in a row for a transient failure before the session stops as for any other
const MAX_TRANSIENT_FAILURES: u32 = 5;

// one per recorder: the size of the larger variant does not matter
#[allow(clippy::large_enum_variant)]
pub enum Engine {
    Google,
    /// Legacy CT2 path retained for parity tests. Desktop sessions use WhisperCpp.
    Whisper(WhisperModel),
    WhisperCpp(crate::app::speech::WhisperSession),
    Speech(Box<dyn SpeechServer>),
    Api(WhisperApi),
    Deepgram(Deepgram),
    /// nothing recognized: the side's speech.cpp model does not know its language and there is no fallback
    Idle,
}

impl Engine {
    fn name(&self) -> &str {
        match self {
            Engine::Google => "Google",
            Engine::Whisper(_) | Engine::WhisperCpp(_) => "Whisper",
            Engine::Speech(s) => s.name(),
            Engine::Api(api) => &api.engine_name,
            Engine::Deepgram(_) => "Deepgram",
            Engine::Idle => "none",
        }
    }
}

/// The server of a speech.cpp model (app/speech.rs), for one language
pub trait SpeechServer: Send {
    /// "speech.cpp:<model id>"
    fn name(&self) -> &str;
    /// The candidate (language, country) it hears
    fn candidate(&self) -> &(String, String);
    /// The server's API; Err(None) while it is started (the utterance is dropped), Err(Some(reason))
    /// when it cannot be used (the session stops)
    fn api(&self) -> Result<WhisperApi, Option<String>>;
    /// What came of a request to `api`: None when it worked
    fn done(&self, api: &WhisperApi, failure: Option<&ApiError>);
}

/// A transcript: the text, the candidate language it was heard in, how long the engine took
#[derive(Clone, Debug)]
pub struct Transcript {
    pub text: String,
    pub language: Option<String>,
    pub confidence: f64,
    pub asr_ms: u128,
}

pub struct Transcriber {
    pub label: &'static str,
    speaker: bool,
    phrase_timeout: f64,
    max_phrases: usize,
    vad: bool,
    engine: Engine,
    http: Http,
    sample_rate: u32,
    channels: u16,
    last_sample: Vec<u8>,
    last_spoken: Option<Instant>,
    phrase_started: Option<Instant>,
    transcripts: VecDeque<Transcript>,
    pub last_recognition_error: bool,
    attempts: u64,
    successes: u64,
    transient_failures: u32,
    /// The phrase (its `phrase_started`) the last transient failure was counted for: the sends of
    /// one phrase as it grows count once
    failed_phrase: Option<Instant>,
}

/// What a candidate language gave: (text, confidence, no need to try the others)
type Heard = (String, f64, bool);

/// TRANSCRIPTION_HINT_WORDS as Whisper's initial prompt: the words, joined the way the language
/// writes lists, inside a sentence. Whisper reads the prompt as what was said just before, so a bare
/// list made it skip an utterance that begins with the last word ("シイナさん、おはよう" with the
/// hint "シイナ" came out "おはよう" on base). Other languages use the English sentence.
fn whisper_initial_prompt(words: &[&str], language: &str) -> Option<String> {
    let words: Vec<&str> = words.iter().map(|w| w.trim()).filter(|w| !w.is_empty()).collect();
    if words.is_empty() {
        return None;
    }
    Some(match language {
        "ja" => format!("次の言葉が出てきます：{}。では始めます。", words.join("、")),
        "zh" => format!("接下来会出现这些词：{}。现在开始。", words.join("、")),
        "yue" => format!("接落嚟會出現呢啲詞：{}。而家開始。", words.join("、")),
        "ko" => format!("다음 단어가 나옵니다: {}. 시작하겠습니다.", words.join(", ")),
        _ => format!("These words may come up: {}. Here we go.", words.join(", ")),
    })
}

impl Transcriber {
    #[allow(clippy::too_many_arguments)]
    pub fn new(label: &'static str, speaker: bool, recorder: &Recorder, phrase_timeout: f64, max_phrases: usize, vad: bool,
               engine: Engine, http: Http) -> Self {
        Self {
            label,
            speaker,
            phrase_timeout,
            max_phrases,
            vad,
            engine,
            http,
            sample_rate: recorder.sample_rate,
            channels: recorder.channels,
            last_sample: vec![],
            last_spoken: None,
            phrase_started: None,
            transcripts: VecDeque::new(),
            last_recognition_error: false,
            attempts: 0,
            successes: 0,
            transient_failures: 0,
            failed_phrase: None,
        }
    }

    /// _bufferedSeconds
    fn buffered_seconds(&self) -> f64 {
        let per_second = self.sample_rate as f64 * 2.0 * self.channels as f64;
        if per_second == 0.0 { 0.0 } else { self.last_sample.len() as f64 / per_second }
    }

    /// The gathered audio as 16-bit mono at the recording's rate (processMicData / processSpeakerData)
    fn mono(&self) -> Result<Vec<u8>, String> {
        let raw = &self.last_sample;
        let channels = self.channels as usize;
        if !self.speaker || channels == 1 {
            return Ok(raw.clone());
        }
        if !raw.len().is_multiple_of(2 * channels) {
            return Err("invalid speaker PCM frame".into());
        }
        if channels == 2 {
            Ok(audioop::tomono(raw, 2))
        } else {
            vrct_audio::speaker_downmix_pcm16(raw, channels).map_err(String::from)
        }
    }

    /// One candidate language
    #[allow(clippy::too_many_arguments)]
    fn transcribe_one(&mut self, languages: &Languages, pcm: &[u8], language: &str, country: &str, avg_logprob: f64,
                      no_speech_prob: f64, no_repeat_ngram_size: usize, hint_words: &[&str], force: bool) -> Result<Heard, AsrError> {
        let at_16k = || audioop::convert(pcm, self.sample_rate, 2, 16000, 2).map_err(String::from);
        let code = |engine: &str| languages.code(language, country, engine).map(String::from)
            .ok_or_else(|| format!("KeyError: {language}/{country}/{engine}"));
        match &mut self.engine {
            Engine::Idle => Ok((String::new(), 0.0, true)),
            Engine::Speech(server) => {
                let api = match server.api() {
                    Ok(api) => api,
                    // started: what was said meanwhile is dropped (the UI shows "starting")
                    Err(None) => {
                        crate::ipc::log(format!("[ASR-skip][{}][{}] the server is starting: the utterance is dropped", self.label, server.name()));
                        return Ok((String::new(), 0.0, true));
                    }
                    Err(Some(reason)) => return Err(AsrError::Fatal(format!("speech.cpp: {reason}"))),
                };
                let wav = audioop::wav(&at_16k()?, 16000, 2);
                let heard = api.transcribe(languages, &wav, language, country, avg_logprob, no_speech_prob, false);
                server.done(&api, heard.as_ref().err());
                heard.map_err(api_error)
            }
            Engine::Google => {
                if pcm.is_empty() {
                    return Ok((String::new(), 0.0, false));
                }
                let code = code("Google")?;
                let rate = self.sample_rate.max(8000);
                let raw = audioop::convert(pcm, self.sample_rate, 2, rate, 2).map_err(String::from)?;
                let flac = vrct_audio::encode_flac(&raw, rate).map_err(|_| "Google recognition request failed".to_string())?;
                let (text, confidence) = asr::google_recognize(&self.http, &flac, rate, &code)?;
                Ok((text, confidence, false))
            }
            Engine::WhisperCpp(owner) => {
                let app = owner.app().ok_or_else(|| "whisper.cpp stopped".to_owned())?;
                let id = app.config.get_str("WHISPER_WEIGHT_TYPE");
                let model = crate::weights::model(&id).filter(|m| m.is_whisper_ggml()).ok_or_else(|| "unknown Whisper model".to_owned())?;
                let api = match app.speech.serve(&app, model) {
                    Ok(api) => api,
                    Err(None) => return Ok((String::new(), 0.0, true)),
                    Err(Some(reason)) => return Err(format!("whisper.cpp: {reason}").into()),
                };
                let requested = code("Whisper")?;
                let wanted = crate::whisper_cpp::language_code(&id, &requested);
                let result = crate::whisper_cpp::recognize(&api, audioop::wav(&at_16k()?, 16000, 2), wanted, force,
                    whisper_initial_prompt(hint_words, &requested), avg_logprob, no_speech_prob);
                app.speech.done(&app, &api, result.as_ref().err());
                if result.is_ok() && (id != app.config.get_str("WHISPER_WEIGHT_TYPE") || !app.speech.current(&api)) {
                    return Ok((String::new(), 0.0, true));
                }
                result.map_err(api_error)
            }
            Engine::Whisper(model) => {
                let audio: Vec<f32> = at_16k()?.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
                let wanted = code("Whisper")?;
                let options = TranscribeOptions {
                    language: force.then(|| model.language_code(&wanted).to_owned()),
                    initial_prompt: whisper_initial_prompt(hint_words, &wanted),
                    log_prob_threshold: Some(avg_logprob),
                    no_speech_threshold: Some(no_speech_prob),
                    without_timestamps: true,
                    no_repeat_ngram_size,
                    ..Default::default()
                };
                let (segments, info) = model.transcribe(&audio, &options).map_err(|e| format!("{e:#}"))?;
                let text: String = segments.iter()
                    .filter(|s| !(s.avg_logprob < avg_logprob || f64::from(s.no_speech_prob) > no_speech_prob))
                    .map(|s| s.text.as_str()).collect();
                Ok((text, f64::from(info.language_probability), force || model.language_code(&wanted) == info.language))
            }
            Engine::Api(api) => {
                let wav = audioop::wav(&at_16k()?, 16000, 2);
                api.transcribe(languages, &wav, language, country, avg_logprob, no_speech_prob, force).map_err(api_error)
            }
            Engine::Deepgram(dg) => {
                let wav = audioop::wav(&at_16k()?, 16000, 2);
                dg.transcribe(languages, &wav, language, country, force).map_err(api_error)
            }
        }
    }

    /// _finalizeAndTranscribe: Err is the ASR failure that stops the session (an engine failed and
    /// nothing was heard). A send that failed only for transient reasons is skipped instead,
    /// until MAX_TRANSIENT_FAILURES phrases in a row had one.
    #[allow(clippy::too_many_arguments)]
    fn finalize_and_transcribe(&mut self, languages: &Languages, candidates: &[(String, String)], avg_logprob: f64,
                               no_speech_prob: f64, no_repeat_ngram_size: usize, hint_words: &[&str],
                               log: &dyn Fn(String)) -> Result<bool, Failure> {
        if matches!(self.engine, Engine::Idle) {
            return Ok(false);
        }
        if !matches!(self.engine, Engine::Whisper(_) | Engine::WhisperCpp(_)) {
            self.last_recognition_error = false;
        }
        // a speech.cpp model hears its one language
        let own;
        let candidates = match &self.engine {
            Engine::Speech(server) => {
                own = [server.candidate().clone()];
                &own[..]
            }
            _ => candidates,
        };
        let mut best = Transcript { text: String::new(), language: None, confidence: 0.0, asr_ms: 0 };
        let mut provider_error: Option<String> = None;
        let mut fatal = false;
        let started = Instant::now();
        let mut calls: Vec<String> = vec![];
        match self.mono() {
            Err(e) => {
                provider_error = Some(e);
                fatal = true;
            }
            Ok(pcm) => {
                let force = candidates.len() == 1;
                for (language, country) in candidates {
                    let t = Instant::now();
                    match self.transcribe_one(languages, &pcm, language, country, avg_logprob, no_speech_prob, no_repeat_ngram_size, hint_words, force) {
                        Err(e) => {
                            let e = match e {
                                AsrError::Transient(e) => e,
                                AsrError::Fatal(e) => {
                                    fatal = true;
                                    e
                                }
                            };
                            self.last_recognition_error = true;
                            crate::logs::error(&format!("transcribe ({})", self.engine.name()), &e);
                            provider_error.get_or_insert(e);
                            calls.push(format!("{language}=error"));
                        }
                        Ok((text, confidence, definitive)) => {
                            let ms = t.elapsed().as_millis();
                            calls.push(if text.is_empty() { format!("{language}=nomatch({ms}ms)") } else { format!("{language}={ms}ms") });
                            if confidence > best.confidence || (matches!(self.engine, Engine::WhisperCpp(_)) && definitive && !text.is_empty()) {
                                best = Transcript { text, language: Some(language.clone()), confidence, asr_ms: 0 };
                            }
                            if definitive {
                                break;
                            }
                        }
                    }
                }
            }
        }
        let asr_ms = started.elapsed().as_millis();
        self.attempts += 1;
        let succeeded = !best.text.is_empty();
        let calls_text = format!("calls={}/{} [{}]", calls.len(), candidates.len(), calls.join(" "));
        if provider_error.is_some() && !succeeded {
            if !fatal {
                if self.phrase_started.is_none() || self.failed_phrase != self.phrase_started {
                    self.transient_failures += 1;
                    self.failed_phrase = self.phrase_started;
                }
                if self.transient_failures < MAX_TRANSIENT_FAILURES {
                    log(format!("[ASR-error][{}][{}] skipped (transient error {}/{MAX_TRANSIENT_FAILURES}) asr={asr_ms}ms {calls_text}",
                                self.label, self.engine.name(), self.transient_failures));
                    return Ok(true);
                }
            }
            log(format!("[ASR-error][{}][{}] asr={asr_ms}ms {calls_text}", self.label, self.engine.name()));
            return Err(Failure { code: "ASR_ERROR", stage: "asr" });
        }
        self.transient_failures = 0;
        self.failed_phrase = None;
        if succeeded {
            self.last_recognition_error = false;
            self.successes += 1;
            best.asr_ms = asr_ms;
            // updateTranscript: the newest first, at most max_phrases + 1 kept
            if self.transcripts.len() > self.max_phrases {
                self.transcripts.pop_back();
            }
            self.transcripts.push_front(best);
        }
        log(format!("[ASR-stats][{}][{}] this_call={} attempts={} successes={} rate={:.1}% asr={asr_ms}ms {calls_text}",
                    if self.speaker { "speaker" } else { "mic" }, self.engine.name(), if succeeded { "success" } else { "failure" },
                    self.attempts, self.successes, self.successes as f64 / self.attempts as f64 * 100.0));
        Ok(true)
    }

    /// Send each complete VAD region once. Energy phrases are sent as they grow and finalized
    /// after a pause or the duration limit. Returns true when something was sent.
    #[allow(clippy::too_many_arguments)]
    pub fn transcribe_queue(&mut self, recorder: &Recorder, languages: &Languages, candidates: &[(String, String)],
                            avg_logprob: f64, no_speech_prob: f64, no_repeat_ngram_size: usize, hint_words: &[&str],
                            log: &dyn Fn(String)) -> Result<bool, Failure> {
        let mut transcribed = false;
        let kind = if self.speaker { "speaker" } else { "mic" };
        macro_rules! send_current {
            () => {{
                !self.last_sample.is_empty()
                    && self.finalize_and_transcribe(languages, candidates, avg_logprob, no_speech_prob, no_repeat_ngram_size, hint_words, log)?
            }};
        }
        macro_rules! finalize {
            () => {{
                if send_current!() {
                    transcribed = true;
                }
                self.last_sample.clear();
                self.phrase_started = None;
            }};
        }
        if self.vad {
            while let Some(phrase) = recorder.take_phrase() {
                self.phrase_started = Some(phrase.at);
                self.last_sample = phrase.pcm;
                let seconds = self.buffered_seconds();
                let reason = phrase.reason.unwrap_or("None");
                log(format!("[VAD][{kind}] finalize reason={reason} seconds={seconds:.2}"));
                finalize!();
                if transcribed {
                    return Ok(true);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
            return Ok(false);
        }
        let mut unsent = false;
        let timeout = Duration::from_secs_f64(self.phrase_timeout.max(0.0));
        while let Some(phrase) = recorder.take_phrase() {
            // The pause is from the end of the last speech to the start of this one, not between
            // deliveries: a piece cut at the record timeout arrives that long after the last, so
            // speech going on would otherwise be split at every piece. The quiet the pieces keep
            // around the speech counts as pause.
            let (voice_start, voice_end) = phrase.voice.unwrap_or((phrase.at, phrase.at));
            if self.last_spoken.is_some_and(|last| voice_start.saturating_duration_since(last) > timeout) {
                if !unsent {
                    self.last_sample.clear();
                    self.phrase_started = None;
                } else {
                    finalize!();
                }
            }
            self.phrase_started.get_or_insert(phrase.at);
            self.last_sample.extend_from_slice(&phrase.pcm);
            self.last_spoken = Some(voice_end);
            unsent = true;
            if self.buffered_seconds() >= MAX_PHRASE_DURATION_SECONDS {
                finalize!();
                unsent = false;
            } else if !recorder.has_phrase() {
                if send_current!() {
                    transcribed = true;
                }
                unsent = false;
            }
            if transcribed {
                return Ok(true);
            }
        }
        // not while the next piece is being recorded or waits: that is speech, not a pause
        if !self.last_sample.is_empty() && self.last_spoken.is_some_and(|last| last.elapsed() > timeout)
            && !recorder.is_recording() && !recorder.has_phrase() {
            if !unsent {
                self.last_sample.clear();
                self.phrase_started = None;
            } else {
                finalize!();
            }
        }
        if !transcribed {
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(transcribed)
    }

    /// clearTranscriptData: the gathered audio and the waiting transcripts go
    pub fn clear(&mut self) {
        self.transcripts.clear();
        self.last_sample.clear();
        self.last_spoken = None;
        self.phrase_started = None;
        self.transient_failures = 0;
        self.failed_phrase = None;
    }

    /// getTranscript: the oldest waiting
    pub fn take_transcript(&mut self) -> Option<Transcript> {
        self.transcripts.pop_back()
    }
}

fn api_error(e: ApiError) -> AsrError {
    if e.1 { AsrError::Transient(e.0.to_string()) } else { AsrError::Fatal(e.0.to_string()) }
}

/// Legacy CT2 parity tests and callers. Desktop sessions acquire a whisper.cpp server instead.
pub fn load_whisper(path: &std::path::Path, device: &str, index: i32, compute_type: &str) -> anyhow::Result<WhisperModel> {
    WhisperModel::new(path, device, index, compute_type)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    #[test]
    fn whisper_hint_words_go_in_a_sentence_of_the_candidate_language() {
        let words = ["A", "B"];
        assert_eq!(whisper_initial_prompt(&words, "ja").as_deref(), Some("次の言葉が出てきます：A、B。では始めます。"));
        assert_eq!(whisper_initial_prompt(&words, "zh").as_deref(), Some("接下来会出现这些词：A、B。现在开始。"));
        assert_eq!(whisper_initial_prompt(&words, "ko").as_deref(), Some("다음 단어가 나옵니다: A, B. 시작하겠습니다."));
        assert_eq!(whisper_initial_prompt(&words, "en").as_deref(), Some("These words may come up: A, B. Here we go."));
        // a language without its own sentence
        assert_eq!(whisper_initial_prompt(&words, "fr").as_deref(), Some("These words may come up: A, B. Here we go."));
        assert_eq!(whisper_initial_prompt(&[], "ja"), None);
        // blank words are not hints
        assert_eq!(whisper_initial_prompt(&["", " "], "ja"), None);
        assert_eq!(whisper_initial_prompt(&["", " A "], "en").as_deref(), Some("These words may come up: A. Here we go."));
    }

    /// A server answering the requests with `statuses` in order (200 has Google's "nothing heard")
    fn server(statuses: &[u16]) -> String {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let root = format!("http://{}", server.server_addr());
        let statuses = statuses.to_vec();
        std::thread::spawn(move || {
            for status in statuses {
                let Ok(request) = server.recv() else { return };
                let _ = request.respond(tiny_http::Response::from_string("{\"result\":[]}\n").with_status_code(status));
            }
        });
        root
    }

    fn google(root: &str) -> Transcriber {
        Transcriber {
            label: "mic",
            speaker: false,
            phrase_timeout: 3.0,
            max_phrases: 10,
            vad: false,
            engine: Engine::Google,
            http: Http::redirected(root).unwrap(),
            sample_rate: 16000,
            channels: 1,
            last_sample: vec![0; 3200],
            last_spoken: None,
            phrase_started: None,
            transcripts: VecDeque::new(),
            last_recognition_error: false,
            attempts: 0,
            successes: 0,
            transient_failures: 0,
            failed_phrase: None,
        }
    }

    /// The phrase as it is sent once more: the result and what was logged
    fn send(t: &mut Transcriber, candidates: &[&str]) -> (Result<bool, Failure>, Vec<String>) {
        let languages = Languages::new(serde_json::json!({"Japanese": {"Japan": {"Google": "ja-JP", "Whisper": "ja"}},
                                                          "English": {"United States": {"Google": "en-US", "Whisper": "en"}}}));
        let candidates: Vec<(String, String)> = candidates.iter()
            .map(|l| (l.to_string(), if *l == "Japanese" { "Japan" } else { "United States" }.to_string())).collect();
        let lines = RefCell::new(vec![]);
        let result = t.finalize_and_transcribe(&languages, &candidates, -0.8, 0.6, 0, &[], &|l| lines.borrow_mut().push(l));
        (result, lines.into_inner())
    }

    /// A new phrase sent
    fn phrase(t: &mut Transcriber) -> (Result<bool, Failure>, Vec<String>) {
        t.phrase_started = Some(Instant::now());
        send(t, &["Japanese"])
    }

    #[test]
    fn the_sends_of_one_phrase_count_once() {
        let mut t = google(&server(&[503; 8]));
        assert_eq!(phrase(&mut t).0, Ok(true));
        // the phrase grows and is sent again, more often than the limit
        for _ in 0..6 {
            let (result, lines) = send(&mut t, &["Japanese"]);
            assert_eq!(result, Ok(true));
            assert!(lines[0].contains("skipped (transient error 1/5)"), "{lines:?}");
        }
        assert_eq!(phrase(&mut t).0, Ok(true));
        assert_eq!(t.transient_failures, 2);
        // a mute starts the count again
        t.clear();
        assert_eq!((t.transient_failures, t.failed_phrase), (0, None));
    }

    #[test]
    fn candidates_with_mixed_results() {
        // transient and fatal: stopped at once
        let mut t = google(&server(&[503, 401]));
        t.phrase_started = Some(Instant::now());
        assert_eq!(send(&mut t, &["Japanese", "English"]).0, STOPPED);
        // transient and nothing heard: skipped and counted
        let mut t = google(&server(&[503, 200]));
        t.phrase_started = Some(Instant::now());
        assert_eq!(send(&mut t, &["Japanese", "English"]).0, Ok(true));
        assert_eq!(t.transient_failures, 1);
    }

    /// A server answering every request with `body`, and the number of requests it got
    fn counting(body: &'static str) -> (String, Arc<AtomicUsize>) {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let root = format!("http://{}", server.server_addr().to_ip().unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = hits.clone();
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                counted.fetch_add(1, Ordering::SeqCst);
                let _ = request.respond(tiny_http::Response::from_string(body));
            }
        });
        (root, hits)
    }

    /// speech.cpp's API at `root`, as app/speech.rs makes it
    fn speech_api(root: &str) -> WhisperApi {
        WhisperApi { http: Http::local().unwrap(), api_key: String::new(), base_url: format!("{root}/v1"), model: "Fake-model".into(),
                     engine_name: "speech.cpp:fake".into(), minimal_request: true, takes_language: false }
    }

    /// A server for one candidate: `api` answers (None: starting, Some(Err): cannot be used), and what
    /// `done` was told (true: failed)
    struct Fake {
        api: Result<String, Option<String>>,
        candidate: (String, String),
        told: Arc<Mutex<Vec<bool>>>,
    }

    impl SpeechServer for Fake {
        fn name(&self) -> &str {
            "speech.cpp:fake"
        }

        fn candidate(&self) -> &(String, String) {
            &self.candidate
        }

        fn api(&self) -> Result<WhisperApi, Option<String>> {
            self.api.clone().map(|root| speech_api(&root))
        }

        fn done(&self, _: &WhisperApi, failure: Option<&ApiError>) {
            self.told.lock().unwrap().push(failure.is_some());
        }
    }

    const GOOGLE_SILENCE: &str = "{\"result\":[]}
";

    fn speech(root: &str, api: Result<String, Option<String>>, told: &Arc<Mutex<Vec<bool>>>) -> Transcriber {
        let mut t = google(root);
        t.engine = Engine::Speech(Box::new(Fake { api, candidate: ("Japanese".into(), "Japan".into()), told: told.clone() }));
        t
    }

    /// A speech.cpp model hears its one language whatever the candidates; while its server starts the
    /// utterance is dropped; a server that cannot be used stops the session
    #[test]
    fn a_speech_model_hears_its_language_and_drops_utterances_while_it_starts() {
        let (speech_root, speech_hits) = counting(r#"{"text": "こんにちは"}"#);
        let told = Arc::new(Mutex::new(vec![]));
        let mut t = speech("http://127.0.0.1:9", Ok(speech_root.clone()), &told);
        let (result, lines) = send(&mut t, &["English", "Korean"]);
        assert_eq!(result, Ok(true));
        assert!(lines.iter().any(|l| l.contains("[ASR-stats][mic][speech.cpp:fake]") && l.contains("calls=1/1 [Japanese=")), "{lines:?}");
        assert_eq!(t.take_transcript().unwrap().text, "こんにちは");
        assert_eq!((speech_hits.load(Ordering::SeqCst), told.lock().unwrap().clone()), (1, vec![false]));
        // starting: dropped, nothing sent, no failure
        let mut t = speech("http://127.0.0.1:9", Err(None), &told);
        assert_eq!(send(&mut t, &["Japanese"]).0, Ok(true));
        assert!(t.take_transcript().is_none());
        assert_eq!((speech_hits.load(Ordering::SeqCst), t.transient_failures), (1, 0));
        // cannot be used
        let mut t = speech("http://127.0.0.1:9", Err(Some("crashed".into())), &told);
        assert_eq!(send(&mut t, &["Japanese"]).0, STOPPED);
        // a request that fails: told to the server, skipped as a transient failure
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut t = speech("http://127.0.0.1:9", Ok(format!("http://127.0.0.1:{closed}")), &told);
        t.phrase_started = Some(Instant::now());
        assert_eq!(send(&mut t, &["Japanese"]).0, Ok(true));
        assert_eq!((t.transient_failures, told.lock().unwrap().last().copied()), (1, Some(true)));
    }

    /// No engine (a speech.cpp model that does not know the language, no fallback): nothing is sent
    #[test]
    fn an_idle_side_sends_nothing() {
        let (root, hits) = counting(GOOGLE_SILENCE);
        let mut t = google(&root);
        t.engine = Engine::Idle;
        assert_eq!(send(&mut t, &["Japanese"]), (Ok(false), vec![]));
        assert_eq!(hits.load(Ordering::SeqCst), 0);
    }

    /// Through the app: the server of the side's model starts on the first need (that utterance is
    /// dropped), then the utterances go to it; a server that keeps dying is started once more, then given
    /// up with one error pushed, and the session stops
    #[test]
    fn the_app_serves_a_side_and_gives_up_on_a_dying_server() {
        use crate::app::speech::{fake, Handle};
        const HAAS: &str = "haas-ja-v1.0";
        let app = crate::app::test_app(9);
        let _model = fake::Model::install(&app);
        let (start, started) = fake::starter(&["ok"]);
        app.speech.set_start(start);
        let handle = || Box::new(Handle { app: app.me(), model: crate::weights::model(HAAS).unwrap(), name: format!("speech.cpp:{HAAS}"),
                                          candidate: ("Japanese".into(), "Japan".into()) });
        let mut t = google("http://127.0.0.1:9");
        t.engine = Engine::Speech(handle());
        assert_eq!(send(&mut t, &["Japanese"]).0, Ok(true));
        assert!(t.take_transcript().is_none());
        while app.speech.pid(HAAS).is_none() {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(send(&mut t, &["Japanese"]).0, Ok(true));
        assert_eq!(t.take_transcript().unwrap().text, "こんにちは");
        assert_eq!(started.load(Ordering::SeqCst), 1);
        app.speech.stop(&app);
        app.speech.take_pushed();

        let (start, started) = fake::starter(&["die"]);
        app.speech.set_start(start);
        let up_and_gone = |first: Option<u32>| {
            let end = Instant::now() + Duration::from_secs(30);
            while app.speech.pid(HAAS).is_none() || (first.is_some() && app.speech.pid(HAAS) == first) {
                assert!(Instant::now() < end);
                std::thread::sleep(Duration::from_millis(50));
            }
            std::thread::sleep(Duration::from_millis(1200));
            app.speech.pid(HAAS)
        };
        let mut t = google("http://127.0.0.1:9");
        t.engine = Engine::Speech(handle());
        assert_eq!(send(&mut t, &["Japanese"]).0, Ok(true));
        let first = up_and_gone(None);
        // gone: started once more, the utterance meanwhile dropped
        assert_eq!(send(&mut t, &["Japanese"]).0, Ok(true));
        up_and_gone(first);
        assert_eq!(started.load(Ordering::SeqCst), 2);
        // gone again before it served anything: given up, the session stops
        let mut result = Ok(true);
        for _ in 0..4 {
            result = send(&mut t, &["Japanese"]).0;
            if result.is_err() {
                break;
            }
        }
        assert_eq!(result, STOPPED);
        assert_eq!(started.load(Ordering::SeqCst), 2);
        let told = app.speech.take_pushed().1;
        assert_eq!(told.len(), 1, "{told:?}");
        assert_eq!(told[0]["error_code"], serde_json::json!("TRANSCRIPTION_SPEECH_UNAVAILABLE"));
        assert_eq!(told[0]["details"], serde_json::json!({"reason": "crashed", "model": HAAS}));
        app.speech.stop(&app);
    }

    fn japanese_pcm() -> Vec<u8> {
        let wav = std::env::var_os("VRCT_SPEECH_WAV").map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../testdata/whisper/audio/ja00.wav"));
        wav_pcm(&wav)
    }

    fn wav_pcm(wav: &std::path::Path) -> Vec<u8> {
        let wav = std::fs::read(wav).unwrap_or_else(|e| panic!("{}: {e}", wav.display()));
        let data = wav.windows(4).position(|w| w == b"data").expect("PCM WAV data") + 8;
        wav[data..].to_vec()
    }

    fn check_real_speech(catalog_model: &'static crate::weights::CatalogModel, model: std::path::PathBuf) {
        use crate::app::speech::{fake, Handle};
        let id = &catalog_model.id;
        let exe = std::env::var_os("VRCT_SPEECH_EXE").expect("set VRCT_SPEECH_EXE");
        assert!(model.is_file(), "{id}: {}", model.display());
        let app = crate::app::test_app_with_gpu();
        let selected = match std::env::var("VRCT_SPEECH_DEVICE").as_deref().unwrap_or("cpu") {
            "cpu" => 0,
            "gpu" => 1,
            other => panic!("unknown VRCT_SPEECH_DEVICE {other}"),
        };
        app.config.set("SELECTED_TRANSCRIPTION_COMPUTE_DEVICE", app.config.env().compute_devices[selected].clone()).unwrap();
        let _installed = fake::Model::install_real(&app, catalog_model, &model);
        app.speech.set_start(Arc::new(move |_, gguf, device, log| {
            println!("SPEECH {id} device={device} log={}", log.display());
            crate::local_server::start_speech_server(std::path::Path::new(&exe), gguf, device, log)
        }));
        let end = Instant::now() + Duration::from_secs(150);
        let api = loop {
            match app.speech.serve(&app, catalog_model) {
                Ok(api) => break api,
                Err(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(100)),
                Err(reason) => panic!("{id}: speech server unavailable ({reason:?})"),
            }
        };
        let response = api.http.get(&format!("{}/models", api.base_url), &[], Some(Duration::from_secs(5))).unwrap()
            .error_for_status().unwrap().json::<serde_json::Value>().unwrap();
        let ids: Vec<_> = response["data"].as_array().unwrap().iter().map(|row| row["id"].as_str().unwrap()).collect();
        println!("SPEECH {id} request model={:?}, GET /v1/models={ids:?}", api.model);
        assert_eq!(ids, [api.model.as_str()], "{id}");
        let (language, country, pcm) = if catalog_model.speech_languages.iter().any(|lang| lang == "Japanese") {
            ("Japanese", "Japan", japanese_pcm())
        } else {
            assert!(catalog_model.speech_languages.iter().any(|lang| lang == "English"), "{id}: no test WAV in a supported language");
            let wav = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../testdata/whisper/audio/en00.wav");
            ("English", "United States", wav_pcm(&wav))
        };
        let mut t = google("http://127.0.0.1:9");
        t.last_sample = pcm;
        t.engine = Engine::Speech(Box::new(Handle { app: app.me(), model: catalog_model,
            name: format!("speech.cpp:{id}"), candidate: (language.into(), country.into()) }));
        let (result, lines) = send(&mut t, &[language]);
        assert_eq!(result, Ok(true), "{id}: {lines:?}");
        let text = t.take_transcript().expect("a transcript from speech.cpp").text;
        println!("SPEECH {id} transcript={text}");
        assert!(!text.trim().is_empty(), "{id}");
        app.speech.stop(&app);
    }

    #[test]
    #[ignore = "needs VRCT_SPEECH_EXE and VRCT_SPEECH_MODEL"]
    fn wav_through_the_app_to_speech_cpp() {
        let id = std::env::var("VRCT_SPEECH_MODEL_ID").unwrap_or_else(|_| "haas-ja-v1.0".into());
        let model = std::env::var_os("VRCT_SPEECH_MODEL").expect("set VRCT_SPEECH_MODEL");
        check_real_speech(crate::weights::speech_model(&id).unwrap(), model.into());
    }

    #[test]
    #[ignore = "needs VRCT_SPEECH_EXE and VRCT_MODEL_ROOT with all catalog speech weights"]
    fn all_speech_models_through_the_app() {
        let root = std::path::PathBuf::from(std::env::var_os("VRCT_MODEL_ROOT").expect("set VRCT_MODEL_ROOT"));
        for model in crate::weights::catalog().iter().filter(|m| m.family == crate::weights::Family::Speech) {
            check_real_speech(model, model.dir(&root).join(&model.weights.files[0].path));
        }
    }

    #[test]
    #[ignore = "needs VRCT_WHISPER_RESOURCES, VRCT_MODEL_ROOT, VRCT_MODEL_ID and VRCT_WHISPER_WAV"]
    fn whisper_cpp_recording_uses_the_selected_model_and_stops() {
        use crate::app::{test_app_with_resources, Resources};
        let var = |key| std::path::PathBuf::from(std::env::var_os(key).expect(key));
        let app = test_app_with_resources(9, Http::local().unwrap(), Resources { dir: var("VRCT_WHISPER_RESOURCES") },
                                          vec![crate::compute::transcription_device(true)]);
        let id = std::env::var("VRCT_MODEL_ID").unwrap();
        let m = crate::weights::model(&id).unwrap();
        let dir = m.dir(&app.config.env().path_local);
        std::fs::create_dir_all(&dir).unwrap();
        let name = &m.weights.files[0].path;
        std::fs::hard_link(m.dir(&var("VRCT_MODEL_ROOT")).join(name), dir.join(name)).unwrap();
        app.config.set("WHISPER_WEIGHT_TYPE", serde_json::json!(id)).unwrap();
        app.config.set("MIC_TRANSCRIPTION_ENGINE", serde_json::json!("Whisper")).unwrap();
        let cpu = std::env::var("VRCT_WHISPER_DEVICE").as_deref() == Ok("cpu");
        app.config.set("SELECTED_TRANSCRIPTION_COMPUTE_DEVICE", crate::compute::transcription_device(cpu)).unwrap();
        let mut t = google("http://127.0.0.1:9");
        t.engine = crate::app::handlers::engine_named(&app, "Whisper").unwrap();
        let ready = || {
            let deadline = Instant::now() + crate::local_server::WHISPER_READY_LIMIT * 2 + Duration::from_secs(10);
            loop {
                if let Some(pid) = app.speech.pid(&id) { return pid; }
                assert!(app.speech.failed(&id).is_none() && Instant::now() < deadline, "server could not start");
                std::thread::sleep(Duration::from_millis(100));
            }
        };
        let original_pid = ready();
        t.last_sample = wav_pcm(&var("VRCT_WHISPER_WAV"));
        for candidates in [&["English"][..], &["Japanese","English"][..]] {
            let (r, log) = send(&mut t, candidates);
            assert_eq!(r, Ok(true), "{log:?}");
            let heard = t.take_transcript().expect("English transcript");
            assert_eq!(heard.language.as_deref(), Some("English"));
            assert!(heard.text.to_lowercase().contains("country"), "{}", heard.text);
        }
        // An unanswered request exercises the same recovery path as a child crash.
        let api = app.speech.serve(&app, m).unwrap();
        app.speech.done(&app, &api, Some(&crate::asr::TIMEOUT));
        assert_ne!(ready(), original_pid);
        assert!(!app.speech.current(&api));
        assert_eq!(send(&mut t, &["English"]).0, Ok(true));
        drop(t);
        assert!(app.speech.pid(&id).is_none());
        std::fs::remove_file(dir.join(name)).unwrap();
    }

    #[test]
    #[ignore = "needs VRCT_MODEL_ROOT, VRCT_MODEL_ID and VRCT_CT2_DEVICE"]
    fn whisper_wav_through_the_app() {
        let (model, root, device) = crate::app::ct2_test_selection();
        assert_eq!(model.family, crate::weights::Family::Whisper);
        let compute = crate::compute::best_compute_type(&device);
        let mut t = google("http://127.0.0.1:9");
        let whisper = load_whisper(&model.dir(&root), device["device"].as_str().unwrap(),
            device["device_index"].as_i64().unwrap() as i32, compute).unwrap();
        let expected = if ["tiny", "base", "small", "medium", "large-v1", "large-v2"].contains(&model.id.as_str()) { "zh" } else { "yue" };
        assert_eq!(whisper.language_code("yue"), expected, "{}", model.id);
        t.engine = Engine::Whisper(whisper);
        t.last_sample = japanese_pcm();
        let (result, lines) = send(&mut t, &["Japanese"]);
        assert_eq!(result, Ok(true), "{}: {lines:?}", model.id);
        let text = t.take_transcript().expect("Whisper transcript").text;
        println!("WHISPER {} {device} {compute} transcript={text}", model.id);
        assert!(!text.trim().is_empty());
    }

    #[test]
    #[ignore = "needs VRCT_MODEL_ROOT, VRCT_MODEL_ID, VRCT_CT2_DEVICE and a 16 kHz mono PCM16 VRCT_CANTONESE_WAV"]
    fn whisper_recognizes_the_saved_hong_kong_locale() {
        let (model, root, device) = crate::app::ct2_test_selection();
        let whisper = load_whisper(&model.dir(&root), device["device"].as_str().unwrap(), device["device_index"].as_i64().unwrap() as i32,
                                   crate::compute::best_compute_type(&device)).unwrap();
        let languages = Languages::new(serde_json::from_str(include_str!("../../data/transcription_languages.json")).unwrap());
        let candidate = [("Chinese Traditional".to_owned(), "Hong Kong".to_owned())];
        let pcm = wav_pcm(std::path::Path::new(&std::env::var_os("VRCT_CANTONESE_WAV").unwrap()));
        let mut t = google("http://127.0.0.1:9");
        println!("{} Cantonese token: {}", model.id, whisper.language_code("yue"));
        t.engine = Engine::Whisper(whisper);
        for speaker in [false, true] {
            t.speaker = speaker;
            t.last_sample.clone_from(&pcm);
            t.finalize_and_transcribe(&languages, &candidate, -0.8, 0.6, 0, &[], &|line| println!("{line}")).unwrap();
            let heard = t.take_transcript().expect("Hong Kong transcript");
            assert_eq!(heard.language.as_deref(), Some("Chinese Traditional"));
            println!("{} speaker={speaker}: {}", model.id, heard.text);
            assert!(!heard.text.trim().is_empty());
        }
    }

    const STOPPED: Result<bool, Failure> = Err(Failure { code: "ASR_ERROR", stage: "asr" });

    #[test]
    fn transient_failure_skips_the_phrase() {
        let mut t = google(&server(&[503, 200]));
        let (result, lines) = phrase(&mut t);
        assert_eq!(result, Ok(true));
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("[ASR-error][mic][Google] skipped (transient error 1/5)"), "{lines:?}");
        // the next phrase is sent
        let (result, lines) = phrase(&mut t);
        assert_eq!(result, Ok(true));
        assert!(lines[0].starts_with("[ASR-stats]"), "{lines:?}");
    }

    #[test]
    fn timeout_is_transient() {
        // a server that accepts and never answers
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let http = Http::redirected(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let e = http.get("http://example.invalid/", &[], Some(Duration::from_millis(200))).unwrap_err();
        assert!(e.downcast_ref::<reqwest::Error>().unwrap().is_timeout());
        assert!(asr::transient_send(&e));
    }

    #[test]
    fn connection_failure_is_transient_and_local_failure_is_not() {
        // nothing listens on the port once the listener is gone
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut t = google(&format!("http://127.0.0.1:{port}"));
        assert_eq!(phrase(&mut t).0, Ok(true));
        assert_eq!(t.transient_failures, 1);
        // a URL that cannot be requested is not a failure of the connection
        let e = Http::new().unwrap().get("not a url", &[], None).unwrap_err();
        assert!(!asr::transient_send(&e));
    }

    #[test]
    fn statuses_are_classified() {
        for status in [500, 502, 503, 504] {
            assert!(asr::transient_status(status), "{status}");
        }
        for status in [400, 401, 403, 404, 408, 429] {
            assert!(!asr::transient_status(status), "{status}");
        }
        assert_eq!(api_error(asr::TIMEOUT), AsrError::Transient("TRANSCRIPTION_API_TIMEOUT".into()));
        assert_eq!(api_error(asr::SERVER_UNAVAILABLE), AsrError::Transient("TRANSCRIPTION_API_SERVER_ERROR".into()));
        assert_eq!(api_error(asr::SERVER_ERROR), AsrError::Fatal("TRANSCRIPTION_API_SERVER_ERROR".into()));
        assert_eq!(api_error(asr::AUTH_FAILED), AsrError::Fatal("TRANSCRIPTION_API_AUTH_FAILED".into()));
        assert_eq!(api_error(asr::RATE_LIMITED), AsrError::Fatal("TRANSCRIPTION_API_RATE_LIMITED".into()));
    }

    #[test]
    fn fatal_failure_stops_at_once() {
        for status in [401, 403, 429, 400] {
            let mut t = google(&server(&[status]));
            let (result, lines) = phrase(&mut t);
            assert_eq!(result, STOPPED, "{status}");
            assert!(lines[0].starts_with("[ASR-error][mic][Google] asr="), "{lines:?}");
        }
        // a failure on this PC (a candidate language the engine does not have)
        let mut t = google(&server(&[]));
        let languages = Languages::new(serde_json::json!({}));
        assert_eq!(t.finalize_and_transcribe(&languages, &[("Japanese".into(), "Japan".into())], -0.8, 0.6, 0, &[], &|_| ()), STOPPED);
    }

    #[test]
    fn five_transient_failures_in_a_row_stop() {
        let mut t = google(&server(&[503; 5]));
        for n in 1..MAX_TRANSIENT_FAILURES {
            assert_eq!(phrase(&mut t).0, Ok(true), "{n}");
        }
        let (result, lines) = phrase(&mut t);
        assert_eq!(result, STOPPED);
        assert!(lines[0].starts_with("[ASR-error][mic][Google] asr="), "{lines:?}");
    }

    #[test]
    fn a_phrase_without_failure_starts_the_count_again() {
        // four skipped, one with nothing heard, four skipped: never five in a row
        let mut t = google(&server(&[503, 503, 503, 503, 200, 503, 503, 503, 503, 503]));
        for n in 0..9 {
            assert_eq!(phrase(&mut t).0, Ok(true), "{n}");
        }
        assert_eq!(t.transient_failures, 4);
        assert_eq!(phrase(&mut t).0, STOPPED);
    }
}
