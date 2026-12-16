//! Read the Trunk output once. No HTTP path is ever passed to the filesystem.
use base64::{Engine, engine::general_purpose::STANDARD};
use hyper::body::Bytes;
use sha2::{Digest, Sha384};
use std::{collections::HashMap, fs, io::Read, path::Path};

#[derive(Default)]
pub(super) struct Assets(HashMap<String, (&'static str, Bytes)>);

impl Assets {
    pub fn load(directory: &Path) -> Result<Self, &'static str> {
        const INVALID: &str = "Expected a fresh Cortland Trunk build directory";
        let mut files = HashMap::new();
        let mut kinds = Vec::new();
        for entry in fs::read_dir(directory).map_err(|_| INVALID)? {
            let entry = entry.map_err(|_| INVALID)?;
            let name = entry.file_name();
            let Some((route, mime)) = name.to_str().and_then(asset) else {
                continue;
            };
            if !entry.file_type().is_ok_and(|ty| ty.is_file()) || kinds.contains(&mime) {
                return Err(INVALID);
            }
            let mut bytes = Vec::new();
            const LIMIT: u64 = 8 * 1024 * 1024;
            fs::File::open(entry.path())
                .map_err(|_| INVALID)?
                .take(LIMIT + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| INVALID)?;
            if bytes.is_empty() || bytes.len() as u64 > LIMIT {
                return Err(INVALID);
            }
            kinds.push(mime);
            files.insert(route, (mime, Bytes::from(bytes)));
        }
        if files.len() != 3 {
            return Err(INVALID);
        }
        let (_, index) = files.get("/").ok_or(INVALID)?;
        let html = std::str::from_utf8(index).map_err(|_| INVALID)?;
        for (route, (_, bytes)) in &files {
            if route != "/" && !references(html, route, bytes) {
                return Err(
                    "Browser assets disagree with index.html. Rebuild with Trunk and restart the host.",
                );
            }
        }
        Ok(Self(files))
    }

    pub fn get(&self, path: &str) -> Option<(&'static str, Bytes)> {
        self.0.get(path).cloned()
    }
}

// Trunk embeds the module and Wasm paths in the bootstrap script and
// normally also emits SHA-384 preload links. Check the in-memory snapshot
// before launching a browser. A partially replaced dist can mix two builds.
fn references(html: &str, route: &str, bytes: &[u8]) -> bool {
    let quoted =
        |text: &str| text.contains(&format!("'{route}'")) || text.contains(&format!("\"{route}\""));
    if !html.split("<script").skip(1).any(|tag| {
        tag.split_once("</script>")
            .is_some_and(|(script, _)| quoted(script))
    }) {
        return false;
    }
    html.split("<link")
        .skip(1)
        .filter_map(|tag| tag.split_once('>').map(|(attrs, _)| attrs))
        .filter(|attrs| quoted(attrs))
        .all(|attrs| {
            !attrs.contains("integrity=")
                || attrs.contains(&format!(
                    "sha384-{}",
                    STANDARD.encode(Sha384::digest(bytes))
                ))
        })
}

fn asset(name: &str) -> Option<(String, &'static str)> {
    if name == "index.html" {
        return Some(("/".into(), "text/html; charset=utf-8"));
    }
    let file = name.strip_prefix("cortland-web-auth-")?;
    let (hash, mime) = if let Some(hash) = file.strip_suffix("_bg.wasm") {
        (hash, "application/wasm")
    } else {
        (file.strip_suffix(".js")?, "text/javascript")
    };
    (!hash.is_empty() && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| (format!("/{name}"), mime))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_rejects_mixed_builds_and_changed_payloads() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let js = "cortland-web-auth-1234.js";
        let wasm = "cortland-web-auth-abcd_bg.wasm";
        let digest = STANDARD.encode(Sha384::digest(b"module"));
        let html = format!(
            r#"<script type="module">import init from '/{js}'; init("/{wasm}")</script>
            <link rel="preload" href="/{wasm}" integrity="sha384-{digest}">"#
        );
        fs::write(root.join("index.html"), &html).unwrap();
        fs::write(root.join(js), "loader").unwrap();
        fs::write(root.join(wasm), "module").unwrap();
        let original = Assets::load(root).unwrap();
        fs::write(root.join(wasm), "changed").unwrap();
        assert!(Assets::load(root).is_err());
        assert_eq!(original.get(&format!("/{wasm}")).unwrap().1, "module");
        fs::write(root.join(wasm), "module").unwrap();
        fs::write(root.join("index.html"), html.replace("1234", "abcd")).unwrap();
        assert!(Assets::load(root).is_err());
    }

    #[test]
    fn only_the_generated_loader_page_and_wasm_are_public() {
        for name in [
            "music-token",
            ".env",
            "key.p8",
            "other.js",
            "cortland-web-auth-../a.js",
            "cortland-web-auth-private.js",
        ] {
            assert!(asset(name).is_none());
        }
        for name in [
            "index.html",
            "cortland-web-auth-1234.js",
            "cortland-web-auth-1234_bg.wasm",
        ] {
            assert!(asset(name).is_some());
        }
    }
}
