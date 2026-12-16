//! Read the Trunk output once. No HTTP path is ever passed to the filesystem.
use hyper::body::Bytes;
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
        Ok(Self(files))
    }

    pub fn get(&self, path: &str) -> Option<(&'static str, Bytes)> {
        self.0.get(path).cloned()
    }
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
