//! Lets a blocking request stop as soon as nobody needs its response.
//!
//! ureq performs all socket reads on the calling thread. The transport sits
//! below TLS and checks that thread's token before each wait, so a skip can
//! stop an unfinished body or a stalled response without polling elsewhere.

use std::{
    cell::RefCell,
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use ureq::{
    Error,
    unversioned::transport::{
        Buffers, ConnectionDetails, Connector, NextTimeout, Transport, time::Duration as Wait,
    },
};

const STALL_CHECK: Duration = Duration::from_millis(50);

pub(in crate::streaming) trait Abort: Send + Sync {
    fn aborted(&self) -> bool;
    fn received(&self) {}
}

impl Abort for AtomicBool {
    fn aborted(&self) -> bool {
        self.load(Ordering::Relaxed)
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Arc<dyn Abort>>> = const { RefCell::new(None) };
}

/// Run requests on this thread until `token` aborts. An aborted request fails
/// and closes its connection, because the rest of its body was never read.
pub(in crate::streaming) fn abortable<T>(token: Arc<dyn Abort>, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<Arc<dyn Abort>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT.set(self.0.take());
        }
    }
    let _restore = Restore(CURRENT.replace(Some(token)));
    run()
}

#[derive(Debug)]
pub(super) struct AbortConnector;

impl<In: Transport> Connector<In> for AbortConnector {
    type Out = AbortTransport<In>;

    fn connect(
        &self,
        _: &ConnectionDetails,
        chained: Option<In>,
    ) -> Result<Option<Self::Out>, Error> {
        Ok(chained.map(AbortTransport))
    }
}

#[derive(Debug)]
pub(super) struct AbortTransport<In>(In);

impl<In: Transport> Transport for AbortTransport<In> {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.0.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), Error> {
        self.0.transmit_output(amount, timeout)
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, Error> {
        let Some(token) = CURRENT.with_borrow(Clone::clone) else {
            return self.0.await_input(timeout);
        };
        let started = Instant::now();
        loop {
            if token.aborted() {
                return Err(io::Error::from(io::ErrorKind::ConnectionAborted).into());
            }
            let left = match timeout.after {
                Wait::Exact(after) => after.saturating_sub(started.elapsed()),
                Wait::NotHappening => Duration::MAX,
            };
            let step = NextTimeout {
                after: Wait::Exact(left.min(STALL_CHECK)),
                ..timeout
            };
            match self.0.await_input(step) {
                Err(Error::Timeout(_)) if left > STALL_CHECK => {}
                result => {
                    if matches!(result, Ok(true)) {
                        token.received();
                    }
                    return result;
                }
            }
        }
    }

    fn is_open(&mut self) -> bool {
        self.0.is_open()
    }

    fn is_tls(&self) -> bool {
        self.0.is_tls()
    }
}
