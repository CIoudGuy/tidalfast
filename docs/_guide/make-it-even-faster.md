---
title: Make It Even Faster
description: How Tidalfast keeps startup, playback, scrolling, and plugins fast.
nav_order: 6
---

## Instant playback and accurate sync

Tracks start as soon as the first audio arrives, skips preload ahead, and clicking a song in Liked Songs, Search, or far down a playlist plays immediately from on-screen metadata. Synced lyrics follow actual audio output delivery rather than buffered decode time.

## Low CPU, GPU, and battery use

- **Minimal wakeups:** Repaints only when visible state changes, stops animating when hidden or covered, and skips accessibility bookkeeping when no screen reader is active.
- **Lighter pages and previews:** Virtualized track tables, O(1) sidebar sorting and audio cache indexing, cached font hinting, and half-resolution cover preview blurs keep scrolling around ~1 ms per frame.
- **Hybrid-CPU aware:** Audio playback threads opt out of EcoQoS throttling while background video/worker threads steer to efficiency cores on Windows and macOS laptops.
- **Zero-cost plugins when off:** The TidaLuna runtime stays unloaded until enabled in **Settings > Plugins (TidaLuna)**.
- **Smooth plugins when on:** Clicks invalidate only `:active`-matched CSS rules, animation frames yield smoothly under input bursts, and Web Workers run on background threads.

## Resilient over slow networks

Home, playlists, and Liked Songs render immediately from local cache and refresh cleanly once TIDAL responds.
