# Security

## Reporting a vulnerability

Report security issues privately via GitHub's **Security > Report a vulnerability** form (not in a public issue). Include your Tidalfast version (**Settings > About**), OS, and reproduction steps.

Fixes ship in the latest release on each channel (`stable`, `beta`, `dev`). Older versions are not patched.

## Protections

- **Credentials:** Sign-in runs on TIDAL's pages; your password never touches Tidalfast. OAuth grants, proxy passwords, and scrobbler tokens live only in your OS credential store (Windows Credential Manager, macOS Keychain, Linux Secret Service), never in `settings.json` or logs.
- **Network:** No Tidalfast backend. All traffic uses verified HTTPS, except Cisco's OpenH264 runtime download on Linux/macOS which verifies SHA-256 against Cisco's published builds. See [How It Connects](docs/_reference/how-it-connects.md) and [Privacy](docs/_reference/privacy.md).
- **Streams and parsing:** Unencrypted streams only. Manifest, playlist, and image sizes are bounded before allocation.
- **Updates:** Channel manifests and `checksums.txt` are verified with Tidalfast's bundled Ed25519 public key before downloading; packages are checked against size and SHA-256; downgrades are refused. See [Updates](docs/_reference/updates.md).
- **IPC and links:** Single-instance commands accept only the local user account (user-scoped socket on Unix; loopback with random per-profile token on Windows). External links open `http`/`https` only.
- **Plugins:** TidaLuna plugins are off by default. Sensitive capabilities (external programs, sign-in, official API, saving audio, local files, global hotkeys, sockets) require explicit per-plugin approval (see [Luna compatibility](docs/_reference/luna-compat.md)).

## Out of scope

Malicious software already running under your OS user account (which can access your credential store directly), and vulnerabilities in TIDAL's own services.
