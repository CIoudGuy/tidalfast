---
title: Download
description: Download Tidalfast for Windows, Linux, or Nix.
nav_order: 1
---

{% assign v = site.tidalfast_version %}
{% assign base = "https://github.com/CIoudGuy/tidalfast/releases/download/v" | append: v %}

Current release: **v{{ v }}** ([all releases](https://github.com/CIoudGuy/tidalfast/releases)). Builds target 64-bit x86_64 PCs.

## Windows

- **[Windows installer]({{ base }}/tidalfast-v{{ v }}-x86_64-pc-windows-msvc-setup.exe)** (adds Start menu shortcut, no admin password needed)
- **[Windows portable ZIP]({{ base }}/tidalfast-v{{ v }}-x86_64-pc-windows-msvc.zip)** (extract and run `tidalfast.exe`)

If SmartScreen warns on first launch, choose **More info**, then **Run anyway**. Requires OpenGL 2.0 or newer. Windows releases are code-signed via [SignPath.io](https://about.signpath.io) ([policy](https://github.com/CIoudGuy/tidalfast#code-signing-policy)).

## Linux

Requires glibc 2.39+ (Ubuntu 24.04, Debian 13, Fedora 40 or newer), ALSA, PulseAudio or PipeWire, and Wayland or X11.

- **[AppImage]({{ base }}/tidalfast-v{{ v }}-x86_64.AppImage)**: self-updating single file (`chmod +x` and run; use `--appimage-extract-and-run` without FUSE). Adds itself to your launcher on first run (disable with `"appimage_integration": false` in `settings.json`).
- **[DEB package]({{ base }}/tidalfast-v{{ v }}-x86_64.deb)** (Debian, Ubuntu, Mint)
- **[RPM package]({{ base }}/tidalfast-v{{ v }}-x86_64.rpm)** (Fedora, openSUSE, RHEL)
- **[Portable tar.gz]({{ base }}/tidalfast-v{{ v }}-x86_64-unknown-linux-gnu.tar.gz)** (unpack and run `tidalfast`; desktop file and icons are in `packaging/`)

## Nix

Run directly without installing:

```sh
nix run github:CIoudGuy/tidalfast
```

Or add the flake to your NixOS config:

```nix
inputs.tidalfast.url = "github:CIoudGuy/tidalfast";
# environment.systemPackages = [ inputs.tidalfast.packages.${pkgs.stdenv.hostPlatform.system}.default ];
```

For development, `nix develop` provides the pinned Rust toolchain and system libraries. Or see [Build from source]({{ '/getting-started/#build-from-source' | relative_url }}).
