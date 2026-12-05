//! Offline catalog fixtures with original placeholder lyrics.

use crate::{
    ArtworkPalette, AudioQuality, CatalogProvider, Collection, CollectionKind, CoreError,
    CoreResult, LyricLine, Track,
};
use std::{collections::HashMap, time::Duration};

#[derive(Debug, Clone, PartialEq)]
pub struct SidebarPin {
    pub collection_id: String,
    pub label: String,
    pub palette: ArtworkPalette,
}

#[derive(Debug, Clone)]
pub struct SampleLibrary {
    pub collections: Vec<Collection>,
    pub pins: Vec<SidebarPin>,
    pub lyrics_by_track: HashMap<String, Vec<LyricLine>>,
}

impl SampleLibrary {
    pub fn collection(&self, id: &str) -> Option<&Collection> {
        self.collections
            .iter()
            .find(|collection| collection.id == id)
    }

    pub fn lyrics_for(&self, track_id: &str) -> &[LyricLine] {
        self.lyrics_by_track
            .get(track_id)
            .map_or(&[], Vec::as_slice)
    }

    /// Returns the first collection. The library must contain at least one.
    pub fn default_collection(&self) -> &Collection {
        &self.collections[0]
    }
}

#[derive(Debug, Clone)]
pub struct SampleCatalogProvider {
    library: SampleLibrary,
}

impl SampleCatalogProvider {
    pub fn new(library: SampleLibrary) -> Self {
        Self { library }
    }
}

impl Default for SampleCatalogProvider {
    fn default() -> Self {
        Self::new(sample_library())
    }
}

impl CatalogProvider for SampleCatalogProvider {
    fn fetch_collection(&self, id: &str) -> CoreResult<Collection> {
        self.library
            .collection(id)
            .cloned()
            .ok_or_else(|| CoreError::NotFound(id.into()))
    }

    fn fetch_lyrics(&self, track_id: &str) -> CoreResult<Vec<LyricLine>> {
        let lyrics = self.library.lyrics_for(track_id);
        if lyrics.is_empty()
            && !self
                .library
                .collections
                .iter()
                .flat_map(|collection| &collection.tracks)
                .any(|track| track.id == track_id)
        {
            return Err(CoreError::NotFound(track_id.into()));
        }
        Ok(lyrics.to_vec())
    }
}

pub fn sample_library() -> SampleLibrary {
    let collections = vec![
        angel(),
        secret_of_us(),
        found_heaven(),
        guts(),
        late_night_drive(),
    ];
    let pins = collections
        .iter()
        .map(|collection| SidebarPin {
            collection_id: collection.id.clone(),
            label: collection.title.clone(),
            palette: collection.palette,
        })
        .collect();

    SampleLibrary {
        collections,
        pins,
        lyrics_by_track: sample_lyrics(),
    }
}

const LOSSLESS: AudioQuality = AudioQuality::Lossless {
    sample_rate_hz: 48_000,
    bit_depth: 24,
};
const HI_RES: AudioQuality = AudioQuality::HiResLossless {
    sample_rate_hz: 192_000,
    bit_depth: 24,
};

fn angel() -> Collection {
    with_tracks(
        Collection {
            id: "angel".into(),
            kind: CollectionKind::Album,
            title: "Angel".into(),
            subtitle: "Lizzy McAlpine".into(),
            genre: Some("Alternative".into()),
            release_year: Some(2026),
            release_date: Some("April 3, 2026".into()),
            editorial_notes: Some(
                "Fingerpicked guitar and close harmonies leave room for the creak of a chair. \
                 Small scenes around kitchen tables and on long drives give the songs the \
                 intimacy of stories told after everyone else has gone home."
                    .into(),
            ),
            artwork_url: None,
            palette: ArtworkPalette {
                dominant_rgb: [182, 78, 76],
                secondary_rgb: [68, 96, 108],
                accent_rgb: [236, 128, 122],
            },
            qualities: vec![
                AudioQuality::DolbyAtmos,
                AudioQuality::Lossless {
                    sample_rate_hz: 96_000,
                    bit_depth: 24,
                },
            ],
            tracks: Vec::new(),
        },
        &[
            TrackSeed::new("The light in the painting", 225).popular(),
            TrackSeed::new("Anybody's fool", 229),
            TrackSeed::new("A car wash and a new pair of pants", 235),
            TrackSeed::new("I have a friend", 242),
            TrackSeed::new("The moon", 274),
            TrackSeed::new("Ugly things", 210).popular(),
            TrackSeed::new("Soldier of the road (feat. Fleet Foxes)", 258),
            TrackSeed::new("Peach", 197),
            TrackSeed::new("Mason's song", 246).popular(),
        ],
    )
}

fn secret_of_us() -> Collection {
    with_tracks(
        Collection {
            id: "secret-of-us".into(),
            kind: CollectionKind::Album,
            title: "The Secret of Us".into(),
            subtitle: "Gracie Abrams".into(),
            genre: Some("Pop".into()),
            release_year: Some(2024),
            release_date: Some("June 21, 2024".into()),
            editorial_notes: Some(
                "Bare guitar sketches gather momentum as the stories get messier, \
                 with harmonies that make private doubts feel ready to sing aloud."
                    .into(),
            ),
            artwork_url: None,
            palette: ArtworkPalette {
                dominant_rgb: [139, 56, 93],
                secondary_rgb: [43, 27, 64],
                accent_rgb: [232, 120, 157],
            },
            qualities: vec![AudioQuality::DolbyAtmos, HI_RES],
            tracks: Vec::new(),
        },
        &[
            TrackSeed::new("Felt Good About You", 164),
            TrackSeed::new("Risk", 191).explicit().popular(),
            TrackSeed::new("Blowing Smoke", 232),
            TrackSeed::new("I Love You, I'm Sorry", 157)
                .explicit()
                .popular(),
            TrackSeed::new("us. (feat. Taylor Swift)", 242),
            TrackSeed::new("Let It Happen", 260),
        ],
    )
}

fn found_heaven() -> Collection {
    with_tracks(
        Collection {
            id: "found-heaven".into(),
            kind: CollectionKind::Album,
            title: "Found Heaven".into(),
            subtitle: "Conan Gray".into(),
            genre: Some("Synth-Pop".into()),
            release_year: Some(2024),
            release_date: Some("April 5, 2024".into()),
            editorial_notes: Some(
                "Bright analog synths and stacked vocals meet the bruised drama of a power ballad."
                    .into(),
            ),
            artwork_url: None,
            palette: ArtworkPalette {
                dominant_rgb: [182, 103, 28],
                secondary_rgb: [34, 29, 33],
                accent_rgb: [255, 204, 99],
            },
            qualities: vec![AudioQuality::DolbyAtmos, LOSSLESS],
            tracks: Vec::new(),
        },
        &[
            TrackSeed::new("Found Heaven", 177),
            TrackSeed::new("Never Ending Song", 154).popular(),
            TrackSeed::new("Fainted Love", 170),
            TrackSeed::new("Lonely Dancers", 148),
            TrackSeed::new("Alley Rose", 208).popular(),
        ],
    )
}

fn guts() -> Collection {
    with_tracks(
        Collection {
            id: "guts".into(),
            kind: CollectionKind::Album,
            title: "GUTS".into(),
            subtitle: "Olivia Rodrigo".into(),
            genre: Some("Alternative Rock".into()),
            release_year: Some(2023),
            release_date: Some("September 8, 2023".into()),
            editorial_notes: Some(
                "Quiet verses give way to ragged guitars and punch lines delivered with a grin."
                    .into(),
            ),
            artwork_url: None,
            palette: ArtworkPalette {
                dominant_rgb: [93, 55, 164],
                secondary_rgb: [39, 23, 71],
                accent_rgb: [190, 145, 255],
            },
            qualities: vec![AudioQuality::DolbyAtmos, LOSSLESS],
            tracks: Vec::new(),
        },
        &[
            TrackSeed::new("all-american bitch", 165).explicit(),
            TrackSeed::new("bad idea right?", 184).explicit().popular(),
            TrackSeed::new("vampire", 219).explicit().popular(),
            TrackSeed::new("lacy", 177),
            TrackSeed::new("ballad of a homeschooled girl", 203).explicit(),
        ],
    )
}

fn late_night_drive() -> Collection {
    with_tracks(
        Collection {
            id: "late-night-drive".into(),
            kind: CollectionKind::Playlist,
            title: "Late Night Drive".into(),
            subtitle: "Cortland Curated".into(),
            genre: Some("Atmospheric".into()),
            release_year: Some(2026),
            release_date: Some("Updated December 2026".into()),
            editorial_notes: Some(
                "Dream pop, soft percussion, and long synth tones for the quiet miles after midnight."
                    .into(),
            ),
            artwork_url: None,
            palette: ArtworkPalette {
                dominant_rgb: [29, 100, 111],
                secondary_rgb: [31, 54, 139],
                accent_rgb: [113, 224, 194],
            },
            qualities: vec![HI_RES, AudioQuality::DolbyAtmos],
            tracks: Vec::new(),
        },
        &[
            TrackSeed::new("County Line at Midnight", 238)
                .credited_to("Mira Vale", "Reflective Paint")
                .popular(),
            TrackSeed::new("Blue Static", 205).credited_to("Soft Current", "Receiver"),
            TrackSeed::new("Service Road", 273).credited_to("June Meridian", "Overpasses"),
            TrackSeed::new("Mile Marker 82", 219).credited_to("The Window Seats", "By the Glass"),
            TrackSeed::new("Salt on the Windshield", 247).credited_to("Nell Avery", "Winter Roads"),
            TrackSeed::new("First Train In", 256).credited_to("Northbound Hours", "Early Lights"),
        ],
    )
}

struct TrackSeed<'a> {
    title: &'a str,
    seconds: u64,
    credits: Option<(&'a str, &'a str)>,
    explicit: bool,
    popular: bool,
}

impl<'a> TrackSeed<'a> {
    fn new(title: &'a str, seconds: u64) -> Self {
        Self {
            title,
            seconds,
            credits: None,
            explicit: false,
            popular: false,
        }
    }

    fn credited_to(mut self, artist: &'a str, album: &'a str) -> Self {
        self.credits = Some((artist, album));
        self
    }

    fn explicit(mut self) -> Self {
        self.explicit = true;
        self
    }

    fn popular(mut self) -> Self {
        self.popular = true;
        self
    }
}

fn default_writers_for(collection_id: &str, artist: &str) -> Vec<String> {
    match collection_id {
        "angel" => vec!["Lizzy McAlpine".into(), "Mason Stoops".into()],
        "secret-of-us" => vec![
            "Gracie Abrams".into(),
            "Aaron Dessner".into(),
            "Audrey Hobert".into(),
        ],
        "found-heaven" => vec!["Conan Gray".into(), "Max Martin".into()],
        "guts" => vec!["Olivia Rodrigo".into(), "Dan Nigro".into()],
        _ => vec![artist.into()],
    }
}

fn with_tracks(mut collection: Collection, seeds: &[TrackSeed<'_>]) -> Collection {
    collection.tracks = (1..)
        .zip(seeds)
        .map(|(number, seed)| {
            let (artist, album) = seed
                .credits
                .unwrap_or((&collection.subtitle, &collection.title));
            let writers = default_writers_for(&collection.id, artist);
            Track {
                id: format!("{}-{number}", collection.id),
                number,
                title: seed.title.into(),
                artist: artist.into(),
                album: album.into(),
                duration: Duration::from_secs(seed.seconds),
                explicit: seed.explicit,
                is_popular: seed.popular,
                qualities: collection.qualities.clone(),
                writers,
            }
        })
        .collect();
    collection
}

fn sample_lyrics() -> HashMap<String, Vec<LyricLine>> {
    let excerpts: [(&str, &[(u64, &str)]); 6] = [
        (
            "angel-1",
            &[
                (0, "The window on the landing faces west"),
                (4_600, "The floorboards hold a little of the day"),
                (9_800, "I set your letter underneath the frame"),
                (15_300, "To keep the corner from curling away"),
                (21_100, "The painter left a gap between the trees"),
                (27_500, "A square of linen showing through"),
                (33_200, "I used to think she meant to fill it in"),
                (40_400, "Until I saw the afternoon go blue"),
                (47_900, "I moved the picture lower on the wall"),
                (54_300, "So the last light could reach it in the fall"),
            ],
        ),
        (
            "angel-9",
            &[
                (0, "Mason left a penny on the sill"),
                (5_200, "Said the house could keep it for the rain"),
                (10_100, "The screen door rattled when the buses passed"),
                (15_900, "We learned to hear the street between the trains"),
                (22_300, "He took the longer walk home after work"),
                (28_000, "Past the field they never got to mow"),
                (34_600, "I found the penny packing up the room"),
                (41_100, "And left it where the next kid ought to look"),
                (47_800, "The movers asked if anything was left"),
                (54_800, "I told them just the dust along the books"),
            ],
        ),
        (
            "secret-of-us-1",
            &[
                (1_200, "Your name was on the buzzer in blue ink"),
                (6_700, "I learned which stairs to take after dark"),
                (12_100, "You kept the ticket from the rainy night"),
                (18_300, "I kept the quiet walk across the park"),
                (24_800, "The super painted over both our names"),
                (31_400, "I found the old blue pen inside my coat"),
                (38_900, "It worked as soon as I got on the train"),
                (46_700, "I used it for the list of things I owed"),
            ],
        ),
        (
            "found-heaven-1",
            &[
                (3_400, "The dance hall opened on a Thursday night"),
                (8_600, "The windows shook above the pharmacy"),
                (14_300, "A strip of foil spun around the room"),
                (20_000, "And sent a little moon across the seats"),
                (26_900, "The drummer picked his jacket off the floor"),
                (33_800, "The manager went looking for the key"),
                (41_200, "We heard the needle circle one more time"),
                (49_000, "Then took the stairs in time with our own feet"),
            ],
        ),
        (
            "guts-1",
            &[
                (800, "I ironed out a crease across my sleeve"),
                (5_900, "And put it back the second that I sat"),
                (11_600, "Somebody asked me what I planned to be"),
                (17_400, "I took another helping after that"),
                (23_100, "I volunteered to clear the plates away"),
                (30_000, "Then dropped a spoon and let it ring"),
                (37_200, "The dog came running from the other room"),
                (45_400, "At least somebody liked my opening"),
            ],
        ),
        (
            "late-night-drive-1",
            &[
                (4_100, "The county line is two white posts in grass"),
                (10_400, "The stitching on the wheel has come undone"),
                (17_600, "A grain truck turns beside a shuttered store"),
                (24_200, "Its running lights go out one by one"),
                (31_500, "A porch bulb holds a little pool of gold"),
                (39_700, "A moth keeps doubling back across the beam"),
                (47_300, "I lose the station halfway down the hill"),
                (54_600, "And let the tires carry on the tune"),
            ],
        ),
    ];

    excerpts
        .into_iter()
        .map(|(track_id, lines)| {
            let lyrics = lines
                .iter()
                .enumerate()
                .map(|(index, &(start_ms, text))| {
                    let end_ms = lines.get(index + 1).map_or(60_000, |line| line.0);
                    LyricLine {
                        start: Duration::from_millis(start_ms),
                        end: Some(Duration::from_millis(end_ms)),
                        text: text.into(),
                    }
                })
                .collect();
            (track_id.into(), lyrics)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_collections_and_pins_match() {
        let library = sample_library();
        let expected = [
            ("angel", 9),
            ("secret-of-us", 6),
            ("found-heaven", 5),
            ("guts", 5),
            ("late-night-drive", 6),
        ];
        assert_eq!(library.collections.len(), expected.len());
        assert_eq!(library.pins.len(), expected.len());
        assert_eq!(library.default_collection().id, "angel");

        for (pin, (id, track_count)) in library.pins.iter().zip(expected) {
            assert_eq!(pin.collection_id, id);
            let collection = library.collection(&pin.collection_id).unwrap();
            assert_eq!(pin.label, collection.title);
            assert_eq!(pin.palette, collection.palette);
            assert_eq!(collection.tracks.len(), track_count);
        }
    }

    #[test]
    fn default_playback_tracks_have_ordered_synced_lyrics() {
        let library = sample_library();
        for track in library
            .collections
            .iter()
            .map(|collection| &collection.tracks[0])
            .chain([&library.default_collection().tracks[8]])
        {
            let lyrics = library.lyrics_for(&track.id);
            assert!((8..=12).contains(&lyrics.len()), "{}", track.id);
            for pair in lyrics.windows(2) {
                assert!(pair[0].start < pair[1].start, "{}", track.id);
                assert_eq!(pair[0].end, Some(pair[1].start), "{}", track.id);
            }
            for line in lyrics {
                assert!(!line.text.is_empty(), "{}", track.id);
                assert!(line.end.unwrap() > line.start, "{}", track.id);
            }
            assert_eq!(lyrics.last().unwrap().end, Some(Duration::from_secs(60)));
        }
    }

    #[test]
    fn provider_distinguishes_unknown_items_from_tracks_without_lyrics() {
        let library = sample_library();
        let provider = SampleCatalogProvider::new(library.clone());
        assert_eq!(
            provider.fetch_collection("angel").unwrap(),
            *library.default_collection()
        );
        assert_eq!(
            provider.fetch_lyrics("angel-9").unwrap(),
            library.lyrics_for("angel-9")
        );
        assert!(provider.fetch_lyrics("angel-2").unwrap().is_empty());
        assert!(matches!(
            provider.fetch_collection("unknown"),
            Err(CoreError::NotFound(id)) if id == "unknown"
        ));
        assert!(matches!(
            provider.fetch_lyrics("unknown"),
            Err(CoreError::NotFound(id)) if id == "unknown"
        ));
    }
}
