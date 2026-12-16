use super::*;
use cortland_core::{AudioQuality, DiscoveryLink, StationStart};

const REFILL_AHEAD: usize = 2;
const KEEP_HISTORY: usize = 32;

#[derive(Default)]
pub(super) struct StationPlayback {
    request: u64,
    pending: Option<String>,
    queue: Option<StationQueue>,
    broadcast: Option<Track>,
}

struct StationQueue {
    id: String,
    source: Option<DiscoveryLink>,
    tracks: HashMap<String, Track>,
    next_index: usize,
    fetching: bool,
    waiting: bool,
}

impl StationPlayback {
    pub(super) fn reset(&mut self) {
        self.request = self.request.wrapping_add(1);
        self.pending = None;
        self.queue = None;
        self.broadcast = None;
    }

    pub(super) fn track(&self, id: &str) -> Option<&Track> {
        self.queue
            .as_ref()
            .and_then(|queue| queue.tracks.get(id))
            .or_else(|| self.broadcast.as_ref().filter(|track| track.id == id))
    }

    pub(super) fn has_queue(&self) -> bool {
        self.queue.is_some()
    }

    pub(super) fn queue_id(&self) -> Option<&str> {
        self.queue.as_ref().map(|queue| queue.id.as_str())
    }

    pub(super) fn queue_source(&self) -> Option<&DiscoveryLink> {
        self.queue.as_ref()?.source.as_ref()
    }

    pub(super) fn broadcast_track(&self) -> Option<&Track> {
        self.broadcast.as_ref()
    }

    pub(super) fn cancel_waiting(&mut self) -> bool {
        self.queue
            .as_mut()
            .is_some_and(|queue| std::mem::take(&mut queue.waiting))
    }

    pub(super) fn restore_queue(&mut self, id: String, entries: &[QueuedTrack]) {
        let next_index = entries
            .iter()
            .filter(|entry| entry.placement.is_none())
            .map(|entry| entry.source_index)
            .max()
            .map_or(0, |index| index.saturating_add(1));
        self.queue = Some(StationQueue {
            id,
            source: None,
            tracks: HashMap::new(),
            next_index,
            fetching: false,
            waiting: false,
        });
    }
}

impl CortlandApp {
    pub(super) fn station_playback(&self, id: &str, cx: &App) -> MusicVideoPlayback {
        if self.playback.current_track_id.as_deref() == Some(id)
            || self
                .stations
                .queue
                .as_ref()
                .is_some_and(|queue| queue.id == id)
        {
            return if self.playback.is_playing {
                MusicVideoPlayback::Playing
            } else {
                MusicVideoPlayback::Paused
            };
        }
        self.music_video_playback(id, cx)
    }

    pub(super) fn can_play_station(&self, id: &str) -> bool {
        self.is_live() && self.stations.pending.as_deref() != Some(id) && !self.playback_pending()
    }

    pub(super) fn play_station(&mut self, station: DiscoveryLink, cx: &mut Context<Self>) {
        if self.stations.pending.as_deref() == Some(&station.id) {
            return;
        }
        if self.playback.current_track_id.as_deref() == Some(&station.id) && !self.playback.finished
        {
            self.toggle_transport(cx);
            return;
        }
        if self
            .stations
            .queue
            .as_ref()
            .is_some_and(|queue| queue.id == station.id)
        {
            if self.playback.finished {
                self.next_track(cx);
            } else {
                self.toggle_transport(cx);
            }
            return;
        }
        if self.music_video_playback(&station.id, cx) != MusicVideoPlayback::Closed {
            self.play_native_media(station, MusicVideoSource::Station, cx);
            return;
        }
        if self.live.is_none() {
            return;
        }
        self.stations.request = self.stations.request.wrapping_add(1);
        let request = self.stations.request;
        let generation = self.queue_generation;
        self.stations.pending = Some(station.id.clone());
        let id = station.id.clone();
        self.catalog_request(
            cx,
            move |provider| provider.start_station(&id),
            move |app, result, cx| {
                if app.stations.request != request {
                    return;
                }
                app.stations.pending = None;
                if app.queue_generation != generation {
                    return;
                }
                match result {
                    Ok(StationStart::Tracks(tracks)) => {
                        app.start_station_queue(station, tracks, cx)
                    }
                    Ok(StationStart::Broadcast(url)) => app.start_broadcast(station, url, cx),
                    Ok(StationStart::ProtectedStream) => {
                        app.play_native_media(station, MusicVideoSource::Station, cx)
                    }
                    Err(error) => app.playback_error = Some(error.into()),
                }
            },
        );
    }

    fn start_broadcast(&mut self, station: DiscoveryLink, url: String, cx: &mut Context<Self>) {
        self.stations.reset();
        self.replace_queue(self.take_upcoming_manual(), None);
        self.stations.broadcast = Some(Track {
            unavailable: false,
            cloud_upload: false,
            id: station.id.clone(),
            isrc: None,
            web_url: None,
            number: 0,
            disc_number: None,
            title: station.title,
            artist: station.subtitle.unwrap_or_default(),
            artist_id: None,
            artist_credits: Vec::new(),
            album: String::new(),
            album_id: None,
            artwork_url: station.artwork_url,
            duration: Duration::ZERO,
            explicit: false,
            is_popular: false,
            qualities: vec![AudioQuality::LossyStereo],
            writers: Vec::new(),
        });
        self.send_player(
            PlayerCommand::Play {
                id: station.id,
                broadcast: Some(url),
                source_index: 0,
                collection: None,
                location: QueuePlayback::Broadcast,
            },
            cx,
        );
    }

    fn start_station_queue(
        &mut self,
        source: DiscoveryLink,
        tracks: Vec<Track>,
        cx: &mut Context<Self>,
    ) {
        let mut tracks = tracks;
        if self.skips_explicit() {
            tracks.retain(|song| !song.explicit);
            if tracks.is_empty() {
                self.report_explicit(cx);
                return;
            }
        }
        if tracks.is_empty() {
            return;
        }
        if self.live_player.is_none() {
            self.playback_error =
                Some("Apple Music playback is unavailable on this device.".into());
            return;
        }
        let mut order = collect_queue(self.track_playback(), &tracks);
        if order.is_empty() {
            self.playback_error = Some("No playable tracks in this station.".into());
            return;
        }
        self.stations.reset();
        order.splice(1..1, self.take_upcoming_manual());
        self.replace_queue(order, None);
        self.stations.queue = Some(StationQueue {
            id: source.id.clone(),
            source: Some(source),
            next_index: tracks.len(),
            tracks: tracks
                .into_iter()
                .map(|track| (track.id.clone(), track))
                .collect(),
            fetching: false,
            waiting: false,
        });
        self.start_queued_track(0, cx);
    }

    pub(super) fn refill_station_queue(
        &mut self,
        current: usize,
        advance: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(queue) = self.stations.queue.as_mut() else {
            return;
        };
        if current.saturating_add(1 + REFILL_AHEAD) < self.playback_order.len() && !advance {
            return;
        }
        queue.waiting |= advance;
        if queue.fetching || self.live.is_none() {
            return;
        }
        queue.fetching = true;
        let id = queue.id.clone();
        let generation = self.queue_generation;
        self.catalog_request(
            cx,
            move |provider| provider.station_tracks(&id),
            move |app, result, cx| {
                if app.queue_generation != generation {
                    return;
                }
                let result = result.map(|mut tracks| {
                    tracks.retain(|track| app.can_play_song(track));
                    if app.skips_explicit() {
                        tracks.retain(|song| !song.explicit);
                    }
                    tracks
                });
                let current = app.queue_index();
                let Some(queue) = app.stations.queue.as_mut() else {
                    return;
                };
                queue.fetching = false;
                match result {
                    Ok(tracks) if !tracks.is_empty() => {
                        for track in tracks {
                            Arc::make_mut(&mut app.playback_order).push(QueuedTrack {
                                id: track.id.clone(),
                                source_index: queue.next_index,
                                placement: None,
                            });
                            queue.next_index += 1;
                            queue.tracks.insert(track.id.clone(), track);
                        }
                        if let Some(current) = current {
                            let trim = current.saturating_sub(KEEP_HISTORY);
                            if trim != 0 {
                                Arc::make_mut(&mut app.playback_order).drain(..trim);
                                app.queue_cursor = Some(current - trim);
                                queue.tracks.retain(|id, _| {
                                    app.playback_order.iter().any(|entry| &entry.id == id)
                                });
                            }
                        }
                        if std::mem::take(&mut queue.waiting) {
                            app.step_queue(false, cx);
                        } else {
                            app.prepare_playback_boundary();
                        }
                    }
                    Ok(_) => {
                        if queue.waiting && !app.playback_pending() && !app.has_upcoming_tracks() {
                            app.stations.reset();
                            app.clear_finished_track(cx);
                        } else {
                            app.playback_error = Some("The station returned no more songs.".into());
                        }
                    }
                    Err(error) if queue.waiting => app.playback_error = Some(error.into()),
                    Err(_) => {}
                }
            },
        );
    }
}
