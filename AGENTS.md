# Tidalfast agent guide

Follow `CONTRIBUTING.md` for product boundaries and checks. Constraints below apply to automated changes.

## Product boundaries

- Small native TIDAL client only: no embedded browser, telemetry, hosted backend, or alternate music catalogues (exception: user-installed Luna plugins may play the user's own local/media-server files).
- Local unencrypted playback via `src/tidal_engine/` only. Never decrypt DRM/Dolby Atmos or log OAuth secrets/tokens.
- Keep tasks scoped; preserve existing user behaviour unless explicitly asked to change it.

## Architecture

- `src/ui/` renders views and emits `Action`s; apply state mutations in `src/app.rs`.
- Keep network, disk, and decode work on `src/backend.rs` or `src/tidal_engine/`, never blocking the UI thread.
- Isolate platform code behind target modules/`cfg` blocks so Linux, Windows, and macOS all compile.
- Keep settings/state backward compatible and atomically written; never log credentials.
- Dependency policy: crates from `crates.io`, `github.com/crmne/`, or this repository's owner only (`.github/scripts/check-dependency-sources.py`).
- Fork pins: `CIoudGuy/egui` (`tidalfast` branch, on `crmne/egui apps-0.36.2`) and `crmne/winit` (`apps-0.30`). Move all egui crates together. Preserve `FontColorTransferFunction::PerColor`, `GlyphRasterization::HorizontalOnly` (`theme::apply_to_style`), and CSS shadow blur values. Pass logical text to `crate::bidi` (never pre-reorder RTL strings).
- Read relevant reference docs before changing subsystems: `docs/_reference/how-it-connects.md` and `tidal-api.md` (API/auth/network), `queue.md` (queue contract), `luna-compat.md` and `luna-plugins.md` (`src/luna/` and `src/plugins/`).
- **No per-plugin code in `src/luna/`:** fix the generic translation layer (DOM, CSS, Luna API, Redux) and add synthetic tests; never branch on plugin/theme names, hashes, URLs, or private classes. Unsupported plugins get honest labels in `COMPAT`.
- **Optimistic UI:** show user actions immediately and ignore stale lagging API responses so UI state never flickers back.

## Communication and interface reviews

- Keep public replies, release notes, and docs short, direct, and plain. Never use em dashes or en dashes.
- Never post two maintainer comments in a row on the same issue/PR (edit the prior one instead).
- UI redesigns (layout, chrome, navigation, spacing, hierarchy changes) need explicit visual review approval with Before/After captures in the PR, never committed to the repo (`.github/scripts/check-review-evidence.py`).

## Branches and disk use

- Keep `main` linear (squash external PRs preserving contributor credit; no merge commits).
- Give each worktree its own target dir (or shared `mbx` store via `mise.toml`). Never put build output in `/tmp`. Remove temporary QA folders when done.

## Definition of done

- Add focused regression tests (use `--features demo` for deterministic UI tests).
- Update `README.md` and `docs/` when user-visible behaviour, settings, files, or network hosts change.
- Run checks from `CONTRIBUTING.md`; report platform coverage honestly.

## Releases

Do these in order:

1. Bump `Cargo.toml`, add the `<release>` entry to `packaging/flatpak/rocks.tidalfast.Tidalfast.metainfo.xml`, write `packaging/release-notes/vVERSION.md`, update `Cargo.lock`, and refresh `flake.nix` vendor hash (even version-only lockfile changes alter it). Wait for all required CI jobs (including Nix) before tagging.
2. Push the `v*` tag (or publish verified release assets and `checksums.txt`). Verify written notes and download links.
3. Prereleases stop here.
4. For stable releases, only after GitHub release assets exist, bump `docs/_config.yml` (`tidalfast_version`) and `docs/_data/versions.yml` (keep only the latest stable entry pointing to `/download/`).
5. Publish update manifests and configured downstream packages (AUR, etc.); see `PACKAGING.md`.

Release notes style: ultra-short and plain (zero bloat, no `Thanks` section), short summary line, `Performance`/`New`/`Fixed`/`Changed` bullets with inline PR numbers like `(#14)`, ending with the full changelog compare link.
