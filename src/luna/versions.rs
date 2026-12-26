//! Every version the Luna runtime follows or reports to plugins, in one place.
//!
//! Upgrading to a new TidaLuna: run `python scripts/luna-api-diff.py` (it
//! compares upstream's exports with `src/luna/api-surface.json`), close the
//! gaps it lists in the shim, then raise [`LUNA_API`] here. The JS shim reads
//! these values from `__lunaVersions` (set before `prelude.js` runs); nothing
//! else in `src/luna/js/` spells a version out.

use serde_json::json;

/// The TidaLuna release whose plugin API the shim follows (upstream's
/// `package.json` version). Shown on the Settings tab and given to plugins as
/// `@luna/lib.native`'s `pkg.version`.
pub const LUNA_API: &str = "1.25.0-beta";

/// What `process.versions` reports: the Node and Electron versions TIDAL
/// 2.49.0 runs on (Electron 43.8.13, Chromium 150.0.7871.250, V8 15.0.245.31,
/// Node 24.22.3, libuv 1.52.1, ABI 148). Plugins check these for feature
/// support.
pub const NODE: &str = "24.22.3";
pub const V8: &str = "15.0.245.31";
pub const UV: &str = "1.52.1";
pub const NODE_MODULES: &str = "148";
pub const ELECTRON: &str = "43.8.13";
pub const CHROME: &str = "150.0.7871.250";
pub const WEBKIT: &str = "537.36";

/// `electron.app.getVersion()` and the app version carried in the default user
/// agent (`TIDAL/2.49.0` compatibility target).
pub const TIDAL_APP: &str = "2.49.0";

/// The object the shim reads as `globalThis.__lunaVersions`.
pub(crate) fn js_object() -> String {
    json!({
        "luna": LUNA_API,
        "node": NODE,
        "v8": V8,
        "uv": UV,
        "modules": NODE_MODULES,
        "electron": ELECTRON,
        "chrome": CHROME,
        "webkit": WEBKIT,
        "tidal": TIDAL_APP,
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_object_reports_tidal_249_runtime_versions() {
        let v: serde_json::Value = serde_json::from_str(&js_object()).unwrap();
        assert_eq!(v["tidal"], "2.49.0");
        assert_eq!(v["electron"], "43.8.13");
        assert_eq!(v["chrome"], "150.0.7871.250");
        assert_eq!(v["v8"], "15.0.245.31");
        assert_eq!(v["webkit"], "537.36");
        assert_eq!(v["node"], "24.22.3");
        assert_eq!(v["uv"], "1.52.1");
        assert_eq!(v["modules"], "148");
        assert_eq!(v["luna"], LUNA_API);
    }
}
