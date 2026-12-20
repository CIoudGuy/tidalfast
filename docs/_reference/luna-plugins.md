# TidaLuna plugins: architecture and security

> Project decision: Tidalfast has NO native plugin ports. Every plugin and
> theme runs through the optional Luna compatibility runtime (`src/luna/`),
> which is off by default (`plugins.luna_enabled`).

## No per-plugin code

Project rule: do not patch individual plugins; fix the translation layer so
that when a plugin or theme author publishes an update it keeps working. The
same applies to all themes.

- Every plugin and theme runs through the generic translation layer: TIDAL's
  DOM, classes and anchors (`dom_anchors`), the `luna.lib`, Redux and native
  APIs, and Chromium-compatible CSS, Web Workers, and events. Code in
  `src/luna/` (Rust and `js/`), the DOM bridge (`plugin_dom`, `plugin_slots`),
  and theme mapping never checks a plugin's or theme's name, file name,
  package, hash, or URL, or a class, id, or variable only that plugin or theme
  defines.
- A plugin that misbehaves indicates a gap in the generic translation layer:
  implement the API pattern, selector, or CSS feature it relies on for every
  plugin and cover it with a synthetic regression test.
- When the layer cannot reach a feature (such as TIDAL web-only internals or
  browser-only features), the plugin carries an honest "Not supported" or
  "Partly supported" label (`COMPAT` in `src/luna/mod.rs`) instead of a hack.
- Web features the app cannot provide stay absent so feature detection answers
  honestly; members of present features that cannot support a specific mode
  fail as Chromium does (`NotSupportedError`); TIDAL's internal web modules
  return `undefined` with TidaLuna's warning.

## Security model

Plugins and themes are third-party code. What the runtime guarantees (detailed
with regression tests under "Security model and limits" in `luna-compat.md`
and `src/luna/security_tests.rs`):

- **No native addons.** Plugins run in QuickJS and WebAssembly in wasmi (fuel
  and memory caps); `.node` native addons never load. External programs start
  only behind the `child_process` permission prompt for the requesting plugin.
- **Worker isolation.** Background Web Workers run on dedicated threads with
  CPU-time watchdogs rather than wall-clock timeouts, keeping heavy media or
  analysis work off the UI thread without falsely disabling plugins during
  system load or sleep.
- **Identity.** The plugin an operation acts for is read from the engine's own
  frames and internal shim records where plugin code cannot forge ownership of
  a socket, server, or process.
- **Files.** `fs` reaches only the plugin's own data folder (256 MB cap) and
  files or folders explicitly chosen by the user in a file dialog (cleared on
  uninstall or reset): no `..` traversal, arbitrary absolute paths, symlinks
  or junctions out, network/device paths, or Windows alternate data streams.
  Another plugin's folder, settings, and permissions are unreachable.
- **Sign-in.** The TIDAL token is handed over only after explicit per-plugin
  approval; TIDAL's auth hosts are blocked for plugin requests, and tokens
  never reach logs or plugin storage. TIDAL's official API
  (`openapi.tidal.com`) is gated under its own permission so Tidalfast makes
  those calls without exposing the token.
- **Streams and local playback.** A plugin reads track/video format metadata,
  never stream URLs or manifests, unless explicitly allowed to save TIDAL
  audio. Protected (DRM) streams are never decrypted. Playing local files from
  disk requires opt-in Local Playback approval.
- **Network.** Plugins may reach the network, local network, and localhost as
  in TidaLuna (for example, reaching a local media server), with every
  redirect checked against the same policy. Plugins, stores, and themes
  install and update over HTTPS only (plain HTTP allowed only on localhost for
  local development).
- **Resources.** Heap, CPU-time watchdog, timer clamps, request pools, socket,
  store, download, spool, overlay, and canvas caps keep plugins bounded;
  oversized images or canvases are scaled down before reaching the GPU.
- **Prompts.** Permission and program dialogs always render above every plugin
  overlay so no plugin can cover or spoof their buttons, and prompts include
  an "Ask again" option alongside Allow once, Always allow, and Deny.
- **Shared JS realm.** All plugins share one JavaScript realm, as in TidaLuna,
  and themes restyle the whole window. Install only plugins and themes you
  trust.

## Managing a plugin and stores

**Settings > Plugins (TidaLuna)** draws TidaLuna's settings natively with four
tabs: **Plugins**, **Plugin Store**, **Themes** (catalogue of 51 themes), and
**Settings**. You can add any `store.json` URL via **Install from URL** or
import an existing TidaLuna settings export under **Settings Transfer**.

Each installed plugin card provides enable/disable, Reload, Uninstall,
**Permissions** (showing what it accessed and letting you revoke Always allow
grants), **Logs**, and **Reset to defaults**.

- **Reset to defaults** clears the plugin's settings, named stores,
  `localStorage` items, saved permission grants, and dialog file picks, then
  reloads it fresh while keeping the plugin installed and preserving its
  downloaded data folder.
- **Uninstall** deletes everything the plugin left behind (code, data folder,
  settings, and permissions), preserving any shared keys still referenced by
  another installed plugin.

The Plugin Store displays "Not supported" or "Partly supported" badges from
the audited compatibility table in `luna-compat.md` (`COMPAT` in
`src/luna/mod.rs`).
