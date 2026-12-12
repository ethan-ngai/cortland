//! Acquire and release on one worker thread (Windows ties requests to the calling thread).
use std::sync::mpsc;

#[derive(Default)]
pub struct PlaybackActivity {
    worker: Option<mpsc::Sender<bool>>,
    active: bool,
}

impl PlaybackActivity {
    pub fn update(&mut self, active: bool) {
        if self.active == active {
            return;
        }
        self.active = active;
        let worker = self.worker.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel();
            if std::thread::Builder::new()
                .name("cortland-power".into())
                .spawn(move || {
                    hold_while_active(rx, || {
                        keepawake::Builder::default()
                            .idle(true)
                            .reason("Music playback")
                            .app_name("Cortland")
                            .app_reverse_domain("io.github.ethan-ngai.cortland")
                            .create()
                            .map_err(|_| eprintln!("Cortland could not prevent idle sleep."))
                            .ok()
                    })
                })
                .is_err()
            {
                eprintln!("Cortland could not start the power management worker.");
            }
            tx
        });
        if worker.send(active).is_err() {
            self.worker = None;
        }
    }
}

fn hold_while_active<T>(rx: mpsc::Receiver<bool>, mut acquire: impl FnMut() -> Option<T>) {
    let mut lease = None;
    while let Ok(active) = rx.recv() {
        match active {
            true if lease.is_none() => lease = acquire(),
            false => lease = None,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pause_and_disconnect_release_once_even_across_duplicate_events() {
        use std::cell::Cell;
        struct Lease<'a>(&'a Cell<usize>);
        impl Drop for Lease<'_> {
            fn drop(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }
        let releases = Cell::new(0);
        let (tx, rx) = mpsc::channel();
        for active in [false, true, true, false, false, true] {
            tx.send(active).unwrap();
        }
        drop(tx);
        hold_while_active(rx, || Some(Lease(&releases)));
        assert_eq!(releases.get(), 2);
    }
}
