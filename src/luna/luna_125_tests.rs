//! TidaLuna 1.25.0-beta compatibility tests covering all newly added APIs
//! across `@luna/core`, `@luna/lib`, `@luna/ui`, `@luna/lib.native`, XML
//! `DOMParser`, and native `ImageOverrides` overlay delivery.

use serde_json::json;

use super::compat_tests::run;
use super::dom::{DomEvent, DomTarget};
use super::dom_tests::{finish, overlay_until, results_until, start};

#[test]
fn luna_125_core_ui_and_native_caches() {
    let (r, ..) = run(
        "Luna125CoreUi",
        r##"
const ui = luna.core.modules["@luna/ui"];
const nativeMod = luna.core.modules["@luna/lib.native"];
const { LunaPlugin, cspReports, cspReportsDropped, requestCache } = core;

// LunaPlugin statics & instance members
R.normStore = LunaPlugin.normalizeStoreUrl("https://example.com/a/store.json");
R.storeUrl = [
	LunaPlugin.storePluginUrl("https://example.com/a", "Song Downloader"),
	LunaPlugin.storePluginUrl("http://127.0.0.1:3000", "My Plugin"),
].join("|");
const me = LunaPlugin.getByName("Luna125CoreUi");
R.fromStack = LunaPlugin.fromStack(new Error("boom").stack) === me;
R.hasPending = me.pendingUpdate._ === undefined;
me.setLoadError("late-err");
R.loadErr = me.loadError._;
me.setLoadError(undefined);
R.reloadType = typeof LunaPlugin.reloadAll;
R.acceptType = typeof me.acceptUpdate;

// cspReports & cspReportsDropped
const beforeCsp = cspReports.size;
const ev = new Event("securitypolicyviolation");
Object.assign(ev, { disposition: "report", effectiveDirective: "connect-src", blockedURI: "https://blocked.example/path?q=1", sourceFile: "https://luna/app.mjs" });
document.dispatchEvent(ev);
document.dispatchEvent(ev);
const rec = cspReports.get("connect-src https://blocked.example https://luna");
R.csp = [cspReports.size - beforeCsp, rec?.count, cspReportsDropped.count].join("|");

// requestCache: get, extraUrls, stats, clear
let calls = 0;
const ruleUnloads = new Set();
requestCache.register(ruleUnloads, {
	pattern: /^https:\/\/cache\.example\/v1\/items\//,
	extraUrls: (url, val) => (val?.alias ? [val.alias] : []),
	maxAgeMs: 60000,
});
const a = await requestCache.get("https://cache.example/v1/items/1?b=2&a=1", async () => ({ n: ++calls, alias: "https://cache.example/v1/items/alias?a=1&b=2" }));
const b = await requestCache.get("https://cache.example/v1/items/1?a=1&b=2", async () => ({ n: ++calls }));
const c = await requestCache.get("https://cache.example/v1/items/alias?b=2&a=1", async () => ({ n: ++calls }));
const statsBefore = requestCache.stats().entries;
requestCache.clear();
const statsAfter = requestCache.stats().entries;
await core.unloadSet(ruleUnloads);
R.rc = [calls, a.n, b.n, c.n, statsBefore >= 2, statsAfter].join("|");

// @luna/ui: MuiTheme, LunaMuiThemeProvider, SettingsTabs, settingsPage, createLunaStack, updateLinks, UpdateDetails
const uiUnloads = new Set();
const seenThemes = [];
const offTheme = ui.MuiTheme.onChange((t) => seenThemes.push(t.palette.secondary.main));
ui.MuiTheme.override(uiUnloads, { palette: { secondary: { main: "#ff00aa" } } });
const overriddenMain = ui.MuiTheme.current.palette.secondary.main;
const tabChanges = [];
ui.SettingsTabs.onChange(uiUnloads, (id) => tabChanges.push(id));
ui.SettingsTabs.register(uiUnloads, { id: "CustomTab", label: "Custom", order: 150, content: null });
ui.SettingsTabs.override(uiUnloads, "Supporters", { hidden: true });
const tabIds = ui.SettingsTabs.list().filter((t) => !t.hidden).map((t) => t.id).join(",");
ui.SettingsTabs.open("CustomTab");
const currentTab = ui.SettingsTabs.current;
const stackComp = ui.createLunaStack("LunaSettings", "h7");
const git = lib.GitUrl.from("https://github.com/Inrixia/TidaLuna");
const links = ui.updateLinks({ version: "1.0.0", commit: "aaaaaaa" }, { version: "1.1.0", commit: "bbbbbbb" }, git, "dev");
const renderedDetails = ui.UpdateDetails({ from: { version: "1.0.0", sha256: "0123456789abcdef" }, to: { version: "1.1.0", sha256: "fedcba9876543210" }, git, releaseTag: "dev", trustUrl: "https://github.com/Inrixia/TidaLuna" });
await core.unloadSet(uiUnloads);
offTheme();
const revertedMain = ui.MuiTheme.current.palette.secondary.main;
R.ui = [
	overriddenMain,
	seenThemes.join(">"),
	revertedMain,
	tabIds,
	currentTab,
	tabChanges.includes("CustomTab"),
	ui.settingsPage?.name,
	stackComp.displayName,
	typeof ui.LunaMuiThemeProvider,
	links.compare,
	links.release?.tag,
	typeof renderedDetails,
].join("|");

// @luna/lib.native & AudioCache / OfflineCache
await lib.AudioCache.setLimit(4096);
const aStats = await lib.AudioCache.stats();
await lib.OfflineCache.setLimit(2048);
const oStats = await lib.OfflineCache.stats();
const aStatus = await nativeMod.audioCacheStatus("https://sp-ad-cf.audio.tidal.com/x");
R.caches = [aStats.userLimit, oStats.userLimit, aStatus.complete, typeof nativeMod.audioCacheUrl, typeof nativeMod.offlineCacheOpenFolder].join("|");
R.pkgVer = (await nativeMod.pkg()).version;
R.done = true;
"##,
    );
    assert_eq!(r["normStore"], "https://example.com/a", "{r}");
    assert_eq!(
        r["storeUrl"], "https://example.com/a/Song.Downloader|http://127.0.0.1:3000/My Plugin",
        "{r}"
    );
    assert_eq!(r["fromStack"], true, "{r}");
    assert_eq!(r["hasPending"], true, "{r}");
    assert_eq!(r["loadErr"], "late-err", "{r}");
    assert_eq!(r["reloadType"], "function", "{r}");
    assert_eq!(r["acceptType"], "function", "{r}");
    assert_eq!(r["csp"], "1|2|0", "{r}");
    assert_eq!(r["rc"], "1|1|1|1|true|0", "{r}");
    assert_eq!(
        r["ui"],
        "#ff00aa|#31d8ff>#ff00aa>#31d8ff|#31d8ff|Plugins,CustomTab,Plugin Store,Themes,Settings|CustomTab|true|LunaSettings|LunaSettings|function|https://github.com/Inrixia/TidaLuna/compare/aaaaaaa...bbbbbbb|dev|object",
        "{r}"
    );
    assert_eq!(r["caches"], "4096|2048|false|function|function", "{r}");
    assert_eq!(r["pkgVer"], "1.25.0-beta", "{r}");
}

#[test]
fn luna_125_giturl_dash_parser_router_quotes_and_playlist_helpers() {
    let (r, ..) = run(
        "Luna125Lib",
        r##"
// ContentBase.normalizeQuotes & shortHash & listenerError
R.quotes = lib.ContentBase.normalizeQuotes("‘hello’ “world”");
R.short = `${lib.shortHash("0123456789abcdef1234")}|${lib.shortHash(undefined)}`;
const me = core.LunaPlugin.getByName("Luna125Lib");
let fellBack = false;
lib.listenerError("onTick", () => (fellBack = true))(new Error("oops-listener"));
R.listenerErr = `${me.loadError._}|${fellBack}`;
me.setLoadError(undefined);

// GitUrl across GitHub, GitLab, Gitea/Codeberg, GitCafe
const gh = lib.GitUrl.from("https://raw.githubusercontent.com/Inrixia/TidaLuna/master/package.json");
const gl = lib.GitUrl.from("https://gitlab.com/group/sub/repo/-/releases/v1.2/downloads/app.zip");
const gt = lib.GitUrl.from("https://codeberg.org/owner/repo/src/branch/main/src/a.ts");
const gc = lib.GitUrl.from("https://git.cafe/owner/repo");
const sh = lib.GitUrl.fromRepository("github:CIoudGuy/tidalfast");
R.git = [
	gh.forge,
	gh.browseUrl,
	gh.rawUrl,
	gl.forge,
	gl.owner,
	gl.tag,
	gl.asset,
	gt.forge,
	gt.rawUrl,
	gc.compareUrl("a", "b") === undefined,
	sh.repoUrl,
].join("|");

// parseDashManifest + strict XML parsererror detection
const mpd = `<?xml version="1.0" encoding="UTF-8"?>
<MPD mediaPresentationDuration="PT1M30S">
  <Period>
    <AdaptationSet contentType="audio">
      <Representation id="flac1" codecs="flac" bandwidth="1000000">
        <SegmentTemplate initialization="init-$RepresentationID$.mp4" media="seg-$Number%03d$.m4s" startNumber="1" duration="30" timescale="1" />
      </Representation>
    </AdaptationSet>
  </Period>
</MPD>`;
const parsed = lib.parseDashManifest(mpd, "https://sp-ad-cf.audio.tidal.com/manifest.mpd");
let badXmlErr = "";
try {
	lib.parseDashManifest("<MPD><Period></MPD>", "https://sp-ad-cf.audio.tidal.com/");
} catch (e) {
	badXmlErr = e.message;
}
R.dash = [
	parsed.duration,
	parsed.tracks.audios[0].codec,
	parsed.tracks.audios[0].segments.length,
	parsed.tracks.audios[0].segments[0].init,
	parsed.tracks.audios[0].segments[1].url,
	badXmlErr,
].join("|");

// getRouter & matchRoutes
const router = lib.getRouter();
const matched = lib.matchRoutes(router, "/playlist/abc-123");
R.router = [typeof router.navigate, matched?.path, matched?.params?.id].join("|");

// Playlist helpers (isOwn, canEdit, imageIds, currentUUID, maxPlaylistItemsPerRequest)
const pl = new lib.Playlist("pl-1", { title: "Mine", creator: { id: 0 }, squareImage: "11111111-2222-3333-4444-555555555555", image: "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee" });
R.pl = [
	pl.imageIds.join(","),
	pl.coverUrl(),
	lib.TidalApi.maxPlaylistItemsPerRequest,
	typeof lib.TidalApi.openApi.GET,
	typeof lib.TidalApi.createPlaylist,
	typeof lib.TidalApi.addPlaylistItems,
	typeof lib.TidalApi.removePlaylistItems,
	typeof lib.TidalApi.playlistItemIds,
	typeof lib.TidalApi.videoPlaybackInfo,
	typeof lib.getVideoPlaybackInfo,
	typeof lib.Playlist.create,
	typeof lib.Playlist.selection,
	typeof lib.MediaItems.fromSelection,
	typeof lib.trackTableProps,
	typeof lib.trackTableRows,
	typeof lib.brainzJson,
].join("|");
R.done = true;
"##,
    );
    assert_eq!(r["quotes"], "'hello' \"world\"", "{r}");
    assert_eq!(r["short"], "0123456789ab|?", "{r}");
    assert_eq!(r["listenerErr"], "onTick: oops-listener|false", "{r}");
    assert_eq!(
        r["git"],
        "github|https://github.com/Inrixia/TidaLuna/blob/master/package.json|https://raw.githubusercontent.com/Inrixia/TidaLuna/master/package.json|gitlab|group/sub|v1.2|app.zip|gitea|https://codeberg.org/owner/repo/raw/branch/main/src/a.ts|true|https://github.com/CIoudGuy/tidalfast",
        "{r}"
    );
    assert_eq!(
        r["dash"],
        "90|FLAC|4|true|https://sp-ad-cf.audio.tidal.com/seg-001.m4s|Invalid DASH manifest",
        "{r}"
    );
    assert_eq!(r["router"], "function|/playlist/:id|abc-123", "{r}");
    assert_eq!(
        r["pl"],
        "11111111-2222-3333-4444-555555555555,aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee|https://resources.tidal.com/images/11111111/2222/3333/4444/555555555555/1280x1280.jpg|50|function|function|function|function|function|function|function|function|function|function|function|function|function",
        "{r}"
    );
}

#[test]
fn image_overrides_rewrites_dom_mediasession_and_native_overlay() {
    let (luna, _host, dir) = start(
        r##"
const uuid = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
const tidalUrl = "https://resources.tidal.com/images/aaaaaaaa/bbbb/cccc/dddd/eeeeeeeeeeee/640x640.jpg";
const customUrl = "https://cdn.example/custom-cover.png";

const img = document.createElement("img");
img.setAttribute("src", tidalUrl);
document.body.append(img);

navigator.mediaSession.metadata = new MediaMetadata({
	title: "Track",
	artwork: [{ src: tidalUrl, sizes: "640x640" }],
});

const localUnloads = new Set();
const remove = lib.ImageOverrides.add(localUnloads, uuid, customUrl);
R.imgAfter = img.getAttribute("src");
R.msAfter = navigator.mediaSession.metadata.artwork[0].src;
R.stage1 = true;

globalThis.__restoreOverride = () => {
	remove();
	R.imgRestored = img.getAttribute("src");
	R.msRestored = navigator.mediaSession.metadata.artwork[0].src;
	R.done = true;
};
"##,
    );
    let r1 = results_until(&luna, &dir, 10, |r| r["stage1"] == true);
    assert_eq!(
        r1["imgAfter"], "https://cdn.example/custom-cover.png",
        "{r1}"
    );
    assert_eq!(
        r1["msAfter"], "https://cdn.example/custom-cover.png",
        "{r1}"
    );

    let ov = overlay_until(&luna, 10, |o| {
        o.image_overrides
            .get("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee")
            .map(String::as_str)
            == Some("https://cdn.example/custom-cover.png")
    });
    assert_eq!(
        ov.image_overrides
            .get("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee")
            .map(String::as_str),
        Some("https://cdn.example/custom-cover.png")
    );
    finish(luna, dir);
}

#[test]
fn shortcut_registers_lazily_and_handles_keydown_and_unload() {
    let (luna, _host, dir) = start(
        r##"
R.norm = lib.Shortcut.normalize("shift+ctrl+k");
R.plus = lib.Shortcut.normalize("ctrl++");
const scUnloads = new Set();
let fired = 0;
const sc = lib.Shortcut.register(scUnloads, {
	id: "test.delete",
	keys: "Ctrl+Shift+K",
	label: "Test Shortcut",
	action: () => {
		fired++;
	},
});
R.keys = sc.keys.join(",");
R.ready = true;
const checkDone = () => {
	if (fired > 0) {
		R.fired = fired;
		core.unloadSet(scUnloads).then(() => {
			R.unloaded = !lib.Shortcut.shortcuts.has("test.delete");
			R.done = true;
		});
		return;
	}
	setTimeout(checkDone, 20);
};
setTimeout(checkDone, 20);
"##,
    );
    let r1 = results_until(&luna, &dir, 10, |r| r["ready"] == true);
    assert_eq!(r1["norm"], "Ctrl+Shift+K", "{r1}");
    assert_eq!(r1["plus"], "Ctrl++", "{r1}");
    assert_eq!(r1["keys"], "Ctrl+Shift+K", "{r1}");

    // Registering a shortcut enables `keys_first` on the overlay.
    overlay_until(&luna, 10, |o| o.keys_first);

    luna.dom_event(DomEvent {
        target: DomTarget::Host(String::new()),
        kind: "keydown".into(),
        data: json!({ "key": "k", "code": "KeyK", "ctrlKey": true, "shiftKey": true }),
    });
    let r2 = results_until(&luna, &dir, 10, |r| r["done"] == true);
    assert_eq!(r2["fired"], 1, "{r2}");
    assert_eq!(r2["unloaded"], true, "{r2}");

    // Unloading the last shortcut releases `keys_first`.
    overlay_until(&luna, 10, |o| !o.keys_first);
    finish(luna, dir);
}

#[test]
fn image_override_lookup_accepts_https_and_data_and_rejects_file_urls() {
    use crate::luna::dom::DomOverlay;
    use std::collections::BTreeMap;
    use std::sync::Arc;

    let mut ov = DomOverlay {
        version: 1,
        ..Default::default()
    };
    ov.image_overrides = BTreeMap::from([
        (
            "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".into(),
            "https://cdn.example/custom.jpg".into(),
        ),
        (
            "11111111-2222-3333-4444-555555555555".into(),
            "data:image/png;base64,AAAA".into(),
        ),
        (
            "99999999-8888-7777-6666-555555555555".into(),
            "file:///C:/secret.png".into(),
        ),
    ])
    .into();
    let scope = crate::ui::plugin_dom::PageScope {
        overlay: Arc::new(ov),
        ..Default::default()
    };
    let (res, _) = crate::ui::plugin_dom::with_page(scope, || {
        (
            crate::ui::plugin_dom::image_override(
                "https://resources.tidal.com/images/aaaaaaaa/bbbb/cccc/dddd/eeeeeeeeeeee/640x640.jpg",
            ),
            crate::ui::plugin_dom::image_override(
                "https://resources.tidal.com/images/11111111/2222/3333/4444/555555555555/320x320.jpg",
            ),
            crate::ui::plugin_dom::image_override(
                "https://resources.tidal.com/images/99999999/8888/7777/6666/555555555555/640x640.jpg",
            ),
            crate::ui::plugin_dom::image_override(
                "https://other.example/images/aaaaaaaa/bbbb/cccc/dddd/eeeeeeeeeeee/640x640.jpg",
            ),
        )
    });
    assert_eq!(res.0.as_deref(), Some("https://cdn.example/custom.jpg"));
    assert_eq!(res.1.as_deref(), Some("data:image/png;base64,AAAA"));
    assert_eq!(res.2, None, "file:// URLs must be rejected");
    assert_eq!(res.3, None, "non-TIDAL hosts must be ignored");
}
