# Cortland desktop completion checklist

Scope covers the subscriber journey on macOS, Windows and Linux. A check means the code path exists. Live service and hardware acceptance are tracked separately. Use a disposable library for write tests.

## P0 • Connect and recover

- [x] Launch the native sign-in flow with a configured helper and profile. Restore a saved connection and support isolated demo data.
- [ ] Offer first-run setup without environment variables. Validate helper, runtime, profile and storefront before connecting.
- [ ] Add account switching and sign-out. Stop playback, cancel requests and clear profile-specific caches and history before showing another account.
- [ ] Exercise expired credentials, rejected verification, offline launch, subscription loss and reauthorization without losing the queue.
- [ ] Distinguish unavailable, explicit-restricted, region-locked and transient failures. Retry only recoverable operations and never silently duplicate writes.

## P0 • Discover and navigate

- [x] Browse Home, New, Radio and Made for You. Search catalog and personal library. Open artist, album and playlist pages.
- [ ] Resolve pasted Apple Music album, track, artist and playlist links in Search without sending tracking parameters to text search.
- [ ] Open standalone song links by exact catalog ID. Handle unavailable songs and cross-storefront alternatives.
- [ ] Route OS link activation on warm and cold launch through the same resolver. Support station and music video links.
- [ ] Add profile-scoped recent searches with individual removal and clear all.
- [ ] Verify pagination, keyboard navigation, back/forward scroll restoration and cancellation on slow searches.

## P0 • Listen

- [x] Stream subscriber tracks, select stereo, Lossless or Atmos, apply Sound Check, seek, shuffle, repeat, queue and autoplay.
- [x] Restore sessions paused with position and queue. Expose system media controls.
- [ ] Expose configured seek steps and mute through Controls and keyboard shortcuts. Keep shortcuts out of text inputs.
- [ ] Test interrupted streams, sleep/wake, route changes, headphone disconnect and unavailable next tracks.
- [ ] Measure sample continuity across gapless albums. Offer optional crossfade with explicit exclusions for live streams and incompatible formats.
- [ ] Verify queue ordering, duplicate occurrences, manual overrides, history and repeat across restart.
- [ ] Provide local listening-history deletion without changing upcoming tracks or the remote library.

## P0 • Manage a library

- [x] Page through recently added items, artists, albums and songs. Browse folders and favorites. Create and edit playlists.
- [ ] Allow manual library refresh after edits on another device. Ignore stale page completions.
- [ ] Sort and filter complete library sections, including unloaded pages. Play and shuffle all matching songs in source order.
- [ ] Verify add, remove, favorite, suggest less, pin and playlist mutations against server readback after restart.
- [ ] Test concurrent playlist edits, duplicate songs, hidden entries, permission loss and rollback. Add conflict recovery.
- [ ] Represent purchased, uploaded and unmatched library items honestly. Preserve unavailable entries when reordering.
- [ ] Support multi-selection, bulk queue and playlist edits, duplicate warnings and undo where reversible.

## P1 • Media and service coverage

- [x] Display timed lyrics, ordinary broadcasts and generated stations.
- [ ] Verify static, translated, duet and instrumental lyrics, seek from a line, and recover from failed loads.
- [ ] Validate full-length music videos, captions, fullscreen, audio focus and return to the prior queue.
- [ ] Validate protected live radio with a compatible licensed native runtime. Surface unavailable stations clearly.
- [ ] Determine licensed offline capabilities before implementing downloads, expiry, renewals, eviction and offline indicators.
- [ ] Evaluate service support for collaborative playlists, profiles, following, Replay, shared listening and remote output. Document unavailable capabilities individually.

## P1 • Ship and maintain

- [ ] Verify keyboard-only completion, screen readers, focus restoration, high contrast, reduced motion and transparency at multiple scales.
- [ ] Localize strings, dates, durations and plural forms. Exercise RTL, long titles, CJK search and IME input.
- [ ] Bound disk and memory caches. Test low disk space, large libraries, corrupt state, migration and crash recovery.
- [ ] Audit credential storage, permissions, logs and profile deletion. Confirm no signed media URLs or tokens leak into diagnostics.
- [ ] Run format, Clippy and workspace tests on each OS. Smoke-test signed installs, upgrades, uninstall and clean-profile onboarding.
- [ ] Record live pass/fail per OS for sign-in, search, playlist write/readback, ALAC, Atmos, video, radio, lyrics, media keys and session restore.
