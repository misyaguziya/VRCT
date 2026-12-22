use super::{fetch, native_dir, sha256_file, Entry};
use anyhow::{ensure, Context, Result};
use flate2::read::GzDecoder;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;

pub(super) const SOURCE_REVISIONS_FILE: &str = ".source-revisions";

pub(super) fn source_revisions(entry: &Entry) -> String {
    let mut revisions = format!("{}\n", entry.version);
    if let Some(ggml) = &entry.ggml_source {
        revisions.push_str(&ggml.version);
        revisions.push('\n');
    }
    revisions
}

#[derive(Deserialize)]
pub(super) struct Source {
    version: String,
    url: String,
    sha256: String,
}

#[derive(Clone, Copy)]
pub(super) enum Engine {
    Nllb,
    Whisper,
}

impl Engine {
    pub(super) const ALL: [Self; 2] = [Self::Nllb, Self::Whisper];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Nllb => "nllb-cpp",
            Self::Whisper => "whisper-cpp",
        }
    }

    fn archive_prefix(self) -> &'static str {
        match self {
            Self::Nllb => "nllb.cpp",
            Self::Whisper => "whisper.cpp",
        }
    }
}

pub(super) fn entry(engine: Engine) -> Result<Entry> {
    let mut table: BTreeMap<String, Entry> = toml::from_str(&fs::read_to_string(native_dir().join("third_party.toml"))?)?;
    table.remove(engine.name()).with_context(|| format!("{} in third_party.toml", engine.name()))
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
        Err(e) => Err(e).with_context(|| format!("clear build directory {}", path.display())),
    }
}

fn build_variant(engine: Engine, source: &Path, build: &Path, variant: &str) -> Result<()> {
    let mut configure = Command::new("cmake");
    // whisper.cpp declares a CMake minimum older than CMP0091. Enable the
    // policy before project() so MSVC uses the requested static runtime.
    configure.args(["-G", "Ninja", "-S"]).arg(source).arg("-B").arg(build)
        .args(["-DCMAKE_BUILD_TYPE=Release", "-DCMAKE_POLICY_DEFAULT_CMP0091=NEW",
               "-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded",
               "-DBUILD_SHARED_LIBS=ON", "-DGGML_NATIVE=OFF", "-DGGML_OPENMP=OFF"]);
    if variant == "vulkan" {
        // The default ExternalProject shader generator path exceeds MSVC's path
        // limit in long checkouts. Set its base without changing the pinned source.
        fs::create_dir_all(build)?;
        let project_setup = build.join("external-projects.cmake");
        fs::write(&project_setup, concat!(
            "define_property(DIRECTORY PROPERTY EP_BASE INHERITED)\n",
            "set_property(DIRECTORY PROPERTY EP_BASE \"${CMAKE_BINARY_DIR}/ep\")\n",
        ))?;
        configure.arg(format!("-DCMAKE_PROJECT_INCLUDE={}", project_setup.display()));
    }
    let targets: &[&str] = match engine {
        Engine::Nllb => {
            let vulkan = if variant == "cpu" { "OFF" } else { "ON" };
            configure.arg("-DNLLB_BUILD_TESTS=OFF").arg(format!("-DNLLB_VULKAN={vulkan}"));
            if variant == "cpu" { &["nllb-server", "nllb-quantize"] } else { &["nllb-server"] }
        }
        Engine::Whisper => {
            // The CPU variants and Vulkan are separate plugins in the same build.
            // The server and CPU backends can load even when the Vulkan loader is missing.
            configure.args(["-DWHISPER_BUILD_IS_DEV=OFF", "-DWHISPER_BUILD_TESTS=OFF",
                            "-DWHISPER_SDL2=OFF", "-DGGML_BACKEND_DL=ON",
                            "-DGGML_CPU_ALL_VARIANTS=ON", "-DGGML_VULKAN=ON"]);
            &["whisper-server"]
        }
    };
    cmake(&mut configure)?;
    cmake(Command::new("cmake").arg("--build").arg(build).arg("--target").args(targets))
}

fn copy_notices(engine: Engine, entry: &Entry, source: &Path, work: &Path, licenses: &Path) -> Result<()> {
    fs::create_dir_all(licenses)?;
    fs::copy(source.join("LICENSE"), licenses.join("LICENSE"))?;
    if entry.ggml_source.is_some() {
        fs::copy(source.join("ggml/LICENSE"), licenses.join("ggml-LICENSE"))?;
    }
    if matches!(engine, Engine::Whisper) {
        for (file, name) in [("miniaudio.h", "miniaudio-LICENSE"), ("stb_vorbis.c", "stb_vorbis-LICENSE")] {
            let contents = fs::read_to_string(source.join("examples").join(file))?;
            let license = contents.trim_end().rsplit_once("\n/*")
                .and_then(|(_, text)| text.strip_suffix("*/"))
                .filter(|text| text.contains("This software is available"))
                .with_context(|| format!("missing license comment in {file}"))?;
            fs::write(licenses.join(name), format!("{}\n", license.trim()))?;
        }
    }
    for notice in &entry.notices {
        let path = fetch(&notice.url, &notice.name, &notice.sha256, work)?;
        fs::copy(path, licenses.join(&notice.name))?;
    }
    Ok(())
}

pub(super) fn build(engine: Engine, work: &Path) -> Result<()> {
    let entry = entry(engine)?;
    if matches!(engine, Engine::Nllb) {
        anyhow::ensure!(entry.ggml_source.is_some(), "missing NLLB ggml source pin");
    }
    let work = std::path::absolute(work)?;
    fs::create_dir_all(&work)?;
    let source_name = format!("{}-{}", engine.archive_prefix(), entry.version);
    let source = work.join(&source_name);
    let variants: &[&str] = match engine {
        Engine::Nllb => &["cpu", "vulkan"],
        Engine::Whisper => &["vulkan"],
    };
    // Only the verified downloads are reused. CMake caches can retain GGML options.
    clear_build_dir(&source)?;
    for variant in variants {
        clear_build_dir(&work.join(variant))?;
    }
    let archive = fetch(entry.url.as_deref().context("source URL")?, &format!("{source_name}.tar.gz"), &entry.sha256, &work)?;
    unpack(&archive, &source_name, &source)?;
    if let Some(ggml) = &entry.ggml_source {
        let ggml_name = format!("ggml-{}", ggml.version);
        let archive = fetch(&ggml.url, &format!("{ggml_name}.tar.gz"), &ggml.sha256, &work)?;
        unpack(&archive, &ggml_name, &source.join("ggml"))?;
    }
    for variant in variants {
        build_variant(engine, &source, &work.join(variant), variant)?;
    }

    // Keep the previously staged binaries available until both builds and notices have completed.
    let third_party = native_dir().join("third_party");
    let pending = third_party.join(".cache").join(format!("{}.staging", engine.name()));
    clear_build_dir(&pending)?;
    copy_notices(engine, &entry, &source, &work, &pending.join("licenses"))?;
    for file in &entry.files {
        let (variant, name) = file.strip_prefix("cpu/").map_or(("vulkan", file.as_str()), |name| ("cpu", name));
        let path = pending.join(file);
        fs::create_dir_all(path.parent().unwrap())?;
        let bytes = fs::copy(work.join(variant).join("bin").join(name), &path)?;
        println!("{file}, {bytes} bytes, SHA-256 {}", sha256_file(&path)?);
    }
    fs::write(pending.join(SOURCE_REVISIONS_FILE), source_revisions(&entry))?;
    let dest = third_party.join(engine.name());
    if dest.exists() { fs::remove_dir_all(&dest)?; }
    fs::rename(pending, dest)?;
    Ok(())
}
