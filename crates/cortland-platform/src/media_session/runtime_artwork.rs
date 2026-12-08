use std::{
    fs::{self, DirBuilder, File, OpenOptions, Permissions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

const ARTWORK_PREFIX: &str = "artwork-";
const OWNER_FILE: &str = "owner";

pub(super) struct RuntimeArtwork {
    path: PathBuf,
    _directory: tempfile::TempDir,
    _owner: File,
}

impl RuntimeArtwork {
    pub(super) fn new(runtime: &Path, uid: u32, bytes: &[u8]) -> io::Result<Self> {
        if !runtime.is_absolute() || !private_directory(runtime, uid)? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "XDG_RUNTIME_DIR must be an absolute, user-owned private directory",
            ));
        }
        let root = runtime.join("cortland-now-playing");
        match DirBuilder::new().mode(0o700).create(&root) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        if !private_directory(&root, uid)? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Cortland artwork runtime directory must be private",
            ));
        }

        let root_lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(root.join("lock"))?;

        // A scavenger must not see a directory before its owner takes the lock.
        root_lock.lock()?;
        remove_abandoned_artwork(&root, uid)?;
        let directory = tempfile::Builder::new()
            .prefix(ARTWORK_PREFIX)
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in(root)?;
        let owner = create_private_file(&directory.path().join(OWNER_FILE))?;
        owner.lock()?;
        drop(root_lock);

        let path = directory.path().join("artwork");
        create_private_file(&path)?.write_all(bytes)?;
        Ok(Self {
            path,
            _directory: directory,
            _owner: owner,
        })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

fn private_directory(path: &Path, uid: u32) -> io::Result<bool> {
    let metadata = fs::symlink_metadata(path)?;
    Ok(metadata.is_dir() && metadata.uid() == uid && metadata.mode() & 0o777 == 0o700)
}

fn create_private_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

fn remove_abandoned_artwork(root: &Path, uid: u32) -> io::Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if !entry
            .file_name()
            .as_encoded_bytes()
            .starts_with(ARTWORK_PREFIX.as_bytes())
        {
            continue;
        }
        let path = entry.path();
        if !private_directory(&path, uid).unwrap_or(false) {
            continue;
        }
        let owner = match OpenOptions::new().write(true).open(path.join(OWNER_FILE)) {
            Ok(owner) if owner.try_lock().is_ok() => Some(owner),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            _ => continue,
        };
        // Keep the acquired owner lock until its abandoned directory is gone.
        let _ = fs::remove_dir_all(path);
        drop(owner);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime() -> (tempfile::TempDir, u32) {
        let directory = tempfile::Builder::new()
            .permissions(Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let uid = directory.path().metadata().unwrap().uid();
        (directory, uid)
    }

    #[test]
    fn artwork_is_private_and_live_owners_survive_scavenging() {
        let (runtime, uid) = runtime();
        let first = RuntimeArtwork::new(runtime.path(), uid, b"first").unwrap();
        let stale = RuntimeArtwork::new(runtime.path(), uid, b"stale").unwrap();
        let stale_path = stale.path.clone();
        let RuntimeArtwork {
            _directory, _owner, ..
        } = stale;
        let _ = _directory.keep();
        drop(_owner);

        let second = RuntimeArtwork::new(runtime.path(), uid, b"second").unwrap();
        assert_eq!(fs::read(first.path()).unwrap(), b"first");
        assert_eq!(fs::read(second.path()).unwrap(), b"second");
        assert_eq!(second.path().metadata().unwrap().mode() & 0o777, 0o600);
        assert!(!stale_path.exists());

        let first_path = first.path.clone();
        drop(first);
        assert!(!first_path.exists());
    }

    #[test]
    fn artwork_requires_the_runtime_owner_and_private_permissions() {
        let (runtime, uid) = runtime();
        assert!(RuntimeArtwork::new(runtime.path(), uid.wrapping_add(1), b"private").is_err());
        fs::set_permissions(runtime.path(), Permissions::from_mode(0o755)).unwrap();
        assert!(RuntimeArtwork::new(runtime.path(), uid, b"private").is_err());
    }
}
