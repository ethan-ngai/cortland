use super::{Failure, Result};
use serde::Deserialize;
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};
use zeroize::Zeroize;

const IO: Failure = Failure::new("session", "profile_create_failed");
const TOKENS: Failure = Failure::new("account_tokens", "native_tokens_unavailable");

fn directory(path: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path).map_err(|_| IO)?;
    if !path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(IO);
    }
    Ok(())
}

fn save(root: &Path, name: &str, value: &str) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(root).map_err(|_| IO)?;
    file.write_all(value.as_bytes()).map_err(|_| IO)?;
    file.as_file().sync_all().map_err(|_| IO)?;
    file.persist(root.join(name)).map_err(|_| IO)?;
    Ok(())
}

pub fn initialize(root: &Path, allow_new: bool) -> Result<String> {
    directory(root)?;
    directory(&root.join("mpl_db"))?;
    let path = root.join("device-id");
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() && meta.len() <= 64 => {
            let mut id = String::new();
            fs::File::open(path)
                .map_err(|_| IO)?
                .take(65)
                .read_to_string(&mut id)
                .map_err(|_| IO)?;
            let id = id.trim();
            if id.len() == 16
                && !id.starts_with('0')
                && id
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return Ok(id.to_owned());
            }
            Err(Failure::new("session", "invalid_device_id"))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && allow_new => {
            let mut random = [0; 8];
            getrandom::fill(&mut random).map_err(|_| IO)?;
            if random[0] < 16 {
                random[0] |= 16;
            }
            let id = format!("{:016x}", u64::from_be_bytes(random));
            save(root, "device-id", &id)?;
            Ok(id)
        }
        _ => Err(Failure::new("session", "existing_private_context_required")),
    }
}

#[derive(Deserialize)]
struct Account {
    storefront_id: String,
    dev_token: String,
    music_token: String,
}

impl Drop for Account {
    fn drop(&mut self) {
        self.dev_token.zeroize();
        self.music_token.zeroize();
    }
}

pub fn save_account(root: &Path, bytes: &[u8]) -> Result<()> {
    let account: Account = serde_json::from_slice(bytes).map_err(|_| TOKENS)?;
    let files = [
        ("STOREFRONT_ID", &account.storefront_id),
        ("DEVELOPER_TOKEN", &account.dev_token),
        ("MUSIC_TOKEN", &account.music_token),
    ];
    if files
        .iter()
        .any(|(_, s)| s.is_empty() || s.len() > 65536 || s.bytes().any(|b| b.is_ascii_control()))
    {
        return Err(TOKENS);
    }
    for (name, value) in files {
        save(root, name, value).map_err(|_| TOKENS)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_never_replaces_a_missing_or_invalid_identity() {
        let dir = tempfile::tempdir().unwrap();
        assert!(initialize(dir.path(), false).is_err());
        let id = initialize(dir.path(), true).unwrap();
        assert_eq!(id, initialize(dir.path(), false).unwrap());
        fs::write(dir.path().join("device-id"), b"invalid").unwrap();
        assert!(initialize(dir.path(), false).is_err());
        assert_eq!(fs::read(dir.path().join("device-id")).unwrap(), b"invalid");
    }

    #[test]
    fn rejects_incomplete_account_before_writing_any_field() {
        let dir = tempfile::tempdir().unwrap();
        let account = br#"{"dev_token":"first","music_token":"second","storefront_id":"123"}"#;
        save_account(dir.path(), account).unwrap();
        let incomplete = br#"{"dev_token":"changed","music_token":"","storefront_id":"456"}"#;
        assert!(save_account(dir.path(), incomplete).is_err());
        assert_eq!(
            fs::read(dir.path().join("DEVELOPER_TOKEN")).unwrap(),
            b"first"
        );
        assert_eq!(fs::read(dir.path().join("STOREFRONT_ID")).unwrap(), b"123");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(dir.path().join("MUSIC_TOKEN"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o077,
                0
            );
        }
    }
}
