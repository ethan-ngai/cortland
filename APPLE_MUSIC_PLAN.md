# Cortland Apple Music implementation plan

Start with Apple-hosted web sign-in on macOS, Windows and Linux. Cortland never receives an Apple Account password or verification code. A second, optional path uses system authorization on Apple devices. Ship no Android binaries, locally or behind a remote wrapper. Retain desktop, library, audio and headless service behavior.

**First milestone** — Demonstrate fresh sign-in and protected playback in isolated Rust tests. Full parity remains unproved. The two release-critical questions are whether Apple permits and supports a web grant usable by the native client, and whether an authorized non-Android provider can deliver protected playback with Cortland's controls and quality. Resolve both before investing in a replacement UI or removing the working backend.

## What counts as Rust

All Cortland-owned executable application, helper, service and authorization logic must be idiomatic Rust 2024. This includes any web bootstrap logic we own. No source rewriting, translated C++ layouts, generated native adapters, handwritten JavaScript, Swift or Objective-C bridges, or shadow implementation of an Android environment. Model the domain operations, use safe maintained crates first, and isolate unavoidable system FFI in reviewed platform modules with safety invariants.

The OS, browser and Apple-supplied SDKs are external dependencies. Inventory them, generated web bindings, third-party libraries, GPU shaders and build tooling separately. An Apple-hosted website runs Apple's code. If the requirement includes every instruction executed by those external components, this target cannot be described as 100% Rust. Any first-party native or web glue required outside Rust fails the implementation gate.

## Evidence and unknowns

| Capability | Current evidence | What closes it |
| --- | --- | --- |
| Library and personal uploads | A saved token pair passed storefront and library validation on macOS arm64. One personal upload decoded to EOF at 44.1 kHz from the beginning, midpoint and two seconds before the end without a helper, Store session or audio device. A separate muted playback run reached the default 48 kHz device through shared PCM. | Repeat with fresh web authorization, device output and transitions on all three OSes. |
| Fresh web authorization | The [Rust browser probe](apps/cortland-web-auth/README.md) reached Apple-hosted sign-in in a clean Chrome profile on macOS arm64 with the public web developer token. In a live loopback attempt Apple returned from sign-in, then MusicKit rejected its own storefront check and discarded the grant before Cortland could read the library. The SDK did not expose the storefront HTTP status. Compiled Wasm tests with simulated responses covered optional upload lookup, redacted metadata and disconnect during a pending request. | Complete consent, validate browser library access and demonstrate a permitted same-device handoff. Apple rejected the web developer token paired with an older native subscriber grant. |
| Protected catalog, radio and video | Current playback relies on the installed licensed runtime. AMuseic documents an [Android dependency for web lossless](https://github.com/ibratabian17/amuseic/blob/bab11f747037aa8d819f5e2da9e90becd9e079f6/docs/features/audio-quality-and-effects.md). | Demonstrate full-length playback for each format through a permitted provider, without Android or a web player. |
| Cloud-only custom lyrics | An upload played with no embedded lyrics. The Store reader requires separate authorization. Local files and LRCLIB can mask this gap. | Retrieve a known attachment with local files and third-party lookups disabled. Verify the correct account, cloud ID and text. |
| Apple system consent | A disposable Rust probe queried StoreKit status. The [token method is deprecated](https://developer.apple.com/documentation/storekit/skcloudservicecontroller/requestusertoken%28fordevelopertoken%3Acompletionhandler%3A%29?language=objc). | Test current MusicKit APIs on a registered, signed application using supportable Rust bindings. |

Use [AMuseic’s developer-token approach](https://github.com/ibratabian17/amuseic/blob/bab11f747037aa8d819f5e2da9e90becd9e079f6/crates/amuseic-api/src/client.rs#L336-L405). Cortland resolves the Music client’s actual developer-token binding in the public web module and caches it in memory until shortly before expiry. This depends on an undocumented web build layout. Without an Apple account, native requests with the public web token returned HTTP 200 for the US storefront but HTTP 401 for catalog search and album details on both `api.music.apple.com` and `amp-api.music.apple.com`. These requests did not claim an Apple web origin. With the loopback Origin and Referer on port 59387, the public token returned the same HTTP 200 for the US storefront and HTTP 401 for catalog search. Its declared HTTPS root was `apple.com`. The browser independently returned HTTP 401 on the same catalog query from the loopback page with cookies omitted and no subscriber grant. Repeating account sign-in cannot change that developer-only result. The browser probe waits for MusicKit’s authorization promise before checking subscriber access. A storefront response alone cannot establish catalog access. [Subscriber consent](https://developer.apple.com/documentation/applemusicapi/user-authentication-for-musickit) remains separate. No Cortland signing identity is required for this experiment.

On December 16, 2026, [AMuseic’s first matching JWT](https://github.com/ibratabian17/amuseic/blob/8393e572a13b52dc1b2f7afb50dfbb84ceef46cd/crates/amuseic-api/src/client.rs#L972-L989) matched Cortland’s Music binding in the live entry module. Its [native client](https://github.com/ibratabian17/amuseic/blob/8393e572a13b52dc1b2f7afb50dfbb84ceef46cd/crates/amuseic-api/src/client.rs#L493-L500) supplies Apple’s web origin. Its [authorization helper](https://github.com/ibratabian17/amuseic/blob/8393e572a13b52dc1b2f7afb50dfbb84ceef46cd/crates/amuseic-auth-helper/src/main.rs#L121-L253) injects code into a webview. Neither demonstrates authorization from Cortland’s browser origin. The [local host](apps/cortland-web-auth/README.md#using-a-developer-token-issued-for-this-site) can reload a browser developer JWT issued for that origin without a local signing key. [Apple describes subscriber permission as app- and device-specific](https://developer.apple.com/videos/play/wwdc2022/10148/). The [web authorization guide](https://js-cdn.music.apple.com/musickit/v3/docs/iframe.html?id=user-authorization--page) does not document a return to a native desktop client.

The keyless retest on port 59387 compared the served token in memory with a fresh download of the Music binding. They matched. The catalog response was HTTP 401 with an empty body, so no server explanation established the exact rejection reason. No subscriber data was sent. The public storefront still returned 200.

AMuseic’s [sign-in action](https://github.com/ibratabian17/amuseic/blob/8393e572a13b52dc1b2f7afb50dfbb84ceef46cd/crates/amuseic-app/src/bridge/auth.rs#L372-L410) launches the helper and consumes its result directly. Its [authorization URL and location hash parser](https://github.com/ibratabian17/amuseic/blob/8393e572a13b52dc1b2f7afb50dfbb84ceef46cd/crates/amuseic-musickit/src/storekit.rs#L670-L703) do not demonstrate a loopback callback. Apple requires a [signed developer token](https://developer.apple.com/documentation/applemusicapi/generating-developer-tokens). [Automatic issuance](https://developer.apple.com/documentation/musickit/using-automatic-token-generation-for-apple-music-api) depends on an app identifier with MusicKit enabled. Keep investigating the browser path without a project key. Validate developer access independently before asking for new subscriber consent.

## Delivery sequence

| Change | Deliverable | Dependency |
| --- | --- | --- |
| 1 | Redacted baseline reports, contract fixtures and a clean-room test build that refuses legacy profiles and helpers | Current desktop and service binaries |
| 2 | Disposable browser authorization and same-device library/upload proof | 1, public web developer token and fresh Apple consent |
| 3 | Protected playback proof by platform and format, including a record of exactly which controls the provider exposes | Start provider evaluation alongside 2, then verify with its grant |
| 4 | Cloud attachment and metadata comparison for a known upload | 2 and a separately authorized source where required |
| 5 | Shared session lifecycle, secure storage, account isolation and first-run web UI | Successful browser proof |
| 6 | Library, uploads, lyrics and CLI migration | 5, with direct attachments conditional on 4 |
| 7 | Licensed playback, audio features, device integrations and retirement of first-party C and Objective-C code | 3 and 5 |
| 8 | Optional Apple-device permissions and account reconciliation | 5, after the primary browser path |
| 9 | Fresh-install and upgrade candidates without Android, parity report and removal of legacy code | All required proofs, migration and release checks |

Keep each change independently reviewable. Start with a standalone Rust test that accepts an injected authorized session, shares the existing upload decoder and has no fallback to saved credentials. Use it as the acceptance test for change 2.

## Freeze the baseline and run the feasibility tests

Work on an opt-in build. Keep the previous release usable in a separate profile. Record OS, build, provider, authorization source, requested quality, observed output and pass/fail/blocked for every test. Keep identifiers, tokens, signed URLs, lyrics and library contents out of reports. Start with the [existing desktop acceptance matrix](TODO.md) and capture the two existing JSON-lines service contracts as golden request and response tests.

**Isolated build evidence on macOS arm64.** Build the three executables together with `--no-default-features --features isolated-session`. The three executables use the cloud and protocol modules of `cortland-native` with no optional features enabled. CI rejects any optional `cortland-native` feature in this dependency graph. Saved Music API tokens, Store profile files, Store login and password validation are excluded at compile time. An authenticated in-memory Store reader can still be attached. The saved-token decoder control uses `profile-tokens` separately from the isolated build. The regular build retains the licensed provider. With `isolated-session`, the desktop omits the profile and credential windows, the audio service omits account installation and credential export, and the library service omits profile startup. Only profile-backed playback installs the catalog provider. Upload playback has no runtime provider. Saved Store readers are injected separately. The three unstripped debug executables passed the symbol checks in [CI](.github/workflows/ci.yml). The regular desktop failed the same check as expected. The signed isolated bundle excluded Native Core and the Objective-C audio bridge even when packaging requested Native Core.

**Combined Cargo features.** When another target enables `cortland-audio/isolated-session`, the audio library excludes the legacy constructors and saved-profile entry points. Desktop reads that build decision before exposing sign-in or packaging Native Core. The combined macOS build passed both launch checks with the isolation marker present. On macOS arm64, the mixed desktop, audio and services executables also passed the same legacy-symbol checks as the isolated build. Default dependencies still compile legacy modules, even when the linker omits them. Use the clean command above for a dependency audit or distribution.

These checks cover linked symbols and packaging. They do not prove live browser authorization, protected playback, runtime network destinations or parity on other platforms. The regular build retains the existing provider.

### A. Prove web authorization from a clean machine

1. Start the local Rust browser probe with the Apple Music web developer token. The original signer is available only with the optional `project-signer` feature for independent comparison. Do not require a project key, copy a native subscriber grant into the browser or export a user token.
2. Run `cortland-desktop --check-web-access apps/cortland-web-auth/dist` from an isolated build with fresh Trunk output. Start in a clean browser with no Cortland profile or legacy runtime. The desktop opens the system browser. A minimal Cortland page on the loopback interface or a dedicated HTTPS origin invokes Apple's supported MusicKit authorization flow. Apple owns the account, passkey and verification screens. Evaluate Rust-to-WebAssembly bindings to the official SDK. No embedded credential form, injected script, cookie access or manual token import.
3. Verify which result the SDK makes available and whether Apple's terms and API support its use from the same native app on that device. Confirm origin behavior with real requests. Do not assume MusicKit behaves like a generic OAuth authorization-code service. Sign in with Apple alone does not establish Apple Music access.
4. Only if the grant can cross this boundary, test a one-time return bound to the initiating app. Prefer a documented provider handoff. For a Cortland-controlled return, use a short-lived, single-use challenge bound to a fresh device-held key. Pass only an opaque transaction reference in navigation. Deliver a permitted result encrypted to the initiating instance. Use a verified app link or an ephemeral loopback listener if supported. Reject mismatched origins, stale attempts, duplicate responses and callbacks after cancellation. Never put bearer tokens in URLs, command lines, logs or analytics. Apply [native browser authorization guidance](https://www.rfc-editor.org/rfc/rfc8252.html) where applicable.
5. In Rust, validate the grant with storefront and a one-song library read. Then page songs, find a validated upload, request its asset, decode and seek. Repeat after restart, revocation and reauthorization. Test cancellation, popup blocking, offline launch, an expired developer token, a second account and concurrent app instances.

**Pass** when fresh authorization reaches the native Rust client without password handling or an existing profile. A token usable only within the browser is a failed handoff. If it fails, retain the proof and investigate a supported provider integration. Do not silently switch to token scraping, a browser player or manual credentials.

### B. Prove protected playback independently, in parallel with A

1. Establish which sanctioned provider can authorize an Apple Music subscription and play the catalog on each OS. Obtain its API contract and test access. Evaluate official MusicKit playback on Apple hardware and seek a supported native playback offering for Windows and Linux. Apple documents browser playback for the web SDK. That SDK alone does not establish a native provider on those platforms. A generic [FairPlay Streaming SDK](https://developer.apple.com/streaming/fps/) does not grant rights to the Apple Music catalog. A browser demo or an [available quality badge](https://developer.apple.com/documentation/musickit/audiovariant) cannot close this test.
2. Test the provider with the web-authorized account first. Record whether separate consent is required, how to verify the same account and whether playback is provider-rendered or exposes an authorized audio pipeline. Keep licensed processing inside its supported boundary. If the provider owns output, explicitly measure which Cortland audio features survive.
3. On a clean machine, play full tracks in AAC, ALAC, Hi-Res ALAC and Dolby Atmos, plus protected live radio and a music video. Verify effective codec and stream format, sample rate, bit depth where observable, Atmos rendering or passthrough and actual device output. Record resampling and quality fallback separately. Test start, long seek, renewal, next-track handoff, cancellation and network interruption.
4. Repeat without any installed Native Core directory, Android libraries, helper processes or remote wrapper. Audit package contents, loaded libraries, child processes and allowed network destinations. An unknown output format stays unverified.

**Pass per platform and format** only with actual playback and applicable controls. If no supported provider exists, full parity is blocked on that platform. Continue independently useful library and upload work. Keep the old release available and obtain a provider agreement or an explicit scope change before replacing it.

### Personal upload device control

On macOS arm64, the Rust player opened a personal upload using a saved Music API token pair with the legacy account feature disabled. The device callback advanced the playback clock, pause held position, a paused seek moved to the final two seconds and resume drained the stream to completion. The decoder supplied 44.1 kHz PCM to a 48 kHz output. The player ran at zero app volume throughout. This verifies device progress without assessing audible quality.

A separate muted macOS run prepared the same upload as its own successor four seconds before EOF. With a one-second fade, the incoming playhead measured 1.022 seconds after the queue advanced. The first ten pages yielded no second eligible upload. Two distinct live uploads still need verification. The Rust transition tests compare converted PCM sample by sample and check manual skips. Both streams must share the same source rate, but the device rate can differ.

Stop other playback before running any device tests, including muted JOC checks. Muted renderers still use the audio device and can cause audible dropouts in other sessions.

Run one of these ignored tests with a default audio device and an upload longer than four seconds in the library. The saved control uses `CORTLAND_APPLE_PROFILE_DIR`. The isolated test requires an independently authorized session as described in the [token session instructions](README.md#apple-music-streaming).

```sh
cargo test -p cortland-audio --no-default-features --features profile-tokens,rust-spatial --lib live_device_saved_upload -- --ignored --nocapture
cargo test -p cortland-audio --no-default-features --features isolated-session --lib live_device_injected_upload -- --ignored --nocapture
```

### C. Prove cloud-only metadata

**Saved-profile observation on macOS arm64.** One validated upload returned `hasLyrics: false`. The new `uploadDetails` read attributed genre and track and disc numbers to the library, and album artist, composer and year to playback metadata. With local files and LRCLIB excluded, the optional attachment request returned `authRequired`. The decoder published its tag snapshot at readiness for next-track preparation, direct seeks and a decoder handoff. On the same upload, the handoff used the final position supplied after preparation. Every decoded sample from that position to EOF matched a direct seek two seconds before the end. This exercised the stream worker without a device or mixer. No supported embedded tags were present. This does not establish absence of an attachment.

**Live upload fields.** On macOS arm64, an exact library read with `extend=inFavorites` returned the favorite state omitted by the default response. The library returned `hasLyrics`. Neither its attributes nor the playback asset metadata included lyric text. A saved token pair also played the upload to the muted output device with no Origin header on the playback request. These results apply to this upload and existing session only.

**Embedded lyrics fixture.** The shared local and stream reader converts [ID3 SYLT](https://id3.org/id3v2.4.0-frames) lyrics with ordered, in-range millisecond clocks to enhanced LRC. MPEG frame counts remain untimed. An encoded ID3v2.3 fixture preserved syllable boundaries, line breaks and all 16,000 PCM samples in one resolution. The live upload still had no embedded tags. The headless metadata service does not start playback to probe a remote file.

Use an account-owned upload with known custom lyrics and no catalog match. Independently compare the library response, cloud playback metadata, streamed file tags and an authorized cloud attachment. Disable local lookup and LRCLIB for the cloud proof. Check composer, artwork, release date, track and disc numbers, grouping, comments, play history, rating and audio properties where provided. Test an upload without lyrics as a negative control.

Test whether there is an authorized same-account Store or equivalent cloud API available to web users. A Music User Token alone has not established that access. Preserve the distinction between unauthorized, unavailable, absent and transient failure. If a separate provider cannot be authorized without a password passing through Cortland, mark direct attachments blocked. Apple-device consent is a later independent experiment.

## Establish one shared session model

| Owner | Responsibility |
| --- | --- |
| `cortland-core` | Keep `CatalogProvider`, `PlaybackEngine`, `TokenProvider` and `SecretStore`. Add typed session state, capabilities and recovery reasons only where callers need them. No OS, GPUI or network code. |
| `cortland-apple` | Apple API requests, storefront, library identities, account validation, pagination, lyrics, response caching and retry policy. |
| `cortland-native` | Reuse Rust cloud, attachment, upload and bounded protocol code. Replace path-based session assumptions with an injected account context. Retire launcher, helper and installation code after parity. |
| `cortland-platform` | Browser launch, return delivery, OS credential storage, media controls and optional Apple system consent. Use narrowly scoped platform bindings. |
| `cortland-audio` | Select permitted playback by track, account, output and actual provider capability. Preserve Rust decoding, seeking and output wherever allowed. |
| `cortland-ui` and desktop | Presentation and composition only. Drive the existing player and account views from shared state. |
| `cortland-services` and `cortland-audio` CLI | Share the same authorized sessions, policies and cancellation as desktop. No new path for password input or token export. |

Model signed-out, authorizing, ready, renewal-required and disconnecting transitions. Track library, uploads, licensed playback, direct cloud attachments and Apple-device extras independently. Grant access only on positive evidence. Apply account, regional, subscription, track and output restrictions at selection time. A rejected media request must not repeatedly sign the user out of library access.

Use a random local account slot and generation counter. Validate a pending connection before atomically replacing the active one. Cancel old requests and reject late results. Persist secrets through Keychain, Windows Credential Manager or Linux Secret Service. Use memory-only mode when safe storage is unavailable. Keep settings, logs, crash reports and queue files free of tokens. Coalesce renewal, retry a safe read once and reconcile uncertain writes by readback. Restore a queue only with verified continuity or explicit user confirmation. Token hashes, storefronts and email guesses cannot establish identity.

## Deliver the browser-first experience

Replace the default email, password and code screens with **Continue with Apple Music**, browser waiting, cancel, retry and a clear return path. Preserve demo mode, account switching and offline recovery. Show what each permission enables. Reuse the existing design system, accessibility and motion rules. Complete authorization before changing a saved account. On disconnect, stop playback and background work, revoke where supported, clear local secrets and invalidate other windows and services.

Replace the current split between catalog-only startup and profile-based streaming in `apps/cortland-desktop/src/main.rs`. Compose `AppleCatalog` and `StreamConfig::uploads` from the same authorized provider. Attach only verified additional capabilities. For headless use, let a user authorize on that same machine through the desktop or browser. A service without an authorized session returns a typed error. Preserve protocol versions, add capability discovery and keep every existing method covered.

## Complete library, metadata and lyrics

**Read-only service evidence on macOS arm64.** With a saved profile, the Rust JSON-lines service returned all four discovery feeds without an incomplete flag. Live reads also passed for catalog membership, rating, editable-playlist lookup, nonempty playlist entries, album discovery, popular tracks, artist search, similar artists and song candidates. These checks used no fresh web grant and performed no writes.

- Exercise all library sections, catalog and personal search, library-only songs, album and artist links, playlist folders, pinned and editable playlists, ratings, favorites, recommendations, Replay and artwork. Verify writes on a disposable library with server readback, duplicates, unavailable rows, pagination races and concurrent edits.
- Preserve distinct catalog, library, playlist occurrence, playback and cloud recording IDs. Require validated play parameters for uploads. Keep unavailable rows editable and exclude them from playback. Ordinary play starts on available pages, shuffle waits for the complete source.
- Stream personal uploads once from Apple. Use bounded range reads, fresh URLs on renewal, cancellation and the decoder's existing metadata probe. Local matching is optional and metadata-only. Never trigger per-row playback or attachment requests during browsing. Cache tags by account, entry and confirmed content identity.
- Merge fields with explicit provenance. Preserve verified local originals, fill gaps with stream and playback metadata, and request cloud attachments lazily. Keep direct cloud queries free of fallback text. A false catalog lyrics flag cannot rule out uploaded lyrics.
- Preserve plain text, TTML, LRC, enhanced LRC and LRCLIB LyricsFile. Validate timestamps and offsets, retain untimed text when syntax is ambiguous and never fabricate seek points. Test translations, duet voices, line and word timing, outdated cache entries and the first-buffer race. Keep optional LRCLIB anonymous, bounded, rate-limited and secondary to the user's own text.

## Complete playback and remove the legacy runtime

Implement only the provider contracts proven in B. Reuse the existing Rust stream worker, decoder and playback state machine. Preserve queue edits, repeat modes, autoplay, prefetch, gapless transitions, seeking, quality changes, output switching, system media keys, lock-screen state, radio, video and paused recovery after force-quit. Check Sound Check, exclusive output, 1–12 second crossfade, stereo processing, spatial bypass and sample rate negotiation. Unsupported requested quality must be visible. Test both restoration and cancellation during each transition.

The macOS HEVC artwork decoder now uses Rust bindings to VideoToolbox. The C bridge and its compiler hook are gone. On Apple Silicon, the original and Rust paths produced identical BGRA hashes for 12 B-frame test samples at each of 322×182, 1080×1080 and 2160×2160. Frames were read after session teardown on another thread. The 2160×2160 test averaged 3.73 ms per Rust submission and drain versus 4.35 ms in the baseline in a single debug run. This excludes copying and display. Recheck on Intel. Run `cargo test -p cortland-platform --test hevc -- --include-ignored --nocapture` with FFmpeg and libx265 available.

The default macOS desktop and audio builds now enable `rust-spatial`. This path skips the bridge compiler and uses Rust bindings to Core Audio and AVFoundation. The signed isolated test bundle contained neither the bridge nor Native Core. On Apple Silicon, a cold process initially reported only EC-3. Preparing a local MP4 initialization segment with a JOC sample description and no audio packets made Core Media select `ec+3`. This OS behavior may vary. The muted Bluetooth test completed three playback, pause and reset cycles on four of five launches. The fifth stalled with queued packets after one clock restart. The engine retries persistent stalls through OpenJOC at the current position. Verify that transition with a real stream. Native object rendering, head tracking and protected playback remain unverified.

The regular debug desktop and audio binaries on macOS arm64 linked the Rust spatial module without `libcortland_spatial.dylib`. A signed test bundle packaged with `CORTLAND_BUNDLE_NATIVE_CORE=0` passed 14 diagnostic checks. In a repeat muted JOC test, the existing clock completed 15 cycles across five process launches. One cycle took 2.07 seconds to reach 100 ms. Recreating the renderer and anchoring the start explicitly each stalled in two of eight launches. Neither experiment was retained. That comparison used the previous build of the bridge. The licensed provider is unchanged.

On macOS arm64, `cargo run --locked -p cortland-desktop --example joc_startup` exercised late preparation on the GPUI main loop without opening a window or using a subscriber account. Five cold launches registered JOC in 80–87 ms, verified the decoder from a background worker after releasing the preparation player and left no temporary MP4 files. The desktop now starts preparation when a catalog player opens, including after sign-in and when Atmos is initially off. Playback started before registration can still use binaural fallback. The command-line player retains its synchronous startup check.

On macOS arm64, the same protected Atmos track played muted through the legacy bridge and the Rust AVFoundation renderer in two start, pause, seek and stop cycles each. Both reported 48 kHz EC-3. From first observed renderer installation to 300 ms of playback, the four measurements ranged from 529 to 685 ms with the bridge and 515 to 644 ms with Rust. The small sample and 20 ms polling interval do not establish a speed difference. Both runs required the existing licensed provider. The Rust ownership test also checked sample bytes and trim timing after overwriting the packet and dropping the renderer.

A disposable Rust build held the AVFoundation clock at 48,000 frames after starting ten seconds into the same stream. The clock monitor attempted one restart. OpenJOC took over at 11,000 ms and continued after a seek to 30 seconds. Only the stall was injected. Playback was muted and the first advancing binaural position appeared about 1.6 seconds after the player entered recovery. This verifies recovery with a playback interruption.

The standalone JOC fixture still stalled intermittently with a full queue. In twelve alternating cold launches, four of six stalled when the main thread serviced the default Core Foundation run loop and one of six stalled when the main thread waited on the audio worker. Each launch attempted three mute, pause and reset cycles. Keep the original wait behavior pending more hardware tests.

Run the main-thread device check with `CORTLAND_TEST_JOC` pointing to OpenJOC’s 48 kHz `timestamps.ec3` fixture and `cargo run --locked -p cortland-platform --example joc`. The check deliberately fails on a persistent stall so binaural fallback cannot mask it.

To repeat with OpenJOC 0.21.1's `tests/fixtures/timestamps.ec3` in `CORTLAND_TEST_JOC`, run these tests on macOS.

```sh
cargo test -p cortland-platform --lib spatial:: -- --include-ignored --nocapture
cargo test -p cortland-audio --features rust-spatial --lib upload_tests:: -- --include-ignored
```

On macOS arm64, default, no-default, legacy-account-only and isolated builds of both desktop and audio linked the Rust platform renderer without the old dylib. The ad hoc signed isolated app passed strict signature verification and contained no helper or Android payload. These build checks did not exercise audio output. The former `rust-spatial` flag is accepted for compatibility. Cargo and packaging no longer build or include the Objective-C bridge. Retain the detached comparison sources until the remaining hardware and callback teardown checks pass. Review vendor changes and generated artifacts separately. Do not claim a pure Rust binary when system frameworks or vendor libraries are linked.

Migrate accounts through fresh consent. Keep old profiles isolated and untouched until the user chooses cleanup. Never import passwords, copy authentication databases or silently associate a new account with prior data. Migrate nonsecret settings and verified queue state transactionally. Test interruption and rollback. Retire the helper and runtime paths, packaged payload copies, download manifests, credential prompts, obsolete commands and credentials-on-disk assumptions from all three OS installers, CLI tools, tests and documentation. Preserve old public service behavior or publish a versioned migration for incompatible transport changes.

## Add richer Apple-device authorization second

Once the web path works, test [MusicAuthorization](https://developer.apple.com/documentation/musickit/musicauthorization), [automatic developer token generation](https://developer.apple.com/documentation/musickit/using-automatic-token-generation-for-apple-music-api) and subscription capabilities on Apple hardware with a matching App ID, MusicKit service and `NSAppleMusicUsageDescription`. Use the system consent sheet and respect denial, restrictions, account changes and revocation. Prove that current APIs are callable through maintained Rust bindings before adopting them. Do not depend on private Swift layouts or deprecated StoreKit as the long-term bridge.

Offer this as an optional upgrade. Verify library access, playback quality and cloud metadata individually. Do not merge two sessions without reliable identity evidence. Keep web authorization usable if the Apple account differs or the user declines. Reuse the same Rust account state and capability checks on future Apple platforms.

## Release criteria

### Clean archive audit, December 16, 2026

[The parity matrix](APPLE_MUSIC_PARITY.csv) tracks commit `6bdcc2e3a9fb`. **Release blocked.** The public developer token failed the live native catalog query with HTTP 401. That diagnostic test passed because it reports either outcome. The isolated player rejects protected catalog requests before starting a worker. No fresh browser grant, licensed Android-free catalog provider or matching Store session was available.

The audit used a Git archive, an empty Cargo target directory, the locked dependency graph and Rust 1.100.1 on macOS 27.3 arm64. Development and test builds omitted debug info. Formatting and workspace Clippy with warnings denied passed. The archive passed 650 workspace tests with 15 ignored. The isolated selection passed 194 tests with five ignored. The counts overlap. The isolated build used `--no-default-features --features isolated-session` for desktop, audio and services. The test selection also included `cortland-native`. The [CI isolation checks](.github/workflows/ci.yml) describe the symbol and package filters. The ad hoc signed app contained its executable, Info.plist, icon, asset catalog and signature. Its help command ran without opening a player. The browser check still requires an external Trunk build.

The separate `live_token_only_upload` control used `profile-tokens` and an existing saved pair. Four decodes reached EOF at 44.1 kHz. Handoff matched a direct seek. Two fresh service processes found the same upload with local matching and LRCLIB disabled. In each, `uploadDetails` initially reported no probe, then an explicit stream probe populated the cache. The stream had no lyrics. The Store attachment required authorization. A subsequent request after disconnect failed as expected. No device output was exercised.

Each matrix result applies only to its listed scope. A refusal test checks that unsupported playback stops safely. The separate format rows require successful playback. Provider versions identify the interface or dependency available to Cortland. Apple server builds are unknown. Cross-platform rows without observations remain untested unless the implementation itself lacks a required provider. Repeat the audit on a signed release candidate before promotion.

### Acceptance checklist

Maintain one row per feature, OS, CPU, authorization method and provider version. Record the evidence as fixture, live API, decoded audio, device output or packaged end-to-end test. Track failures and untested cells separately. A required blocked cell prevents a parity release.

- [ ] Clean install on macOS Apple Silicon and Intel, Windows x64 and Linux x64. Run browser sign-in from a fresh account, cancellation, restart, expiry, account switch, disconnect and reconnect.
- [ ] Complete A, B and C with no legacy profile, Android runtime or relay. Repeat library reads and disposable writes after restart. Verify cloud uploads from the beginning, midpoint and near EOF.
- [ ] Exercise every desktop, managed player and read-only service operation, including malformed and oversized messages, transient failures and account loss. Test concurrent GUI and CLI clients.
- [ ] Compare actual playback outputs against the baseline. Include long sessions, gapless handoff, device changes, sleep/wake, queue recovery, explicit-content restrictions, invalid licenses and network loss.
- [ ] Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`. Run the ignored `live_token_only_upload` control separately. Add a fresh-grant variant that cannot fall back to a profile. Check platform parity on signed release artifacts.
- [ ] Audit source, package, network and process inventories. Confirm no Android payload, source-splicing build, runtime download, hidden wrapper, subscriber password field, raw token in logs or unapproved first-party language dependency remains.
- [ ] Ship an opt-in preview, then a clean-install candidate. Promote only after all required rows pass and rollback has been rehearsed. Keep offline downloads out of feature claims until independently licensed and tested.
