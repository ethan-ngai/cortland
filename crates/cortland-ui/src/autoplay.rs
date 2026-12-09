use super::*;

use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct Autoplay {
    seed: Option<Track>,
    upcoming: VecDeque<Track>,
    request: Option<Rc<()>>,
    pub(super) waiting: bool,
    exhausted: bool,
    unavailable: bool,
    pub(super) cleared: bool,
}

impl CortlandApp {
    pub(crate) fn autoplay_is_loading(&self) -> bool {
        self.autoplay_enabled()
            && self.playback.repeat == RepeatMode::Off
            && self.autoplay.request.is_some()
    }

    pub(super) fn autoplay_can_continue(&self) -> bool {
        self.autoplay_enabled()
            && self.playback.repeat == RepeatMode::Off
            && self.playback.current_track_id.is_some()
            && !self.autoplay.exhausted
            && !self.autoplay.unavailable
    }

    pub(super) fn clear_autoplay(&mut self) {
        self.autoplay = Autoplay {
            cleared: true,
            ..Autoplay::default()
        };
    }

    pub(super) fn invalidate_enqueued_recommendations(&mut self, from: usize) {
        self.autoplay.waiting = false;
        self.autoplay.upcoming.retain(|track| {
            !self.playback_order[from..]
                .iter()
                .any(|entry| entry.id == track.id)
        });
    }

    pub(super) fn request_autoplay_advance(&mut self, cx: &mut Context<Self>) {
        self.autoplay.waiting = true;
        self.play_autoplay_candidate(cx);
        if self.autoplay.waiting && self.autoplay.request.is_none() {
            self.clear_finished_track(cx);
        }
    }

    pub(super) fn autoplay_is_waiting(&self) -> bool {
        self.autoplay.waiting
    }

    pub(super) fn cancel_autoplay_waiting(&mut self) -> bool {
        std::mem::take(&mut self.autoplay.waiting)
    }

    pub(super) fn repeat_changed(&mut self, cx: &mut Context<Self>) {
        self.autoplay.waiting = false;
        self.prepare_autoplay(cx);
    }

    pub(crate) fn autoplay_tracks(&self) -> impl Iterator<Item = &Track> {
        self.autoplay
            .upcoming
            .iter()
            .filter(|_| self.autoplay_enabled() && self.playback.repeat == RepeatMode::Off)
    }

    pub(crate) fn autoplay_track(&self, id: &str) -> Option<&Track> {
        self.autoplay_tracks().find(|track| track.id == id)
    }

    pub(crate) fn play_autoplay_entry(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.playback_pending()
            || !self.autoplay_enabled()
            || self.playback.repeat != RepeatMode::Off
        {
            return;
        }
        if let Some(index) = self
            .autoplay
            .upcoming
            .iter()
            .position(|track| track.id == id)
        {
            self.autoplay.upcoming.drain(..index);
            self.play_autoplay_candidate(cx);
            cx.notify();
        }
    }

    pub(crate) fn toggle_queue_autoplay(&mut self, cx: &mut Context<Self>) {
        let mut settings = self.app_settings().clone();
        settings.playback_behavior.autoplay_similar = !settings.playback_behavior.autoplay_similar;
        self.update_app_settings(settings, cx);
    }

    pub(super) fn reset_autoplay(&mut self, cx: &mut Context<Self>) {
        self.autoplay = Autoplay {
            ..Autoplay::default()
        };
        self.prepare_autoplay(cx);
        self.prepare_playback_boundary();
    }

    pub(super) fn autoplay_enabled(&self) -> bool {
        self.app_settings().playback_behavior.autoplay_similar
            && !self.autoplay.cleared
            && !self.stations.has_queue()
            && self.stations.broadcast_track().is_none()
            && (self.live.is_none() || self.live_player.is_some())
    }

    fn play_autoplay_candidate(&mut self, cx: &mut Context<Self>) {
        if let Some(track) = self.autoplay.upcoming.pop_front() {
            let id = track.id.clone();
            self.queued_track_details.insert(id.clone(), track);
            self.autoplay.waiting = false;
            self.start_queue_playback(id, 0, None, QueuePlayback::Autoplay, cx);
        } else {
            self.prepare_autoplay(cx);
        }
    }

    pub(super) fn prepare_autoplay(&mut self, cx: &mut Context<Self>) {
        if !self.autoplay_enabled()
            || self.playback.repeat != RepeatMode::Off
            || self.autoplay.request.is_some()
            || !self.autoplay.upcoming.is_empty()
            || self.autoplay.exhausted
            || self.autoplay.unavailable
        {
            return;
        }
        let Some(seed) = self
            .autoplay
            .seed
            .clone()
            .or_else(|| self.current_track().cloned())
        else {
            return;
        };
        self.autoplay.seed = Some(seed.clone());
        if self.live.is_none() {
            let tracks = self
                .library
                .collections()
                .iter()
                .flat_map(|collection| &collection.tracks)
                .cloned()
                .collect();
            self.finish_autoplay(Ok(tracks), &seed, cx);
            return;
        }
        let token = Rc::new(());
        self.autoplay.request = Some(token.clone());
        let request_seed = seed.clone();
        self.catalog_request(
            cx,
            move |provider| {
                let mut tracks = Vec::new();
                if let Some(id) = request_seed.artist_id.as_deref()
                    && let Ok(page) = provider.fetch_artist(id)
                {
                    for artist in page.artist.related.similar_artists.iter().take(3) {
                        if let Ok(result) = provider.search(&artist.name) {
                            tracks.extend(
                                result
                                    .tracks
                                    .into_iter()
                                    .filter(|track| {
                                        track.artist_id.as_deref() == Some(artist.id.as_str())
                                            || track.artist.eq_ignore_ascii_case(&artist.name)
                                    })
                                    .take(4),
                            );
                        }
                    }
                }
                match provider.search(&request_seed.artist) {
                    Ok(result) => tracks.extend(result.tracks),
                    Err(error) if tracks.is_empty() => return Err(error),
                    Err(_) => {}
                }
                Ok(tracks)
            },
            move |app, result, cx| {
                if app
                    .autoplay
                    .request
                    .as_ref()
                    .is_some_and(|active| Rc::ptr_eq(active, &token))
                {
                    app.autoplay.request = None;
                    app.finish_autoplay(result, &seed, cx);
                }
            },
        );
    }

    fn finish_autoplay(
        &mut self,
        result: CoreResult<Vec<Track>>,
        seed: &Track,
        cx: &mut Context<Self>,
    ) {
        let Ok(tracks) = result else {
            self.autoplay.unavailable = true;
            if self.cancel_autoplay_waiting() && !self.playback_pending() {
                self.clear_finished_track(cx);
            }
            return;
        };
        let mut chosen = VecDeque::<Track>::new();
        for track in tracks {
            if !seed.same_recording(&track)
                && !self.playback_order.iter().any(|entry| entry.id == track.id)
                && !self
                    .playback_history
                    .iter()
                    .any(|entry| entry.track.same_recording(&track))
                && !chosen.iter().any(|entry| entry.same_recording(&track))
            {
                chosen.push_back(track);
                if chosen.len() == 12 {
                    break;
                }
            }
        }
        self.autoplay.exhausted = chosen.is_empty();
        self.autoplay.upcoming = chosen;
        self.prepare_playback_boundary();
        if self.autoplay.waiting
            && self.playback.repeat == RepeatMode::Off
            && !self.playback_pending()
        {
            if self.autoplay.exhausted {
                self.clear_finished_track(cx);
            } else {
                self.play_autoplay_candidate(cx);
            }
        }
    }
}
