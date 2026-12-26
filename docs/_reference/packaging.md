---
title: Release Packaging
description: Package formats across Windows, Linux, and macOS, plus Linux/macOS H.264 runtime loading.
nav_order: 20
---

Packaging configs live in `native-packages.yaml` and `packaging/`. See [PACKAGING.md](https://github.com/CIoudGuy/tidalfast/blob/main/PACKAGING.md) for maintainer build commands.

## Formats

- **Windows (`x86_64` and `aarch64`):** per-user Inno Setup installer (`-setup.exe`), WiX Windows Installer (`.msi`), and portable `.zip`. No admin rights needed; uninstall/update closes only the installed copy.
- **Linux (`x86_64` and `aarch64`):** `.AppImage`, `.deb`, `.rpm`, and portable `.tar.gz`, plus Flatpak and Nix flake support.
- **macOS (Universal `arm64` + `x86_64`):** signed/ad-hoc `.dmg` bundle (`Tidalfast.app`).

## H.264 for animated covers and music videos (Linux and macOS)

Windows uses Media Foundation. Linux and macOS never bundle OpenH264; Tidalfast loads Cisco's runtime library in order:

1. System/Flatpak/Homebrew OpenH264 (`libopenh264`, Flatpak's `org.freedesktop.Platform.openh264`, or `TIDALFAST_OPENH264`).
2. Cached Cisco OpenH264 2.6.0.
3. One-time download of Cisco's 2.6.0 build (SHA-256 verified) into the cache.
4. System `ffmpeg` or `gst-launch-1.0`.
5. Fallback to static cover art.
