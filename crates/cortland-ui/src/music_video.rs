use super::{CortlandApp, PlayerCommand};
use crate::CortlandTheme;
use cortland_core::{CoreResult, DiscoveryLink};
use gpui_kit::{App, Context};

pub trait MusicVideoHost {
    fn open(
        &self,
        video: DiscoveryLink,
        theme: CortlandTheme,
        volume: u8,
        cx: &mut App,
    ) -> CoreResult<()>;
    fn close(&self, cx: &mut App);
}

impl CortlandApp {
    pub fn set_music_video_host(&mut self, host: impl MusicVideoHost + 'static) {
        self.music_video_host = Some(Box::new(host));
    }

    pub(super) fn can_play_music_video(&self) -> bool {
        self.music_video_host.is_some()
    }

    pub(super) fn play_music_video(&mut self, video: DiscoveryLink, cx: &mut Context<Self>) {
        let Some(host) = &self.music_video_host else {
            cx.open_url(&video.url);
            return;
        };
        match host.open(video, self.theme(), self.playback.volume, cx) {
            Ok(()) => self.send_player(PlayerCommand::Pause, cx),
            Err(error) => self.playback_error = Some(error.to_string()),
        }
        cx.notify();
    }

    pub(super) fn close_music_video(&self, cx: &mut App) {
        if let Some(host) = &self.music_video_host {
            host.close(cx);
        }
    }
}
