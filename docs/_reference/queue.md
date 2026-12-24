---
title: The Queue's Rules
description: How Playing next, Next up, shuffle, repeat, history, and content filters work.
nav_order: 2
---

The queue has two sections: **Playing next** (songs you added manually) and **Next up** (the remaining songs in the current playlist, album, artist, or mix). Your manual songs always play before **Next up**.

## Starting and navigating

- **Play vs Shuffle.** Clicking **Play** on a page or card starts from the first available song with Shuffle off. Clicking **Shuffle** starts a fresh shuffled run with Shuffle on. Double-clicking any row starts at that exact row right away (even far down a long playlist) while keeping your current Shuffle mode.
- **Play bar Play/Space.** Resumes the current track at its paused position.
- **Sorted and filtered lists.** Playing from a sorted or filtered list plays only the matching playable songs in the displayed order (skipping unavailable rows). If nothing matches, Play is disabled.
- **History.** Each new context starts a fresh queue History (up to 100 tracks, newest last). **Previous** steps back through History; clicking a History row jumps back to it.

## Manual queue (Playing next)

- **Add to queue** appends songs to the end of **Playing next** (duplicates allowed). Adding an album appends all of its tracks in album order.
- **Playing a track removes its occurrence** from **Playing next** once it starts (whether naturally, via Next, or by clicking it). Other queued copies stay.
- **Clicking a row in Next up** skips straight to it and drops the rows above it.
- **Starting a new album or playlist** replaces **Next up** while keeping your **Playing next** songs queued ahead of it.
- **Clear** empties only **Playing next** and leaves **Next up** untouched.
- **Drag and drop** reorders **Playing next** or inserts dropped tracks at a chosen position.
- **Remove from queue** (`x` button or right-click) removes any row from **Playing next** or skips a row in **Next up** for the rest of the current context.

## Shuffle, repeat, and persistence

- **No repeats within a shuffle.** Each recording plays once per shuffle round (deduplicating identical ISRCs / clean+explicit pairs). Recent plays are remembered in `recent_plays.json` so fresh shuffles and autoplay avoid repeating recently heard tracks.
- **Repeat preserved.** Starting another track keeps your Repeat setting (`Off`, `All`, `One`).
- **Saved across restarts.** Closing Tidalfast saves your current track, position, **Playing next**, context, shuffle order, and repeat state. On relaunch, the track waits paused at its saved position.

## Blocked content and filters

- **Blocked tracks and artists** (synced from TIDAL) are automatically skipped in **Playing next**, **Next up**, radio, and autoplay, unless you double-click a blocked track directly.
- **Allow explicit content** and **Allow AI content** (under Settings > Playback) grey out disallowed tracks in lists and skip them during playback and queuing. Music videos are unaffected.
