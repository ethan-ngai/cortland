use cortland_platform::spatial::{JocPreparation, has_joc_decoder};
use gpui_kit::AsyncApp;
use std::time::Duration;

/// AVFoundation needs the main thread to continue processing events.
pub async fn prepare(cx: &AsyncApp) -> bool {
    if let Some(preparation) = JocPreparation::start() {
        while preparation.pending() {
            cx.background_executor()
                .timer(Duration::from_millis(10))
                .await;
        }
    }
    has_joc_decoder()
}
