//! Loopback probe and optional reverse-proxy endpoint. Only custom signed
//! tokens embed the configured origin.
use crate::{
    assets::Assets,
    signer::{Issuer, now},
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
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{net::TcpListener, runtime::Builder, sync::Semaphore, time::timeout};

enum Source {
    Signed(Issuer),
    Web {
        origin: String,
        token: cortland_apple::WebDeveloperToken,
    },
}

struct Endpoint {
    source: Source,
    recent: Mutex<Option<(u64, Bytes)>>,
    assets: Assets,
}

impl Endpoint {
    fn new(issuer: Issuer) -> Self {
        Self {
            source: Source::Signed(issuer),
            recent: Mutex::new(None),
            assets: Assets::default(),
        }
    }

    // A burst of page loads needs one signature. Never reuse a token issued
    // in the future after a clock correction.
    fn token(&self, now: u64) -> Result<Bytes, StatusCode> {
        let issuer = match &self.source {
            Source::Web { token, .. } => {
                return token
                    .get()
                    .map(Bytes::from)
                    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE);
            }
            Source::Signed(issuer) => issuer,
        };
        let mut recent = self
            .recent
            .lock()
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        if let Some((issued, token)) = &*recent
            && now.checked_sub(*issued).is_some_and(|age| age < 60)
        {
            return Ok(token.clone());
        }
        let token = Bytes::from(issuer.issue(now));
        *recent = Some((now, token.clone()));
        Ok(token)
    }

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
        let origin = match &self.source {
            Source::Signed(issuer) => issuer.origin(),
            Source::Web { origin, .. } => origin.as_str(),
        };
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
        self.token(now().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?)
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
            .header("Referrer-Policy", "no-referrer")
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

pub(super) fn serve(issuer: Issuer, port: u16) -> Result<(), &'static str> {
    run(port, |_| Endpoint::new(issuer))
}

fn web(origin: String, assets: Assets) -> Endpoint {
    Endpoint {
        source: Source::Web {
            origin,
            token: Default::default(),
        },
        recent: Mutex::default(),
        assets,
    }
}

pub(super) fn serve_web(origin: String, port: u16) -> Result<(), &'static str> {
    run(port, |_| web(origin, Assets::default()))
}

pub(super) fn local(assets: Assets) -> Result<(), &'static str> {
    run(0, |port| {
        let origin = format!("http://127.0.0.1:{port}");
        println!("{origin}/");
        web(origin, assets)
    })
}

fn run(port: u16, endpoint: impl FnOnce(u16) -> Endpoint) -> Result<(), &'static str> {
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
        ));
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
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::SigningKey;

    fn endpoint() -> Endpoint {
        Endpoint::new(
            Issuer::new(
                SigningKey::from_slice(&[1; 32]).unwrap(),
                "TEAM123456",
                "KEY1234567",
                "https://music.example:8443",
            )
            .unwrap(),
        )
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
        let endpoint = web("http://127.0.0.1:4321".into(), Assets::default());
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
    fn rotates_tokens_and_discards_future_issues() {
        let endpoint = endpoint();
        let first = endpoint.token(100).unwrap();
        assert_eq!(first, endpoint.token(159).unwrap());
        let rotated = endpoint.token(160).unwrap();
        assert_ne!(first, rotated);
        assert_ne!(rotated, endpoint.token(159).unwrap());
    }

    #[test]
    fn returns_only_an_uncacheable_same_origin_response() {
        let endpoint = endpoint();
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
    fn rejects_untrusted_or_personalized_requests_before_signing() {
        let endpoint = endpoint();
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
        assert!(endpoint.recent.lock().unwrap().is_none());
    }
}
