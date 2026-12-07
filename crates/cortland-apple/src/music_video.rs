use crate::{AppleCatalog, catalog::map_http_error};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use cortland_core::{CoreError, CoreResult};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::sync::Arc;
use url::Url;

const PLAYBACK_URL: &str = "https://play.music.apple.com/WebObjects/MZPlay.woa/wa/webPlayback";
const MAX_RESPONSE: u64 = 256 * 1024;

#[derive(Deserialize)]
struct PlaybackResponse {
    #[serde(rename = "songList", default)]
    items: Vec<PlaybackItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct PlaybackItem {
    hls_playlist_url: Option<String>,
    hls_key_cert_url: Option<String>,
    hls_key_server_url: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PlaybackRequest<'a> {
    salable_adam_id: &'a str,
}

#[derive(Serialize)]
struct LicenseRequest<'a> {
    challenge: String,
    uri: &'a str,
    #[serde(rename = "key-system")]
    key_system: &'static str,
    #[serde(rename = "adamId")]
    adam_id: &'a str,
    #[serde(rename = "isLibrary")]
    is_library: bool,
    #[serde(rename = "user-initiated")]
    user_initiated: bool,
}

#[derive(Deserialize)]
struct LicenseResponse {
    license: Option<String>,
}

pub struct AppleMusicVideo {
    id: String,
    stream: Url,
    certificate: Vec<u8>,
    license_server: Url,
    catalog: Arc<AppleCatalog>,
}

impl AppleCatalog {
    pub fn open_music_video(self: &Arc<Self>, id: &str) -> CoreResult<AppleMusicVideo> {
        if id.is_empty() || id.len() > 20 || !id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(CoreError::Unavailable("Apple Music catalog video"));
        }
        let response: PlaybackResponse = self.video_post(
            PLAYBACK_URL,
            &PlaybackRequest {
                salable_adam_id: id,
            },
        )?;
        let item = response
            .items
            .into_iter()
            .next()
            .ok_or(CoreError::Unavailable("Full Apple Music video"))?;
        let stream = video_url(item.hls_playlist_url, |host| {
            host.ends_with(".itunes.apple.com") || host == "play.music.apple.com"
        })?;
        let certificate_url = video_url(item.hls_key_cert_url, |host| {
            host.ends_with(".mzstatic.com")
        })?;
        let license_server = video_url(item.hls_key_server_url, |host| {
            matches!(host, "play.itunes.apple.com" | "play.music.apple.com")
        })?;
        // Only the playback and license endpoints receive the subscriber credentials.
        let certificate = self
            .agent
            .get(certificate_url.as_str())
            .call()
            .map_err(map_http_error)?
            .into_body()
            .into_with_config()
            .limit(MAX_RESPONSE)
            .read_to_vec()
            .map_err(|_| CoreError::Network("Could not read the video certificate".into()))?;
        if certificate.is_empty() {
            return Err(CoreError::Unavailable("Apple Music video certificate"));
        }
        Ok(AppleMusicVideo {
            id: id.to_owned(),
            stream,
            certificate,
            license_server,
            catalog: self.clone(),
        })
    }

    fn video_post<T: DeserializeOwned>(&self, url: &str, body: &impl Serialize) -> CoreResult<T> {
        let developer = self.tokens.developer_or_web_token()?;
        let subscriber = self.tokens.media_user_token()?.ok_or_else(|| {
            CoreError::AuthRequired("Connect an Apple Music subscription to play videos.".into())
        })?;
        self.agent
            .post(url)
            .header("Authorization", format!("Bearer {developer}"))
            .header("X-Apple-Music-User-Token", subscriber)
            .header("Origin", "https://music.apple.com")
            .header("Accept", "application/json")
            .send_json(body)
            .map_err(map_http_error)?
            .into_body()
            .into_with_config()
            .limit(MAX_RESPONSE)
            .read_json()
            .map_err(|_| CoreError::Network("Invalid Apple Music video playback response".into()))
    }
}

impl AppleMusicVideo {
    pub fn stream_url(&self) -> &str {
        self.stream.as_str()
    }

    pub fn certificate(&self) -> &[u8] {
        &self.certificate
    }

    pub fn license(&self, uri: &str, challenge: &[u8], renewal: bool) -> CoreResult<Vec<u8>> {
        if !uri.starts_with("skd://itunes.apple.com/") || challenge.is_empty() {
            return Err(CoreError::Unavailable("Apple Music video license request"));
        }
        let response: LicenseResponse = self.catalog.video_post(
            self.license_server.as_str(),
            &LicenseRequest {
                challenge: STANDARD.encode(challenge),
                uri,
                key_system: "com.apple.fps",
                adam_id: &self.id,
                is_library: false,
                user_initiated: !renewal,
            },
        )?;
        response
            .license
            .and_then(|license| STANDARD.decode(license).ok())
            .filter(|license| !license.is_empty())
            .ok_or(CoreError::Unavailable("Apple Music video license"))
    }
}

fn video_url(value: Option<String>, allowed: impl FnOnce(&str) -> bool) -> CoreResult<Url> {
    let url = value
        .and_then(|value| Url::parse(&value).ok())
        .ok_or(CoreError::Unavailable("Apple Music video asset"))?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port_or_known_default() != Some(443)
        || !url.host_str().is_some_and(allowed)
    {
        return Err(CoreError::Unavailable("Apple Music video asset"));
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_response_keeps_separate_stream_certificate_and_license_urls() {
        let response: PlaybackResponse = serde_json::from_value(serde_json::json!({
            "songList": [{
                "hls-playlist-url": "https://play.itunes.apple.com/example.m3u8",
                "hls-key-cert-url": "https://s.mzstatic.com/example.cer",
                "hls-key-server-url": "https://play.itunes.apple.com/license"
            }]
        }))
        .unwrap();
        let item = response.items.into_iter().next().unwrap();
        let license_host = |host: &str| host == "play.itunes.apple.com";
        assert!(video_url(item.hls_key_server_url, license_host).is_ok());
        assert!(video_url(item.hls_key_cert_url, license_host).is_err());
        assert!(item.hls_playlist_url.is_some());
        for url in [
            "https://play.itunes.apple.com.example.com/license",
            "http://play.itunes.apple.com/license",
            "https://name@play.itunes.apple.com/license",
            "https://play.itunes.apple.com:8443/license",
        ] {
            assert!(video_url(Some(url.into()), license_host).is_err());
        }
    }
}
