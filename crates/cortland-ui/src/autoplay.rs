use super::*;

use std::{
    collections::VecDeque,
    sync::{Weak, mpsc},
    thread,
};

const AUTOPLAY_BUFFER: usize = 12;
const AUTOPLAY_RELATED_ARTISTS: usize = 3;

#[derive(Clone, Default)]
pub(super) struct Autoplay {
    upcoming: VecDeque<Track>,
    request: Option<Arc<()>>,
    refill_at: usize,
    offered_ids: HashMap<String, usize>,
    revision: u64,
    offered_isrcs: HashSet<String>,
    exhausted_seeds: HashSet<String>,
    pub(super) waiting: bool,
    pub(super) cleared: bool,
}

/// A change to the recommendations, valid until they or the playing song change.
pub(super) struct AutoplayEdit {
    before: Autoplay,
    after: AutoplayMark,
}

#[derive(PartialEq, Eq)]
struct AutoplayMark {
    playing: Option<String>,
    cleared: bool,
    revision: u64,
    upcoming: Vec<String>,
}

impl Autoplay {
    fn refill_due(&self) -> bool {
        self.request.is_none() && self.upcoming.len() <= self.refill_at
    }

    fn complete_refill(&mut self, seed_key: String, offered_before: usize) {
        if self.offered_ids.len() > offered_before {
            self.refill_at = self.upcoming.len() / 2;
        } else {
            self.exhausted_seeds.insert(seed_key);
        }
    }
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
            && self.current_track().is_some_and(|track| {
                !self
                    .autoplay
                    .exhausted_seeds
                    .contains(autoplay_seed_key(track, self.live.is_some()))
            })
    }

    /// The recommendations without any request still loading more.
    pub(super) fn autoplay_snapshot(&self) -> Autoplay {
        Autoplay {
            request: None,
            waiting: false,
            ..self.autoplay.clone()
        }
    }

    fn autoplay_mark(&self) -> AutoplayMark {
        AutoplayMark {
            playing: self.playback.current_track_id.clone(),
            cleared: self.autoplay.cleared,
            revision: self.autoplay.revision,
            upcoming: self
                .autoplay
                .upcoming
                .iter()
                .map(|track| track.id.clone())
                .collect(),
        }
    }

    fn autoplay_edit(&self, before: Autoplay) -> song_edits::EditStep {
        song_edits::EditStep::Autoplay(Box::new(AutoplayEdit {
            before,
            after: self.autoplay_mark(),
        }))
    }

    pub(super) fn record_autoplay_edit(&mut self, before: Autoplay) {
        let step = self.autoplay_edit(before);
        self.song_edits.push(step, None);
    }

    /// Returns the edit that reverses this one, or nothing once it is out of date.
    pub(super) fn replay_autoplay(
        &mut self,
        edit: AutoplayEdit,
        cx: &mut Context<Self>,
    ) -> Option<song_edits::EditStep> {
        if self.autoplay_mark() != edit.after {
            return None;
        }
        let current = self.autoplay_snapshot();
        self.autoplay = edit.before;
        let step = self.autoplay_edit(current);
        self.prepare_autoplay(cx);
        self.prepare_playback_boundary();
        Some(step)
    }

    pub(super) fn clear_autoplay(&mut self) {
        self.autoplay = Autoplay {
            revision: self.autoplay.revision.wrapping_add(1),
            cleared: true,
            ..Autoplay::default()
        };
    }

    pub(super) fn invalidate_enqueued_recommendations(&mut self, from: usize) {
        self.autoplay.waiting = false;
        let mut queued =
            queue::already_queued(&self.playback_order[from..], self.autoplay.upcoming.iter())
                .into_iter();
        self.autoplay
            .upcoming
            .retain(|_| !queued.next().unwrap_or_default());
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

    pub(crate) fn autoplay_revision(&self) -> u64 {
        self.autoplay.revision
    }

    pub(crate) fn autoplay_occurrence(&self, track: &Track) -> usize {
        self.autoplay.offered_ids[&track.id]
    }

    /// Drop a recommendation in the gap above another one, or at the end.
    pub(super) fn move_autoplay_before(
        &mut self,
        revision: u64,
        occurrence: usize,
        before: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let position = |id| {
            self.autoplay
                .upcoming
                .iter()
                .position(|track| self.autoplay.offered_ids.get(&track.id) == Some(&id))
        };
        let from = position(occurrence);
        let gap = before.map_or(Some(self.autoplay.upcoming.len()), position);
        let to = from
            .zip(gap)
            .map(|(from, gap)| gap - usize::from(from < gap));
        self.move_autoplay_at(revision, from, to, cx);
    }

    pub(crate) fn move_autoplay_track_to_edge(
        &mut self,
        revision: u64,
        from: usize,
        placement: QueuePlacement,
        cx: &mut Context<Self>,
    ) {
        let from = self
            .autoplay
            .upcoming
            .iter()
            .position(|track| self.autoplay.offered_ids.get(&track.id) == Some(&from));
        let to = match placement {
            QueuePlacement::Next => Some(0),
            QueuePlacement::Last => self.autoplay.upcoming.len().checked_sub(1),
            _ => None,
        };
        self.move_autoplay_at(revision, from, to, cx);
    }

    fn move_autoplay_at(
        &mut self,
        revision: u64,
        from: Option<usize>,
        to: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let before = self.autoplay_snapshot();
        if revision == self.autoplay.revision
            && self.autoplay_enabled()
            && self.playback.repeat == RepeatMode::Off
            && !self.playback_pending()
            && let Some((from, to)) = from.zip(to)
            && queue::move_queue_item(self.autoplay.upcoming.make_contiguous(), from, to)
        {
            self.record_autoplay_edit(before);
            self.prepare_playback_boundary();
            cx.notify();
        }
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
            revision: self.autoplay.revision.wrapping_add(1),
            ..Autoplay::default()
        };
        self.prepare_autoplay(cx);
        self.prepare_playback_boundary();
    }

    pub(super) fn autoplay_enabled(&self) -> bool {
        self.track_playback() == TrackPlayback::Standard
            && self.app_settings().playback_behavior.autoplay_similar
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
        if !self.autoplay.refill_due() || !self.autoplay_can_continue() {
            return;
        }
        let Some(seed) = self.current_track().cloned() else {
            return;
        };
        let seed_key = autoplay_seed_key(&seed, self.live.is_some()).to_owned();
        let offered_before = self.autoplay.offered_ids.len();
        if self.live.is_none() {
            let tracks = self
                .library
                .collections()
                .iter()
                .flat_map(|collection| collection.tracks.iter().cloned())
                .collect();
            self.finish_autoplay(tracks, seed_key, offered_before, cx);
            return;
        }
        let active = Arc::new(());
        let worker = Arc::downgrade(&active);
        self.autoplay.request = Some(active);
        self.catalog_request_progressively(
            cx,
            Some(worker.clone()),
            move |provider, publish| Ok(fetch_autoplay_tracks(provider, &seed, &worker, publish)),
            |app, tracks, cx| {
                let remaining = AUTOPLAY_BUFFER - app.autoplay.upcoming.len();
                // Reserve room for later artists while making the first results playable.
                let limit = AUTOPLAY_BUFFER - remaining / 2;
                app.append_autoplay_tracks(tracks, limit);
                app.resume_waiting_autoplay(cx);
            },
            move |app, result, cx| {
                app.finish_autoplay(result.unwrap_or_default(), seed_key, offered_before, cx);
            },
        );
    }

    fn append_autoplay_tracks(&mut self, tracks: Vec<Track>, limit: usize) {
        let queued = queue::already_queued(&self.playback_order, tracks.iter());
        for (track, queued) in tracks.into_iter().zip(queued) {
            if self.autoplay.upcoming.len() >= limit {
                break;
            }
            let isrc = track.isrc.as_ref().filter(|isrc| !isrc.is_empty());
            if (self.skips_explicit() && track.explicit)
                || self.autoplay.offered_ids.contains_key(&track.id)
                || isrc.is_some_and(|code| self.autoplay.offered_isrcs.contains(code))
                || self
                    .current_track()
                    .is_some_and(|playing| playing.same_recording(&track))
                || queued
                || self
                    .playback_history
                    .iter()
                    .any(|entry| entry.track.same_recording(&track))
            {
                continue;
            }
            let occurrence = self.autoplay.offered_ids.len();
            self.autoplay
                .offered_ids
                .insert(track.id.clone(), occurrence);
            self.autoplay.offered_isrcs.extend(isrc.cloned());
            self.autoplay.upcoming.push_back(track);
        }
        self.prepare_playback_boundary();
    }

    fn resume_waiting_autoplay(&mut self, cx: &mut Context<Self>) {
        if self.autoplay.waiting
            && self.playback.repeat == RepeatMode::Off
            && !self.playback_pending()
        {
            self.request_autoplay_advance(cx);
        }
    }

    fn finish_autoplay(
        &mut self,
        tracks: Vec<Track>,
        seed_key: String,
        offered_before: usize,
        cx: &mut Context<Self>,
    ) {
        self.autoplay.request = None;
        self.append_autoplay_tracks(tracks, AUTOPLAY_BUFFER);
        self.autoplay.complete_refill(seed_key, offered_before);
        self.resume_waiting_autoplay(cx);
    }
}

fn autoplay_seed_key(track: &Track, live: bool) -> &str {
    if live {
        track.artist_id.as_deref().unwrap_or(&track.artist)
    } else {
        // Offline recommendations always draw from the same local pool.
        ""
    }
}

fn fetch_autoplay_tracks(
    provider: &dyn CatalogProvider,
    seed: &Track,
    active: &Weak<()>,
    publish: &mut (dyn FnMut(Vec<Track>) + Send),
) -> Vec<Track> {
    if active.strong_count() == 0 {
        return Vec::new();
    }
    thread::scope(|scope| {
        let related = scope.spawn(|| {
            if active.strong_count() == 0 {
                return Vec::new();
            }
            seed.artist_id
                .as_deref()
                .and_then(|id| provider.similar_artists(id).ok())
                .unwrap_or_default()
        });
        let seed_tracks = provider
            .artist_song_candidates(seed.artist_id.as_deref(), &seed.artist)
            .unwrap_or_default();
        let seed_tracks = seed_tracks
            .into_iter()
            .filter(|track| !seed.same_recording(track))
            .collect::<Vec<_>>();
        if !seed_tracks.is_empty() && active.strong_count() != 0 {
            publish(seed_tracks.clone());
        }
        let artists = related.join().unwrap_or_default();
        if active.strong_count() == 0 {
            return Vec::new();
        }
        let (send, results) = mpsc::channel();
        let requests = artists
            .into_iter()
            .filter(|artist| seed.artist_id.as_deref() != Some(artist.id.as_str()))
            .take(AUTOPLAY_RELATED_ARTISTS)
            .map(|artist| {
                let send = send.clone();
                scope.spawn(move || {
                    if active.strong_count() != 0
                        && let Ok(tracks) =
                            provider.artist_song_candidates(Some(&artist.id), &artist.name)
                    {
                        let _ = send.send(tracks);
                    }
                })
            })
            .collect::<Vec<_>>();
        drop(send);
        let mut batch = Vec::new();
        for mut tracks in results {
            if active.strong_count() == 0 {
                break;
            }
            tracks.retain(|track| !seed.same_recording(track));
            if !tracks.is_empty() {
                publish(tracks.clone());
                batch.extend(tracks);
            }
        }
        for request in requests {
            let _ = request.join();
        }
        batch.extend(seed_tracks);
        batch
    })
}

#[cfg(test)]
mod tests {
    use super::{AUTOPLAY_BUFFER, Autoplay};
    use std::{collections::VecDeque, sync::Arc};

    #[test]
    fn refills_at_half_capacity_and_keeps_the_watermark_after_an_empty_refill() {
        let library = cortland_core::sample_library();
        let upcoming: VecDeque<_> = library
            .collections()
            .iter()
            .flat_map(|collection| &collection.tracks)
            .take(AUTOPLAY_BUFFER)
            .cloned()
            .collect();
        assert_eq!(upcoming.len(), AUTOPLAY_BUFFER);
        let mut autoplay = Autoplay {
            offered_ids: upcoming
                .iter()
                .enumerate()
                .map(|(index, track)| (track.id.clone(), index))
                .collect(),
            upcoming,
            ..Autoplay::default()
        };
        autoplay.complete_refill("first".into(), 0);
        autoplay.upcoming.drain(..AUTOPLAY_BUFFER / 2 - 1);
        assert!(!autoplay.refill_due());
        autoplay.upcoming.pop_front();
        assert!(autoplay.refill_due());

        autoplay.request = Some(Arc::new(()));
        assert!(!autoplay.refill_due());
        autoplay.request = None;
        autoplay.complete_refill("second".into(), autoplay.offered_ids.len());
        assert!(autoplay.exhausted_seeds.contains("second"));
        assert!(autoplay.refill_due());
    }
}
