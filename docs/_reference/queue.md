---
title: The Queue's Rules
description: Contract for Playing next, Next up, shuffle, repeat, history, and content filters.
nav_order: 2
---

The queue has two sections: **Playing next** (manually queued tracks, always played first) and **Next up** (remaining tracks of the current album, playlist, artist, or mix).

## Starting and navigating

- **Play vs Shuffle:** **Play** starts at the first playable track with Shuffle off; **Shuffle** starts a fresh shuffled run. Double-clicking any row starts at that row immediately while keeping your Shuffle state.
- **Play bar Play / `Space`:** resumes the current track at its paused position.
- **Sorted/filtered lists:** plays only matching playable rows in shown order (Play is disabled if none match).
- **History:** each new context starts fresh (up to 100 tracks, newest last). **Previous** steps back; clicking a History row jumps to it.

## Playing next and Next up

- **Add to queue** appends to the end of **Playing next** (duplicates allowed; albums append in track order).
- Starting a track from **Playing next** removes that occurrence (other copies stay).
- Clicking a row in **Next up** jumps straight to it and drops rows above it.
- Starting a new album or playlist replaces **Next up** while keeping **Playing next**.
- **Clear** empties **Playing next** only.
- Drag-and-drop reorders **Playing next** or inserts tracks at the drop spot.
- **Remove from queue** (`x` or right-click) removes a row from **Playing next** or skips a row in **Next up** for this context.

## Shuffle, repeat, and persistence

- **No repeats in a shuffle round:** deduplicates identical ISRCs (clean/explicit pairs); `recent_plays.json` helps fresh shuffles and autoplay avoid recent repeats.
- **Repeat** (`Off`, `All`, `One`) persists across track changes.
- **Saved on exit:** current track, position, **Playing next**, context, shuffle order, and repeat state restore paused on relaunch.

## Blocked items and filters

- **Blocked tracks and artists** (from TIDAL) skip automatically unless double-clicked directly.
- **Allow explicit content** and **Allow AI content** (**Settings > Playback**) dim disallowed tracks and skip them in playback and queuing (music videos unaffected).
