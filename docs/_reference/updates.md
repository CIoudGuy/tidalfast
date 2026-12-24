---
title: Updates
description: How signed self-updates work, release channels, and package-managed builds.
nav_order: 21
---

## How self-updates work

Official Windows installers, portable Windows `.zip`, portable Linux `.tar.gz`, and writable Linux `.AppImage` builds update themselves inside Tidalfast:

1. Tidalfast fetches the selected channel's `latest.json` and `latest.json.sig` from `files.devalt.cloud` and verifies the Ed25519 signature against the public key compiled into the app (`assets/update-public-key.hex`).
2. Every downloaded package is verified against both `checksums.txt.sig` and its SHA-256 hash before staging.
3. Restarting always waits for your click, and a failed startup rolls back to the previous installation automatically.

Package-managed installs (Flatpak, apt, dnf, pacman, Nix, Homebrew, Cargo) and read-only AppImages announce new versions and let your package manager handle installation.

## Channels and settings

Change channels under **Settings > About > Updates** (or in `settings.json`):

| Key | Default | Meaning |
| --- | --- | --- |
| `check_for_updates` | `true` | Check about once a day (paused when offline or metered) |
| `download_updates_automatically` | `false` | Download found releases in the background |
| `update_channel` | `"stable"` | `stable`, `beta`, or `dev` |

`dev` also reads `beta` and `stable` feeds (and `beta` reads `stable`), taking whichever version is newest so testers automatically pick up final releases.

## Anonymous install count

Update checks to `files.devalt.cloud` send `X-Client` (`windows`, `linux`, `macos`) and a random per-install `X-Install-Id` (stored as `install-id`, hashed server-side to count active installs). Opt out by setting `"anonymous_install_id": false` in `settings.json` or `TIDALFAST_NO_INSTALL_ID=1`. These headers are never sent to any other host.

## Publishing (maintainers)

See `PACKAGING.md` and `scripts/release.py` in the repository for signing, packaging, and manifest upload commands.
