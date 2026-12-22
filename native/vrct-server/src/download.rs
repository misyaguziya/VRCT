//! The models' downloads, only when the user asks (the screen's Download, or `--download`): VRCT's
//! own `weights::download_model` (each file's SHA-256 checked, `.part` files resumed, cancellable),
//! then the same check as VRCT's model tab (`gguf_model_ok`).
use crate::gpu::Part;
use crate::Log;
use serde::Serialize;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use vrct_backend::net::Http;
use vrct_backend::weights::{self, CatalogModel, Outcome};

/// The model's files are there and load (VRCT's gguf_model_ok, or for a CTranslate2 model its
/// whisper_loads / ct2_loads: loaded once on the CPU, then the verified marker is enough)
pub fn present(m: &CatalogModel, data: &Path) -> bool {
    weights::check(&m.dir(data), &|p| loads(m, data, p))
}

fn loads(m: &CatalogModel, data: &Path, dir: &Path) -> bool {
    // the sizes first: a download cut short is not loaded
    let sizes = weights::gguf_loads(m, dir);
    if !sizes || !crate::in_process(m) {
        return sizes;
    }
    let compute_type = vrct_ct2::best_compute_type("cpu", 0, "cpu");
    match m.family {
        weights::Family::Whisper => vrct_whisper::WhisperModel::new(dir, "cpu", 0, compute_type).is_ok(),
        _ => vrct_backend::translate::ctranslate2::Ct2Translator::load(data, &m.id, "cpu", 0, compute_type).is_ok(),
    }
}

fn remove_model_dir(root: &Path, dir: &Path) -> io::Result<()> {
    let relative = dir.strip_prefix(root).map_err(io::Error::other)?;
    let mut path = root.to_path_buf();
    // symlink_metadata does not follow the last component, so check parents before children.
    for component in relative.components() {
        path.push(component.as_os_str());
        let metadata = match std::fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        #[cfg(windows)]
        let is_reparse_point = {
            use std::os::windows::fs::MetadataExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
            metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        };
        #[cfg(not(windows))]
        let is_reparse_point = false;
        if metadata.file_type().is_symlink() || is_reparse_point {
            return Err(io::Error::other(format!("cannot delete through a link or reparse point: {}", path.display())));
        }
    }
    std::fs::remove_dir_all(dir)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum DownloadState {
    NotDownloaded,
    Downloading { progress: f64 },
    Downloaded,
    /// its child is being stopped and its files removed
    Deleting,
    /// "network", "sha256", "disk_space" (weights::Outcome) or "invalid" (got, but it does not load)
    Failed { reason: String },
}

enum Job {
    Running { progress: f64, cancel: Arc<AtomicBool> },
    Failed(String),
    Deleting,
}

#[derive(Default)]
pub struct Downloads {
    jobs: Mutex<HashMap<String, Job>>,
}

impl Downloads {
    pub fn state(&self, m: &CatalogModel, data: &Path) -> DownloadState {
        self.state_of(&m.id, || present(m, data))
    }

    /// A GPU part's state (the screen's GPU part items)
    pub fn part_state(&self, part: &Part, data: &Path) -> DownloadState {
        self.state_of(part.id, || part.present(data))
    }

    fn state_of(&self, id: &str, present: impl Fn() -> bool) -> DownloadState {
        match self.jobs.lock().unwrap().get(id) {
            Some(Job::Running { progress, .. }) => return DownloadState::Downloading { progress: *progress },
            Some(Job::Failed(reason)) => return DownloadState::Failed { reason: reason.clone() },
            Some(Job::Deleting) => return DownloadState::Deleting,
            None => {}
        }
        if present() { DownloadState::Downloaded } else { DownloadState::NotDownloaded }
    }

    /// Downloads `m` on its own thread (nothing when it is already downloading or being deleted)
    pub fn start(self: &Arc<Self>, m: &'static CatalogModel, data: PathBuf, endpoint: String, log: Arc<Log>) {
        let what = format!("{} download", m.id);
        log.line(&format!("{what} started ({endpoint})"));
        let check = data.clone();
        self.run(m.id.clone(), what, log.clone(), move || present(m, &check), move |cancel, progress| match Http::new() {
            Ok(http) => weights::download_model(&http, endpoint.trim_end_matches('/'), &data, m, &|p| loads(m, &data, p), cancel, progress,
                                                &|message, what| log.line(&format!("{message} ({what})"))),
            Err(_) => Outcome::Failed("network"),
        }, || {});
    }

    /// Downloads the GPU part on its own thread; `done` is told when it is there
    pub fn start_part(self: &Arc<Self>, part: &'static Part, data: PathBuf, log: Arc<Log>, done: impl FnOnce() + Send + 'static) {
        let what = format!("{} GPU part download", part.id);
        let urls: Vec<&str> = part.sources.iter().map(|s| s.url).collect();
        log.line(&format!("{what} started ({})", urls.join(", ")));
        let check = data.clone();
        self.run(part.id.into(), what, log, move || part.present(&check), move |cancel, progress| match Http::new() {
            Ok(http) => crate::gpu::fetch(part, &http, &data, cancel, progress),
            Err(_) => Outcome::Failed("network"),
        }, done);
    }

    /// `work` on its own thread as the job `id`, then "invalid" when it is done but not `present`
    fn run(self: &Arc<Self>, id: String, what: String, log: Arc<Log>, present: impl FnOnce() -> bool + Send + 'static,
           work: impl FnOnce(&AtomicBool, &dyn Fn(f64)) -> Outcome + Send + 'static, done: impl FnOnce() + Send + 'static) {
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut jobs = self.jobs.lock().unwrap();
            if matches!(jobs.get(&id), Some(Job::Running { .. } | Job::Deleting)) {
                return;
            }
            jobs.insert(id.clone(), Job::Running { progress: 0.0, cancel: cancel.clone() });
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let progress = |p: f64| {
                if let Some(Job::Running { progress, .. }) = me.jobs.lock().unwrap().get_mut(&id) {
                    *progress = p;
                }
            };
            let outcome = work(&cancel, &progress);
            let result = match outcome {
                Outcome::Done if present() => None,
                Outcome::Done => Some(Job::Failed("invalid".into())),
                Outcome::Failed(reason) => Some(Job::Failed(reason.into())),
                Outcome::Cancelled => None,
            };
            log.line(&format!("{what} {}", match (&outcome, &result) {
                (Outcome::Cancelled, _) => "cancelled".to_string(),
                (_, None) => "finished".to_string(),
                (_, Some(Job::Failed(reason))) => format!("failed ({reason})"),
                _ => unreachable!(),
            }));
            let finished = matches!((&outcome, &result), (Outcome::Done, None));
            {
                let mut jobs = me.jobs.lock().unwrap();
                match result {
                    Some(failed) => jobs.insert(id, failed),
                    None => jobs.remove(&id),
                };
            }
            if finished {
                done();
            }
        });
    }

    /// Marks `id` as being deleted (it is no longer used nor downloaded); a download under way is not
    /// deleted but cancelled (the screen offers that instead)
    pub fn begin_delete(&self, id: &str) -> anyhow::Result<()> {
        let mut jobs = self.jobs.lock().unwrap();
        match jobs.get(id) {
            Some(Job::Running { .. }) => anyhow::bail!("{id} is downloading; cancel it instead"),
            Some(Job::Deleting) => anyhow::bail!("{id} is already being deleted"),
            _ => jobs.insert(id.to_string(), Job::Deleting),
        };
        Ok(())
    }

    /// Removes the folder of `m` (named from the catalog only) and ends `begin_delete`, or ends it
    /// without removing anything (`remove` false: the child could not be stopped)
    pub fn finish_delete(&self, m: &CatalogModel, data: &Path, remove: bool) -> std::io::Result<()> {
        let result = if remove { remove_model_dir(data, &m.dir(data)) } else { Ok(()) };
        self.jobs.lock().unwrap().remove(&m.id);
        result
    }

    /// Ends `begin_delete` of something that is not a model (the GPU part)
    pub fn end_delete(&self, id: &str) {
        self.jobs.lock().unwrap().remove(id);
    }

    /// Stops a download; its `.part` files are kept for the next time (as VRCT's model tab)
    pub fn cancel(&self, id: &str) {
        if let Some(Job::Running { cancel, .. }) = self.jobs.lock().unwrap().get(id) {
            cancel.store(true, Ordering::SeqCst);
        }
    }
}
