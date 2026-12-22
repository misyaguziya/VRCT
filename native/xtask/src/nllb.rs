use super::{fetch, native_dir, sha256_file, Entry};
use anyhow::{ensure, Context, Result};
use flate2::read::GzDecoder;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;

#[derive(Deserialize)]
pub(super) struct Source {
    version: String,
    url: String,
    sha256: String,
}

pub(super) fn entry() -> Result<Entry> {
    let mut table: BTreeMap<String, Entry> = toml::from_str(&fs::read_to_string(native_dir().join("third_party.toml"))?)?;
    table.remove("nllb-cpp").context("nllb-cpp in third_party.toml")
}

fn unpack(archive: &Path, prefix: &str, dest: &Path) -> Result<()> {
    for member in tar::Archive::new(GzDecoder::new(fs::File::open(archive)?)).entries()? {
        let mut member = member?;
        // Only the source files and directories are needed. The ggml archive includes symbolic links.
        let kind = member.header().entry_type();
        if !kind.is_file() && !kind.is_dir() { continue; }
        let original = member.path()?;
        let relative = original.strip_prefix(prefix)?;
        ensure!(relative.components().all(|c| matches!(c, std::path::Component::Normal(_))), "invalid source path: {}", original.display());
        let path = dest.join(relative);
        if kind.is_dir() {
            fs::create_dir_all(path)?;
        } else {
            fs::create_dir_all(path.parent().unwrap())?;
            member.unpack(path)?;
        }
    }
    Ok(())
}

fn cmake(command: &mut Command) -> Result<()> {
    let status = command.status().context("run CMake from an x64 Visual Studio developer shell")?;
    ensure!(status.success(), "{command:?} exited with {status}");
    Ok(())
}

fn clear_build_dir(path: &Path) -> Result<()> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("clear NLLB build directory {}", path.display())),
    }
}

pub(super) fn build(work: &Path) -> Result<()> {
    let entry = entry()?;
    let ggml = entry.ggml_source.as_ref().context("ggml source pin")?;
    let work = std::path::absolute(work)?;
    fs::create_dir_all(&work)?;
    let source_name = format!("nllb.cpp-{}", entry.version);
    let ggml_name = format!("ggml-{}", ggml.version);
    let source = work.join(&source_name);
    let variants = [("cpu", "OFF"), ("vulkan", "ON")];
    // Only the verified downloads are reused. CMake caches can retain GGML options.
    clear_build_dir(&source)?;
    for (variant, _) in variants {
        clear_build_dir(&work.join(variant))?;
    }
    let archive = fetch(entry.url.as_deref().context("nllb.cpp source URL")?, &format!("{source_name}.tar.gz"), &entry.sha256, &work)?;
    unpack(&archive, &source_name, &source)?;
    let archive = fetch(&ggml.url, &format!("{ggml_name}.tar.gz"), &ggml.sha256, &work)?;
    unpack(&archive, &ggml_name, &source.join("ggml"))?;

    for (variant, vulkan) in variants {
        let build = work.join(variant);
        cmake(Command::new("cmake").args(["-G", "Ninja", "-S"]).arg(&source).arg("-B").arg(&build)
              .args(["-DCMAKE_BUILD_TYPE=Release", "-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded", "-DBUILD_SHARED_LIBS=ON",
                     "-DGGML_NATIVE=OFF", "-DGGML_OPENMP=OFF", "-DNLLB_BUILD_TESTS=OFF"])
              .arg(format!("-DNLLB_VULKAN={vulkan}")))?;
        let mut command = Command::new("cmake");
        command.arg("--build").arg(&build).args(["--target", "nllb-server"]);
        if variant == "cpu" { command.arg("nllb-quantize"); }
        cmake(&mut command)?;
    }

    // Keep the previously staged binaries available until both builds and notices have completed.
    let third_party = native_dir().join("third_party");
    let pending = third_party.join(".cache/nllb-cpp.staging");
    clear_build_dir(&pending)?;
    fs::create_dir_all(pending.join("cpu"))?;
    let licenses = pending.join("licenses");
    fs::create_dir_all(&licenses)?;
    fs::copy(source.join("LICENSE"), licenses.join("LICENSE"))?;
    fs::copy(source.join("ggml/LICENSE"), licenses.join("ggml-LICENSE"))?;
    for notice in &entry.notices {
        let path = fetch(&notice.url, &notice.name, &notice.sha256, &work)?;
        fs::copy(path, licenses.join(&notice.name))?;
    }
    for file in &entry.files {
        let (variant, name) = file.strip_prefix("cpu/").map_or(("vulkan", file.as_str()), |name| ("cpu", name));
        let path = pending.join(file);
        let bytes = fs::copy(work.join(variant).join("bin").join(name), &path)?;
        println!("{file}, {bytes} bytes, SHA-256 {}", sha256_file(&path)?);
    }
    let dest = third_party.join("nllb-cpp");
    if dest.exists() { fs::remove_dir_all(&dest)?; }
    fs::rename(pending, dest)?;
    Ok(())
}
