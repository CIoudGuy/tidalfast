---
title: Updates
description: Signed self-updates, channels, and package-managed builds.
nav_order: 21
---

## Self-updates

Windows installers/MSI, portable archives (`.zip`, `.tar.gz`), writable Linux `.AppImage`, and macOS `.app` bundles update in place:

1. Fetches `channels/<channel>/latest.json` and `latest.json.sig` from `files.devalt.cloud` and verifies the Ed25519 signature against the embedded public key (`assets/update-public-key.hex`).
2. Verifies `checksums.txt.sig`, file size, and SHA-256 before staging.
3. Restarts only when you click; failed startups roll back automatically.

Package-managed installs (Flatpak, apt, dnf, pacman, Nix, Homebrew, Cargo) and read-only AppImages notify you and let your package manager update.

## Channels

Configure under **Settings > About > Updates** (or `settings.json`):

| Key | Default | Meaning |
| --- | --- | --- |
| `check_for_updates` | `true` | Daily check (paused offline or on metered networks) |
| `download_updates_automatically` | `false` | Background download when an update is found |
| `update_channel` | `"stable"` | `stable`, `beta`, or `dev` |

`dev` also follows `beta` and `stable` (and `beta` follows `stable`), picking whichever version is newest so testers automatically receive stable releases.

## Anonymous install count

Update checks send `X-Client` (`windows`, `linux`, `macos`) and a random per-install `X-Install-Id` (hashed server-side). Opt out via `"anonymous_install_id": false` in `settings.json` or `TIDALFAST_NO_INSTALL_ID=1`. Never sent to any other host.

Maintainer publishing commands are in `PACKAGING.md` and `scripts/release.py`.
