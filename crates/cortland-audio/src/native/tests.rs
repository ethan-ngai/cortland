use super::*;

#[cfg(all(unix, legacy_account))]
#[test]
fn missing_runtime_account_notifies_an_idle_player_without_playback() {
    use std::os::unix::fs::PermissionsExt;
    let root = std::env::temp_dir().join(format!("cortland-idle-auth-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let helper = root.join("helper");
    std::fs::write(
        &helper,
        r#"#!/bin/sh
echo '{"event":"authResult","reason":"no_cached_account"}'
"#,
    )
    .unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(root.join("DEVELOPER_TOKEN"), "fixture").unwrap();
    std::fs::write(root.join("MUSIC_TOKEN"), "fixture").unwrap();
    let config =
        StreamConfig::for_desktop(helper, root.clone(), root.clone(), Some("us".into())).unwrap();
    let mut engine = NativePlaybackEngine::stream(config).unwrap();
    let (send, recv) = mpsc::channel();
    assert!(engine.notify_on_state_change(Box::new(move || {
        let _ = send.send(());
    })));
    let notified = recv.recv_timeout(Duration::from_secs(5));
    std::fs::remove_dir_all(root).unwrap();
    notified.expect("startup auth failure must wake the player");
    assert!(matches!(engine.refresh(), Err(CoreError::AuthRequired(_))));
    assert!(engine.refresh().unwrap().current_track_id.is_none());
}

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

struct FixtureSource;

impl MediaSource for FixtureSource {
    fn resolve(&self, id: &str, preference: PlaybackPreference) -> CoreResult<PathBuf> {
        assert_eq!(id, "example");
        assert_eq!(preference, PlaybackPreference::DolbyAtmos);
        Ok(alac_fixture().to_owned())
    }
}

#[test]
fn mismatched_rendition_is_rejected_before_opening_audio_output() {
    let mut engine = NativePlaybackEngine::new(FixtureSource).unwrap();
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
fn worker_exit_unblocks_the_shared_reply_receiver() {
    struct PanickingSource;
    impl MediaSource for PanickingSource {
        fn resolve(&self, _: &str, _: PlaybackPreference) -> CoreResult<PathBuf> {
            panic!("fixture worker stopped");
        }
    }

    let (done, result) = mpsc::channel();
    thread::spawn(move || {
        let mut engine = NativePlaybackEngine::new(PanickingSource).unwrap();
        assert!(engine.play_track("fixture").is_err());
        assert!(engine.refresh().is_err());
        done.send(()).unwrap();
    });
    result.recv_timeout(Duration::from_secs(1)).unwrap();
}

#[test]
fn stream_open_wakes_after_publishing_result_and_closing_channel() {
    let (wake_sender, work) = mpsc::channel();
    let wake_sender = Arc::new(wake_sender);
    let (sender, events) = mpsc::sync_channel(1);
    let notify =
        streaming::StreamEventSender::new(sender, WorkerWake(Arc::downgrade(&wake_sender)));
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
        streaming::StreamEventSender::new(sender, WorkerWake(Arc::downgrade(&wake_sender)));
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

#[test]
fn prepared_handoff_wakes_worker_before_producer_waits_for_playhead() {
    let (wake_sender, work) = mpsc::channel();
    let wake_sender = Arc::new(wake_sender);
    let (sender, events) = mpsc::sync_channel(1);
    let notify =
        streaming::StreamEventSender::new(sender, WorkerWake(Arc::downgrade(&wake_sender)));
    let producer = thread::spawn(move || {
        let (playhead, position) = mpsc::sync_channel(1);
        notify.send(Ok(StreamEvent::Prepared(playhead))).unwrap();
        assert_eq!(position.recv().unwrap(), Duration::from_secs(12));
        notify
            .send(Err(CoreError::Playback("replacement failed".into())))
            .unwrap();
    });

    assert!(matches!(
        work.recv_timeout(Duration::from_secs(1)),
        Ok(Wake::StreamOpened)
    ));
    let Ok(Ok(StreamEvent::Prepared(playhead))) = events.try_recv() else {
        panic!("prepared handoff must be published before waking");
    };
    playhead.send(Duration::from_secs(12)).unwrap();
    assert!(matches!(
        work.recv_timeout(Duration::from_secs(1)),
        Ok(Wake::StreamOpened)
    ));
    assert!(matches!(events.try_recv(), Ok(Err(CoreError::Playback(_)))));
    producer.join().unwrap();
}

#[test]
fn source_format_distinguishes_shared_pcm_and_binaural_atmos() {
    let mut session = worker_in_handoff(false).session.unwrap();
    let renderer = |session: &Session| {
        serde_json::to_value(SourceFormat::from(session)).unwrap()["renderer"].clone()
    };
    assert_eq!(renderer(&session), "sharedPcm");
    session.format.quality = Some(AudioQuality::DolbyAtmos);
    assert_eq!(renderer(&session), "openJocBinaural");
}

fn worker_in_handoff(drain: bool) -> Worker {
    let format = StreamFormat {
        sample_rate: 48_000,
        channels: 2,
        duration: Duration::from_secs(2),
        quality: None,
    };
    Worker {
        source: Source::Local(Box::new(FixtureSource)),
        wake: WorkerWake::default(),
        state: PlaybackState {
            position: Duration::from_secs(1),
            is_playing: true,
            ..PlaybackState::default()
        },
        session: Some(Session {
            decoder: SessionDecoder::Handoff { drain },
            format,
            sound_check_gain: 1.0,
            output: output::output_with_played_frames(format, 1_536),
            start: Duration::from_secs(1),
            submitted_frames: 1_536,
            eof: false,
            waiting_for_audio: false,
            pending: Vec::new(),
            offset: 0,
            converter: None,
        }),
        reusable_pcm: None,
        #[cfg(target_os = "macos")]
        reusable_spatial: None,
        reusable_converter: None,
        local_path: None,
        opening: None,
        next_track: None,
        switching: None,
        play_when_ready: true,
        preference: PlaybackPreference::Automatic,
        settings: None,
        output_settings: Default::default(),
        active_selection: None,
        fault: None,
    }
}

#[test]
fn catalog_quality_changes_keep_the_current_upload() {
    let config = StreamConfig::uploads(Arc::new(cortland_apple::StaticTokenProvider::new(
        String::new(),
        None,
    )));
    let mut worker = worker_in_handoff(false);
    worker.source = Source::Streaming(Box::new(config.clone()));
    worker.state.current_track_id = Some("i.example".into());
    let active = config.exact(PlaybackPreference::Stereo);
    let next = config.exact(PlaybackPreference::DolbyAtmos);
    worker.active_selection = Some(active);
    assert!(!active.keeps_stream(next, None));
    worker
        .switch_settings(&config, "i.example".into(), active, next)
        .unwrap();
    assert!(worker.active_selection == Some(next));
    assert!(worker.opening.is_none() && worker.switching.is_none());
    assert!(worker.session.is_some());
    assert_eq!(worker.state.position, Duration::from_secs(1));
}

#[test]
fn refresh_samples_playing_pcm_between_refill_iterations() {
    let mut worker = worker_in_handoff(true);
    worker.handle(Command::Refresh).unwrap();
    assert_eq!(worker.state.position, Duration::from_millis(1_032));
}

#[test]
fn resume_during_paused_handoff_keeps_the_old_output_paused() {
    let mut worker = worker_in_handoff(false);
    worker.state.is_playing = false;
    let old = &mut worker.session.as_mut().unwrap().output;
    old.set_gain(1.0);
    old.push(&mut [0.5; 512]).unwrap();

    worker.handle(Command::Resume).unwrap();
    assert!(worker.state.is_playing);
    assert!(worker.state.is_buffering);
    worker.pump_session().unwrap();
    assert!(worker.state.is_buffering);

    let old = &worker.session.as_ref().unwrap().output;
    let mut samples = [1.0; 512];
    old.render_pcm(&mut samples);
    assert_eq!(samples, [0.0; 512]);
    assert_eq!(old.played_frames(), 1_536);
    assert_eq!(old.queued_frames(), 256);
}

#[test]
fn pause_and_resume_update_buffering_while_a_stream_opens() {
    let mut worker = worker_in_handoff(false);
    worker.session = None;
    worker.opening = Some(StreamReader::test_packets().0);
    worker.state.is_playing = false;
    worker.state.is_buffering = true;

    worker.handle(Command::Pause).unwrap();
    assert!(!worker.state.is_buffering);
    assert!(!worker.play_when_ready);

    worker.handle(Command::Resume).unwrap();
    assert!(worker.state.is_buffering);
    assert!(!worker.state.is_playing);
    assert!(worker.play_when_ready);
}

#[test]
fn playback_failure_saves_the_rendered_position_and_local_path() {
    let mut worker = worker_in_handoff(true);
    let path = alac_fixture().to_path_buf();
    worker.local_path = Some(path.clone());
    worker.fail_playback(CoreError::Playback("fixture device failure".into()));

    assert_eq!(worker.state.position, Duration::from_millis(1_032));
    assert_eq!(worker.local_path, Some(path));
    assert!(worker.session.is_none());
    assert!(!worker.state.is_playing);
    assert!(!worker.play_when_ready);
}

#[test]
fn streaming_output_waits_for_reserve_and_plays_a_short_final_packet() {
    let format = StreamFormat {
        sample_rate: 8_000,
        channels: 1,
        duration: Duration::from_secs(1),
        quality: None,
    };
    let (reader, packets) = StreamReader::test_packets();
    let mut session = Session {
        decoder: SessionDecoder::Streaming(reader),
        format,
        output: output::output_with_played_frames(format, 0),
        sound_check_gain: 1.0,
        start: Duration::ZERO,
        submitted_frames: 0,
        eof: false,
        waiting_for_audio: true,
        pending: Vec::new(),
        offset: 0,
        converter: None,
    };
    session.output.set_gain(1.0);
    let packet = |frames| Ok(streaming::Packet::Audio(vec![0.5; frames]));
    let mut samples = [1.0; 2_000];

    packets.send(packet(250)).unwrap();
    session.refill_playing().unwrap();
    session.output.render_pcm(&mut samples);
    assert!(session.waiting_for_audio);
    assert_eq!(samples, [0.0; 2_000]);

    packets.send(packet(1_750)).unwrap();
    session.refill_playing().unwrap();
    session.output.render_pcm(&mut samples);
    assert!(!session.waiting_for_audio);
    assert_eq!(samples, [0.5; 2_000]);

    packets.send(packet(250)).unwrap();
    session.refill_playing().unwrap();
    session.output.render_pcm(&mut samples);
    assert!(session.waiting_for_audio);
    assert_eq!(samples, [0.0; 2_000]);

    packets.send(Ok(streaming::Packet::End)).unwrap();
    session.refill_playing().unwrap();
    session.output.render_pcm(&mut samples[..250]);
    assert!(!session.waiting_for_audio);
    assert_eq!(samples[..250], [0.5; 250]);
}

#[test]
fn streaming_refills_more_often_only_while_tracks_can_join() {
    let mut worker = worker_in_handoff(false);
    let session = worker.session.as_mut().unwrap();
    session.decoder = SessionDecoder::Streaming(StreamReader::test_packets().0);
    session.format.duration = Duration::from_secs(60);
    session.output.resume().unwrap();
    session.output.push(&mut vec![0.; 96_000]).unwrap();
    session.output.render_pcm(&mut [0.; 1024]);
    assert_eq!(
        worker.refill_interval(),
        Some(MAX_STREAMING_REFILL_INTERVAL)
    );

    worker.next_track = Some(PreparedNextTrack {
        transition: transition::Transition::new(12),
        id: "next".into(),
        selection: streaming::Selection::test_stereo(),
        reader: StreamReader::test_packets().0,
    });
    assert_eq!(
        worker.refill_interval(),
        Some(MAX_STREAMING_REFILL_INTERVAL)
    );
    worker.session.as_mut().unwrap().start = Duration::from_secs(44);
    assert_eq!(worker.refill_interval(), Some(JOIN_REFILL_INTERVAL));
}

#[test]
fn unavailable_next_stream_does_not_interrupt_the_current_song() {
    for seconds in [0, 5] {
        let mut worker = worker_in_handoff(true);
        worker.state.current_track_id = Some("current".into());
        let session = worker.session.as_mut().unwrap();
        let (reader, packets) = StreamReader::test_packets();
        session.decoder = SessionDecoder::Streaming(reader);
        session.output.set_gain(1.);
        packets
            .send(Ok(streaming::Packet::Audio(vec![0.25; 24_000])))
            .unwrap();
        // The next producer has exited without sending readiness.
        worker.next_track = Some(PreparedNextTrack {
            transition: transition::Transition::new(seconds),
            id: "unavailable".into(),
            selection: streaming::Selection::test_stereo(),
            reader: StreamReader::test_packets().0,
        });
        worker.pump().unwrap();
        assert!(worker.next_track.is_none());
        assert!(worker.fault.is_none());
        assert!(worker.state.is_playing);
        assert_eq!(worker.state.current_track_id.as_deref(), Some("current"));
        let mut samples = [0.; 128];
        worker
            .session
            .as_mut()
            .unwrap()
            .output
            .render_pcm(&mut samples);
        assert_eq!(samples, [0.25; 128]);
    }
}

#[test]
fn interrupted_stream_keeps_the_rendered_position_and_reports_one_fault() {
    let mut worker = worker_in_handoff(true);
    worker.state.current_track_id = Some("current".into());
    let (reader, packets) = StreamReader::test_packets();
    worker.session.as_mut().unwrap().decoder = SessionDecoder::Streaming(reader);
    packets
        .send(Err(CoreError::Network("fixture reset".into())))
        .unwrap();
    let error = worker.pump().unwrap_err();
    worker.fail_playback(error);
    assert_eq!(worker.state.current_track_id.as_deref(), Some("current"));
    assert_eq!(worker.state.position, Duration::from_millis(1032));
    assert!(!worker.state.finished);
    assert!(!worker.state.is_playing);
    assert!(!worker.state.is_buffering);
    assert!(matches!(
        worker.handle(Command::Refresh),
        Err(CoreError::Network(_))
    ));
    worker.handle(Command::Refresh).unwrap();
}
