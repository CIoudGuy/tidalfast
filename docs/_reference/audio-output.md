---
title: Audio Output
description: How Tidalfast decodes audio, runs the shared chain and adaptive streaming, and delivers bit-perfect output.
nav_order: 13
---

Tidalfast decodes tracks at their native sample rate into 32-bit floats (`rusty_aac` for AAC/HE-AAC with SBR and MP4 edit-list priming trim, `symphonia` for FLAC and other formats). Every 16-bit and 24-bit FLAC sample maps losslessly through f32 and back.

## Shared output

1. **ReplayGain** (only when **Volume normalisation** is on, off by default): applies TIDAL's album or track gain with +4 dB preamp, peak-capped to full scale.
2. **Processing:** equalizer, balance, mono, and BS2B headphone crossfeed (each bypassed completely when off or flat), followed by a look-ahead limiter (8 ms). When the EQ is off, the limiter only catches true overs above full scale so unboosted samples pass bit-for-bit.
3. **Output and resampling:** **Same as TIDAL** opens the device stream at the track's rate and lets the OS/sound server resample only when required. Manual **Standard**, **High**, or **Best** resampler modes use Tidalfast's built-in resampler (64, 128, or 256 taps).
4. **Volume:** linear gain matching TIDAL's player (100% = 0 dB, 50% = -6 dB), ramped smoothly over 30 ms.

On Windows, audio engine threads join MMCSS (`Audio` / `Pro Audio`) and disable EcoQoS throttling so background playback stays glitch-free under load.

## Adaptive streaming

**Adaptive streaming** (Settings > Playback > Audio quality, on by default) measures download throughput as each track streams and automatically steps the next track down (Max -> Lossless -> High -> Low) when the connection cannot keep up, then steps back up once bandwidth recovers. It never exceeds your chosen quality, never changes quality mid-song, and never affects offline downloads.

## Bit-perfect output (exclusive mode)

With **Bit-perfect (exclusive mode)** enabled, ReplayGain, crossfade, equalizer, limiter, software volume, and plugin audio taps are all bypassed. Decoded samples are packed directly into the device's integer or float format without rounding or dithering:

| Music | Device format | Bytes per sample | Device output |
| --- | --- | --- | --- |
| 16-bit | 16-in-16 | 2 | Exact source |
| 16-bit | 24-in-24 / 24-in-32 / 32-in-32 | 3 or 4 | Exact source, zero-padded in low bytes |
| 24-bit | 24-in-24 / 24-in-32 / 32-in-32 | 3 or 4 | Exact source (zero-padded in low byte for 32-bit) |
| 16 or 24-bit | 32-bit float | 4 | Exact value |

- **Windows:** opens WASAPI exclusive event-driven mode (`Pro Audio` MMCSS) at each track's native format. Exclusive mode must be enabled in the Windows Sound device properties. Note that exclusive mode bypasses Windows audio enhancements (Dolby, Nahimic, MaxxAudio).
- **Linux:** asks PipeWire/PulseAudio to release the sound card and opens the card's ALSA hardware device (`hw:`) directly. If permission is denied, add your user to the `audio` group (Flatpak grants device access automatically).
- **Hardware volume:** when the DAC exposes a hardware volume control (WASAPI endpoint hardware volume or ALSA mixer), the volume slider turns it down relative to the system level without touching audio samples, and restores the system level on release. Devices without hardware volume stay at 100%.
- **Release when paused:** on by default so other apps can use the audio device while Tidalfast is paused.
