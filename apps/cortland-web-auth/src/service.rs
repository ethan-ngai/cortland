//! Loopback probe and optional reverse-proxy endpoint. Only custom signed
//! tokens embed the configured origin.
use crate::assets::Assets;
use http_body_util::Full;
use hyper::{
    Method, Request, Response, StatusCode, body::Bytes, header, server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use std::{convert::Infallible, net::Ipv4Addr, sync::Arc, time::Duration};
use tokio::{net::TcpListener, runtime::Builder, sync::Semaphore, time::timeout};

struct Endpoint {
    origin: String,
    token: Box<dyn Fn() -> Result<Bytes, StatusCode> + Send + Sync>,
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
        (self.token)().map(|value| ("text/plain; charset=utf-8", value))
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
            token: Box::new(move || {
                issuer.token(crate::signer::now().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?)
            }),
            assets: Assets::default(),
        })
    })
}

fn web(
    origin: String,
    assets: Assets,
    supplied: Option<String>,
    on_first_token: impl Fn(&str) + Send + Sync + 'static,
) -> Result<Endpoint, &'static str> {
    use cortland_apple::WebDeveloperToken;
    let token = match supplied {
        Some(value) => WebDeveloperToken::for_origin(value, &origin)
            .map_err(|_| "Invalid or expired web developer token for this origin")?,
        None => WebDeveloperToken::default(),
    };
    let first = std::sync::Once::new();
    Ok(Endpoint {
        origin,
        token: Box::new(move || {
            let value = token.get().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
            first.call_once(|| on_first_token(&value));
            Ok(Bytes::from(value))
        }),
        assets,
    })
}

pub(super) fn serve_web(origin: String, port: u16) -> Result<(), &'static str> {
    run(port, None, |_| {
        web(origin, Assets::default(), crate::browser_token()?, |_| {})
    })
}

// Compare the first browser token only. A blocked native request must
// never delay MusicKit startup or change the browser's authorization state.
fn compare_native_access(token: &str) {
    let developer = token.to_owned();
    let launched = std::thread::Builder::new()
        .name("cortland-catalog-check".into())
        .spawn(
            move || match cortland_apple::MusicSession::check_developer_access(developer) {
                Ok(()) => eprintln!("Native catalog accepted the browser developer token."),
                Err(cortland_core::CoreError::DeveloperAccessDenied(status)) => {
                    eprintln!("Native catalog denied the browser developer token (HTTP {status}).")
                }
                Err(_) => eprintln!("Could not verify native catalog access."),
            },
        );
    if launched.is_err() {
        eprintln!("Could not start the native catalog check.");
    }
}

pub(super) fn local(
    port: u16,
    assets: Assets,
    supplied: Option<String>,
    lifetime: Option<Duration>,
    ready: impl FnOnce(u16) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    run(port, lifetime, |port| {
        let endpoint = web(
            format!("http://127.0.0.1:{port}"),
            assets,
            supplied,
            compare_native_access,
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

    #[test]
    fn fixed_origin_compares_only_the_first_served_browser_token() {
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
        use std::sync::mpsc;

        let origin = "http://127.0.0.1:4321";
        let encode = |v: serde_json::Value| URL_SAFE_NO_PAD.encode(v.to_string());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let token = format!(
            "{}.{}.{}",
            encode(serde_json::json!({"alg":"ES256","kid":"ABCD123456"})),
            encode(
                serde_json::json!({"iss":"TEAM123456","iat":now,"exp":now+600,"origin":[origin]})
            ),
            URL_SAFE_NO_PAD.encode([0; 64])
        );
        let (send, received) = mpsc::channel();
        let endpoint = web(
            origin.into(),
            Assets::default(),
            Some(token.clone()),
            move |value| {
                send.send(value.to_owned()).unwrap();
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
                Some(token),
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
            Some("private".into()),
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
            token: Box::new(token),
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
