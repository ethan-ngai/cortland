# Browser authorization experiment

This tests the browser half of [the Apple Music plan](../../APPLE_MUSIC_PLAN.md). Cortland owns the Rust source. Trunk and wasm-bindgen generate the loader and browser bindings. Apple supplies [MusicKit on the Web](https://developer.apple.com/musickit/) and handles account entry. The page has no desktop callback, subscriber token export, analytics or player.

## Local test without a signing key

Install the `wasm32-unknown-unknown` target, Trunk and the wasm-bindgen CLI version in Cargo.lock. From the workspace root run

```sh
(cd apps/cortland-web-auth && trunk build)
cargo run --locked -p cortland-desktop --no-default-features --features isolated-session -- --check-web-access apps/cortland-web-auth/dist
```

The desktop opens your system browser and prints the loopback URL. It skips account and player startup. The server stops after 15 minutes or on Ctrl+C. Expiry closes the listener only. Disconnect in the browser to revoke the browser grant.

For manual launch in a clean browser profile, run `cargo run --locked -p cortland-web-auth -- local apps/cortland-web-auth/dist` instead. Open the printed URL directly on the same device. This standalone server runs until Ctrl+C. To recheck the same browser origin after a restart, append the previous port after the directory in either command, for example `--check-web-access apps/cortland-web-auth/dist 59387`. If the port is busy the server fails without switching ports.

Use only your own trusted Trunk output for either command. The host checks the generated paths and Trunk preload digests at startup and serves that snapshot until it exits. After rebuilding, restart the host on the same port and reload the page. Select **Continue with Apple Music**. Enter account details only on Apple’s site. The browser verifies storefront and library access after consent. You can also select **Check personal uploads** directly. It signs you in if needed, verifies access, then checks pages of 100 library songs until it finds a candidate or reaches the end. Stop waiting cancels the scan. Pages overlap by one song to detect shifts. The browser rechecks the first candidate by exact library ID using the same playback identity rules as desktop. That request includes catalog, album and artist relationships and asks for the extended `inFavorites` field. It displays only metadata field names and whether Apple returned `hasLyrics` as true, false or missing. That flag cannot establish whether a separate lyrics attachment exists. The check requests no audio, local files or third-party lyrics.

**Stop waiting** cancels the local sign-in check or upload scan and ignores late results. Close any open Apple sign-in window separately. Stopping a check leaves existing access intact. Select **Disconnect this browser** to revoke it, then stop the server with Ctrl+C. The desktop never receives the browser grant in this experiment.

By default the local server binds an ephemeral IPv4 loopback port and serves only the generated HTML, loader, Wasm and developer-token endpoint. The Rust client downloads the public Music web entry module without subscriber credentials, resolves its Music developer token and caches it in memory. The binding and claims can change when Apple updates the site. A failed lookup stops the probe. Run `cargo test -p cortland-apple --lib live_public_developer_token -- --ignored` to check discovery against Apple’s public US storefront.

On the first successful local token fetch, the launcher checks the same developer token against the same catalog query with the native Rust client. The terminal reports only the outcome. Compare it with the developer status on the page. The native request includes neither a browser origin nor subscriber credentials. After a native HTTP 401, reloading the page rechecks the public developer token against Apple’s web bundle once the shared refresh interval has elapsed. Explicit overrides stay authoritative. The comparison repeats when the served developer token changes. It runs in the background and discards late results after rotation. Even if both checks pass, subscriber consent and permission to use a grant in the desktop app still require separate verification.

For a dedicated HTTPS test origin, run `cargo run --locked -p cortland-web-auth -- serve-web "$HTTPS_ORIGIN" 8787` and use the reverse-proxy settings below. This mode checks the request origin locally. It cannot change the origin claims in Apple’s public token.

## Using a developer token issued for this site

Before configuring MusicKit, the page checks developer access. On HTTP 401 it asks the same-origin token endpoint once for a replacement, subject to the shared public token refresh interval. It repeats the catalog check only if the token changed. Each catalog check and the refresh request time out after eight seconds. MusicKit starts once, even if the catalog check failed. It requests a fixed public catalog query from the actual browser origin without cookies or subscriber credentials. An HTTP 401 here is independent of the Apple Account sign-in. The page still permits consent, rechecking and disconnection so the two results can be compared.

Use a [developer JWT](https://developer.apple.com/documentation/applemusicapi/generating-developer-tokens) intended for distribution to web clients. Site visitors can read it. Never use a private key, Music User Token or native account credentials. For an origin-bound token, use the exact scheme, hostname and port listed in its origin claim. Apple verifies the signature.

For `local`, desktop `--check-web-access` and `serve-web`, configure at most one of these options.

- `CORTLAND_WEB_DEVELOPER_TOKEN_FILE` points to a regular file containing one browser developer JWT with an optional final LF or CRLF. Keep the file outside the repository and web root. To rotate, atomically replace the file and reload the page on the same origin.
- `CORTLAND_WEB_DEVELOPER_TOKEN` supplies the browser developer JWT directly. Restart the host to rotate it.

For example, with a token valid for `http://127.0.0.1:59387`, run

```sh
CORTLAND_WEB_DEVELOPER_TOKEN_FILE="$HOME/.config/cortland/web-developer.jwt" \
  cargo run --locked -p cortland-web-auth -- local apps/cortland-web-auth/dist 59387
```

The host checks token format, lifetime and any explicit origin list before launching. It reopens the configured file for each developer token request. Missing, invalid or expired replacements return HTTP 503 until a valid file is restored. Neither override falls back to the public token. Without either option the host still tries Apple's public Music web token, which failed the catalog check on the loopback origin.

## Optional comparison with a project signer

The default build excludes the project signer and its private-key handling. Only for this comparison, use a [registered MusicKit identity](https://developer.apple.com/help/account/configure-app-capabilities/create-a-media-identifier-and-private-key/) and a dedicated HTTPS origin. Keep the private key outside the repository, web root and app bundle. Use the team ID, key ID, canonical HTTPS origin without a trailing slash and private key path in the commands below.

Install the wasm32-unknown-unknown standard library, Trunk and matching wasm-bindgen CLI. From the repository root run `(cd apps/cortland-web-auth && trunk build)`. Publish the fresh dist directory at the origin root. Disable framing and analytics. Choose one way to supply the [developer token](https://developer.apple.com/documentation/applemusicapi/generating-developer-tokens).

### Project-signed renewable tokens

On the signing host run

```sh
cargo run --locked --release -p cortland-web-auth --features project-signer -- serve "$TEAM_ID" "$KEY_ID" "$HTTPS_ORIGIN" "$KEY_PATH" 8787
```

Route only `GET /music-token` through the HTTPS reverse proxy to `http://127.0.0.1:8787/music-token` over HTTP/1.1. Preserve the public Host (including any nondefault port), Origin when present, and Sec-Fetch-Site. Reject request bodies, cookies and authorization headers at the proxy. Disable caching, redirects, response logging and cross-origin access. Serve static files separately. Do not publish an offline token alongside this endpoint.

The service binds only to loopback. The browser fetches without credentials. The signer checks for a same-origin browser request, signs only the configured origin, and shares a signature for up to 60 seconds. Headers alone cannot authenticate a caller. Treat the web developer token as visible to site visitors. Reload for a fresh token if the page has been open for 15 minutes. Restart the signer for a key change.

### One-off offline test

Run once per fresh build on the offline signing machine before publishing the directory.

```sh
cargo run --locked -p cortland-web-auth --features project-signer -- "$TEAM_ID" "$KEY_ID" "$HTTPS_ORIGIN" "$KEY_PATH" apps/cortland-web-auth/dist/music-token
```

Serve `/music-token` as plain text without redirects and with `Cache-Control: no-store`. The token expires in 15 minutes. The signer refuses to overwrite a file.

## Verify

Use a clean browser profile. Check popup blocking, cancellation, retry and Apple consent. Use **Recheck Apple Music access** to validate an existing grant. Disconnect it first for a fresh consent test. Success requires a storefront and a valid library response, including an empty library. Disconnect and reload to confirm sign-out. Record only the browser, OS, build and outcome. Keep network traces private.

A successful browser check leaves native access unverified. Do not copy tokens from the browser. The independent native acceptance test is documented in the [workspace README](../../README.md).

### Verification boundary

The probe requests its developer token from the same origin with redirects and caching disabled. It checks one storefront and up to one library song, rejecting malformed resources and API errors. The page waits for MusicKit to finish authorization, including its own storefront check. If that check fails, the page can display an HTTP error when the browser exposes [a single matching response status](https://developer.mozilla.org/en-US/docs/Web/API/PerformanceResourceTiming/responseStatus) for the storefront request during this attempt. An early positive event is provisional. A duplicate signed-out event preserves the failure message. If the popup returns before the grant, the page accepts a late event for five seconds. After that, select Recheck to verify access. Authorization or user token changes during a request invalidate the check and clear any earlier success. If MusicKit still reports authorization, the page retries an interrupted check once from the beginning, discarding all previous pages. You can always start a new check after a change. The page uses `strict-origin` so the Apple consent popup can identify its opener without receiving a path or query. Avoid `no-referrer` on this page, including at a reverse proxy. See the [MusicKit popup failure report](https://developer.apple.com/forums/thread/837028).

On macOS arm64, clean Chrome sessions reached the Apple sign-in form on `idmsa.apple.com` with the public token through both loopback and an HTTPS proxy. Closing the popup enabled retry and retry reopened Apple sign-in. No credentials were entered. The native storefront API rejected pairing this token with a saved native subscriber grant. The original saved pair still passed the upload decoder test.

On December 16, 2026, clean Chromium and WebKit sessions tested the public developer token on `http://127.0.0.1:59387`. Chromium repeated the test on HTTPS localhost using `serve-web` behind a loopback reverse proxy with a pinned test certificate. All three loaded Apple’s hosted MusicKit v3 SDK. The SDK returned HTTP 200 for the public US storefront. Both the SDK and the page’s independent check received HTTP 401 for the same one-song catalog search. No subscriber credentials were involved. Apple [classifies HTTP 401 as a developer authorization error](https://developer.apple.com/documentation/applemusicapi/handling-requests-and-responses). These responses did not establish why the developer token was rejected.

A fresh Chromium check with the rebuilt page returned HTTP 401 from the live catalog. The second developer token fetch returned the same value, so the page stopped after one catalog request. Native catalog access also returned HTTP 401. No subscriber sign-in was attempted in this check. With simulated SDK and catalog responses, Chromium and WebKit both configured MusicKit once for success, HTTP 429, and HTTP 401 with either unchanged or rotated tokens. Only rotation triggered a second catalog request.

A separate run with the same SDK used a synthetic grant and simulated API responses. It verified the personalized storefront, library, upload scan and exact song lookup. The page distinguished HTTP 401, 403 and 429 without displaying raw SDK errors. After a simulated scan rejection, retry succeeded without another sign-in. Live subscriber access remains unverified.

In an earlier disposable Chromium test, the compiled Wasm initialized the Apple MusicKit v3 SDK through a local HTTPS proxy and the Rust signer with a disposable key. Two page loads sent no cookies to the signer even with a test cookie set. Apple network requests were blocked. A separate simulated SDK exercised cached grants, cancelled consent, malformed responses, API errors, revocation, token replacement, empty and populated libraries, and disconnection. Run `cargo test -p cortland-web-auth` for the Rust validation and grant lifecycle tests. Live consent, Apple API access and native handoff still require independent verification.
