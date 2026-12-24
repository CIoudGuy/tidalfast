---
title: Make It Even Faster
description: How Tidalfast keeps startup, playback, scrolling, and plugins fast.
nav_order: 6
---

## Instant starts and gapless skips

Tidalfast starts playback as soon as the first audio arrives instead of waiting for a full buffer, skips without waiting on fades, and preloads the next track early for gapless transitions. Playing from Liked Songs, search results, or far down a long playlist starts the clicked track immediately using metadata already on screen.

## Light on CPU and memory

- **On-demand drawing.** The window only repaints when something changes, pauses animations while hidden or minimised, and follows your display's frame pacing.
- **Fast large libraries.** Sidebar sorting indexes saved positions once instead of scanning repeatedly, and large track tables draw only visible rows.
- **Zero-cost plugins when off.** The TidaLuna compatibility runtime stays completely unloaded until you turn on **Enable TidaLuna plugins** in **Settings > Plugins (TidaLuna)**, costing zero CPU and zero memory while off.
- **Fast plugins when on.** Heavy plugin Web Workers run on dedicated background threads, DOM and CSS updates are batched and cached per frame, and animations pause automatically when the window is minimised or in the tray.

## Smooth over slow networks

When TIDAL is slow to respond, Home, your playlists, and Liked Songs render immediately from local cache and refresh cleanly once the network replies.
