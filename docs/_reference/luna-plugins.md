# TidaLuna Plugins: Architecture and Security

Tidalfast runs unmodified TidaLuna plugins and themes through an optional QuickJS + DOM/CSS compatibility runtime (`src/luna/`), off by default (`plugins.luna_enabled`). There are no native plugin ports.

## No per-plugin code

Never patch individual plugins or themes in `src/luna/`, `plugin_dom`, `plugin_slots`, or theme mapping. Fix the generic translation layer (TIDAL DOM anchors, `@luna/*` APIs, Redux, CSS, Web Workers) and cover it with a synthetic regression test. Features a native client cannot support get honest labels in `COMPAT` (`src/luna/mod.rs`).

## Security model

Enforced by the runtime (`src/luna/security_tests.rs`, `harden_tests.rs`, `permits_flow_tests.rs`):

- **No native addons:** QuickJS + `wasmi` (fuel and memory caps); `.node` addons never load. External programs require the `child_process` permission prompt and strip dangerous loader/interpreter env vars (`LD_*`, `DYLD_*`, `NODE_OPTIONS`, `PYTHON*`, `PATH`, etc.).
- **Worker isolation:** Web Workers run on background threads with CPU-time watchdogs (immune to system sleep/load spikes).
- **Caller identity:** Rust resolves the calling plugin from engine stack frames and internal WeakMaps; plugins cannot forge another plugin's identity or import each other's modules.
- **Sandboxed files:** `fs` reaches only the plugin's own data folder (256 MB cap) and user-picked dialog paths (canonicalized to block symlink escapes and Windows NTFS ADS).
- **Protected sign-in and streams:** `getCredentials`, TIDAL OpenAPI calls, saving unencrypted audio, local loopback playback, exclusive audio switching, external pipes, and Windows global hotkeys each require explicit per-plugin approval. Auth hosts are blocked from plugin `fetch`; DRM streams are never decrypted.
- **HTTPS and caps:** Remote installs/updates require HTTPS (plain HTTP on localhost for dev only). Heap, timer, socket (64), store (16 MB), spool (512 MB), overlay (10,000 nodes / 4 MB CSS), and GPU texture size caps keep plugins bounded. Permission prompts always render above plugin overlays.
- **Shared JS realm:** Like TidaLuna, all enabled plugins share one JavaScript realm. Install only plugins you trust.

## Store and lifecycle

**Settings > Plugins (TidaLuna)** provides four tabs: **Plugins**, **Plugin Store**, **Themes** (51 catalogue themes), and **Settings** (including **Settings Transfer**).

- **Reset to defaults:** clears settings, named stores, `localStorage` claims, saved permission grants, and picked paths, then reloads while keeping the plugin and data folder.
- **Uninstall:** deletes code, data folder, settings, stores, and permissions (preserving shared keys still used by another installed plugin).
