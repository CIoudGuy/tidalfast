---
title: Making Plugins for Tidalfast
description: Build a TidaLuna plugin with TidaLuna's template and test it in Tidalfast with live reload, logs, and source maps.
nav_order: 4
---

Tidalfast runs unmodified [TidaLuna](https://github.com/Inrixia/TidaLuna) plugins built with TidaLuna's standard template.

## Setup

1. Install [Node.js](https://nodejs.org/) and [pnpm](https://pnpm.io/).
2. Enable **Settings > Plugins (TidaLuna)**.
3. Clone and watch TidaLuna's template:

```sh
git clone https://github.com/Inrixia/luna-template.git luna-plugins
cd luna-plugins
pnpm install
pnpm run watch
```

`pnpm run watch` builds into `dist/` and serves `http://127.0.0.1:3000` (for example `luna.example.mjs`, `.json`, and `.mjs.map`).

## Load and live-reload

In **Settings > Plugins (TidaLuna) > Plugin Store**:

- **Install from URL:** paste `http://127.0.0.1:3000/luna.example` (or a local `dist/` folder or `.mjs` file). Dev installs show `[DEV]` and reload on save.
- **Dev store:** install from the `[DEV]` store entry and toggle **Enable live reloading (for development)** on the plugin card.

Remote plugins require HTTPS; plain HTTP is allowed on `127.0.0.1` only. Reloading runs `unloads` and keeps saved settings without restarting Tidalfast.

## Logs, source maps, and workers

- Open **Logs** on a plugin card (or **Settings > Plugins (TidaLuna) > Settings > Plugin development** for combined output). Sibling `.mjs.map` source maps load automatically for dev installs.
- Web Workers (`new Worker(...)`, blob/module URLs, `MessageChannel`, `OffscreenCanvas`, `ImageBitmap`, WebAssembly, WebCodecs) run on background threads guarded by a CPU-time watchdog.

## Permissions and API

Sensitive operations prompt the user (Allow once, Always allow, Ask again, Deny) and fail with `EACCES` if denied: external programs (`child_process`), local sockets, TIDAL sign-in (`getCredentials`), TIDAL OpenAPI, saving TIDAL audio, exclusive audio switching, global shortcuts, and local audio files.

Tidalfast implements `@luna/core`, `@luna/lib`, `@luna/ui`, and `@luna/lib.native` natively (no browser, no DRM decryption). Detailed tables live in [luna-compat.md](https://github.com/CIoudGuy/tidalfast/blob/main/docs/_reference/luna-compat.md) and [luna-api-surface.md](https://github.com/CIoudGuy/tidalfast/blob/main/docs/_reference/luna-api-surface.md).

## Publish

Enable **Settings > Actions > General > Workflow permissions > Read and write permissions** on your repo so the template Action publishes `store.json` and bundles. Users install via HTTPS:

- Store: `https://github.com/<you>/<repo>/releases/download/latest/store.json`
- Plugin: `https://github.com/<you>/<repo>/releases/download/latest/luna.example`
