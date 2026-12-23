//! Read numbered pages in order while later pages are already in flight.
use super::*;
use std::{collections::VecDeque, thread::ScopedJoinHandle};

const PAGES_AHEAD: usize = 5;

/// Only endpoints that report a total read ahead, so a stable list costs the
/// same requests as following each `next` link.
pub(super) struct PageReader<'scope, 'env: 'scope> {
    catalog: &'env AppleCatalog,
    scope: &'scope Scope<'scope, 'env>,
    token: Option<Arc<str>>,
    options: Vec<(String, String)>,
    total: Option<u64>,
    previous: Option<u64>,
    ahead: usize,
    pending: VecDeque<PendingPage<'scope>>,
}

struct PendingPage<'scope> {
    url: Url,
    offset: Option<u64>,
    page: ScopedJoinHandle<'scope, CoreResult<Page>>,
}

impl<'scope, 'env> PageReader<'scope, 'env> {
    pub(super) fn new(
        catalog: &'env AppleCatalog,
        scope: &'scope Scope<'scope, 'env>,
        token: Option<&str>,
        options: &[(&str, &str)],
        total: Option<u64>,
    ) -> Self {
        Self {
            catalog,
            scope,
            token: token.map(Into::into),
            options: options
                .iter()
                .map(|&(key, value)| (key.to_owned(), value.to_owned()))
                .collect(),
            total,
            previous: None,
            // Confirm one predicted link before trusting the page size.
            ahead: 1,
            pending: VecDeque::new(),
        }
    }

    fn url(&self, path: &str) -> CoreResult<Url> {
        let options: Vec<_> = self
            .options
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        continuation_url(path, &options)
    }

    fn spawn(&mut self, url: Url) {
        let (catalog, token, request) = (self.catalog, self.token.clone(), url.clone());
        self.pending.push_back(PendingPage {
            offset: offset(&url),
            url,
            page: self
                .scope
                .spawn(move || catalog.request(&request, token.as_deref())),
        });
    }

    /// Begin a page the caller already knows it needs.
    pub(super) fn start(&mut self, path: &str) {
        if let Ok(url) = self.url(path) {
            self.spawn(url);
        }
    }

    /// The server's `next` link stays authoritative. A page read ahead counts
    /// only when its URL matches exactly.
    pub(super) fn read(&mut self, path: &str) -> CoreResult<Page> {
        let url = self.url(path)?;
        let ready = self.pending.pop_front();
        let matched = ready.as_ref().is_some_and(|page| page.url == url);
        if ready.is_some() && !matched {
            self.pending.clear();
            self.ahead = 0;
        } else if matched && self.previous.is_some() {
            self.ahead = self.ahead.min(1) * PAGES_AHEAD;
        }
        self.read_ahead(&url);
        let page = ready
            .filter(|_| matched)
            .and_then(|ready| ready.page.join().ok()?.ok());
        let page = match page {
            Some(page) => page,
            None => {
                if matched {
                    // Apple may be limiting this client. Finish one page at a time.
                    self.ahead = 0;
                }
                self.catalog.request(&url, self.token.as_deref())?
            }
        };
        self.total = page.total().or(self.total);
        Ok(page)
    }

    fn read_ahead(&mut self, url: &Url) {
        let (Some(total), Some(current)) = (self.total, offset(url)) else {
            return;
        };
        let step = match self.previous.replace(current) {
            Some(previous) => current.checked_sub(previous),
            // The first continuation starts where the opening page ended.
            None => limit(url).or(Some(current)),
        };
        let Some(step) = step.filter(|&step| step > 0) else {
            return;
        };
        let mut last = match self.pending.back() {
            Some(page) => page.offset,
            None => Some(current),
        };
        while self.pending.len() < self.ahead
            && let Some(next) = last
                .and_then(|last| last.checked_add(step))
                .filter(|&next| next < total)
        {
            self.spawn(with_offset(url, next));
            last = Some(next);
        }
    }
}

fn number(url: &Url, name: &str) -> Option<u64> {
    url.query_pairs()
        .find(|(key, _)| key == name)?
        .1
        .parse()
        .ok()
}

fn offset(url: &Url) -> Option<u64> {
    number(url, "offset")
}

fn limit(url: &Url) -> Option<u64> {
    number(url, "limit")
}

/// Edit the raw query so every other parameter keeps the server's encoding.
fn with_offset(url: &Url, offset: u64) -> Url {
    let query = url
        .query()
        .unwrap_or_default()
        .split('&')
        .map(|pair| match pair.strip_prefix("offset=") {
            Some(_) => Cow::Owned(format!("offset={offset}")),
            None => Cow::Borrowed(pair),
        })
        .collect::<Vec<_>>()
        .join("&");
    let mut url = url.clone();
    url.set_query(Some(&query));
    url
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::AtomicUsize;

    const PAGE: usize = 100;

    struct Listener;

    impl TokenProvider for Listener {
        fn developer_or_web_token(&self) -> CoreResult<String> {
            Ok("developer".into())
        }

        fn media_user_token(&self) -> CoreResult<Option<String>> {
            Ok(Some("listener".into()))
        }
    }

    struct Server {
        songs: usize,
        reported: Option<usize>,
        /// Fail this offset once.
        fails: Mutex<Option<usize>>,
        /// Advance `next` by this many rows after the first continuation.
        later_page: usize,
        requests: Mutex<Vec<usize>>,
        running: AtomicUsize,
        most_running: AtomicUsize,
    }

    impl Server {
        fn new(songs: usize, reported: Option<usize>) -> Self {
            Self {
                songs,
                reported,
                fails: Mutex::default(),
                later_page: PAGE,
                requests: Mutex::default(),
                running: AtomicUsize::new(0),
                most_running: AtomicUsize::new(0),
            }
        }

        fn page(&self, offset: usize) -> serde_json::Value {
            let length = if offset > PAGE { self.later_page } else { PAGE };
            let end = (offset + length).min(self.songs);
            let rows: Vec<_> = (offset..end)
                .map(|row| {
                    json!({
                        "id": format!("i.{row}"), "type": "library-songs",
                        "attributes": {
                            "name": format!("Song {row}"), "artistName": "Artist", "albumName": "Album",
                            "playParams": {"id": format!("i.{row}"), "kind": "song", "isLibrary": true},
                        },
                    })
                })
                .collect();
            let mut page = json!({"data": rows});
            if end < self.songs {
                page["next"] = format!("/v1/me/library/playlists/p.mix/tracks?offset={end}").into();
            }
            if let Some(total) = self.reported {
                page["meta"] = json!({"total": total});
            }
            page
        }

        fn load(self: &Arc<Self>) -> CoreResult<(Vec<String>, Vec<usize>)> {
            let server = self.clone();
            let mut catalog = AppleCatalog::new(Arc::new(Listener), Some("us".into()));
            catalog.agent = ureq::config::Config::builder()
                .middleware(
                    move |request: ureq::http::Request<ureq::SendBody>,
                          _: ureq::middleware::MiddlewareNext| {
                        let url = Url::parse(&request.uri().to_string()).unwrap();
                        let (body, offset) = match offset(&url) {
                            Some(offset) => (server.page(offset as usize), offset as usize),
                            None => (
                                json!({"data": [{
                                    "id": "p.mix", "type": "library-playlists",
                                    "relationships": {"tracks": server.page(0)},
                                }]}),
                                0,
                            ),
                        };
                        server.requests.lock().unwrap().push(offset);
                        let running = server.running.fetch_add(1, Ordering::SeqCst) + 1;
                        server.most_running.fetch_max(running, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(5));
                        server.running.fetch_sub(1, Ordering::SeqCst);
                        let failed = server.fails.lock().unwrap().take_if(|at| *at == offset);
                        let status = if failed.is_some() { 429 } else { 200 };
                        Ok(ureq::http::Response::builder()
                            .status(status)
                            .body(ureq::Body::builder().data(body.to_string()))
                            .unwrap())
                    },
                )
                .build()
                .into();
            let mut appended = Vec::new();
            let playlist =
                catalog.fetch_playlist_progressively(
                    "p.mix",
                    true,
                    &mut |preview| match preview {
                        PlaylistPreview::Initial(playlist) => appended.extend(playlist.tracks),
                        PlaylistPreview::Append(tracks) => appended.extend(tracks),
                    },
                )?;
            let previews = appended.iter().map(|track| &track.id);
            assert!(
                playlist
                    .tracks
                    .iter()
                    .map(|t| &t.id)
                    .take(appended.len())
                    .eq(previews)
            );
            let mut requests = self.requests.lock().unwrap().clone();
            requests.sort_unstable();
            let ids = playlist.tracks.into_iter().map(|track| track.id).collect();
            Ok((ids, requests))
        }
    }

    fn ids(songs: usize) -> Vec<String> {
        (0..songs).map(|row| format!("i.{row}")).collect()
    }

    #[test]
    fn reported_totals_overlap_pages_without_extra_requests() {
        for songs in [40, 100, 101, 200, 1_234] {
            let server = Arc::new(Server::new(songs, Some(songs)));
            let (tracks, requests) = server.load().unwrap();
            assert_eq!(tracks, ids(songs));
            assert!(requests.into_iter().eq((0..songs).step_by(PAGE)));
            let most = server.most_running.load(Ordering::SeqCst);
            assert!(most <= PAGES_AHEAD + 1);
            assert!(songs < 1_000 || most > 1);
        }
    }

    #[test]
    fn unreported_totals_follow_one_link_at_a_time() {
        let server = Arc::new(Server::new(650, None));
        let (tracks, requests) = server.load().unwrap();
        assert_eq!(tracks, ids(650));
        assert_eq!(requests, [0, 100, 200, 300, 400, 500, 600]);
        assert_eq!(server.most_running.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn changed_page_size_returns_to_server_links() {
        let mut server = Server::new(1_000, Some(1_000));
        server.later_page = 70;
        let server = Arc::new(server);
        let (tracks, requests) = server.load().unwrap();
        assert_eq!(tracks, ids(1_000));
        let expected: Vec<_> = [0, 100]
            .into_iter()
            .chain((200..1_000).step_by(70))
            .collect();
        // Only the unconfirmed window may be wasted.
        assert!(expected.iter().all(|offset| requests.contains(offset)));
        assert!(requests.len() <= expected.len() + PAGES_AHEAD);
    }

    #[test]
    fn stale_totals_never_end_or_extend_a_playlist() {
        for reported in [0, 250, 5_000] {
            let server = Arc::new(Server::new(620, Some(reported)));
            let (tracks, requests) = server.load().unwrap();
            assert_eq!(tracks, ids(620));
            assert!(requests.len() <= 7 + PAGES_AHEAD);
        }
    }

    #[test]
    fn a_page_refused_ahead_of_time_is_read_again_in_order() {
        let server = Server::new(1_500, Some(1_500));
        *server.fails.lock().unwrap() = Some(700);
        let server = Arc::new(server);
        let (tracks, requests) = server.load().unwrap();
        assert_eq!(tracks, ids(1_500));
        assert_eq!(requests.iter().filter(|&&offset| offset == 700).count(), 2);
        assert_eq!(requests.len(), 16);
    }

    #[test]
    fn predicted_links_keep_the_servers_query() {
        let url = Url::parse("https://a.test/x?l=en%2DUS&offset=100&include%5Bsongs%5D=a").unwrap();
        assert_eq!(
            with_offset(&url, 200).as_str(),
            "https://a.test/x?l=en%2DUS&offset=200&include%5Bsongs%5D=a"
        );
    }
}
