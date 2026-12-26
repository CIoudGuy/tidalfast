# Contributing to Tidalfast

Tidalfast is a native Rust desktop client for TIDAL with no embedded browser, telemetry, or hosted backend.

## Issues and scope

Search existing issues before opening one. Bug reports need `tidalfast.log` (plus `panic.log` after crashes) and clear steps to reproduce. Discuss large feature proposals in an issue first.

Product boundaries:

- **TIDAL subscription required.** Quality depends on plan and sign-in method (device code: Lossless; browser PKCE: Max).
- **Unencrypted streams only.** No Dolby Atmos or DRM decryption.
- **No alternate streaming catalogues.** Audio comes from TIDAL (except user-installed Luna plugins playing the user's own media server files).
- **No embedded browser or telemetry.** TidaLuna plugins run in Tidalfast's QuickJS runtime and DOM bridge; never add per-plugin patches (fix the generic translation layer instead, see `docs/_reference/luna-plugins.md`).
- **Undocumented TIDAL API.** Check [How It Connects](docs/_reference/how-it-connects.md) and [TIDAL API reference](docs/_reference/tidal-api.md) before promising API-dependent features.

## Design principles

1. **Native and fast:** keep startup, idle CPU, memory, and binary size small; keep blocking work off the UI thread.
2. **Focused:** prefer clean workflows over bloated settings.
3. **Cross-platform:** isolate OS-specific code behind `cfg` blocks so Linux, Windows, and macOS all compile cleanly.
4. **Small dependencies:** justify any new crate in `Cargo.toml`.
5. **Safe data handling:** atomic file writes, actionable errors, never log credentials.

## Pull requests

- Keep each PR focused on one change. Explain why, what changed, and how you tested it.
- `main` is linear: outside PRs are squash-merged with contributor credit (no merge commits).
- Include regression tests for behaviour changes and update docs when user-visible behaviour, settings, files, or network hosts change.
- **Dependencies:** crates must come from `crates.io`, `github.com/crmne/`, or this repository's owner. Adding or changing a `git` dependency or `[patch]` needs maintainer approval (`.github/scripts/check-dependency-sources.py`).

### Visual reviews

Keep screenshots, captures, recordings, and HTML comparison pages in the PR description or comments, never in the repository (`.github/scripts/check-review-evidence.py` rejects unused `docs/assets/` files and review-named media/HTML).

For UI changes, include Before and After captures (demo mode where possible) in dark and light themes at normal and narrow window sizes, plus relevant open states.

## Checks

Run these before submitting:

```sh
python3 .github/scripts/check-dependency-sources.py
python3 .github/scripts/check-review-evidence.py
python3 packaging/test-launchers.py
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-targets
cargo test --locked --all-targets --all-features
cargo test --locked --all-features --doc
RUSTDOCFLAGS='-D warnings' cargo doc --locked --all-features --no-deps
(cd docs && bundle exec jekyll build)
```

Additional checks when relevant:

- **Credentials:** `cargo test --locked --lib credentials::tests::native_store_round_trip -- --ignored --exact` (with keyring unlocked).
- **Flatpak state:** `packaging/flatpak/test-state.sh`.
- **Translations:** `.github/scripts/update-translations.sh --check` (needs GNU gettext 1.0+ with Rust support) and `cargo test --locked --test localization`. See [Translating Tidalfast](docs/_reference/translating.md).
- **Lockfile / Nix:** whenever `Cargo.lock` or `flake.nix` changes (even a version bump), update the `flake.nix` vendor hash and verify `nix build .#default`.

By contributing, you agree your work is licensed under the MIT License.
