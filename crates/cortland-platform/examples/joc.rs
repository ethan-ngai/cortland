//! Main-thread macOS device check. No subscription or private codec registration.
//! Set CORTLAND_TEST_JOC to OpenJOC's 48 kHz timestamps.ec3 fixture.
#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("This device check requires macOS.");
}

#[cfg(target_os = "macos")]
fn main() {
    use cortland_platform::spatial::{JOC_48KHZ, Renderer, has_joc_decoder, prepare_joc_decoder};
    use std::time::{Duration, Instant};

    let input = std::env::var_os("CORTLAND_TEST_JOC").expect("Set CORTLAND_TEST_JOC");
    let packets = std::fs::read(input).expect("read timestamps.ec3");
    assert_eq!(packets.len(), 6 * 4096);
    let cold = !has_joc_decoder();
    let started = Instant::now();
    assert!(prepare_joc_decoder(), "JOC is unavailable on this system");
    eprintln!("cold = {cold}, decoder ready after {:?}", started.elapsed());
    assert!(prepare_joc_decoder());
    // The player and temporary format description have already been dropped.
    std::thread::spawn(move || {
        let mut renderer = Renderer::open(JOC_48KHZ, 48000, 0.).expect("audio output");
        assert!(
            renderer.decodes_joc(),
            "EC-3 fallback would discard objects"
        );
        for _ in 0..3 {
            let mut input = packets
                .as_chunks::<4096>()
                .0
                .iter()
                .cycle()
                .take(80)
                .enumerate();
            let sent = std::cell::Cell::new(0);
            let mut supply = |limit| {
                for _ in 0..limit {
                    if !renderer.ready() {
                        break;
                    }
                    let Some((i, packet)) = input.next() else {
                        break;
                    };
                    renderer
                        .enqueue(packet, 1536, i as i64 * 1536, 0, 0)
                        .unwrap();
                    sent.set(i + 1);
                }
            };
            // Start with 512 ms, then keep filling while the renderer accepts packets.
            supply(16);
            let started = Instant::now();
            renderer.set_rate(1., None);

            while renderer.position() < 4800 {
                supply(32);
                assert!(!renderer.queue_was_flushed(), "automatic queue flush");
                assert_eq!(renderer.failure(), None);
                assert!(
                    renderer.advancing(sent.get() as i64 * 1536)
                        && started.elapsed() < Duration::from_secs(5),
                    "renderer stalled at {} ready={} sent={}",
                    renderer.position(),
                    renderer.ready(),
                    sent.get()
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            eprintln!("ec+3 clock reached 100 ms after {:?}", started.elapsed());
            renderer.set_rate(0., None);
            let paused = renderer.position();
            std::thread::sleep(Duration::from_millis(30));
            assert_eq!(renderer.position(), paused);
            renderer.reset(0.);
            assert_eq!(renderer.position(), 0);
            assert_eq!(renderer.failure(), None);
        }
    })
    .join()
    .unwrap();
}
