//! `vrct-server.exe`: the server without a UI. The settings file holds everything; the options
//! below change it for this run only (`--save` writes them back).
use anyhow::{bail, Context, Result};
use std::path::PathBuf;
use std::sync::Arc;
use vrct_backend::asr::Languages;
use vrct_backend::net::Http;
use vrct_backend::translate::Translator;
use vrct_server::engine::{local_starter, Engine};
use vrct_server::http::{serve, AppState};
use vrct_server::{Config, Log, Paths};

const HELP: &str = "vrct-server [options]
  --config <file>        settings (default %LOCALAPPDATA%\\VRCT-Server\\config.json)
  --data <dir>           weights and logs (default: the settings file's folder)
  --resources <dir>      speech\\speech.exe, llama\\llama-server.exe, translation_settings\\ (default: beside the exe)
  --port <n>             (default 2233)
  --lan / --no-lan       listen on every interface (private addresses only) / 127.0.0.1 only (default)
  --asr-model <id|none>  speech.cpp model of VRCT's catalog (default qwen3-asr-0.6b)
  --asr-language <name>  VRCT language used when VRCT sends none (default Japanese)
  --mt-model <id|none>   llama.cpp model of VRCT's catalog (default hy-mt3-1.8b)
  --device <auto|cpu>    (default auto)
  --new-key              make a new API key (saved)
  --show-key             print the API key and exit
  --list-models          print the models that can be chosen and exit
  --save                 write the options above to the settings file";

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let (mut config_path, mut data, mut resources) = (local.join("VRCT-Server").join("config.json"), None, None);
    let mut changes: Vec<(String, String)> = vec![];
    let (mut new_key, mut show_key, mut save) = (false, false, false);
    while let Some(arg) = args.next() {
        let mut value = || args.next().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--config" => config_path = PathBuf::from(value()?),
            "--data" => data = Some(PathBuf::from(value()?)),
            "--resources" => resources = Some(PathBuf::from(value()?)),
            "--port" | "--asr-model" | "--asr-language" | "--mt-model" | "--device" => {
                let v = value()?;
                changes.push((arg, v));
            }
            "--lan" | "--no-lan" => changes.push((arg, String::new())),
            "--new-key" => new_key = true,
            "--show-key" => show_key = true,
            "--save" => save = true,
            "--list-models" => {
                for m in vrct_backend::weights::catalog() {
                    let kind = match m.family {
                        vrct_backend::weights::Family::Speech => "asr",
                        vrct_backend::weights::Family::Llama => "mt ",
                        _ => continue,
                    };
                    println!("{kind} {:<36} {:>5} MB  {}", m.id, m.size() >> 20, m.speech_languages.join(", "));
                }
                return Ok(());
            }
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            other => bail!("unknown option {other}\n\n{HELP}"),
        }
    }
    let mut config = Config::load_or_create(&config_path)?;
    let none = |v: String| (v != "none").then_some(v);
    for (option, v) in changes {
        match option.as_str() {
            "--port" => config.port = v.parse().context("--port")?,
            "--lan" => config.allow_lan = true,
            "--no-lan" => config.allow_lan = false,
            "--asr-model" => config.asr_model = none(v),
            "--asr-language" => config.asr_language = v,
            "--mt-model" => config.mt_model = none(v),
            "--device" => config.device = v,
            _ => unreachable!(),
        }
    }
    if new_key {
        config.api_key = vrct_server::new_api_key();
    }
    config.check()?;
    if save || new_key {
        config.save(&config_path)?;
    }
    if show_key {
        println!("{}", config.api_key);
        return Ok(());
    }
    let exe_dir = std::env::current_exe()?.parent().context("exe folder")?.to_path_buf();
    // absolute: the children run in their own folders
    let paths = Paths {
        resources: std::path::absolute(resources.unwrap_or(exe_dir))?,
        data: std::path::absolute(data.unwrap_or_else(|| config_path.parent().map(PathBuf::from).unwrap_or_default()))?,
    };
    let log = Arc::new(Log::to_file(&paths.log()));
    let translator = Translator::new(Http::local()?, &paths.resources.join("translation_settings"))
        .with_context(|| format!("translation_settings in {}", paths.resources.display()))?;
    let languages = Languages::new(serde_json::from_str(include_str!("../../data/transcription_languages.json"))?);

    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let host = if config.allow_lan { "0.0.0.0" } else { "127.0.0.1" };
        let listener = tokio::net::TcpListener::bind((host, config.port)).await
            .with_context(|| format!("listen on {host}:{}", config.port))?;
        let starter = local_starter(paths.clone(), config.device.clone(), config.hf_endpoint.clone(), log.clone());
        let asr = config.asr()?.map(|m| Engine::new(m, starter.clone(), log.clone()));
        let mt = config.mt()?.map(|m| Engine::new(m, starter.clone(), log.clone()));
        log.line(&format!("VRCT Server on {host}:{} (settings {}, data {})", config.port, config_path.display(), paths.data.display()));
        log.line(&format!("transcription (Custom): http://<this PC>:{}/asr/v1  model {}", config.port,
                          config.asr_model.as_deref().unwrap_or("off")));
        log.line(&format!("translation (OpenAI Compatible): http://<this PC>:{}/mt/v1  model {}", config.port,
                          config.mt_model.as_deref().unwrap_or("off")));
        log.line("API key: vrct-server --show-key");
        let state = Arc::new(AppState::new(config.api_key.clone(), asr, config.asr_language.clone(), mt, translator, languages, log));
        serve(listener, state).await?;
        Ok(())
    })
}
