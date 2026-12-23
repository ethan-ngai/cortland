mod upload;
use crate::artwork_motion::Motion;
use cortland_core::{
    AlbumDetails, Artist, ArtistCredit, ArtistRelatedArtist, ArtistReleaseSummary, ArtistTopSong,
    ArtworkPalette, AudioQuality, Collection, CollectionKind, DiscoveryLink, LibraryPlayback,
    PlaylistFolder, PlaylistPage, SearchResultId, Track,
};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};
pub(crate) use upload::exact_library_song;
pub use upload::{LibraryUpload, LibraryUploads};
use url::Url;

#[derive(Deserialize, Default)]
#[serde(default)]
pub(crate) struct Page {
    pub data: Vec<Resource>,
    pub next: Option<String>,
    /// Endpoints disagree on this object's fields, so keep it untyped.
    pub meta: serde_json::Value,
    pub resources: HashMap<String, HashMap<String, Resource>>,
}

impl Page {
    /// Rows across every page, when the endpoint reports it.
    pub fn total(&self) -> Option<u64> {
        self.meta.get("total")?.as_u64()
    }

    pub fn resolve_resources(mut self) -> Self {
        let mut resources = std::mem::take(&mut self.resources);
        if resources.is_empty() {
            return self;
        }
        for item in &mut self.data {
            if let Some(resource) = resources
                .get_mut(&item.kind)
                .and_then(|group| group.remove(&item.id))
            {
                *item = resource;
            }
        }
        self
    }
}

#[derive(Deserialize)]
pub(crate) struct Response<T> {
    pub results: T,
}

#[derive(Deserialize)]
pub(crate) struct Chart {
    pub chart: String,
    pub name: String,
    pub data: Vec<Resource>,
}

#[derive(Deserialize)]
pub(crate) struct Resource {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub attributes: Attributes,
    #[serde(default)]
    pub relationships: HashMap<String, Page>,
    #[serde(default)]
    pub views: HashMap<String, Page>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Attributes {
    pub(crate) name: String,
    pub(crate) artist_name: String,
    artist_url: Option<String>,
    curator_name: String,
    pub(crate) url: String,
    pub(crate) playlist_type: String,
    pub(crate) editorial_video: Option<EditorialVideo>,
    pub(crate) kind: String,
    pub(crate) title: Option<LocalizedText>,
    pub(crate) reason: Option<LocalizedText>,
    pub(crate) in_favorites: Option<bool>,
    pub(crate) can_edit: Option<bool>,
    is_public: Option<bool>,
    tags: Option<Vec<String>>,
    album_name: String,
    isrc: Option<String>,
    is_compilation: bool,
    is_single: bool,
    is_complete: Option<bool>,
    is_mastered_for_itunes: bool,
    record_label: Option<String>,
    copyright: Option<String>,
    upc: Option<String>,
    duration_in_millis: u64,
    disc_number: Option<u32>,
    track_number: u32,
    track_count: u32,
    content_rating: String,
    genre_names: Vec<String>,
    release_date: Option<String>,
    date_added: Option<String>,
    artwork: Option<Artwork>,
    editorial_notes: Option<Notes>,
    description: Option<Notes>,
    artist_bio: Option<String>,
    composer_name: Option<String>,
    has_lyrics: Option<bool>,
    audio_variants: Vec<String>,
    play_params: Option<LibraryPlayback>,
}

#[derive(Deserialize)]
pub(crate) struct LocalizedText {
    #[serde(rename = "stringForDisplay", alias = "string", default)]
    pub(crate) string: String,
    #[serde(rename = "contentIds", default)]
    pub(crate) content_ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Artwork {
    url: String,
    bg_color: Option<String>,
    text_color1: Option<String>,
    text_color2: Option<String>,
}

#[derive(Deserialize, Default)]
struct Notes {
    standard: Option<String>,
    short: Option<String>,
    tagline: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EditorialVideo {
    motion_tall_video3x4: Option<Motion>,
    motion_detail_tall: Option<Motion>,
}

impl EditorialVideo {
    pub(crate) fn portrait(&self) -> Option<&Motion> {
        self.motion_tall_video3x4
            .as_ref()
            .or(self.motion_detail_tall.as_ref())
    }
}

fn nonempty_text(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

impl Resource {
    pub fn named_playlist_folder(&self) -> PlaylistFolder {
        PlaylistFolder {
            id: self.id.clone(),
            title: self.attributes.name.clone(),
        }
    }

    pub fn playlist_page(resources: Vec<Self>) -> PlaylistPage {
        let mut page = PlaylistPage::default();
        for item in resources {
            match item.kind.as_str() {
                "library-playlist-folders" => page.folders.push(item.named_playlist_folder()),
                "library-playlists" => {
                    // Apple tags the system playlist independently of its localized name.
                    if item
                        .attributes
                        .tags
                        .as_ref()
                        .is_some_and(|tags| tags.iter().any(|tag| tag == "favorited"))
                    {
                        page.favorite_songs_id = Some(item.id.clone());
                    }
                    page.playlists.push(item.collection(Vec::new()));
                }
                _ => {}
            }
        }
        page
    }

    pub fn search_id(&self) -> Option<SearchResultId> {
        Some(match self.kind.as_str() {
            "artists" => SearchResultId::Artist(self.id.clone()),
            "albums" => SearchResultId::Album(self.id.clone()),
            "playlists" => SearchResultId::Playlist(self.id.clone()),
            "songs" => SearchResultId::Song(self.id.clone()),
            _ => return None,
        })
    }

    pub fn take_catalog(&mut self) -> Option<Self> {
        let catalog = &mut self.relationships.get_mut("catalog")?.data;
        let index = catalog
            .iter()
            .position(|resource| !resource.attributes.name.is_empty())?;
        Some(catalog.swap_remove(index))
    }

    pub(crate) fn relationship_id(&self, key: &str) -> Option<String> {
        Some(self.relationships.get(key)?.data.first()?.id.clone())
    }

    pub(crate) fn catalog_id(&self) -> Option<String> {
        self.catalog_id_ref().map(str::to_owned)
    }

    fn catalog_id_ref(&self) -> Option<&str> {
        self.related("catalog")
            .next()
            .map(|resource| resource.id.as_str())
            .or_else(|| self.attributes.play_params.as_ref()?.catalog_id.as_deref())
    }

    pub fn related(&self, key: &str) -> impl Iterator<Item = &Self> {
        self.relationships
            .get(key)
            .into_iter()
            .flat_map(|page| &page.data)
    }

    pub fn preferred_album<'a>(albums: impl Iterator<Item = &'a Self>) -> Option<Collection> {
        albums
            .filter(|album| album.kind == "albums" && album.attributes.artwork.is_some())
            .min_by_key(|&album| album.album_rank())
            .map(|album| album.collection(Vec::new()))
    }

    pub fn album_listings(id: &str, resources: Vec<Self>) -> Vec<Collection> {
        let mut seen = HashSet::from([id]);
        resources
            .iter()
            .filter(|album| {
                album.kind == "albums"
                    && !album.id.is_empty()
                    && !album.attributes.name.trim().is_empty()
                    && seen.insert(&album.id)
            })
            .map(|album| album.collection(Vec::new()))
            .collect()
    }

    fn album_rank(&self) -> (bool, bool, bool, &str, &str) {
        let a = &self.attributes;
        let title = a.name.to_ascii_lowercase();
        let edition = title
            .split(['(', '['])
            .flat_map(|part| part.split(" - "))
            .skip(1)
            .any(|suffix| {
                [
                    "deluxe",
                    "expanded",
                    "anniversary",
                    "remaster",
                    "bonus",
                    "edition",
                ]
                .iter()
                .any(|label| suffix.contains(label))
            });
        (
            a.is_compilation,
            edition,
            a.is_single,
            a.release_date.as_deref().unwrap_or("9999"),
            &self.id,
        )
    }

    pub fn artist_credits(&self) -> impl Iterator<Item = ArtistCredit> + '_ {
        self.artist_relationship_credits()
            .filter(|artist| !artist.name.is_empty())
    }

    fn artist_relationship_credits(&self) -> impl Iterator<Item = ArtistCredit> + '_ {
        let artists = self
            .relationships
            .get("artists")
            .map_or(&[][..], |page| page.data.as_slice());
        artists.iter().filter_map(move |artist| {
            if artist.id.is_empty()
                || (artist.kind != "artists"
                    && !(artist.kind == "library-artists"
                        && (self.kind == "library-albums" || self.has_cloud_playback())))
            {
                return None;
            }
            let mut name = artist.attributes.name.trim();
            // A display credit can name several performers, so only use it for a lone relationship.
            if name.is_empty() && artists.len() == 1 {
                name = self.attributes.artist_name.trim();
            }
            Some(ArtistCredit {
                id: artist.id.clone(),
                name: name.to_owned(),
            })
        })
    }

    fn explicit_album_rating(&self) -> Option<bool> {
        match self.attributes.content_rating.as_str() {
            "explicit" => Some(true),
            "clean" => Some(false),
            _ if self.kind == "library-albums" => self
                .related("catalog")
                .find(|album| album.kind == "albums")?
                .explicit_album_rating(),
            _ => None,
        }
    }

    pub fn collection(&self, tracks: Vec<Track>) -> Collection {
        let a = &self.attributes;
        let playlist = matches!(self.kind.as_str(), "playlists" | "library-playlists");
        let mut collection = Collection {
            id: self.id.clone(),
            playlist_editable: a.can_edit.filter(|_| self.kind == "library-playlists"),
            playlist_public: a.is_public,
            playlist_share_url: self.playlist_share_url(),
            playlist_catalog_id: self.playlist_catalog_id(),
            kind: if playlist {
                CollectionKind::Playlist
            } else {
                CollectionKind::Album
            },
            explicit_rating: if playlist {
                None
            } else {
                self.explicit_album_rating()
            },
            title: a.name.clone(),
            subtitle: if playlist {
                a.curator_name.clone()
            } else {
                a.artist_name.clone()
            },
            artist_id: self.relationship_id("artists"),
            artist_credits: self.artist_credits().collect(),
            genre: a.genre_names.first().cloned(),
            release_year: a.release_year(),
            release_date: a.release_date.clone(),
            album_details: (self.kind == "albums"
                || (self.kind == "library-albums" && a.is_compilation))
                .then(|| Box::new(self.album_details())),
            editorial_notes: a
                .editorial_notes
                .as_ref()
                .or(a.description.as_ref())
                .and_then(Notes::text),
            artwork_url: a.artwork_url(480),
            palette: a.palette(),
            qualities: a.qualities(),
            tracks,
        };
        collection.sort_album_tracks();
        collection
    }

    pub fn collection_with_tracks(&self, songs: &[Resource]) -> Collection {
        let songs = songs.iter().filter(|song| song.kind == "songs");
        let tracks = songs
            .clone()
            .map(|song| {
                let mut track = song.track();
                if self.kind == "albums" {
                    track.album_id.get_or_insert_with(|| self.id.clone());
                }
                track
            })
            .collect();
        let mut collection = self.collection(tracks);
        if collection.kind == CollectionKind::Album {
            let mut seen: HashSet<_> = collection
                .artist_credits
                .iter()
                .map(|credit| credit.id.clone())
                .collect();
            collection.artist_credits.extend(
                songs
                    .flat_map(Resource::artist_credits)
                    .filter(|credit| seen.insert(credit.id.clone())),
            );
        }
        collection
    }

    pub fn related_artist(&self) -> ArtistRelatedArtist {
        ArtistRelatedArtist {
            id: self.id.clone(),
            name: self.attributes.name.clone(),
            artwork_url: self.attributes.artwork_url(640),
            web_url: self.apple_music_url(),
        }
    }

    pub fn apple_music_link(&self) -> Option<DiscoveryLink> {
        let attributes = &self.attributes;
        let url = self.apple_music_url()?;
        Some(DiscoveryLink {
            id: self.id.clone(),
            title: attributes.name.clone(),
            subtitle: if attributes.artist_name.is_empty() {
                attributes.editorial_summary()
            } else {
                Some(attributes.artist_name.clone())
            },
            artwork_url: if matches!(self.kind.as_str(), "music-videos" | "library-music-videos") {
                attributes.artwork_rendition(576, 324)
            } else {
                attributes.artwork_url(480)
            },
            url,
        })
    }

    pub(crate) fn music_video_link(&self) -> Option<DiscoveryLink> {
        if self.kind == "music-videos" {
            return self.apple_music_link();
        }
        let catalog = self
            .related("catalog")
            .find(|video| video.kind == "music-videos");
        let mut link = self
            .apple_music_link()
            .or_else(|| catalog?.apple_music_link())?;
        link.id = self.catalog_id()?;
        Some(link)
    }

    fn apple_music_url(&self) -> Option<String> {
        apple_music_url(&self.attributes.url).map(Into::into)
    }

    fn playlist_catalog_id(&self) -> Option<String> {
        if self.kind != "library-playlists" {
            return None;
        }
        self.related("catalog")
            .find(|item| item.kind == "playlists")
            .map(|item| item.id.clone())
            .or_else(|| {
                let params = self.attributes.play_params.as_ref()?;
                params
                    .global_id
                    .as_ref()
                    .or(params.catalog_id.as_ref())
                    .cloned()
            })
            .filter(|id| id.starts_with("pl."))
    }

    fn playlist_share_url(&self) -> Option<String> {
        match self.kind.as_str() {
            "playlists"
                if self.attributes.playlist_type != "personal-mix"
                    && !self.id.starts_with("pl.pm-") =>
            {
                self.apple_music_url()
            }
            "library-playlists" if self.attributes.is_public == Some(true) => {
                self.apple_music_url().or_else(|| {
                    self.related("catalog")
                        .find(|item| item.kind == "playlists")?
                        .playlist_share_url()
                })
            }
            _ => None,
        }
    }

    fn album_details(&self) -> AlbumDetails {
        let a = &self.attributes;
        let label = self.related("record-labels").next();
        AlbumDetails {
            compilation: a.is_compilation,
            record_label: a
                .record_label
                .as_deref()
                .and_then(nonempty_text)
                .or_else(|| label.and_then(|label| nonempty_text(&label.attributes.name))),
            record_label_url: label.and_then(Self::apple_music_url),
            copyright: a.copyright.as_deref().and_then(nonempty_text),
            digital_master: a.is_mastered_for_itunes,
            complete: a.is_complete,
            upc: a.upc.as_deref().and_then(nonempty_text),
            url: self.apple_music_url(),
            artist_url: self.relationship_id("artists").and_then(|id| {
                let url = apple_music_url(a.artist_url.as_deref()?)?;
                (url.path_segments()?.next_back()? == id).then(|| url.into())
            }),
            additional_genres: a.genre_names.iter().skip(1).cloned().collect(),
        }
    }

    pub(crate) fn library_artist(mut self) -> (Artist, bool) {
        let favorite = self.attributes.in_favorites;
        let resource = self.take_catalog().unwrap_or(self);
        (
            resource.artist(),
            favorite
                .or(resource.attributes.in_favorites)
                .unwrap_or(false),
        )
    }

    pub fn artist(&self) -> Artist {
        let a = &self.attributes;
        let artwork_url = a.artwork_url(640);
        let palette = a.palette();
        Artist {
            portrait_id: self.id.clone(),
            id: self.id.clone(),
            name: a.name.clone(),
            genre: a.genre_names.first().cloned(),
            origin: None,
            birth_date: None,
            bio: a
                .artist_bio
                .clone()
                .or_else(|| a.editorial_notes.as_ref().and_then(Notes::text)),
            artwork_url,
            web_url: (!a.url.is_empty()).then(|| a.url.clone()),
            palette,
            latest_release: None,
            top_songs: Vec::new(),
            albums: Vec::new(),
            singles_and_eps: Vec::new(),
            related: Default::default(),
        }
    }

    pub fn track(&self) -> Track {
        self.track_with_id(&self.id)
    }

    fn track_with_id(&self, id: &str) -> Track {
        let a = &self.attributes;
        let cloud_upload = id == self.id && self.has_cloud_playback();
        Track {
            unavailable: false,
            cloud_upload,
            id: id.to_owned(),
            isrc: a
                .isrc
                .as_deref()
                .map(str::trim)
                .filter(|code| !code.is_empty())
                .map(str::to_ascii_uppercase),
            web_url: self.apple_music_url(),
            number: a.track_number,
            disc_number: a.disc_number.filter(|&disc| disc > 0),
            title: a.name.clone(),
            artist: a.artist_name.clone(),
            artist_id: self
                .related("artists")
                .find(|artist| {
                    (artist.kind == "artists" || (cloud_upload && artist.kind == "library-artists"))
                        && !artist.id.is_empty()
                })
                .map(|artist| artist.id.clone()),
            artist_credits: self.artist_relationship_credits().collect(),
            album: a.album_name.clone(),
            album_id: self
                .related("albums")
                .find(|album| {
                    (album.kind == "albums" || (cloud_upload && album.kind == "library-albums"))
                        && !album.id.is_empty()
                })
                .map(|album| album.id.clone()),
            artwork_url: a.artwork_url(480),
            duration: Duration::from_millis(a.duration_in_millis),
            explicit: a.content_rating == "explicit",
            is_popular: false,
            qualities: a.qualities(),
            writers: a.composer_name.iter().cloned().collect(),
        }
    }

    pub(crate) fn has_cloud_playback(&self) -> bool {
        self.attributes.play_params.as_ref().is_some_and(|params| {
            params.identifies_upload(
                &self.kind,
                &self.id,
                self.related("catalog").next().is_some(),
            )
        })
    }

    pub(crate) fn library_song(&self) -> Track {
        self.playable_track().unwrap_or_else(|| self.track())
    }

    pub fn playable_track(&self) -> Option<Track> {
        let (song, id) = self.playable_source()?;
        Some(song.track_with_id(id))
    }

    pub(crate) fn playlist_entry(&self) -> cortland_core::PlaylistEntry {
        let catalog = self.related("catalog").next();
        let details = catalog
            .filter(|entry| !entry.attributes.name.is_empty())
            .unwrap_or(self);
        cortland_core::PlaylistEntry {
            kind: self.kind.clone(),
            id: self.id.clone(),
            catalog_id: match self.kind.as_str() {
                "music-videos" | "songs" => Some(self.id.clone()),
                // Match the ID the track list shows, so edits can find this row.
                "library-songs" => self
                    .playable_source()
                    .map(|(_, id)| id)
                    .filter(|id| *id != self.id)
                    .map(str::to_owned),
                "library-music-videos" => self.catalog_id(),
                _ => None,
            },
            title: details.attributes.name.clone(),
            artist: details.attributes.artist_name.clone(),
            isrc: details
                .attributes
                .isrc
                .as_deref()
                .or(self.attributes.isrc.as_deref())
                .map(|code| code.trim().to_ascii_uppercase())
                .filter(|code| !code.is_empty()),
        }
    }

    // Apple can omit a library song's catalog relationship or leave only an
    // obsolete playParams ID. Never change the library identity used for edits.
    pub(crate) fn attach_playlist_song(&mut self, song: Self) {
        let a = &self.attributes;
        let b = &song.attributes;
        if self.kind != "library-songs"
            || self.has_cloud_playback()
            || self.related("catalog").any(|item| item.kind == "songs")
            || song.kind != "songs"
            || song.id.is_empty()
            || a.name.is_empty()
            || a.artist_name.is_empty()
            || a.album_name.is_empty()
            || a.name != b.name
            || a.artist_name != b.artist_name
            || a.album_name != b.album_name
            || a.disc_number != b.disc_number
            || a.track_number != b.track_number
            || a.isrc
                .as_ref()
                .zip(b.isrc.as_ref())
                .is_some_and(|(left, right)| left != right)
        {
            return;
        }
        self.relationships.entry("catalog".into()).or_default().data = vec![song];
    }

    fn playlist_source(&self) -> Option<(&Self, &str)> {
        self.playable_source()
            .or_else(|| (self.kind == "library-songs").then_some((self, self.id.as_str())))
    }

    // Playlist requests explicitly include playParams on catalog songs. Keep
    // unmatched library songs in place even when no stream can be addressed.
    pub(crate) fn playlist_song(&self) -> Option<Track> {
        let (source, id) = self.playlist_source()?;
        let mut track = source.track_with_id(id);
        track.unavailable = source.attributes.play_params.is_none()
            || (self.kind == "library-songs" && self.id == id && !track.cloud_upload);
        Some(track)
    }

    // A library song may supply its own metadata but use a catalog ID for playback.
    fn playable_source(&self) -> Option<(&Self, &str)> {
        match self.kind.as_str() {
            "songs" => Some((self, &self.id)),
            "library-songs" => {
                if let Some(song) = self
                    .related("catalog")
                    .find(|song| song.kind == "songs" && !song.attributes.name.is_empty())
                {
                    return Some((song, &song.id));
                }
                let id = self
                    .catalog_id_ref()
                    .filter(|id| !id.is_empty())
                    .or_else(|| self.has_cloud_playback().then_some(self.id.as_str()))?;
                Some((self, id))
            }
            _ => None,
        }
    }

    pub fn library_album_track(&self) -> Option<Track> {
        let mut track = self.playable_track()?;
        // A library song can resolve to a catalog track from a different edition.
        if let Some(disc) = self.attributes.disc_number.filter(|&disc| disc > 0) {
            track.disc_number = Some(disc);
        }
        if self.attributes.track_number != 0 {
            track.number = self.attributes.track_number;
        }
        Some(track)
    }

    pub fn top_song(&self, track: &Track) -> ArtistTopSong {
        ArtistTopSong {
            id: track.id.clone(),
            title: track.title.clone(),
            album_title: track.album.clone(),
            album_id: track.album_id.clone().unwrap_or_else(|| track.id.clone()),
            release_year: self.attributes.release_year().unwrap_or_default(),
            duration: track.duration,
            explicit: track.explicit,
            track_id: Some(track.id.clone()),
        }
    }

    pub fn is_single_or_ep(&self) -> bool {
        let name = self.attributes.name.trim();
        self.attributes.is_single || name.ends_with(" - Single") || name.ends_with(" - EP")
    }

    pub fn release(&self) -> ArtistReleaseSummary {
        let a = &self.attributes;
        ArtistReleaseSummary {
            id: self.id.clone(),
            title: a.name.clone(),
            release_year: a.release_year().unwrap_or_default(),
            release_date: a.release_date.clone(),
            track_count: a.track_count,
            explicit: self.explicit_album_rating() == Some(true),
            collection_id: Some(self.id.clone()),
        }
    }
}

fn apple_music_url(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    (url.scheme() == "https" && url.host_str() == Some("music.apple.com")).then_some(url)
}

impl Notes {
    fn text(&self) -> Option<String> {
        self.standard.clone().or_else(|| self.short.clone())
    }
}

impl Attributes {
    pub(crate) fn editorial_summary(&self) -> Option<String> {
        let notes = self
            .editorial_notes
            .as_ref()
            .or(self.description.as_ref())?;
        notes.short.clone().or_else(|| notes.tagline.clone())
    }

    fn release_year(&self) -> Option<u16> {
        self.release_date.as_deref()?.get(..4)?.parse().ok()
    }

    pub(crate) fn artwork_url(&self, side: u32) -> Option<String> {
        self.artwork_rendition(side, side)
    }

    fn artwork_rendition(&self, width: u32, height: u32) -> Option<String> {
        let artwork = self.artwork.as_ref()?;
        Some(
            artwork
                .url
                .replace("{w}", &width.to_string())
                .replace("{h}", &height.to_string())
                .replace("{f}", "jpg"),
        )
    }

    fn palette(&self) -> ArtworkPalette {
        let Some(art) = &self.artwork else {
            return ArtworkPalette::default();
        };
        let fallback = ArtworkPalette::default();
        ArtworkPalette {
            dominant_rgb: rgb(art.bg_color.as_deref()).unwrap_or(fallback.dominant_rgb),
            secondary_rgb: rgb(art.text_color2.as_deref()).unwrap_or(fallback.secondary_rgb),
            accent_rgb: rgb(art.text_color1.as_deref()).unwrap_or(fallback.accent_rgb),
        }
    }

    fn qualities(&self) -> Vec<AudioQuality> {
        self.audio_variants
            .iter()
            .filter_map(|quality| match quality.as_str() {
                "lossy-stereo" => Some(AudioQuality::LossyStereo),
                "lossless" => Some(AudioQuality::Lossless {
                    sample_rate_hz: None,
                    bit_depth: None,
                }),
                "hi-res-lossless" => Some(AudioQuality::HiResLossless {
                    sample_rate_hz: None,
                    bit_depth: None,
                }),
                "dolby-atmos" => Some(AudioQuality::DolbyAtmos),
                "dolby-audio" => Some(AudioQuality::DolbyAudio),
                _ => None,
            })
            .collect()
    }
}

fn rgb(value: Option<&str>) -> Option<[u8; 3]> {
    let value = value?;
    if value.len() != 6 {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(value, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_catalog_identity_is_independent_of_sharing_and_editability() {
        let mut wire = serde_json::json!({
            "id": "p.owned",
            "type": "library-playlists",
            "attributes": {
                "canEdit": true,
                "isPublic": false,
                "playParams": { "globalId": "pl.u-owned" }
            },
        });
        let decode = |wire| {
            serde_json::from_value::<Resource>(wire)
                .unwrap()
                .collection(Vec::new())
        };
        let playlist = decode(wire.clone());
        assert_eq!(playlist.playlist_catalog_id.as_deref(), Some("pl.u-owned"));
        assert!(playlist.can_edit_playlist());
        assert!(playlist.playlist_share_url.is_none());

        wire["attributes"]["canEdit"] = false.into();
        wire["relationships"] = serde_json::json!({
            "catalog": { "data": [{ "id": "pl.linked", "type": "playlists" }] }
        });
        let playlist = decode(wire);
        assert_eq!(playlist.playlist_catalog_id.as_deref(), Some("pl.linked"));
        assert!(!playlist.can_edit_playlist());
    }

    #[test]
    fn playlist_links_require_catalog_or_public_library_metadata() {
        let url = "https://music.apple.com/us/playlist/example/pl.example";
        for (kind, id, playlist_type, public, expected) in [
            ("playlists", "pl.example", "editorial", false, Some(url)),
            ("playlists", "pl.pm-example", "", false, None),
            ("playlists", "pl.example", "personal-mix", false, None),
            ("library-playlists", "p.example", "", true, Some(url)),
            ("library-playlists", "p.example", "", false, None),
        ] {
            let item: Resource = serde_json::from_value(serde_json::json!({
                "id": id,
                "type": kind,
                "attributes": { "url": url, "isPublic": public, "playlistType": playlist_type },
            }))
            .unwrap();
            assert_eq!(
                item.collection(Vec::new()).playlist_share_url.as_deref(),
                expected
            );
        }
    }

    #[test]
    fn album_footer_preserves_catalog_metadata() {
        let album: Resource = serde_json::from_str(
            r#"{
                "id":"album","type":"albums",
                "attributes":{
                    "recordLabel":" Example Records ","copyright":"℗ 2024 Example Records",
                    "isMasteredForItunes":true,"isComplete":false,"upc":"0012345",
                    "genreNames":["Pop","Alternative"],"url":"https://music.apple.com/us/album/example/123"
                },
                "relationships":{"record-labels":{"data":[
                    {"id":"label","type":"record-labels",
                     "attributes":{"name":"Example Records","url":"https://music.apple.com/us/record-label/example/456"}}
                ]}}
            }"#,
        )
        .unwrap();
        let album = album.collection(Vec::new());
        let details = album.album_details.unwrap();
        assert_eq!(album.genre.as_deref(), Some("Pop"));
        assert_eq!(details.additional_genres, ["Alternative"]);
        assert_eq!(details.record_label.as_deref(), Some("Example Records"));
        assert_eq!(
            details.record_label_url.as_deref(),
            Some("https://music.apple.com/us/record-label/example/456")
        );
        assert_eq!(details.copyright.as_deref(), Some("℗ 2024 Example Records"));
        assert!(details.digital_master);
        assert_eq!(details.complete, Some(false));
        assert_eq!(details.upc.as_deref(), Some("0012345"));
        assert_eq!(
            details.url.as_deref(),
            Some("https://music.apple.com/us/album/example/123")
        );
    }

    #[test]
    fn album_versions_preserve_catalog_order_and_edition_identity() {
        let page: Page = serde_json::from_str(
            r#"{"data":[
                {"id":"original","type":"albums","attributes":{"name":"Album"}},
                {"id":"clean","type":"albums","attributes":{"name":"Album","contentRating":"clean"}},
                {"id":"clean","type":"albums","attributes":{"name":"Album","contentRating":"clean"}},
                {"id":"explicit","type":"albums","attributes":{"name":"Album","contentRating":"explicit"}},
                {"id":"song","type":"songs","attributes":{"name":"Album"}},
                {"id":"deluxe","type":"albums","attributes":{"name":"Album (Deluxe)"}},
                {"id":"missing","type":"albums"}
            ]}"#,
        )
        .unwrap();
        let versions = Resource::album_listings("original", page.data);
        assert_eq!(
            versions
                .iter()
                .map(|version| (version.id.as_str(), version.is_explicit()))
                .collect::<Vec<_>>(),
            [("clean", false), ("explicit", true), ("deluxe", false)],
        );
    }

    #[test]
    fn identifies_favorite_songs_by_tag_and_resolves_mixed_pin_resources() {
        let page: Page = serde_json::from_str(
            r#"{
                "data": [
                    {"id":"p.folder","type":"library-playlist-folders","attributes":{"name":"Weekend"}},
                    {"id":"p.user","type":"library-playlists","attributes":{"name":"Favorite Songs","canEdit":true}},
                    {"id":"i.pin","type":"library-albums"},
                    {"id":"p.system","type":"library-playlists"}
                ],
                "resources": {
                    "library-playlists": {
                        "p.system": {
                            "id":"p.system","type":"library-playlists",
                            "attributes":{"name":"Favoritos","tags":["favorited"]}
                        }
                    }
                }
            }"#,
        )
        .unwrap();
        let page = page.resolve_resources();
        assert!(page.resources.is_empty());
        let result = Resource::playlist_page(page.data);
        assert_eq!(result.favorite_songs_id.as_deref(), Some("p.system"));
        assert_eq!(result.folders[0].id, "p.folder");
        assert_eq!(result.playlists.len(), 2);
        assert_eq!(result.playlists[1].title, "Favoritos");
    }

    #[test]
    fn album_keeps_named_album_and_track_artist_credits() {
        let mut album: Resource = serde_json::from_str(
            r#"{
            "id":"album", "type":"albums", "attributes":{
                "artistName":"Lead & Guest", "artistUrl":"https://music.apple.com/us/artist/lead/lead"
            },
            "relationships":{"artists":{"data":[
                {"type":"artists","id":"lead","attributes":{"name":"Lead"}},
                {"type":"artists","id":"guest","attributes":{"name":"Guest"}},
                {"type":"artists","id":"unnamed"}
            ]}}
        }"#,
        )
        .unwrap();
        let tracks: Vec<Resource> = serde_json::from_str(
            r#"[
            {"id":"song","type":"songs","relationships":{"artists":{"data":[
                {"type":"artists","id":"lead","attributes":{"name":"Lead"}},
                {"type":"artists","id":"featured","attributes":{"name":"Featured Performer"}}
            ]}}},
            {"id":"solo","type":"songs","attributes":{"artistName":"Solo Artist"},
             "relationships":{"artists":{"data":[{"type":"artists","id":"solo-artist"}]}}}
        ]"#,
        )
        .unwrap();
        let collection = album.collection_with_tracks(&tracks);
        assert_eq!(collection.tracks[0].artist_credits[1].id, "featured");
        assert_eq!(collection.tracks[1].artist_credits[0].name, "Solo Artist");
        assert_eq!(collection.artist_id.as_deref(), Some("lead"));
        assert_eq!(
            collection
                .album_details
                .as_ref()
                .unwrap()
                .artist_url
                .as_deref(),
            Some("https://music.apple.com/us/artist/lead/lead")
        );
        assert_eq!(collection.tracks[0].album_id.as_deref(), Some("album"));
        let credits: Vec<_> = collection
            .artist_credits
            .iter()
            .map(|credit| (credit.id.as_str(), credit.name.as_str()))
            .collect();
        assert_eq!(
            credits,
            [
                ("lead", "Lead"),
                ("guest", "Guest"),
                ("featured", "Featured Performer"),
                ("solo-artist", "Solo Artist"),
            ]
        );
        album.attributes.artist_url = Some("https://music.apple.com/us/artist/guest/guest".into());
        let details = album.collection(Vec::new()).album_details.unwrap();
        assert!(details.artist_url.is_none());
    }

    #[test]
    fn catalog_audio_variants_preserve_unknown_stream_parameters() {
        let page: Page = serde_json::from_str(r#"{
            "data":[{
                "id":"10", "type":"albums",
                "attributes":{
                    "name":"Example", "artistName":"Artist", "releaseDate":"2026-02-03",
                    "audioVariants":["lossless","dolby-atmos","future-format"],
                    "artwork":{"url":"https://is1-ssl.mzstatic.com/a/{w}x{h}.jpg","bgColor":"123456"}
                },
                "relationships":{"artists":{"data":[{"type":"artists","id":"5"}]}}
            }]
        }"#).unwrap();
        let album = page.data[0].collection(Vec::new());
        assert_eq!(album.artist_id.as_deref(), Some("5"));
        assert_eq!(album.palette.dominant_rgb, [0x12, 0x34, 0x56]);
        assert_eq!(
            album.artwork_url.as_deref(),
            Some("https://is1-ssl.mzstatic.com/a/480x480.jpg")
        );
        assert_eq!(
            album.qualities,
            [
                AudioQuality::Lossless {
                    sample_rate_hz: None,
                    bit_depth: None
                },
                AudioQuality::DolbyAtmos
            ]
        );
    }

    #[test]
    fn album_tracks_sort_by_disc_and_track_number() {
        let album: Resource = serde_json::from_str(r#"{"id":"album","type":"albums"}"#).unwrap();
        let playlist: Resource =
            serde_json::from_str(r#"{"id":"list","type":"playlists"}"#).unwrap();
        let songs: Vec<Resource> = serde_json::from_str(
            r#"[
                {"id":"2-1","type":"songs","attributes":{"discNumber":2,"trackNumber":1}},
                {"id":"1-2","type":"songs","attributes":{"trackNumber":2}},
                {"id":"1-1","type":"songs","attributes":{"discNumber":1,"trackNumber":1}}
            ]"#,
        )
        .unwrap();
        let ids = |collection: Collection| {
            collection
                .tracks
                .into_iter()
                .map(|track| track.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(album.collection_with_tracks(&songs)),
            ["1-1", "1-2", "2-1"]
        );
        assert_eq!(
            ids(playlist.collection_with_tracks(&songs)),
            ["2-1", "1-2", "1-1"]
        );
    }

    #[test]
    fn catalog_recording_code_survives_library_and_album_mapping() {
        let library_song: Resource = serde_json::from_str(
            r#"{
            "id":"i.1", "type":"library-songs",
            "attributes":{"name":"Song","discNumber":2,"trackNumber":1},
            "relationships":{"catalog":{"data":[{
                "id":"42", "type":"songs",
                "attributes":{"name":"Song","isrc":" usabc2600001 ","discNumber":1,"trackNumber":5},
                "relationships":{"albums":{"data":[{"id":"original","type":"albums"}]}}
            }]}}
        }"#,
        )
        .unwrap();
        let track = library_song.playable_track().unwrap();
        assert_eq!(track.id, "42");
        assert_eq!(track.isrc.as_deref(), Some("USABC2600001"));
        assert_eq!(track.album_id.as_deref(), Some("original"));
        assert_eq!((track.disc(), track.number), (1, 5));
        let library_track = library_song.library_album_track().unwrap();
        assert_eq!(library_track.id, track.id);
        assert_eq!((library_track.disc(), library_track.number), (2, 1));

        let compilation: Resource =
            serde_json::from_str(r#"{"id":"compilation","type":"albums"}"#).unwrap();
        let original = library_song.related("catalog").next().unwrap().track();
        let tracks = &compilation
            .collection_with_tracks(&library_song.relationships["catalog"].data)
            .tracks;
        assert_eq!(tracks, &[original]);
    }

    #[test]
    fn prefers_standard_album_artwork_over_alternative_releases() {
        let page: Page = serde_json::from_str(
            r#"{"data":[
            {"id":"collection","type":"albums","attributes":{
                "name":"Collection", "isCompilation":true, "releaseDate":"2019",
                "artwork":{"url":"https://example.com/collection"}}},
            {"id":"deluxe","type":"albums","attributes":{
                "name":"Album (Deluxe)", "releaseDate":"2020",
                "artwork":{"url":"https://example.com/deluxe"}}},
            {"id":"single","type":"albums","attributes":{
                "name":"Song", "isSingle":true, "releaseDate":"2020",
                "artwork":{"url":"https://example.com/single"}}},
            {"id":"standard","type":"albums","attributes":{
                "name":"Album", "releaseDate":"2020",
                "artwork":{"url":"https://example.com/standard"}}}
        ]}"#,
        )
        .unwrap();
        let preferred = Resource::preferred_album(page.data.iter()).unwrap();
        assert_eq!(preferred.id, "standard");
    }

    #[test]
    fn playlist_edit_ids_match_playback_across_catalog_fallbacks() {
        let songs: Vec<Resource> = serde_json::from_str(
            r#"[
                {"type":"songs","id":"1"},
                {"type":"library-songs","id":"i.2","attributes":{"playParams":{"catalogId":"2"}}},
                {"type":"library-songs","id":"i.3","attributes":{"playParams":{"catalogId":"other"}},
                 "relationships":{"catalog":{"data":[{"id":"3","type":"songs"}]}}},
                {"type":"library-songs","id":"i.4","relationships":{"catalog":{"data":[
                    {"id":"stub","type":"songs"},
                    {"id":"4","type":"songs","attributes":{"name":"Full song"}}
                ]}}},
                {"type":"library-songs","id":"upload"},
                {"type":"music-videos","id":"video"}
            ]"#,
        ).unwrap();
        let expected = [Some("1"), Some("2"), Some("3"), Some("4"), None, None];
        for (song, id) in songs.iter().zip(expected) {
            assert_eq!(
                song.playlist_source().map(|(_, id)| id),
                id.or_else(|| (song.kind == "library-songs").then_some(song.id.as_str()))
            );
            if song.kind == "library-songs" {
                assert_eq!(
                    song.playlist_entry().track_id(),
                    song.playlist_source().map(|(_, id)| id)
                );
            }
            assert_eq!(
                song.playable_track()
                    .as_ref()
                    .map(|track| track.id.as_str()),
                id
            );
        }
    }

    #[test]
    fn cloud_playback_requires_matching_library_song_parameters() {
        let mut song: Resource = serde_json::from_str(
            r#"{"type":"library-songs","id":"i.upload",
            "attributes":{"playParams":{"id":"i.upload","kind":"song","isLibrary":true}},
            "relationships":{"albums":{"data":[{"type":"library-albums","id":"l.a"}]},
                "artists":{"data":[{"type":"library-artists","id":"r.a","attributes":{"name":"Artist"}}]}}}"#,
        )
        .unwrap();
        for track in [
            song.library_song(),
            song.library_album_track().unwrap(),
            song.playlist_song().unwrap(),
        ] {
            assert_eq!(track.id, "i.upload");
            assert_eq!(track.album_id.as_deref(), Some("l.a"));
            assert_eq!(track.artist_id.as_deref(), Some("r.a"));
            assert_eq!(track.artist_credits[0].name, "Artist");
            assert!(track.is_playable());
        }
        song.id = "i.other".into();
        assert!(!song.library_song().is_playable());
        assert!(!song.playlist_song().unwrap().is_playable());
    }

    #[test]
    fn personal_playlist_tracks_use_catalog_ids_for_playback() {
        let page: Page = serde_json::from_str(
            r#"{
            "next":"/v1/me/library/playlists/p.1/tracks?offset=2",
            "data":[
                {"type":"library-songs","id":"i.1","attributes":{
                  "name":"Catalog song","durationInMillis":1234,"playParams":{"catalogId":"42"}
                }, "relationships":{
                    "artists":{"data":[{"type":"library-artists","id":"r.1"}]},
                    "albums":{"data":[{"type":"library-albums","id":"l.1"}]}
                }},
                {"type":"library-songs","id":"i.2","attributes":{"name":"Imported song"}},
                {"type":"music-videos","id":"43"}
            ]
        }"#,
        )
        .unwrap();
        assert!(page.next.is_some());
        let tracks: Vec<_> = page
            .data
            .iter()
            .filter_map(Resource::playable_track)
            .collect();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, "42");
        assert_eq!(tracks[0].duration, Duration::from_millis(1234));
        assert_eq!(tracks[0].artist_id, None);
        assert_eq!(tracks[0].album_id, None);
    }
}
