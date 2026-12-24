---
title: Making Plugins for Tidalfast
description: Build a TidaLuna plugin with TidaLuna's template and test it in Tidalfast with live reload, logs, and source maps.
nav_order: 4
---

Tidalfast runs standard [TidaLuna](https://github.com/Inrixia/TidaLuna) plugins. There is no separate Tidalfast plugin format: build with TidaLuna's template and the same plugin runs in both TIDAL with TidaLuna and Tidalfast.

## Setup

1. Install [Node.js](https://nodejs.org/) and [pnpm](https://pnpm.io/).
2. Turn on **Enable TidaLuna plugins** in **Settings > Plugins (TidaLuna)**.
3. Clone and start TidaLuna's plugin template:

```sh
git clone https://github.com/Inrixia/luna-template.git luna-plugins
cd luna-plugins
pnpm install
pnpm run watch
```

`pnpm run watch` builds `plugins/` into `dist/` on every save and serves `dist/` at `http://127.0.0.1:3000`. Package `@luna/example` builds as `luna.example.mjs`, `luna.example.json`, and `luna.example.mjs.map`.

## Load and live-reload

In **Settings > Plugins (TidaLuna) > Plugin Store**, use either method:

- **Install from URL:** paste `http://127.0.0.1:3000/luna.example` (or a local `dist/` folder or `.mjs` file path). Dev installs show `[DEV]` and reload automatically on save.
- **Dev store:** while `pnpm run watch` runs, install from the `[DEV]` store entry and turn on **Enable live reloading (for development)** on the plugin card.

Only `http://127.0.0.1` and local paths can be dev installs; remote plugins require HTTPS. Saving a file unloads the old build (running `unloads`), starts the new build, and preserves saved plugin settings without restarting Tidalfast.

## Logs and source maps

- Open **Logs** on a plugin card for that plugin's output (`console.*` and `Tracer`), or open **Settings > Plugins (TidaLuna) > Settings** under **Plugin development** for combined logs.
- Sibling `.mjs.map` source maps are loaded automatically for dev plugins so stack traces point back to your TypeScript source lines.

## Workers and runtime limits

Plugins can spawn dedicated Web Workers (`new Worker(...)`, including module and blob URLs) with structured cloning, `MessageChannel`, `OffscreenCanvas`, `ImageBitmap`, WebAssembly, and WebCodecs support. Heavy analysis or rendering runs off the UI and main plugin threads.

A CPU-time watchdog stops runaway infinite loops without falsely killing plugins during system sleep or heavy machine load.

## Permissions

Sensitive operations prompt the user (Allow once, Always allow, Ask again, or Deny) and fail with `EACCES` if denied:

- External programs (`child_process`) and local pipes/sockets (`net.createConnection`)
- TIDAL sign-in (`getCredentials`) and TIDAL official API (`openapi.tidal.com`)
- Saving TIDAL audio (`MediaItem.download`, `fetchMediaItemStream`)
- Exclusive audio output switching and global shortcuts (`globalShortcut`)
- Playing local audio files from disk

## Supported API

Tidalfast implements `@luna/core`, `@luna/lib`, `@luna/ui`, and `@luna/lib.native` natively without an embedded browser or Electron main process. DRM-protected streams are never exposed. Missing exports, unsupported IPC channels, and web-only Redux actions log clear diagnostics in the plugin log instead of failing silently.

See [luna-compat.md](https://github.com/CIoudGuy/tidalfast/blob/main/docs/_reference/luna-compat.md) and [luna-api-surface.md](https://github.com/CIoudGuy/tidalfast/blob/main/docs/_reference/luna-api-surface.md) in the repository for detailed API tables.

## Publish

Enable **Settings > Actions > General > Workflow permissions > Read and write permissions** on your repository so the template's GitHub Action publishes `store.json` and plugin bundles. Users can then install via HTTPS from **Plugin Store > Install from URL**:

- Store: `https://github.com/<you>/<repo>/releases/download/latest/store.json`
- Single plugin: `https://github.com/<you>/<repo>/releases/download/latest/luna.example`
