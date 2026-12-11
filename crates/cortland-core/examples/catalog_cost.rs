//! Run with cargo run --release -p cortland-core --example catalog_cost
use cortland_core::{CatalogCache, CollectionKind, sample_library};
use std::{hint::black_box, time::Instant};

fn main() {
    let sample = sample_library();
    let artists = (0..10_000)
        .map(|i| {
            let mut artist = sample.default_artist().clone();
            artist.id = i.to_string();
            artist.name = format!("Artist {i:05}");
            artist
        })
        .collect();
    let names: Vec<_> = (0..10_000).map(|i| format!("ARTIST {i:05}")).collect();
    let mut album = sample.default_collection().clone();
    album.kind = CollectionKind::Album;
    album.tracks.truncate(1);
    album.tracks[0].album_id = None;
    let albums: Vec<_> = (0..2100)
        .map(|i| {
            let mut item = album.clone();
            item.id = format!("album-{i}");
            item.title = item.id.clone();
            item.tracks[0].id = format!("song-{i}");
            item
        })
        .collect();
    let mut library = CatalogCache::new(albums[..2000].to_vec(), artists, Default::default());
    let start = Instant::now();
    black_box(library.artist_by_name(&names[0]));
    println!("first artist lookup {:?}", start.elapsed());
    let start = Instant::now();
    for (i, name) in names.iter().enumerate() {
        assert_eq!(
            black_box(library.artist_by_name(black_box(name)))
                .unwrap()
                .id,
            library.artists()[i].id
        );
    }
    println!("10k artist lookups {:?}", start.elapsed());
    let query = &albums[1999].tracks[0];
    black_box(library.album_for_track(query));
    let additions = albums[2000..].to_vec();
    let start = Instant::now();
    for item in additions {
        library.upsert_collection(item, false);
        assert_eq!(
            black_box(library.album_for_track(black_box(query)))
                .unwrap()
                .id,
            "album-1999"
        );
    }
    println!(
        "100 alternating album inserts and lookups {:?}",
        start.elapsed()
    );
}
