use super::*;

const FIRST_PACKET_FRAME: [f32; 2] = [0.125, -0.25];
const SECOND_PACKET_FRAME: [f32; 2] = [-0.5, 0.625];
const PACKET_FRAMES: usize = 4096;

fn alac_fixture() -> &'static Path {
    // Pipe 4096 little-endian i16 stereo copies of each frame (4096, -8192)
    // and (-16384, 20480) into:
    // ffmpeg -f s16le -ar 48000 -ac 2 -i pipe: -map_metadata -1 \
    //   -fflags +bitexact -flags:a +bitexact -c:a alac stereo.alac.m4a
    let relative = Path::new("src/native/testdata/stereo.alac.m4a");
    // Cargo runs unit tests from the crate root, including when reusing build outputs.
    if relative.is_file() {
        return relative;
    }
    Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/native/testdata/stereo.alac.m4a"
    ))
}

#[test]
fn alac_preserves_source_quality_and_decodes_exact_pcm() {
    let mut decoder = Decoder::open(alac_fixture()).unwrap();
    let format = decoder.format();
    assert_eq!(format.sample_rate, 48_000);
    assert_eq!(format.channels, 2);
    assert_eq!(format.duration.as_micros(), 170_666);
    assert_eq!(
        format.quality,
        Some(AudioQuality::Lossless {
            sample_rate_hz: Some(48_000),
            bit_depth: Some(16),
        })
    );
    assert_eq!(
        decoder.read().unwrap().unwrap(),
        FIRST_PACKET_FRAME.repeat(PACKET_FRAMES)
    );
    assert_eq!(
        decoder.read().unwrap().unwrap(),
        SECOND_PACKET_FRAME.repeat(PACKET_FRAMES)
    );
    assert!(decoder.read().unwrap().is_none());
}

#[test]
fn alac_seek_trims_to_frame_and_allows_seeking_backward_after_eof() {
    let mut decoder = Decoder::open(alac_fixture()).unwrap();

    decoder.seek(Duration::from_millis(100)).unwrap();
    assert_eq!(
        decoder.read().unwrap().unwrap(),
        SECOND_PACKET_FRAME.repeat(8192 - 4800)
    );
    assert!(decoder.read().unwrap().is_none());

    decoder.seek(Duration::from_millis(10)).unwrap();
    assert_eq!(
        decoder.read().unwrap().unwrap(),
        FIRST_PACKET_FRAME.repeat(PACKET_FRAMES - 480)
    );
    assert_eq!(
        decoder.read().unwrap().unwrap(),
        SECOND_PACKET_FRAME.repeat(PACKET_FRAMES)
    );
}

#[test]
fn mismatched_rendition_is_rejected_before_opening_audio_output() {
    struct MismatchedSource;

    impl MediaSource for MismatchedSource {
        fn resolve(&self, id: &str, preference: PlaybackPreference) -> CoreResult<PathBuf> {
            assert_eq!(id, "example");
            assert_eq!(preference, PlaybackPreference::DolbyAtmos);
            Ok(alac_fixture().to_owned())
        }
    }

    let mut engine = NativePlaybackEngine::new(MismatchedSource).unwrap();
    engine
        .set_preference(PlaybackPreference::DolbyAtmos)
        .unwrap();
    assert!(matches!(
        engine.play_track("example"),
        Err(CoreError::Unavailable("Requested audio quality"))
    ));
    let state = engine.refresh().unwrap();
    assert_eq!(state.current_track_id, None);
    assert_eq!(state.active_quality, None);
    assert!(!state.is_playing);
}

#[test]
fn stream_open_wakes_after_publishing_result_and_closing_channel() {
    let (wake_sender, work) = mpsc::channel();
    let wake_sender = Arc::new(wake_sender);
    let (sender, events) = mpsc::sync_channel(1);
    let notify =
        streaming::StreamEventSender::new(sender, Some(WorkerWake(Arc::downgrade(&wake_sender))));
    let producer = thread::spawn(move || {
        notify
            .send(Err(CoreError::Playback("fixture failed".into())))
            .unwrap();
    });

    assert!(matches!(
        work.recv_timeout(Duration::from_secs(1)),
        Ok(Wake::StreamOpened)
    ));
    assert!(
        matches!(events.try_recv(), Ok(Err(CoreError::Playback(message))) if message == "fixture failed")
    );
    assert!(matches!(
        events.try_recv(),
        Err(mpsc::TryRecvError::Disconnected)
    ));
    producer.join().unwrap();
}

#[test]
fn stream_open_wakes_on_unwind_before_publishing_a_result() {
    let (wake_sender, work) = mpsc::channel();
    let wake_sender = Arc::new(wake_sender);
    let (sender, events) = mpsc::sync_channel(1);
    let notify =
        streaming::StreamEventSender::new(sender, Some(WorkerWake(Arc::downgrade(&wake_sender))));
    let producer = thread::spawn(move || {
        let _notify = notify;
        panic!("fixture producer stopped");
    });

    assert!(matches!(
        work.recv_timeout(Duration::from_secs(1)),
        Ok(Wake::StreamOpened)
    ));
    assert!(matches!(
        events.try_recv(),
        Err(mpsc::TryRecvError::Disconnected)
    ));
    assert!(producer.join().is_err());
}
