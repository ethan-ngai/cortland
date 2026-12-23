use crate::{
    AppleCatalog,
    catalog::{API, map_http_error},
    wire::{Page, Resource},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use cortland_core::{CoreError, CoreResult, StationStart, Track};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{collections::HashMap, sync::Arc};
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

#[derive(Deserialize)]
struct StationResponse {
    data: Vec<Station>,
}

#[derive(Deserialize)]
struct Station {
    id: String,
    attributes: StationAttributes,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StationAttributes {
    media_kind: Option<String>,
    #[serde(default)]
    is_live: bool,
    play_params: HashMap<String, serde_json::Value>,
}

#[derive(Deserialize)]
struct StationPlayback {
    results: StationAssets,
}

#[derive(Deserialize)]
struct StationAssets {
    assets: Vec<StationAsset>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StationAsset {
    url: String,
    fair_play_key_certificate_url: Option<String>,
    key_server_url: Option<String>,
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
    stream: Url,
    has_video: bool,
    keys: Option<PlaybackKeys>,
    catalog: Arc<AppleCatalog>,
}

struct PlaybackKeys {
    id: String,
    certificate: Vec<u8>,
    license_server: Url,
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
        Ok(AppleMusicVideo {
            stream,
            has_video: true,
            keys: Some(self.playback_keys(id, certificate_url, license_server)?),
            catalog: self.clone(),
        })
    }

    pub fn open_station(self: &Arc<Self>, id: &str) -> CoreResult<AppleMusicVideo> {
        let subscriber = self.station_subscriber()?;
        let attributes = self.station_attributes(id, &subscriber)?;
        if attributes.uses_tracks() {
            return Err(CoreError::Unavailable("Continuous station stream"));
        }
        let has_video = attributes.media_kind.as_deref() == Some("video");
        let asset = self.station_asset(&attributes, &subscriber)?;
        // Apple supplies partner broadcast URLs as well as its own HLS URLs.
        let mut stream = video_url(Some(asset.url), |host| host.contains('.'))?;
        let needs_live_playlist =
            !has_video && attributes.is_live && apple_radio_host(stream.host_str().unwrap());
        let key_urls = match (asset.fair_play_key_certificate_url, asset.key_server_url) {
            (None, None) => None,
            (certificate, license) => {
                let certificate = video_url(certificate, |host| host.ends_with(".mzstatic.com"))?;
                let license = video_url(license, |host| {
                    matches!(
                        host,
                        "play.itunes.apple.com" | "play.music.apple.com" | "linear.tv.apple.com"
                    )
                })?;
                Some((certificate, license))
            }
        };
        let (rendition, keys) = std::thread::scope(|scope| {
            let keys_worker = key_urls.map(|(certificate, license)| {
                scope.spawn(|| self.playback_keys(id, certificate, license))
            });
            let rendition = if needs_live_playlist {
                let playlist = self
                    .agent
                    .get(stream.as_str())
                    .call()
                    .map_err(map_http_error)?
                    .into_body()
                    .into_with_config()
                    .limit(MAX_RESPONSE)
                    .read_to_string()
                    .map_err(|_| CoreError::Network("Could not read the radio playlist".into()))?;
                Ok::<_, CoreError>(live_audio_rendition(&stream, &playlist))
            } else {
                Ok(None)
            };
            let keys = keys_worker
                .map(|worker| {
                    worker
                        .join()
                        .unwrap_or_else(|_| Err(CoreError::Network("Key worker failed".into())))
                })
                .transpose()?;
            Ok::<_, CoreError>((rendition?, keys))
        })?;
        if let Some(rendition) = rendition {
            stream = rendition;
        }
        Ok(AppleMusicVideo {
            stream,
            has_video,
            keys,
            catalog: self.clone(),
        })
    }

    fn station_asset(
        &self,
        attributes: &StationAttributes,
        subscriber: &str,
    ) -> CoreResult<StationAsset> {
        let mut endpoint = Url::parse(&format!("{API}/v1/play/assets")).unwrap();
        {
            let mut query = endpoint.query_pairs_mut();
            for (name, value) in &attributes.play_params {
                match value {
                    serde_json::Value::String(value) => query.append_pair(name, value),
                    serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {
                        query.append_pair(name, &value.to_string())
                    }
                    _ => continue,
                };
            }
            query.append_pair("keyFormat", "web");
        }
        let response: StationPlayback = playback_json(
            self.playback_request(self.agent.get(endpoint.as_str()), subscriber)?
                .call(),
        )?;
        response
            .results
            .assets
            .into_iter()
            .next()
            .ok_or(CoreError::Unavailable(
                "Stream for this Apple Music station",
            ))
    }

    pub(crate) fn resolve_station(&self, id: &str) -> CoreResult<StationStart> {
        // TuneIn distributes the six public Apple Music broadcasts.
        let public_id = match id {
            "ra.978194965" => Some("s345732"),
            "ra.1498155548" => Some("s345724"),
            "ra.1498157166" => Some("s345725"),
            "ra.1740613859" => Some("s345726"),
            "ra.1740613864" => Some("s345727"),
            "ra.1740614260" => Some("s345733"),
            _ => None,
        };
        if let Some(public_id) = public_id {
            return self.public_station(public_id).map(StationStart::Broadcast);
        }
        let subscriber = self.station_subscriber()?;
        let attributes = self.station_attributes(id, &subscriber)?;
        if attributes.uses_tracks() {
            return self
                .load_station_tracks(id, &subscriber)
                .map(StationStart::Tracks);
        }
        if attributes.media_kind.as_deref() == Some("audio") {
            let asset = self.station_asset(&attributes, &subscriber)?;
            if asset.key_server_url.is_none() && asset.fair_play_key_certificate_url.is_none() {
                let stream = video_url(Some(asset.url), |host| host.contains('.'))?;
                return Ok(StationStart::Broadcast(stream.into()));
            }
        }
        Ok(StationStart::ProtectedStream)
    }

    fn public_station(&self, id: &str) -> CoreResult<String> {
        #[derive(Deserialize)]
        struct Directory {
            body: Vec<Entry>,
        }

        #[derive(Deserialize)]
        struct Entry {
            url: Option<String>,
        }

        let mut url = Url::parse("https://opml.radiotime.com/Tune.ashx").unwrap();
        url.query_pairs_mut().extend_pairs([
            ("id", id),
            ("render", "json"),
            ("formats", "mp3,aac,hls"),
        ]);
        let response: Directory = playback_json(self.agent.get(url.as_str()).call())?;
        response
            .body
            .into_iter()
            .find_map(|entry| video_url(entry.url, apple_radio_host).ok())
            .map(Into::into)
            .ok_or(CoreError::Unavailable("Public Apple Music broadcast"))
    }

    pub(crate) fn next_station_tracks(&self, id: &str) -> CoreResult<Vec<Track>> {
        self.load_station_tracks(id, &self.station_subscriber()?)
    }

    fn station_subscriber(&self) -> CoreResult<String> {
        self.tokens.media_user_token()?.ok_or_else(|| {
            CoreError::AuthRequired("Connect Apple Music to play this station.".into())
        })
    }

    fn station_attributes(&self, id: &str, subscriber: &str) -> CoreResult<StationAttributes> {
        let mut catalog = self.catalog_url(&["stations", id])?;
        let station: StationResponse = match self.request(&catalog, Some(subscriber)) {
            Err(CoreError::NotFound(_)) => {
                // Apple publishes partner stations in its web catalog.
                catalog
                    .set_host(Some(crate::catalog::WEB_API_HOST))
                    .unwrap();
                playback_json(
                    self.playback_request(self.agent.get(catalog.as_str()), subscriber)?
                        .header("Music-User-Token", subscriber)
                        .call(),
                )?
            }
            result => result?,
        };
        station
            .data
            .into_iter()
            .find(|station| station.id == id)
            .map(|station| station.attributes)
            .ok_or(CoreError::Unavailable("Apple Music station"))
    }

    fn load_station_tracks(&self, id: &str, subscriber: &str) -> CoreResult<Vec<Track>> {
        let mut endpoint = Url::parse(API).unwrap();
        endpoint
            .path_segments_mut()
            .unwrap()
            .extend(["v1", "me", "stations", "next-tracks", id]);
        endpoint.query_pairs_mut().append_pair("limit", "6");
        let response: Page = playback_json(
            self.playback_request(self.agent.post(endpoint.as_str()), subscriber)?
                .header("Music-User-Token", subscriber)
                .send_empty(),
        )?;
        let tracks: Vec<_> = response
            .resolve_resources()
            .data
            .iter()
            .filter_map(Resource::playable_track)
            .collect();
        if tracks.is_empty() {
            return Err(CoreError::Unavailable("Playable station tracks"));
        }
        Ok(tracks)
    }

    fn playback_keys(
        &self,
        id: &str,
        certificate_url: Url,
        license_server: Url,
    ) -> CoreResult<PlaybackKeys> {
        let certificate = self.responses.get_or_fetch(
            certificate_url.as_str(),
            None,
            std::time::Duration::from_secs(3600),
            || {
                self.agent
                    .get(certificate_url.as_str())
                    .call()
                    .map_err(map_http_error)?
                    .into_body()
                    .into_with_config()
                    .limit(MAX_RESPONSE)
                    .read_to_vec()
                    .map_err(|_| CoreError::Network("Could not read the video certificate".into()))
            },
        )?;
        if certificate.is_empty() {
            return Err(CoreError::Unavailable("Apple Music video certificate"));
        }
        Ok(PlaybackKeys {
            id: id.to_owned(),
            certificate: certificate.as_ref().clone(),
            license_server,
        })
    }

    fn playback_request<State>(
        &self,
        request: ureq::RequestBuilder<State>,
        subscriber: &str,
    ) -> CoreResult<ureq::RequestBuilder<State>> {
        let developer = self.tokens.developer_or_web_token()?;
        Ok(request
            .header("Authorization", format!("Bearer {developer}"))
            .header("X-Apple-Music-User-Token", subscriber)
            .header("Origin", "https://music.apple.com")
            .header("Accept", "application/json"))
    }

    fn video_post<T: DeserializeOwned>(&self, url: &str, body: &impl Serialize) -> CoreResult<T> {
        let subscriber = self.tokens.media_user_token()?.ok_or_else(|| {
            CoreError::AuthRequired("Connect an Apple Music subscription to start playback.".into())
        })?;
        playback_json(
            self.playback_request(self.agent.post(url), &subscriber)?
                .send_json(body),
        )
    }
}

impl StationAttributes {
    fn uses_tracks(&self) -> bool {
        self.play_params
            .get("format")
            .and_then(serde_json::Value::as_str)
            == Some("tracks")
    }
}

fn playback_json<T: DeserializeOwned>(
    response: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> CoreResult<T> {
    response
        .map_err(map_http_error)?
        .into_body()
        .into_with_config()
        .limit(MAX_RESPONSE)
        .read_json()
        .map_err(|_| CoreError::Network("Invalid Apple Music playback response".into()))
}

impl AppleMusicVideo {
    pub fn stream_url(&self) -> &str {
        self.stream.as_str()
    }

    pub fn has_video(&self) -> bool {
        self.has_video
    }

    pub fn certificate(&self) -> Option<&[u8]> {
        self.keys.as_ref().map(|keys| keys.certificate.as_slice())
    }

    pub fn license(&self, uri: &str, challenge: &[u8], renewal: bool) -> CoreResult<Vec<u8>> {
        let keys = self
            .keys
            .as_ref()
            .ok_or(CoreError::Unavailable("Apple Music license"))?;
        let allowed = uri.starts_with("skd://itunes.apple.com/")
            || (keys.license_server.host_str() == Some("linear.tv.apple.com")
                && Url::parse(uri)
                    .is_ok_and(|url| url.scheme() == "skd" && url.host_str() == Some("linear")));
        if !allowed || challenge.is_empty() {
            return Err(CoreError::Unavailable("Apple Music video license request"));
        }
        let response: LicenseResponse = self.catalog.video_post(
            keys.license_server.as_str(),
            &LicenseRequest {
                challenge: STANDARD.encode(challenge),
                uri,
                key_system: "com.apple.fps",
                adam_id: &keys.id,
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
        || !url.domain().is_some_and(allowed)
    {
        return Err(CoreError::Unavailable("Apple Music video asset"));
    }
    Ok(url)
}

fn apple_radio_host(host: &str) -> bool {
    matches!(
        host,
        "itsliveradio.apple.com"
            | "itsliveradiobackup.apple.com"
            | "liveradio.music.apple.com"
            | "liveradiobackup.music.apple.com"
    )
}

fn live_audio_rendition(master: &Url, playlist: &str) -> Option<Url> {
    // Apple's live audio master can reference audio groups it does not define.
    // AVFoundation can play the AAC-LC media playlist directly.
    playlist
        .lines()
        .zip(playlist.lines().skip(1))
        .find_map(|(tag, path)| {
            if !tag.starts_with("#EXT-X-STREAM-INF:") || !tag.contains("CODECS=\"mp4a.40.2\"") {
                return None;
            }
            let path = path.trim();
            if path.is_empty() || path.starts_with('#') {
                return None;
            }
            video_url(Some(master.join(path).ok()?.into()), apple_radio_host).ok()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_audio_selects_a_playable_aac_variant_on_the_broadcast_cdn() {
        let master = Url::parse("https://itsliveradio.apple.com/radio/master.m3u8").unwrap();
        let playlist = concat!(
            "#EXTM3U\n",
            "#EXT-X-STREAM-INF:CODECS=\"mp4a.40.5\"\nhe-aac.m3u8\n",
            "#EXT-X-STREAM-INF:CODECS=\"mp4a.40.2\"\nhttps://example.com/lc.m3u8\n",
            "#EXT-X-STREAM-INF:CODECS=\"mp4a.40.2\",AUDIO=\"missing\"\nlc.m3u8\n"
        );
        assert_eq!(
            live_audio_rendition(&master, playlist).unwrap().as_str(),
            "https://itsliveradio.apple.com/radio/lc.m3u8"
        );
    }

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
