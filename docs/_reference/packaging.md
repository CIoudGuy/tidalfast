---
title: Release Packaging
description: Installer formats, uninstall behavior, and Linux H.264 runtime loading.
nav_order: 20
---

Release packaging configs live in `native-packages.yaml` and `packaging/`.

## Formats

- **Windows:** per-user Inno Setup installer (`-setup.exe`, no admin rights needed) and portable `.zip`.
- **Linux:** `.AppImage`, `.deb`, `.rpm`, and portable `.tar.gz`, plus community Flatpak and Nix flake support.

If Tidalfast is running when you uninstall on Windows, the uninstaller prompts to close it before removing files; portable copies elsewhere are untouched. See [PACKAGING.md](https://github.com/CIoudGuy/tidalfast/blob/main/PACKAGING.md) in the repository for maintainer build commands.

## H.264 for animated covers and music videos (Linux)

Windows decodes H.264 via Media Foundation. On Linux, Tidalfast never bundles OpenH264 directly; instead it loads Cisco's runtime library in this order:

1. System or Flatpak OpenH264 (`libopenh264.so.8`/`.7`/`.so`, Flatpak's `org.freedesktop.Platform.openh264`, or `TIDALFAST_OPENH264`).
2. Previously cached Cisco OpenH264 2.6.0.
3. One-time download of Cisco's published 2.6.0 build (verified by SHA-256) into the cache.
4. Installed `ffmpeg` or `gst-launch-1.0`.
5. Fallback to the static cover image.
