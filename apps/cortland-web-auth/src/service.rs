//! Loopback probe and optional reverse-proxy endpoint. Only custom signed
//! tokens embed the configured origin.
use crate::{
    assets::Assets,
    token::{self, Override, Source},
};
use http_body_util::Full;
use hyper::{
    Method, Request, Response, StatusCode, body::Bytes, header, server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use std::{
    convert::Infallible,
    net::Ipv4Addr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{net::TcpListener, runtime::Builder, sync::Semaphore, time::timeout};

struct Endpoint {
    origin: String,
    token: Box<dyn Fn(bool) -> Result<Bytes, StatusCode> + Send + Sync>,
    assets: Assets,
}

impl Endpoint {
    fn content<B>(&self, request: &Request<B>) -> Result<(&'static str, Bytes), StatusCode> {
        let token = request.uri() == "/music-token";
        let asset = if token {
            None
        } else {
            Some(
                self.assets
                    .get(&request.uri().to_string())
                    .ok_or(StatusCode::NOT_FOUND)?,
            )
        };
        if request.method() != Method::GET {
            return Err(StatusCode::METHOD_NOT_ALLOWED);
        }
        let headers = request.headers();
        let single = |name: &str, expected: &str| {
            let mut values = headers.get_all(name).iter();
            values.next().is_some_and(|v| v == expected) && values.next().is_none()
        };
        let origin = self.origin.as_str();
        let direct = request.uri() == "/" && single("sec-fetch-site", "none");
        if !single(
            "host",
            origin
                .trim_start_matches("https://")
                .trim_start_matches("http://"),
        ) || (!direct && !single("sec-fetch-site", "same-origin"))
            || (headers.contains_key(header::ORIGIN) && !single("origin", origin))
            || (token && headers.contains_key(header::COOKIE))
            || headers.contains_key(header::AUTHORIZATION)
            || headers.contains_key("music-user-token")
            || headers.contains_key("media-user-token")
        {
            return Err(StatusCode::FORBIDDEN);
        }
        if headers.contains_key(header::TRANSFER_ENCODING)
            || (headers.contains_key(header::CONTENT_LENGTH) && !single("content-length", "0"))
        {
            return Err(StatusCode::BAD_REQUEST);
        }
        if let Some(asset) = asset {
            return Ok(asset);
        }
        (self.token)(single("x-cortland-recheck", "1"))
            .map(|value| ("text/plain; charset=utf-8", value))
    }

    fn respond<B>(&self, request: &Request<B>) -> Response<Full<Bytes>> {
        let (status, mime, bytes) = match self.content(request) {
            Ok((mime, bytes)) => (StatusCode::OK, mime, bytes),
            Err(status) => (status, "text/plain", Bytes::new()),
        };
        let mut builder = Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, mime)
            // The Apple consent popup needs its opener's origin to return.
            .header("Referrer-Policy", "strict-origin")
            .header(header::CACHE_CONTROL, "no-store")
            .header("X-Content-Type-Options", "nosniff")
            .header("Cross-Origin-Resource-Policy", "same-origin")
            .header(
                "Content-Security-Policy",
                "frame-ancestors 'none'; base-uri 'none'; object-src 'none'",
            );
        if status == StatusCode::METHOD_NOT_ALLOWED {
            builder = builder.header(header::ALLOW, "GET");
        }
        builder.body(Full::new(bytes)).expect("static headers")
    }
}

#[cfg(feature = "project-signer")]
pub(super) fn serve(issuer: crate::signer::Issuer, port: u16) -> Result<(), &'static str> {
    run(port, None, |_| {
        Ok(Endpoint {
            origin: issuer.origin().to_owned(),
            token: Box::new(move |_| {
                issuer.token(crate::signer::now().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?)
            }),
            assets: Assets::default(),
        })
    })
}

// Bind the native result to the value actually served. A late response for a
// previous page must never invalidate its replacement.
struct ServedToken {
    value: String,
    rejected: AtomicBool,
}

fn web(
    origin: String,
    assets: Assets,
    supplied: Option<Override>,
    on_new_token: impl Fn(&Arc<ServedToken>) + Send + Sync + 'static,
) -> Result<Endpoint, &'static str> {
    let token = Source::new(&origin, supplied)?;
    let last = std::sync::Mutex::new(None::<Arc<ServedToken>>);
    Ok(Endpoint {
        origin,
        token: Box::new(move |browser_rejected| {
            // Serialize reads and comparisons so concurrent page loads see
            // each rotation once, including a return to a previous token.
            let mut last = last.lock().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
            let rejected = last
                .as_ref()
                .filter(|t| browser_rejected || t.rejected.load(Ordering::Relaxed))
                .map(|t| t.value.as_str());
            let value = token
                .get(rejected)
                .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
            if last.as_ref().is_none_or(|t| t.value != value) {
                let served = last.insert(Arc::new(ServedToken {
                    value: value.clone(),
                    rejected: AtomicBool::new(false),
                }));
                on_new_token(served);
            }
            Ok(Bytes::from(value))
        }),
        assets,
    })
}

pub(super) fn serve_web(origin: String, port: u16) -> Result<(), &'static str> {
    run(port, None, |_| {
        web(origin, Assets::default(), token::configured()?, |_| {})
    })
}

// Keep the native check off the browser request path.
fn native_check(token: &Arc<ServedToken>) {
    let developer = token.value.clone();
    let current = Arc::downgrade(token);
    let launched = std::thread::Builder::new()
        .name("cortland-catalog-check".into())
        .spawn(move || {
            let result = cortland_apple::MusicSession::check_developer_access(developer);
            let Some(token) = current.upgrade() else {
                return;
            };
            match result {
                Ok(()) => eprintln!("Native catalog accepted the browser developer token."),
                Err(cortland_core::CoreError::DeveloperAccessDenied(status)) => {
                    if status == 401 {
                        token.rejected.store(true, Ordering::Relaxed);
                    }
                    eprintln!("Native catalog denied the browser developer token (HTTP {status}).")
                }
                Err(_) => eprintln!("Could not verify native catalog access."),
            }
        });
    if launched.is_err() {
        eprintln!("Could not start the native catalog check.");
    }
}

pub(super) fn local(
    port: u16,
    assets: Assets,
    supplied: Option<Override>,
    lifetime: Option<Duration>,
    ready: impl FnOnce(u16) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    run(port, lifetime, |port| {
        let endpoint = web(
            format!("http://127.0.0.1:{port}"),
            assets,
            supplied,
            native_check,
        )?;
        ready(port)?;
        Ok(endpoint)
    })
}

fn run(
    port: u16,
    lifetime: Option<Duration>,
    endpoint: impl FnOnce(u16) -> Result<Endpoint, &'static str>,
) -> Result<(), &'static str> {
    let runtime = Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .map_err(|_| "Cannot start token service")?;
    runtime.block_on(async move {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
            .await
            .map_err(|_| "Cannot bind token service on loopback")?;
        let endpoint = Arc::new(endpoint(
            listener
                .local_addr()
                .map_err(|_| "Cannot read local port")?
                .port(),
        )?);
        let serve = accept(listener, endpoint);
        match lifetime {
            Some(duration) => timeout(duration, serve).await.unwrap_or(Ok(())),
            None => serve.await,
        }
    })
}

async fn accept(listener: TcpListener, endpoint: Arc<Endpoint>) -> Result<(), &'static str> {
    let slots = Arc::new(Semaphore::new(64));
    loop {
        let permit = slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| "Token service stopped")?;
        let (stream, _) = listener
            .accept()
            .await
            .map_err(|_| "Cannot accept connection")?;
        let endpoint = endpoint.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let service = service_fn(move |request: Request<hyper::body::Incoming>| {
                let endpoint = endpoint.clone();
                let (parts, _) = request.into_parts();
                async move {
                    let response = tokio::task::spawn_blocking(move || {
                        endpoint.respond(&Request::from_parts(parts, ()))
                    })
                    .await
                    .unwrap_or_else(|_| {
                        Response::builder()
                            .status(StatusCode::SERVICE_UNAVAILABLE)
                            .body(Full::default())
                            .unwrap()
                    });
                    Ok::<_, Infallible>(response)
                }
            });
            let connection = http1::Builder::new()
                .keep_alive(false)
                .max_buf_size(16 * 1024)
                .serve_connection(TokioIo::new(stream), service);
            // Discard transport errors without logging any request material.
            let _ = timeout(Duration::from_secs(35), connection).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn consent_can_return_to_the_opener_without_disclosing_paths() {
        let html = include_str!("../index.html");
        assert!(html.contains(r#"<meta name="referrer" content="strict-origin">"#));
        assert!(!html.contains("no-referrer"));
        let response = endpoint(|| Ok(Bytes::new())).respond(&request());
        assert_eq!(response.headers()["referrer-policy"], "strict-origin");
    }

    fn browser_jwt(origin: &str, lifetime: u64) -> String {
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
        let encode = |v: serde_json::Value| URL_SAFE_NO_PAD.encode(v.to_string());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        format!(
            "{}.{}.{}",
            encode(serde_json::json!({"alg":"ES256","kid":"ABCD123456"})),
            encode(
                serde_json::json!({"iss":"TEAM123456","iat":now,"exp":now+lifetime,"origin":[origin]})
            ),
            URL_SAFE_NO_PAD.encode([0; 64])
        )
    }

    #[test]
    fn rotation_revalidates_before_serving_and_compares_each_new_token_once() {
        use std::fs;
        let origin = "https://music.example:8443";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("token");
        let first = browser_jwt(origin, 600);
        let second = browser_jwt(origin, 1200);
        let provider = || Some(Override::File(path.clone()));
        let (send, received) = std::sync::mpsc::channel();
        assert!(web(origin.into(), Assets::default(), provider(), |_| panic!()).is_err());
        fs::write(&path, format!("{first}\r\n")).unwrap();
        let endpoint = web(origin.into(), Assets::default(), provider(), move |token| {
            send.send(Arc::downgrade(token)).unwrap();
        })
        .unwrap();
        assert!(received.try_recv().is_err());
        assert_eq!(endpoint.content(&request()).unwrap().1, first);
        let initial = received.try_recv().unwrap();
        assert_eq!(initial.upgrade().unwrap().value, first);

        for invalid in [
            browser_jwt(origin, 0),
            browser_jwt("https://other.example", 600),
            format!("{first}\n{second}"),
            format!("{first}\n\n"),
            "x".repeat(8195),
            "subscriber".into(),
        ] {
            fs::write(&path, invalid).unwrap();
            assert_eq!(
                endpoint.content(&request()),
                Err(StatusCode::SERVICE_UNAVAILABLE)
            );
        }
        fs::remove_file(&path).unwrap();
        assert_eq!(
            endpoint.content(&request()),
            Err(StatusCode::SERVICE_UNAVAILABLE)
        );
        assert!(received.try_recv().is_err());

        let next = dir.path().join("next");
        fs::write(&next, format!("{second}\n")).unwrap();
        fs::rename(next, &path).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| assert_eq!(endpoint.content(&request()).unwrap().1, second));
            }
        });
        assert!(initial.upgrade().is_none());
        let replacement = received.try_recv().unwrap();
        assert_eq!(replacement.upgrade().unwrap().value, second);
        assert!(received.try_recv().is_err());
        fs::write(&path, &first).unwrap();
        assert_eq!(endpoint.content(&request()).unwrap().1, first);
        assert!(replacement.upgrade().is_none());
        assert_eq!(received.try_recv().unwrap().upgrade().unwrap().value, first);
    }

    #[test]
    fn native_rejection_never_replaces_an_origin_bound_override() {
        let origin = "http://127.0.0.1:4321";
        let token = browser_jwt(origin, 600);
        let (send, received) = std::sync::mpsc::channel();
        let endpoint = web(
            origin.into(),
            Assets::default(),
            Some(Override::Inline(token.clone())),
            move |token| {
                token.rejected.store(true, Ordering::Relaxed);
                send.send(token.value.clone()).unwrap();
            },
        )
        .unwrap();
        assert!(endpoint.content(&request()).is_err());
        assert!(received.try_recv().is_err());
        let mut req = request();
        req.headers_mut()
            .insert(header::HOST, "127.0.0.1:4321".parse().unwrap());
        for _ in 0..2 {
            let (_, bytes) = endpoint.content(&req).unwrap();
            assert_eq!(bytes, token);
        }
        assert_eq!(received.try_recv().unwrap(), token);
        assert!(received.try_recv().is_err());
        assert!(
            web(
                "http://127.0.0.1:4322".into(),
                Assets::default(),
                Some(Override::Inline(token)),
                |_| panic!()
            )
            .is_err()
        );
    }

    #[test]
    fn busy_origin_does_not_switch_ports_or_launch_the_browser() {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        assert_eq!(
            local(port, Assets::default(), None, None, |_| panic!()),
            Err("Cannot bind token service on loopback")
        );
    }

    #[test]
    fn invalid_browser_override_rejects_launch_before_opening_a_tab() {
        let result = local(
            0,
            Assets::default(),
            Some(Override::Inline("private".into())),
            None,
            |_| panic!(),
        );
        assert_eq!(
            result,
            Err("Invalid or expired web developer token for this origin")
        );
    }

    #[test]
    fn launch_failure_closes_the_bound_listener() {
        let mut address = None;
        let result = local(0, Assets::default(), None, None, |port| {
            address = Some((Ipv4Addr::LOCALHOST, port));
            assert!(std::net::TcpListener::bind(address.unwrap()).is_err());
            Err("browser unavailable")
        });
        assert_eq!(result, Err("browser unavailable"));
        assert!(std::net::TcpListener::bind(address.unwrap()).is_ok());
    }

    #[test]
    fn expiry_releases_the_listener_even_with_an_incomplete_request() {
        use std::io::{Read, Write};
        let mut connection = None;
        local(
            0,
            Assets::default(),
            None,
            Some(Duration::from_millis(50)),
            |port| {
                let mut stream = std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
                stream.write_all(b"GET / HTTP/1.1\r\n").unwrap();
                connection = Some(stream);
                Ok(())
            },
        )
        .unwrap();
        let mut stream = connection.unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        match stream.read(&mut [0]) {
            Ok(0) => {}
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => {}
            other => panic!("expected connection closure, got {other:?}"),
        }
    }

    fn endpoint(token: impl Fn() -> Result<Bytes, StatusCode> + Send + Sync + 'static) -> Endpoint {
        Endpoint {
            origin: "https://music.example:8443".into(),
            token: Box::new(move |_| token()),
            assets: Assets::default(),
        }
    }

    fn request() -> Request<()> {
        Request::get("/music-token")
            .header(header::HOST, "music.example:8443")
            .header("sec-fetch-site", "same-origin")
            .body(())
            .unwrap()
    }

    #[test]
    fn local_token_requests_require_the_original_loopback_port_and_origin() {
        let endpoint = web(
            "http://127.0.0.1:4321".into(),
            Assets::default(),
            None,
            |_| panic!(),
        )
        .unwrap();
        for (host, site) in [
            ("127.0.0.1:4322", "same-origin"),
            ("localhost:4321", "same-origin"),
            ("127.0.0.1:4321", "none"),
            ("127.0.0.1:4321", "cross-site"),
        ] {
            let req = Request::get("/music-token")
                .header(header::HOST, host)
                .header("sec-fetch-site", site)
                .body(())
                .unwrap();
            assert_eq!(endpoint.respond(&req).status(), StatusCode::FORBIDDEN);
        }
    }

    #[test]
    fn browser_refresh_requires_a_same_origin_request() {
        let endpoint = Endpoint {
            origin: "https://music.example:8443".into(),
            assets: Assets::default(),
            token: Box::new(|refresh| Ok(Bytes::from(vec![u8::from(refresh)]))),
        };
        let mut req = request();
        assert_eq!(endpoint.content(&req).unwrap().1.as_ref(), &[0]);
        req.headers_mut()
            .insert("x-cortland-recheck", "1".parse().unwrap());
        assert_eq!(endpoint.content(&req).unwrap().1.as_ref(), &[1]);
        req.headers_mut()
            .insert("sec-fetch-site", "cross-site".parse().unwrap());
        assert_eq!(endpoint.content(&req), Err(StatusCode::FORBIDDEN));
    }

    #[test]
    fn returns_only_an_uncacheable_same_origin_response() {
        let endpoint = endpoint(|| Ok(Bytes::from_static(b"token")));
        let mut request = request();
        request.headers_mut().insert(
            header::ORIGIN,
            "https://music.example:8443".parse().unwrap(),
        );
        let response = endpoint.respond(&request);
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            response.headers()["cross-origin-resource-policy"],
            "same-origin"
        );
        assert!(
            !response
                .headers()
                .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
        );
        assert!(!response.headers().contains_key(header::SET_COOKIE));
    }

    #[test]
    fn rejects_untrusted_or_personalized_requests_before_token_lookup() {
        let endpoint = endpoint(|| panic!("untrusted request reached token provider"));
        for (name, value) in [
            ("host", "other.example"),
            ("host", "music.example"),
            ("origin", "https://other.example"),
            ("sec-fetch-site", "cross-site"),
            ("cookie", "session=private"),
            ("authorization", "Bearer private"),
            ("music-user-token", "private"),
            ("media-user-token", "private"),
            ("content-length", "1"),
            ("transfer-encoding", "chunked"),
        ] {
            let mut req = request();
            req.headers_mut().insert(name, value.parse().unwrap());
            assert!(endpoint.respond(&req).status().is_client_error());
        }
        for name in ["host", "sec-fetch-site"] {
            let mut req = request();
            req.headers_mut().remove(name);
            assert_eq!(endpoint.respond(&req).status(), StatusCode::FORBIDDEN);
            let mut duplicate = request();
            duplicate
                .headers_mut()
                .append(name, "other".parse().unwrap());
            assert_eq!(endpoint.respond(&duplicate).status(), StatusCode::FORBIDDEN);
        }
        for target in [
            "/",
            "/music-token?origin=other",
            "/music-token/",
            "https://other.example/music-token",
        ] {
            let mut req = request();
            *req.uri_mut() = target.parse().unwrap();
            assert_eq!(endpoint.respond(&req).status(), StatusCode::NOT_FOUND);
        }
        let mut req = request();
        *req.method_mut() = Method::POST;
        assert_eq!(
            endpoint.respond(&req).status(),
            StatusCode::METHOD_NOT_ALLOWED
        );
    }
}
