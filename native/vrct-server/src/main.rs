//! `vrct-server.exe`: the server without the screen. The settings file holds everything; the options
//! below change it for this run only (`--save` writes them back). Nothing is downloaded unless asked
//! (`--download`).
use anyhow::{bail, Context, Result};
use std::path::PathBuf;
use vrct_server::control::Controller;
use vrct_server::download::DownloadState;
use vrct_server::Paths;

const HELP: &str = "vrct-server [options]
  --config <file>        settings (default %LOCALAPPDATA%\\VRCT-Server\\config.json)
  --data <dir>           weights and logs (default: the settings file's folder)
  --resources <dir>      speech\\speech.exe, llama\\llama-server.exe, translation_settings\\ (default: beside the exe)
  --port <n>             (default 2233)
  --host <ip>            the address to listen on: 127.0.0.1 (default, this PC only), a LAN address
                         of this PC, or 0.0.0.0 (every interface); private addresses only either way
  --lan / --no-lan       the same as --host 0.0.0.0 / --host 127.0.0.1
  --asr-model <id|none>  speech.cpp model of VRCT's catalog (default qwen3-asr-0.6b)
  --asr-language <name>  VRCT language used when VRCT sends none (default Japanese)
  --mt-model <id|none>   llama.cpp model of VRCT's catalog (default hy-mt3-1.8b)
  --device <auto|cpu>    (default auto)
  --new-key              make a new API key (saved)
  --show-key             print the API key and exit
  --list-models          print the models that can be chosen and exit
  --download <id>        download a model and exit
  --save                 write the options above to the settings file";

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let (mut config_path, mut data, mut resources) = (local.join("VRCT-Server").join("config.json"), None, None);
    let mut changes: Vec<(String, String)> = vec![];
    let (mut new_key, mut show_key, mut save, mut download) = (false, false, false, None);
    while let Some(arg) = args.next() {
        let mut value = || args.next().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--config" => config_path = PathBuf::from(value()?),
            "--data" => data = Some(PathBuf::from(value()?)),
            "--resources" => resources = Some(PathBuf::from(value()?)),
            "--download" => download = Some(value()?),
            "--port" | "--host" | "--asr-model" | "--asr-language" | "--mt-model" | "--device" => {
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
    let exe_dir = std::env::current_exe()?.parent().context("exe folder")?.to_path_buf();
    let config_path = std::path::absolute(config_path)?;
    // absolute: the children run in their own folders
    let paths = Paths {
        resources: std::path::absolute(resources.unwrap_or(exe_dir))?,
        data: std::path::absolute(data.unwrap_or_else(|| config_path.parent().map(PathBuf::from).unwrap_or_default()))?,
    };
    let controller = Controller::new(config_path.clone(), paths)?;
    let mut config = controller.config();
    let none = |v: String| (v != "none").then_some(v);
    for (option, v) in changes {
        match option.as_str() {
            "--port" => config.port = v.parse().context("--port")?,
            "--host" => config.host = v,
            "--lan" => config.host = "0.0.0.0".into(),
            "--no-lan" => config.host = "127.0.0.1".into(),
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
    if let Some(id) = download {
        controller.download(&id)?;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            match controller.download_state(&id) {
                Some(DownloadState::Downloading { .. }) => {}
                Some(DownloadState::Downloaded) => return Ok(()),
                other => bail!("download of {id}: {other:?}"),
            }
        }
    }
    // this run's options, not saved unless --save
    controller.set_config_for_run(config);
    controller.start()?;
    let log = controller.log.clone();
    let port = controller.config().port;
    log.line(&format!("transcription (Custom): http://<this PC>:{port}/asr/v1, translation (OpenAI Compatible): http://<this PC>:{port}/mt/v1"));
    log.line("API key: vrct-server --show-key. Models not downloaded: vrct-server --download <id>");
    loop {
        std::thread::park();
    }
}
