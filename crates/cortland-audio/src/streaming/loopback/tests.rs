use super::*;

const SONG: &str = "1001";
const OTHER: &str = "1002";
const SIZE: usize = 256 * 1024;

fn fixture() -> Fixture {
    Fixture::new(Asset::small(6, SIZE))
}

fn play_through(reader: &mut StreamReader) -> Vec<f32> {
    let mut pcm = first_audio(reader);
    pcm.extend(drain(reader).unwrap());
    pcm
}

#[test]
fn each_segment_is_requested_once_and_decodes_to_the_source() {
    let fixture = fixture();
    let mut reader = fixture.play(SONG);
    assert!(play_through(&mut reader) == fixture.asset.pcm);
    let segments = fixture.script.segments();
    assert_eq!(segments.len(), 6, "{segments:?}");
    assert!(segments.iter().all(|segment| segment.complete));
}

#[test]
fn seeking_and_repeating_reuse_the_original_encrypted_bytes() {
    let fixture = fixture();
    let mut reader = fixture.play(SONG);
    play_through(&mut reader);
    fixture.script.take_served();

    // The repeat opens before the first pass ends, with its own decoder.
    let mut repeat = fixture.open(SONG, StreamStartMode::Next, Some(&reader));
    assert!(play_through(&mut repeat) == fixture.asset.pcm);
    let middle = fixture.asset.segments[0].1;
    let mut reader = fixture.seek(SONG, repeat, middle);
    let tail = play_through(&mut reader);
    assert!(fixture.asset.pcm.ends_with(&tail));
    assert!(tail.len() > fixture.asset.pcm.len() / 2);
    assert!(fixture.script.take_served().is_empty());
}

#[test]
fn a_skip_stops_the_unfinished_download() {
    let fixture = fixture();
    fixture.script.bandwidth.store(1 << 20, Ordering::Relaxed);
    let mut reader = fixture.play(SONG);
    first_audio(&mut reader);
    drop(reader);
    wait_until("the abandoned response closes", || {
        fixture.script.held.load(Ordering::Relaxed) == 0
    });
    let segments = fixture.script.segments();
    assert!(segments[0].complete);
    assert!(
        segments[1..].iter().all(|segment| segment.sent < SIZE / 2),
        "{segments:?}"
    );
}

#[test]
fn a_skip_releases_a_stalled_connection_and_starts_the_next_track() {
    let fixture = fixture();
    let mut reader = fixture.play(SONG);
    first_audio(&mut reader);
    fixture
        .script
        .stall_after
        .store(16 * 1024, Ordering::Relaxed);
    let reader = {
        drop(reader);
        fixture.play(OTHER)
    };
    wait_until("the opening request stalls", || {
        fixture.script.held.load(Ordering::Relaxed) > 0
    });
    fixture.script.stall_after.store(0, Ordering::Relaxed);
    drop(reader);
    let released = Instant::now();
    wait_until("stalled responses close", || {
        fixture.script.held.load(Ordering::Relaxed) == 0
    });
    assert!(released.elapsed() < Duration::from_secs(2));
    assert!(play_through(&mut fixture.play("1003")) == fixture.asset.pcm);
}

#[test]
fn a_seek_takes_over_the_download_already_in_progress() {
    let fixture = fixture();
    let mut reader = fixture.play(SONG);
    first_audio(&mut reader);
    drop(reader);
    fixture.script.take_served();

    fixture.script.bandwidth.store(2 << 20, Ordering::Relaxed);
    let mut reader = fixture.play(OTHER);
    first_audio(&mut reader);
    wait_until("lookahead starts", || {
        fixture.script.held.load(Ordering::Relaxed) > 0
    });
    let second = fixture.asset.segments[0].1 + 0.01;
    let mut reader = fixture.seek(OTHER, reader, second);
    first_audio(&mut reader);
    let offset = fixture.asset.segments[1].0.start;
    let requests: Vec<_> = fixture
        .script
        .segments()
        .into_iter()
        .filter(|segment| segment.path.contains(OTHER) && segment.offset == offset)
        .collect();
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert!(requests[0].complete);
}

#[test]
fn a_skip_joins_a_prefetch_and_overlaps_its_key() {
    let fixture = fixture();
    fixture.set_key_latency(100);
    fixture.script.bandwidth.store(2 << 20, Ordering::Relaxed);
    fixture.config.prefetch(SONG, lossless());
    wait_until("the opening segment starts", || {
        fixture.script.served.lock().unwrap().len() >= 3
            && fixture.script.held.load(Ordering::Relaxed) > 0
    });
    let mut reader = fixture.play(SONG);
    first_audio(&mut reader);
    assert_eq!(fixture.keys.opened.load(Ordering::Relaxed), 1);
    let served = fixture.script.take_served();
    let opening = fixture.asset.segments[0].0.start;
    for matches in [
        |served: &Served, _| served.path.starts_with("/v1/"),
        |served: &Served, _| served.path.starts_with("/playlist/"),
        |served: &Served, opening| served.offset == opening,
    ] as [fn(&Served, usize) -> bool; 3]
    {
        let count = served
            .iter()
            .filter(|entry| matches(entry, opening))
            .count();
        assert_eq!(count, 1, "{served:?}");
    }
}

#[test]
fn a_skip_racing_slow_playlists_downloads_the_opening_once() {
    for lead in [0, 80, 140, 200] {
        let fixture = fixture();
        fixture.script.latency_ms.store(60, Ordering::Relaxed);
        fixture.config.prefetch(SONG, lossless());
        thread::sleep(Duration::from_millis(lead));
        let mut reader = fixture.play(SONG);
        assert!(play_through(&mut reader) == fixture.asset.pcm);
        let opening = fixture.asset.segments[0].0.start;
        let requests = fixture
            .script
            .segments()
            .iter()
            .filter(|segment| segment.offset == opening)
            .count();
        assert_eq!(requests, 1, "lead {lead} ms");
    }
}

#[test]
fn a_stalled_prefetch_is_overtaken_and_released() {
    let fixture = fixture();
    fixture
        .script
        .stall_after
        .store(16 * 1024, Ordering::Relaxed);
    fixture.config.prefetch(SONG, lossless());
    wait_until("the prefetch stalls", || {
        fixture.script.held.load(Ordering::Relaxed) > 0
            && fixture.script.served.lock().unwrap().len() >= 4
    });
    fixture.script.stall_after.store(0, Ordering::Relaxed);
    let started = Instant::now();
    let mut reader = fixture.play(SONG);
    first_audio(&mut reader);
    assert!(started.elapsed() < Duration::from_secs(2));
    wait_until("the prefetch lets go", || {
        fixture.script.held.load(Ordering::Relaxed) == 0
    });
}

#[test]
fn a_retained_track_renews_expired_urls_without_repeating_audio() {
    let fixture = fixture();
    let mut reader = fixture.play(SONG);
    play_through(&mut reader);
    let media = reader.prepared.get().unwrap();
    media.segments.keep_opening();
    fixture.config.retain_track(SONG, &reader);
    drop(reader);
    fixture.script.take_served();

    fixture.script.signature.store(7, Ordering::Relaxed);
    assert!(play_through(&mut fixture.play(SONG)) == fixture.asset.pcm);
    let playlists = fixture
        .script
        .take_served()
        .iter()
        .filter(|entry| entry.path.starts_with("/playlist/"))
        .count();
    assert_eq!(playlists, 1);
}

#[test]
fn retained_tracks_share_one_byte_budget_and_keep_their_openings() {
    // Two of these tracks exceed the budget together.
    let fixture = Fixture::new(Asset::small(5, 3 * 1024 * 1024));
    for song in ["1", "2", "3"] {
        let mut reader = fixture.play(song);
        play_through(&mut reader);
        fixture.config.retain_track(song, &reader);
    }
    {
        let cache = fixture.config.prefetch.lock().unwrap();
        let sizes: Vec<_> = cache
            .entries
            .iter()
            .map(|entry| entry.media.segments.cached_bytes() / (3 * 1024 * 1024))
            .collect();
        assert_eq!(sizes, [1, 1, 5]);
        assert!(cache.entries[0].media.decoder.lock().unwrap().is_none());
    }
    fixture.script.take_served();
    first_audio(&mut fixture.play("1"));
    let opening = fixture.asset.segments[0].0.start;
    assert!(
        fixture
            .script
            .segments()
            .iter()
            .all(|segment| segment.offset > opening)
    );
}

#[test]
fn audio_starts_before_a_fast_opening_segment_finishes() {
    let fixture = Fixture::new(Asset::spread(3, SIZE));
    // 32 times faster than the audio needs.
    let rate = SIZE as f64 / fixture.asset.segments[0].1;
    fixture
        .script
        .bandwidth
        .store((rate * 32.0) as u64, Ordering::Relaxed);
    let mut reader = fixture.play(SONG);
    let mut pcm = first_audio(&mut reader);
    assert!(fixture.script.segments().is_empty(), "waited for the end");
    pcm.extend(drain(&mut reader).unwrap());
    assert!(pcm == fixture.asset.pcm);
    assert_eq!(fixture.script.segments().len(), 3);
}

#[test]
fn lookahead_follows_the_opening_segment_without_waiting_for_output() {
    let fixture = Fixture::new(Asset::spread(3, SIZE * 2));
    fixture.script.bandwidth.store(4 << 20, Ordering::Relaxed);
    let mut reader = fixture.play(SONG);
    // Nothing reads the bounded packet queue after this.
    first_audio(&mut reader);
    assert!(fixture.script.segments().is_empty());
    wait_until("lookahead finishes", || {
        fixture.script.segments().len() == 2
    });
    let segments = fixture.script.segments();
    assert!(segments[0].offset < segments[1].offset);
}

#[test]
fn audio_waits_for_the_whole_opening_segment_on_a_slow_link() {
    let fixture = Fixture::new(Asset::spread(2, SIZE));
    let rate = SIZE as f64 / fixture.asset.segments[0].1;
    fixture
        .script
        .bandwidth
        .store((rate * 2.0) as u64, Ordering::Relaxed);
    let mut reader = fixture.play(SONG);
    first_audio(&mut reader);
    assert!(fixture.script.segments()[0].complete);
}

#[test]
fn an_opening_segment_cut_short_resumes_without_repeating_audio() {
    let fixture = Fixture::new(Asset::spread(3, SIZE));
    let rate = SIZE as f64 / fixture.asset.segments[0].1;
    fixture
        .script
        .bandwidth
        .store((rate * 32.0) as u64, Ordering::Relaxed);
    fixture.script.cut_after.store(SIZE / 2, Ordering::Relaxed);
    let mut reader = fixture.play(SONG);
    let mut pcm = first_audio(&mut reader);
    pcm.extend(drain(&mut reader).unwrap());
    assert!(pcm == fixture.asset.pcm);
    let segments = fixture.script.segments();
    assert!(!segments[0].complete);
    assert_eq!(segments.len(), 4);
}
