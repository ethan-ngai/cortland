# Cortland desktop completion checklist

Scope covers the subscriber journey on macOS, Windows and Linux. A check means the code path exists. Live service and hardware acceptance are tracked separately. Use a disposable library for write tests.

See the [Apple Music migration plan](APPLE_MUSIC_PLAN.md) for browser authorization, Android removal and the clean-install release criteria.

## P0 • Connect and recover

- [x] Launch the native sign-in flow with a configured helper and profile. Restore a saved connection and support isolated demo data.
- [x] Offer first-run setup without environment variables. Check the helper and runtime paths, reject unrelated profile folders and surface setup save errors.
- [x] Validate storefront syntax and helper executability on Unix. Preserve the queue and playhead when the saved sign-in email matches during renewal.
- [ ] Verify runtime compatibility, storefront availability and profile permissions on each OS.
- [x] Switch saved accounts in a fresh process and profile. Disconnect locally and quit. Preserve the previous connection if sign-in is canceled.
- [x] Serialize desktop connection changes across processes. Reject stale sign-in forms, preserve the saved account on cancellation and isolate a different login even after reselecting the same profile folder.
- [x] Watch for saved connection replacement and removal. Detect another process disconnecting a temporary account and isolate artwork by credential and session.
- [ ] Verify playback and request shutdown, cache isolation and helper credential revocation with two subscriber accounts.
- [x] Test simulated credential rejection, a locked account, network failure, cancellation and verification retries. Suppress canceled code prompts.
- [ ] Exercise live expired credentials, offline launch, subscription loss and reauthorization without losing the queue.
- [x] Separate authentication, missing resources, rejected requests and temporary HTTP failures. Restrict catalog Retry to failed reads. Test terminal and transient status codes.
- [x] Recognize specific English region and explicit-content denials. Keep generic 403s separate and redact server text. Test both restriction types.
- [x] Check the saved account with `--check-account`. Keep tokens, media URLs, personal metadata and listening results out of diagnostics.

## P0 • Discover and navigate

- [x] Browse Home, New, Radio and Made for You. Search catalog and personal library. Open artist, album and playlist pages.
- [x] Resolve pasted Apple Music album, track, artist and playlist links in Search without sending tracking parameters to text search.
- [x] Resolve standalone song links as exact search results. Prioritize library matches when selected in Settings.
- [x] Offer cross-storefront alternatives when linked songs are unavailable.
- [x] Share link parsing across search, command-line launch and incoming app URLs. Register the custom scheme in the macOS bundle, Linux desktop entry and opt-in Windows handler. Confirm before playing a linked station or video.
- [x] Verify explicitly targeted macOS URL delivery at launch, with one or two instances running and while the sign-in fixture is open. Test the resulting demo notice through Accessibility.
- [ ] Verify the default scheme handler on each platform, including multiple running instances and activation during real sign-in.
- [x] Keep eight submitted searches per saved session with individual removal and Clear All. Exclude links and private searches.
- [x] Separate environment-token playback sessions and search history by token digest and backend.
- [x] Page each search category independently. Preserve scroll position through keyboard Back and Forward. Cancel stale requests and retry failed pages without discarding results.

## P0 • Listen

- [x] Stream subscriber tracks, select stereo, Lossless or Atmos, apply Sound Check, seek, shuffle, repeat, queue and autoplay.
- [x] Restore sessions paused with position and queue. Expose system media controls.
- [x] Expose configured seek steps and mute through Controls and keyboard shortcuts. Keep shortcuts out of text inputs.
- [x] Test truncated HTTP responses, byte-range replacement, retry limits, cancellation and rendered playhead retention. Keep the current stream playing when the next producer disconnects during gapless or crossfade preparation.
- [ ] Verify subscriber stream interruptions, unavailable next tracks, sleep/wake, route changes and headphone disconnect on physical devices.
- [x] Join compatible stereo PCM tracks at the decoded boundary. Offer optional 1–12 second crossfade. Test sample continuity, overlap, manual skips, playhead accounting and incompatible formats with generated audio.
- [ ] Measure gapless album boundaries and fades on subscriber streams and physical devices. Check late incoming data and device switches during overlap.
- [x] Confirm queue clears when enabled and discard stale confirmations.
- [x] Verify queue ordering, duplicate occurrences, manual overrides, history and repeat across restart in serialization tests. Retain the latest 200 history entries.
- [x] Provide local listening-history deletion without changing upcoming tracks or the remote library.
- [x] Pause local listening history, recent searches and session writes during private listening. End private mode on launch.
- [ ] Verify what Apple records during playback. Keep remote recommendation controls separate from local history.

## P0 • Manage a library

- [x] Page through recently added items, artists, albums and songs. Browse folders and favorites. Create and edit playlists.
- [x] Allow manual library refresh after edits on another device. Ignore stale page completions.
- [x] Sort Albums, Artists and Songs by title or artist, optionally ignoring English articles. Keep Recently Added in service order.
- [x] Filter library pages by title, artist and album. Fetch remaining pages and support canceling queued Play All or Shuffle All requests.
- [x] Group albums flagged as compilations under Various Artists for artist sorting. Keep the original display credits.
- [x] Exercise 100,000 synthetic songs with repeated page boundaries. Preserve first occurrences, detect cursor cycles and cancel incomplete Play All requests.
- [x] Check the previous raw resource ID, type and available item count before appending library pages. Restart once on a mismatch, preserve pending playback intent across that restart and cancel it on a second change. Test 10,000 ordered IDs, insertion, deletion and boundary replacement with a shared catalog ID.
- [ ] Verify sort order and pagination under concurrent remote edits on a large subscriber library.
- [ ] Verify add, remove, favorite, suggest less, pin and playlist mutations against server readback after restart.
- [x] Check edit permission and the playlist snapshot before saving. Reconcile track replacements and appends with fresh reads. Exercise stale order, repeated songs, permission rejection and lost responses in tests.
- [ ] Race a second client during live saves. Check permission loss and readback delays. A remote change between the final read and write can still win or be overwritten.
- [x] Retain library songs with no catalog match in personal search and Songs. Disable playback without inferring purchase or upload status. Preserve unavailable entries during playlist edits.
- [x] Warn before appending duplicate song IDs, including repeats within the selection. Refresh after an uncertain append without retrying it.
- [x] Select multiple Library songs, queue in display order, undo an unchanged queue addition and send selections to new or editable playlists.
- [x] Select, drag and rearrange songs across song lists, playlists, the sidebar, dock and queue in the offline demo, with undo and redo.
- [ ] Exercise dragged playlist reorders, positioned inserts and undo against a live library.
- [x] Preserve hidden slots when replacing playlist tracks. Test removal of one duplicate occurrence.
- [x] Detect duplicate aliases by catalog ID and recording code, separating songs from videos. Move or remove multiple occurrences, undo up to 32 unsaved edits and reload a changed playlist.

## P1 • Media and service coverage

- [x] Display timed lyrics, ordinary broadcasts and generated stations.
- [x] Render untimed lyrics without fake seek positions. Test translations, duet voices, background vocals and temporary failures. Offer an in-place retry and verify line seeking in the demo.
- [ ] Check instrumental and translated tracks against live playback, including late lyric delivery and seeking.
- [x] Show Replay rankings under Made for You. Resolve ID-only song references in batches without losing rank order.
- [ ] Validate full-length music videos, captions, fullscreen, audio focus and return to the prior queue.
- [ ] Validate protected live radio with a compatible licensed native runtime. Surface unavailable stations clearly.
- [x] Audit offline persistence. [Native Core v0.2.0](https://github.com/InkCitrus/apple-music-native-core/blob/f732912783bce13e49a4521af73cbe18356972ff/README.md#L52) excludes downloads. Cortland keeps segments in memory and its helper can open a streaming key and decrypt samples. [AMuseic’s 30-day check](https://github.com/ibratabian17/amuseic/blob/d1e9c6248f7e5ed57b8ccd20971be17be2523de8/crates/amuseic-musickit/src/offline.rs#L535-L580) uses a local timestamp and provides no Apple license that Cortland can reopen.
- [ ] Obtain a provider API to acquire, reopen, renew and revoke account-bound offline licenses. Verify expiry, account changes and download removal before exposing downloads.
- [ ] Test cold subscriber playback on macOS and Linux. Prepare a download longer than 70 seconds in a dedicated profile, quit the app and helper, and export the [three runtime paths](README.md#apple-music-streaming). Run `python3 scripts/check-offline-playback.py target/debug/cortland-audio --track CATALOG_ID --quality lossless`. The check blocks networking for fresh player and helper processes with `sandbox-exec` or `unshare`, mutes output and requires playback to advance before and after a seek to 65 seconds. Omitting `--track` runs only the generated WAV control, which passed on macOS. Windows needs an equivalent isolation check.
- [x] Evaluate service support for collaborative playlists, profiles, following, Replay, shared listening and remote output. Document unavailable capabilities individually.

## P1 • Preferences and integrations

- [x] Audit every visible setting against its runtime consumer. Disable unavailable options with an explanation.
- [x] Hide marked songs and albums in search and discovery. Skip marked songs in playback, queue transitions, autoplay and generated stations. Test filtered order, source repeat and pending pages.
- [ ] Verify live ratings and filtering across storefronts, especially missing labels and alternate recordings.
- [x] Process mono, balance, preamp and ten-band EQ on the stereo PCM worker. Test bypass, isolation, block continuity and rate changes.
- [x] Discover PCM outputs in the background and apply a selected device on stream open. Refuse missing and ambiguous routes.
- [x] Add exclusive stereo playback on named devices. Release on pause and stop. Exclude spatial audio and prevent shared stream reuse when switching modes.
- [ ] Test exclusive access, output routing, stereo processing, spatial bypass and sample rate negotiation on physical devices.
- [x] Hold an idle sleep assertion during playback. Offer off, background and always modes for song banners. Suppress private listening and avoid duplicate banners on resume.
- [x] Gate Discord Rich Presence and ListenBrainz submissions behind separate session-only opt-ins. Test private mode, pauses, seeks, repeat plays, file permissions and payload scope without contacting either service.
- [ ] Verify OS delivery, focus changes, sleep assertions, confirmation dialogs, Discord updates and ListenBrainz receipts on each platform with test accounts.

## P1 • Ship and maintain

- [x] Add independent contrast, motion and transparency settings. Preserve contrast through palette and appearance changes. Check text and background contrast for both themes.
- [ ] Verify keyboard-only completion, screen readers, focus restoration, high contrast, reduced motion and transparency at multiple scales.
- [x] Format release dates, album runtimes and counts for English, French, German, Spanish, Japanese and Chinese locales. Normalize local search and suggestions for mixed-width text, accents and Unicode case folding.
- [x] Localize navigation, search, app menus, common playback controls, queue headings and accessibility settings. Compare artist IDs across Chinese, Japanese and Korean catalog searches and their Latin-script equivalents.
- [x] Translate Library, Integrations & Privacy and Storage & Account settings. Match localized settings across headings and descriptions with Unicode normalization.
- [x] Translate general, appearance, lyrics, shortcuts, playback and audio settings. Expose setting names and values to assistive technology. Keep arrow navigation inside segmented controls at both ends.
- [x] Translate playlist creation, editing, removal, duplicate warnings, linked media prompts and queue confirmations. Preserve user text containing placeholder characters.
- [ ] Translate remaining dialogs, status messages and errors. Exercise RTL layout, long titles and native IME composition.
- [x] Bound artwork memory and disk caches and API response memory. Test cache eviction, corrupt settings, legacy migration and a simulated full disk after a partial checkpoint write.
- [x] Test a forced quit during a partial checkpoint write, reopen a 10,000-track session with its latest playhead, and verify artwork availability under a Unix file size limit.
- [ ] Stress large libraries and crash recovery on each OS. Verify physical disk exhaustion and recovery during concurrent artwork downloads.
- [x] Reject symlinked local token and checkpoint files. Redact malformed preference contents, protect new Unix checkpoints and preserve the last valid session when a replacement exceeds 128 MiB.
- [x] Validate staged profiles before replacement. Restrict renewed Unix token and session file permissions, reject linked files and keep the previous profile on failure.
- [x] Reject hard-linked Unix tokens and checkpoints. Test same-length, same-mtime credential replacement and deletion.
- [x] Exclude signed artwork from saved queues and listening history. Keep only canonical Apple Music links in saved search URLs and track links. Test recovery and migration with both session formats.
- [x] Keep private media paths, signed URLs and key identifiers out of manifest errors and stream debug output. Test startup and playback diagnostics with synthetic credentials in the macOS app bundle and audio executable.
- [ ] Review platform ACLs, credential revocation and profile deletion. Verify live subscriber playback logs on each OS, including helper failures and video playback. Disconnect currently leaves the original profile on disk.
- [ ] Run format, Clippy and workspace tests on each OS. Smoke-test signed installs, upgrades, uninstall and clean-profile onboarding.
- [ ] Record live pass/fail per OS for sign-in, search, playlist write/readback, ALAC, Atmos, video, radio, lyrics, media keys and session restore.

## Service coverage

| Feature | Cortland behavior and remaining dependency |
| --- | --- |
| [Replay](https://developer.apple.com/documentation/applemusicapi/get-the-user%27s-replay-data) | Latest eligible rankings appear when returned. No annual highlight movie. |
| [Collaboration](https://support.apple.com/en-ie/118494) | Ordinary playlist edits use the saved account. Invitation, participant and reaction management need a supported integration. |
| [Social profiles and following](https://support.apple.com/en-kg/guide/iphone/iphdf490a9e9/ios) | Read account identity where available. Profile editing, friend discovery and follow requests are unavailable. |
| [SharePlay](https://support.apple.com/en-sg/108767) | No shared session, synchronized queue or participant controls. |
| [Remote output](https://developer.apple.com/documentation/avkit/avroutepickerview) | Follow the system output. No in-app remote device picker or remote playback session. |
| [Explicit content](https://developer.apple.com/documentation/applemusicapi/managing-content-ratings-alternate-versions-and-equivalencies) | Skip explicit songs uses ratings supplied by Apple. Unrated audio, live broadcasts and videos remain outside the filter. |
| Private listening | Pauses local persistence. It cannot promise suppression of server-side play reporting. |
| Optional integrations | Discord needs an application ID and a running desktop client. ListenBrainz needs a private token file. Offline audio caching remains unavailable. |

## Verification record

The macOS checkout passed format, strict workspace Clippy and 400 tests. An isolated build of the committed code passed the same checks with 395 tests. The standard runs excluded one benchmark and one device test. The 10,000-track decoding benchmark passed separately on the isolated build. The working checkout included five additional tests from concurrent work. The isolated workspace also passed all 395 tests with `CORTLAND_LOCALE` set to each of `fr-FR`, `de-DE`, `es-ES`, `ja-JP`, `zh-CN` and `zh-TW`. Native screen reader and long-label layout checks remain open. Strict Clippy also passed with the baked-glass fallback.

The original standalone player echoed private markers from a signed URL, a JSON field name and a malformed track ID. After the fix, 14 diagnostic checks passed using the ad hoc signed macOS debug bundle and standalone audio binary. They cover startup rejection, missing tracks and files, and a subsequent idle state query. The script uses temporary files and captures stdout and stderr. Windows and Linux runs remain unverified.

A duplicate file handle reproduced a busy account lock after an edit ended. Explicit unlock on drop passed 20 consecutive runs of all six account tests using temporary profiles.

A separate process disconnected a temporary saved account. The macOS watcher detected the replacement in 20 consecutive runs. This checks the signal and saved identity. Actual player shutdown during subscriber playback still needs verification.

Search verification used the offline macOS demo. After submitting “a”, scrolling to Albums and submitting “lizzy”, Command-[ restored “a” at Albums and Command-] returned to the top of “lizzy”. Automated tests cover delayed completions, retries, overlapping pages and invalid offsets. Read-only requests returned new artists, albums, playlists, songs and personal songs on page two. The live scrolling footer still needs interactive acceptance.

The native album screen was inspected in French, German, Spanish, Japanese, Simplified Chinese and Traditional Chinese. The Spanish light theme and Traditional Chinese dark theme used Increase Contrast, Reduce Motion and Reduce Transparency together. These checks used isolated demo profiles.

On macOS, the offline demo passed menu and keyboard seek, mute and restore, text-input isolation, Play All, Shuffle, paused restart, recent search removal and clearing, and filtered playback. The combined filter “Peach Lizzy” returned Peach. Selecting two songs in reverse order and choosing Play Next saved them in display order. Undo removed both. Clicking a timed lyric changed the saved playhead.

In the native demo, switching Skip explicit songs off and back on revealed and hid the marked result for “vampire” immediately. The preference was saved. Moving two selected songs up, removing them, undoing the removal and saving preserved their new order after reopening the playlist. A separate macOS power probe observed the idle sleep assertion appear, disappear on pause, return and disappear on worker shutdown. Banner policy was unit tested. Notification delivery remains unverified.

The macOS ownership tests simulated contention, failed readback and repeated release. On macOS arm64, the Rust player listed three named routes. Silent 44.1 kHz ALAC advanced on both a named output and the default output at reported rates of 44.1 and 48 kHz respectively. With an idle DisplayPort output and silent 48 kHz stereo ALAC, Core Audio reported the player's PID as the exclusive owner during playback and after resume, and no owner after pause or stop. The separate silent hardware test passed two pause cycles and final release on drop. These checks establish routing and ownership. Audible quality and bit-perfect output remain unverified. On an idle output, set `CORTLAND_EXCLUSIVE_DEVICE` to its exact name and `CORTLAND_EXCLUSIVE_RATE` to its current rate in Hz. Run `cargo test -p cortland-audio exclusive_silent_device_cycle -- --ignored` to check silent playback, pause, resume and teardown. The WASAPI code type-checked with the backend selected in a temporary macOS build. Native Windows and Linux checks remain pending.

The ad hoc signed macOS debug bundle passed strict signature verification. The saved account returned 32 passes and three empty results. The personal search was empty. Recently Added and Artists passed continuation checks. Albums and Songs returned no further rows, leaving their live pagination unverified. All three multilingual artist checks passed. The account diagnostic emitted status lines only and no stderr. The diagnostic read an editable playlist snapshot without changing it. Generated PCM tests verify the mixer independently of subscriber playback. A loopback HTTP fixture dropped the connection after two of four bytes and returned different data on the next connection. The reader delivered only the complete second response. The test output preserved the active song and PCM samples when the next stream disconnected with both zero and five seconds of crossfade configured.

A temporary macOS bundle with a unique identifier received a song URL through NSWorkspace. It was explicitly targeted without registering a new scheme handler. Only the selected window showed the connection notice when two instances were running. A link sent during fixture sign-in appeared on entering the demo. The accessibility tree exposed the status and Dismiss action. Pressing Dismiss twice across separate deliveries preserved the paused track and playhead.

Temporary account tests ran with disposable configuration files. A competing disconnect failed while another process held the connection lock. After force-quit the lock released and disconnect succeeded. Additional checks covered connection replacement, removal, path aliases and linked lock files. Session tests retained public artwork, song selections and the latest playhead while removing private fixture URLs. These checks do not verify remote credential revocation.

The isolated account-switch launch preserved the saved connection. The live account-switch form remains unverified. With `--connect-fixture`, the native form showed a rejection and accepted a second code, then opened the demo. macOS accessibility exposed the secure verification field, error text, sign-in buttons and bulk song actions. No live sign-in changes, subscription changes, playback or library writes were authorized in this pass.

| Acceptance area | macOS | Windows | Linux |
| --- | --- | --- | --- |
| Saved account, catalog, album and artist detail | Passed | Pending | Pending |
| Personal search, all four library sections, playlist list, detail and editable snapshot, rating and membership reads | Passed initial reads. Continuations verified for Recently Added and Artists | Pending | Pending |
| Song link, lyrics retrieval, Home, New, Radio, station link, Made for You and each Replay section | Passed | Pending | Pending |
| New sign-in, account rotation and expiry | Pending | Pending | Pending |
| Playlist mutation and readback after restart | Needs disposable library and write authorization | Pending | Pending |
| ALAC, Atmos, video, protected radio, synced lyrics and media keys | No live playback in this pass | Pending | Pending |
| Paused session restore | Demo passed | Pending | Pending |

For write acceptance, capture a disposable playlist snapshot, add repeated tracks, reorder, remove one occurrence, edit from a second client and refresh. Check server order and hidden entries after each restart. Simulate a lost response and verify the client reads back before any repeat attempt. Restore only fixtures created for this run.
