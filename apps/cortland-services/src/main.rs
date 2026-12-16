//! Read-only Apple Music JSON-lines service. No sound device or runtime process.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use cortland_apple::{AppleCatalog, MusicSession};
use cortland_core::{
    Artist, CatalogProvider, CollectionKind, CoreError, CoreResult, LibraryItem, LibrarySection,
};
use cortland_native::{cloud::CloudLibrary, daap::CloudCursor, protocol::read_request};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Write},
    sync::Arc,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    id: u64,
    method: String,
    #[serde(default = "empty")]
    params: Value,
}

fn empty() -> Value {
    json!({})
}

#[derive(Deserialize)]
#[serde(
    tag = "method",
    content = "params",
    rename_all = "camelCase",
    deny_unknown_fields
)]
enum Query {
    Hello {},
    Library {
        section: LibrarySection,
        cursor: Option<String>,
    },
    Search {
        query: String,
    },
    SearchLibrary {
        query: String,
    },
    Album {
        id: String,
    },
    Artist {
        id: String,
    },
    Playlist {
        id: String,
    },
    PersonalPlaylist {
        id: String,
    },
    PlaylistFolder {
        id: Option<String>,
    },
    PinnedPlaylists {},
    StationTracks {
        id: String,
    },
    RecordingAlbum {
        isrc: String,
    },
    CloudPlaylists {
        cursor: Option<CloudCursor>,
    },
    CloudSongs {
        playlist: Option<u32>,
        cursor: Option<CloudCursor>,
    },
    CloudAttachment {
        #[serde(rename = "cloudId")]
        cloud_id: std::num::NonZeroU64,
    },
    CloudLyrics {
        id: String,
    },
    CloudArtwork {
        id: String,
    },
    LibraryUpload {
        id: String,
    },
    CloudMetadata {
        id: String,
    },
    Lyrics {
        id: String,
    },
}

fn artist(a: &Artist) -> Value {
    json!({"id":a.id,"name":a.name,"genre":a.genre,"origin":a.origin,"bio":a.bio})
}

fn search_results(results: cortland_core::CatalogResults) -> Value {
    let artists = results.artists.iter().map(artist).collect::<Vec<_>>();
    json!({"artists":artists,"collections":results.collections,"tracks":results.tracks})
}

struct Services {
    catalog: AppleCatalog,
    cloud: Arc<CloudLibrary>,
    local_metadata: bool,
}

impl Services {
    #[cfg(not(feature = "isolated-session"))]
    fn open(profile: &std::path::Path, music: Option<std::path::PathBuf>) -> CoreResult<Self> {
        let tokens = Arc::new(cortland_native::ProfileTokens::load(profile)?);
        let cloud = Arc::new(CloudLibrary::new(tokens.clone()));
        cloud.attach_profile_sync(profile)?;
        Ok(Self::new(AppleCatalog::new(tokens, None), cloud, music))
    }

    fn authorized(session: MusicSession) -> Self {
        let cloud = Arc::new(CloudLibrary::new(session.tokens()));
        Self::new(session.catalog(), cloud, None)
    }

    fn new(
        catalog: AppleCatalog,
        cloud: Arc<CloudLibrary>,
        music: Option<std::path::PathBuf>,
    ) -> Self {
        let local_metadata = music.is_some();
        let catalog = catalog
            .with_lyrics_locale(cortland_platform::preferred_locale())
            .with_upload_source(cortland_native::upload_reader(music, Some(cloud.clone())));
        Self {
            catalog,
            cloud,
            local_metadata,
        }
    }

    fn execute(&self, query: Query) -> CoreResult<Value> {
        let catalog = &self.catalog;
        Ok(match query {
            Query::Hello {} => {
                json!({"version":1,"capabilities":{
                    "localMetadata":self.local_metadata,
                    "storeReader":self.cloud.store_reader_source()
                },"methods":["hello","library","search","searchLibrary","album","artist","playlist","personalPlaylist","playlistFolder","pinnedPlaylists","stationTracks","recordingAlbum","libraryUpload","cloudMetadata","cloudArtwork","cloudPlaylists","cloudSongs","cloudAttachment","cloudLyrics","lyrics"]})
            }
            Query::Library { section, cursor } => {
                let page = catalog.fetch_library_page(section, cursor.as_deref())?;
                let items = page
                    .items
                    .into_iter()
                    .map(|item| match item {
                        LibraryItem::Song(track) => json!({"song":track}),
                        LibraryItem::Artist {
                            artist: a,
                            favorite,
                        } => json!({"artist":artist(&a),"favorite":favorite}),
                        LibraryItem::Collection(c) => json!({"collection":c}),
                    })
                    .collect::<Vec<_>>();
                json!({"items":items,"next":page.next})
            }
            Query::Search { query } => search_results(catalog.search(&query)?),
            Query::SearchLibrary { query } => search_results(catalog.search_library(&query)?),
            Query::Album { id } => json!(catalog.fetch_collection(&id)?),
            Query::Artist { id } => {
                let page = catalog.fetch_artist(&id)?;
                json!({"artist":artist(&page.artist),"collections":page.collections,"tracks":page.tracks,"topSongsComplete":page.top_songs_complete})
            }
            Query::Playlist { id } => {
                json!(catalog.fetch_collection_of_kind(&id, CollectionKind::Playlist)?)
            }
            Query::PersonalPlaylist { id } => json!(catalog.fetch_personal_playlist(&id)?),
            Query::PlaylistFolder { id } => {
                let page = catalog.playlist_folder(id.as_deref())?;
                let folders = page
                    .folders
                    .iter()
                    .map(|f| json!({"id":f.id,"title":f.title}))
                    .collect::<Vec<_>>();
                json!({"folders":folders, "title":page.folder_title, "playlists":page.playlists, "favoriteSongsId":page.favorite_songs_id})
            }
            Query::PinnedPlaylists {} => json!(catalog.pinned_playlists()?),
            Query::StationTracks { id } => json!(catalog.station_tracks(&id)?),
            Query::RecordingAlbum { isrc } => json!(catalog.recording_album(&isrc)?),
            Query::CloudPlaylists { cursor } => json!(self.cloud.playlists(cursor)?),
            Query::CloudSongs { playlist, cursor } => json!(self.cloud.songs(playlist, cursor)?),
            Query::CloudAttachment { cloud_id } => {
                json!(self.cloud.attachment_lyrics(cloud_id.get())?)
            }
            Query::CloudLyrics { id } => json!(self.cloud.require_cloud_lyrics(&id)?),
            Query::CloudArtwork { id } => self
                .cloud
                .artwork(&id, catalog)?
                .map_or(Value::Null, |bytes| {
                    Value::String(STANDARD.encode(bytes.as_slice()))
                }),
            Query::LibraryUpload { id } => json!(catalog.library_upload(&id)?),
            Query::CloudMetadata { id } => json!(self.cloud.recording(&id)?),
            Query::Lyrics { id } => json!(catalog.fetch_lyrics(&id)?),
        })
    }
}

// Headless callers can persist responses. Apply the same artwork policy as
// desktop session checkpoints, including nested albums and playlist tracks.
fn filter_artwork(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(filter_artwork),
        Value::Object(fields) => {
            if let Some(art) = fields.get_mut("artwork_url")
                && let Some(location) = art.as_str()
                && !AppleCatalog::can_persist_artwork(location)
            {
                *art = Value::Null;
            }
            fields.values_mut().for_each(filter_artwork);
        }
        _ => {}
    }
}

fn error_code(error: CoreError) -> &'static str {
    match error {
        CoreError::AuthRequired(_) => "authRequired",
        CoreError::NotFound(_) => "notFound",
        CoreError::LibraryChanged => "libraryChanged",
        CoreError::Network(_) => "network",
        CoreError::RequestRejected(_) => "rejected",
        CoreError::RegionUnavailable => "regionUnavailable",
        CoreError::ExplicitRestricted => "explicitRestricted",
        _ => "unavailable",
    }
}

fn serve(
    mut input: impl BufRead,
    mut output: impl Write,
    execute: impl Fn(Query) -> CoreResult<Value>,
) -> io::Result<()> {
    let mut line = Vec::new();
    while let Some(oversized) = read_request(&mut input, &mut line)? {
        let request = (!oversized && line.trim_ascii_start().starts_with(b"{"))
            .then(|| serde_json::from_slice::<Request>(&line).ok())
            .flatten();
        let id = request.as_ref().map(|r| r.id);
        let query = request.filter(|r| r.params.is_object()).and_then(|r| {
            serde_json::from_value(json!({"method":r.method,"params":r.params})).ok()
        });
        let response = match query
            .ok_or("invalid")
            .and_then(|q| execute(q).map_err(error_code))
        {
            Ok(mut result) => {
                filter_artwork(&mut result);
                json!({"id":id,"ok":true,"result":result})
            }
            Err(code) => json!({"id":id,"ok":false,"error":{"code":code}}),
        };
        serde_json::to_writer(&mut output, &response)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let services = match args.as_slice() {
        [flag] if flag == "--token-session" => {
            MusicSession::from_environment().map(Services::authorized)
        }
        [flag, _] if flag == "--token-session" => {
            return Err(io::Error::other("Unexpected token session argument"));
        }
        #[cfg(feature = "isolated-session")]
        _ => {
            return Err(io::Error::other("This build accepts only --token-session"));
        }
        #[cfg(not(feature = "isolated-session"))]
        [profile] => Services::open(profile.as_ref(), None),
        #[cfg(not(feature = "isolated-session"))]
        [profile, music] => Services::open(profile.as_ref(), Some(music.into())),
        #[cfg(not(feature = "isolated-session"))]
        _ => {
            return Err(io::Error::other(
                "Usage: cortland-services --token-session | <profile-dir> [music-dir]",
            ));
        }
    }
    .map_err(|e| io::Error::other(error_code(e)))?;
    serve(io::stdin().lock(), io::stdout().lock(), |q| {
        services.execute(q)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_service_contract_without_store_authorization() {
        let tokens = Arc::new(cortland_apple::StaticTokenProvider::new(
            String::new(),
            None,
        ));
        let services = Services::new(
            AppleCatalog::new(tokens.clone(), None),
            Arc::new(CloudLibrary::new(tokens)),
            None,
        );
        let requests = br#"{"id":1,"method":"hello"}
{"id":2,"method":"cloudLyrics","params":{"id":"i.example"}}
{"id":3,"method":"cloudAttachment","params":{"cloudId":0}}
{"id":4,"method":"cloudAttachment","params":{"cloudId":42}}
{"id":5,"method":"cloudPlaylists"}"#;
        let mut output = Vec::new();
        serve(requests.as_slice(), &mut output, |query| {
            services.execute(query)
        })
        .unwrap();
        let replies: Vec<Value> = output
            .lines()
            .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
            .collect();
        assert_eq!(
            replies,
            [
                json!({"id":1,"ok":true,"result":{"version":1,
                    "capabilities":{"localMetadata":false,"storeReader":null},"methods":[
                    "hello","library","search","searchLibrary","album","artist","playlist",
                    "personalPlaylist","playlistFolder","pinnedPlaylists","stationTracks",
                    "recordingAlbum","libraryUpload","cloudMetadata","cloudArtwork","cloudPlaylists",
                    "cloudSongs","cloudAttachment","cloudLyrics","lyrics"
                ]}}),
                json!({"id":2,"ok":false,"error":{"code":"authRequired"}}),
                json!({"id":3,"ok":false,"error":{"code":"invalid"}}),
                json!({"id":4,"ok":false,"error":{"code":"authRequired"}}),
                json!({"id":5,"ok":false,"error":{"code":"authRequired"}}),
            ]
        );
    }

    #[test]
    fn discovery_reports_sources_even_before_the_profile_exists() {
        let tokens = Arc::new(cortland_apple::StaticTokenProvider::new(
            String::new(),
            None,
        ));
        let cloud = Arc::new(CloudLibrary::new(tokens.clone()));
        cloud
            .attach_profile_sync(std::path::Path::new("missing-profile"))
            .unwrap();
        let service = Services::new(AppleCatalog::new(tokens, None), cloud, Some("music".into()));
        let reply = service.execute(Query::Hello {}).unwrap();
        assert_eq!(
            reply["capabilities"],
            json!({"localMetadata":true,"storeReader":"profile"})
        );
    }

    #[test]
    fn cloud_only_lyrics_distinguishes_missing_authorization_from_missing_text() {
        let input = br#"{"id":1,"method":"cloudLyrics","params":{"id":"i.test"}}
{"id":2,"method":"cloudLyrics","params":{"id":"i.empty"}}"#;
        let mut output = Vec::new();
        serve(input.as_slice(), &mut output, |query| match query {
            Query::CloudLyrics { id } if id == "i.test" => {
                Err(CoreError::AuthRequired("private reason".into()))
            }
            Query::CloudLyrics { id } if id == "i.empty" => Ok(Value::Null),
            _ => panic!("unexpected fallback"),
        })
        .unwrap();
        let replies: Vec<Value> = serde_json::Deserializer::from_slice(&output)
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            replies,
            [
                json!({"id":1,"ok":false,"error":{"code":"authRequired"}}),
                json!({"id":2,"ok":true,"result":null})
            ]
        );
    }

    #[test]
    fn rejects_unexpected_fields_and_recovers_after_oversized_input() {
        let mut input = vec![b'a'; cortland_native::protocol::MAX_REQUEST_BYTES + 1];
        input.extend_from_slice(
            br#"
{"id":1,"method":"lyrics","params":{"id":"45","token":"private"}}
{"id":2,"method":"hello","params":[]}
{"id":3,"method":"library","params":{"section":"recently_added"}}"#,
        );
        let mut output = Vec::new();
        serve(input.as_slice(), &mut output, |query| {
            assert!(matches!(
                query,
                Query::Library {
                    section: LibrarySection::RecentlyAdded,
                    cursor: None
                }
            ));
            Ok(json!(true))
        })
        .unwrap();
        let replies: Vec<Value> = serde_json::Deserializer::from_slice(&output)
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert_eq!(replies.len(), 4);
        assert!(
            replies[..3]
                .iter()
                .all(|reply| reply["error"]["code"] == "invalid")
        );
        assert_eq!(replies[3], json!({"id":3,"ok":true,"result":true}));
    }

    #[test]
    fn signed_covers_do_not_escape_nested_results() {
        let mut value = json!({"tracks":[{"artwork_url":"https://example.com/cover?token=private","title":"song"}]});
        filter_artwork(&mut value);
        assert_eq!(
            value,
            json!({"tracks":[{"artwork_url":null,"title":"song"}]})
        );
    }

    #[test]
    fn provider_failures_are_redacted() {
        let mut output = Vec::new();
        serve(&br#"{"id":7,"method":"hello"}"#[..], &mut output, |_| {
            Err(CoreError::Network("secret".into()))
        })
        .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&output).unwrap(),
            json!({"id":7,"ok":false,"error":{"code":"network"}})
        );
    }
}
