//! The services behind the handlers (model.py's Model) and the language tables' questions
//! (which engine speaks which language).
use super::services::{Osc, Servers, Watchdog};
use crate::asr::{self, Languages};
use crate::clipboard::AppName;
use crate::config::Config;
use crate::keywords::Keywords;
use crate::logs::LogFile;
use crate::net::Http;
use crate::telemetry::Telemetry;
use crate::translate::llm::{is_plamo_translate, HistoryItem, PLAMO_TRANSLATE_LANGUAGES};
use crate::translate::Translator;
use crate::translit::Transliterator;
use anyhow::Result;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, RwLock};

/// The files beside the executable (or the folder given)
pub struct Resources {
    pub dir: PathBuf,
}

impl Resources {
    pub fn translation_settings(&self) -> PathBuf {
        self.dir.join("translation_settings")
    }

    /// SudachiPy's bundled tokenizer definitions
    pub fn sudachi(&self) -> PathBuf {
        self.dir.join("sudachi")
    }

    pub fn llama_exe(&self) -> PathBuf {
        self.dir.join("llama").join("llama-server.exe")
    }

    /// The bundled speech.cpp server (speech.exe beside its DLLs, speech.dll and the ggml ones)
    pub fn speech_exe(&self) -> PathBuf {
        self.dir.join("speech").join("speech.exe")
    }
}

pub struct Model {
    pub http: Http,
    pub resources: Resources,
    /// translation_lang (languages.yml): engine -> {source, target} (CTranslate2: weight type -> ...)
    pub translation_lang: Value,
    pub transcription_lang: Languages,
    /// read: translations (several targets at once); write: everything that changes it
    pub translator: RwLock<Translator>,
    /// isChangedTranslatorParameters: the CTranslate2 model loads again on the next use
    pub translator_changed: AtomicBool,
    pub watchdog: Arc<Watchdog>,
    pub osc: Osc,
    pub servers: Servers,
    pub telemetry: Telemetry,
    /// the microphone's word filter (keyword_processor)
    pub keywords: Mutex<Keywords>,
    /// the chat log (logger), while LOGGER_FEATURE is on
    pub logger: Mutex<Option<LogFile>>,
    pub(super) dictionary: Mutex<super::dictionary::State>,
    pub transliterator: Mutex<Option<Transliterator>>,
    /// VRChat's MuteSelf as last seen (None: not known yet)
    pub mic_mute_status: Mutex<Option<bool>>,
    /// the context of the LLM engines (the last messages)
    pub translation_history: Mutex<Vec<HistoryItem>>,
    pub previous_send_message: Mutex<String>,
    pub previous_receive_message: Mutex<String>,
    /// the window the clipboard pastes into (the Steam app SteamVR runs)
    pub app_name: AppName,
    /// the chat-bubble OCR while it runs
    pub ocr: Mutex<Option<crate::ocr_pipeline::OcrPipeline>>,
    /// the VR overlays and the log images
    pub overlays: super::overlay::Overlays,
    /// the VR keyboard
    pub keyboard: super::keyboard::Keyboard,
    /// the weight downloads running: model id -> its cancel flag
    pub downloads: Mutex<std::collections::HashMap<String, Arc<AtomicBool>>>,
    /// where the overlay's events go (set when the app is made)
    pub overlay_app: Arc<std::sync::OnceLock<std::sync::Weak<super::App>>>,
}

impl Model {
    pub fn new(http: Http, resources: Resources, transcription_lang: Value, config: &Config) -> Result<Model> {
        let settings = resources.translation_settings();
        let yaml: serde_yaml::Value = serde_yaml::from_slice(&std::fs::read(settings.join("languages").join("languages.yml"))?)?;
        let translation_lang = serde_json::to_value(yaml)?;
        let translator = Translator::new(http.clone(), &settings)?;
        let overlay_app: Arc<std::sync::OnceLock<std::sync::Weak<super::App>>> = Arc::default();
        let overlays = super::overlay::Overlays::new(config, resources.dir.join("fonts"), overlay_app.clone());
        Ok(Model {
            resources,
            translation_lang,
            transcription_lang: Languages::new(transcription_lang),
            translator: RwLock::new(translator),
            translator_changed: AtomicBool::new(false),
            watchdog: Arc::default(),
            osc: Osc::new(&config.get_str("OSC_IP_ADDRESS"), config.get("OSC_PORT").as_i64().unwrap_or(9000)),
            servers: Servers::default(),
            telemetry: Telemetry::new(option_env!("VRCT_TELEMETRY_APP_KEY").map(String::from)),
            keywords: Mutex::default(),
            logger: Mutex::new(None),
            dictionary: Mutex::default(),
            transliterator: Mutex::new(None),
            mic_mute_status: Mutex::new(None),
            translation_history: Mutex::default(),
            previous_send_message: Mutex::default(),
            previous_receive_message: Mutex::default(),
            ocr: Mutex::new(None),
            overlays,
            overlay_app,
            keyboard: super::keyboard::Keyboard::new(config),
            downloads: Mutex::default(),
            app_name: {
                crate::ipc::log("Clipboard initialized. Waiting for SteamVR.");
                AppName::watch(crate::ipc::log)
            },
            http,
        })
    }

    pub fn settings_dir(&self) -> &Path {
        &self.resources.dir
    }

    // ---------------------------------------------------------------- translation languages

    /// getTranslationLanguagesForEngine: the source languages of the engine and its selected model.
    pub fn translation_languages_for_engine(&self, config: &Config, engine: &str) -> Vec<String> {
        let table = if engine == "CTranslate2" {
            let mut model = config.get_str("SELECTED_LLAMA_MODEL");
            if model.is_empty() {
                model = config.get_str("CTRANSLATE2_WEIGHT_TYPE");
            }
            let (section, key) = crate::weights::offline_language_table(&model);
            &self.translation_lang[section][key]
        } else if engine == "Plamo_API" && is_plamo_translate(&config.get_str("SELECTED_PLAMO_MODEL")) {
            &self.translation_lang[PLAMO_TRANSLATE_LANGUAGES]
        } else {
            &self.translation_lang[engine]
        };
        table["source"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default()
    }

    pub fn is_language_supported_by_engine(&self, config: &Config, engine: &str, language: &str) -> bool {
        self.translation_languages_for_engine(config, engine).iter().any(|l| l == language)
    }

    /// pickDefaultLanguageForEngine: Japanese then English, else the engine's first language that
    /// transcription knows; never one in `avoid`
    pub fn pick_default_language_for_engine(&self, config: &Config, engine: &str, avoid: &[String]) -> Option<Value> {
        let avoided = |l: &str| avoid.iter().any(|a| a == l);
        for (language, country) in [("Japanese", "Japan"), ("English", "United States")] {
            if !avoided(language) && self.is_language_supported_by_engine(config, engine, language) {
                return Some(json!({"language": language, "country": country}));
            }
        }
        let table = self.transcription_lang.table();
        self.translation_languages_for_engine(config, engine).into_iter().find(|l| !avoided(l) && table.get(l).is_some()).map(|l| {
            let country = table[&l].as_object().and_then(|m| m.keys().next().cloned()).unwrap_or_default();
            json!({"language": l, "country": country})
        })
    }

    /// findTranslationEngines: the available engines (in the configured order) speaking every
    /// enabled language
    pub fn find_translation_engines(&self, config: &Config, source: &Value, target: &Value, status: &Value) -> Vec<String> {
        let enabled = |slots: &Value| -> Vec<String> {
            slots.as_object().map(|m| m.values().filter(|e| e["enable"] == json!(true)).filter_map(|e| e["language"].as_str().map(String::from)).collect())
                .unwrap_or_default()
        };
        let (sources, targets) = (enabled(source), enabled(target));
        let engines = config.get("SELECTABLE_TRANSLATION_ENGINE_LIST");
        engines.as_array().into_iter().flatten().filter_map(Value::as_str).filter(|engine| {
            let languages = self.translation_languages_for_engine(config, engine);
            sources.iter().chain(&targets).all(|l| languages.contains(l)) && status.get(*engine) == Some(&json!(true))
        }).map(String::from).collect()
    }

    // ---------------------------------------------------------------- transcription languages

    /// isLanguageSupportedByTranscriptionEngine: every entry for all but Deepgram, which checks the
    /// selected model's languages
    pub fn is_language_supported_by_transcription_engine(&self, config: &Config, engine: &str, language: &str, country: &str) -> bool {
        if self.transcription_lang.table().get(language).and_then(|c| c.get(country)).is_none() {
            return false;
        }
        if engine != "Deepgram" {
            return true;
        }
        let selected = config.get_str("SELECTED_DEEPGRAM_MODEL");
        let model_languages: Vec<String> = config.get("DEEPGRAM_MODEL_LANGUAGES").get(&selected).and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
        // "multi": any language
        if model_languages.iter().any(|c| c.to_lowercase() == "multi") {
            return true;
        }
        asr::resolve_deepgram_language(&self.transcription_lang, language, country, &model_languages).is_some()
    }

    /// getTranscriptionLanguagesForEngine
    pub fn transcription_languages_for_engine(&self, config: &Config, engine: &str) -> Vec<(String, String)> {
        let mut out = vec![];
        for (language, countries) in self.transcription_lang.table().as_object().into_iter().flatten() {
            for country in countries.as_object().into_iter().flat_map(|c| c.keys()) {
                if self.is_language_supported_by_transcription_engine(config, engine, language, country) {
                    out.push((language.clone(), country.clone()));
                }
            }
        }
        out
    }

    /// pickDefaultLanguageAndCountryForTranscriptionEngine
    pub fn pick_default_language_for_transcription_engine(&self, config: &Config, engine: &str, avoid: &[String]) -> Option<Value> {
        let avoided = |l: &str| avoid.iter().any(|a| a == l);
        for (language, country) in [("Japanese", "Japan"), ("English", "United States")] {
            if !avoided(language) && self.is_language_supported_by_transcription_engine(config, engine, language, country) {
                return Some(json!({"language": language, "country": country}));
            }
        }
        self.transcription_languages_for_engine(config, engine).into_iter().find(|(l, _)| !avoided(l))
            .map(|(language, country)| json!({"language": language, "country": country}))
    }

    /// getListLanguageAndCountry: every language some translation engine and transcription know,
    /// filtered by the transcription engines (the microphone's and the speaker's), sorted by language
    pub fn list_language_and_country(&self, config: &Config) -> Value {
        let transcription_engines = ["MIC_TRANSCRIPTION_ENGINE", "SPEAKER_TRANSCRIPTION_ENGINE"].map(|key| config.get_str(key));
        let table = self.transcription_lang.table();
        let mut languages: Vec<String> = vec![];
        let engines = config.get("SELECTABLE_TRANSLATION_ENGINE_LIST");
        for engine in engines.as_array().into_iter().flatten().filter_map(Value::as_str) {
            for language in self.translation_languages_for_engine(config, engine) {
                if table.get(&language).is_some() && !languages.contains(&language) {
                    languages.push(language);
                }
            }
        }
        languages.sort();
        let mut out = vec![];
        for language in languages {
            for country in table[&language].as_object().into_iter().flat_map(|c| c.keys()) {
                if transcription_engines.iter().all(|engine| self.is_language_supported_by_transcription_engine(config, engine, &language, country)) {
                    out.push(json!({"language": language, "country": country}));
                }
            }
        }
        json!(out)
    }
}

#[cfg(test)]
mod language_tests {
    use std::collections::{BTreeMap, BTreeSet};

    #[test]
    fn engine_tables_share_canonical_names_and_codes() {
        let app = super::super::test_app(9);
        let registry: BTreeMap<String, String> = serde_json::from_str(include_str!("../../../data/language_names.json")).unwrap();
        let mut owners = BTreeMap::new();
        let mut used = BTreeSet::new();
        let mut check = |name: &str, token: &str| {
            assert!(registry.contains_key(name), "unregistered name {name} ({token})");
            used.insert(name.to_owned());
            let code = token.to_lowercase();
            // Providers can omit the Chinese script; HK Traditional recognition uses Cantonese.
            // DeepL's regional target keys encode the country stored separately by recognition.
            let identity = match (code.as_str(), name) {
                ("zh", "Chinese Simplified" | "Chinese Traditional") => "Chinese",
                ("yue", "Chinese Traditional") => "Yue Chinese",
                ("en-us", "English") => "English American",
                ("en-gb", "English") => "English British",
                ("pt-br", "Portuguese") => "Portuguese Brazilian",
                ("pt-pt", "Portuguese") => "Portuguese European",
                _ => name,
            };
            if let Some(other) = owners.insert(code, identity.to_owned()) {
                assert_eq!(other, identity, "conflicting names for {token}");
            }
        };
        for (section, group) in app.model.translation_lang.as_object().unwrap() {
            let tables = if matches!(section.as_str(), "CTranslate2" | "LlamaCpp") {
                group.as_object().unwrap().values().collect()
            } else {
                vec![group]
            };
            for table in tables {
                for side in table.as_object().unwrap().values() {
                    for (name, token) in side.as_object().unwrap() {
                        check(name, token.as_str().unwrap());
                    }
                }
            }
        }
        for (name, countries) in app.model.transcription_lang.table().as_object().unwrap() {
            for country in countries.as_object().unwrap().values() {
                for code in country.as_object().unwrap().values() {
                    check(name, code.as_str().unwrap());
                }
            }
        }
        for model in crate::weights::catalog() {
            for name in &model.speech_languages {
                assert!(registry.contains_key(name), "{}: {name}", model.id);
            }
        }
        for (name, tag) in &registry {
            assert!(used.contains(name), "unused canonical language {name}");
            // Compare registry tags with all observed engine tokens as well.
            if let Some(owner) = owners.get(&tag.to_lowercase()) {
                assert_eq!(owner, name, "registry tag {tag}");
            }
        }
        assert_eq!(registry.values().collect::<BTreeSet<_>>().len(), registry.len(), "duplicate registry tag");
    }

    #[test]
    fn recognition_names_resolve_in_both_translation_directions() {
        let app = super::super::test_app(9);
        let translator = app.model.translator.read().unwrap();
        let mut missing = Vec::new();
        for (language, country, whisper, engines) in [
            ("Burmese", "Myanmar", "my", &["m2m100_418M-ct2-int8", "m2m100_1.2B-ct2-int8"][..]),
            ("Filipino", "Philippines", "tl", &["OpenAI_API", "OpenAI_Compatible", "LMStudio", "Ollama", "Groq_API", "OpenRouter_API",
                "nllb-200-distilled-600M-ct2-int8", "nllb-200-distilled-1.3B-ct2-int8", "nllb-200-3.3B-ct2-int8"]),
            ("Swahili", "Kenya", "sw", &["Bing"]),
            ("Persian", "Iran", "fa", &["Bing", "Google"]),
        ] {
            assert_eq!(app.model.transcription_lang.code(language, country, "Whisper"), Some(whisper));
            for &engine in engines {
                let backend = if crate::weights::model(engine).is_some() { "CTranslate2" } else { engine };
                for (source, target) in [(language, "Japanese"), ("Japanese", language)] {
                    if translator.language_code(backend, engine, country, source, target).is_none() {
                        missing.push(format!("{engine}: {source} -> {target}"));
                    }
                }
            }
        }
        assert!(missing.is_empty(), "{}", missing.join("\n"));
    }
}
