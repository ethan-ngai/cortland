# Performance

Measure paired runs from release builds on the same device, display, output, catalog data, and window size. Record cold and warm runs separately. Keep artwork, glass, animation timing, audio quality, and the transport controls in the comparison.

| Scenario | Metrics |
| --- | --- |
| Launch offline and signed in, cold and warm | Time to first frame and first usable results, CPU time, physical footprint, requests and bytes, disk reads |
| Scroll a long playlist, search rapidly, open albums and revisited pages | Presented FPS, p50/p95/p99 frame intervals and missed refreshes, input-to-frame latency, build/layout/paint time, GPU fragment time and texture bytes, request overlap and cache hit rate |
| Play with lyrics and motion artwork, then cover, minimize, and restore the window | Presented frames, decoder work, allocations, CPU/GPU time, package and interrupt wakeups, physical footprint, energy over a fixed interval |
| Play, pause, seek, skip, and change rendition with stereo, resampled PCM, and Atmos | Time to first audio, underruns, seek and handoff p95, CPU and allocations per decoded second, sample accuracy, queue bytes, CDN throughput and request latency |
| Revisit cached art and fill a cold cache | Fetches avoided, transferred and copied bytes, writes and metadata operations, eviction latency, cache occupancy and repeated navigation footprint |

## Verified changes

- Idle native audio worker blocks pending commands. Two macOS trials went from 161 and 165 interrupt wakeups per two seconds to zero. PCM queue storage fell 87.5% at common rates. A silent 44.1 kHz ALAC fixture passed pause, seek, resume and EOF through a 48 kHz output.
- Artwork disk eviction uses an index. At 512 entries, median maintenance went from 0.613 to 0.020 ms across 512 simulated writes on the local filesystem. Motion video shares in-flight requests and compressed bytes within the existing memory cache budget.
- Playlist previews publish appended batches. A synthetic 10,000-track load in 100 pages went from 495,000 to 9,900 preview track clones before the final snapshot. Median clone/drop time went from 50.845 to 1.002 ms.
- Hidden motion artwork parks behind a bounded frame channel. Fully clipped playback waveforms stop requesting display frames. The BGRA channel swap preserves pixels and reduced debug conversion time from 7.52 to 0.91 ms for an 864 × 486 frame. Optimized swizzle timings stayed near 0.1 ms.
- Metal glass blur clips five pass pairs to the regions sampled by visible lenses and scroll edges in the demo. Median fragment time for those passes was 75–78 µs before and 10–56 µs after in matched active traces. The demo's 2720 × 1722 window matched pixel for pixel in one paired capture. Presentation counts varied substantially across runs.
- Paused PCM worker context switches fell from a median of 378 to 200 per two seconds in three matched macOS release trials. The 512-frame callback microbenchmark fell from 1.445 to 0.549 µs for stereo and 1.454 to 0.376 µs for downmix. Apple spatial output retains its status polling.
- Two native 200-row waveform trials measured 378 and 363 root renders over three seconds with an active baseline. Both isolated trials measured zero root renders while the waveform kept ticking. A fully clipped waveform produced zero ticks. Shelf geometry also skips its second allocation.
- Catalog ID lookups across 10,000 artists and 10,000 collections took 226.4 ms before and 2.0 ms after indexing in a release microbenchmark. Index construction took 1.3 ms. Search keeps 32 query results and can suppress both calls for a superseded preview that has yet to start. Failed catalog requests can retry, and UI artwork decode borrows shared compressed bytes.
- Tinted-only Metal batches on shader-readable targets skip the framebuffer copy. Other batches copy only the regions sampled for sharp glass. Three headless scenes matched their baseline RGBA output, including an odd-size frame and mixed glass. Metal API validation also passed after fixing depth storage across split passes.
- The playback clock sleeps while a live player has no track or demo playback is paused. Release demo playback held position across pause and resumed. Fully clipped artist heroes release their decoder.
- Release mono and stereo resampler benchmarks improved 5–9%. Converted sample bits and tail matched the baseline across mono, stereo, and six channels.
- Direct BGRA conversion keeps the same cover and card pixels and drops the encoded PNG copy. A 480 × 480 cover went from 244 to 57 µs for conversion to GPUI pixels, excluding image resize and I/O. An atlas probe verified that an outgoing fade retains the upload and final owner release evicts it.
- A cold discovery card cache targets 32 MiB of decoded pixels while protecting the active page. Forty-four synthetic 640 × 360 cards retained all their art while active and 36 after navigation, with evicted cards eligible for the existing demand path.
- Warm artwork hits reuse their recency keys and skip a second lock and pruning pass. The 27-candidate rendition generation microbenchmark improved from 7.09 to 3.26 µs with identical URL order. Startup shares the initial cover and backdrop source, confirmed with matching pixels and color fields for bundled and fallback art.
- Matching placeholder palettes share one 320 × 200 backdrop field per appearance. Bundled artwork keeps its own field. A tracklist uses one density spring across its rows while retaining individual interaction and reveal springs.
- Playing Next preparation for 1,000 rows fell from 122.5 to 45.0 ms over 500 synthetic preparations. Playlist row metadata projection for 10,000 rows fell from 113.5 to 30.3 ms in narrow layouts and 113.4 to 42.9 ms in wide layouts over 100 preparations.
- Two signed-in Lossless tracks had 68–80 ms warm first-segment downloads and 70–88 ms warm midpoint downloads. The existing client fetches initialization and the first segment concurrently. These were read-only CDN measurements without device output or playback.
- Fragment parsing packs decryption ranges per segment. Synthetic release parse and drop medians fell from 2.254 to 0.777 µs for 128 ALAC samples and from 3.784 to 1.509 µs for 200 EC-3 samples.
- Bounded buffering for compressed catalog pages lowered release gzip loopback body and parse medians from 144 to 33 µs at 10 KB and from 1,047 to 202 µs at 76 KB. Large responses retain a streaming fallback and the existing response limit.
- In a release microbenchmark, 20,000 fallback album lookups across 2,000 albums improved from 661.5 to 5.91 ms after a 4.55 ms first-use index build. Explicit album IDs still bypass this index.
- A first-occurrence catalog track index also serves queue, session, and artwork lookups. Across 24,000 tracks, 20,000 synthetic release lookups fell from 382 to 0.96 ms after a 1.63 ms build. Progressive playlist appends update the ready index in place.
- Deferred artwork built 12 subtrees per frame instead of 500 at the top and after a jump in a native 500-row probe. The two versions produced identical RGBA pixels, row bounds, scroll extent and the same Tab advance after the jump.
- The Metal drawable now supports the texture reads that Liquid Glass requires in release builds. A native release demo playlist passed Metal API validation after the correction.
- Buffered settings and session serialization preserves file bytes and atomic replacement. With file sync included, 75 paired release trials on default settings went from 693 write calls to one and 5.88 to 4.00 ms median. A synthetic 823 KB session went from 340,034 writes to 101 and 491 to 5.0 ms across 31 pairs.
- Personal playlist previews seed a membership index once per scan. For 10,000 IDs over 100 pages, synthetic release bookkeeping medians improved from 14.05 to 1.23 ms on initial load and from 30.09 to 1.40 ms on refresh.
- Immediately opened streams wake the worker when the producer publishes readiness or exits. In 64 paired release channel simulations, publication-to-observation p50/p95 went from 8.13/15.02 to 0.019/0.032 ms and timed-out waits from 236 to zero. Download, decode, and device output were outside this comparison.
- A 120-album native fixture retained 60 live collection backdrop pairs under an 8 MiB pixel budget, reducing retained RGB fields from 15.82 to 7.91 MiB. Warm revisits used no artwork reads, and aged-out revisits rebuilt in 3.25–6.18 ms from local JPEG bytes without rereading metadata. Peak process footprint did not show a reproducible decrease.
- Local standard decode reuses PCM storage and passes borrowed samples directly to the rate converter. Across 60 seconds of 96 kHz ALAC, extra PCM allocations went from 1,407 to one at source rate and zero at 48 kHz. Release decode and copy medians were 146 to 145 ms at source rate and 232 to 222 ms at 48 kHz. Both output sample sequences matched bit for bit.
- Superseded personal playlist scans stop between pages. In a 100-page mock transport fixture superseded after page two, requests fell from 100 to 2 and median obsolete worker duration from 458.4 to 9.2 ms. Scans that remained current preserved result order and partial results on failure.
- The wide artist hero cache targets 32 MiB of decoded pixels and pins the active hero. In a native 12-artist fixture, CPU asset bytes fell from 67.5 to 28.1 MiB and five of the 12 original Metal atlas entries remained. A cold revisit reuploaded the poster in 11.46 ms from local bytes without rereading presentation metadata. All 5,760,000 poster bytes matched the prior renderer. Physical GPU allocation was outside this comparison.

## Next measurements and changes

1. Profile word-synced lyric animation and isolate its invalidation from the root view. Virtualize the longest playlist with explicit support for offscreen focus and jump geometry. A native 500-row probe showed that spacer culling wrapped Tab focus from row 5 to row 0 and lost the bounds of row 250, even with identical scroll extent.
2. Measure time spent in Metal glass blur, backing store and compositor passes, then in video decode, conversion and texture upload. Compare the same pixel regions at scroll edges, glass lenses, and animated artwork. Repeat GPU checks on Windows and Linux.
3. Track decoded artwork and GPU atlas residency across repeated navigation. Set budgets from measured resident bytes and revisit rates.
4. Trace stale search requests, repeated catalog and library loads, thumbnail rendition disk probes, and cold start contention. Use measured request lifetime and hit rates to choose cancellation, batching, cache bounds, and connection limits.
5. Measure buffered lead and stalls before adding bounded CDN lookahead. Compare effect, resampler, and Atmos hot paths using the same output device and active renderer. Preserve handoff and short seeks.
6. Run longer unplugged trials for actual battery impact. Record thermal state and display refresh. Repeat playback and load checks with signed-in Apple Music, Windows spatial output, and Linux audio.

### Playlist virtualization

Song artwork builds near the clip. The current stage and playback jumps share item order, verified with duplicate occurrences, disc headers, and appended pages. Native stage captures matched before and after factoring at the top and after scrolling. A separate native 500-row `ListState` prototype built six track rows and passed six routed Tab and Shift+Tab checks, including entry from offscreen chrome. Enter activated four tested links. The prototype used direct scrolling and focus after an explicit draw.

On Apple M5 Pro, the current stage's forced CPU draw median was 23.7–26.5 ms for 500 rows and 572.7–646.8 ms for 10,000 rows. Process RSS after 48 draws was 182–183 MiB and 1,569–1,764 MiB respectively. These release fixtures scrolled the actual stage in 1100 × 761 and 1360 × 861 point windows at 2× scale, with a local catalog and simulated playback. The timings cover CPU draw work. RSS is total resident memory.

A second synthetic native probe kept the existing scroll `Div` and deferred interactive subtrees behind exact-height row slots. At 10,000 rows, median draw fell from 94–101 to 2.55–2.94 ms and only 9–10 interactive rows built. Registering all offscreen focus targets raised the median to 46–50 ms. Both densities matched scroll extent, sampled child bounds, and the tested diagonal deltas. Each mode still laid out all 10,000 row slots.

1. Defer real track row construction behind exact-height slots in the existing scroll `Div`. Feed visible rows and offscreen slots from the same density spring. Verify history restoration, both ends of playback jumps, and Reduce Motion.
2. Give artist and album links stable focus handles. Preserve the focused row and active interaction state while clipped. Reveal the next logical row before advancing focus across the materialized boundary. Verify Tab, Shift+Tab, and activation from the sidebar, toolbar, and footer. Keep the fully materialized stage while assistive technology is active.
3. Compare diagonal gestures, momentum, and nested shelf scrolling. Enable the virtual stage after a native 10,000-row run verifies row builds, frame intervals, focus, scroll behavior, and pixels.

## Related issues found

- Remaining baked artwork maps need a residency check across a long signed-in navigation session. Some covers depend on one-time loading paths and need reload support before eviction.
- The vendored Metal unit-test target references fixtures and fonts from the upstream GPUI checkout. GPU pixel comparisons ran in a separate headless harness against the renderer.
- A superseded personal playlist request already in flight can finish its current page. Sharing overlapping refreshes would also need to preserve reads after confirmed mutations.
- Artist continuation chains for supplemental shelves currently start after primary shelves succeed. Overlapping them would change request behavior when the primary data fails and needs cancellation support first.
- A cross-thread PCM pool reduced allocations in a synthetic channel replay but did not consistently improve throughput. It would retain additional buffers while active.
- The Playing Next panel still constructs the whole queue. Its row reorder animation and drag targets need their own viewport measurements.
