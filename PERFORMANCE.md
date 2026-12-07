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

## Next measurements and changes

1. Profile visible waveform and lyric animations. Isolate their invalidation from the root view. Virtualize the longest playlist first, including duplicate rows, reveal motion, playback jumps, and focus.
2. Measure time spent in Metal glass blur, backing store and compositor passes, then in video decode, conversion and texture upload. Compare the same pixel regions at scroll edges, glass lenses, and animated artwork. Repeat GPU checks on Windows and Linux.
3. Track decoded artwork and GPU atlas residency across repeated navigation. Move PNG-baked covers to direct `RenderImage` with explicit atlas lifetime handling. Set budgets from measured resident bytes and revisit rates.
4. Trace stale search requests, repeated catalog and library loads, thumbnail rendition disk probes, and cold start contention. Use measured request lifetime and hit rates to choose cancellation, batching, cache bounds, and connection limits.
5. Measure buffered lead and stalls before adding bounded CDN lookahead. Compare effect, resampler, and Atmos hot paths using the same output device and active renderer. Preserve handoff and short seeks.
6. Run longer unplugged trials for actual battery impact. Record thermal state and display refresh. Repeat playback and load checks with signed-in Apple Music, Windows spatial output, and Linux audio.

## Related issues found

- Search errors and successful queries remain in the in-memory search map for the session. A transient failure can suppress retries for the same query.
- Baked artwork maps lack eviction and need a residency check across a long signed-in navigation session.
- An artist hero decoder can remain active while the hero is scrolled out of a visible window. Tie playback to the hero's clipped viewport when doing the next motion pass.
