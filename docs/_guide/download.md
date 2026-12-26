---
title: Download
description: Download Tidalfast for Windows, Linux, macOS, or Nix.
nav_order: 1
---

{% assign v = site.tidalfast_version %}
{% assign base = "https://github.com/CIoudGuy/tidalfast/releases/download/v" | append: v %}

Current release: **v{{ v }}** ([all releases](https://github.com/CIoudGuy/tidalfast/releases)). Requires a TIDAL subscription.

## Windows (10 and 11)

Per-user installers need no admin password. Needs OpenGL 2.0+ (on Snapdragon X PCs without native OpenGL, Tidalfast prompts to install Microsoft's Compatibility Pack). On SmartScreen warning: **More info > Run anyway**.

- **x86_64 (Intel / AMD):** [Installer (.exe)]({{ base }}/tidalfast-v{{ v }}-x86_64-pc-windows-msvc-setup.exe) · [MSI]({{ base }}/tidalfast-v{{ v }}-x86_64-pc-windows-msvc.msi) · [Portable ZIP]({{ base }}/tidalfast-v{{ v }}-x86_64-pc-windows-msvc.zip)
- **ARM64 (Snapdragon X / NVIDIA N1X):** [Installer (.exe)]({{ base }}/tidalfast-v{{ v }}-aarch64-pc-windows-msvc-setup.exe) · [MSI]({{ base }}/tidalfast-v{{ v }}-aarch64-pc-windows-msvc.msi) · [Portable ZIP]({{ base }}/tidalfast-v{{ v }}-aarch64-pc-windows-msvc.zip)

## Linux

Requires glibc 2.39+ (Ubuntu 24.04, Debian 13, Fedora 41+), ALSA/PulseAudio/PipeWire, and Wayland or X11.

- **x86_64:** [AppImage]({{ base }}/tidalfast-v{{ v }}-x86_64.AppImage) · [DEB]({{ base }}/tidalfast-v{{ v }}-x86_64.deb) · [RPM]({{ base }}/tidalfast-v{{ v }}-x86_64.rpm) · [tar.gz]({{ base }}/tidalfast-v{{ v }}-x86_64-unknown-linux-gnu.tar.gz)
- **ARM64 (Asahi / ARM laptops):** [AppImage]({{ base }}/tidalfast-v{{ v }}-aarch64.AppImage) · [DEB]({{ base }}/tidalfast-v{{ v }}-aarch64.deb) · [RPM]({{ base }}/tidalfast-v{{ v }}-aarch64.rpm) · [tar.gz]({{ base }}/tidalfast-v{{ v }}-aarch64-unknown-linux-gnu.tar.gz)

AppImages self-update in place (`chmod +x`; use `--appimage-extract-and-run` without FUSE) and register a launcher entry (disable with `"appimage_integration": false`).

## macOS (Apple Silicon and Intel)

- **Universal (macOS 11+):** [Disk image (.dmg)]({{ base }}/tidalfast-v{{ v }}-macos-universal.dmg)

Ad-hoc signed. If Gatekeeper blocks first launch, open **System Settings > Privacy & Security** and click **Open Anyway**.

## Nix

```sh
nix run github:CIoudGuy/tidalfast
```

Flake input: `github:CIoudGuy/tidalfast`. Dev shell: `nix develop`. Or [build from source]({{ '/getting-started/#build-from-source' | relative_url }}).
