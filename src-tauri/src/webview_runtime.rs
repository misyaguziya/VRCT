use std::path::{Path, PathBuf};
use windows::Win32::UI::Shell::{FOLDERID_ProgramFilesX86, SHGetKnownFolderPath, KF_FLAG_DEFAULT};

const BROWSER_FOLDER: &str = "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER";

fn versions(application: &Path) -> Vec<([u32; 4], PathBuf)> {
    let mut folders: Vec<([u32; 4], PathBuf)> = Vec::new();
    if let Ok(entries) = application.read_dir() {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Ok(parts) = name
                .split('.')
                .map(str::parse::<u32>)
                .collect::<Result<Vec<_>, _>>()
            else {
                continue;
            };
            let Ok(version) = parts.try_into() else {
                continue;
            };
            let folder = entry.path();
            if folder.join("msedgewebview2.exe").is_file() && folder.join("msedge.dll").is_file() {
                folders.push((version, folder));
            }
        }
    }
    folders.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    folders
}

/// Sandbox can have an unregistered Evergreen installation. Prefer normal discovery and
/// explicit overrides. A fallback lasts for this launch, so Edge Update can replace a version.
pub(super) fn use_installed_runtime() {
    if std::env::var_os(BROWSER_FOLDER).is_some() || tauri::webview_version().is_ok() {
        return;
    }
    let Ok(path) =
        (unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramFilesX86, KF_FLAG_DEFAULT, None) })
    else {
        return;
    };
    let application =
        PathBuf::from(webview2_com::take_pwstr(path)).join("Microsoft/EdgeWebView/Application");
    for (_, folder) in versions(&application) {
        std::env::set_var(BROWSER_FOLDER, &folder);
        if tauri::webview_version().is_ok() {
            super::startup_log(&format!(
                "Using installed WebView2 Runtime at {}",
                folder.display()
            ));
            return;
        }
    }
    std::env::remove_var(BROWSER_FOLDER);
}

#[cfg(test)]
mod tests {
    use super::versions;

    #[test]
    fn runtime_candidates_require_a_browser_and_sort_by_numeric_version() {
        let root = std::env::temp_dir().join(format!("vrct-webview-{}", std::process::id()));
        for name in ["99.0.0.1", "100.0.0.2", "150.0.0.3", "151.0.0.4", "Installer"] {
            let folder = root.join(name);
            std::fs::create_dir_all(&folder).unwrap();
            if name != "150.0.0.3" {
                std::fs::write(folder.join("msedgewebview2.exe"), []).unwrap();
            }
            if name != "151.0.0.4" {
                std::fs::write(folder.join("msedge.dll"), []).unwrap();
            }
        }
        let found: Vec<_> = versions(&root)
            .into_iter()
            .map(|(version, _)| version)
            .collect();
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(found, [[100, 0, 0, 2], [99, 0, 0, 1]]);
    }
}
