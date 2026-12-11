# Cortland desktop completion checklist

Scope covers the subscriber journey on macOS, Windows and Linux. A check means the code path exists. Live service and hardware acceptance are tracked separately. Use a disposable library for write tests.

## P0 • Connect and recover

- [x] Launch the native sign-in flow with a configured helper and profile. Restore a saved connection and support isolated demo data.
- [x] Offer first-run setup without environment variables. Check the helper and runtime paths, reject unrelated profile folders and surface setup save errors.
- [x] Validate storefront syntax and helper executability on Unix. Preserve the queue and playhead when the saved sign-in email matches during renewal.
- [ ] Verify runtime compatibility, storefront availability and profile permissions on each OS.
- [x] Switch saved accounts in a fresh process and profile. Disconnect locally and quit. Preserve the previous connection if sign-in is canceled.
- [ ] Verify playback and request shutdown, cache isolation and helper credential revocation with two subscriber accounts.
- [ ] Exercise expired credentials, rejected verification, offline launch, subscription loss and reauthorization without losing the queue.
- [ ] Distinguish unavailable, explicit-restricted, region-locked and transient failures. Retry only recoverable operations and never silently duplicate writes.

## P0 • Discover and navigate

- [x] Browse Home, New, Radio and Made for You. Search catalog and personal library. Open artist, album and playlist pages.
- [x] Resolve pasted Apple Music album, track, artist and playlist links in Search without sending tracking parameters to text search.
- [x] Resolve standalone song links as exact search results. Prioritize library matches when selected in Settings.
- [ ] Offer cross-storefront alternatives when linked songs are unavailable.
- [ ] Route OS link activation on warm and cold launch through the same resolver. Support station and music video links.
- [x] Keep eight submitted searches per saved session with individual removal and Clear All. Exclude links and private searches.
- [x] Separate environment-token playback sessions and search history by token digest and backend.
- [ ] Verify pagination, keyboard navigation, back/forward scroll restoration and cancellation on slow searches.

## P0 • Listen

- [x] Stream subscriber tracks, select stereo, Lossless or Atmos, apply Sound Check, seek, shuffle, repeat, queue and autoplay.
- [x] Restore sessions paused with position and queue. Expose system media controls.
- [x] Expose configured seek steps and mute through Controls and keyboard shortcuts. Keep shortcuts out of text inputs.
- [ ] Test interrupted streams, sleep/wake, route changes, headphone disconnect and unavailable next tracks.
- [ ] Measure sample continuity across gapless albums. Offer optional crossfade with explicit exclusions for live streams and incompatible formats.
- [ ] Verify queue ordering, duplicate occurrences, manual overrides, history and repeat across restart.
- [x] Provide local listening-history deletion without changing upcoming tracks or the remote library.
- [x] Pause local listening history, recent searches and session writes during private listening. End private mode on launch.
- [ ] Verify what Apple records during playback. Keep remote recommendation controls separate from local history.

## P0 • Manage a library

- [x] Page through recently added items, artists, albums and songs. Browse folders and favorites. Create and edit playlists.
- [x] Allow manual library refresh after edits on another device. Ignore stale page completions.
- [x] Sort Albums, Artists and Songs by title or artist, optionally ignoring English articles. Keep Recently Added in service order.
- [x] Filter library pages by title, artist and album. Fetch remaining pages and support canceling queued Play All or Shuffle All requests.
- [ ] Verify sort order and pagination under concurrent remote edits on a large subscriber library.
- [ ] Verify add, remove, favorite, suggest less, pin and playlist mutations against server readback after restart.
- [ ] Test concurrent playlist edits, duplicate songs, hidden entries, permission loss and rollback. Add conflict recovery.
- [ ] Represent purchased, uploaded and unmatched library items honestly. Preserve unavailable entries when reordering.
- [x] Warn before appending duplicate song IDs, including repeats within the selection. Refresh after an uncertain append without retrying it.
- [ ] Support multi-selection, bulk queue and playlist edits and undo where reversible. Verify duplicates across catalog aliases and music videos.

## P1 • Media and service coverage

- [x] Display timed lyrics, ordinary broadcasts and generated stations.
- [ ] Verify static, translated, duet and instrumental lyrics, seek from a line, and recover from failed loads.
- [ ] Validate full-length music videos, captions, fullscreen, audio focus and return to the prior queue.
- [ ] Validate protected live radio with a compatible licensed native runtime. Surface unavailable stations clearly.
- [ ] Determine licensed offline capabilities before implementing downloads, expiry, renewals, eviction and offline indicators.
- [ ] Evaluate service support for collaborative playlists, profiles, following, Replay, shared listening and remote output. Document unavailable capabilities individually.

## P1 • Preferences and integrations

- [ ] Audit every visible setting against its runtime consumer. Disable unavailable options with an explanation.
- [ ] Verify explicit-content preferences across discovery, search, queue, autoplay and radio.
- [ ] Test output device selection, balance, mono, EQ, exclusive mode and sample rate negotiation by device.
- [ ] Verify sleep prevention, change notifications, confirmation dialogs, Rich Presence and optional scrobbling. Respect private mode.

## P1 • Ship and maintain

- [ ] Verify keyboard-only completion, screen readers, focus restoration, high contrast, reduced motion and transparency at multiple scales.
- [ ] Localize strings, dates, durations and plural forms. Exercise RTL, long titles, CJK search and IME input.
- [ ] Bound disk and memory caches. Test low disk space, large libraries, corrupt state, migration and crash recovery.
- [ ] Audit credential storage, permissions, logs and profile deletion. Confirm no signed media URLs or tokens leak into diagnostics.
- [ ] Run format, Clippy and workspace tests on each OS. Smoke-test signed installs, upgrades, uninstall and clean-profile onboarding.
- [ ] Record live pass/fail per OS for sign-in, search, playlist write/readback, ALAC, Atmos, video, radio, lyrics, media keys and session restore.

## Verification record

On macOS, the offline demo passed menu seek, keyboard seek, mute and restore, text input isolation, Play All, Shuffle, paused restart, recent search removal and clearing, and filtered playback. The combined filter “Peach Lizzy” returned Peach and Play All started it. Clearing the filter restored the list.

Workspace format and strict Clippy passed. The workspace test run passed 315 tests and skipped one benchmark. The isolated switch launch left the saved connection unchanged. Native window inspection failed, so the sign-in form remains unverified. Live subscriber requests, remote writes, protected media and Windows/Linux hardware remain unverified in this pass.
