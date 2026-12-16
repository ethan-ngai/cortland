//! Exercise late JOC preparation on GPUI's real main loop without an account,
//! window or audio output. Run in a fresh process to test cold registration.
#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("This check requires macOS.");
}

#[cfg(target_os = "macos")]
#[path = "../src/spatial.rs"]
mod spatial;

#[cfg(target_os = "macos")]
fn main() {
    use cortland_platform::spatial::has_joc_decoder;
    use gpui_kit::*;
    use std::time::{Duration, Instant};

    application().run(|cx| {
        cx.spawn(async move |cx| {
            // Yield to the running event loop first, as a sign-in return would.
            cx.background_executor()
                .timer(Duration::from_millis(30))
                .await;
            let cold = !has_joc_decoder();
            let started = Instant::now();
            let ready = spatial::prepare(cx).await;
            eprintln!(
                "cold = {cold}, ready = {ready}, elapsed = {:?}",
                started.elapsed()
            );
            assert!(ready);
            // The preparation player is gone before a playback worker
            // resolves the richest available decoder for this format.
            assert!(
                cx.background_executor()
                    .spawn(async { has_joc_decoder() })
                    .await
            );
            assert!(spatial::prepare(cx).await);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}
