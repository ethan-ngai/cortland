use cortland_apple::{AppleCatalog, StaticTokenProvider};
use cortland_audio::streaming::PreparedBroadcast;
use cortland_core::{CatalogProvider, CoreError, CoreResult, StationStart};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub(super) struct Radio {
    id: String,
    ready: Instant,
    pub reader: PreparedBroadcast,
}

impl Radio {
    pub fn prepare(id: &str) -> CoreResult<Self> {
        // The catalog resolves public TuneIn IDs before subscriber lookup.
        // No subscriber credentials are available to the radio directory.
        let catalog = AppleCatalog::new(
            Arc::new(StaticTokenProvider::new(String::new(), None)),
            None,
        );
        let StationStart::Broadcast(url) = catalog.start_station(id)? else {
            return Err(CoreError::Unavailable("Public broadcast"));
        };
        let reader = PreparedBroadcast::open(&url)?;
        Ok(Self {
            id: id.into(),
            ready: Instant::now(),
            reader,
        })
    }

    pub fn matches(&self, id: &str) -> bool {
        self.id == id && self.ready.elapsed() < Duration::from_secs(20)
    }
}
