---
title: Audio Output
description: Decoding, shared DSP chain, adaptive streaming, and bit-perfect exclusive mode.
nav_order: 13
---

Tracks decode at their native sample rate into 32-bit floats (`rusty_aac` for AAC/HE-AAC with SBR and MP4 edit-list priming trim; `symphonia` for FLAC and other formats). Every 16-bit and 24-bit FLAC sample maps bit-exact through f32 and back.

## Shared output chain

1. **ReplayGain** (when **Volume normalisation** is on, off by default): album or track gain with +4 dB preamp, peak-capped to full scale.
2. **Processing:** graphic/parametric EQ, balance, mono, and BS2B crossfeed (each bypassed when off or flat), followed by an 8 ms look-ahead limiter that passes samples bit-for-bit when below threshold.
3. **Output and resampling:** **Same as TIDAL** opens the device at the track's rate; manual **Standard**, **High**, or **Best** modes use Tidalfast's built-in resampler (64, 128, or 256 taps).
4. **Volume:** linear gain matching TIDAL (100% = 0 dB, 50% = -6 dB) with a 30 ms ramp.

On Windows, audio engine, decode, and WASAPI exclusive threads join MMCSS (`Audio` / `Pro Audio`) and disable EcoQoS throttling for glitch-free background playback.

## Adaptive streaming

On by default under **Settings > Playback > Audio quality**. Measures stream throughput and steps the next track down (Max -> Lossless -> High -> Low) when bandwidth drops, then recovers. Never exceeds your chosen tier, never switches mid-song, and never affects offline downloads.

## Bit-perfect output (exclusive mode)

Bypasses ReplayGain, crossfade, EQ, limiter, software volume, and plugin audio taps, packing samples directly into the DAC's format:

| Music | Device format | Output |
| --- | --- | --- |
| 16-bit | 16-in-16 | Exact source |
| 16-bit | 24-in-24 / 24-in-32 / 32-in-32 | Exact source, zero-padded low bytes |
| 24-bit | 24-in-24 / 24-in-32 / 32-in-32 | Exact source (zero-padded low byte for 32-bit) |
| 16 or 24-bit | 32-bit float | Exact value |

- **Windows:** WASAPI exclusive event-driven mode (`Pro Audio` MMCSS). Enable exclusive mode in Windows Sound properties; bypasses Windows audio enhancements.
- **Linux:** asks PipeWire/PulseAudio to release the device and opens ALSA `hw:` directly (add user to the `audio` group if denied; Flatpak grants access).
- **Hardware volume:** adjusts the DAC's hardware mixer when available without altering samples, restoring system volume on release. **Release when paused** is on by default.
