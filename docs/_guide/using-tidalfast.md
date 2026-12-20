---
redirect_from: /using-fastpotify/
title: Everyday Use
description: Play music and videos, arrange playlists, listen offline, find lyrics, and make Tidalfast your own.
nav_order: 3
---

## Player bar controls

The bottom player bar gives you direct control over playback without opening
Settings:

- **Inline quality picker.** Click the quality badge in the player bar to
  switch between **Low**, **High**, **Lossless**, and **Max** on the fly.
- **Seek-bar hover timestamps.** Move the pointer along the seek bar to
  preview the exact timestamp before clicking to seek.
- **Volume and ReplayGain.** Press and hold the volume slider to adjust
  immediately; enable **Volume normalisation** in Settings to apply TIDAL's
  ReplayGain loudness levelling.
- **Now playing.** Click an empty area of the player bar or the track info
  to slide up the now-playing view with the large cover, **Similar tracks**,
  **Credits**, and **Lyrics** tabs. Press `Esc` or click the collapse chevron
  to close it.

## Music videos and Picture-in-Picture

Tidalfast plays unprotected TIDAL music videos up to 1080p alongside songs in
your queue:

- **Video cards and Collection.** Video cards carry quality badges and
  right-click actions. Under **My Collection > Videos**, sort and filter your
  saved videos directly.
- **Compact mode and PiP.** Keep videos playing inside **Compact mode**
  (`Ctrl+Shift+M`) or pop a video out into a resizable Picture-in-Picture
  window while browsing your library.

## Compact mode and Fullscreen

- **Compact mode (`Ctrl+Shift+M`).** Shrinks Tidalfast into a small floating
  player window for music and videos, remembering its size and screen position
  across sessions.
- **Fullscreen (`F11`).** Toggles window fullscreen on Linux and Windows.
  Press `F11` again or `Esc` to return to the normal window.

## Offline downloads and Offline mode

Download albums, playlists, and mixes for offline listening. Downloads run in
the background (with progress, pause, and resume), pick up after restarts, and
keep following playlist changes. Turn on **Offline mode** under **Settings >
Downloads** to play only your downloaded tracks with zero network requests
until you switch it back off.

## TIDAL Upload and My Activity

- **Upload.** Drop audio files on the **Upload** page to create a single or
  add tracks to a release, then edit titles, release type, visibility, track
  order, and cover art (including spectrogram covers).
- **My Activity.** View your monthly top artists from TIDAL alongside local
  listening stats recorded in `listens.jsonl`.

## Middle-click autoscroll

On Windows, and on Linux once turned on, middle-click anywhere in a scrolling
list, then move the pointer away from the starting point. That list follows
the pointer, faster as the distance grows, and the pointer shows the direction
it is scrolling. Speed and dead zone match Chromium's autoscroll. Moving
across another pane keeps the original list in control. A small dead zone
prevents an ordinary middle-click from moving the view. You can also hold the
middle button while moving and release it to stop. Otherwise click again,
press `Esc`, turn the wheel, or switch to another window to stop. Text fields
keep middle-click paste, and sliders and scroll bars keep their own dragging.

This works automatically on Windows, with no setting to enable. On Linux, turn
on **Middle-click autoscroll** under **Settings > Appearance**. It is off by
default because Linux desktops usually paste the primary selection on middle
click.

## Scrolling shelves

Point at a horizontal shelf, such as a row of mixes or Recently played on
Home, and hold `Shift` while turning the mouse wheel. The shelf moves while
the surrounding page stays put. Release `Shift` to scroll the page normally.

## Dragging beyond the visible list

Hold a dragged song near the top or bottom of an editable playlist's visible
area to scroll. Scrolling gets faster closer to the edge and stops when you
move away or release the mouse. This lets you move a song from the end to the
beginning without dropping it along the way. Clear filters and sorting before
reordering playlist songs.

Drag a song from the player bar, the queue, or another list into an open
editable playlist. The line between rows marks its insertion position.
Dropping below the last row appends; the blank area of an empty playlist
accepts its first song. The source song stays in its list or queue, and
playback continues unchanged. Dragging a row within the same playlist still
moves that row.

Select several songs with `Ctrl`-click or `Shift`-click, then drag any
selected row. The whole selection travels together in its displayed order,
even if you selected the rows in a different order. The preview names the
first song and counts the rest. Drop it on a sidebar playlist to append,
between rows of another editable playlist to insert, or on Favourites to save
every selected song. Selected rows have a translucent neutral highlight.
Keyboard focus uses the row highlight without an extra outline.

Dragging an unselected row copies just that song. Reordering within a playlist
still moves one song at a time. Several selected songs dropped back between
the rows of their own open playlist stay where they are. Dropped on that
playlist in the sidebar, they ask before being added again.

## Copying and pasting songs

Press `Ctrl+A` in a playlist, album, or favourites list to select every song
the list shows. A filter narrows the selection to the matching songs.

`Ctrl+C` copies the selected songs' TIDAL links, one per line, ready to paste
into another playlist or a message. `Ctrl+V` in a playlist you can edit adds
every song link on the clipboard to its end. Songs already in the playlist ask
before being added twice, and links that are not songs, such as albums, are
skipped.

`Ctrl+X` in a playlist you can edit copies the selected songs' links the same
way and removes the songs from the playlist, so `Ctrl+V` in another playlist
moves them there.

These keys edit text instead while a search, filter, or other text field has
focus.

## Album credits and reviews, recommended songs

An album page has a **Credits** button (also **Credits** in the album's menu).
It opens a page with the album's own credits (executive producers, labels, and
so on) followed by every song with its roles, such as producers, composers,
and engineers; names that are TIDAL artists open their page.

When TIDAL has a review of the album, it is on the Credits page's **Info**
tab, in full. Names in it are links.

Under a playlist you can edit, **Recommended songs** lists ten songs TIDAL
suggests for it. **Add** puts a song into the playlist at once and takes it
off the list; **Refresh** shows the next ten. Right-click a suggestion for its
menu, or double-click to play it.

## Starting a playlist and resuming

With Shuffle off and the playlist in its original order, its **Play** button
explicitly starts at the first available song. The selected song appears in
the player immediately, including while local playback reconnects. The full
playlist remains the playback source, even when only its first page is loaded.

Double-click a song to start at that row. Sorting the table plays its chosen
order when Shuffle is off. Shuffle chooses a random starting song unless you
choose a specific row. To resume the current song at its paused position, use
**Play** in the bottom player bar or press `Space`.

The **Shuffle** button beside **Play** starts a fresh shuffled play of that
page's songs at once and turns shuffle on for that playback, like TIDAL. This
works on albums, playlists, artists, mixes, and Favourites. The shuffle icon
in the player bar is still a plain on/off toggle.

Scroll an album, playlist, mix, radio, or artist page past its header and a bar
stays pinned at the top with the cover, the title, who made it, and the page's
buttons (Play, Shuffle, Add or Added, Edit and Private on your own playlist,
Share, More), so they are always in reach. A multi-disc album lists each
volume under its own **Volume** heading, with the songs numbered from 1 again;
sorting the table lists the songs flat, as on a single disc.

When you start a song from a sorted playlist or Favourites, it appears in the
player bar straight away while playback connects. Sorting changes the order
you hear without rearranging the playlist saved on TIDAL.

Sorted and filtered views omit unavailable songs and local files from
playback. The rows stay visible, and selecting a repeated song starts that
occurrence. Filtering a playlist or Favourites plays only the matching songs,
including repeated entries. Play is disabled when the view has no playable
songs; it never falls back to the unfiltered playlist in that case. Clearing
the filter restores the original view. Existing Shuffle behavior is unchanged.

Right-clicking a song in an editable playlist offers **Remove from this
playlist** even when the list is sorted or filtered, since removal does not
depend on position. **Move up**, **Move down**, and drag-reorder stay on the
default order, where the rows on screen match the order saved on TIDAL.
Right-clicking the playing song in the player bar offers the same removal
while it plays from a playlist you can edit.

## Card menus

Right-clicking a card on Home, Explore, search, the artist pages, or My
Collection opens its menu anywhere on the card, including over the Play button
that appears on hover. An artist's menu offers **Bio**, **Go to artist
radio**, **Block** (or **Unblock**), **Credits**, **Follow** (or
**Unfollow**), and **Share**. Blocking an artist leaves them out of your mixes
and radios, and the artist page's **...** menu has the same item. A playlist's
menu opens with its cover, title, and size ("19 Items (46:59)"), then **Play
now**, **Shuffle**, **Play next**, **Add to playlist**, **Follow**, and
**Share**.

Album, song, mix, and video menus follow TIDAL's items in TIDAL's order:

- **Album:** **Play now**, **Play next**, **Add to queue**, **Add to
  playlist**, **Add to** (or **Remove from**) **My Collection**, **Save for
  Later**, **Go to artist**, **Share**.
- **Song:** **Play next**, **Add to queue**, **Add to playlist**, **Remove
  from playlist** (on a playlist you can edit), **My Collection**, **Save for
  Later**, **Go to track radio**, **Go to album**, **Credits**, **Go to
  artist**, **Share**.
- **Mix:** **Play now**, **Play next**, **Add to queue**, **Add to playlist**,
  **My Collection**, **Share**.
- **Video:** **Play now**, **Play next**, **Add to queue**, **Save for
  Later**, **Go to artist**, **Share**, and **Open on TIDAL**.

Tidalfast's own items appear after TIDAL's: **Download**, an album's
**Credits**, and anything an installed plugin adds.

## Refreshing a playlist

Choose **Refresh** in a playlist's **...** menu to reload its details and
songs, including changes made elsewhere. The menu item reads **Refreshing...**
and is disabled while loading. Current songs, filtering, and sorting stay
visible. Tidalfast finishes saving your edits before loading changes from
TIDAL. If loading fails, your songs stay visible and you can choose **Retry**.

## Playing from the sidebar

Double-click a playlist, Favourites, album, or artist row in the Library
sidebar to start playing it. A single click still opens the row's page.
Pointing at a row's cover art also shows a play button.

## Finding a setting

The Settings page has its own search field under the title. Type to narrow the
page to matching rows; sections without matches disappear. Clear the field to
see everything again.

## Keyboard and screen readers

Right-click a search, filter, settings, or playlist-editing text field for
**Cut**, **Copy**, **Paste**, and **Select all**. Cut and Copy require a text
selection. Standard keyboard shortcuts, including Undo, still work. `Ctrl` and
`Alt` arrow keys move the caret while a text field has focus; playback and
navigation shortcuts on those keys remain available from song rows and other
controls.

The main window provides screen-reader names for playback controls, library
and song rows, menus, sliders, and settings switches. `Tab` and `Shift+Tab`
move keyboard focus, shown by an outline. `Enter` activates the focused
control; on a song row, it plays that song. The row's **More** button opens
its menu from the keyboard too.

In a playlist, album, or Favourites, focus a song row and use the up and down
arrows to move between whole rows in the displayed order. Rows scroll into
view as you move; `Enter` plays the focused song. `Tab` reaches artist links
and each row's Like and More controls. Arrow navigation selects only the
destination song. Hold `Shift` with up or down to extend or shrink the
selection from its anchor. Press `Delete` to remove selected songs from a
playlist you can edit, just like **Remove from this playlist**. Text fields,
dialogs, and open menus keep `Delete` from acting on the list.

The default local output smooths volume and mute changes over 30 ms. Play,
pause, and stop use gentle fades, while skips start the next track immediately
without waiting for a fade. Natural track transitions remain gapless.

Left and right arrows adjust a focused volume slider by five percentage
points, or the seek slider by one percent of the song. Screen readers can also
read and set these sliders' values. `Ctrl+F` focuses search. `Space` plays or
pauses the current song even when a song row or control has focus. Text fields
keep `Space` for typing, and unmodified letter shortcuts yield to the focused
control.

## Keyboard shortcuts

| Shortcut | What it does |
| --- | --- |
| `Space` | Play or pause |
| `Ctrl+←` / `Ctrl+→` | Previous or next |
| `Shift+←` / `Shift+→` | Seek 10 seconds |
| `Ctrl+↑` / `Ctrl+↓` | Volume up or down |
| `M` | Mute or unmute |
| `B` | Add or remove the playing track from My Collection |
| `S` or `Ctrl+S` / `R` | Toggle shuffle / cycle repeat |
| `Q` or `Ctrl+Shift+Q` | Show or hide the queue panel |
| `L` | Show or hide the lyrics panel |
| `Ctrl+Shift+M` | Toggle Compact mode |
| `F11` | Toggle full screen |
| `Esc` | Close popups, panels, full-screen lyrics, now playing, or full screen |
| `Shift+↑` / `Shift+↓` | Extend or shrink track list selection |
| `Delete` | Remove selected tracks from an editable playlist |
| `Ctrl+A` | Select every song in a playlist, album, or Favourites |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | Copy, cut, or paste track links |
| `Ctrl+F` or `/` | Search |
| `Ctrl+B` | Show or hide the sidebar |
| `Alt+←` / `Alt+→` or `Ctrl+[` / `Ctrl+]` | Back or forward |
| `Ctrl+H` / `Ctrl+L` | Home / Tracks |
| `Ctrl+Shift+A` / `Ctrl+Shift+B` | Go to the playing artist / album |
| `Ctrl+,` | Settings |
| `Ctrl+/` or `?` | All keyboard shortcuts |
| `Ctrl+W` / `Ctrl+Q` | Close the window / quit |

A focused text field keeps its usual keys for typing.

## Controlling it from the command line

The `tidalfast` command controls the copy already running on Linux and
Windows. Each verb prints nothing on success:

```
tidalfast play-pause          tidalfast volume 40
tidalfast play                tidalfast volume-up [percent]
tidalfast pause               tidalfast volume-down [percent]
tidalfast next                tidalfast mute
tidalfast previous            tidalfast shuffle [on|off]
tidalfast seek 15             tidalfast repeat [off|context|track]
tidalfast seek -- -15         tidalfast like
tidalfast seek-to 90          tidalfast play-uri tidal:playlist:<id>
tidalfast show                tidalfast now-playing [--raw]
tidalfast play-search <words> tidalfast play-search --kind artist <name>
```

`shuffle` and `repeat` toggle when used without an argument. Pass a state to
set it directly. `like` adds or removes the playing track from your
favourites.

`play-search` searches TIDAL and plays the best match: a song, or with
`--kind album`, `artist`, or `playlist`, one of those from the start.

`now-playing` prints one readable line. `--raw` prints tab-separated fields.

A verb exits non-zero when Tidalfast is not running.

`tidalfast <link>` opens a TIDAL link, a `tidal:` URI, in the running app, or
starts the app on it. This is what the desktop runs when a link is clicked. On
Linux, Tidalfast is also an MPRIS player, so
`playerctl --player=tidalfast play-pause` and media keys work too.

Desktop launchers and scripts can invoke these commands directly. They reach
Tidalfast through a private channel only your user can open (a Unix socket on
Linux, or a loopback port with a random token on Windows). Use the command
rather than the channel itself.

## Updates

The Windows installer, the portable Windows ZIP, the portable Linux archive,
and writable Linux AppImages update from inside Tidalfast. Click the update
button in the top bar to download a release, then choose when to restart and
install it. Settings can enable automatic background downloads and switch
between Stable, Beta, and Dev channels; restarting always waits for your
click. Closing the update window keeps a download running. You can also check
for a new release manually from **Settings > About > Updates**.

Tidalfast verifies each download's Ed25519 signature and SHA-256 checksum
before installing it. An interrupted or damaged download leaves the running
app alone, and a failed startup restores the previous installation. Updates
keep your settings and sign-ins.

Package-managed installations update through their package manager, including
Flatpak, apt, dnf, pacman, Nix, and Cargo. AppImages in a read-only folder
announce the new release and link to the
[Download page]({{ '/download/' | relative_url }}). Portable archives identify
themselves with `tidalfast-portable.txt`.

## Library order

The menu below the Library filters selects an order for each section. **Name**
and **Recently played** are available throughout; albums also offer **Recently
added**. Items you pin in Tidalfast remain at the top. Sorting or dragging
Library items changes their order only in Tidalfast; it does not rearrange
your TIDAL library.

Drag playlists to choose **Local custom order**. Selecting another sort keeps
the saved arrangement, so selecting **Local custom order** restores it.

Favourites start pinned at the top. Drag the row between pins to choose its
position, or below the pin block to unpin it. Its right-click menu also offers
**Unpin** and **Pin to top**. Dragging a song onto it still saves that song.

Tidalfast follows your system's reduced-motion setting (**Animation effects**
turned off in Windows, or GNOME's **Animations** turned off). Animations then
jump straight to their end state without fades or transitions, while spinners
still turn.

## Windows taskbar and tray controls

Hovering Tidalfast's taskbar button offers **Previous**, **Play/Pause**, and
**Next** beneath its window preview. They control playback directly, update
immediately, and follow the system appearance and display scaling.

Clicking or double-clicking the Windows tray icon shows and raises Tidalfast.
Use **Show or hide Tidalfast** in the tray menu to hide it again.

Closing to the tray removes the window and its preview. Reopening the main
window creates its controls again. Media keys and the system's now-playing
controls continue working while the window is closed.

A window saved on a display that is no longer connected opens centered on the
primary display on Windows and X11. Positions on connected secondary displays
still restore.

## The top bar

The top bar reserves room for the update badge beside Search and stays above
the page. Library, Queue, and Lyrics keep their full height. When the window
narrows, Library, Queue, and Lyrics give up width before the top bar runs out
of room, and return to the widths you chose once it widens. Hover the update
badge to read the available version; click it to open the update dialog.

On Windows, with the custom title bar enabled, the main window's minimize,
maximize, and close buttons share the top bar with Tidalfast's controls. Drag
an empty part of that bar to move or snap the window, and drag a window edge
or corner to resize it.

## Recent

The queue panel's second tab lists tracks you played through Tidalfast. A song
is added after about 30 seconds, or halfway through a shorter song. Paused
time and seeking do not count. Choosing a row starts that song.

The list is stored in `history.json` and is never uploaded. **Settings >
Storage** shows its location and has a **Clear history** button.

## Radio

**Go to song radio** in a song's menu opens a page of similar songs picked by
TIDAL, without starting playback. Playlist, album, and artist menus have
matching radio entries. **Play**, **Shuffle**, and a double-clicked row play
the songs the page shows. The mixes and radios in your collection are under
**Mixes & Radio** in the Library.

## Bit-perfect playback

**Settings > Playback > Audio quality > Bit-perfect (exclusive mode)** sends
each track to the audio device in its own sample rate and bit depth,
untouched. The equalizer, normalisation, and crossfade are bypassed while it
is on, and the quality badge says **bit-perfect** once the device plays the
music untouched. When the device cannot be held, Tidalfast falls back to the
shared output and the badge explains why.

Under the switch, a status line shows what reaches the device, such as
*Bit-perfect · 24-bit / 96 kHz -> USB DAC (exclusive)*, or why it is not
bit-perfect (shared mode, resampled to another rate, the equalizer, or
software volume). On Windows it also lists the rates and bit depths the chosen
device supports in exclusive mode. When the device has a hardware volume
control, the volume slider moves that control and leaves the samples alone,
turning the device down from its system level (never louder); otherwise the
volume stays at 100 %. **Release the device when paused** (on by default) lets
other apps use the device during a pause; off, it stays held for an instant
resume. Each output device remembers whether bit-perfect was on for it. Tracks
in the same format play gaplessly; a track in another format reopens the
device at that format.

- **Windows** holds the device in WASAPI exclusive mode. Exclusive mode must
  be allowed in the device's Sound properties.
- **Linux** opens the sound card's own ALSA hardware device (`hw:`), past
  PipeWire or PulseAudio. It asks the sound server to release the card first,
  the way JACK does, and the server takes it back when playback stops or
  bit-perfect is turned off. Other apps cannot play on that card meanwhile.
  Pick the card under **Output device**, such as a USB DAC; with the default
  output, ALSA's default card is used. If the card stays busy, another
  program is holding it directly: close it, or stop it from using the card.
  If it is refused for permission, add your user to the `audio` group. The
  Flatpak includes the device access this needs. The volume slider moves the
  card's own hardware volume (its Master, PCM, or Digital control) when it
  has one, down from the level the sound server left it at, and puts the
  level back when the card is let go; a card without one stays at 100 %.

## Equalizer

**Settings > Playback > Equalizer** shapes playback on this computer. The
**Graphic** view has ten sliders; the **Parametric** view has up to twenty
bands, each a peak, a low or high shelf, a low, high, or band pass, an all
pass, or a notch, with its own frequency, gain, and Q. Drag a band's handle on
the graph to move it, use the mouse wheel over it to change its width, and
double-click the graph to add a band. Changes glide in and switching the
equalizer on or off crossfades, so nothing clicks.

The **Automatic** preamp turns everything down by the highest boost so the
equalizer does not clip; a limiter still catches what gets past. Save your own
presets by name, rename or delete them, paste an Equalizer APO or AutoEQ
profile (`ParametricEQ.txt`, or a `GraphicEQ:` line) to import it, and copy
the equalizer back out as an Equalizer APO profile. **Find your headphones**
downloads the AutoEQ project's list on request and loads the correction for
the headphone you pick. **Headphone crossfeed** (off by default, three
strengths after Bauer's BS2B) mixes a little of each side's low pitches into
the other, as speakers would, and is bypassed with the equalizer switch.
**Remember for each output device** switches the equalizer, crossfeed
included, with the output device. The equalizer is bypassed while bit-perfect
is on.

## Lyrics

Choose the microphone button in the player bar, or press `L`, to open lyrics.
Synced lyrics follow the playing line automatically. Scroll to pause
following, choose **Follow** to resume it, or choose a line to jump to that
part of the song.

The expand button opens lyrics in full screen. Press `Esc` or choose the
shrink button to return to your previous window size. Full-screen lyrics
scroll smoothly and highlight the playing line automatically. Scrolling by
hand pauses following; choose **Follow** to resume. A wide window shows the
song's cover beside the lyrics, centred together, and an instrumental track
shows just its cover in the middle of the screen. Quitting while lyrics are
full screen returns the next launch to your normal window size.

| Dark theme | Light theme |
| --- | --- |
| ![Full-screen lyrics with the dark player bar]({{ '/assets/images/lyrics-fullscreen-dark.png' | relative_url }}) | ![Full-screen lyrics with the light player bar]({{ '/assets/images/lyrics-fullscreen-light.png' | relative_url }}) |
