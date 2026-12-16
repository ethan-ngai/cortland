//! Runtime pins from InkCitrus/apple-music-native-core v0.2.0
//! (runtimefiles/locks, see LICENSE). No account files are read here.
use cortland_core::{CoreError, CoreResult};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Read, Write},
    path::{Component, Path, PathBuf},
    time::Duration,
};

const LIMIT: u64 = 80 << 20;
const ARM: &str = include_str!("arm64.json");
const X64: &str = include_str!("x64.json");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pins {
    libraries: Vec<Library>,
    #[serde(default)]
    sources: Vec<String>,
    source_commit: Option<String>,
    wrapper: Option<Wrapper>,
    #[serde(default)]
    linux_loaders: Vec<Loader>,
}
#[derive(Deserialize)]
struct Library {
    name: String,
    sha256: String,
}
#[derive(Deserialize)]
struct Loader {
    path: String,
    sha256: String,
    url: String,
}
#[derive(Deserialize)]
struct Wrapper {
    source: String,
    sha256: String,
}

fn failed() -> CoreError {
    CoreError::Unavailable("Verified Apple Music runtime")
}

/// Both desktop discovery and managed playback use the same host selection.
/// A macOS ARM bundle needs the separate wrapper loader, not the x64 SDK ABI.
pub fn helper_path(bundle: &Path) -> PathBuf {
    let x64 = cfg!(all(
        target_arch = "x86_64",
        any(target_os = "linux", windows)
    ));
    select_helper(bundle, x64, std::env::consts::EXE_SUFFIX)
}

fn select_helper(bundle: &Path, x64: bool, suffix: &str) -> PathBuf {
    if x64 {
        let rust = bundle.join(format!("cortland-native-helper{suffix}"));
        if rust.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return rust;
        }
    }
    bundle.join(format!("native-helper{suffix}"))
}

fn verified(bytes: &[u8], expected: &str) -> bool {
    format!("{:x}", Sha256::digest(bytes)) == expected
}

fn read_file(path: &Path) -> CoreResult<Vec<u8>> {
    let meta = fs::symlink_metadata(path).map_err(|_| failed())?;
    if !meta.is_file() || meta.len() > LIMIT {
        return Err(failed());
    }
    fs::read(path).map_err(|_| failed())
}

fn download(agent: &ureq::Agent, url: &str) -> CoreResult<Vec<u8>> {
    agent
        .get(url)
        .call()
        .map_err(|_| failed())?
        .body_mut()
        .with_config()
        .limit(LIMIT)
        .read_to_vec()
        .map_err(|_| failed())
}

fn unpack(bytes: Vec<u8>) -> CoreResult<Vec<u8>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| failed())?;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|_| failed())?;
        if file.name().rsplit('/').next() == Some("main") && file.size() <= 4 << 20 {
            let mut binary = Vec::new();
            file.by_ref()
                .take((4 << 20) + 1)
                .read_to_end(&mut binary)
                .map_err(|_| failed())?;
            return Ok(binary);
        }
    }
    Err(failed())
}

fn install_file(
    root: &Path,
    name: &str,
    hash: &str,
    fetch: impl FnOnce() -> CoreResult<Vec<u8>>,
) -> CoreResult<()> {
    if name.is_empty()
        || name.contains('\\')
        || Path::new(name)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(failed());
    }
    let target = root.join(name);
    let parent = target.parent().ok_or_else(failed)?;
    let mut dir = root.to_owned();
    for part in parent
        .strip_prefix(root)
        .map_err(|_| failed())?
        .components()
    {
        dir.push(part);
        if !dir.try_exists().map_err(|_| failed())? {
            fs::create_dir(&dir).map_err(|_| failed())?;
        }
        if !fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
            return Err(failed());
        }
    }
    if read_file(&target).is_ok_and(|b| verified(&b, hash)) {
        return Ok(());
    }
    let bytes = fetch()?;
    if !verified(&bytes, hash) {
        return Err(failed());
    }
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|_| failed())?;
    temp.write_all(&bytes).map_err(|_| failed())?;
    temp.persist(target).map_err(|_| failed())?;
    Ok(())
}

/// Install the pinned SDK into a dedicated runtime directory. The platform
/// host executable is supplied separately in the trusted native bundle.
pub fn install(bundle: &Path, root: &Path) -> CoreResult<()> {
    let arm = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => true,
        ("linux" | "windows", "x86_64") => false,
        _ => return Err(failed()),
    };
    if !helper_path(bundle).is_file() {
        return Err(failed());
    }
    let pins: Pins = serde_json::from_str(if arm { ARM } else { X64 }).map_err(|_| failed())?;
    fs::create_dir_all(root).map_err(|_| failed())?;
    if !fs::symlink_metadata(root).is_ok_and(|m| m.is_dir()) {
        return Err(failed());
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(5)
        .timeout_global(Some(Duration::from_secs(90)))
        .build()
        .into();
    let mut sources = pins.sources;
    if let Some(rev) = pins.source_commit {
        sources.push(format!("https://raw.githubusercontent.com/WorldObservationLog/wrapper/{rev}/rootfs/system/lib64"));
    }
    let base = if arm { "" } else { "rootfs/system/lib64/" };
    for library in pins.libraries {
        let name = library.name;
        install_file(root, &format!("{base}{name}"), &library.sha256, || {
            sources
                .iter()
                .find_map(|source| {
                    download(&agent, &format!("{source}/{name}"))
                        .ok()
                        .filter(|b| verified(b, &library.sha256))
                })
                .ok_or_else(failed)
        })?;
    }
    if let Some(wrapper) = pins.wrapper {
        return install_file(root, "wrapper-main", &wrapper.sha256, || {
            unpack(download(&agent, &wrapper.source)?)
        });
    }
    if cfg!(target_os = "linux") {
        for loader in pins.linux_loaders {
            install_file(root, &loader.path, &loader.sha256, || {
                download(&agent, &loader.url)
            })?;
        }
    }
    let manifest: BTreeMap<String, String> =
        serde_json::from_slice(&read_file(&bundle.join("manifest.json"))?).map_err(|_| failed())?;
    let helper = helper_path(bundle);
    let helper_name = helper
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(failed)?;
    if !verified(
        &read_file(&helper)?,
        manifest.get(helper_name).ok_or_else(failed)?,
    ) {
        return Err(failed());
    }
    for (name, hash) in manifest {
        if name != helper_name && !matches!(name.as_str(), "native-helper" | "native-helper.exe") {
            install_file(root, &name, &hash, || read_file(&bundle.join(&name)))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn x64_prefers_the_rust_host_and_arm_keeps_its_loader() {
        let dir = tempfile::tempdir().unwrap();
        for suffix in ["", ".exe"] {
            let legacy = dir.path().join(format!("native-helper{suffix}"));
            let rust = dir.path().join(format!("cortland-native-helper{suffix}"));
            fs::write(&legacy, b"platform").unwrap();
            assert_eq!(select_helper(dir.path(), true, suffix), legacy);
            fs::write(&rust, b"rust").unwrap();
            assert_eq!(select_helper(dir.path(), true, suffix), rust);
            assert_eq!(select_helper(dir.path(), false, suffix), legacy);
        }
    }
    #[test]
    fn pins_and_atomic_install() {
        for raw in [ARM, X64] {
            let pins: Pins = serde_json::from_str(raw).unwrap();
            assert!(!pins.libraries.is_empty());
            assert!(pins.libraries.iter().all(|l| l.sha256.len() == 64));
        }
        let root = tempfile::tempdir().unwrap();
        let hash = format!("{:x}", Sha256::digest(b"verified"));
        let install =
            |name: &str| install_file(root.path(), name, &hash, || Ok(b"verified".to_vec()));
        for bad in ["../escape", "/escape", "sub/../../escape", "a\\b"] {
            assert!(install(bad).is_err());
        }
        install("sub/lib").unwrap();
        install_file(root.path(), "sub/lib", &hash, || {
            panic!("already installed")
        })
        .unwrap();
        assert!(install_file(root.path(), "sub/lib", &"0".repeat(64), || Ok(vec![1])).is_err());
        assert_eq!(fs::read(root.path().join("sub/lib")).unwrap(), b"verified");
    }
}
