use base64::{
    Engine as _,
    engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD},
};
use cortland_core::{CoreError, CoreResult, TokenProvider};
use serde::Deserialize;
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::RwLock,
    time::{SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

// Operate on the opened file so a link swapped in during sign-in cannot
// redirect a checkpoint copy or permission change to an unrelated file.
pub(super) fn open_profile_file(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if metadata.nlink() != 1 {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    Ok(file)
}

const TOKEN_LIMIT: u64 = 64 * 1024;
const TOKEN_EXPIRY_SKEW_SECS: u64 = 60;

fn sign_in() -> CoreError {
    CoreError::AuthRequired("Sign in to the Apple Music subscriber profile".into())
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: u64,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}

impl FileStamp {
    fn from_metadata(metadata: &fs::Metadata) -> CoreResult<Self> {
        if !metadata.is_file() || metadata.len() > TOKEN_LIMIT {
            return Err(sign_in());
        }
        #[cfg(unix)]
        let identity = {
            use std::os::unix::fs::MetadataExt;
            if metadata.nlink() != 1 {
                return Err(sign_in());
            }
            (
                metadata.dev(),
                metadata.ino(),
                metadata.ctime(),
                metadata.ctime_nsec(),
            )
        };
        Ok(Self {
            modified: metadata.modified().ok(),
            len: metadata.len(),
            #[cfg(unix)]
            identity,
        })
    }
}

struct CachedToken {
    stamp: FileStamp,
    value: Zeroizing<String>,
}

/// Reads the native subscriber profile on demand with in-memory mtime caching
/// so reauthentication takes effect without hitting disk on every request.
pub struct ProfileTokens {
    directory: PathBuf,
    developer: RwLock<Option<CachedToken>>,
    music: RwLock<Option<CachedToken>>,
}

impl ProfileTokens {
    pub fn load(path: &Path) -> CoreResult<Self> {
        let tokens = Self {
            directory: path.to_path_buf(),
            developer: RwLock::new(None),
            music: RwLock::new(None),
        };
        tokens.developer_or_web_token()?;
        tokens.media_user_token()?;
        Ok(tokens)
    }

    /// Returns true if the cached/stored developer JWT has an `exp` claim that
    /// has already elapsed (or will within 60 seconds).
    pub fn is_developer_token_expired(&self) -> bool {
        let Ok(token) = self.developer_or_web_token() else {
            return true;
        };
        jwt_is_expired(&token, SystemTime::now())
    }

    fn read_cached(&self, name: &str, slot: &RwLock<Option<CachedToken>>) -> CoreResult<String> {
        let path = self.directory.join(name);
        let metadata = fs::symlink_metadata(&path).map_err(|_| sign_in())?;
        let stamp = FileStamp::from_metadata(&metadata)?;
        if let Ok(guard) = slot.read()
            && let Some(cached) = guard.as_ref()
            && cached.stamp == stamp
        {
            return Ok(cached.value.as_str().to_owned());
        }

        let mut value = Zeroizing::new(String::new());
        let file = open_profile_file(&path).map_err(|_| sign_in())?;
        // A renewal can replace the profile between the cache lookup and open.
        // Only cache bytes under the stamp of the handle they were read from.
        let stamp = FileStamp::from_metadata(&file.metadata().map_err(|_| sign_in())?)?;
        file.take(TOKEN_LIMIT + 1)
            .read_to_string(&mut value)
            .map_err(|_| sign_in())?;
        let token = value.trim();
        if value.len() as u64 > TOKEN_LIMIT
            || token.is_empty()
            || !token.bytes().all(|byte| byte.is_ascii_graphic())
        {
            return Err(sign_in());
        }
        let owned = token.to_owned();
        if let Ok(mut guard) = slot.write() {
            *guard = Some(CachedToken {
                stamp,
                value: Zeroizing::new(owned.clone()),
            });
        }
        Ok(owned)
    }
}

impl TokenProvider for ProfileTokens {
    fn developer_or_web_token(&self) -> CoreResult<String> {
        self.read_cached("DEVELOPER_TOKEN", &self.developer)
    }

    fn media_user_token(&self) -> CoreResult<Option<String>> {
        self.read_cached("MUSIC_TOKEN", &self.music).map(Some)
    }
}

#[derive(Deserialize)]
struct JwtClaims {
    exp: Option<u64>,
}

fn jwt_is_expired(token: &str, now: SystemTime) -> bool {
    let mut parts = token.split('.');
    let Some(_header) = parts.next() else {
        return false;
    };
    let Some(payload) = parts.next() else {
        return false;
    };
    if parts.next().is_none() || parts.next().is_some() {
        return false;
    }
    let Ok(bytes) = URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| URL_SAFE.decode(payload))
    else {
        return false;
    };
    let Ok(claims) = serde_json::from_slice::<JwtClaims>(&bytes) else {
        return false;
    };
    let Some(exp) = claims.exp else {
        return false;
    };
    let now_secs = now
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    now_secs.saturating_add(TOKEN_EXPIRY_SKEW_SECS) >= exp
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn detects_expired_jwt_and_allows_non_jwt_tokens() {
        // {"exp":1000} -> eyJleHAiOjEwMDB9
        let expired = "eyJhbGciOiJFUzI1NiJ9.eyJleHAiOjEwMDB9.sig";
        assert!(jwt_is_expired(
            expired,
            UNIX_EPOCH + Duration::from_secs(1000)
        ));
        assert!(jwt_is_expired(
            expired,
            UNIX_EPOCH + Duration::from_secs(950)
        ));
        assert!(!jwt_is_expired(
            expired,
            UNIX_EPOCH + Duration::from_secs(900)
        ));
        assert!(!jwt_is_expired(
            "opaque-non-jwt-token",
            UNIX_EPOCH + Duration::from_secs(9999)
        ));
    }

    #[test]
    fn caches_profile_tokens_and_reloads_when_files_change() {
        let dir = std::env::temp_dir().join(format!(
            "cortland-profile-tokens-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("DEVELOPER_TOKEN"), "dev-token-1\n").unwrap();
        fs::write(dir.join("MUSIC_TOKEN"), "music-token-1\n").unwrap();

        let tokens = ProfileTokens::load(&dir).unwrap();
        assert_eq!(tokens.developer_or_web_token().unwrap(), "dev-token-1");
        assert_eq!(
            tokens.media_user_token().unwrap().as_deref(),
            Some("music-token-1")
        );

        fs::write(dir.join("DEVELOPER_TOKEN"), "dev-token-22\n").unwrap();
        assert_eq!(tokens.developer_or_web_token().unwrap(), "dev-token-22");
        #[cfg(unix)]
        {
            let path = dir.join("MUSIC_TOKEN");
            let modified = fs::metadata(&path).unwrap().modified().unwrap();
            let replacement = dir.join("replacement");
            fs::write(&replacement, "music-token-2\n").unwrap();
            fs::File::open(&replacement)
                .unwrap()
                .set_modified(modified)
                .unwrap();
            fs::rename(&replacement, &path).unwrap();
            assert_eq!(
                tokens.media_user_token().unwrap().as_deref(),
                Some("music-token-2")
            );

            let alias = dir.join("alias");
            fs::hard_link(&path, &alias).unwrap();
            assert!(tokens.media_user_token().is_err());
            fs::remove_file(alias).unwrap();
            assert_eq!(
                tokens.media_user_token().unwrap().as_deref(),
                Some("music-token-2")
            );
            fs::remove_file(&path).unwrap();
            assert!(tokens.media_user_token().is_err());
            std::os::unix::fs::symlink(dir.join("DEVELOPER_TOKEN"), path).unwrap();
            assert!(tokens.media_user_token().is_err());
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
