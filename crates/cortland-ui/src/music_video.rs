use super::{CortlandApp, PlayerCommand};
use crate::CortlandTheme;
use cortland_core::{CoreResult, DiscoveryLink};
use gpui_kit::{App, AppContext, Context, Entity};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MusicVideoPlayback {
    Closed,
    Paused,
    Playing,
}

#[derive(Clone, Copy)]
pub enum MusicVideoSource {
    Video,
    Station,
}

pub trait MusicVideoHost {
    fn open(
        &self,
        video: DiscoveryLink,
        source: MusicVideoSource,
        theme: CortlandTheme,
        volume: u8,
        playback: Entity<MusicVideoPlayback>,
        cx: &mut App,
    ) -> CoreResult<()>;
    fn toggle(&self, cx: &mut App) -> bool;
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
        self.play_native_media(video, MusicVideoSource::Video, cx);
    }

    pub(super) fn play_native_media(
        &mut self,
        video: DiscoveryLink,
        source: MusicVideoSource,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = &self.music_video_host else {
            self.playback_error = Some(match source {
                MusicVideoSource::Video => {
                    "Music video playback is unavailable on this platform.".into()
                }
                MusicVideoSource::Station => {
                    "Station playback is unavailable on this platform.".into()
                }
            });
            cx.notify();
            return;
        };
        if self.music_video_playback(&video.id, cx) != MusicVideoPlayback::Closed && host.toggle(cx)
        {
            return;
        }
        let id = video.id.clone();
        let playback = cx.new(|_| MusicVideoPlayback::Paused);
        match host.open(
            video,
            source,
            self.theme(),
            self.playback.volume,
            playback.clone(),
            cx,
        ) {
            Ok(()) => {
                cx.observe(&playback, |_, _, cx| cx.notify()).detach();
                self.music_video_playback = Some((id, playback));
                self.send_player(PlayerCommand::Pause, cx);
            }
            Err(error) => self.playback_error = Some(error.to_string()),
        }
        cx.notify();
    }

    pub(super) fn music_video_playback(&self, id: &str, cx: &App) -> MusicVideoPlayback {
        self.music_video_playback
            .as_ref()
            .filter(|(current, _)| current == id)
            .map_or(MusicVideoPlayback::Closed, |(_, playback)| {
                *playback.read(cx)
            })
    }

    pub(super) fn close_music_video(&self, cx: &mut App) {
        if let Some(host) = &self.music_video_host {
            host.close(cx);
        }
    }
}
