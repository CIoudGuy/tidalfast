---
title: Nix Binary Cache
description: Status and setup for a public Nix binary cache.
nav_order: 22
---

No public Nix binary cache is active yet; `nix run` and `nix build` build from source. The GitHub Actions Nix cache speeds up CI only.

## Enabling Cachix (maintainers)

1. Create a public cache on [Cachix](https://app.cachix.org/) and generate a write token.
2. Add the token as GitHub secret `CACHIX_AUTH_TOKEN` and the cache name as repo variable `CACHIX_CACHE`.
3. Push to `main`: CI runs `nix build .#default` on `x86_64-linux` and pushes the closure to Cachix (PRs read only and never receive the upload token).
4. Verify substitution on a clean Nix host, then update this page and `/download/` with the cache URL and public key.
