use crate::{Collection, PlaybackSession, Track};
use std::collections::HashSet;

/// Playback identity returned with a library resource.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryPlayback {
    pub id: Option<String>,
    pub kind: Option<String>,
    #[serde(default)]
    pub is_library: bool,
    pub catalog_id: Option<String>,
    pub global_id: Option<String>,
}

impl LibraryPlayback {
    /// A library identifier alone also matches unavailable and catalog songs.
    pub fn identifies_upload(&self, resource: &str, id: &str, catalog_linked: bool) -> bool {
        resource == "library-songs"
            && Track::is_cloud_id(id)
            && !catalog_linked
            && self.catalog_id.as_deref().is_none_or(str::is_empty)
            && self.is_library
            && self.kind.as_deref() == Some("song")
            && self.id.as_deref() == Some(id)
    }
}

/// Session restrictions are independent of the recording's storefront availability.
/// A track may remain editable and searchable without a usable playback provider.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum TrackPlayback {
    #[default]
    Standard,
    UploadsOnly,
    Unavailable,
}

impl TrackPlayback {
    pub fn allows(self, track: &Track) -> bool {
        track.is_playable()
            && match self {
                Self::Standard => true,
                Self::UploadsOnly => track.cloud_upload && Track::is_cloud_id(&track.id),
                Self::Unavailable => false,
            }
    }

    pub fn any(self, collection: &Collection) -> bool {
        collection.tracks.iter().any(|track| self.allows(track))
    }

    /// Prune a saved queue before the engine sees it. Source indices identify
    /// occurrences and stay fixed. Cursors index the filtered vectors.
    pub fn filter_session(self, session: &mut PlaybackSession) {
        if self == Self::Standard {
            return;
        }
        session.tracks.retain(|track| self.allows(track));
        let ids: HashSet<_> = session
            .tracks
            .iter()
            .map(|track| track.id.as_str())
            .collect();
        let supported = |entry: &crate::QueuedTrack| ids.contains(entry.id.as_str());
        session.cursor = session
            .cursor
            .filter(|&i| i < session.queue.len())
            .and_then(|i| {
                session.queue[..=i]
                    .iter()
                    .filter(|row| supported(row))
                    .count()
                    .checked_sub(1)
            });
        session.queue.retain(supported);
        let occurrences: HashSet<_> = session
            .queue
            .iter()
            .map(|entry| entry.source_index)
            .collect();
        session.queue_pins.retain(|pin| occurrences.contains(pin));
        session.history_cursor = session
            .history_cursor
            .filter(|&i| {
                session
                    .history
                    .get(i)
                    .is_some_and(|entry| self.allows(&entry.track))
            })
            .map(|i| {
                session.history[..i]
                    .iter()
                    .filter(|entry| self.allows(&entry.track))
                    .count()
            });
        session.history.retain(|entry| self.allows(&entry.track));
        if !ids.contains(session.track_id.as_str()) {
            session.track_id.clear();
            session.position = std::time::Duration::ZERO;
            session.history_cursor = None;
        }
        session.station_id = None;
    }
}
