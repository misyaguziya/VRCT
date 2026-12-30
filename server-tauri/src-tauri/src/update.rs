//! The app's updates, as VRCT-TTS's update.rs: a newer release on GitHub, its `*-setup.exe`
//! downloaded and checked against the SHA-256 GitHub gives the asset (`digest`), then the NSIS
//! installer started passive (/P), restarting the app (/R), and the app quits.
//!
//! VRCT-Server's releases are in VRCT's repository with the tags `server-v<version>`, beside VRCT's
//! own `v<version>`, so `/releases/latest` (VRCT's) is not used: the releases list, only the
//! `server-v` tags. A beta (a version with `-`) is offered betas and releases; a release, releases only.
use anyhow::{bail, Context};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Write;
use tauri::{AppHandle, Emitter, Manager};

// ponytail: the newest 100 releases of VRCT's repository; page on when VRCT has 100 releases after the last server-v one
const RELEASES: &str = "https://api.github.com/repos/misyaguziya/VRCT/releases?per_page=100";
const TAG: &str = "server-v";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    /// "sha256:<hex>"; older assets have none
    digest: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct UpdateInfo {
    version: String,
    /// the release's page (what's new)
    url: String,
}

#[derive(Serialize, Clone)]
struct Progress {
    done: u64,
    total: u64,
}

/// The releases list (VRCT_SERVER_UPDATE_URL: another one, for testing)
fn releases_url() -> String {
    std::env::var("VRCT_SERVER_UPDATE_URL").unwrap_or_else(|_| RELEASES.into())
}

/// The newest VRCT-Server release above `current` in GitHub's releases list, with its version
fn newest(releases: Vec<Release>, current: &str) -> Option<(Version, Release)> {
    let current = Version::parse(current).ok()?;
    let beta = !current.pre.is_empty();
    releases
        .into_iter()
        .filter(|r| !r.draft && (beta || !r.prerelease))
        .filter_map(|r| Some((Version::parse(r.tag_name.strip_prefix(TAG)?).ok()?, r)))
        .filter(|(v, _)| (beta || v.pre.is_empty()) && *v > current)
        .max_by(|a, b| a.0.cmp(&b.0))
}

fn client() -> reqwest::Result<reqwest::Client> {
    // GitHub's API answers no request without a User-Agent
    reqwest::Client::builder().user_agent(concat!("VRCT-Server/", env!("CARGO_PKG_VERSION"))).build()
}

async fn newer(client: &reqwest::Client, current: &str) -> anyhow::Result<Option<(Version, Release)>> {
    let url = releases_url();
    let body = client.get(&url).send().await?.error_for_status()?.bytes().await?;
    let releases: Vec<Release> = serde_json::from_slice(&body).with_context(|| format!("{url}: not a releases list"))?;
    Ok(newest(releases, current))
}

/// `{ version, url }` of a newer release, null when this is the newest
#[tauri::command]
pub async fn check_update(app: AppHandle) -> Result<Option<UpdateInfo>, String> {
    let current = app.package_info().version.to_string();
    let found = newer(&client().map_err(|e| e.to_string())?, &current).await.map_err(|e| format!("{e:#}"))?;
    Ok(found.map(|(v, r)| UpdateInfo { version: v.to_string(), url: r.html_url }))
}

/// Downloads the installer (`update_progress` events), checks it, starts it and quits
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    install(&app).await.map_err(|e| format!("{e:#}"))
}

async fn install(app: &AppHandle) -> anyhow::Result<()> {
    let client = client()?;
    let current = app.package_info().version.to_string();
    let Some((version, release)) = newer(&client, &current).await? else {
        bail!("no newer release");
    };
    let asset = release.assets.iter().find(|a| a.name.ends_with("-setup.exe")).with_context(|| format!("no installer in {TAG}{version}"))?;
    // nothing unchecked is run
    let Some(sha256) = asset.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")) else {
        bail!("{}: no sha256 digest", asset.name);
    };
    let dir = std::env::temp_dir().join("vrct-server-update");
    std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    let dest = dir.join(&asset.name);
    let mut response = client.get(&asset.browser_download_url).send().await?.error_for_status()?;
    let total = response.content_length().unwrap_or(0);
    let mut file = std::fs::File::create(&dest).with_context(|| format!("create {}", dest.display()))?;
    let (mut hasher, mut done) = (Sha256::new(), 0u64);
    while let Some(chunk) = response.chunk().await? {
        file.write_all(&chunk).with_context(|| format!("write {}", dest.display()))?;
        hasher.update(&chunk);
        done += chunk.len() as u64;
        let _ = app.emit("update_progress", Progress { done, total });
    }
    drop(file);
    let got = format!("{:x}", hasher.finalize());
    if !got.eq_ignore_ascii_case(sha256) {
        let _ = std::fs::remove_file(&dest);
        bail!("{}: SHA-256 {got}, not {sha256}", asset.name);
    }
    // tauri-plugin-updater's arguments: passive, restart the app, update mode
    std::process::Command::new(&dest).args(["/P", "/R", "/UPDATE"]).spawn().with_context(|| format!("start {}", asset.name))?;
    // as the tray's Quit; off the async runtime (stop blocks on the server's own runtime)
    let controller = app.state::<std::sync::Arc<vrct_server::control::Controller>>().inner().clone();
    tauri::async_runtime::spawn_blocking(move || controller.stop()).await?;
    app.exit(0);
    Ok(())
}

/// A release page of VRCT-Server, opened from the update's "What's new"
pub fn release_page(url: &str) -> bool {
    url.starts_with("https://github.com/misyaguziya/VRCT/releases/tag/server-v")
}


#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, prerelease: bool) -> Release {
        Release { tag_name: tag.into(), html_url: format!("https://github.com/misyaguziya/VRCT/releases/tag/{tag}"), draft: false, prerelease, assets: vec![] }
    }

    fn pick(list: Vec<Release>, current: &str) -> Option<String> {
        newest(list, current).map(|(v, _)| v.to_string())
    }

    #[test]
    fn versions() {
        // VRCT's own releases are not VRCT-Server's
        let vrct = || vec![release("v4.0.0", false), release("v4.1.0-beta.1", true)];
        assert_eq!(pick(vrct(), "0.1.0-beta.1"), None);
        // betas: numbered, not compared as text (beta.10 > beta.9); the release above its betas
        let list = || vec![release("server-v0.1.0-beta.9", true), release("server-v0.1.0-beta.10", true), release("v4.0.0", false)];
        assert_eq!(pick(list(), "0.1.0-beta.1"), Some("0.1.0-beta.10".into()));
        assert_eq!(pick(list(), "0.1.0-beta.10"), None);
        let mut with_release = list();
        with_release.push(release("server-v0.1.0", false));
        assert_eq!(pick(with_release, "0.1.0-beta.10"), Some("0.1.0".into()));
        // a release is not offered betas
        assert_eq!(pick(vec![release("server-v0.2.0-beta.1", true)], "0.1.0"), None);
        assert_eq!(pick(vec![release("server-v0.2.0-beta.1", false)], "0.1.0"), None);
        assert_eq!(pick(vec![release("server-v0.1.1", false)], "0.1.0"), Some("0.1.1".into()));
        // older, drafts and broken tags are not
        assert_eq!(pick(vec![release("server-v0.0.9", false)], "0.1.0"), None);
        let mut draft = release("server-v9.0.0", false);
        draft.draft = true;
        assert_eq!(pick(vec![draft, release("server-vnext", false)], "0.1.0"), None);
    }

    #[test]
    fn github_list() {
        // the fields GitHub's API gives (the rest ignored)
        let json = r#"[{"tag_name":"server-v0.1.0-beta.2","html_url":"https://github.com/misyaguziya/VRCT/releases/tag/server-v0.1.0-beta.2","draft":false,"prerelease":true,"name":"VRCT-Server 0.1.0-beta.2",
            "assets":[{"name":"VRCT-Server_0.1.0-beta.2_x64-setup.exe","browser_download_url":"https://example.invalid/a.exe","size":1,"digest":"sha256:00"}]},
            {"tag_name":"v4.0.0","html_url":"x","draft":false,"prerelease":false,"assets":[]}]"#;
        let list: Vec<Release> = serde_json::from_str(json).unwrap();
        let (v, r) = newest(list, "0.1.0-beta.1").unwrap();
        assert_eq!(v.to_string(), "0.1.0-beta.2");
        assert_eq!(r.assets[0].digest.as_deref(), Some("sha256:00"));
        assert!(release_page(&r.html_url));
        assert!(!release_page("https://github.com/misyaguziya/VRCT/releases/tag/v4.0.0"));
    }
}
