//! Offline catalog fixtures with original placeholder lyrics.

use crate::{
    Artist, ArtistReleaseSummary, ArtistTopSong, ArtworkPalette, AudioQuality, CatalogCache,
    CatalogProvider, Collection, CollectionKind, CoreError, CoreResult, LyricLine, Track,
};
use std::{collections::HashMap, time::Duration};

pub type SampleLibrary = CatalogCache;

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
                .collections()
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
    SampleLibrary::new(collections, vec![lizzy_mcalpine()], sample_lyrics())
}

fn lizzy_mcalpine() -> Artist {
    let angel_release = ArtistReleaseSummary {
        id: "angel".into(),
        title: "Angel".into(),
        release_year: 2026,
        release_date: Some("Sep 18, 2026".into()),
        track_count: 14,
        explicit: false,
        collection_id: Some("angel".into()),
    };

    Artist {
        id: "lizzy-mcalpine".into(),
        name: "Lizzy McAlpine".into(),
        genre: Some("Alternative".into()),
        origin: Some("Philadelphia, Pennsylvania".into()),
        birth_date: Some("Sep 21, 1999".into()),
        bio: Some(
            "Raised outside Philadelphia, Lizzy McAlpine writes intimate folk-inflected \
             alternative songs built around close-mic guitar, unhurried strings, and sharp \
             emotional storytelling. From her breakout debut Give Me A Minute and viral \
             breakthrough five seconds flat through Older (and Wiser) and 2026's Angel, \
             her records favor lived-in acoustic rooms and luminous vocal restraint."
                .into(),
        ),
        artwork_url: None,
        portrait_id: "lizzy-mcalpine-portrait".into(),
        web_url: None,
        palette: ArtworkPalette {
            dominant_rgb: [122, 86, 68],
            secondary_rgb: [64, 46, 38],
            accent_rgb: [236, 128, 122],
        },
        latest_release: Some(angel_release.clone()),
        top_songs: vec![
            ArtistTopSong {
                id: "lm-top-ceilings".into(),
                title: "ceilings".into(),
                album_title: "five seconds flat".into(),
                album_id: "five-seconds-flat".into(),
                release_year: 2022,
                duration: Duration::from_secs(183),
                explicit: false,
                track_id: None,
            },
            ArtistTopSong {
                id: "lm-top-pushing-it-down".into(),
                title: "Pushing It Down and Praying".into(),
                album_title: "Older (and Wiser)".into(),
                album_id: "older-and-wiser".into(),
                release_year: 2024,
                duration: Duration::from_secs(214),
                explicit: false,
                track_id: None,
            },
            ArtistTopSong {
                id: "lm-top-spring-into-summer".into(),
                title: "Spring Into Summer".into(),
                album_title: "Older (and Wiser)".into(),
                album_id: "older-and-wiser".into(),
                release_year: 2024,
                duration: Duration::from_secs(196),
                explicit: false,
                track_id: None,
            },
            ArtistTopSong {
                id: "lm-top-staying".into(),
                title: "Staying".into(),
                album_title: "Older".into(),
                album_id: "older".into(),
                release_year: 2024,
                duration: Duration::from_secs(171),
                explicit: false,
                track_id: None,
            },
            ArtistTopSong {
                id: "lm-top-doomsday".into(),
                title: "doomsday".into(),
                album_title: "five seconds flat".into(),
                album_id: "five-seconds-flat".into(),
                release_year: 2021,
                duration: Duration::from_secs(268),
                explicit: false,
                track_id: None,
            },
            ArtistTopSong {
                id: "lm-top-over-country".into(),
                title: "Over country".into(),
                album_title: "Angel".into(),
                album_id: "angel".into(),
                release_year: 2026,
                duration: Duration::from_secs(305),
                explicit: false,
                track_id: Some("angel-9".into()),
            },
            ArtistTopSong {
                id: "lm-top-light-in-the-painting".into(),
                title: "The light in the painting".into(),
                album_title: "Angel".into(),
                album_id: "angel".into(),
                release_year: 2026,
                duration: Duration::from_secs(224),
                explicit: false,
                track_id: Some("angel-1".into()),
            },
            ArtistTopSong {
                id: "lm-top-all-my-ghosts".into(),
                title: "all my ghosts".into(),
                album_title: "five seconds flat".into(),
                album_id: "five-seconds-flat".into(),
                release_year: 2022,
                duration: Duration::from_secs(199),
                explicit: false,
                track_id: None,
            },
            ArtistTopSong {
                id: "lm-top-apple-pie".into(),
                title: "Apple Pie".into(),
                album_title: "Give Me A Minute".into(),
                album_id: "give-me-a-minute".into(),
                release_year: 2020,
                duration: Duration::from_secs(230),
                explicit: false,
                track_id: None,
            },
            ArtistTopSong {
                id: "lm-top-ugly-things".into(),
                title: "Ugly things".into(),
                album_title: "Angel".into(),
                album_id: "angel".into(),
                release_year: 2026,
                duration: Duration::from_secs(209),
                explicit: false,
                track_id: Some("angel-6".into()),
            },
            ArtistTopSong {
                id: "lm-top-erase-me".into(),
                title: "erase me (feat. Jacob Collier)".into(),
                album_title: "five seconds flat".into(),
                album_id: "five-seconds-flat".into(),
                release_year: 2021,
                duration: Duration::from_secs(211),
                explicit: true,
                track_id: None,
            },
            ArtistTopSong {
                id: "lm-top-angel".into(),
                title: "Angel".into(),
                album_title: "Angel".into(),
                album_id: "angel".into(),
                release_year: 2026,
                duration: Duration::from_secs(198),
                explicit: false,
                track_id: Some("angel-14".into()),
            },
        ],
        albums: vec![
            angel_release,
            ArtistReleaseSummary {
                id: "older-and-wiser".into(),
                title: "Older (and Wiser)".into(),
                release_year: 2024,
                release_date: Some("Oct 4, 2024".into()),
                track_count: 19,
                explicit: false,
                collection_id: None,
            },
            ArtistReleaseSummary {
                id: "five-seconds-flat".into(),
                title: "five seconds flat".into(),
                release_year: 2022,
                release_date: Some("Apr 8, 2022".into()),
                track_count: 14,
                explicit: true,
                collection_id: None,
            },
            ArtistReleaseSummary {
                id: "give-me-a-minute".into(),
                title: "Give Me A Minute".into(),
                release_year: 2020,
                release_date: Some("Aug 13, 2020".into()),
                track_count: 13,
                explicit: true,
                collection_id: None,
            },
        ],
        singles_and_eps: vec![ArtistReleaseSummary {
            id: "when-the-world-stopped-moving".into(),
            title: "When the World Stopped Moving: The Live EP".into(),
            release_year: 2021,
            release_date: Some("Apr 21, 2021".into()),
            track_count: 8,
            explicit: false,
            collection_id: None,
        }],
        related: Default::default(),
    }
}

const LOSSLESS: AudioQuality = AudioQuality::Lossless {
    sample_rate_hz: Some(48_000),
    bit_depth: Some(24),
};
const HI_RES: AudioQuality = AudioQuality::HiResLossless {
    sample_rate_hz: Some(192_000),
    bit_depth: Some(24),
};

fn angel() -> Collection {
    with_tracks(
        Collection {
            id: "angel".into(),
            playlist_editable: None,
            playlist_public: None,
            playlist_share_url: None,
            playlist_catalog_id: None,
            kind: CollectionKind::Album,
            explicit_rating: None,
            title: "Angel".into(),
            artist_id: None,
            artist_credits: Vec::new(),
            subtitle: "Lizzy McAlpine".into(),
            genre: Some("Alternative".into()),
            release_year: Some(2026),
            release_date: Some("September 18, 2026".into()),
            album_details: None,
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
                    sample_rate_hz: Some(96_000),
                    bit_depth: Some(24),
                },
            ],
            tracks: Vec::new(),
        },
        &[
            TrackSeed::new("The light in the painting", 224)
                .popular()
                .written_by(&["Lizzy McAlpine"]),
            TrackSeed::new("Anybody's fool", 229).written_by(&["Lizzy McAlpine"]),
            TrackSeed::new("A car wash and a new pair of pants", 235)
                .written_by(&["Lizzy McAlpine", "Nick Drake"]),
            TrackSeed::new("I have a friend", 242)
                .written_by(&["Lizzy McAlpine", "Taylor Mackall"]),
            TrackSeed::new("The moon", 273).written_by(&["Lizzy McAlpine"]),
            TrackSeed::new("Ugly things", 209).popular().written_by(&[
                "Lizzy McAlpine",
                "Taylor Mackall",
                "Mason Stoops",
            ]),
            TrackSeed::new("Soldier of the road (feat. Fleet Foxes)", 258)
                .written_by(&["Lizzy McAlpine"]),
            TrackSeed::new("Peach", 196).written_by(&["Lizzy McAlpine", "Taylor Mackall"]),
            TrackSeed::new("Over country", 305).written_by(&["Lizzy McAlpine", "Taylor Mackall"]),
            TrackSeed::new("Two elevens", 235).written_by(&["Lizzy McAlpine"]),
            TrackSeed::new("Our strange ways", 443).written_by(&["Lizzy McAlpine"]),
            TrackSeed::new("Mason's song", 320).popular().written_by(&[
                "Lizzy McAlpine",
                "Taylor Mackall",
                "Mason Stoops",
            ]),
            TrackSeed::new("The crowd", 256).written_by(&["Lizzy McAlpine", "Taylor Mackall"]),
            TrackSeed::new("Angel", 198)
                .popular()
                .written_by(&["Lizzy McAlpine", "Taylor Mackall"]),
        ],
    )
}

fn secret_of_us() -> Collection {
    with_tracks(
        Collection {
            id: "secret-of-us".into(),
            playlist_editable: None,
            playlist_public: None,
            playlist_share_url: None,
            playlist_catalog_id: None,
            kind: CollectionKind::Album,
            explicit_rating: None,
            title: "The Secret of Us".into(),
            artist_id: None,
            artist_credits: Vec::new(),
            subtitle: "Gracie Abrams".into(),
            genre: Some("Pop".into()),
            release_year: Some(2024),
            release_date: Some("June 21, 2024".into()),
            album_details: None,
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
            playlist_editable: None,
            playlist_public: None,
            playlist_share_url: None,
            playlist_catalog_id: None,
            kind: CollectionKind::Album,
            explicit_rating: None,
            title: "Found Heaven".into(),
            artist_id: None,
            artist_credits: Vec::new(),
            subtitle: "Conan Gray".into(),
            genre: Some("Synth-Pop".into()),
            release_year: Some(2024),
            release_date: Some("April 5, 2024".into()),
            album_details: None,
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
            playlist_editable: None,
            playlist_public: None,
            playlist_share_url: None,
            playlist_catalog_id: None,
            kind: CollectionKind::Album,
            explicit_rating: Some(true),
            title: "GUTS".into(),
            artist_id: None,
            artist_credits: Vec::new(),
            subtitle: "Olivia Rodrigo".into(),
            genre: Some("Alternative Rock".into()),
            release_year: Some(2023),
            release_date: Some("September 8, 2023".into()),
            album_details: None,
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
            playlist_editable: Some(true),
            playlist_public: None,
            playlist_share_url: None,
            playlist_catalog_id: None,
            kind: CollectionKind::Playlist,
            explicit_rating: None,
            title: "Late Night Drive".into(),
            artist_id: None,
            artist_credits: Vec::new(),
            subtitle: "Cortland Curated".into(),
            genre: Some("Atmospheric".into()),
            release_year: Some(2026),
            release_date: Some("Updated December 2026".into()),
            album_details: None,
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
    writers: Option<&'a [&'a str]>,
    explicit: bool,
    popular: bool,
}

impl<'a> TrackSeed<'a> {
    fn new(title: &'a str, seconds: u64) -> Self {
        Self {
            title,
            seconds,
            credits: None,
            writers: None,
            explicit: false,
            popular: false,
        }
    }

    fn credited_to(mut self, artist: &'a str, album: &'a str) -> Self {
        self.credits = Some((artist, album));
        self
    }

    fn written_by(mut self, writers: &'a [&'a str]) -> Self {
        self.writers = Some(writers);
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
        "angel" => vec!["Lizzy McAlpine".into()],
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
            let writers = seed.writers.map_or_else(
                || default_writers_for(&collection.id, artist),
                |list| list.iter().map(|w| (*w).into()).collect(),
            );
            Track {
                unavailable: false,
                cloud_upload: false,
                isrc: None,
                web_url: None,
                artist_id: None,
                artist_credits: Vec::new(),
                album_id: None,
                artwork_url: None,
                id: format!("{}-{number}", collection.id),
                number,
                disc_number: None,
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
    let excerpts: &[(&str, &[(u64, &str)])] = &[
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
            "angel-2",
            &[
                (0, "You left your coat across the kitchen chair"),
                (5_100, "And promised you were only passing through"),
                (10_600, "I brewed a second pot before you asked"),
                (16_400, "The kind of habit I keep losing to"),
                (22_200, "Anybody's fool could read the room"),
                (28_100, "See the keys still resting in your hand"),
                (34_500, "I laughed as if the joke were mine to tell"),
                (41_000, "And walked you out before the rain began"),
            ],
        ),
        (
            "angel-3",
            &[
                (0, "Quarters rattling inside the console tray"),
                (5_400, "Soap sliding down the windshield in the sun"),
                (11_200, "The radio went quiet through the foam"),
                (17_100, "A tiny dark room made for only one"),
                (23_300, "You said a fresh start never asks for much"),
                (29_400, "Clean glass and denim folded on the seat"),
                (35_800, "I pulled out onto thirty-second street"),
                (42_100, "And felt the summer loosening its grip"),
            ],
        ),
        (
            "angel-4",
            &[
                (0, "I have a friend who keeps the porch light on"),
                (5_200, "Even when she's driving out of state"),
                (10_800, "She writes the names of rivers on her arm"),
                (16_500, "So nothing good can slip away too late"),
                (22_400, "We sat on folded blankets in the yard"),
                (28_700, "And traded all the versions we outgrew"),
                (35_000, "She never asked me when I'd be alright"),
                (41_600, "She only asked which road I'd rather choose"),
            ],
        ),
        (
            "angel-5",
            &[
                (0, "The moon came up behind the water tower"),
                (5_800, "Pale as a saucer left beside the sink"),
                (12_100, "I watched it cross the skylight in the hall"),
                (18_400, "Too wide awake to settle down and think"),
                (25_000, "Every shadow lengthened on the rug"),
                (31_500, "A quiet tide that never made a sound"),
                (38_200, "By four o'clock the silver turned to gray"),
                (45_000, "And left a softer morning on the ground"),
            ],
        ),
        (
            "angel-6",
            &[
                (0, "I kept the chipped mug at the very back"),
                (4_900, "And all the drafts I never meant to sing"),
                (10_300, "It takes a while to look them in the eye"),
                (15_900, "And call the ugly things by their own names"),
                (21_800, "A crooked seam, a sentence said too fast"),
                (27_600, "The heavy silence sitting in the car"),
                (33_900, "I laid them out across the wooden floor"),
                (40_100, "And wondered how they brought me this far"),
            ],
        ),
        (
            "angel-7",
            &[
                (0, "Two hundred miles of cedar and wet stone"),
                (5_600, "The highway narrows where the valley bends"),
                (11_400, "A second voice comes drifting through the hum"),
                (17_500, "Like lanterns burning at the county's edge"),
                (23_800, "Soldier of the road, put down your pack"),
                (30_100, "The bridge is clear before the weather turns"),
                (36_700, "We'll keep a fire going by the gate"),
                (43_200, "Until the last white mile marker returns"),
            ],
        ),
        (
            "angel-8",
            &[
                (0, "Paper bag still warm from the roadside stand"),
                (4_800, "Late August bruising softly in the bowl"),
                (9_900, "We split the last one leaning on the rail"),
                (15_200, "While crickets tuned the dark along the road"),
                (20_900, "You said the sweetest things are brief by rule"),
                (26_400, "They only stay a week before they're gone"),
                (32_100, "I washed my hands beneath the garden tap"),
                (38_000, "And hummed the tune until the porch went cold"),
            ],
        ),
        (
            "angel-9",
            &[
                (0, "From thirty thousand feet the patchwork fades"),
                (5_700, "Green squares and rivers braided into thread"),
                (11_800, "I pressed my forehead up against the pane"),
                (18_100, "And traced the quiet towns we never saw"),
                (24_600, "Over country, over amber fields"),
                (31_000, "The cabin lights dim down into the blue"),
                (37_400, "Everything I carried in my bag"),
                (43_900, "Feels lighter when the coast comes into view"),
            ],
        ),
        (
            "angel-10",
            &[
                (0, "The dashboard clock blinked twice at eleven-eleven"),
                (5_300, "Before the tunnel took the signal out"),
                (11_000, "I didn't make a wish, I kept my eyes"),
                (16_800, "Fixed on the yellow lines ahead of us"),
                (22_600, "Two elevens on a quiet Tuesday night"),
                (28_500, "A small coincidence that felt like grace"),
                (34_600, "We surfaced to the harbour and the fog"),
                (40_900, "And drove the final mile without a word"),
            ],
        ),
        (
            "angel-11",
            &[
                (0, "We leave the cupboard open by an inch"),
                (6_100, "And talk in shorthand nobody else hears"),
                (12_400, "A stack of unread books beside the bed"),
                (18_900, "The gentle clutter of a couple years"),
                (25_600, "Our strange ways make a map of where we've been"),
                (32_200, "The detours and the dinners after ten"),
                (39_000, "I wouldn't trade the oddness of the house"),
                (45_800, "For any cleaner version of the plan"),
                (52_600, "The kettle whistles softly down the hall"),
                (59_400, "And brings the evening back to where we are"),
            ],
        ),
        (
            "angel-12",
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
            "angel-13",
            &[
                (0, "Every coat shoulder-to-shoulder in the hall"),
                (5_400, "A hundred voices warming up the air"),
                (11_100, "I stood behind the curtain counting four"),
                (16_900, "And heard the quiet settle row by row"),
                (22_800, "The crowd becomes a single steady breath"),
                (28_900, "When the first chord rings out across the floor"),
                (35_200, "Strange how a room of strangers holds you up"),
                (41_600, "And sends you back out lighter than before"),
            ],
        ),
        (
            "angel-14",
            &[
                (0, "No wings, just patience sitting by the door"),
                (5_200, "A hand that steadies mine without a sound"),
                (10_700, "The house goes still once everyone's asleep"),
                (16_300, "And leaves a softer circle on the ground"),
                (22_100, "If there's an angel watching from the stairs"),
                (28_000, "She knows the quiet way to let me be"),
                (34_200, "I turn the lamp down low beside the wall"),
                (40_400, "And let the last note fade into the dark"),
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
        .iter()
        .map(|(track_id, lines)| {
            let lyrics = lines
                .iter()
                .enumerate()
                .map(|(index, &(start_ms, text))| {
                    let end_ms = lines.get(index + 1).map_or(60_000, |line| line.0);
                    LyricLine {
                        untimed: false,
                        spatial_offset_ms: None,
                        start: Duration::from_millis(start_ms),
                        end: Some(Duration::from_millis(end_ms)),
                        text: text.into(),
                        spans: Vec::new(),
                        vocalist: crate::LyricVocalist::Primary,
                        background: Vec::new(),
                        romanization: None,
                        translation: None,
                    }
                })
                .collect();
            ((*track_id).into(), lyrics)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_collection_track_counts() {
        let library = sample_library();
        let expected = [
            ("angel", 14),
            ("secret-of-us", 6),
            ("found-heaven", 5),
            ("guts", 5),
            ("late-night-drive", 6),
        ];
        assert_eq!(library.collections().len(), expected.len());
        assert_eq!(library.default_collection().id, "angel");

        for (collection, (id, track_count)) in library.collections().iter().zip(expected) {
            assert_eq!(collection.id, id);
            assert_eq!(collection.tracks.len(), track_count);
        }
    }

    #[test]
    fn default_playback_tracks_have_ordered_synced_lyrics() {
        let library = sample_library();
        for track in library
            .collections()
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
        assert!(provider.fetch_lyrics("secret-of-us-2").unwrap().is_empty());
        assert!(matches!(
            provider.fetch_collection("unknown"),
            Err(CoreError::NotFound(id)) if id == "unknown"
        ));
        assert!(matches!(
            provider.fetch_lyrics("unknown"),
            Err(CoreError::NotFound(id)) if id == "unknown"
        ));
    }

    #[test]
    fn sample_library_includes_lizzy_mcalpine_artist_profile() {
        let library = sample_library();
        let artist = library
            .artist_by_name("Lizzy McAlpine")
            .expect("Lizzy McAlpine artist fixture");
        assert_eq!(artist.id, "lizzy-mcalpine");
        assert_eq!(artist.birth_date.as_deref(), Some("Sep 21, 1999"));
        assert_eq!(artist.latest_release.as_ref().unwrap().title, "Angel");
        assert!(artist.top_songs.len() >= 6);
        assert_eq!(artist.albums.len(), 4);
        assert_eq!(artist.singles_and_eps.len(), 1);
        assert_eq!(
            artist.singles_and_eps[0].id,
            "when-the-world-stopped-moving"
        );
    }
}
