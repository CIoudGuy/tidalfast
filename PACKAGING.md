# Packaging

[`native-packages.yaml`](native-packages.yaml) pins the packaging CLI (`native-packages 0.9.0`) and nFPM (`2.47.0`), and defines Linux `amd64`/`arm64` packages (DEB, RPM, AppImage), Windows `amd64`/`arm64` MSI packages, and AUR recipes. Native assets live under `packaging/`.

## Desktop integration and icons

- Linux packages install `/usr/bin/tidalfast`, `tidalfast.desktop`, `scalable/apps/tidalfast.svg`, and PNG icons (`16` to `512` px) generated from `packaging/icons/tidalfast.svg`.
- Flatpak installs under `rocks.tidalfast.Tidalfast` with matching window class and icon ID.
- All packages register `tidal:` and `tidaluna:` URL schemes (per-user on Windows, no admin rights).
- `python3 packaging/test-launchers.py` verifies AUR, Flatpak, and nFPM launcher installs (requires Ruby).

## Local native package builds

```sh
gem install native-packages --version 0.9.0
native-packages validate
native-packages doctor --target linux-amd64 --target linux-arm64
native-packages build --release v1.5.3 --target linux-amd64 --target linux-arm64
```

Local builds also need nFPM 2.47.0, `bsdtar`, `readelf`, and `mksquashfs`. For local tarballs, place archives in `dist/` and run `native-packages build --version <ver> --target linux-amd64 --target linux-arm64`.

Linux release runners target Ubuntu 24.04 (glibc 2.39+), Debian 13+, and Fedora 41+. Runtime `dlopen` GUI dependencies are declared explicitly in `native-packages.yaml` (using `libasound2t64` on Debian/Ubuntu).

Container install verification (needs Docker and a C compiler):

```sh
bash packaging/test-install.sh ubuntu:24.04 dist/packages/<ver>
bash packaging/test-install.sh fedora:latest dist/packages/<ver>
```

Verify AUR source packaging with `bash packaging/test-arch-source.sh <source-tarball> <ver>`.

## Release notes and tagging

Before tagging, commit `packaging/release-notes/v<version>.md` and update `packaging/flatpak/rocks.tidalfast.Tidalfast.metainfo.xml`. CI enforces non-empty notes for the `Cargo.toml` version (`packaging/test-release-names.py` and `scripts/test_release.py`).

`packaging/release-names.py DIST TAG` writes `checksums.txt` covering all `tidalfast-<TAG>-*` files (tested by `python3 packaging/test-release-names.py`).

The manual **Flatpak from release** workflow rebuilds a Flatpak bundle from an existing tag without recompiling binaries.

## Update host releases (multi-arch signed manifest)

One signed `latest.json(.sig)` and `checksums.txt(.sig)` can list Windows (`x86_64`, `aarch64`), Linux (`x86_64`, `aarch64`), and macOS (`macos-universal`) artifacts together.

Local x86_64 Linux + Windows release flow (WSL one-time setup: `GEM_HOME=~/.tidalfast-release/gems gem install native-packages --version 0.9.0` and nFPM 2.47.0 at `~/.tidalfast-release/bin/nfpm`):

```sh
# 1. Build Linux x86_64 packages in WSL
wsl -d Ubuntu -- bash scripts/release-linux.sh --update-key-file <path-to-update-key> --clean

# 2. Build Windows x86_64 + assemble signed manifest (Visual Studio prompt)
python -I scripts/release.py --channel stable --notes packaging/release-notes/v<ver>.md \
  --installer --linux-dir dist/linux/<ver>
```

To assemble a multi-arch release from downloaded CI artifacts (Windows x64/ARM64, Linux x64/ARM64, macOS Universal), pass `--artifacts-dir <dir>` or `--extra PLATFORM=PATH` to `scripts/release.py`.

## Windows Installer (Inno Setup and MSI)

Windows releases build both Inno Setup (`packaging/windows/tidalfast.iss`) and WiX 5 MSI (`packaging/windows/tidalfast.wxs` via `packaging/windows/build-msi.py`) for `x86_64` and `aarch64`.

- Per-user install to `%LOCALAPPDATA%\Programs\Tidalfast` (no admin rights), stable `UpgradeCode` `{8B81C849-3D1F-48FC-89E2-654D67058F8A}`, `tidalfast-installer.txt` marker, and `REINSTALLMODE=amus`.
- Closes a running installed copy during updates without touching portable copies elsewhere.
- Takes over prior Inno Setup installs cleanly in one transaction.

Local MSI build (WiX 5.0.2 + MSVC developer shell):

```powershell
python packaging\windows\build-msi.py <payload-dir> dist\tidalfast.msi <ver> amd64
```

Run `python packaging\windows\test-msi.py [ISCC.exe]` to test install, upgrade, takeover, and uninstall on throwaway copies.

## macOS

`packaging/macos/bundle.sh` packages `Tidalfast.app` (ad-hoc signed by default, or Developer ID via `CODESIGN_IDENTITY`). Universal releases lipo `aarch64-apple-darwin` and `x86_64-apple-darwin` into `tidalfast-v<ver>-macos-universal.dmg`. Nix also builds `Tidalfast.app` on Darwin.
