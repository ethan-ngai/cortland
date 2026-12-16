#[cfg(feature = "legacy-account")]
pub use cortland_native::setup::helper_path as native_helper_path;
pub use cortland_native::{upload_metadata, upload_reader};
pub mod native;
pub mod streaming;

use cortland_core::{AudioQuality, CoreResult, PlaybackEngine, PlaybackState};
use std::time::Duration;

const MOCK_QUALITY: AudioQuality = AudioQuality::Lossless {
    sample_rate_hz: Some(48_000),
    bit_depth: Some(24),
};

#[derive(Debug, Default)]
pub struct MockPlaybackEngine {
    state: PlaybackState,
}

impl MockPlaybackEngine {
    pub fn new() -> Self {
        Self {
            state: PlaybackState {
                volume: 80,
                active_quality: Some(MOCK_QUALITY),
                ..PlaybackState::default()
            },
        }
    }
}

impl PlaybackEngine for MockPlaybackEngine {
    fn play_track(&mut self, track_id: &str) -> CoreResult<()> {
        self.state.current_track_id = Some(track_id.to_owned());
        self.state.is_playing = true;
        self.state.position = Duration::ZERO;
        self.state.active_quality = Some(MOCK_QUALITY);
        Ok(())
    }

    fn pause(&mut self) -> CoreResult<()> {
        self.state.is_playing = false;
        Ok(())
    }

    fn resume(&mut self) -> CoreResult<()> {
        if self.state.current_track_id.is_some() {
            self.state.is_playing = true;
        }
        Ok(())
    }

    fn stop(&mut self) -> CoreResult<()> {
        self.state = PlaybackState {
            volume: self.state.volume,
            ..PlaybackState::default()
        };
        Ok(())
    }

    fn seek(&mut self, position: Duration) -> CoreResult<()> {
        self.state.position = position;
        Ok(())
    }

    fn set_volume(&mut self, volume: u8) -> CoreResult<()> {
        self.state.volume = volume.min(100);
        Ok(())
    }

    fn state(&self) -> PlaybackState {
        self.state.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_engine_tracks_play_pause_and_volume() {
        let mut engine = MockPlaybackEngine::new();
        engine.play_track("track-1").expect("play succeeds");
        assert!(engine.state().is_playing);
        assert_eq!(engine.state().current_track_id.as_deref(), Some("track-1"));

        engine.pause().expect("pause succeeds");
        assert!(!engine.state().is_playing);

        engine.set_volume(140).expect("volume clamps");
        assert_eq!(engine.state().volume, 100);

        engine.stop().expect("stop succeeds");
        assert_eq!(
            engine.state(),
            PlaybackState {
                volume: 100,
                ..PlaybackState::default()
            }
        );
        engine
            .play_track("track-2")
            .expect("play after stop succeeds");
        assert_eq!(engine.state().active_quality, Some(MOCK_QUALITY));
    }
}
