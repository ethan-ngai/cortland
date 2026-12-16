# Browser authorization experiment

This tests the browser half of [the Apple Music plan](../../APPLE_MUSIC_PLAN.md). Cortland owns the Rust source. Trunk and wasm-bindgen generate the loader and browser bindings. Apple supplies [MusicKit on the Web](https://developer.apple.com/musickit/) and handles account entry. The page has no desktop callback, subscriber token export, analytics or player.

## Prepare an isolated test

Use a [registered MusicKit identity](https://developer.apple.com/help/account/configure-app-capabilities/create-a-media-identifier-and-private-key/) and a dedicated HTTPS origin. Keep the private key outside the repository, web root and app bundle. Use the team ID, key ID, canonical HTTPS origin without a trailing slash and private key path in the commands below.

Install the wasm32-unknown-unknown standard library, Trunk and matching wasm-bindgen CLI. From the repository root run `(cd apps/cortland-web-auth && trunk build)`. Publish the fresh dist directory at the origin root. Disable framing and analytics. Choose one way to supply the [developer token](https://developer.apple.com/documentation/applemusicapi/generating-developer-tokens).

### Renewable tokens

On the signing host run

```sh
cargo run --locked --release -p cortland-web-auth -- serve "$TEAM_ID" "$KEY_ID" "$HTTPS_ORIGIN" "$KEY_PATH" 8787
```

Route only `GET /music-token` through the HTTPS reverse proxy to `http://127.0.0.1:8787/music-token` over HTTP/1.1. Preserve the public Host (including any nondefault port), Origin when present, and Sec-Fetch-Site. Reject request bodies, cookies and authorization headers at the proxy. Disable caching, redirects, response logging and cross-origin access. Serve static files separately. Do not publish an offline token alongside this endpoint.

The service binds only to loopback. The browser fetches without credentials. The signer checks for a same-origin browser request, signs only the configured origin, and shares a signature for up to 60 seconds. Headers alone cannot authenticate a caller. Treat the web developer token as visible to site visitors. Reload for a fresh token if the page has been open for 15 minutes. Restart the signer for a key change.

### One-off offline test

Run once per fresh build on the offline signing machine before publishing the directory.

```sh
cargo run --locked -p cortland-web-auth -- "$TEAM_ID" "$KEY_ID" "$HTTPS_ORIGIN" "$KEY_PATH" apps/cortland-web-auth/dist/music-token
```

Serve `/music-token` as plain text without redirects and with `Cache-Control: no-store`. The token expires in 15 minutes. The signer refuses to overwrite a file.

## Verify

Use a clean browser profile. Check popup blocking, cancellation, retry and Apple consent. A cached grant must be disconnected first. Success requires a storefront and a valid library response, including an empty library. Disconnect and reload to confirm sign-out. Record only the browser, OS, build and outcome. Keep network traces private.

A successful browser check leaves native access unverified. Do not copy tokens from the browser. The independent native acceptance test is documented in the [workspace README](../../README.md).

### Verification boundary

The probe requests its developer token from the same origin with redirects and caching disabled. It checks one storefront and up to one library song, rejecting malformed resources and API errors. Authorization or user token changes invalidate an in-progress check and clear any earlier success. Disconnect a replacement grant before trying again.

In disposable Chromium, the compiled Wasm initialized the Apple MusicKit v3 SDK through a local HTTPS proxy and the Rust signer with a disposable key. Two page loads sent no cookies to the signer even with a test cookie set. Apple network requests were blocked. A separate simulated SDK exercised cached grants, cancelled consent, malformed responses, API errors, revocation, token replacement, empty and populated libraries, and disconnection. Run `cargo test -p cortland-web-auth` for the Rust validation and grant lifecycle tests. Live consent, Apple API access and native handoff still require independent verification.
