---
title: Make It Even Faster
description: Fast song starts, scrolling performance, and how to keep large libraries light.
nav_order: 6
---

## Faster starts and skips

Tidalfast begins playing a track as soon as the first audio arrives instead of
waiting for the full buffer, skips do not wait on fades, and the next song in
your queue preloads early so transitions stay instant and gapless.

## Scrolling and large libraries

The sidebar is drawn alongside every page, so its sorting work can affect
scrolling elsewhere in the window. Library ordering looks up each row's
position once per sort instead of repeatedly searching the full saved order,
which keeps large libraries smooth while preserving your chosen sort, pins,
and folders.

The main window draws only as needed, pauses animations when covered or
minimised, and follows the display's frame pacing.

## Plugins

Tidalfast has no built-in plugins. The TidaLuna compatibility runtime stays
completely unloaded until you turn on **Enable TidaLuna plugins** in
**Settings > Plugins (TidaLuna)**, so it costs zero CPU and zero memory when
off. When enabled, heavy plugin Web Workers run on dedicated background
threads so scrolling and playback stay smooth.

## Network delays

If TIDAL is slow to answer, the top bar shows a spinner. Your playlists and
Home show what they showed last time until the update arrives.
