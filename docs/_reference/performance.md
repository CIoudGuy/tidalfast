---
title: Performance
description: Performance targets, v1.5.1 speedups, and how to run the built-in benchmarks.
nav_order: 12
---

Tidalfast is built to stay responsive on large libraries without the memory and CPU overhead of an Electron web app.

## Typical footprint

Measured on Windows 11 (release build, `--features demo`, off-screen window):

| Metric | Typical result |
| --- | --- |
| Cold startup to first frame | ~270 to 530 ms |
| Idle memory on Home (plugins off) | ~116 to 125 MB private |
| Memory after scrolling 2,000 tracks | ~138 to 147 MB private |
| Scroll CPU time per frame (2,000 tracks) | ~1.0 ms p50 / ~1.5 ms p99 |
| Idle CPU while playing (plugins off) | < 1% of one core |
| Long session (200 track changes, 4 plugins) | Flat ~370 MB (bounded caches) |

## What makes v1.5.1 faster

- **Zero overhead when TidaLuna is off.** The plugin runtime stays completely unloaded unless you enable **Settings > Plugins (TidaLuna)**.
- **Much lower CPU with TidaLuna enabled.** Incremental host-DOM patches, per-frame style/cascade caching, single-pass selector/class/attribute indexes, and idle `requestAnimationFrame` throttling cut plugin wakeups and overlay rebuilds dramatically while keeping full plugin and theme parity.
- **Instant playback from Liked Songs and search.** Tracks play immediately using metadata already in memory without extra round-trips.
- **Bounded memory on long sessions.** Artwork textures, lyrics, audio buffers, and plugin caches are capped and evicted cleanly so memory stays flat across hundreds of track changes.
- **Paused background work.** Animations and plugin frame loops pause automatically when the window is minimised or in the tray.

## Running the built-in benchmarks

Builds with `--features demo` include deterministic benchmarks that need no TIDAL account:

```sh
cargo build --release --features demo
target/release/tidalfast --demo --demo-bench startup
target/release/tidalfast --demo --demo-bench scroll
target/release/tidalfast --demo --demo-bench browse
target/release/tidalfast --demo --demo-bench session
```

- `startup`: time from process start to first presented frame plus idle memory.
- `scroll`: scrolls a 2,000-song playlist (250 covers) and reports p50/p95/p99/max frame CPU time, allocations per frame, and memory.
- `browse`: steps through 20 pages and reports per-region frame cost and memory.
- `session`: simulates repeated track changes to verify bounded memory growth.

Useful environment flags:

- `TIDALFAST_WINDOW_POS=-2600,-1800` runs the window off-screen without stealing focus.
- `TIDALFAST_REPAINT_TRACE=1` logs what requested each UI repaint.
- `TIDALFAST_LUNA_STATS=1` logs TidaLuna thread wakeup reasons and CPU time every 10 seconds.
- `--demo-bench-out FILE` appends each benchmark result line to a file.
