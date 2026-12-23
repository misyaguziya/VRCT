//! Install the pinned SudachiDict-full separately from Sudachi's bundled tokenizer definitions.
use crate::net::Http;
use crate::weights::{download_verified, Outcome, DISK_MARGIN};
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) struct Dictionary<'a> {
    version: &'a str,
    url: &'a str,
    zip_bytes: u64,
    zip_hash: &'a str,
    dic_bytes: u64,
    dic_hash: &'a str,
}

pub(crate) const FULL: Dictionary = Dictionary {
    version: "20250825",
    url: "https://d2ej7fkh96fzlu.cloudfront.net/sudachidict/sudachi-dictionary-20250825-full.zip",
    zip_bytes: 126591740,
    zip_hash: "7ce16d45e9ff0ccb70a3c8ba70346240ef246e6ad499cfab033fc2c1da4d19b4",
    dic_bytes: 359725440,
    dic_hash: "08eac653b59c4ad579e38fcf64ce338fd3edab87c28a1ad97449f5fe2a9bcf87",
};

const NOTICES: [&str; 2] = ["LEGAL", "LICENSE-2.0.txt"];
const MARKER: &str = ".verified";

fn copy_checked(mut input: impl Read, path: &Path, limit: u64, cancel: &AtomicBool) -> Result<(u64, String)> {
    let mut hash = Sha256::new();
    let mut out = File::create(path)?;
    let mut bytes = 0;
    let mut buf = vec![0; 256 * 1024];
    loop {
        ensure!(!cancel.load(Ordering::SeqCst), "cancelled");
        let n = input.read(&mut buf)?;
        if n == 0 { break; }
        bytes += n as u64;
        ensure!(bytes <= limit, "Sudachi entry exceeds pinned size");
        out.write_all(&buf[..n])?;
        hash.update(&buf[..n]);
    }
    out.flush()?;
    Ok((bytes, format!("{:x}", hash.finalize())))
}

impl Dictionary<'_> {
    fn dir(&self, local: &Path) -> PathBuf {
        local.join("weights/sudachi").join(self.version)
    }

    fn stamp(&self, dir: &Path) -> Option<String> {
        let meta = fs::metadata(dir.join("system.dic")).ok()?;
        let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
        (meta.len() == self.dic_bytes && NOTICES.iter().all(|n| dir.join(n).is_file()))
            .then(|| format!("{}\n{}\n{modified}", self.version, self.dic_hash))
    }

    pub fn cached(&self, local: &Path) -> Option<PathBuf> {
        let dir = self.dir(local);
        let stamp = self.stamp(&dir)?;
        (fs::read_to_string(dir.join(MARKER)).ok()? == stamp).then(|| dir.join("system.dic"))
    }

    pub fn legacy(&self, local: &Path, resources: &Path) -> Option<PathBuf> {
        [resources.join("sudachi/system.dic"), local.join("weights/sudachi/legacy.dic")]
            .into_iter().find(|p| fs::metadata(p).is_ok_and(|m| m.len() == self.dic_bytes))
    }

    fn unpack(&self, zip: &Path, stage: &Path, cancel: &AtomicBool) -> Result<()> {
        let mut archive = zip::ZipArchive::new(File::open(zip)?)?;
        let prefix = format!("sudachi-dictionary-{}", self.version);
        let entry = archive.by_name(&format!("{prefix}/system_full.dic"))?;
        ensure!(entry.size() == self.dic_bytes, "incorrect Sudachi dictionary size");
        let (size, hash) = copy_checked(entry, &stage.join("system.dic"), self.dic_bytes, cancel)?;
        ensure!(size == self.dic_bytes && hash == self.dic_hash, "Sudachi dictionary SHA-256 mismatch");
        for notice in NOTICES {
            let entry = archive.by_name(&format!("{prefix}/{notice}"))?;
            ensure!(entry.size() > 0, "empty Sudachi notice");
            copy_checked(entry, &stage.join(notice), 1 << 20, cancel)?;
        }
        Ok(())
    }

    /// With no HTTP client (startup), only an existing cache or verified legacy dictionary can be used.
    pub fn install<T>(&self, local: &Path, resources: &Path, http: Option<&Http>, cancel: &AtomicBool,
                      progress: &dyn Fn(&'static str, u64), open: impl Fn(&Path) -> Result<T>) -> Result<T, Outcome> {
        let dir = self.dir(local);
        let failed = |e: anyhow::Error| {
            crate::ipc::log(format!("Sudachi: {e:#}"));
            if cancel.load(Ordering::SeqCst) {
                return Outcome::Cancelled;
            }
            match e.downcast_ref::<std::io::Error>().map(|e| e.kind()) {
                Some(std::io::ErrorKind::StorageFull) => Outcome::Failed("disk_space"),
                Some(std::io::ErrorKind::PermissionDenied) => Outcome::Failed("write"),
                _ => Outcome::Failed("install"),
            }
        };
        fs::create_dir_all(&dir).map_err(|e| failed(e.into()))?;
        // Windows releases the exclusive handle on process exit, including after an interrupted install.
        let _lock = File::options().create(true).truncate(false).write(true).share_mode(0)
            .open(dir.join(".install.lock")).map_err(|e| failed(e.into()))?;
        if let Some(reader) = self.cached(local).and_then(|p| open(&p).ok()) { return Ok(reader); }
        let stage = dir.join(".install");
        if stage.exists() { fs::remove_dir_all(&stage).map_err(|e| failed(e.into()))?; }
        fs::create_dir(&stage).map_err(|e| failed(e.into()))?;
        let legacy = self.legacy(local, resources);
        let space = |need| {
            if crate::platform::free_space(&dir).is_some_and(|free| free < need + DISK_MARGIN) {
                return Err(Outcome::Failed("disk_space"));
            }
            Ok(())
        };
        let install = || {
            let mut migrated = false;
            if let Some(source) = &legacy {
                space(self.dic_bytes)?;
                progress("verifying", 0);
                let copied = File::open(source).map_err(anyhow::Error::from)
                    .and_then(|file| copy_checked(file, &stage.join("system.dic"), self.dic_bytes, cancel));
                if copied.is_ok_and(|(n, h)| n == self.dic_bytes && h == self.dic_hash) {
                    for notice in NOTICES {
                        fs::copy(resources.join("licenses/sudachidict-full").join(notice), stage.join(notice))
                            .map_err(|e| failed(e.into()))?;
                    }
                    migrated = true;
                }
            }
            if cancel.load(Ordering::SeqCst) { return Err(Outcome::Cancelled); }
            if !migrated {
                let http = http.ok_or(Outcome::Failed("missing"))?;
                space(self.zip_bytes + self.dic_bytes)?;
                let archive = stage.join("dictionary.zip");
                match download_verified(http, self.url, &archive, self.zip_bytes, self.zip_hash, cancel,
                    &|bytes| progress("downloading", 100 * bytes / self.zip_bytes), &|| progress("verifying", 100),
                    &|msg, _| crate::ipc::log(msg)) {
                    Outcome::Done => {}
                    Outcome::Failed("disk_full") => return Err(Outcome::Failed("write")),
                    Outcome::Failed("not_found") => return Err(Outcome::Failed("network")),
                    other => return Err(other),
                }
                self.unpack(&archive, &stage, cancel).map_err(failed)?;
            }
            if cancel.load(Ordering::SeqCst) { return Err(Outcome::Cancelled); }
            // Invalidate any older stamp before replacing files. An interrupted publish is retried.
            if dir.join(MARKER).exists() { fs::remove_file(dir.join(MARKER)).map_err(|e| failed(e.into()))?; }
            for name in ["system.dic", NOTICES[0], NOTICES[1]] {
                fs::rename(stage.join(name), dir.join(name)).map_err(|e| failed(e.into()))?;
            }
            let reader = open(&dir.join("system.dic")).map_err(failed)?;
            let stamp = self.stamp(&dir).context("incomplete dictionary").map_err(failed)?;
            fs::write(stage.join(MARKER), stamp).map_err(|e| failed(e.into()))?;
            fs::rename(stage.join(MARKER), dir.join(MARKER)).map_err(|e| failed(e.into()))?;
            // Only the installer-owned staging copy is disposable. Portable installs keep their original.
            let _ = fs::remove_file(local.join("weights/sudachi/legacy.dic"));
            Ok(reader)
        };
        let result = install();
        if let Err(e) = fs::remove_dir_all(&stage) { crate::ipc::log(format!("Sudachi cleanup: {e}")); }
        result
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    struct Fixture {
        local: PathBuf,
        archive: Vec<u8>,
        zip_hash: String,
        dic_hash: String,
    }

    impl Fixture {
        fn new() -> Self {
            let local = std::env::temp_dir().join(format!("vrct-sudachi-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&local).unwrap();
            let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
            for (name, content) in [("system_full.dic", "fixture"), ("LEGAL", "notice"), ("LICENSE-2.0.txt", "license"),
                                    ("unrequested", "unused")] {
                zip.start_file(format!("sudachi-dictionary-test/{name}"), zip::write::SimpleFileOptions::default()).unwrap();
                zip.write_all(content.as_bytes()).unwrap();
            }
            let archive = zip.finish().unwrap().into_inner();
            Self { local, zip_hash: format!("{:x}", Sha256::digest(&archive)),
                   dic_hash: format!("{:x}", Sha256::digest(b"fixture")), archive }
        }

        fn definition(&self) -> Dictionary<'_> {
            Dictionary { version: "test", url: "https://upstream.test/pinned.zip", zip_bytes: self.archive.len() as u64,
                         zip_hash: &self.zip_hash, dic_bytes: 7, dic_hash: &self.dic_hash }
        }

        fn http(&self) -> Http {
            let bytes = self.archive.clone();
            Http::redirected(&crate::app::test_server(move |path| {
                assert_eq!(path, "/pinned.zip");
                (200, bytes.clone())
            })).unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.local); }
    }

    #[test]
    fn download_and_open_before_publishing_marker() {
        let f = Fixture::new();
        let d = f.definition();
        let open = |p: &Path| {
            assert!(d.cached(&f.local).is_none());
            assert_eq!(fs::read(p)?, b"fixture");
            Ok(())
        };
        let phases = std::cell::RefCell::new(Vec::new());
        d.install(&f.local, &f.local, Some(&f.http()), &AtomicBool::new(false),
                  &|p, _| phases.borrow_mut().push(p.to_owned()), open).unwrap();
        assert!(phases.borrow().iter().any(|p| p == "downloading"));
        assert_eq!(phases.borrow().last().unwrap(), "verifying");
        assert!(d.cached(&f.local).is_some());
        assert!(!d.dir(&f.local).join("unrequested").exists());
        assert!(!d.dir(&f.local).join(".install").exists());
    }

    #[test]
    fn cancel_transfer_or_verification_then_retry() {
        for phase in ["downloading", "verifying"] {
            let f = Fixture::new();
            let d = f.definition();
            let http = f.http();
            let cancel = AtomicBool::new(false);
            let result = d.install(&f.local, &f.local, Some(&http), &cancel,
                &|p, _| { if p == phase { cancel.store(true, Ordering::SeqCst); } }, |_| Ok(()));
            assert_eq!(result, Err(Outcome::Cancelled));
            assert!(d.cached(&f.local).is_none());
            assert!(!d.dir(&f.local).join(".install").exists());
            cancel.store(false, Ordering::SeqCst);
            d.install(&f.local, &f.local, Some(&http), &cancel, &|_, _| {}, |_| Ok(())).unwrap();
        }
    }

    #[test]
    fn rejects_wrong_zip_or_entry_hash_or_unreadable_dictionary() {
        for failure in ["zip", "entry", "open"] {
            let f = Fixture::new();
            let mut d = f.definition();
            if failure == "zip" { d.zip_hash = "wrong"; }
            if failure == "entry" { d.dic_hash = "wrong"; }
            let result = d.install(&f.local, &f.local, Some(&f.http()), &AtomicBool::new(false), &|_, _| {}, |_| {
                assert_eq!(failure, "open");
                anyhow::bail!("unreadable")
            });
            assert!(matches!(result, Err::<(), _>(Outcome::Failed(_))));
            assert!(d.cached(&f.local).is_none());
            assert!(!d.dir(&f.local).join(".install").exists());
        }
    }

    #[test]
    fn migrates_only_matching_legacy_dictionary_without_network() {
        let f = Fixture::new();
        let d = f.definition();
        let resources = f.local.join("_internal");
        let old = resources.join("sudachi/system.dic");
        let notices = resources.join("licenses/sudachidict-full");
        fs::create_dir_all(old.parent().unwrap()).unwrap();
        fs::create_dir_all(&notices).unwrap();
        for name in NOTICES { fs::write(notices.join(name), name).unwrap(); }
        fs::write(&old, "corrupt").unwrap();
        let install = || d.install(&f.local, &resources, None, &AtomicBool::new(false), &|_, _| {}, |p| Ok(fs::read(p)?));
        assert!(install().is_err());
        assert!(d.cached(&f.local).is_none());
        fs::write(&old, "fixture").unwrap();
        assert_eq!(install().unwrap(), b"fixture");
        assert!(d.cached(&f.local).is_some());
    }
}
