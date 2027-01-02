//! Translation (models/translation/translation_translator.py's `Translator`): the engines, the
//! language codes of languages.yml, and translate()'s three outcomes.
#[cfg(feature = "server-ct2")]
pub mod ctranslate2;
pub mod deepl;
pub mod llm;
pub mod llamacpp;
pub(crate) mod nllbcpp;

use crate::net::Http;
use anyhow::{Context, Result};
use llm::{Engine, HistoryItem, LlmClient};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// translator_engines' timeout as Translator passes it (_WEB_TRANSLATOR_TIMEOUT_SECONDS)
pub(crate) const WEB_TRANSLATOR_TIMEOUT_SECONDS: f64 = 10.0;

/// translate()'s result: the text, None (the language pair is not in this engine's table) or
/// False (the engine failed; the reason is kept for the error log).
#[derive(Clone, Debug, PartialEq)]
pub enum Translation {
    Text(String),
    Unsupported,
    Failed(String),
}

pub struct Translator {
    http: Http,
    settings_dir: PathBuf,
    languages: serde_yaml::Value,
    deepl: Option<deepl::DeepL>,
    /// The LLM engines with a client (authenticated / connected)
    llm: HashMap<&'static str, LlmClient>,
    pub lmstudio_connected: bool,
    pub ollama_connected: bool,
    /// In the tests: answers every pair the engine knows (engine, target language, message)
    #[cfg(test)]
    pub fake: Option<fn(&str, &str, &str) -> Translation>,
    #[cfg(test)]
    pub offline_fake: Option<fn(&str, &str, &str) -> Translation>,
}

impl Translator {
    /// `settings_dir`: translation_settings (prompt/*.yml, languages/languages.yml)
    pub fn new(http: Http, settings_dir: &Path) -> Result<Self> {
        let languages = serde_yaml::from_slice(&std::fs::read(settings_dir.join("languages").join("languages.yml"))?)?;
        Ok(Self {
            http,
            settings_dir: settings_dir.to_path_buf(),
            languages,
            deepl: None,
            llm: HashMap::new(),
            lmstudio_connected: false,
            ollama_connected: false,
            #[cfg(test)]
            fake: None,
            #[cfg(test)]
            offline_fake: None,
        })
    }

    /// The legacy client authentication helper used by the Python parity fixture.
    pub fn authenticate_deepl(&mut self, key: &str) -> Result<bool, String> {
        match deepl::DeepL::check_key(self.http.clone(), key) {
            Ok(client) => {
                self.put_deepl(Some(client));
                Ok(true)
            }
            Err(_) => {
                self.put_deepl(None);
                Err("DeepL authentication failed".into())
            }
        }
    }

    pub(crate) fn put_deepl(&mut self, client: Option<deepl::DeepL>) {
        self.deepl = client;
    }

    /// authenticationRegistryAuthKey / authenticationOpenAICompatibleAuthKey: a new client; kept
    /// only when the key works.
    pub fn authenticate_llm(&mut self, engine: Engine, auth_key: &str, base_url: Option<&str>) -> Result<bool> {
        let mut client = LlmClient::new(engine, self.http.clone(), &self.settings_dir, base_url)?;
        let ok = client.set_auth_key(auth_key)?;
        if ok {
            self.llm.insert(engine.key(), client);
        } else {
            self.llm.remove(engine.key());
        }
        Ok(ok)
    }

    /// setLMStudioClientURL
    pub fn set_lmstudio_url(&mut self, base_url: Option<&str>) -> Result<bool> {
        let mut client = LlmClient::new(Engine::LmStudio, self.http.clone(), &self.settings_dir, base_url)?;
        self.lmstudio_connected = client.set_base_url(base_url);
        if self.lmstudio_connected {
            self.llm.insert(Engine::LmStudio.key(), client);
        } else {
            self.llm.remove(Engine::LmStudio.key());
        }
        Ok(self.lmstudio_connected)
    }

    /// checkOllamaClient
    pub fn check_ollama(&mut self) -> Result<bool> {
        let client = LlmClient::new(Engine::Ollama, self.http.clone(), &self.settings_dir, None)?;
        self.ollama_connected = client.authentication_check();
        if self.ollama_connected {
            self.llm.insert(Engine::Ollama.key(), client);
        } else {
            self.llm.remove(Engine::Ollama.key());
        }
        Ok(self.ollama_connected)
    }

    /// getXModelList: [] without a client
    pub fn get_model_list(&mut self, engine: Engine) -> Result<Vec<String>> {
        match self.llm.get_mut(engine.key()) {
            None => Ok(vec![]),
            Some(c) => c.get_model_list(),
        }
    }

    /// setXModel: False without a client
    pub fn set_model(&mut self, engine: Engine, model: &str) -> Result<bool> {
        match self.llm.get_mut(engine.key()) {
            None => Ok(false),
            Some(c) => c.set_model(model),
        }
    }

    /// A client prepared without the translator's lock (the start-up checks run side by side):
    /// kept when Some, as authenticate_llm / set_lmstudio_url / check_ollama would keep it
    pub fn put_client(&mut self, engine: Engine, client: Option<LlmClient>) {
        match engine {
            Engine::LmStudio => self.lmstudio_connected = client.is_some(),
            Engine::Ollama => self.ollama_connected = client.is_some(),
            _ => {}
        }
        match client {
            Some(c) => self.llm.insert(engine.key(), c),
            None => self.llm.remove(engine.key()),
        };
    }

    pub fn settings_dir(&self) -> &Path {
        &self.settings_dir
    }

    pub fn llm_client(&self, engine: Engine) -> Option<&LlmClient> {
        self.llm.get(engine.key())
    }

    /// getLanguageCode: (source code, target code), None when a name is not in the table
    pub fn language_code(&self, translator: &str, weight_type: &str, target_country: &str, source_language: &str,
                         target_language: &str) -> Option<(String, String)> {
        let mut target = target_language;
        let table = match translator {
            "DeepL_API" => {
                target = match target_language {
                    "English" if ["United States", "Canada", "Philippines"].contains(&target_country) => "English American",
                    "English" => "English British",
                    "Portuguese" if target_country == "Portugal" => "Portuguese European",
                    "Portuguese" => "Portuguese Brazilian",
                    other => other,
                };
                &self.languages[translator]
            }
            "CTranslate2" => {
                let (section, key) = crate::weights::offline_language_table(weight_type);
                &self.languages[section][key]
            }
            "Plamo_API" if self.llm_client(Engine::Plamo).is_some_and(LlmClient::uses_plamo_translate) => {
                &self.languages[llm::PLAMO_TRANSLATE_LANGUAGES]
            }
            _ => &self.languages[translator],
        };
        let code = |side: &str, name: &str| table[side][name].as_str().map(String::from);
        let target_table = if translator == "CTranslate2" && table.get("target_zh").is_some() && llamacpp::chinese_pair(source_language, target) {
            "target_zh"
        } else {
            "target"
        };
        Some((code("source", source_language)?, code(target_table, target)?))
    }

    /// translate(translator_name, weight_type, source, target, target_country, message,
    /// context_history, instructions)
    #[allow(clippy::too_many_arguments)]
    pub fn translate(&self, translator: &str, weight_type: &str, source_language: &str, target_language: &str,
                     target_country: &str, message: &str, context_history: &[HistoryItem], instructions: &str) -> Translation {
        if source_language == target_language {
            return Translation::Text(message.to_string());
        }
        let Some((source, target)) = self.language_code(translator, weight_type, target_country, source_language, target_language) else {
            return Translation::Unsupported;
        };
        #[cfg(test)]
        if let Some(fake) = self.fake {
            return fake(translator, target_language, message);
        }
        let result: Result<String> = match translator {
            "DeepL_API" => match &self.deepl {
                None => return Translation::Failed("DeepL is not authenticated".into()),
                Some(d) => d.translate(message, Some(&source), &target),
            },
            "Google" | "Bing" | "Papago" => vrct_translator_engines::translate_text(Some(message), &translator.to_lowercase(),
                Some(&source), Some(&target), Some(WEB_TRANSLATOR_TIMEOUT_SECONDS)).map_err(anyhow::Error::msg),
            name => match self.llm.get(name) {
                None => return Translation::Failed(format!("{name} has no client")),
                Some(client) => {
                    if !context_history.is_empty() {
                        client.set_context_history(context_history.to_vec());
                    }
                    client.translate(message, &source, &target, instructions)
                }
            },
        };
        match result.context(translator.to_string()) {
            Ok(text) => Translation::Text(text),
            Err(e) => Translation::Failed(format!("{e:#}")),
        }
    }
}
