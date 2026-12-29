---
title: Performance
description: Performance targets, optimizations, and built-in benchmarks.
nav_order: 12
---

Tidalfast keeps startup, scrolling, playback, and plugins fast without an Electron browser engine.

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

## What makes Tidalfast fast

- **Zero overhead when TidaLuna is off:** the plugin runtime stays unloaded until enabled in **Settings > Plugins (TidaLuna)**.
- **No click stutter on animated themes:** clicks invalidate only `:active`-matched CSS rules instead of recascading the whole page, and the runtime yields smoothly to due `requestAnimationFrame` callbacks under input bursts.
- **Fewer idle wakeups and lighter frames:** skips redundant window wakeups, does less per-frame work on Home/sidebar/pages, blurs cover previews at half resolution, caches font hinting across sizes, and bypasses accessibility bookkeeping when no screen reader is active.
- **Hybrid-CPU and laptop efficiency:** audio output threads opt out of EcoQoS throttling while background video/worker threads steer to efficiency cores on Windows and macOS laptops; animations and plugin loops pause when minimized or covered.
- **Memory given back while away:** on Windows, ten seconds after the window is minimized or closed to the tray, and every five minutes while it stays away, the memory it held goes back to the system; what the app uses again returns as it is needed.
- **Fast animated themes and plugins:** static vs animated layer splitting, cached gradient meshes and keyframes, copy-on-write overlays, blank/identical canvas frame skipping, and O(1) audio cache indexing.
- **Bounded memory:** artwork textures, lyrics, audio buffers, and plugin caches are capped cleanly across long sessions.

## Built-in benchmarks

Deterministic benchmarks require `--features demo` and no TIDAL account:

```sh
cargo build --release --features demo
target/release/tidalfast --demo --demo-bench startup
target/release/tidalfast --demo --demo-bench scroll
target/release/tidalfast --demo --demo-bench browse
target/release/tidalfast --demo --demo-bench session
```

Useful flags: `TIDALFAST_WINDOW_POS=-2600,-1800` (off-screen), `TIDALFAST_REPAINT_TRACE=1`, `TIDALFAST_LUNA_STATS=1`, and `--demo-bench-out FILE`.
