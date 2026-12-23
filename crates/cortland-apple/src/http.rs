//! Shared connections and cancellable reads for every Apple client in the process.
use crate::catalog::RESPONSE_LIMIT;
use cortland_core::{CoreError, CoreResult};
use std::{
    io::{self, Read},
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{RecvTimeoutError, sync_channel},
    },
    time::Duration,
};

// Match ureq's buffered JSON cutoff for fixed-length bodies.
const FIXED_JSON_BUFFER_LIMIT: u64 = RESPONSE_LIMIT / 3;
const CANCEL_POLL: Duration = Duration::from_millis(10);
// Apple's API and artwork hosts keep idle connections for at least 115 seconds.
// Stay below that so a click after a pause skips DNS, TCP and TLS setup.
const IDLE_CONNECTION_AGE: Duration = Duration::from_secs(90);

/// Credentials travel in request headers, so clients for different sessions
/// can share connections and TLS tickets. The agent holds no cookies.
pub(crate) fn agent() -> ureq::Agent {
    static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .max_redirects(0)
            .max_idle_connections(64)
            .max_idle_connections_per_host(32)
            .max_idle_age(IDLE_CONNECTION_AGE)
            .build()
            .into()
    });
    AGENT.clone()
}

/// Run a blocking transfer on its own thread and return `None` as soon as the
/// caller goes inactive. An abandoned transfer stops at its next body read, or
/// at the request timeout when the server never answers.
pub(crate) fn run_while<T: Send + 'static>(
    active: &dyn Fn() -> bool,
    transfer: impl FnOnce(&dyn Fn() -> bool) -> T + Send + 'static,
) -> CoreResult<Option<T>> {
    let (sender, result) = sync_channel(1);
    let wanted = Arc::new(AtomicBool::new(true));
    let worker = std::thread::Builder::new()
        .name("cortland-transfer".into())
        .spawn({
            let wanted = wanted.clone();
            move || {
                let _ = sender.send(transfer(&|| wanted.load(Ordering::Relaxed)));
            }
        })
        .map_err(|_| CoreError::Network("Couldn't start an Apple Music request".into()))?;
    loop {
        match result.recv_timeout(CANCEL_POLL) {
            Ok(value) => return Ok(Some(value)),
            Err(RecvTimeoutError::Timeout) if active() => {}
            Err(RecvTimeoutError::Timeout) => {
                wanted.store(false, Ordering::Relaxed);
                return Ok(None);
            }
            Err(RecvTimeoutError::Disconnected) => match worker.join() {
                Err(panic) => std::panic::resume_unwind(panic),
                Ok(()) => unreachable!("a finished transfer always sends its result"),
            },
        }
    }
}

pub(crate) fn read_body(body: ureq::Body, active: &dyn Fn() -> bool) -> io::Result<Vec<u8>> {
    let length = body.content_length().unwrap_or(0);
    let mut bytes = Vec::with_capacity(length.min(FIXED_JSON_BUFFER_LIMIT) as usize);
    ActiveReader {
        body: body.into_with_config().limit(RESPONSE_LIMIT).reader(),
        active,
    }
    .read_to_end(&mut bytes)?;
    Ok(bytes)
}

struct ActiveReader<'a, R> {
    body: R,
    active: &'a dyn Fn() -> bool,
}

impl<R: Read> Read for ActiveReader<'_, R> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        // A blocking read may finish after supersession. Stop before draining the tail.
        if !(self.active)() {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        self.body.read(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc::channel, time::Instant};

    #[test]
    fn inactive_request_stops_reading_the_response() {
        let active = std::cell::Cell::new(true);
        let mut body = ActiveReader {
            body: b"response".as_slice(),
            active: &|| active.get(),
        };
        let mut bytes = [0; 4];
        body.read_exact(&mut bytes).unwrap();
        assert_eq!(&bytes, b"resp");

        active.set(false);
        assert_eq!(
            body.read(&mut bytes).unwrap_err().kind(),
            io::ErrorKind::ConnectionAborted,
        );
        assert_eq!(body.body, b"onse");
    }

    #[test]
    fn a_stalled_transfer_releases_its_caller_and_learns_it_was_abandoned() {
        let (resume, stalled) = channel::<()>();
        let (report, seen) = channel();
        let start = Instant::now();
        let result = run_while(
            &|| start.elapsed() < Duration::from_millis(20),
            move |wanted| {
                stalled.recv().unwrap();
                report.send(wanted()).unwrap();
            },
        );
        assert!(matches!(result, Ok(None)));
        resume.send(()).unwrap();
        assert!(!seen.recv_timeout(Duration::from_secs(5)).unwrap());
        assert_eq!(run_while(&|| true, |wanted| wanted()).unwrap(), Some(true));
    }

    #[test]
    #[should_panic(expected = "transfer failed")]
    fn a_transfer_panic_reaches_its_caller() {
        let _ = run_while(&|| true, |_| panic!("transfer failed"));
    }
}
