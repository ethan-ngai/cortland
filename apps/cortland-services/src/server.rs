//! Newline-delimited request loop. Independent catalog reads that a client
//! sends ahead can overlap. Replies always keep request order.
use super::{Query, error_code};
use cortland_apple::AppleCatalog;
use cortland_core::{CoreResult, MusicLink};
use cortland_native::protocol::read_request;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{self, BufRead, Write},
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
    thread,
};

/// Bounds worker threads, upstream requests and finished replies held back
/// by a slower earlier request.
const MAX_UNSENT: u64 = 4;

/// Runs one read away from the connection owner. Consumed before its reply
/// is published, so a later disconnect still releases every account reader.
pub(super) type Reader = Box<dyn FnOnce(Query) -> CoreResult<Value> + Send>;

pub(super) trait Handler {
    fn execute(&mut self, query: Query) -> CoreResult<Value>;

    /// Returns None for requests that must run alone and in order.
    fn reader(&self, _: &Query) -> Option<Reader> {
        None
    }
}

impl<F: FnMut(Query) -> CoreResult<Value>> Handler for F {
    fn execute(&mut self, query: Query) -> CoreResult<Value> {
        self(query)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    id: u64,
    method: String,
    #[serde(default = "empty")]
    params: Value,
}

fn empty() -> Value {
    json!({})
}

#[derive(Serialize)]
#[serde(untagged)]
enum Reply<'a> {
    Failure {
        error: Failure,
        id: Option<u64>,
        ok: bool,
    },
    Success {
        id: Option<u64>,
        ok: bool,
        result: &'a Value,
    },
}

#[derive(Serialize)]
struct Failure {
    code: &'static str,
}

// One complete line per write. Large pages otherwise cross the pipe in
// kilobyte fragments, each with its own system call and reader wakeup.
fn encode(id: Option<u64>, result: Result<Value, &'static str>) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    match result {
        Ok(mut result) => {
            filter_urls(&mut result);
            let reply = Reply::Success {
                id,
                ok: true,
                result: &result,
            };
            serde_json::to_writer(&mut bytes, &reply)?;
        }
        Err(code) => {
            let reply = Reply::Failure {
                error: Failure { code },
                id,
                ok: false,
            };
            serde_json::to_writer(&mut bytes, &reply)?;
        }
    }
    bytes.push(b'\n');
    Ok(bytes)
}

struct Sending<W> {
    output: W,
    /// Sequence number of the next reply on the wire.
    next: u64,
    ready: BTreeMap<u64, Vec<u8>>,
    error: Option<io::Error>,
}

struct Replies<W> {
    state: Mutex<Sending<W>>,
    sent: Condvar,
}

impl<W: Write> Replies<W> {
    fn new(output: W) -> Self {
        Self {
            state: Mutex::new(Sending {
                output,
                next: 0,
                ready: BTreeMap::new(),
                error: None,
            }),
            sent: Condvar::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, Sending<W>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until at most `unsent` of the issued requests lack a reply.
    fn wait(&self, issued: u64, unsent: u64) -> io::Result<u64> {
        let mut state = self.state();
        while state.error.is_none() && issued - state.next > unsent {
            state = self
                .sent
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        match state.error.take() {
            Some(error) => Err(error),
            None => Ok(state.next),
        }
    }

    fn finish(&self, sequence: u64, reply: io::Result<Vec<u8>>) {
        let mut state = self.state();
        let state = &mut *state;
        let result = reply.and_then(|bytes| {
            state.ready.insert(sequence, bytes);
            while let Some(bytes) = state.ready.remove(&state.next) {
                state.output.write_all(&bytes)?;
                state.output.flush()?;
                state.next += 1;
            }
            Ok(())
        });
        if let Err(error) = result {
            state.error.get_or_insert(error);
        }
        self.sent.notify_all();
    }
}

/// Reports a panicking worker instead of leaving the connection waiting.
struct Turn<'a, W: Write> {
    replies: &'a Replies<W>,
    sequence: u64,
    reply: Option<io::Result<Vec<u8>>>,
}

impl<W: Write> Drop for Turn<'_, W> {
    fn drop(&mut self) {
        let reply = self
            .reply
            .take()
            .unwrap_or_else(|| Err(io::Error::other("Request worker stopped")));
        self.replies.finish(self.sequence, reply);
    }
}

pub(super) fn serve(
    mut input: impl BufRead,
    output: impl Write + Send,
    mut handler: impl Handler,
) -> io::Result<()> {
    let replies = Replies::new(output);
    thread::scope(|scope| {
        let mut line = Vec::new();
        let mut issued = 0;
        let mut reading: Vec<(u64, String, Value)> = Vec::new();
        while let Some(oversized) = read_request(&mut input, &mut line)? {
            let sent = replies.wait(issued, MAX_UNSENT - 1)?;
            reading.retain(|(sequence, ..)| *sequence >= sent);

            let request = (!oversized && line.trim_ascii_start().starts_with(b"{"))
                .then(|| serde_json::from_slice::<Request>(&line).ok())
                .flatten();
            let id = request.as_ref().map(|r| r.id);
            let request = request.filter(|r| r.params.is_object());
            let query = request
                .as_ref()
                .and_then(|r| {
                    serde_json::from_value(json!({"method":r.method,"params":r.params})).ok()
                })
                .filter(Query::valid);
            let sequence = issued;
            issued += 1;

            let (Some(query), Some(request)) = (query, request) else {
                replies.finish(sequence, encode(id, Err("invalid")));
                continue;
            };
            // A repeated read waits for the first one and can use its cache.
            let repeated = reading
                .iter()
                .any(|(_, method, params)| *method == request.method && *params == request.params);
            if let Some(read) = (!repeated).then(|| handler.reader(&query)).flatten() {
                reading.push((sequence, request.method, request.params));
                let replies = &replies;
                thread::Builder::new()
                    .name("cortland-catalog-read".into())
                    .spawn_scoped(scope, move || {
                        let mut turn = Turn {
                            replies,
                            sequence,
                            reply: None,
                        };
                        turn.reply = Some(encode(id, read(query).map_err(error_code)));
                    })?;
            } else {
                replies.wait(sequence, 0)?;
                let result = handler.execute(query).map_err(error_code);
                replies.finish(sequence, encode(id, result));
            }
        }
        replies.wait(issued, 0).map(drop)
    })
}

// Headless callers can persist responses. Apply the same artwork policy as
// desktop session checkpoints, including nested albums and playlist tracks.
pub(super) fn filter_urls(value: &mut Value) {
    // Tracks on one album repeat its cover, so keep the last accepted URL.
    fn filter(value: &mut Value, accepted: &mut String) {
        match value {
            Value::Array(items) => items.iter_mut().for_each(|item| filter(item, accepted)),
            Value::Object(fields) => {
                for key in ["artwork_url", "logo_url", "wide_image", "motion_poster"] {
                    if let Some(art) = fields.get_mut(key)
                        && let Some(location) = art.as_str()
                        && location != accepted
                    {
                        if AppleCatalog::can_persist_artwork(location) {
                            location.clone_into(accepted);
                        } else {
                            *art = Value::Null;
                        }
                    }
                }
                for key in ["web_url", "url"] {
                    if let Some(link) = fields.get_mut(key)
                        && let Some(raw) = link.as_str()
                    {
                        *link = json!(MusicLink::parse(raw).map(|link| link.canonical_url()));
                    }
                }
                fields
                    .values_mut()
                    .for_each(|value| filter(value, accepted));
            }
            _ => {}
        }
    }
    filter(value, &mut String::new());
}

#[cfg(test)]
mod tests {
    use super::*;
    use cortland_core::CoreError;
    use std::sync::{
        Arc, Barrier,
        atomic::{AtomicUsize, Ordering},
    };

    /// Album reads can overlap. Every other request runs on the owner.
    struct Overlapping<F> {
        read: Arc<F>,
        unfinished: Arc<AtomicUsize>,
    }

    impl<F: Fn(&str) -> Value + Send + Sync + 'static> Overlapping<F> {
        fn new(read: F) -> Self {
            Self {
                read: Arc::new(read),
                unfinished: Arc::default(),
            }
        }
    }

    impl<F: Fn(&str) -> Value + Send + Sync + 'static> Handler for Overlapping<F> {
        fn execute(&mut self, query: Query) -> CoreResult<Value> {
            assert_eq!(self.unfinished.load(Ordering::Acquire), 0);
            match query {
                Query::Album { id } => Ok((self.read)(&id)),
                Query::Disconnect {} => Ok(json!(Arc::strong_count(&self.read))),
                _ => Err(CoreError::PlaylistChanged),
            }
        }

        fn reader(&self, query: &Query) -> Option<Reader> {
            if !matches!(query, Query::Album { .. }) {
                return None;
            }
            let read = self.read.clone();
            let unfinished = self.unfinished.clone();
            unfinished.fetch_add(1, Ordering::AcqRel);
            Some(Box::new(move |query| {
                let Query::Album { id } = query else {
                    unreachable!()
                };
                let result = read(&id);
                unfinished.fetch_sub(1, Ordering::AcqRel);
                Ok(result)
            }))
        }
    }

    fn albums(ids: &[&str]) -> String {
        ids.iter()
            .enumerate()
            .map(|(id, album)| {
                format!("{{\"id\":{id},\"method\":\"album\",\"params\":{{\"id\":\"{album}\"}}}}\n")
            })
            .collect()
    }

    fn replies(input: &str, handler: impl Handler) -> Vec<Value> {
        let mut output = Vec::new();
        serve(input.as_bytes(), &mut output, handler).unwrap();
        serde_json::Deserializer::from_slice(&output)
            .into_iter()
            .map(Result::unwrap)
            .collect()
    }

    #[test]
    fn overlapping_reads_reply_in_request_order_before_the_next_owner_request() {
        // Every read waits for all four, so a serial loop would never finish.
        let started = Barrier::new(4);
        let handler = Overlapping::new(move |id: &str| {
            started.wait();
            if id == "1" {
                thread::sleep(std::time::Duration::from_millis(20));
            }
            json!(id)
        });
        let input = albums(&["1", "2", "3", "4"])
            + r#"{"id":4,"method":"beginPlaylistEdit","params":{"id":"p.a"}}
{"id":5,"method":"unknown"}
{"id":6,"method":"disconnect"}"#;
        let failure = |id: u64, code: &str| json!({"id":id,"ok":false,"error":{"code":code}});
        assert_eq!(
            replies(&input, handler),
            [
                json!({"id":0,"ok":true,"result":"1"}),
                json!({"id":1,"ok":true,"result":"2"}),
                json!({"id":2,"ok":true,"result":"3"}),
                json!({"id":3,"ok":true,"result":"4"}),
                failure(4, "playlistChanged"),
                failure(5, "invalid"),
                // Workers released their account reader before disconnect ran.
                json!({"id":6,"ok":true,"result":1}),
            ]
        );
    }

    #[test]
    fn reads_are_bounded_and_repeated_requests_never_overlap() {
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let handler = |active: &Arc<AtomicUsize>, peak: &Arc<AtomicUsize>| {
            let (active, peak) = (active.clone(), peak.clone());
            Overlapping::new(move |id: &str| {
                peak.fetch_max(active.fetch_add(1, Ordering::AcqRel) + 1, Ordering::AcqRel);
                thread::sleep(std::time::Duration::from_millis(5));
                active.fetch_sub(1, Ordering::AcqRel);
                json!(id)
            })
        };
        let ids = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
        assert_eq!(replies(&albums(&ids), handler(&active, &peak)).len(), 9);
        assert!(peak.swap(0, Ordering::AcqRel) <= MAX_UNSENT as usize);
        assert_eq!(
            replies(&albums(&["7"; 5]), handler(&active, &peak)).len(),
            5
        );
        assert_eq!(peak.load(Ordering::Acquire), 1);
    }

    #[test]
    fn closed_output_ends_the_connection() {
        struct Closed;
        impl Write for Closed {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let error = serve(
            albums(&["1", "2", "3"]).as_bytes(),
            Closed,
            Overlapping::new(|id: &str| json!(id)),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    }
}
