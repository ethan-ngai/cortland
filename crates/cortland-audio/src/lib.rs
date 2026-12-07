use cortland_core::{AudioQuality, CoreResult, PlaybackEngine, PlaybackState};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FairPlayHelperConfig {
    pub endpoint: String,
    pub prefer_atmos: bool,
    pub prefer_hi_res_lossless: bool,
}

impl Default for FairPlayHelperConfig {
    fn default() -> Self {
        Self {
            endpoint: "http://127.0.0.1:10020".into(),
            prefer_atmos: true,
            prefer_hi_res_lossless: true,
        }
    }
}

#[derive(Debug, Default)]
pub struct MockPlaybackEngine {
    state: PlaybackState,
}

impl MockPlaybackEngine {
    pub fn new() -> Self {
        Self {
            state: PlaybackState {
                volume: 80,
                active_quality: Some(AudioQuality::Lossless {
                    sample_rate_hz: Some(48_000),
                    bit_depth: Some(24),
                }),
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
    }
}
