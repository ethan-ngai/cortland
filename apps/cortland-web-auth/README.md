# Browser authorization experiment

This tests the browser half of [the Apple Music plan](../../APPLE_MUSIC_PLAN.md). Cortland owns the Rust source. Trunk and wasm-bindgen generate the loader and browser bindings. Apple supplies [MusicKit on the Web](https://developer.apple.com/musickit/) and handles account entry. The page has no desktop callback, subscriber token export, analytics or player.

## Prepare an isolated test

Use a registered MusicKit identity, a dedicated HTTPS origin and an offline signing machine. Keep the private key outside the repository, web root and app bundle. From the repository root, with the wasm32-unknown-unknown standard library, Trunk and matching wasm-bindgen CLI installed, run the following. The environment variables name the team, key ID, canonical HTTPS origin without a trailing slash and path to the private key.

```sh
(cd apps/cortland-web-auth && trunk build)
cargo run -p cortland-web-auth -- "$TEAM_ID" "$KEY_ID" "$HTTPS_ORIGIN" "$KEY_PATH" apps/cortland-web-auth/dist/music-token
```

Publish only the contents of the fresh dist directory at the origin root. Serve /music-token as plain text without redirects and with Cache-Control set to no-store. Disable framing and third-party analytics. The [developer token](https://developer.apple.com/documentation/applemusicapi/generating-developer-tokens) expires in 15 minutes. Rebuild for a new run. The native signer refuses to overwrite a file and never receives subscriber data.

## Verify

Use a clean browser profile. Check popup blocking, cancellation, retry and Apple consent. A cached grant must be disconnected first. Success requires a storefront and a valid library response, including an empty library. Disconnect and reload to confirm sign-out. Record only the browser, OS, build and outcome. Keep network traces private.

A successful browser check leaves native access unverified. Do not copy tokens from the browser. The independent native acceptance test is documented in the [workspace README](../../README.md).
