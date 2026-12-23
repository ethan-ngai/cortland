# cortland
Cross-platform native Apple Music client.

See the [desktop completion checklist](TODO.md) for feature status and remaining live checks.

## Search and library

- Press **⌘F** on macOS or **Ctrl+F** elsewhere. Paste a public Apple Music artist, album or playlist link and press Enter to open it. Album links with a song ID reveal that track. Standalone song links return the matching song, with a storefront equivalent when Apple supplies one. Station and music video links open a confirmation. The command line also accepts a public music URL. Registered links use `cortland://music.apple.com/…`.
- Open **Made for You** for [Replay](https://developer.apple.com/documentation/applemusicapi/get-the-user%27s-replay-data) rankings from the latest eligible year. Songs, albums and artists appear when Apple supplies them.
- Focus an empty search field to revisit up to eight submitted searches. Remove individual entries or choose **Clear All**. Settings → Library lets you prioritize library results. Open a search category and scroll to load more matches. Back and Forward restore each query and scroll position.
- Use the filter on a library page to match words across title, artist and album. **Play All** and **Shuffle** on Songs use the filtered list. They wait for remaining pages and skip imports without a playable catalog ID. Cancel the pending request on the page or from the Library menu.
- **⌘-click** (**Ctrl-click** on Windows and Linux) songs to select them, or **Shift-click** for a range. This works on album, playlist, artist, search and Library song lists and in Playing Next. **⌘A** selects the list, **Shift+↑/↓** extends the selection and **Escape** clears it. In **Library → Songs**, **Select** shows checkmarks instead. Right-click the selection, or choose **…** in the bar above the player, to play, queue, add to a playlist or remove the songs. They follow the displayed order.
- Drag songs, albums or playlists onto a sidebar playlist, **Playlists** (new playlist), **Favorite Songs**, **Songs** (add to library), the player (play next) or its queue button (add to queue). Dragging a selected song brings the whole selection. Hold over a playlist or the queue button to open it, then drop at an exact position. Lists scroll near their edges and **Escape** cancels.
- Drag rows to rearrange an editable playlist or the queue, or press **⌥↑/↓** to move the selection. **Delete** removes it. **⌘Z** undoes and **⌘⇧Z** restores playlist and queue edits, favorites, **Suggest Less**, pins, playlist details, suggested songs you add and cleared queue sections or history. Queue undo is available while the queue and current position still match the edit. Adding to your library, favoriting an artist and creating or deleting a playlist cannot be undone from Cortland.
- Open an editable playlist’s menu and choose **Edit Tracks…**. Select songs, then choose **Up**, **Down** or **Remove**. **Undo** restores the previous draft, including its selection. **Save** checks for changes and reads back the result. If the playlist changed elsewhere, **Reload** discards the draft and fetches the latest order.
- Songs labeled **No catalog match** remain visible in Library and personal search. Cortland cannot stream those entries.
- If Cortland detects a library change between pages, it reloads the section once. A second change cancels pending Play All or Shuffle and offers Retry. Edits that leave the page boundary and item count unchanged may require a manual refresh.
- Choose **Library → Refresh Library** or press **⌘R** / **Ctrl+R** to fetch library changes. Press **M** outside a text input to mute or restore the previous volume.
- Private listening pauses local queue history, recent searches and session saves until disabled or the app quits. Turning it off resumes saving the current page and queue. Apple Music may still record plays.

Local matching recognizes mixed-width characters and equivalent Unicode spellings. Navigation, search, application menus, common playback controls, music dates, counts, preferences, playlist editing and queue confirmations follow the desktop language. Supported languages include English, French, German, Spanish, Japanese and Chinese (Simplified and Traditional). Some status messages, errors and other dialogs remain in English. To preview a language, run `CORTLAND_LOCALE=ja-JP cargo run -- --demo`. This override leaves the Apple Music storefront unchanged.

In **Settings → Library**, **Group compilations** places albums marked as compilations together under Various Artists when sorted by artist. Their displayed credits stay intact.

In **Settings → Appearance**, enable **Increase Contrast** for stronger secondary text, lyrics, dividers and control outlines. You can independently enable **Reduce Motion** and **Reduce Transparency**.

## Mini Player

Choose **View → Mini Player** or press **⌘⇧M** on macOS or **Ctrl+Shift+M** on Windows and Linux. The compact window shares playback, volume and the queue with the main window. Drag the artwork, track info or empty header space to move it. You can minimize the main window while listening.

Use **Pin** to toggle always-on-top. It starts on where supported (macOS, Windows and compatible X11 window managers). On Wayland, use your compositor’s window controls. Select **Queue** or **Lyrics** to expand the window, then select the active button again to collapse it.

Drag an edge or corner to resize. The Mini Player remembers the panel height while the window stays open. Press **Escape** to return to the main window. Closing just the Mini Player keeps playback running. Closing the main window also closes the Mini Player.

## Playback preferences

In **Settings → General**, enable **Skip explicit songs** to filter marked songs and albums in search and discovery and skip marked songs during playback. Library and playlist entries stay visible. Unrated tracks, live broadcasts and videos can still contain explicit content.

General also controls idle sleep prevention and track notifications. Private listening silences track banners. Sleep prevention lets the display turn off.

In **Settings → Playback**, enable **Crossfade between tracks** and choose 1–12 seconds. With crossfade off, Cortland can join compatible stereo tracks without a gap. Both modes require the next track to be ready, matching sample rates and compatible output and normalization settings. Live streams and Atmos use ordinary track changes.

In **Settings → Output & DSP**, choose a device for the next native PCM stream. Reopen Settings to refresh connected devices. Devices with duplicate names are omitted. If the selected device disconnects, choose another output or **System default**. System spatial audio follows the OS route.

Enable **Exclusive mode** on a named device to reserve it for the next stereo PCM stream. Other apps may go silent. Pause or stop to release the device. Cortland requests Core Audio hog mode on macOS, WASAPI exclusive mode on Windows and a direct ALSA card through plughw on Linux. Select a hardware card on Linux. The default and sound server routes cannot be reserved. If opening fails, close other audio apps or turn off exclusive mode and reopen the track. Atmos bypasses this option. Volume, DSP and driver conversion can still change the audio.

Windows builds require libclang for the WASAPI backend bindings.

Adjust mono, balance, preamp and ten EQ bands for stereo playback. Changes apply as new samples enter the output buffer. Native spatial streams bypass these effects.

## Optional sharing

Both integrations start off each launch. Configure the environment before opening Cortland, then enable each one separately in **Settings → Integrations** with a connected player. Private listening clears Discord presence and stops new submissions. It cannot recall data already sent.

- Set `CORTLAND_DISCORD_APP_ID` to your numeric Discord application ID and run Discord on the same computer. Rich Presence shows the song and artist. Pausing hides the status by default.
- Set `CORTLAND_LISTENBRAINZ_TOKEN_FILE` to the path of a regular file containing only your [ListenBrainz user token](https://listenbrainz.org/settings/). On Unix, restrict it to your account with `chmod 600`. Keep the file outside the repository. Listens can be public.
- Cortland submits song, artist, album and start time after half the duration or four minutes of listening, whichever comes first, following the [ListenBrainz submission rules](https://listenbrainz.readthedocs.io/en/latest/users/api/core.html). Pauses and skipped time do not count. Failed submissions are not queued for later.

## Apple Music development

Run `cargo run` to open your saved Apple Music profile, or `cargo run -- --demo` for offline demo data. On macOS, Cargo launches the desktop executable from `Cortland.app` in its build directory. Use `scripts/run-macos.sh` on macOS or `cargo run --release` on Windows and Linux to evaluate scrolling, artwork loading, or video playback. For initial sign-in, see [Apple Music streaming](#apple-music-streaming).

Run `cargo run -- --check-account` to check the saved subscriber profile with read-only catalog, library and discovery requests. It compares artist IDs across Chinese, Japanese and Korean searches and their Latin-script equivalents. It checks second pages for artists, albums, playlists, songs and library songs when available. It also checks library continuations separately for Recently Added, Artists, Albums and Songs, using smaller pages where needed. An empty pagination result means no additional items were verified. It starts no player and prints status labels without account details. An empty result can be valid. Request failures produce a nonzero exit status. This command uses the subscriber storefront even when playback has an override.

For the [keyless browser authorization probe](apps/cortland-web-auth/README.md), build the Rust/Wasm page with Trunk and run `cargo run --locked -p cortland-desktop --no-default-features --features isolated-session -- --check-web-access apps/cortland-web-auth/dist`. It fetches the public Apple Music web developer token and opens Apple consent from the browser. The probe keeps the grant in the browser.

For catalog development without the native subscriber runtime, use these environment variables.

| Variable | Purpose |
| --- | --- |
| `CORTLAND_APPLE_DEVELOPER_TOKEN` | Signed [Apple Music developer token](https://developer.apple.com/documentation/applemusicapi/generating-developer-tokens). |
| `CORTLAND_APPLE_MUSIC_USER_TOKEN` | Optional Music User Token for personal playlists and the subscriber storefront. |
| `CORTLAND_APPLE_STOREFRONT` | Optional storefront override. The anonymous default is `us`. |

### App icon

The [Cortland SVG](crates/cortland-ui/assets/brand/cortland-mark.svg) is the source for the desktop icons. The macOS Liquid Glass appearances are configured in [Cortland.icon](apps/cortland-desktop/macos/Cortland.icon). Run `python3 scripts/generate-app-icons.py` on macOS with Xcode after editing the SVG or the Icon Composer document.

On macOS, `scripts/run-macos.sh` installs and launches the signed release bundle at `~/Applications/Cortland.app`. The installed location lets Control Center resolve the app icon by bundle ID.

On Windows, the executable carries the icon. Run `cortland-desktop.exe --register-shortcut` from its permanent location to register the Start menu shortcut used by the taskbar and system media controls. Run `cortland-desktop.exe --register-links` separately to register Cortland links for the current Windows user.

On Linux, X11 reads the icon from the window. For launcher, Wayland taskbar, and MPRIS media-control icons, install the desktop entry and SVG into the user data directory. The launcher expects `cortland-desktop` on `PATH`.

```sh
data_dir="${XDG_DATA_HOME:-$HOME/.local/share}"
install -Dm644 apps/cortland-desktop/linux/cortland.desktop "$data_dir/applications/cortland.desktop"
install -Dm644 crates/cortland-ui/assets/brand/cortland-mark.svg "$data_dir/icons/hicolor/scalable/apps/cortland.svg"
```

### Build output

Cargo keeps superseded build output. `scripts/prune-target.py` lists units and incremental caches that no build has written for a week, plus leftover object files. Add `--apply` to delete them, or `--days` to change the age. It skips a profile while Cargo is using it. Final binaries and app bundles stay in place, and a build restores anything it still needs.

Development builds carry line tables only. To inspect variables in a debugger, set `CARGO_PROFILE_DEV_DEBUG=full` and `CARGO_PROFILE_DEV_SPLIT_DEBUGINFO=packed`. `cargo build --profile dist -p cortland-desktop` makes the smallest binary, without symbols. It relinks everything on each change, so use `release` for local installs.

## Playback architecture

- **Catalog.** `CatalogProvider` supplies storefront data, artwork, and personal playlists. GPUI loads them in the background. API response shapes stay in `cortland-apple`. `TokenProvider` supplies credentials for Apple Music REST requests.
- **Playback.** `PlaybackEngine` owns transport and reports the active stream format. Album and song badges describe catalog availability. The dock reports the active variant separately. Backend preferences express formats a player can select per app.
- **Lyrics.** Signed-in Apple Music subscribers can follow synced lyrics. The highlight sweeps through Apple’s timed syllables or words and falls back to line highlighting when only line timing is available. Untimed lyrics remain readable without seek targets.
- **Song favorites.** The dock, song rows, and song menus sync with Apple Music's Favorite Songs playlist. Personal playlists show tracks that resolve to the Apple Music catalog.

## Native Rust playback

If a song download breaks mid-request, Cortland discards partial audio and retries the affected read once when the failure is transient and occurs within three seconds. If playback stops, press Play to resume from the last rendered position. A failed preload leaves the current song playing.

Cortland resolves an ID to a playable media file, selects a rendition, and decodes incrementally with bounded PCM buffering. Symphonia handles ALAC, AAC, FLAC, and WAV. OpenJOC validates E-AC-3 JOC and renders binaural stereo for headphones. The Atmos badge describes the decoded source. The device receives PCM.

Create a JSON manifest keyed by track ID. Paths can be absolute or relative to the manifest.

```json
{
  "example": {
    "stereo": "example-aac.m4a",
    "lossless": "example-alac.m4a",
    "hi_res_lossless": "example-96k.flac",
    "dolby_atmos": "example.ec3"
  }
}
```

Omit unavailable renditions. Automatic chooses Lossless, Hi-Res Lossless, Stereo, then Atmos. Each explicit quality requires a matching rendition. Use Automatic or Stereo for PCM WAV. JOC input uses raw `.ec3` or `.eac3` files. Use a stereo device for binaural output.

- **Desktop.** Set `CORTLAND_NATIVE_MEDIA_LIBRARY` to the manifest and optionally set `CORTLAND_NATIVE_QUALITY` to `automatic`, `stereo`, `lossless`, `hires`, or `atmos`. Use Apple catalog track IDs and the developer token above. This selects the native backend for the configured catalog session.
- **Standalone.** Run `cargo run -p cortland-audio -- serve ./media.json`. Send one JSON request per line and correlate replies by `id`. Commands include `hello`, `play`, `pause`, `resume`, `seek`, `volume`, `state`, and `stop`. Play accepts `trackId`, optional `quality`, and optional starting `position` in milliseconds. For example, `{"id":1,"method":"play","params":{"trackId":"example","quality":"atmos"}}`.

Manifest errors report the reason without echoing file paths, track IDs or rejected URLs. Invalid JSON reports a line and column. Run `python3 scripts/check-playback-diagnostics.py <desktop-executable> <audio-executable>` with built binaries to check both output streams using temporary data. On macOS, `scripts/macos-cargo-runner.sh --package-only target/debug/cortland-desktop` prepares the signed debug bundle beside the binary and prints its executable path without installing, registering or opening it.

While a session exists, `format.renderer` reports the installed audio path after fallback. Values are `sharedPcm`, `exclusivePcm`, `openJocBinaural`, `avFoundation` and `windowsSpatial`. Pausing can release the exclusive device without changing this field. The field does not establish speaker layout or head tracking.

Shared PCM output uses the source sample rate when the device supports it and resamples to a supported rate otherwise. OS mixing can still affect the physical output. Local JOC seeking restores renderer state by replaying access units, so seeking deep into a long track can take longer.

The quality tooltip shows the source and output rates when PCM is resampled. The standalone player reports these as `pcmRate.sourceHz` and `pcmRate.outputHz`. Matching rates, unity app volume, and Sound Check off preserve the app's PCM when the channel layout and output precision also match. End-to-end bit-perfect playback additionally requires a transparent system and device path.

### Managed Rust player

Run `cargo run -p cortland-audio -- core <native-bundle-dir> <private-data-dir>`. The native bundle contains the trusted platform helper. Use a dedicated private data directory. Managed mode installs checksum-pinned dependencies under `runtime/` and owns the account it creates under `session/`. Existing desktop profiles can use the separate `stream` and `uploads` modes below.

On x86-64 Linux and Windows, build the Rust helper with `cargo build --release -p cortland-native --bin cortland-native-helper`. Package the resulting `cortland-native-helper` (Windows adds `.exe`) in the trusted native bundle alongside the SDK, and include its filename and SHA-256 in `manifest.json`. Managed setup verifies that hash. Desktop folder discovery and the managed player prefer this binary when present and retain compatibility with bundles containing only `native-helper`. An explicitly selected helper path remains authoritative. macOS ARM still uses the upstream wrapper loader.

The Rust helper implements the [x64 host protocol](https://github.com/InkCitrus/apple-music-native-core/blob/v0.2.0/native/x64/native_helper.cpp) in a separate process. It loads the installed SDK for subscriber authorization and licensed playback. Use `--mode selfcheck --runtime <runtime-dir>` to check client ABI availability without opening an account. The `initialize` and `auth-preflight` modes require a disposable empty `--session` directory. Use the player or desktop for interactive sign-in.

To exercise the helper without an Apple account, compile [Native Core’s synthetic SDK](https://github.com/InkCitrus/apple-music-native-core/blob/v0.2.0/native/x64/mock_sdk.c) as a shared library. Set `CORTLAND_TEST_X64_SDK` to that test library’s absolute path and run `cargo test -p cortland-native --test x64_helper -- --include-ignored`. This uses disposable profiles.

The Rust player accepts the [Native Core v0.2.0 method set](https://github.com/InkCitrus/apple-music-native-core/blob/v0.2.0/docs/PROTOCOL.md) over private stdin and stdout. Use positive integer request IDs and one JSON object per line, up to 64 KiB. Match replies by ID and await dependent operations. Account and radio preparation may complete out of order. The command line and terminal prompts are specific to Cortland.

| Methods | Behavior |
| --- | --- |
| `hello`, `doctor` | Capabilities, session-local device IDs, helper and account presence |
| `devices` | Refresh named PCM outputs. The first entry is always `default`. Ambiguous names are omitted. `active` marks the configured route for the next stream. If it disappears, no entry is active. |
| `setOutputDevice` | Pass `deviceId` from `devices` and optional `exclusive` (default false). Check `hello.capabilities.setOutputDevice` first. Applies to the next PCM stream without changing the OS default. Exclusive stereo requires a named device. Opening the stream can still fail. System spatial follows the OS route. |
| `setup`, `auth` | Verify or install runtime files. Sign-in prompts on the controlling terminal, including verification codes. |
| `session` | **Returns private developer and subscriber tokens.** Use only over a trusted private pipe. Never log responses or forward this command to a network client. |
| `play`, `quality`, `seek` | Use `trackId`, optional `nextTrackId`, `position` in milliseconds and `quality` as applicable. Quality choices include `aac`, `stereo`, `lossless`, `hires`, `atmos` and `automatic`. Uploads play the original file by default. An explicit quality must match the decoded source or playback reports `unavailable`. Desktop catalog settings leave uploads unchanged. A hint never advances the queue. |
| `hello` playback capabilities | `uploadPlayback` and `catalogPlayback` report configured providers. The legacy `formats` list describes accepted preferences and codecs. Individual tracks and output quality still depend on authorization and availability. |
| `uploadMetadata` | Pass an upload’s `trackId` to read the player’s private in-memory cache. Check `hello.capabilities.uploadMetadata` first. A null result means no cached recording. Within a result, `libraryTags` holds tags from the validated library song, `playback` holds Apple asset metadata and `stream` stays null until probed. Fields in `resolved.tags` and `resolved.sources` prefer stream, then library, then playback metadata. When the stream duration is known, `parsedLyrics` includes validated timing or untimed lines. An empty lyrics field after probing says nothing about cloud attachments. No extra stream is opened. |
| `probeUploadMetadata` | Pass one upload’s `trackId` while idle. Check `hello.capabilities.probeUploadMetadata` first. Returns the same fields as `uploadMetadata`. On a cache miss, verifies the library upload and reads up to eight 512 KiB media blocks without audio output. No local file, cloud attachment or third-party lookup. One probe can run at a time. Wait for its reply before closing input. Playback, stop or account changes supersede pending results with `busy`. |
| `prepareRadio`, `playRadio` | Use `stationId` for one of Apple's six public broadcasts. Preparation verifies decoded audio and stays reusable for 20 seconds. Live seeking is unsupported. |
| `pause`, `resume`, `volume`, `state`, `stop` | Volume accepts `percent` from 0 to 100. State reports available source format, output rate and PCM queue health. Queue counts are in output frames. |
| `disconnect` | When `hello.capabilities.disconnect` is true, stop playback and release the streaming session and upload cache. Upload metadata reads then return `signIn`. Public radio remains available. Restart the process to reconnect. |
| `logout`, `close` | Logout removes only the managed session directory. Close exits without deleting it. |

Send `disconnect` separately to each service. Repeating it is safe. It leaves saved profiles, inherited environment variables and browser consent unchanged.

For a public radio check, send each line after receiving the preceding reply.

```jsonl
{"id":1,"method":"hello"}
{"id":2,"method":"prepareRadio","params":{"stationId":"ra.978194965"}}
{"id":3,"method":"playRadio","params":{"stationId":"ra.978194965"}}
{"id":4,"method":"state"}
{"id":5,"method":"close"}
```

### Headless Apple Music services

With an existing authenticated profile, run `cargo run -p cortland-services -- <profile-dir> [music-dir]`. The service defaults to read-only access, opens no audio device and starts no native helper. Send one JSON object per line on stdin, up to 64 KiB per request. Each response on stdout includes the request ID, `ok`, and either `result` or `error.code`. You can send requests without waiting for earlier replies. Up to four independent catalog reads can overlap, and replies keep request order. Every other request, including writes and personal upload or Store reads, runs alone. Treat the results as private library data.

```jsonl
{"id":1,"method":"hello"}
{"id":2,"method":"library","params":{"section":"songs"}}
{"id":3,"method":"searchLibrary","params":{"query":"piano"}}
```

Pass `--edit-library` before the profile directory or `--token-session` to enable `updateLibrary`. This option is independent of playlist editing. Both options may be used together. Send one change per request.

```jsonl
{"id":4,"method":"updateLibrary","params":{"change":{"add":{"album":"123"}}}}
{"id":5,"method":"updateLibrary","params":{"change":{"rate":{"item":{"song":"i.example"},"rating":"like"}}}}
{"id":6,"method":"updateLibrary","params":{"change":{"pin":{"id":"p.example","pinned":true}}}}
```

Use a catalog ID for additions and a personal playlist ID for pins. Feedback accepts `like`, `dislike` or `clear`. Artists support only a catalog favorite (`like`). A result of `true` means Apple accepted the request. Check `libraryContains`, `libraryRating` or `pinnedPlaylists` for the resulting state, especially after a lost reply.

To enable playlist edits, pass `--edit-playlists` before the profile directory or `--token-session`. Only then does `hello` advertise the following playlist methods.

```jsonl
{"id":7,"method":"createPlaylist","params":{"name":"Mix","tracks":[{"song":"i.example"},{"musicVideo":"123"}]}}
{"id":8,"method":"editPlaylistDetails","params":{"id":"p.example","previous":{"name":"Mix","description":"","isPublic":false},"details":{"name":"New mix","description":""}}}
```

`createPlaylist` returns the created collection. It defaults to private with an empty description and no tracks. Set `isPublic` or `allowDuplicates` explicitly to enable sharing or repeated track IDs. Check the library after a lost reply before retrying creation.

For `editPlaylistDetails`, copy the latest personal playlist title, editorial notes (empty if absent) and visibility into `previous`. Send the desired name and description in `details`. Omit `isPublic` there to preserve visibility. Cortland checks the snapshot before submitting changed fields. A concurrent change after this check is still possible. Read the playlist again after `playlistChanged` or an uncertain response.

For track edits, use a single-use ticket.

1. Call `beginPlaylistEdit` with a library playlist ID such as `{"id":"p.example"}`. The result contains ordered `entries` and a single-use `ticket`. Beginning another edit or disconnecting discards the previous snapshot.
2. Call `commitPlaylistEdit` with `{"ticket":"…","change":{"down":2}}`. Use `up`, `down` or `remove` with a zero-based index in the original entries. Each duplicate has its own index. The desktop editor’s restrictions apply. To append, use `{"append":{"tracks":[{"song":"123"}],"allowDuplicates":false}}` as the change. Repeated IDs require explicit opt-in.
3. A verified edit returns `true`. After `playlistChanged`, a network error or a lost response, read a fresh snapshot and check the order before deciding whether to edit again.

| Method | Parameters |
| --- | --- |
| `disconnect` | Release this service’s catalog, caches and Store reader. Only `hello` and `disconnect` remain available. Other valid requests return `authRequired`. Restart the process to reconnect. |
| `hello` | None. `capabilities.sessionActive` reports whether the session is still loaded. In `capabilities`, `localMetadata` reports a configured Music folder and `storeReader` is `null` (no provider), `profile` (lazy profile lookup) or `attached` (injected reader). Discovery never opens a Store session. Cloud songs, playlists and attachments can still return `authRequired`. |
| `discovery` | `page` is `Home`, `New`, `Radio` or `MadeForYou`. Returns sections, `account_required` and `incomplete`. Motion URLs are omitted. |
| `libraryContains`, `libraryRating` | `item` holds one typed ID, for example `{"song":"123"}`. Other keys are `artist`, `album`, `playlist` and `musicVideo`. Membership requires a catalog ID. Rating returns `like`, `dislike` or null. |
| `editablePlaylist` | Catalog playlist `id`. Returns the matching editable library playlist or null. |
| `playlistEntries` | Editable library playlist `id`. Returns entries in playlist order, including duplicates. |
| `albumDiscovery`, `albumPopularTracks` | Album `id`. Returns related releases, playlists and videos, or a sorted list of popular track IDs, respectively. |
| `albumPresentation` | Catalog or library album `id`. Returns sorted `popular_tracks` IDs and `has_motion`. |
| `artistPresentation` | Catalog artist `id`. Returns `bio`, `logo_url`, `wide_image`, `motion_poster`, `has_motion` and a `concerts` preview. Signed artwork is omitted and motion playback URLs stay private. |
| `artistConcerts` | Catalog artist `id`. Returns the separate concerts page. Each event has `id`, `city`, `details` and an optional `schedule` with venue-local `local_date`, `local_time` and `venue`. |
| `searchArtists`, `similarArtists` | Search by `query` or request similar artists by artist `id`, respectively. |
| `artistSongCandidates` | Artist `name` and optional artist `id`. |
| `pinnedPlaylists` | None |
| `library` | `section` is `recently_added`, `artists`, `albums`, or `songs`. Pass the previous `next` as `cursor` until null. Restart on `libraryChanged`. |
| `search`, `searchLibrary` | Send `query`. For another page, repeat the same method and query with one object from `next` as `cursor`. Each cursor resumes one category. Keep the other cursors and replace only the one used. An empty array means no more pages for that response. |
| `playlistFeaturedArtists` | Optional catalog playlist `id` and fallback `artistIds` array. |
| `playlistSongCandidates` | `artistIds` array. The first three IDs seed suggestions. An empty list requests chart suggestions. |
| `linkedMedia` | Apple Music station or music video `url`. Resolves the catalog ID and returns metadata with a canonical link. |
| `startStation` | Station `id`. Returns `mode` as `tracks` with an initial track list, `broadcast` or `protectedStream`. No stream URL is returned and playback stays stopped. Use `stationTracks` for later batches of a track station. |
| `album`, `artist`, `playlist`, `personalPlaylist`, `stationTracks` | `id` of the corresponding resource |
| `playlistFolder` | Optional folder `id`. Omit for the root. |
| `recordingAlbum` | `isrc` |
| `cloudPlaylists` | Optional `cursor`. Returns Cloud Library playlist IDs, names, counts and cover recipe availability. |
| `cloudSongs` | Optional `playlist` (numeric `itemId` from `cloudPlaylists`) and `cursor`. Returns track and recording tags, rating, comments, dates and audio properties. |
| `cloudAttachment` | Positive numeric `cloudId` from `cloudSongs`. Reads the raw lyrics attachment without resolving playback. Preserve all 64 bits of the ID. |
| `cloudLyrics` | Library song `id`. Returns the raw Apple Cloud Library attachment or `null` when absent. Missing Store authorization returns `authRequired`. No local or LRCLIB fallback. |
| `libraryUploads` | Optional first-page `limit` from 1 to 100, then only the opaque `cursor`. Returns validated personal uploads in `items`, raw songs scanned on this page in `scanned`, the nullable library song count in `total` and a nullable `next` cursor. Continue even through empty pages until `next` is null. Restart on `libraryChanged`. No per-song requests or file reads. |
| `libraryUpload` | Library song `id`. Returns the validated personal upload with genres, release date, addition date, content rating, copyright, favorite status and Apple’s nullable `libraryHasLyrics` flag. A single linked library album supplies separate `albumArtist`, `albumTrackCount`, `albumDateAdded`, `albumGenres` and `albumInFavorites` fields. No playback, local or third-party enrichment. |
| `uploadDetails` | Library song `id`, optional booleans `includeStreamTags` and `includeCloudLyrics` (both default false) and optional `cloudSongPage`. Returns the exact library upload, playback metadata when available, and each resolved tag’s source. |
| `cloudMetadata` | Library song `id` beginning with `i.`. Returns recording tags, audio properties, duration in milliseconds, song ID, artwork availability, playback-reporting flag and the selected asset’s MD5 when available. |
| `cloudArtwork` | Library song `id`. Returns the original image as standard base64 or `null` if absent. Signed URLs remain private. |
| `lyrics` | Song `id`. Timings use Rust duration objects with `secs` and `nanos`. |

Search returns `artists`, `collections`, `tracks`, ordered `topResults` with typed IDs, `favoriteArtistIds` and `libraryPlaylistIds`. Pages can overlap. Merge by resource type and ID, preserving the first occurrence. When a library playlist has a `playlist_catalog_id`, use it to match the public result and keep the library `id` for edits. Never send a continuation URL. For example, if library search returned the songs cursor below, request the next page with

```jsonl
{"id":4,"method":"searchLibrary","params":{"query":"piano","cursor":{"category":"songs","source":"library","offset":10}}}
```

To include Store metadata in `uploadDetails`, add `"cloudSongPage":{}` to the parameters. This reads one Cloud Library page. Only a unique match on that page for the playback asset’s full cloud ID contributes tags. Existing values win. Check `cloudSong.item` for the original fields, including play and skip counts when supplied. For status `more`, repeat with the returned `cloudSong.next` object as `cloudSongPage.cursor`. Start over on `libraryChanged`. A missing Store grant returns status `authRequired` without losing the library and playback fields. Lyrics attachments are requested separately.

For embedded tags, pass `"includeStreamTags":true` to `uploadDetails`. The service reuses a completed probe or reads up to eight 512 KiB media blocks with no audio output. Later requests on this connection can use cached tags, including `lyrics`. A failed probe sets `streamError` and retains available library and playback metadata. Local originals take priority over stream tags. Cloud attachments fill missing lyrics only when requested. The desktop and audio service have separate caches.

For one personal upload, request `{"id":4,"method":"uploadDetails","params":{"id":"i.example","includeCloudLyrics":true}}`. Use a real library song ID. Cortland verifies the ID and play parameters before requesting playback metadata. `resolved.tags.lyrics` preserves the original text. `parsedLyrics` uses the probed stream duration when available, otherwise the library duration to validate LRC, enhanced LRC and TTML. Treat `untimed` lines as display-only. Missing text returns null. By default no media blocks are read. The method never fetches artwork or third-party lyrics. A playback failure leaves the library result intact and sets `playbackError`. Check `localMatched` and `streamProbed` before interpreting absent tags.

`resolved.tags` contains the available text fields. Each populated field has a matching key in `resolved.sources`. Precedence is `local`, `stream`, `library`, then `playback`. An explicit attachment request fills missing lyrics from `cloudAttachment` only. The raw library flag `libraryHasLyrics` never suppresses this request. `attachmentStatus` distinguishes `notRequested`, `notNeeded` (lyrics already present), `present`, `absent` and service errors such as `authRequired`, `unavailable` or `network`. Use `cloudLyrics` for a direct attachment check independent of other sources.

The optional Music folder enables embedded lyrics and original tags for matching uploads. The desktop checks the system Music folder. Audio always streams from Apple in upload mode. While decoding an upload, Cortland reads embedded lyrics, composer, date, copyright, album artist, genre, grouping, comment, lyricist, ISRC, track and disc numbers, BPM and rating from that same stream. Matching local tags take precedence. Stream tags fill missing fields for subsequent lookups and stay in memory. Apple may omit these tags from the streamed rendition. Cortland discards signed playback URLs after use. An explicit `cloudMetadata` cache miss resolves a fresh playback URL without downloading audio. Library pagination never starts that lookup for each row.

The lyrics reader supports plain text, TTML, LRC, enhanced LRC, and LRCLIB's LyricsFile YAML format. By default, lyrics lookup can send title, artist, album and duration to LRCLIB for missing timing or text. To disable these requests, turn off **Use LRCLIB** in desktop lyrics settings or pass `--no-lrclib` before the service profile or `--token-session`. Embedded LyricsFile parsing stays available. Apple's catalog lyrics flag does not describe custom upload attachments.

Cloud Library pages use [DAAP metadata fields](https://github.com/owntone/owntone-server/blob/master/src/dmap_fields.gperf). Dates are Unix seconds and durations are milliseconds. Pass the entire `next` object back as `cursor` for the same resource, until null. Restart on `libraryChanged`. Cloud IDs, playlist item IDs, and Music API IDs are distinct. The Store methods return `authRequired` when the Store session is missing or denied. If a signed lyrics URL expires, Cortland asks the same Store session for a replacement once and only downloads again if the URL changed. A rejected download returns `rejected` and leaves the Store session intact. Ordinary library browsing, playback and `cloudMetadata` use the Music API profile independently.

Desktop and stdio check for an optional private `STORE_SESSION.plist` in the active subscriber profile on an explicit sync or upload lyrics request. This is an [apple-auth Store session](https://github.com/ibratabian17/amuseic/blob/bab11f747037aa8d819f5e2da9e90becd9e079f6/vendor/apple-auth/src/client/store.cpp#L259-L303) (version 1, XML or binary, at most 1 MiB, mode 0600 on Unix). It contains credentials. Keep it private and use only a session issued for that subscriber. The apps cannot verify account identity across the two token formats. Same-account renewal retains the file. Account changes discard it.

The installed sign-in helper does not create this file or supply fresh device signatures. The apps can try the saved headers alone. Apple may reject those requests. A host with an authorized device implements `daap::StoreDevice`. Use `StoreLogin::discover(device, bag_url)?.sign_in()?` for interactive login, then `session.save_to_profile(profile)?` and `cloud_library.attach_store_profile(profile, Some(device_arc))?`. The device manages credentials, verification prompts and request signing. Rust validates responses, scopes cookies, handles redirects and challenges, checks the device and any supplied account ID, and atomically saves the session. For in-memory use, call `cloud_library.attach_sync(session.connect_device(device)?)?` instead. The attachment download uses a separate client without Store headers. Direct sync has fixture coverage only.

### Apple Music streaming

For personal uploads alone, run `cargo run -p cortland-audio -- uploads <profile-dir>` or launch the desktop with only `CORTLAND_APPLE_PROFILE_DIR` set among the runtime variables. This uses the existing subscriber tokens and a separate desktop queue. Licensed catalog tracks require the full runtime. A new or expired session still needs sign-in.

For integration tests, desktop, audio and services accept `--token-session`. Supply a Music User Token in the test environment. If `CORTLAND_APPLE_DEVELOPER_TOKEN` is unset, the Rust client discovers the Apple Music web developer token. An explicit override must be valid. Browser and native checks require one storefront and an empty or single-song library sample. Neither check follows pagination or fetches song details. For ordinary catalog and library GETs, a 401 can trigger one retry if the public developer token has changed. Time-limited reads, writes and explicit token overrides skip renewal. After an ambiguous authorization failure during validation or a personalized catalog or library GET, the native client checks a fixed public query using only the rejected developer token. Concurrent failures share the check for up to ten seconds. Cancelled requests, time-limited reads, writes and responses with `Retry-After` skip this check. A separate developer denial returns `developerAccessDenied` in the library service. Repeating subscriber sign-in cannot resolve that check. Run `cargo test -p cortland-apple --lib live_developer_catalog_access -- --ignored --nocapture` to see whether Apple currently accepts the public web token for native catalog requests. The test reports both acceptance and denial as valid diagnostic outcomes.

A saved native subscriber grant failed storefront validation when paired with the web developer token. Use the matching pair for native profile tests. Token mode skips saved accounts, native helpers, Store sync and local Music files. In token mode, **Account → Disconnect and Quit** releases the desktop grant. It leaves saved profiles, other processes, browser consent and the launching environment unchanged. In this mode desktop shares app preferences, including output and DSP settings. Queues, recent searches and artwork caches stay in memory because a test grant alone cannot establish account continuity across launches. Use `cargo test -p cortland-audio --no-default-features --features isolated-session --lib live_injected_upload -- --ignored --nocapture` with an independently provisioned test environment. Never paste tokens into arguments or logs. On macOS, `CORTLAND_BUNDLE_NATIVE_CORE=0` omits the helper and runtime from packaging. For a build that refuses legacy startup modes, run `cargo build -p cortland-desktop -p cortland-services -p cortland-audio --bins --no-default-features --features isolated-session`. The isolated desktop also defaults to token mode when opened without arguments. Package that macOS build with `scripts/macos-cargo-runner.sh --package-only target/debug/cortland-desktop`. The runner detects the isolated executable and excludes Native Core even if installed.

On macOS, the default desktop, audio CLI and isolated builds use Rust bindings to AVFoundation for spatial output. When a catalog playback session opens, including after sign-in, the desktop prepares a metadata-only JOC file through AVFoundation. The UI keeps processing events during the one-second registration window. This also covers enabling native Atmos later. Demo and uploads-only sessions skip preparation. Missing JOC support or a persistent renderer stall triggers OpenJOC binaural fallback. System head tracking is unverified. The legacy account feature also uses the Rust renderer. The regular build still uses the installed licensed provider for protected playback.

The isolated build excludes the saved Music API profile reader, Store login, Store session files and legacy password validation. It can still read cloud attachments through an injected authenticated `StoreSession`. A Music User Token does not provide that authorization. When the Store rejects a session or changes the library revision, the next explicit request opens a fresh snapshot through the same attached transport. Restart pagination without a cursor after `libraryChanged`. Use `--no-default-features` with `isolated-session` so Cargo also excludes the default dependencies.

To check an existing session without launching the helper, set `CORTLAND_APPLE_PROFILE_DIR` and run `cargo test -p cortland-audio --no-default-features --features profile-tokens,rust-spatial --lib live_token_only_upload -- --ignored --nocapture`. This opt-in test pages through library songs until it finds a personal upload longer than four seconds. It decodes to EOF from the beginning, midpoint and two seconds before the end, checking sample values and remaining duration without playing sound. It also checks that the separate Store lyrics service requires its own authorization. The test reuses saved tokens and does not exercise fresh sign-in.

Cortland selects a rendition, fetches and demuxes HLS audio, decodes it, and sends PCM to the device in Rust. The selected platform helper calls the [Native Core v0.2.0 runtime](https://github.com/InkCitrus/apple-music-native-core/tree/v0.2.0) for sign-in and licensed sample decryption.

On macOS, the Cargo runner embeds `native-helper` and `runtime/` from `~/Library/Application Support/Cortland/NativeCore` or `CORTLAND_NATIVE_CORE_DIR` at build time when available. Use a trusted installation containing only runtime files. The resulting app can move independently of that folder. Sign in directly on launch. Account profiles stay in Application Support.

For builds without the bundled runtime, run `cargo run -- --connect`, choose **Connect Apple Music**, then select the project folder containing both `build/bundle/native` and `data/runtime`. For a custom installation, use **Advanced** to select the helper file, runtime folder, and profile folder individually, or use the launch variables below. Choose a dedicated, empty or new profile folder under a private parent. Reauthentication replaces the profile contents. Desktop renewal retains the queue and playback position when the sign-in email matches the saved one. An existing valid profile opens the player directly. Cortland remembers the helper, runtime, profile paths, and storefront after connecting. Subsequent launches can omit the launch variables.

For saved connections, **Account → Switch Account…** opens sign-in with a new profile. The current player stays open until the new connection is saved. In the demo, choose **Connect Apple Music** from the sidebar account menu or Storage settings. Finish sign-in in one Cortland window before switching or disconnecting in another. If the saved account changes while a form is open, reopen Cortland before signing in again. **Disconnect and Quit** forgets the active connection locally. Both actions leave the old profile, including helper credentials, on disk and do not revoke Apple authorization. Other saved players watch the connection file and quit when it changes to a different setup or disappears. A periodic check covers missed events. Repeated read failures also close the player. Environment-managed profiles use their configured paths instead.

Public artwork on disk is separated by session path and credential. Rotating a token starts a fresh cache even if the profile folder stays the same. Previous caches, including the old shared artwork folder, remain on disk. The artwork control in Settings clears in-memory covers and portraits.

Token-only launches keep separate sessions by backend and token digest. Rotating the user token starts fresh. The previous shared session stays on disk and is never imported automatically.

To create a profile from a terminal instead:

```sh
cargo run -p cortland-audio -- auth /path/to/native-helper /path/to/runtime /path/to/new-profile
```

Session checkpoints retain public cover URLs and canonical Apple Music links. Signed artwork URLs are omitted from the queue and history, so some covers may need to reload. Older checkpoints are filtered before restore and rewritten on the next normal session save.

Both prompts hide the password and verification code and forward them to the installed helper over its private stdin. The helper saves Apple account state and Apple Music tokens in the profile. Keep that directory private.

Start the desktop player:

```sh
CORTLAND_APPLE_RUNTIME_HELPER=/path/to/native-helper \
CORTLAND_APPLE_RUNTIME_DIR=/path/to/runtime \
CORTLAND_APPLE_PROFILE_DIR=/path/to/authenticated/session \
./scripts/run-macos.sh
```

On Windows and Linux, use `cargo run --release -p cortland-desktop` as the launch command. On Windows, select the corresponding runtime `.exe`. Leave `CORTLAND_NATIVE_MEDIA_LIBRARY` unset when streaming. For a standalone player, run `cargo run -p cortland-audio -- stream <native-helper> <runtime-dir> <session-dir>` with the same JSON commands and either numeric catalog IDs or uploaded library song IDs beginning with `i.`. The backend accepts `automatic`, `lossless`, `hires`, `stereo`, and `atmos`.

Open **Playback Settings** from the gear in the toolbar. Preferences are saved per subscriber profile. Dolby Atmos defaults to **Automatic** and is preferred on compatible outputs. **Always On** prefers Atmos on any output, and **Off** uses stereo. Audio Quality sets the highest stereo tier to use when Atmos is off or unavailable. The default is **Lossless**. Sound Check uses track loudness metadata when present and applies immediately. If a change requires a different stream or renderer, Cortland prepares it in the background and switches at the current position, preserving play or pause state. Renderer changes reuse the active Atmos data. Format changes reuse the song’s rendition list.

**Custom** renders binaural stereo. Cortland prewarms the binaural renderer once a track resolves to Atmos and keeps one spare while playing. **Native** uses system spatial audio where available and initializes the binaural fallback on demand elsewhere:

- **macOS 12 or later.** AVFoundation receives E-AC-3/JOC packets. Cargo launches `Cortland.app` in both debug and release builds so Control Center can associate Off, Fixed, and Head Tracked with Cortland. macOS chooses the audio format label and reads the app icon from the bundle.
- **Windows 10 version 1703 or later.** Cortland renders Atmos to a 7.1.4 layout and sends it to Windows Spatial Sound. Enable a renderer such as Windows Sonic for Headphones or Dolby Atmos for Headphones in the output device’s Spatial sound settings. The device and renderer must expose all 12 speaker positions.
- **Linux.** Cortland uses its binaural renderer. Linux audio servers can run configured spatial filters, but Cortland has no system head-tracking integration there.

For standalone streaming, set `CORTLAND_ATMOS_OUTPUT=system` for the system renderer or `CORTLAND_ATMOS_OUTPUT=binaural` for the default headphone renderer.

On macOS, [benchmark-binaural-spare.py](scripts/benchmark-binaural-spare.py) compares the audio process’s CPU time, resident memory, and skip latency with the spare renderer enabled and disabled. Run it with `--help` for the required paths and track IDs.

Live subscriber playback has been verified on macOS with 24-bit/48 kHz ALAC and Dolby Atmos. Live checks on Windows and Linux are pending. Playback quality describes the source rendition, including when PCM is resampled for the output device.

OpenJOC bundles the SADIE II D1 / Neumann KU100 and D2 / KEMAR HRTF datasets from the University of York Audio Lab under Apache-2.0. Cortland selects D1. See the [OpenJOC attribution and notices](https://github.com/chyinan/OpenJOC/blob/f5b4260a828885645362c954973ef18f6d18048e/THIRD_PARTY_NOTICES.md).
