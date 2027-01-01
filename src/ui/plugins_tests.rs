use super::*;
use crate::luna::{FieldInput, InstallOutcome, SelectOption};
use egui::accesskit::{Action as AkAction, ActionRequest, NodeId, Role, TreeId, TreeUpdate};
use serde_json::json;

fn tree() -> SettingsNode {
    SettingsNode::Group {
        meta: SettingsMeta {
            title: Some("Discord".into()),
            ..SettingsMeta::default()
        },
        children: vec![
            SettingsNode::Switch {
                id: "displayOnPause".into(),
                meta: SettingsMeta {
                    title: Some("Display on pause".into()),
                    desc: Some("Keep the status while paused".into()),
                    ..SettingsMeta::default()
                },
                checked: true,
            },
            SettingsNode::Number {
                id: "changeBy".into(),
                meta: SettingsMeta {
                    title: Some("Change by".into()),
                    ..SettingsMeta::default()
                },
                value: 2.0,
                min: Some(1.0),
                max: Some(50.0),
                step: None,
                slider: None,
            },
            SettingsNode::Text {
                id: "status".into(),
                meta: SettingsMeta {
                    title: Some("Status text".into()),
                    ..SettingsMeta::default()
                },
                value: "{track} by {artist}".into(),
                secure: false,
                multiline: None,
                placeholder: None,
                heard: 0,
            },
            SettingsNode::Select {
                id: "quality".into(),
                meta: SettingsMeta {
                    title: Some("Quality".into()),
                    ..SettingsMeta::default()
                },
                value: json!("HIGH"),
                options: vec![
                    SelectOption {
                        value: json!("HIGH"),
                        label: "High".into(),
                        disabled: None,
                    },
                    SelectOption {
                        value: json!("LOSSLESS"),
                        label: "Lossless".into(),
                        disabled: None,
                    },
                ],
                multiple: None,
                display_empty: None,
            },
            SettingsNode::Button {
                id: "reset".into(),
                meta: SettingsMeta::default(),
                label: "Reset".into(),
            },
            SettingsNode::Label {
                text: "Hello".into(),
                title: Some(true),
                desc: None,
            },
        ],
    }
}

fn run(ctx: &egui::Context, events: Vec<egui::Event>, mut draw: impl FnMut(&mut Ui)) -> TreeUpdate {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 3000.0),
            )),
            events,
            ..Default::default()
        },
        |ui| {
            egui::CentralPanel::default().show(ui, |ui| draw(ui));
        },
    );
    output.textures_delta.clear();
    output.platform_output.accesskit_update.unwrap()
}

fn context() -> egui::Context {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    theme::install(&ctx);
    ctx
}

fn frame(
    ctx: &egui::Context,
    node: &SettingsNode,
    events: Vec<egui::Event>,
) -> (TreeUpdate, Vec<(String, SettingValue)>) {
    let palette = Palette::dark();
    let mut changes = Vec::new();
    let mut links = Vec::new();
    let update = run(ctx, events, |ui| {
        settings_tree(
            ui,
            &palette,
            Locale::default(),
            "Test",
            node,
            &mut changes,
            &mut links,
        );
    });
    (update, changes)
}

/// One frame of the whole page on `tab`.
fn page_frame(
    ctx: &egui::Context,
    snapshot: &LunaSnapshot,
    page: &mut PageState,
    events: Vec<egui::Event>,
) -> (TreeUpdate, Vec<Do>) {
    page_frame_with(
        ctx,
        &Palette::dark(),
        snapshot,
        &Arc::new(Index::default()),
        page,
        events,
    )
}

/// The clock of the tests: far enough from 1970 for "recent" to mean something.
const NOW: i64 = 1_800_000_000;

fn page_frame_with(
    ctx: &egui::Context,
    palette: &Palette,
    snapshot: &LunaSnapshot,
    index: &Arc<Index>,
    page: &mut PageState,
    events: Vec<egui::Event>,
) -> (TreeUpdate, Vec<Do>) {
    let mut out = Vec::new();
    let update = run(ctx, events, |ui| {
        out = draw(ui, palette, Locale::default(), snapshot, index, NOW, page);
    });
    (update, out)
}

fn top(n: &egui::accesskit::Node) -> (f64, f64) {
    n.bounds().map_or((f64::MAX, f64::MAX), |b| (b.y0, b.x0))
}

/// The topmost (then leftmost) node with this label and role.
fn find_opt(tree: &TreeUpdate, label: &str, role: Role) -> Option<NodeId> {
    tree.nodes
        .iter()
        .filter(|(_, n)| n.label() == Some(label) && n.role() == role)
        .min_by(|a, b| top(&a.1).partial_cmp(&top(&b.1)).unwrap())
        .map(|(id, _)| *id)
}

/// Where the first node showing `text` sits (y, x).
fn pos_of(tree: &TreeUpdate, text: &str) -> (f64, f64) {
    tree.nodes
        .iter()
        .filter(|(_, n)| n.label().or(n.value()).is_some_and(|l| l.contains(text)))
        .map(|(_, n)| top(n))
        .min_by(|a, b| a.partial_cmp(b).unwrap())
        .unwrap_or_else(|| panic!("{text} not drawn"))
}

fn find(tree: &TreeUpdate, label: &str, role: Role) -> NodeId {
    find_opt(tree, label, role).unwrap_or_else(|| panic!("missing {label:?} ({role:?})"))
}

fn texts(tree: &TreeUpdate) -> Vec<String> {
    tree.nodes
        .iter()
        .filter_map(|(_, n)| {
            n.label()
                .map(str::to_string)
                .or_else(|| n.value().map(str::to_string))
        })
        .collect()
}

fn has_text(tree: &TreeUpdate, text: &str) -> bool {
    texts(tree).iter().any(|l| l.contains(text))
}

fn click(target: NodeId) -> egui::Event {
    egui::Event::AccessKitActionRequest(ActionRequest {
        target_tree: TreeId::ROOT,
        target_node: target,
        action: AkAction::Click,
        data: None,
    })
}

/// Click the control labelled `label` and return what the page did.
fn press(
    ctx: &egui::Context,
    snapshot: &LunaSnapshot,
    page: &mut PageState,
    label: &str,
    role: Role,
) -> Vec<Do> {
    let (update, _) = page_frame(ctx, snapshot, page, vec![]);
    let id = find(&update, label, role);
    page_frame(ctx, snapshot, page, vec![click(id)]).1
}

fn info(name: &str) -> PluginInfo {
    PluginInfo {
        name: name.into(),
        url: format!("https://example.com/{name}"),
        version: Some("1.2.0".into()),
        description: Some(format!("{name} <b>does</b> things")),
        author: Some("Someone".into()),
        author_url: None,
        author_avatar: None,
        homepage: Some("https://example.com/home".into()),
        hash: None,
        dev: None,
        update_available: false,
        latest_hash: None,
        tags: vec![],
        dependencies: vec![],
        enabled: true,
        status: PluginStatus::Running,
        message: None,
        uses_dom: false,
        permissions: vec![],
        programs: vec![],
        account_writes: false,
        grants: vec![],
        has_settings: false,
        settings: None,
        logs: vec![],
        live_reload: false,
        hide_settings: false,
        has_stored: false,
    }
}

fn store_plugin(file: &str, installed: bool) -> StorePlugin {
    StorePlugin {
        file: file.into(),
        url: format!("https://store/{}", file.trim_end_matches(".mjs")),
        name: Some(file.trim_end_matches(".mjs").into()),
        version: Some("2.0".into()),
        description: Some(format!("{file} does things")),
        author: Some("Dev".into()),
        author_url: None,
        author_avatar: None,
        homepage: None,
        hash: None,
        tags: vec![],
        installed,
    }
}

fn store(url: &str, name: &str, plugins: Vec<StorePlugin>) -> StoreInfo {
    StoreInfo {
        url: url.into(),
        name: Some(name.into()),
        description: Some("A store".into()),
        plugins,
        loading: false,
        error: None,
        author: Some("Store Author".into()),
        author_url: None,
        author_avatar: None,
        homepage: None,
    }
}

#[test]
fn a_plugins_settings_tree_renders_natively_and_reports_changes() {
    let ctx = context();
    let node = tree();
    let (update, changes) = frame(&ctx, &node, vec![]);
    assert!(changes.is_empty());
    let switch = find(&update, "Display on pause", Role::CheckBox);
    find(&update, "Reset", Role::Button);
    for text in [
        "Discord",
        "Display on pause",
        "Keep the status while paused",
        "Change by",
        "Status text",
        "Quality",
        "Hello",
    ] {
        assert!(has_text(&update, text), "{text} not drawn");
    }
    let (_, changes) = frame(&ctx, &node, vec![click(switch)]);
    assert_eq!(
        changes,
        vec![("displayOnPause".to_string(), SettingValue::Bool(false))]
    );
    let (update, _) = frame(&ctx, &node, vec![]);
    let reset = find(&update, "Reset", Role::Button);
    let (_, changes) = frame(&ctx, &node, vec![click(reset)]);
    assert_eq!(changes, vec![("reset".to_string(), SettingValue::Click)]);
}

#[test]
fn a_key_capture_field_records_the_next_key_combination() {
    let ctx = context();
    let node = SettingsNode::KeyCapture {
        id: "r.0.1".into(),
        meta: SettingsMeta {
            title: Some("Keybind".into()),
            ..SettingsMeta::default()
        },
        value: "Click to set keybind".into(),
    };
    let (update, _) = frame(&ctx, &node, vec![]);
    let button = find(&update, "Keybind", Role::Button);
    let (_, changes) = frame(&ctx, &node, vec![click(button)]);
    assert!(changes.is_empty());
    let ctrl = egui::Modifiers {
        ctrl: true,
        command: !cfg!(target_os = "macos"),
        ..Default::default()
    };
    let key = egui::Event::Key {
        key: egui::Key::E,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: ctrl,
    };
    let (_, changes) = frame(&ctx, &node, vec![key]);
    assert_eq!(changes.len(), 1, "{changes:?}");
    let SettingValue::Json(v) = &changes[0].1 else {
        panic!("{changes:?}")
    };
    assert_eq!(v["key"], "e");
    assert_eq!(v["code"], "KeyE");
    assert_eq!(v["ctrlKey"], true);
    assert_eq!(v["shiftKey"], false);
    // Capture ended: the next key is not taken.
    let key = egui::Event::Key {
        key: egui::Key::F,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let (_, changes) = frame(&ctx, &node, vec![key]);
    assert!(changes.is_empty());
}

#[test]
fn a_crashed_settings_panel_offers_retry() {
    let ctx = context();
    let node = SettingsNode::Group {
        meta: SettingsMeta::default(),
        children: vec![SettingsNode::Crashed {
            error: "boom".into(),
        }],
    };
    let (update, _) = frame(&ctx, &node, vec![]);
    assert!(has_text(&update, "Settings crashed: boom"));
    let retry = find(&update, "Retry", Role::Button);
    let (_, changes) = frame(&ctx, &node, vec![click(retry)]);
    assert_eq!(
        changes,
        vec![(SETTINGS_RETRY.to_string(), SettingValue::Click)]
    );
}

#[test]
fn the_tabs_are_lunas_in_lunas_order() {
    let ctx = context();
    let snapshot = LunaSnapshot::default();
    let mut page = PageState::default();
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    // The segmented pill tabs sit in one row, left to right.
    let mut tabs: Vec<(f64, String)> = update
        .nodes
        .iter()
        .filter(|(_, n)| n.role() != Role::Label)
        .filter_map(|(_, n)| Some((top(n).1, n.label()?.to_string())))
        .filter(|(_, l)| ["Plugins", "Store", "Themes", "Settings"].contains(&l.as_str()))
        .collect();
    tabs.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let order: Vec<&str> = tabs.iter().map(|(_, l)| l.as_str()).collect();
    assert_eq!(order, ["Plugins", "Store", "Themes", "Settings"]);
    assert!(has_text(&update, "You have no plugins installed!"));
    let id = update
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Themes") && n.role() != Role::Label)
        .map(|(id, _)| *id)
        .unwrap();
    page_frame(&ctx, &snapshot, &mut page, vec![click(id)]);
    assert_eq!(page.tab, Tab::Themes);
}

#[test]
fn a_plugin_card_has_lunas_header_controls() {
    let ctx = context();
    let mut p = info("VolumeScroll");
    p.has_settings = true;
    p.settings = Some(tree());
    let mut failed = info("Broken");
    failed.status = PluginStatus::Failed("boom on load".into());
    failed.enabled = false;
    let mut dev = info("Mine");
    dev.dev = Some("C:/dev/Mine".into());
    dev.live_reload = true;
    let snapshot = LunaSnapshot {
        plugins: vec![p, failed, dev],
        ..LunaSnapshot::default()
    };
    let mut page = PageState::default();
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    for text in [
        "VolumeScroll",
        "Someone",
        "VolumeScroll does things",
        "boom on load",
    ] {
        assert!(
            has_text(&update, text),
            "{text} not drawn: {:?}",
            texts(&update)
        );
    }
    // Settings live in the slide-over drawer, never inline on the compact card.
    assert!(!has_text(&update, "Display on pause"));
    find(&update, "Enable Broken", Role::CheckBox);
    assert_eq!(
        press(
            &ctx,
            &snapshot,
            &mut page,
            "Disable VolumeScroll",
            Role::CheckBox
        ),
        vec![Do::SetEnabled("VolumeScroll".into(), false)]
    );

    // Overflow menu exposes Reload plugin and Uninstall plugin.
    press(
        &ctx,
        &snapshot,
        &mut page,
        "More actions for VolumeScroll",
        Role::Button,
    );
    let reload = press(&ctx, &snapshot, &mut page, "Reload plugin", Role::Button);
    assert_eq!(reload, vec![Do::Reload("VolumeScroll".into())]);

    press(
        &ctx,
        &snapshot,
        &mut page,
        "More actions for VolumeScroll",
        Role::Button,
    );
    let gone = press(&ctx, &snapshot, &mut page, "Uninstall plugin", Role::Button);
    assert_eq!(gone, vec![Do::Uninstall("VolumeScroll".into())]);

    // Dev plugin overflow menu exposes live reload toggle, and drawer shows DEV badge.
    press(
        &ctx,
        &snapshot,
        &mut page,
        "More actions for Mine",
        Role::Button,
    );
    let live = press(
        &ctx,
        &snapshot,
        &mut page,
        "Disable live reloading",
        Role::Button,
    );
    assert_eq!(live, vec![Do::SetLiveReload("Mine".into(), false)]);
    press(&ctx, &snapshot, &mut page, "Manage Mine", Role::Button);
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(
        has_text(&update, "v1.2.0 DEV"),
        "DEV version chip in drawer: {:?}",
        texts(&update)
    );

    // Opening VolumeScroll's drawer shows its version chip and native settings.
    press(
        &ctx,
        &snapshot,
        &mut page,
        "Settings VolumeScroll",
        Role::Button,
    );
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(has_text(&update, "v1.2.0"));
    assert!(has_text(&update, "Display on pause"));
}

#[test]
fn a_plugin_that_stored_something_can_be_reset_after_asking() {
    let ctx = context();
    let mut p = info("VolumeScroll");
    p.has_settings = true;
    p.settings = Some(tree());
    p.has_stored = true;
    let fresh = info("Fresh");
    let snapshot = LunaSnapshot {
        plugins: vec![p, fresh],
        ..LunaSnapshot::default()
    };
    let mut page = PageState::default();
    // Open VolumeScroll's drawer: its footer offers Reset to defaults.
    press(
        &ctx,
        &snapshot,
        &mut page,
        "Settings VolumeScroll",
        Role::Button,
    );
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    let all: Vec<_> = update
        .nodes
        .iter()
        .filter(|(_, n)| n.label() == Some("Reset to defaults") && n.role() == Role::Button)
        .collect();
    assert_eq!(all.len(), 1, "{:?}", texts(&update));
    // It asks first, naming the plugin; nothing is done yet.
    assert!(
        press(
            &ctx,
            &snapshot,
            &mut page,
            "Reset to defaults",
            Role::Button
        )
        .is_empty()
    );
    assert_eq!(
        page.confirm,
        Some(Confirm::ResetPlugin("VolumeScroll".into()))
    );
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(has_text(
        &update,
        "Reset VolumeScroll to its defaults? Its settings and saved data are cleared. Downloaded files stay."
    ));
    // Cancel leaves it alone.
    assert!(press(&ctx, &snapshot, &mut page, "Cancel", Role::Button).is_empty());
    assert_eq!(page.confirm, None);
    // Asking again and confirming resets that plugin.
    press(
        &ctx,
        &snapshot,
        &mut page,
        "Reset to defaults",
        Role::Button,
    );
    assert_eq!(
        press(
            &ctx,
            &snapshot,
            &mut page,
            "Reset VolumeScroll",
            Role::Button
        ),
        vec![Do::ResetPlugin("VolumeScroll".into())]
    );
    assert_eq!(page.confirm, None);
    // A plugin with nothing stored does not offer Reset to defaults.
    page.drawer_plugin = Some("Fresh".into());
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(!has_text(&update, "Reset to defaults"));
}

#[test]
fn hidden_settings_are_not_drawn() {
    let ctx = context();
    let mut p = info("VolumeScroll");
    p.has_settings = true;
    p.settings = Some(tree());
    p.hide_settings = true;
    let snapshot = LunaSnapshot {
        plugins: vec![p],
        ..LunaSnapshot::default()
    };
    let mut page = PageState::default();
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(!has_text(&update, "Display on pause"));
    find(&update, "Settings VolumeScroll", Role::Button);
    press(
        &ctx,
        &snapshot,
        &mut page,
        "Settings VolumeScroll",
        Role::Button,
    );
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(has_text(&update, "Display on pause"));
}

#[test]
fn the_store_tab_lists_stores_with_install_tiles() {
    let ctx = context();
    let mut loading = store("https://slow", "Slow", vec![]);
    loading.loading = true;
    let mut broken = store("https://broken", "Broken store", vec![]);
    broken.error = Some("HTTP 404".into());
    let snapshot = LunaSnapshot {
        plugins: vec![info("Lyrics")],
        stores: vec![
            store(
                "https://a",
                "Store A",
                vec![
                    store_plugin("Lyrics.mjs", true),
                    store_plugin("Volume.mjs", false),
                ],
            ),
            loading,
            broken,
        ],
        dev_store: Some(store(
            "http://127.0.0.1:3000",
            "Mine [DEV]",
            vec![store_plugin("Wip.mjs", false)],
        )),
        ..LunaSnapshot::default()
    };
    let mut page = PageState {
        tab: Tab::Store,
        ..PageState::default()
    };
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(has_text(&update, "Search plugins..."));
    // Clicking + Install reveals the collapsible URL install strip.
    assert!(find_opt(&update, "Install from URL", Role::TextInput).is_none());
    press(&ctx, &snapshot, &mut page, "+ Install", Role::Button);
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(find_opt(&update, "Install from URL", Role::TextInput).is_some());
    page.install_open = false;

    assert_eq!(
        press(&ctx, &snapshot, &mut page, "Install Volume", Role::Button),
        vec![Do::Install("https://store/Volume".into())]
    );
    // Installed plugin exposes Uninstall via its compact overflow menu.
    press(
        &ctx,
        &snapshot,
        &mut page,
        "Actions for Lyrics",
        Role::Button,
    );
    assert_eq!(
        press(&ctx, &snapshot, &mut page, "Uninstall plugin", Role::Button),
        vec![Do::Uninstall("Lyrics".into())]
    );
    // Search narrows the plugin list (Volume is pending install).
    page.search = "volume".into();
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(has_text(&update, "Volume"));
    assert!(has_text(&update, "Installing..."));
    assert!(find_opt(&update, "Install Volume", Role::Button).is_none());
    assert!(find_opt(&update, "Install Wip", Role::Button).is_none());
    page.search = "nothing like this".into();
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(has_text(&update, "No plugins match."));

    // Dedicated Stores sub-tab lists dev store first, plus loading & errored stores.
    page.search.clear();
    page.store_sub = store::StoreSubTab::Stores;
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    for text in ["Store A", "slow", "Loading...", "HTTP 404", "Mine [DEV]"] {
        assert!(
            has_text(&update, text),
            "{text} not drawn: {:?}",
            texts(&update)
        );
    }
    assert!(pos_of(&update, "Mine [DEV]") < pos_of(&update, "Store A"));
}

#[test]
fn install_from_url_handles_stores_themes_plugins_and_errors() {
    let locale = Locale::default();
    let mut snapshot = LunaSnapshot {
        stores: vec![store("https://a", "A", vec![])],
        ..LunaSnapshot::default()
    };
    let mut field = InstallField::default();
    let mut out = Vec::new();

    submit_install(
        "https://a/store.json",
        &snapshot,
        &mut field,
        &mut out,
        locale,
        0.0,
    );
    assert_eq!(field.error.as_deref(), Some("Store already added"));
    submit_install(
        "https://b/store.json",
        &snapshot,
        &mut field,
        &mut out,
        locale,
        0.0,
    );
    assert_eq!(out[0], Do::AddStore("https://b".into()));
    assert_eq!(
        field.success.as_ref().map(|s| s.0.as_str()),
        Some("Added store https://b/store.json!")
    );

    out.clear();
    submit_install(
        "https://t/dark.css",
        &snapshot,
        &mut field,
        &mut out,
        locale,
        0.0,
    );
    assert_eq!(out[0], Do::InstallTheme("https://t/dark.css".into()));
    // The row shows at once, before the runtime lists it.
    assert_eq!(
        field.theme_added.as_ref().map(|(_, url, _)| url.as_str()),
        Some("https://t/dark.css")
    );
    snapshot.themes.push(ThemeInfo {
        url: "https://t/dark.css".into(),
        ..ThemeInfo::default()
    });
    // Added again, by the same or another link: the installed one is
    // applied, never a second copy.
    out.clear();
    submit_install(
        "https://t/dark.css?v=2",
        &snapshot,
        &mut field,
        &mut out,
        locale,
        0.0,
    );
    assert_eq!(
        out[0],
        Do::SetThemeEnabled("https://t/dark.css".into(), true)
    );
    assert_eq!(field.error, None);
    snapshot.themes.push(ThemeInfo {
        url: "https://raw.githubusercontent.com/o/r/HEAD/x.css".into(),
        ..ThemeInfo::default()
    });
    out.clear();
    submit_install(
        "https://github.com/O/R/blob/main/x.css",
        &snapshot,
        &mut field,
        &mut out,
        locale,
        0.0,
    );
    assert_eq!(
        out[0],
        Do::SetThemeEnabled(
            "https://raw.githubusercontent.com/o/r/HEAD/x.css".into(),
            true
        )
    );
    // A GitHub file page installs its raw file.
    out.clear();
    submit_install(
        "https://github.com/o/r/blob/main/y.css",
        &snapshot,
        &mut field,
        &mut out,
        locale,
        0.0,
    );
    assert_eq!(
        out[0],
        Do::InstallTheme("https://raw.githubusercontent.com/o/r/main/y.css".into())
    );

    submit_install("not a url", &snapshot, &mut field, &mut out, locale, 0.0);
    assert_eq!(field.error.as_deref(), Some("Invalid URL"));

    out.clear();
    field.value = "https://p/Plugin.mjs".into();
    submit_install(
        "https://p/Plugin.mjs",
        &snapshot,
        &mut field,
        &mut out,
        locale,
        0.0,
    );
    assert_eq!(out, vec![Do::Install("https://p/Plugin.mjs".into())]);
    assert_eq!(field.error, None);
    // Nothing yet.
    resolve_install(&mut field, &snapshot, &mut out, locale, 1.0);
    assert!(field.pending.is_some());
    snapshot.install_outcomes.push(InstallOutcome {
        seq: 1,
        url: "https://p/Plugin".into(),
        result: Ok("Plugin".into()),
    });
    resolve_install(&mut field, &snapshot, &mut out, locale, 1.0);
    assert!(field.pending.is_none());
    assert!(field.value.is_empty());
    assert_eq!(
        field.success.as_ref().map(|s| s.0.as_str()),
        Some("Loaded plugin Plugin!")
    );
    assert_eq!(out.last(), Some(&Do::Toast("Loaded plugin Plugin!".into())));

    // A failed install shows its error in the label.
    submit_install(
        "https://p/Other",
        &snapshot,
        &mut field,
        &mut out,
        locale,
        2.0,
    );
    snapshot.install_outcomes.push(InstallOutcome {
        seq: 2,
        url: "https://p/Other".into(),
        result: Err("HTTP 404".into()),
    });
    resolve_install(&mut field, &snapshot, &mut out, locale, 2.0);
    assert_eq!(field.error.as_deref(), Some("HTTP 404"));

    // Local paths and dev servers go to the dev install.
    out.clear();
    submit_install(
        "C:\\dev\\plugin\\dist",
        &snapshot,
        &mut field,
        &mut out,
        locale,
        3.0,
    );
    submit_install(
        "http://127.0.0.1:3000/Wip.mjs",
        &snapshot,
        &mut field,
        &mut out,
        locale,
        3.0,
    );
    assert_eq!(
        out,
        vec![
            Do::InstallDev("C:\\dev\\plugin\\dist".into()),
            Do::InstallDev("http://127.0.0.1:3000/Wip.mjs".into()),
        ]
    );
}

#[test]
fn the_themes_tab_lists_themes_with_their_manifest() {
    let ctx = context();
    let snapshot = LunaSnapshot {
        themes: vec![ThemeInfo {
            url: "https://t/clear.css".into(),
            enabled: true,
            loading: false,
            error: None,
            name: Some("Clear Coat".into()),
            description: Some("Glassy".into()),
            author: Some("Jelly".into()),
            author_url: None,
            author_avatar: None,
            preview: None,
        }],
        ..LunaSnapshot::default()
    };
    let mut page = PageState {
        tab: Tab::Themes,
        ..PageState::default()
    };
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    for text in ["Clear Coat", "@Jelly", "Active: Clear Coat"] {
        assert!(
            has_text(&update, text),
            "{text} not drawn: {:?}",
            texts(&update)
        );
    }
    // Collapsible + Import reveals the URL bar on demand.
    press(&ctx, &snapshot, &mut page, "+ Import", Role::Button);
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(find_opt(&update, "Install from URL", Role::TextInput).is_some());
    page.install_open = false;

    // 1-click active card toggles the theme off.
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    let card_id = update
        .nodes
        .iter()
        .find(|(_, n)| {
            n.role() == Role::Button && n.label().is_some_and(|l| l.starts_with("Clear Coat,"))
        })
        .map(|(id, _)| *id)
        .expect("Clear Coat card button");
    let card_bounds = update
        .nodes
        .iter()
        .find(|(id, _)| *id == card_id)
        .and_then(|(_, n)| n.bounds())
        .unwrap();
    let (_, out) = page_frame(&ctx, &snapshot, &mut page, vec![click(card_id)]);
    assert_eq!(
        out,
        vec![Do::SetThemeEnabled("https://t/clear.css".into(), false)]
    );

    // Hovering the card reveals floating Reload & Delete actions.
    let center = egui::pos2(
        ((card_bounds.x0 + card_bounds.x1) * 0.5) as f32,
        ((card_bounds.y0 + card_bounds.y1) * 0.5) as f32,
    );
    let (hovered, _) = page_frame(
        &ctx,
        &snapshot,
        &mut page,
        vec![egui::Event::PointerMoved(center)],
    );
    let reload = find(&hovered, "Reload theme", Role::Button);
    let (_, out) = page_frame(
        &ctx,
        &snapshot,
        &mut page,
        vec![egui::Event::PointerMoved(center), click(reload)],
    );
    assert_eq!(out, vec![Do::ReloadTheme("https://t/clear.css".into())]);

    let (hovered, _) = page_frame(
        &ctx,
        &snapshot,
        &mut page,
        vec![egui::Event::PointerMoved(center)],
    );
    let del = find(&hovered, "Delete theme", Role::Button);
    let (_, out) = page_frame(
        &ctx,
        &snapshot,
        &mut page,
        vec![egui::Event::PointerMoved(center), click(del)],
    );
    assert_eq!(out, vec![Do::UninstallTheme("https://t/clear.css".into())]);
}

#[test]
fn the_settings_tab_links_the_plugin_guide_and_lists_logs_with_levels_and_plugin_names() {
    use crate::luna::LogLine;
    let ctx = context();
    let line = |level, message: &str| LogLine {
        at: std::time::SystemTime::now(),
        level,
        message: message.into(),
    };
    let mut alpha = info("Alpha");
    alpha.logs = vec![
        line(LogLevel::Warn, "alpha is warned"),
        line(LogLevel::Debug, "alpha debug note"),
    ];
    let mut beta = info("Beta");
    beta.dev = Some("C:/dev/Beta".into());
    beta.logs = vec![line(LogLevel::Error, "beta failed at src/index.ts:3:9")];
    let snapshot = LunaSnapshot {
        plugins: vec![alpha, beta],
        ..LunaSnapshot::default()
    };
    let mut page = PageState {
        tab: Tab::Settings,
        ..PageState::default()
    };
    // Developer log defaults to Off: console stays hidden even when logs exist.
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(has_text(&update, "Developer"));
    assert!(!has_text(&update, "alpha is warned"));
    assert!(!has_text(&update, "beta failed at src/index.ts:3:9"));

    // Selecting Info opens the live console with warnings & errors visible.
    press(&ctx, &snapshot, &mut page, "Info", Role::Button);
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    for text in [
        "Developer",
        "WARN",
        "ERROR",
        "Alpha",
        "Beta",
        "alpha is warned",
        "beta failed at src/index.ts:3:9",
    ] {
        assert!(has_text(&update, text), "{text} not drawn");
    }
    assert!(
        !has_text(&update, "alpha debug note"),
        "debug lines wait for their switch"
    );
    assert_eq!(
        press(
            &ctx,
            &snapshot,
            &mut page,
            "Making plugins for Tidalfast",
            Role::Link
        ),
        vec![Do::OpenUrl(MAKING_PLUGINS_URL.into())]
    );
    press(
        &ctx,
        &snapshot,
        &mut page,
        "Show debug lines",
        Role::CheckBox,
    );
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(has_text(&update, "alpha debug note"));
    assert!(has_text(&update, "DEBUG"));
}

#[test]
fn the_settings_tab_exports_resets_and_switches_dev_logging() {
    let ctx = context();
    let snapshot = LunaSnapshot::default();
    let mut page = PageState {
        tab: Tab::Settings,
        ..PageState::default()
    };
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    for text in [
        "Backup & Migration",
        "Plugin Shortcuts",
        "Developer",
        "Export Settings",
        "Import Settings",
        "Import from TidaLuna",
        "Render redux events",
        "Native IPC",
        "Render IPC",
    ] {
        assert!(
            has_text(&update, text),
            "{text} not drawn: {:?}",
            texts(&update)
        );
    }
    // Bloat removed in Wave 13 redesign.
    assert!(!has_text(&update, "Thanks for using TidaLuna plugins!"));
    assert!(!has_text(&update, "Feature flags"));

    assert_eq!(
        press(&ctx, &snapshot, &mut page, "Export Settings", Role::Button),
        vec![Do::Export(false)]
    );
    press(
        &ctx,
        &snapshot,
        &mut page,
        "Include plugin source code",
        Role::CheckBox,
    );
    assert!(page.include_code);
    assert_eq!(
        press(&ctx, &snapshot, &mut page, "Native IPC", Role::CheckBox),
        vec![Do::SetDevLog(DevLog {
            ipc_native: true,
            ..DevLog::default()
        })]
    );
    // Reset asks first.
    assert!(press(&ctx, &snapshot, &mut page, "Reset", Role::Button).is_empty());
    assert_eq!(page.confirm, Some(Confirm::Reset));
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    let buttons: Vec<NodeId> = update
        .nodes
        .iter()
        .filter(|(_, n)| n.label() == Some("Reset") && n.role() == Role::Button)
        .map(|(id, _)| *id)
        .collect();
    let (_, out) = page_frame(&ctx, &snapshot, &mut page, vec![click(buttons[0])]);
    assert_eq!(out, vec![Do::ResetAll]);
    // Import asks too, naming the file.
    page.import_path = std::path::Path::new("x")
        .join("tidaluna-settings.json")
        .to_string_lossy()
        .into_owned();
    press(&ctx, &snapshot, &mut page, "Import Settings", Role::Button);
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(has_text(
        &update,
        "Import settings from tidaluna-settings.json?"
    ));
    assert_eq!(
        press(&ctx, &snapshot, &mut page, "Import", Role::Button),
        vec![Do::Import(
            PathBuf::from("x").join("tidaluna-settings.json")
        )]
    );
}

#[test]
fn first_open_triggers_a_store_load_only_when_nothing_is_cached() {
    let st = |plugins: Vec<StorePlugin>, loading, error: Option<&str>| {
        let mut s = store("A", "A", plugins);
        s.loading = loading;
        s.error = error.map(str::to_string);
        s
    };
    let snap = |stores| LunaSnapshot {
        stores,
        ..LunaSnapshot::default()
    };
    assert!(should_load_stores(&snap(vec![])));
    assert!(should_load_stores(&snap(vec![st(vec![], false, None)])));
    assert!(should_load_stores(&snap(vec![st(
        vec![],
        false,
        Some("offline")
    )])));
    assert!(!should_load_stores(&snap(vec![st(vec![], true, None)])));
    let cached = st(vec![store_plugin("A.mjs", false)], false, None);
    assert!(!should_load_stores(&snap(vec![cached])));
}

/// With no network yet as the page was first opened, the stores stayed empty
/// until the app was started again, and one that failed among others too.
#[test]
fn stores_that_failed_are_asked_again() {
    let mk_store = |url: &str, listed: bool, loading: bool, failed: bool| {
        let plugins = listed.then(|| store_plugin("A.mjs", false));
        let mut s = store(url, url, plugins.into_iter().collect());
        s.loading = loading;
        s.error = failed.then(|| "offline".into());
        s
    };
    let snap = |version: u64, stores| LunaSnapshot {
        version,
        stores,
        ..LunaSnapshot::default()
    };

    let mut ver = 1u64;
    let offline_at = |v| {
        snap(
            v,
            vec![
                mk_store("https://a.example", false, false, true),
                mk_store("https://b.example", false, false, true),
            ],
        )
    };
    let loading_at = |v| {
        snap(
            v,
            vec![
                mk_store("https://a.example", false, true, false),
                mk_store("https://b.example", false, true, false),
            ],
        )
    };

    let mut state = StoreRetryState::default();
    assert_eq!(
        stores_to_load(&offline_at(ver), &mut state, NOW),
        StoreLoad::All
    );
    // Stale pre-retry frame at the same snapshot version must neither count a
    // fake failure nor re-dispatch before the runtime publishes `loading`.
    assert_eq!(
        stores_to_load(&offline_at(ver), &mut state, NOW),
        StoreLoad::Nothing
    );
    // Stores start loading, then fail 60s later (timeout exceeds 30s wait):
    // cooldown must measure from completion time, not request start time.
    ver += 1;
    assert_eq!(
        stores_to_load(&loading_at(ver), &mut state, NOW + 30),
        StoreLoad::Nothing
    );
    ver += 1;
    assert_eq!(
        stores_to_load(&offline_at(ver), &mut state, NOW + 60),
        StoreLoad::Later(30)
    );
    assert_eq!(
        stores_to_load(&offline_at(ver), &mut state, NOW + 65),
        StoreLoad::Later(25)
    );
    assert_eq!(
        stores_to_load(&offline_at(ver), &mut state, NOW + 90),
        StoreLoad::Again(vec!["https://a.example".into(), "https://b.example".into()])
    );
    // Stale pre-retry snapshot right after `Again` must NOT double-count.
    assert_eq!(
        stores_to_load(&offline_at(ver), &mut state, NOW + 90),
        StoreLoad::Nothing
    );

    // Real sequence (`loading` -> failed at bumped version -> `Again` -> stale
    // same-version frame) must step backoff cleanly: 60 -> 120 -> 240 -> ... -> 1800s.
    let mut t = NOW + 90;
    for expected_wait in [60u64, 120, 240, 480, 960, 1800, 1800] {
        ver += 1;
        assert_eq!(
            stores_to_load(&loading_at(ver), &mut state, t),
            StoreLoad::Nothing
        );
        ver += 1;
        t += 5;
        assert_eq!(
            stores_to_load(&offline_at(ver), &mut state, t),
            StoreLoad::Later(expected_wait)
        );
        t += expected_wait as i64;
        assert_eq!(
            stores_to_load(&offline_at(ver), &mut state, t),
            StoreLoad::Again(vec!["https://a.example".into(), "https://b.example".into()])
        );
        assert_eq!(
            stores_to_load(&offline_at(ver), &mut state, t),
            StoreLoad::Nothing
        );
    }

    // One store among others: it is the store's own trouble, so later (300s).
    let mut one_ver = 10u64;
    let one_at = |v| {
        snap(
            v,
            vec![
                mk_store("https://a.example", true, false, false),
                mk_store("https://b.example", false, false, true),
            ],
        )
    };
    let mut one_state = StoreRetryState::default();
    assert_eq!(
        stores_to_load(&one_at(one_ver), &mut one_state, NOW),
        StoreLoad::Later(300)
    );
    assert_eq!(
        stores_to_load(&one_at(one_ver), &mut one_state, NOW + 40),
        StoreLoad::Later(260)
    );
    assert_eq!(
        stores_to_load(&one_at(one_ver), &mut one_state, NOW + 400),
        StoreLoad::Again(vec!["https://b.example".into()])
    );

    // Manual add/reload resets cooldown & backoff and does not fire an
    // immediate duplicate retry or double-count on the stale snapshot.
    let manual_time = NOW + 1000;
    one_state.note_manual_request("https://b.example", one_ver, manual_time);
    assert_eq!(
        stores_to_load(&one_at(one_ver), &mut one_state, manual_time),
        StoreLoad::Nothing
    );
    one_ver += 1;
    let one_loading = snap(
        one_ver,
        vec![
            mk_store("https://a.example", true, false, false),
            mk_store("https://b.example", false, true, false),
        ],
    );
    assert_eq!(
        stores_to_load(&one_loading, &mut one_state, manual_time + 1),
        StoreLoad::Nothing
    );
    // Manual request fails 5s later: backoff was reset to 300s from completion.
    one_ver += 1;
    assert_eq!(
        stores_to_load(&one_at(one_ver), &mut one_state, manual_time + 5),
        StoreLoad::Later(300)
    );

    // Permanent non-retryable errors (e.g. plain HTTP rejected by
    // `is_secure_source`) are never auto-retried.
    let mut insecure = mk_store("http://plain.example", false, false, true);
    insecure.error = Some(
        "http://plain.example is not an https:// address; plugins, stores and themes are only installed over HTTPS".into(),
    );
    let perm = snap(1, vec![insecure]);
    let mut perm_state = StoreRetryState::default();
    assert_eq!(
        stores_to_load(&perm, &mut perm_state, NOW),
        StoreLoad::Nothing
    );
    assert_eq!(
        stores_to_load(&perm, &mut perm_state, NOW + 10_000),
        StoreLoad::Nothing
    );

    // Nothing to do while one loads, or with every store there.
    let loading = snap(
        1,
        vec![
            mk_store("https://a.example", false, true, false),
            mk_store("https://b.example", false, false, true),
        ],
    );
    let mut load_state = StoreRetryState {
        initialized: true,
        ..StoreRetryState::default()
    };
    assert_eq!(
        stores_to_load(&loading, &mut load_state, NOW + 400),
        StoreLoad::Nothing
    );
    let fine = snap(2, vec![mk_store("https://a.example", true, false, false)]);
    assert_eq!(
        stores_to_load(&fine, &mut load_state, NOW + 4000),
        StoreLoad::Nothing
    );
}

/// Download counts and dates are matched to the plugins the stores list, so
/// the refresh waits for a store to list some: on the frame the page opens
/// nothing is loading yet and no store has plugins (7.10.0 refreshed then,
/// found nothing to match, and showed no counts or dates).
#[test]
fn the_store_index_waits_for_listed_plugins() {
    let st = |plugins: Vec<StorePlugin>, loading| {
        let mut s = store("A", "A", plugins);
        s.loading = loading;
        s
    };
    let snap = |stores| LunaSnapshot {
        stores,
        ..LunaSnapshot::default()
    };
    assert!(!stores_listed(&snap(vec![])));
    assert!(!stores_listed(&snap(vec![st(vec![], false)])));
    assert!(!stores_listed(&snap(vec![st(vec![], true)])));
    let listed = st(vec![store_plugin("A.mjs", false)], false);
    assert!(!stores_listed(&snap(vec![
        listed.clone(),
        st(vec![], true)
    ])));
    assert!(stores_listed(&snap(vec![listed.clone()])));
    assert!(stores_listed(&snap(vec![listed, st(vec![], false)])));
}

#[test]
fn descriptions_lose_their_html() {
    assert_eq!(strip_html("<b>Bold</b> &amp; plain"), "Bold & plain");
    // AltPlay's setting: a `<` in plain text is text, not a tag that
    // swallows the rest of the description.
    assert_eq!(
        strip_html("a higher tier (lossy < lossless < hi-res) than TIDAL"),
        "a higher tier (lossy < lossless < hi-res) than TIDAL"
    );
    assert_eq!(strip_html("<br/>x<!-- c -->y"), "xy");
}

fn names(snapshot: &LunaSnapshot, at: &[(usize, usize)]) -> Vec<String> {
    at.iter()
        .map(|&(s, p)| snapshot.stores[s].plugins[p].name.clone().unwrap())
        .collect()
}

fn press_with(
    ctx: &egui::Context,
    palette: &Palette,
    snapshot: &LunaSnapshot,
    index: &Arc<Index>,
    page: &mut PageState,
    label: &str,
    role: Role,
) -> Vec<Do> {
    let (update, _) = page_frame_with(ctx, palette, snapshot, index, page, vec![]);
    let id = find(&update, label, role);
    page_frame_with(ctx, palette, snapshot, index, page, vec![click(id)]).1
}

#[test]
fn the_store_has_a_new_shelf_then_all_with_sorting() {
    let (snapshot, index) = fixture::sample(NOW);
    let index = Arc::new(index);
    let view = store::view_for_tests(&snapshot, &index, "", store::Sort::Updated, NOW);
    // Newest additions first; no Updated shelf (the sort chip does that).
    assert_eq!(
        names(&snapshot, &view.new),
        ["Radiant Lyrics", "Themer", "Star Ratings"]
    );
    // All: recently updated first, the oldest last.
    let all = names(&snapshot, &view.all);
    assert_eq!(all.len(), 14);
    assert_eq!(all.first().map(String::as_str), Some("Radiant Lyrics"));
    assert_eq!(all.last().map(String::as_str), Some("PersistSettings"));
    let by_name = store::view_for_tests(&snapshot, &index, "", store::Sort::Name, NOW);
    assert_eq!(
        names(&snapshot, &by_name.all).first().map(String::as_str),
        Some("Copy Lyrics")
    );
    let popular = store::view_for_tests(&snapshot, &index, "", store::Sort::Popular, NOW);
    // The best-starred store first, the newest within it.
    assert_eq!(names(&snapshot, &popular.all)[0], "Themer");
    // A search lists matches only, in sort order, with no shelves.
    let found = store::view_for_tests(&snapshot, &index, "lyrics", store::Sort::Updated, NOW);
    assert_eq!(
        names(&snapshot, &found.all),
        ["Radiant Lyrics", "Copy Lyrics"]
    );
    assert!(found.new.is_empty());

    let ctx = context();
    let dark = Palette::dark();
    let mut page = PageState {
        tab: Tab::Store,
        ..PageState::default()
    };
    let (update, _) = page_frame_with(&ctx, &dark, &snapshot, &index, &mut page, vec![]);
    for text in [
        "All",
        "New",
        "Installed",
        "Stores",
        "Popular",
        "Updated",
        "Name",
    ] {
        assert!(
            has_text(&update, text),
            "{text} missing: {:?}",
            texts(&update)
        );
    }
    // Sorting by name from the compact sort switcher.
    press_with(
        &ctx,
        &dark,
        &snapshot,
        &index,
        &mut page,
        "Name",
        Role::Button,
    );
    assert_eq!(page.plugin_sort, store::Sort::Name);
}

#[test]
fn installed_plugins_with_a_newer_build_show_an_update_badge_and_update_all() {
    let (snapshot, index) = fixture::sample(NOW);
    let index = Arc::new(index);
    let ctx = context();
    let dark = Palette::dark();
    let mut page = PageState {
        tab: Tab::Store,
        ..PageState::default()
    };
    let (update, _) = page_frame_with(&ctx, &dark, &snapshot, &index, &mut page, vec![]);
    assert!(find_opt(&update, "Update all", Role::Button).is_some());
    let out = press_with(
        &ctx,
        &dark,
        &snapshot,
        &index,
        &mut page,
        "Update DiscordRPC",
        Role::Button,
    );
    assert_eq!(out, vec![Do::Update("https://store-a/DiscordRPC".into())]);
    let out = press_with(
        &ctx,
        &dark,
        &snapshot,
        &index,
        &mut page,
        "Update all",
        Role::Button,
    );
    assert_eq!(
        out,
        vec![Do::UpdateAll(vec![
            "https://store-a/DiscordRPC".into(),
            "https://store-c/Scroll.To.Playing".into()
        ])]
    );
    // The installed Plugins list carries the same compact Update all button.
    page.tab = Tab::Plugins;
    let (update, _) = page_frame_with(&ctx, &dark, &snapshot, &index, &mut page, vec![]);
    assert!(find_opt(&update, "Update all", Role::Button).is_some());
    // Without updates there is no Update all pill.
    let mut calm = snapshot.clone();
    for p in &mut calm.plugins {
        p.update_available = false;
    }
    let (update, _) = page_frame_with(&ctx, &dark, &calm, &index, &mut page, vec![]);
    assert!(find_opt(&update, "Update all", Role::Button).is_none());
}

#[test]
fn the_themes_tab_lists_community_themes_with_apply_and_active() {
    let (snapshot, index) = fixture::sample(NOW);
    let index = Arc::new(index);
    let ctx = context();
    let dark = Palette::dark();
    let mut page = PageState {
        tab: Tab::Themes,
        ..PageState::default()
    };
    let (update, _) = page_frame_with(&ctx, &dark, &snapshot, &index, &mut page, vec![]);
    for text in [
        "Active: Catppuccin Mocha Blue",
        "My Themes",
        "Community",
        "Lunallena",
        "Acercandr0",
        "Cotton Candy Nights",
        "Sugarcoat",
    ] {
        assert!(
            has_text(&update, text),
            "{text} missing: {:?}",
            texts(&update)
        );
    }
    let card_btn = |tree: &TreeUpdate, name: &str| {
        let prefix = format!("{name},");
        tree.nodes
            .iter()
            .filter(|(_, n)| {
                n.role() == Role::Button && n.label().is_some_and(|l| l.starts_with(&prefix))
            })
            .map(|(id, _)| *id)
            .collect::<Vec<_>>()
    };
    // Nine themes: each theme appears once in the Community grid.
    assert_eq!(card_btn(&update, "Lunallena").len(), 1);
    assert_eq!(card_btn(&update, "Sugarcoat").len(), 1);

    let mocha = store_index::CATALOG[3].url();
    let lunallena = card_btn(&update, "Lunallena")[0];
    let (_, out) = page_frame_with(
        &ctx,
        &dark,
        &snapshot,
        &index,
        &mut page,
        vec![click(lunallena)],
    );
    assert_eq!(
        out,
        vec![Do::ApplyTheme(
            store_index::CATALOG[4].url(),
            vec![mocha.clone()],
            false
        )]
    );
    // An installed but switched-off theme is enabled, not installed again.
    let (update, _) = page_frame_with(&ctx, &dark, &snapshot, &index, &mut page, vec![]);
    let meteor = card_btn(&update, "Meteor Night")[0];
    let (_, out) = page_frame_with(
        &ctx,
        &dark,
        &snapshot,
        &index,
        &mut page,
        vec![click(meteor)],
    );
    assert_eq!(
        out,
        vec![Do::ApplyTheme(
            store_index::CATALOG[8].url(),
            vec![mocha.clone()],
            true
        )]
    );
    // It shows active at once before the runtime answers: one theme at a time.
    let (update, _) = page_frame_with(&ctx, &dark, &snapshot, &index, &mut page, vec![]);
    assert!(has_text(&update, "Active: Meteor Night"));
    assert!(!has_text(&update, "Active: Catppuccin Mocha Blue"));
    // Back to runtime's word: clicking the Active pill turns off Catppuccin Mocha Blue.
    page.install.theme_on = None;
    let out = press_with(
        &ctx,
        &dark,
        &snapshot,
        &index,
        &mut page,
        "Active: Catppuccin Mocha Blue",
        Role::Button,
    );
    assert_eq!(out, vec![Do::SetThemeEnabled(mocha, false)]);

    // Hovering an installed community card exposes floating Delete theme button.
    let (update, _) = page_frame_with(&ctx, &dark, &snapshot, &index, &mut page, vec![]);
    let meteor_id = card_btn(&update, "Meteor Night")[0];
    let mb = update
        .nodes
        .iter()
        .find(|(id, _)| *id == meteor_id)
        .and_then(|(_, n)| n.bounds())
        .unwrap();
    let center = egui::pos2(
        ((mb.x0 + mb.x1) * 0.5) as f32,
        ((mb.y0 + mb.y1) * 0.5) as f32,
    );
    let (hovered, _) = page_frame_with(
        &ctx,
        &dark,
        &snapshot,
        &index,
        &mut page,
        vec![egui::Event::PointerMoved(center)],
    );
    let del = find(&hovered, "Delete theme", Role::Button);
    let (_, out) = page_frame_with(
        &ctx,
        &dark,
        &snapshot,
        &index,
        &mut page,
        vec![egui::Event::PointerMoved(center), click(del)],
    );
    assert_eq!(out, vec![Do::UninstallTheme(store_index::CATALOG[8].url())]);

    // Nothing active when no theme is installed/enabled.
    let none = LunaSnapshot {
        themes: vec![],
        ..snapshot.clone()
    };
    let (update, _) = page_frame_with(&ctx, &dark, &none, &index, &mut page, vec![]);
    assert!(!has_text(&update, "Active:"));
    // Cross-tab search narrows the catalogue.
    page.search = "cotton".into();
    let (update, _) = page_frame_with(&ctx, &dark, &none, &index, &mut page, vec![]);
    assert!(has_text(&update, "Cotton Candy"));
    assert!(!has_text(&update, "Lunallena"));
    assert!(has_text(&update, "Community"));
}

#[test]
fn every_tab_draws_in_both_themes() {
    let (snapshot, index) = fixture::sample(NOW);
    let index = Arc::new(index);
    let ctx = context();
    for palette in [Palette::dark(), Palette::light()] {
        for (tab, text) in [
            (Tab::Plugins, "Total Play Time"),
            (Tab::Store, "All"),
            (Tab::Themes, "Community"),
            (Tab::Settings, "Backup & Migration"),
        ] {
            let mut page = PageState {
                tab,
                ..PageState::default()
            };
            let (update, _) = page_frame_with(&ctx, &palette, &snapshot, &index, &mut page, vec![]);
            assert!(
                has_text(&update, text),
                "{tab:?} ({}) lacks {text}: {:?}",
                if palette.dark { "dark" } else { "light" },
                texts(&update)
            );
        }
    }
    // While the stores load, the Stores sub-tab shows the loading status cleanly.
    let mut loading = LunaSnapshot::default();
    let mut slow = store("https://slow", "Slow", vec![]);
    slow.loading = true;
    loading.stores.push(slow);
    let mut page = PageState {
        tab: Tab::Store,
        store_sub: store::StoreSubTab::Stores,
        ..PageState::default()
    };
    let empty = Arc::new(Index::default());
    let (update, _) = page_frame_with(&ctx, &Palette::light(), &loading, &empty, &mut page, vec![]);
    assert!(has_text(&update, "slow"));
    assert!(has_text(&update, "Loading..."));
}

#[test]
fn ages_read_naturally() {
    let l = Locale::default();
    let day = 86400;
    assert_eq!(store::age_label(l, NOW, NOW), "Updated today");
    assert_eq!(store::age_label(l, NOW, NOW - day), "Updated yesterday");
    assert_eq!(
        store::age_label(l, NOW, NOW - 5 * day),
        "Updated 5 days ago"
    );
    assert_eq!(
        store::age_label(l, NOW, NOW - 21 * day),
        "Updated 3 weeks ago"
    );
    assert_eq!(
        store::age_label(l, NOW, NOW - 90 * day),
        "Updated 3 months ago"
    );
    assert_eq!(
        store::age_label(l, NOW, NOW - 800 * day),
        "Updated 2 years ago"
    );
}

/// Programs a plugin may run for good are listed in its Permissions view, each
/// with a Revoke button that asks the runtime to take the permission back.
#[test]
fn permissions_list_the_allowed_programs_with_a_revoke_button() {
    let ctx = context();
    let palette = Palette::dark();
    let mut plugin = info("@vmohammad/mpv");
    plugin.permissions = vec![crate::luna::Permission::RunPrograms];
    plugin.programs = vec!["/usr/bin/mpv".into(), "/usr/bin/vlc".into()];
    let mut out = Vec::new();
    let draw = |ctx: &egui::Context, events: Vec<egui::Event>, out: &mut Vec<Do>| {
        run(ctx, events, |ui| {
            extras(ui, &palette, Locale::default(), &plugin, out)
        })
    };
    let tree = draw(&ctx, vec![], &mut out);
    assert!(has_text(
        &tree,
        "Runs programs on your computer (asks you first)"
    ));
    assert!(has_text(&tree, "/usr/bin/mpv") && has_text(&tree, "/usr/bin/vlc"));
    // Revoke the second one.
    let revokes: Vec<NodeId> = tree
        .nodes
        .iter()
        .filter(|(_, n)| n.label() == Some("Revoke") && n.role() == Role::Button)
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(revokes.len(), 2);
    let second = *revokes
        .iter()
        .max_by(|a, b| {
            let y = |id: &NodeId| top(&tree.nodes.iter().find(|(i, _)| i == id).unwrap().1).0;
            y(a).partial_cmp(&y(b)).unwrap()
        })
        .unwrap();
    out.clear();
    draw(&ctx, vec![click(second)], &mut out);
    assert_eq!(
        out,
        vec![Do::RevokeProgram(
            "@vmohammad/mpv".into(),
            "/usr/bin/vlc".into()
        )]
    );
}

/// The other permissions a plugin was allowed for good (the TIDAL sign-in,
/// system-wide shortcuts, a program's pipe, saving TIDAL audio) are listed
/// in its Permissions view, each with a Revoke button for exactly that one.
#[test]
fn permissions_list_the_other_grants_with_a_revoke_button_each() {
    use crate::luna::Access;
    let ctx = context();
    let palette = Palette::dark();
    let mut plugin = info("@vmohammad/mpv");
    plugin.permissions = vec![crate::luna::Permission::ProgramPipes];
    let pipe = Access::Pipe {
        path: r"\\.\pipe\mpvserver-1".into(),
    };
    plugin.grants = vec![
        Access::Credentials,
        Access::GlobalShortcuts,
        pipe.clone(),
        Access::SaveAudio,
        Access::OpenApi,
    ];
    let mut out = Vec::new();
    let draw = |ctx: &egui::Context, events: Vec<egui::Event>, out: &mut Vec<Do>| {
        run(ctx, events, |ui| {
            extras(ui, &palette, Locale::default(), &plugin, out)
        })
    };
    let tree = draw(&ctx, vec![], &mut out);
    assert!(has_text(
        &tree,
        "Talks to another program over its own pipe or socket (asks you first)"
    ));
    for text in [
        "Uses your TIDAL sign-in",
        "Keyboard shortcuts across your whole computer",
        r"\\.\pipe\mpvserver-1",
        "Saves TIDAL songs as files",
        "Uses TIDAL's official API as you",
    ] {
        assert!(has_text(&tree, text), "{text}");
    }
    let mut revokes: Vec<(f64, NodeId)> = tree
        .nodes
        .iter()
        .filter(|(_, n)| n.label() == Some("Revoke") && n.role() == Role::Button)
        .map(|(id, n)| (top(n).0, *id))
        .collect();
    revokes.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    assert_eq!(revokes.len(), 5);
    // The third row is the pipe.
    out.clear();
    draw(&ctx, vec![click(revokes[2].1)], &mut out);
    assert_eq!(
        out,
        vec![Do::RevokePermission("@vmohammad/mpv".into(), pipe)]
    );
}

fn listed(url: &str, name: &str, author: &str) -> StorePlugin {
    StorePlugin {
        file: format!("{name}.mjs"),
        url: url.to_string(),
        name: Some(name.to_string()),
        version: Some("1.0.0".into()),
        description: None,
        author: Some(author.to_string()),
        author_url: None,
        author_avatar: None,
        homepage: None,
        hash: Some("h".into()),
        tags: vec![],
        installed: false,
    }
}

fn store_of(url: &str, plugins: Vec<StorePlugin>) -> StoreInfo {
    StoreInfo {
        url: url.to_string(),
        name: None,
        description: None,
        plugins,
        loading: false,
        error: None,
        author: None,
        author_url: None,
        author_avatar: None,
        homepage: None,
    }
}

/// The same plugin listed by several stores, by different addresses, or by a
/// fork under the same name, shows once in every list, from the source the
/// user installed it from, else the author's own store.
#[test]
fn a_plugin_listed_by_several_stores_shows_once() {
    let a = "https://github.com/Inrixia/luna-plugins/releases/download/latest";
    let mirror = "http://github.com/someone/mirror/releases/download/v1/";
    let fork = "https://github.com/forker/luna-plugins/releases/download/latest";
    let own = "https://github.com/CIoudGuy/TidaLuna-Plugins/releases/download/latest";
    let snapshot = |installed: Option<&str>| {
        let mut stores = vec![
            // A mirror first, then the author's store, then a fork, with the
            // same plugin reached through other addresses too.
            store_of(
                mirror,
                vec![
                    listed(
                        &format!("{mirror}Radiant.Lyrics"),
                        "Radiant Lyrics",
                        "Inrixia",
                    ),
                    listed(&format!("{mirror}Solo"), "Solo", "CIoudGuy"),
                ],
            ),
            store_of(
                a,
                vec![
                    listed(&format!("{a}/Radiant.Lyrics"), "Radiant Lyrics", "Inrixia"),
                    listed(
                        &format!("{}/Radiant.Lyrics/", a.to_uppercase()),
                        "radiant lyrics",
                        "Inrixia",
                    ),
                ],
            ),
            store_of(
                fork,
                vec![listed(
                    &format!("{fork}/Radiant.Lyrics"),
                    "Radiant Lyrics",
                    "Inrixia",
                )],
            ),
            store_of(
                own,
                vec![listed(
                    "https://raw.githubusercontent.com/CIoudGuy/TidaLuna-Plugins/main/Solo.mjs",
                    "Solo",
                    "CIoudGuy",
                )],
            ),
        ];
        let mut snap = LunaSnapshot::default();
        if let Some(url) = installed {
            let mut p = info("Radiant Lyrics");
            p.url = url.to_string();
            snap.plugins.push(p);
            for s in &mut stores {
                for p in &mut s.plugins {
                    p.installed = p.name.as_deref() == Some("Radiant Lyrics");
                }
            }
        }
        snap.stores = stores;
        snap
    };
    let index = Index::default();
    for sort in [
        store::Sort::Updated,
        store::Sort::Name,
        store::Sort::Popular,
    ] {
        for query in ["", "lyrics", "solo"] {
            let snap = snapshot(None);
            let view = store::view_for_tests(&snap, &index, query, sort, NOW);
            let all = names(&snap, &view.all);
            let mut sorted: Vec<String> = all.iter().map(|n| n.to_lowercase()).collect();
            sorted.sort();
            sorted.dedup();
            assert_eq!(all.len(), sorted.len(), "{sort:?} {query:?}: {all:?}");
            assert_eq!(
                all.len(),
                if query.is_empty() { 2 } else { 1 },
                "{sort:?} {query:?}: {all:?}"
            );
        }
    }
    // The author's own store wins over the mirror and the fork (Solo: the
    // maintainer's store, though listed last, is the author's).
    let snap = snapshot(None);
    let view = store::view_for_tests(&snap, &index, "", store::Sort::Name, NOW);
    let url_of = |name: &str| {
        let &(s, p) = view
            .all
            .iter()
            .find(|&&(s, p)| snap.stores[s].plugins[p].name.as_deref() == Some(name))
            .unwrap();
        snap.stores[s].plugins[p].url.clone()
    };
    assert!(
        url_of("Radiant Lyrics").to_lowercase().contains("inrixia"),
        "{}",
        url_of("Radiant Lyrics")
    );
    assert!(url_of("Solo").contains("CIoudGuy"), "{}", url_of("Solo"));
    // What the user installed from wins over the author.
    let fork_url = format!("{fork}/Radiant.Lyrics");
    let snap = snapshot(Some(&fork_url));
    let view = store::view_for_tests(&snap, &index, "lyrics", store::Sort::Name, NOW);
    assert_eq!(view.all.len(), 1);
    let (s, p) = view.all[0];
    assert_eq!(snap.stores[s].plugins[p].url, fork_url);
    // The New shelf never repeats it either.
    let mut dates = std::collections::HashMap::new();
    for st in &snap.stores {
        for p in &st.plugins {
            dates.insert(
                p.url.clone(),
                crate::plugins::store_index::PluginDates {
                    added: Some(NOW - 86400),
                    updated: Some(NOW - 86400),
                    ..crate::plugins::store_index::PluginDates::default()
                },
            );
        }
    }
    let index = Index {
        plugins: dates,
        ..Index::default()
    };
    let view = store::view_for_tests(&snap, &index, "", store::Sort::Updated, NOW);
    for shelf in [&view.new, &view.all] {
        let shelf = names(&snap, shelf);
        assert!(
            shelf.iter().filter(|n| *n == "Radiant Lyrics").count() <= 1,
            "{shelf:?}"
        );
    }
}

const INRIXIA_STORE: &str = "https://github.com/Inrixia/TidaLuna-Plugins/releases/download/latest";

/// Clicking who made a plugin opens their Creator Profile drawer (which
/// exposes their GitHub profile link when verified), on both Store and Plugins tabs.
#[test]
fn the_author_opens_their_github_profile() {
    let ctx = context();
    let url = "https://github.com/Foukapik/TidaLuna-Plugins/releases/download/latest";
    let mut listed = store_plugin("Lyrics.mjs", false);
    listed.url = format!("{url}/Lyrics");
    listed.author = Some("Foukapik".into());
    let mut installed = info("Volume");
    installed.url = format!("{url}/Volume");
    installed.author = Some("Foukapik".into());
    let snapshot = LunaSnapshot {
        stores: vec![store(url, "Store A", vec![listed])],
        plugins: vec![installed],
        ..LunaSnapshot::default()
    };
    let profile = vec![Do::OpenUrl("https://github.com/Foukapik".into())];
    for tab in [Tab::Store, Tab::Plugins] {
        let mut page = PageState {
            tab,
            ..PageState::default()
        };
        page_frame(&ctx, &snapshot, &mut page, vec![]);
        let actions = press(&ctx, &snapshot, &mut page, "Foukapik", Role::Link);
        assert!(actions.is_empty(), "{tab:?}: opens Creator Profile drawer");
        assert_eq!(
            page.drawer_creator,
            Some(author::AuthorId::GitHub("foukapik".into())),
            "{tab:?}"
        );
        assert_eq!(
            press(&ctx, &snapshot, &mut page, "GitHub", Role::Link),
            profile,
            "{tab:?}: GitHub pill in Creator Profile emits OpenUrl"
        );
    }
}

/// CoverTheme is Nick Oates's, in Inrixia's store: its author is not
/// Inrixia, so Nick Oates's Creator Profile has NO GitHub link to Inrixia.
/// With an explicit link in its package, the Creator Profile exposes that link.
#[test]
fn an_author_other_than_the_stores_owner_is_not_linked_to_the_owner() {
    let ctx = context();
    let mut listed = store_plugin("CoverTheme.mjs", false);
    listed.url = format!("{INRIXIA_STORE}/CoverTheme");
    listed.author = Some("Nick Oates".into());
    let mut installed = info("CoverTheme");
    installed.url = format!("{INRIXIA_STORE}/CoverTheme");
    installed.author = Some("Nick Oates".into());
    let mut snapshot = LunaSnapshot {
        stores: vec![store(INRIXIA_STORE, "Inrixia", vec![listed])],
        plugins: vec![installed],
        ..LunaSnapshot::default()
    };
    for tab in [Tab::Store, Tab::Plugins] {
        let mut page = PageState {
            tab,
            ..PageState::default()
        };
        let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
        assert!(
            has_text(&update, "Nick Oates"),
            "{tab:?}: the name is shown"
        );
        press(&ctx, &snapshot, &mut page, "Nick Oates", Role::Link);
        assert_eq!(
            page.drawer_creator,
            Some(author::AuthorId::Name("nickoates".into())),
            "{tab:?}: never attributed to Inrixia"
        );
        let (drawer_tree, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
        assert_eq!(
            find_opt(&drawer_tree, "GitHub", Role::Link),
            None,
            "{tab:?}: no false GitHub link to Inrixia"
        );
    }
    let nick = "https://github.com/NickOates";
    snapshot.stores[0].plugins[0].author_url = Some(nick.into());
    snapshot.plugins[0].author_url = Some(nick.into());
    for tab in [Tab::Store, Tab::Plugins] {
        let mut page = PageState {
            tab,
            ..PageState::default()
        };
        press(&ctx, &snapshot, &mut page, "Nick Oates", Role::Link);
        assert_eq!(
            page.drawer_creator,
            Some(author::AuthorId::GitHub("nickoates".into())),
            "{tab:?}"
        );
        assert_eq!(
            press(&ctx, &snapshot, &mut page, "GitHub", Role::Link),
            vec![Do::OpenUrl(nick.into())],
            "{tab:?}"
        );
    }
}

/// A theme's author on its catalogue card and on the installed theme opens
/// their Creator Profile drawer, exposing a GitHub link only when verified
/// (never falsely linking to a repo owner for another author's theme).
#[test]
fn theme_authors_are_links() {
    let ctx = context();
    let mocha = "https://raw.githubusercontent.com/DavidHiFi/MochaTidal/HEAD/MochaTidal.css";
    let cover = "https://raw.githubusercontent.com/Inrixia/TidaLuna-Plugins/HEAD/cover.css";
    let theme = |url: &str, name: &str, author: &str| store_index::CatalogTheme {
        url: url.into(),
        name: name.into(),
        author: author.into(),
        updated: Some(NOW - 86400),
        stars: 5,
        ..store_index::CatalogTheme::default()
    };
    let mut index = Index {
        themes: vec![
            theme(mocha, "Mocha Blue", "DavidHiFi"),
            theme(cover, "Cover", "Nick Oates"),
        ],
        ..Index::default()
    };
    let index_of = |index: &Index| Arc::new(index.clone());
    let snapshot = LunaSnapshot::default();
    let shown = |index: &Index, page: &mut PageState| {
        page_frame_with(
            &ctx,
            &Palette::dark(),
            &snapshot,
            &index_of(index),
            page,
            vec![],
        )
        .0
    };

    // Non-catalog theme by Nick Oates in Inrixia's repo: NO GitHub link to Inrixia.
    let mut page = PageState {
        tab: Tab::Themes,
        ..PageState::default()
    };
    let update = shown(&index, &mut page);
    let nick_id = find(&update, "Nick Oates", Role::Link);
    page_frame_with(
        &ctx,
        &Palette::dark(),
        &snapshot,
        &index_of(&index),
        &mut page,
        vec![click(nick_id)],
    );
    assert_eq!(
        page.drawer_creator,
        Some(author::AuthorId::Name("nickoates".into()))
    );
    let drawer_tree = shown(&index, &mut page);
    assert_eq!(find_opt(&drawer_tree, "GitHub", Role::Link), None);

    // Verified author DavidHiFi: Creator Profile exposes GitHub link.
    let mut page = PageState {
        tab: Tab::Themes,
        ..PageState::default()
    };
    let update = shown(&index, &mut page);
    let id = find(&update, "DavidHiFi", Role::Link);
    page_frame_with(
        &ctx,
        &Palette::dark(),
        &snapshot,
        &index_of(&index),
        &mut page,
        vec![click(id)],
    );
    let drawer_tree = shown(&index, &mut page);
    let gh = find(&drawer_tree, "GitHub", Role::Link);
    let clicked = page_frame_with(
        &ctx,
        &Palette::dark(),
        &snapshot,
        &index_of(&index),
        &mut page,
        vec![click(gh)],
    )
    .1;
    assert_eq!(
        clicked,
        vec![Do::OpenUrl("https://github.com/DavidHiFi".into())]
    );

    // The theme's own link wins, and is exposed in the Creator Profile.
    index.themes[1].author_url = Some("https://github.com/NickOates".into());
    let mut page = PageState {
        tab: Tab::Themes,
        ..PageState::default()
    };
    let update = shown(&index, &mut page);
    let id = find(&update, "Nick Oates", Role::Link);
    page_frame_with(
        &ctx,
        &Palette::dark(),
        &snapshot,
        &index_of(&index),
        &mut page,
        vec![click(id)],
    );
    let drawer_tree = shown(&index, &mut page);
    let gh = find(&drawer_tree, "GitHub", Role::Link);
    let clicked = page_frame_with(
        &ctx,
        &Palette::dark(),
        &snapshot,
        &index_of(&index),
        &mut page,
        vec![click(gh)],
    )
    .1;
    assert_eq!(
        clicked,
        vec![Do::OpenUrl("https://github.com/NickOates".into())]
    );

    // An installed theme: its CSS names Nick Oates, hosted in Inrixia's repo.
    let snapshot = LunaSnapshot {
        themes: vec![ThemeInfo {
            url: cover.into(),
            author: Some("Nick Oates".into()),
            ..ThemeInfo::default()
        }],
        ..LunaSnapshot::default()
    };
    let mut page = PageState {
        tab: Tab::Themes,
        ..PageState::default()
    };
    let none = Index::default();
    let update = page_frame_with(
        &ctx,
        &Palette::dark(),
        &snapshot,
        &Arc::new(none.clone()),
        &mut page,
        vec![],
    )
    .0;
    assert!(has_text(&update, "Nick Oates"));
    let nid = find(&update, "Nick Oates", Role::Link);
    page_frame_with(
        &ctx,
        &Palette::dark(),
        &snapshot,
        &Arc::new(none.clone()),
        &mut page,
        vec![click(nid)],
    );
    assert_eq!(
        page.drawer_creator,
        Some(author::AuthorId::Name("nickoates".into()))
    );
    let drawer_tree = page_frame_with(
        &ctx,
        &Palette::dark(),
        &snapshot,
        &Arc::new(none),
        &mut page,
        vec![],
    )
    .0;
    assert_eq!(find_opt(&drawer_tree, "GitHub", Role::Link), None);
}

/// Which link and which picture an author gets.
#[test]
fn an_author_gets_their_own_link_and_picture() {
    let source = format!("{INRIXIA_STORE}/CoverTheme");
    let none = AuthorRef::default();
    // Not the owner, nothing given: plain text, the letter.
    assert_eq!(author_ref(Some("Nick Oates"), None, None, &source), none);
    assert_eq!(
        author_ref(None, Some("https://github.com/x"), None, &source),
        none
    );
    // The owner by another spelling: their profile and picture.
    let owner = AuthorRef {
        link: Some("https://github.com/Inrixia".into()),
        avatar: Some("https://github.com/Inrixia.png?size=80".into()),
    };
    for name in ["Inrixia", "inrixia", "@Inrixia", "Inr ixia"] {
        assert_eq!(author_ref(Some(name), None, None, &source), owner, "{name}");
    }
    let dashed = "https://raw.githubusercontent.com/aya-zzz-zzz/cottoncandy/HEAD/c.css";
    assert_eq!(
        author_ref(Some("Aya_ZZZ zzz"), None, None, dashed)
            .link
            .as_deref(),
        Some("https://github.com/aya-zzz-zzz")
    );
    // The link the package gives, and the picture of the account it names.
    let given = author_ref(
        Some("Nick Oates"),
        Some("https://github.com/NickOates"),
        None,
        &source,
    );
    assert_eq!(given.link.as_deref(), Some("https://github.com/NickOates"));
    assert_eq!(
        given.avatar.as_deref(),
        Some("https://github.com/NickOates.png?size=80")
    );
    // The picture the package gives wins.
    let pic = "https://avatars.githubusercontent.com/u/1?v=4";
    let both = author_ref(
        Some("Nick Oates"),
        Some("https://github.com/NickOates"),
        Some(pic),
        &source,
    );
    assert_eq!(both.avatar.as_deref(), Some(pic));
    // A link elsewhere is kept, but names no GitHub account to take a picture of.
    let site = author_ref(
        Some("Nick Oates"),
        Some("https://nick.example/"),
        None,
        &source,
    );
    assert_eq!(site.link.as_deref(), Some("https://nick.example/"));
    assert_eq!(site.avatar, None);
    // A development server belongs to no account.
    assert_eq!(
        author_ref(Some("Inrixia"), None, None, "http://127.0.0.1:3000/x"),
        none
    );
}

/// A package's `author` is a name or `{ name, url, avatarUrl }`; only an
/// `https` link is kept, and a picture only from GitHub.
#[test]
fn a_package_author_is_read_with_its_link_and_picture() {
    use crate::luna::author;
    let kisakay = author::parse(&json!({
        "name": "Kisakay",
        "url": "https://github.com/Kisakay",
        "avatarUrl": "https://github.com/Kisakay.png",
    }));
    assert_eq!(kisakay.name.as_deref(), Some("Kisakay"));
    assert_eq!(kisakay.url.as_deref(), Some("https://github.com/Kisakay"));
    assert_eq!(
        kisakay.avatar.as_deref(),
        Some("https://github.com/Kisakay.png?size=80")
    );
    assert_eq!(
        author::parse(&json!("Someone")).name.as_deref(),
        Some("Someone")
    );
    let odd = author::parse(&json!({
        "name": "X",
        "url": "http://example.com",
        "avatarUrl": "https://tracker.example/pixel.png",
    }));
    assert_eq!((odd.url, odd.avatar), (None, None));
    for bad in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "https://u:p@github.com/x",
        "not a url",
    ] {
        assert_eq!(author::https_url(bad), None, "{bad}");
    }
    // A size already asked for is left alone; GitHub's own `?v=4` is no size.
    assert_eq!(
        author::avatar_url("https://avatars.githubusercontent.com/u/1?v=4&s=200").as_deref(),
        Some("https://avatars.githubusercontent.com/u/1?v=4&s=200")
    );
    assert_eq!(
        author::avatar_url("https://avatars.githubusercontent.com/u/1?v=4").as_deref(),
        Some("https://avatars.githubusercontent.com/u/1?v=4&s=80")
    );
    assert_eq!(
        author::avatar_url("https://avatars.githubusercontent.com/u/1").as_deref(),
        Some("https://avatars.githubusercontent.com/u/1?s=80")
    );
    assert_eq!(
        author::github_login("https://github.com/Kisakay").as_deref(),
        Some("Kisakay")
    );
    assert_eq!(
        author::github_login("https://github.com/Kisakay/repo"),
        None
    );
    assert_eq!(author::github_login("https://example.com/Kisakay"), None);
}

/// A description cut short on a store card shows in full in a tooltip when
/// the pointer rests on it.
#[test]
fn a_cut_description_shows_in_full_on_hover() {
    let ctx = context();
    ctx.all_styles_mut(|s| s.interaction.tooltip_delay = 0.0);
    let long = "Adds a button to the bottom bar to go to the lyrics tab, \
                with options for where it sits, how it looks, which key opens it, \
                and what happens when no lyrics are found for the playing song.";
    let mut plugin = store_plugin("Lyrics.mjs", false);
    plugin.description = Some(long.into());
    let snapshot = LunaSnapshot {
        stores: vec![store("https://a", "Store A", vec![plugin])],
        ..LunaSnapshot::default()
    };
    let mut page = PageState {
        tab: Tab::Store,
        ..PageState::default()
    };
    let shown_whole = |tree: &TreeUpdate| {
        tree.nodes
            .iter()
            .any(|(_, n)| n.label().or(n.value()) == Some(long))
    };
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(!shown_whole(&update), "cut on the card");
    let card = update
        .nodes
        .iter()
        .find(|(_, n)| {
            n.label()
                .or(n.value())
                .is_some_and(|l| l.starts_with("Lyrics,"))
        })
        .and_then(|(_, n)| n.bounds())
        .unwrap_or_else(|| panic!("the card: {:?}", texts(&update)));
    let over = egui::pos2(card.x0 as f32 + 30.0, card.y0 as f32 + 44.0);
    let mut seen = false;
    for _ in 0..4 {
        let (update, _) = page_frame(
            &ctx,
            &snapshot,
            &mut page,
            vec![egui::Event::PointerMoved(over)],
        );
        seen |= shown_whole(&update);
    }
    assert!(seen, "the whole description on hover");
}

/// A card's date and star count beside its Install button: one line
/// when they fit, else one per line, never cut to "129K …" (7.10.1).
#[test]
fn card_facts_go_on_two_lines_rather_than_being_cut() {
    let facts = vec!["Updated 6 months ago".to_string(), "1.2K stars".to_string()];
    let wide = store::fact_lines(&facts, |_| true);
    assert_eq!(wide, ["Updated 6 months ago  ·  1.2K stars"]);
    let narrow = store::fact_lines(&facts, |text| text.len() <= 20);
    assert_eq!(narrow, facts, "each fact whole, on its own line");
    let one = store::fact_lines(&facts[..1], |_| false);
    assert_eq!(one, ["Updated 6 months ago"]);
}

#[test]
fn counts_and_dates_read_compactly_in_the_users_language() {
    let en = Locale::English;
    assert_eq!(store::count_text(en, 12_400), "12.4K");
    assert_eq!(store::count_text(Locale::German, 12_400), "12,4K");
    assert_eq!(store::count_text(Locale::French, 950), "950");
    assert_eq!(store::stars_label(en, 1_250).as_deref(), Some("1.2K stars"));
    assert_eq!(store::stars_label(en, 0), None);
}
/// Adding a theme from the collapsible URL field switches to My Themes, shows
/// the card immediately (named from its URL while loading), and fills in its
/// real name smoothly without duplicating or jumping once the runtime loads it.
#[test]
fn an_added_theme_grows_in_and_fills_in_without_a_jump() {
    let ctx = context();
    let dark = Palette::dark();
    let index = Arc::new(Index::default());
    let mut snapshot = LunaSnapshot::default();
    let mut page = PageState {
        tab: Tab::Themes,
        ..PageState::default()
    };
    let url = "https://example.com/themes/rose-pine.css";
    let frame_at = |t: f64, snapshot: &LunaSnapshot, page: &mut PageState| {
        let mut out = Vec::new();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 3000.0),
                )),
                time: Some(t),
                predicted_dt: 1.0 / 60.0,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    out = draw(ui, &dark, Locale::default(), snapshot, &index, NOW, page);
                });
            },
        );
        output.textures_delta.clear();
        (output.platform_output.accesskit_update.unwrap(), out)
    };
    frame_at(0.0, &snapshot, &mut page);
    page.install.value = url.into();
    page.install.changed_at = Some(-1.0);
    let (_, out) = frame_at(1.0 / 60.0, &snapshot, &mut page);
    assert!(out.contains(&Do::InstallTheme(url.into())), "{out:?}");
    assert_eq!(page.themes_sub, store::ThemesSubTab::MyThemes);

    let mut t = 2.0 / 60.0;
    let (update2, _) = frame_at(t, &snapshot, &mut page);
    assert!(
        has_text(&update2, "Rose Pine"),
        "the card shows at once: {:?}",
        texts(&update2)
    );
    let initial_y = card_y(&update2, "Rose Pine");

    // The runtime lists it, loading, then loaded with its own name without jumping or duplicating.
    snapshot.themes.push(ThemeInfo {
        url: url.into(),
        enabled: true,
        loading: true,
        ..ThemeInfo::default()
    });
    snapshot.version += 1;
    for _ in 0..5 {
        t += 1.0 / 60.0;
        let (u, _) = frame_at(t, &snapshot, &mut page);
        assert!(has_text(&u, "Rose Pine"));
        assert!((card_y(&u, "Rose Pine") - initial_y).abs() < 1.0, "no jump");
    }
    snapshot.themes[0].loading = false;
    snapshot.themes[0].name = Some("Rose Pine Dawn".into());
    snapshot.version += 1;
    for _ in 0..5 {
        t += 1.0 / 60.0;
        let (u, _) = frame_at(t, &snapshot, &mut page);
        assert!(has_text(&u, "Rose Pine Dawn"));
        assert!(
            (card_y(&u, "Rose Pine Dawn") - initial_y).abs() < 1.0,
            "no jump"
        );
        let cards = u
            .nodes
            .iter()
            .filter(|(_, n)| {
                n.role() == Role::Button
                    && n.label().is_some_and(|l| l.starts_with("Rose Pine Dawn,"))
            })
            .count();
        assert_eq!(cards, 1, "one card");
    }
}

/// GitHub-hosted plugins and themes expose "Open repository" in their overflow
/// menu (instead of a cluttered card button), and dev servers expose none.
#[test]
fn rate_opens_the_repository_on_github() {
    assert_eq!(
        repo_link("https://github.com/Foukapik/TidaLuna-Plugins/releases/download/latest/x"),
        Some("https://github.com/Foukapik/TidaLuna-Plugins".into())
    );
    assert_eq!(
        repo_link("https://raw.githubusercontent.com/pernydev/tidal-catppuccin/HEAD/mocha.css"),
        Some("https://github.com/pernydev/tidal-catppuccin".into())
    );
    assert_eq!(repo_link("https://github.com/owner"), None);
    assert_eq!(repo_link("http://127.0.0.1:3000/x"), None);
    assert_eq!(repo_link("https://example.com/a/b"), None);

    let ctx = context();
    let url = "https://github.com/Foukapik/TidaLuna-Plugins/releases/download/latest";
    let repo = vec![Do::OpenUrl(
        "https://github.com/Foukapik/TidaLuna-Plugins".into(),
    )];
    let mut listed = store_plugin("Volume.mjs", true);
    listed.url = format!("{url}/Volume");
    let mut installed = info("Volume");
    installed.url = format!("{url}/Volume");
    let snapshot = LunaSnapshot {
        stores: vec![store(url, "Store A", vec![listed])],
        plugins: vec![installed],
        ..LunaSnapshot::default()
    };
    for (tab, menu_btn) in [
        (Tab::Plugins, "More actions for Volume"),
        (Tab::Store, "Actions for Volume"),
    ] {
        let mut page = PageState {
            tab,
            ..PageState::default()
        };
        press(&ctx, &snapshot, &mut page, menu_btn, Role::Button);
        assert_eq!(
            press(&ctx, &snapshot, &mut page, "Open repository", Role::Button),
            repo,
            "{tab:?}"
        );
    }

    // A development server has no repository link in its menu.
    let mut dev = info("Local");
    dev.url = "http://127.0.0.1:3000/Local".into();
    let snapshot = LunaSnapshot {
        plugins: vec![dev],
        ..LunaSnapshot::default()
    };
    let mut page = PageState::default();
    press(
        &ctx,
        &snapshot,
        &mut page,
        "More actions for Local",
        Role::Button,
    );
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(find_opt(&update, "Open repository", Role::Button).is_none());
}

/// The cards show compact repository star counts, never download counts, and
/// the Themes tab has no Updated shelf however long the catalogue is.
#[test]
fn cards_show_stars_not_downloads_and_themes_have_no_updated_shelf() {
    let (snapshot, mut index) = fixture::sample(NOW);
    for i in 0..14 {
        index.themes.push(store_index::CatalogTheme {
            url: format!("https://raw.githubusercontent.com/o/t{i}/HEAD/t{i}.css"),
            name: format!("Extra {i}"),
            updated: Some(NOW - 86400),
            stars: 5,
            ..store_index::CatalogTheme::default()
        });
    }
    let index = Arc::new(index);
    let ctx = context();
    let dark = Palette::dark();
    for tab in [Tab::Store, Tab::Themes] {
        let mut page = PageState {
            tab,
            ..PageState::default()
        };
        let (update, _) = page_frame_with(&ctx, &dark, &snapshot, &index, &mut page, vec![]);
        let said = texts(&update);
        assert!(said.iter().any(|t| t.contains("★ ")), "{tab:?}: {said:?}");
        assert!(
            !said.iter().any(|t| t.to_lowercase().contains("download")),
            "{tab:?}: {said:?}"
        );
        assert!(
            !update
                .nodes
                .iter()
                .any(|(_, n)| n.role() == Role::Label && n.label() == Some("Updated")),
            "{tab:?}: unexpected Updated section heading"
        );
    }
}

/// Switching between `All` and `New` Store sub-tabs renders the same plugin
/// cleanly once per view without duplicate or clashing widget ids.
#[test]
fn a_plugin_on_the_new_shelf_and_in_all_has_distinct_widget_ids() {
    let ctx = context();
    let url = "https://github.com/Foukapik/TidaLuna-Plugins/releases/download/latest";
    let mut listed = store_plugin("Lyrics.mjs", false);
    listed.url = format!("{url}/Lyrics");
    listed.author = Some("Foukapik".into());
    let snapshot = LunaSnapshot {
        stores: vec![store(url, "Store A", vec![listed.clone()])],
        ..LunaSnapshot::default()
    };
    let index = Arc::new(Index {
        plugins: std::collections::HashMap::from([(
            listed.url.clone(),
            crate::plugins::store_index::PluginDates {
                added: Some(NOW - 86400),
                updated: Some(NOW - 86400),
                ..crate::plugins::store_index::PluginDates::default()
            },
        )]),
        ..Index::default()
    });
    let mut page = PageState {
        tab: Tab::Store,
        ..PageState::default()
    };
    let (all_tree, _) =
        page_frame_with(&ctx, &Palette::dark(), &snapshot, &index, &mut page, vec![]);
    let all_ids: Vec<_> = all_tree
        .nodes
        .iter()
        .filter(|(_, n)| n.label() == Some("Foukapik") && n.role() == Role::Link)
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(all_ids.len(), 1);

    page.store_sub = store::StoreSubTab::New;
    let (new_tree, _) =
        page_frame_with(&ctx, &Palette::dark(), &snapshot, &index, &mut page, vec![]);
    let new_ids: Vec<_> = new_tree
        .nodes
        .iter()
        .filter(|(_, n)| n.label() == Some("Foukapik") && n.role() == Role::Link)
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(new_ids.len(), 1);
}

/// A plugin's empty text field shows as a box on its card. Its default
/// fill was the card's own colour, with no outline, so AltPlay's empty
/// Jellyfin sign-in fields could not be seen at all. Empty, it shows its
/// title inside, as TidaLuna's does.
#[test]
fn an_empty_text_setting_shows_its_box_on_the_card() {
    for palette in [Palette::dark(), Palette::light()] {
        let ctx = context();
        theme::apply(&ctx, &palette);
        let node = SettingsNode::Text {
            id: "r.0.4".into(),
            meta: SettingsMeta {
                title: Some("Username".into()),
                ..SettingsMeta::default()
            },
            value: String::new(),
            secure: false,
            multiline: None,
            placeholder: None,
            heard: 0,
        };
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 400.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    // On a plugin's card, as on the Plugins page.
                    Frame::new().fill(palette.surface).show(ui, |ui| {
                        settings_tree(
                            ui,
                            &palette,
                            Locale::default(),
                            "AltPlay",
                            &node,
                            &mut Vec::new(),
                            &mut Vec::new(),
                        );
                    });
                });
            },
        );
        output.textures_delta.clear();
        let field = output
            .platform_output
            .accesskit_update
            .unwrap()
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::TextInput)
            .and_then(|(_, n)| n.bounds())
            .expect("a text field");
        let center = egui::pos2(
            ((field.x0 + field.x1) / 2.0) as f32,
            ((field.y0 + field.y1) / 2.0) as f32,
        );
        let boxes: Vec<Color32> = output
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Rect(r) if r.rect.contains(center) && r.rect.height() < 60.0 => {
                    Some(r.fill)
                }
                _ => None,
            })
            .collect();
        assert!(
            boxes
                .iter()
                .any(|fill| fill.a() > 0 && *fill != palette.surface),
            "dark {}: field boxes {boxes:?} on a {:?} card",
            palette.dark,
            palette.surface
        );
        // The empty field shows its row title on the card without duplicating
        // the title as fake placeholder text inside the input box.
        let field_rect = egui::Rect::from_min_max(
            egui::pos2(field.x0 as f32, field.y0 as f32),
            egui::pos2(field.x1 as f32, field.y1 as f32),
        );
        assert!(
            output.shapes.iter().any(|c| matches!(
                &c.shape,
                egui::Shape::Text(t) if t.galley.text() == "Username"
                    && !field_rect.contains(t.pos)
            )),
            "the title beside/above the empty field"
        );
    }
}

/// Every row of a plugin's settings has its line and spacing above it:
/// a text field, number or choice right after a switch had neither
/// (AltPlay's "Jellyfin server URL" sat tight under its last switch).
#[test]
fn every_setting_row_gets_its_spacing() {
    let ctx = context();
    let meta = |title: &str| SettingsMeta {
        title: Some(title.into()),
        ..SettingsMeta::default()
    };
    let switch = |id: &str, title: &str| SettingsNode::Switch {
        id: id.into(),
        meta: meta(title),
        checked: false,
    };
    let node = SettingsNode::Group {
        meta: SettingsMeta::default(),
        children: vec![
            switch("a", "First switch"),
            switch("b", "Second switch"),
            SettingsNode::Text {
                id: "c".into(),
                meta: meta("Server"),
                value: String::new(),
                secure: false,
                multiline: None,
                placeholder: None,
                heard: 0,
            },
            SettingsNode::Number {
                id: "d".into(),
                meta: meta("Port"),
                value: 1.0,
                min: None,
                max: None,
                step: None,
                slider: None,
            },
            switch("e", "Third switch"),
        ],
    };
    frame(&ctx, &node, vec![]);
    let (update, _) = frame(&ctx, &node, vec![]);
    let y: Vec<f64> = [
        "First switch",
        "Second switch",
        "Server",
        "Port",
        "Third switch",
    ]
    .iter()
    .map(|t| pos_of(&update, t).0)
    .collect();
    let gaps: Vec<f64> = y.windows(2).map(|w| w[1] - w[0]).collect();
    // A row's title, then the row's padding, its line and the next
    // row's padding (16 + 1 + 16) before the next title.
    assert!(
        gaps.iter().all(|gap| *gap > 16.0 + 1.0 + 16.0 + 14.0),
        "row spacing {gaps:?}"
    );
}

/// How soon the window asks to be drawn again after one frame of the page,
/// `None` when it waits for something to happen.
fn repaint_after(index: &Arc<Index>, tab: Tab) -> Option<std::time::Duration> {
    let (snapshot, _) = fixture::sample(NOW);
    let ctx = context();
    let dark = Palette::dark();
    let mut page = PageState {
        tab,
        ..PageState::default()
    };
    // The first frames settle the layout; the one after is the page at rest.
    let mut delay = std::time::Duration::ZERO;
    for _ in 0..4 {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 3000.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    draw(
                        ui,
                        &dark,
                        Locale::default(),
                        &snapshot,
                        index,
                        NOW,
                        &mut page,
                    );
                });
            },
        );
        output.textures_delta.clear();
        delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    }
    (delay < std::time::Duration::from_secs(60)).then_some(delay)
}

/// With no catalogue to show and none on its way (offline, or GitHub's
/// hourly limit spent), the Themes tab asked for a pass every 500 ms for as
/// long as it was open. Only a catalogue being fetched is waited for.
#[test]
fn the_themes_tab_without_a_catalogue_idles_unless_one_is_loading() {
    let none = Arc::new(Index::default());
    assert_eq!(repaint_after(&none, Tab::Themes), None);
    let loading = Arc::new(Index {
        loading: true,
        ..Index::default()
    });
    assert!(repaint_after(&loading, Tab::Themes).is_some());
    let (_, sample) = fixture::sample(NOW);
    assert_eq!(repaint_after(&Arc::new(sample), Tab::Themes), None);
}

/// A `position: fixed` card in a plugin's settings (colorama-lyrics' colour
/// picker) is drawn at the window's centre, as in a browser, and its
/// controls work; it is not a row of the list.
#[test]
fn a_fixed_card_in_a_plugins_settings_is_drawn_over_the_window_centre() {
    let ctx = context();
    let node = SettingsNode::Group {
        meta: SettingsMeta::default(),
        children: vec![
            SettingsNode::Button {
                id: "scrim".into(),
                meta: SettingsMeta {
                    scrim: Some(true),
                    ..SettingsMeta::default()
                },
                label: "Close picker".into(),
            },
            SettingsNode::Group {
                meta: SettingsMeta {
                    overlay: Some(true),
                    ..SettingsMeta::default()
                },
                children: vec![SettingsNode::Button {
                    id: "red".into(),
                    meta: SettingsMeta::default(),
                    label: "Red".into(),
                }],
            },
        ],
    };
    frame(&ctx, &node, vec![]);
    let (update, _) = frame(&ctx, &node, vec![]);
    let red = find(&update, "Red", Role::Button);
    let b = update
        .nodes
        .iter()
        .find(|(id, _)| *id == red)
        .and_then(|(_, n)| n.bounds())
        .unwrap();
    let (cx, cy) = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
    assert!(
        (cx - 500.0).abs() < 200.0 && (cy - 1500.0).abs() < 300.0,
        "the card sits at ({cx}, {cy}), not over the window's centre"
    );
    let (_, changes) = frame(&ctx, &node, vec![click(red)]);
    assert_eq!(changes, vec![("red".to_string(), SettingValue::Click)]);
}

#[test]
fn a_store_card_shows_the_compat_pill_only_for_the_listed_plugin() {
    let mut snapshot = LunaSnapshot::default();
    fixture::add_compat_stores(&mut snapshot);
    let index = Arc::new(Index::default());
    let ctx = context();
    for palette in [Palette::dark(), Palette::light()] {
        let mut page = PageState {
            tab: Tab::Store,
            ..PageState::default()
        };
        let (update, _) = page_frame_with(&ctx, &palette, &snapshot, &index, &mut page, vec![]);
        let all = texts(&update);
        let said = |label: &str| all.iter().filter(|t| t.starts_with(label)).count();
        // discord-utils (needs a permission) and Themer from Inrixia (partly):
        // one pill each, with its reason. Avatar from another store, and
        // plugins that work (including lyrics-everywhere), have none.
        assert_eq!(said("Needs your permission: "), 1, "{all:?}");
        assert_eq!(said("Not supported: "), 0, "{all:?}");
        assert_eq!(said("Partly supported: "), 1, "{all:?}");
        assert!(has_text(&update, "Monaco editor window"));
        assert!(has_text(&update, "sends your TIDAL sign-in"));
        assert!(has_text(&update, "Avatar"));
        assert!(!all.iter().any(|t| t.contains("Gravatar")));
    }
}

#[test]
fn an_installed_plugin_row_shows_the_pill_and_its_reason() {
    let mut snapshot = LunaSnapshot::default();
    fixture::add_compat_stores(&mut snapshot);
    let listed = snapshot.stores[0].plugins[0].clone();
    let works = snapshot.stores[0].plugins[2].clone();
    let listed_name = listed.name.clone().unwrap();
    snapshot.plugins = vec![
        fixture::installed(&listed, false),
        fixture::installed(&works, false),
    ];
    let ctx = context();
    let mut page = PageState::default();
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    let all = texts(&update);
    assert_eq!(
        all.iter()
            .filter(|t| t.starts_with("Needs your permission: "))
            .count(),
        1,
        "{all:?}"
    );
    assert!(!all.iter().any(|t| t.starts_with("Partly supported")));
    // Opening the plugin's slide-over drawer renders the full compatibility banner.
    page.drawer_plugin = Some(listed_name);
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(has_text(&update, "It sends your TIDAL sign-in"));
}

/// A plugin's large download (an AI model) shows how far it got, with the
/// file's name.
#[test]
fn a_large_download_shows_how_far_it_got() {
    let d = crate::luna::downloads::Progress {
        plugin: "@visiuun/3d-cover".into(),
        url: "https://huggingface.co/onnx-community/depth-anything-v2-base/resolve/main/onnx/model.onnx?download=true".into(),
        received: 45 << 20,
        total: Some(102 << 20),
    };
    assert_eq!(
        download_line(Locale::English, &d),
        "Downloading 45 of 102 MB (model.onnx)"
    );
    let unknown = crate::luna::downloads::Progress { total: None, ..d };
    assert_eq!(
        download_line(Locale::English, &unknown),
        "Downloading 45 MB (model.onnx)"
    );
}

fn mui(name: &str, title: &str, desc: &str) -> SettingsMeta {
    SettingsMeta {
        title: Some(title.into()),
        desc: (!desc.is_empty()).then(|| desc.into()),
        mui: Some(name.into()),
        ..SettingsMeta::default()
    }
}

/// Where the node with this role and label (or, for a label, text) is.
fn bounds(tree: &TreeUpdate, label: &str, role: Role) -> egui::accesskit::Rect {
    tree.nodes
        .iter()
        .find(|(_, n)| n.role() == role && n.label().or(n.value()) == Some(label))
        .and_then(|(_, n)| n.bounds())
        .unwrap_or_else(|| panic!("missing {label:?} ({role:?})"))
}

/// `LunaNumberSetting` is TidaLuna's stepper: its minus and plus take 1
/// off and add 1 (not the step), only within `min` and `max`, as
/// `LunaNumber` does (it was a drag field).
#[test]
fn a_luna_number_steps_by_one_within_its_range() {
    let ctx = context();
    let node = |value: f64| SettingsNode::Number {
        id: "changeBy".into(),
        meta: mui("LunaNumberSetting", "Change by", "Seconds"),
        value,
        min: Some(1.0),
        max: Some(11.0),
        step: Some(5.0),
        slider: None,
    };
    let press = |value: f64, label: &str| {
        let (update, _) = frame(&ctx, &node(value), vec![]);
        let id = find(&update, label, Role::Button);
        frame(&ctx, &node(value), vec![click(id)]).1
    };
    assert_eq!(
        press(10.0, "Change by +1"),
        vec![("changeBy".to_string(), SettingValue::Number(11.0))]
    );
    assert_eq!(
        press(10.0, "Change by -1"),
        vec![("changeBy".to_string(), SettingValue::Number(5.0))]
    );
    assert!(press(11.0, "Change by +1").is_empty(), "past max");
    assert!(press(1.0, "Change by -1").is_empty(), "under min");
}

/// `<LunaNumberSetting min={1} max={list.length}>` while the list is empty:
/// the setting is drawn, and its buttons do nothing.
#[test]
fn a_number_with_its_max_under_its_min_is_drawn() {
    let ctx = context();
    let node = SettingsNode::Number {
        id: "first".into(),
        meta: mui("LunaNumberSetting", "First track", ""),
        value: 1.0,
        min: Some(1.0),
        max: Some(0.0),
        step: None,
        slider: None,
    };
    let (update, _) = frame(&ctx, &node, vec![]);
    let plus = find(&update, "First track +1", Role::Button);
    assert!(frame(&ctx, &node, vec![click(plus)]).1.is_empty());
}

/// A setting's words are text, as React's are: `<token>` is not a tag.
#[test]
fn a_settings_words_keep_what_looks_like_a_tag() {
    let ctx = context();
    let words = "Send 'Authorization: Bearer <token>' or '?token=<token>'";
    let text = |name: &str| SettingsNode::Text {
        id: name.into(),
        meta: mui(name, "API token", words),
        value: String::new(),
        secure: false,
        multiline: None,
        placeholder: None,
        heard: 0,
    };
    let node = SettingsNode::Group {
        meta: SettingsMeta::default(),
        children: vec![
            text("LunaTextSetting"),
            text(""),
            SettingsNode::Label {
                text: words.into(),
                title: None,
                desc: Some(words.into()),
            },
        ],
    };
    let mut shown = texts(&frame(&ctx, &node, vec![]).0);
    shown.retain(|t| t.contains("Bearer"));
    assert!(shown.len() >= 4, "{shown:?}");
    assert!(shown.iter().all(|t| t.contains(words)), "{shown:?}");
}

/// MUI's `TextField` keeps its label beside a placeholder and shows its
/// helper text, as a line, a text area and a list (`select`).
#[test]
fn a_mui_field_shows_its_label_and_helper_text() {
    let ctx = context();
    let palette = Palette::dark();
    let text = |multiline| SettingsNode::Text {
        id: "server".into(),
        meta: mui("TextField", "Server", "Only https"),
        value: String::new(),
        secure: false,
        multiline,
        placeholder: Some("https://example.com".into()),
        heard: 0,
    };
    let list = SettingsNode::Select {
        id: "server".into(),
        meta: mui("TextField", "Server", "Only https"),
        value: json!("a"),
        options: vec![SelectOption {
            value: json!("a"),
            label: "First".into(),
            disabled: None,
        }],
        multiple: None,
        display_empty: None,
    };
    for node in [text(None), text(Some(true)), list] {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 400.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    settings_tree(
                        ui,
                        &palette,
                        Locale::default(),
                        "Test",
                        &node,
                        &mut Vec::new(),
                        &mut Vec::new(),
                    );
                });
            },
        );
        output.textures_delta.clear();
        for words in ["Server", "Only https"] {
            assert!(
                output.shapes.iter().any(|c| matches!(
                    &c.shape,
                    egui::Shape::Text(t) if t.galley.text() == words
                )),
                "{words:?} is not drawn for {node:?}"
            );
        }
    }
}

/// TidaLuna's rows: switches, buttons, and selects right-align cleanly at the
/// settings box's right edge while keeping their left text column legible, and
/// `LunaSelectSetting` sizes its dropdown cleanly within `120..=320` points.
#[test]
fn luna_settings_rows_place_their_controls_as_tidaluna_does() {
    let ctx = context();
    let tree = SettingsNode::Group {
        meta: SettingsMeta {
            mui: Some("LunaSettings".into()),
            ..SettingsMeta::default()
        },
        children: vec![
            SettingsNode::Switch {
                id: "catjam".into(),
                meta: mui("LunaSwitchSetting", "CatJam Compatibility", "A bubble"),
                checked: false,
            },
            SettingsNode::Button {
                id: "open".into(),
                meta: mui("LunaButtonSetting", "Open Lyrics Window", "A window"),
                label: "Open Lyrics Window".into(),
            },
            SettingsNode::Select {
                id: "font".into(),
                meta: mui("LunaSelectSetting", "Custom Font", ""),
                value: json!(""),
                options: vec![
                    SelectOption {
                        value: json!(""),
                        label: "None".into(),
                        disabled: None,
                    },
                    SelectOption {
                        value: json!("Arial"),
                        label: "Arial".into(),
                        disabled: None,
                    },
                ],
                multiple: None,
                display_empty: None,
            },
        ],
    };
    let mut update = frame(&ctx, &tree, vec![]).0;
    for _ in 0..2 {
        update = frame(&ctx, &tree, vec![]).0;
    }
    let text = bounds(&update, "CatJam Compatibility\nA bubble", Role::Label);
    let switch = bounds(&update, "CatJam Compatibility", Role::CheckBox);
    // The card's right edge: the panel's, less the box's 16-point padding.
    let panel_right = 1000.0 - 8.0;
    assert!(
        switch.x0 > text.x1,
        "switch {switch:?} should sit right of {text:?}"
    );
    assert!((switch.x1 - (panel_right - 16.0)).abs() < 1.5, "{switch:?}");
    assert_eq!(switch.x1 - switch.x0, 58.0);
    let row = bounds(&update, "Open Lyrics Window\nA window", Role::Label);
    let button = bounds(&update, "Open Lyrics Window", Role::Button);
    assert!((button.x1 - (panel_right - 16.0)).abs() < 1.5, "{button:?}");
    assert!((row.x0 - (8.0 + 16.0)).abs() < 1.5, "{row:?}");
    assert_eq!((button.y1 - button.y0).round(), 40.0);
    let words = bounds(&update, "Custom Font", Role::Label);
    let select = bounds(&update, "Custom Font", Role::ComboBox);
    let select_w = select.x1 - select.x0;
    assert!(
        select.x0 > words.x1 && (120.0..=320.0).contains(&select_w),
        "select {select:?} width {select_w} vs words {words:?}"
    );
    assert!((select.x1 - (panel_right - 16.0)).abs() < 1.5, "{select:?}");
}

/// A MUI select shows nothing for an empty value even when an item has
/// that value (custom-fonts' "None" is an empty field in TidaLuna).
#[test]
fn a_mui_select_shows_nothing_for_an_empty_value() {
    let options = vec![
        SelectOption {
            value: json!(""),
            label: "None".into(),
            disabled: None,
        },
        SelectOption {
            value: json!("Arial"),
            label: "Arial".into(),
            disabled: None,
        },
    ];
    assert_eq!(shown_option(&json!(""), &options, false), (Some(0), ""));
    assert_eq!(
        shown_option(&json!("Arial"), &options, false),
        (Some(1), "Arial")
    );
    assert_eq!(shown_option(&json!("Gone"), &options, false), (None, ""));
    // With `displayEmpty` the empty value's item shows (TidalEQ's
    // "Choose a preset..." placeholder).
    assert_eq!(shown_option(&json!(""), &options, true), (Some(0), "None"));
    assert_eq!(shown_option(&json!("Gone"), &options, true), (None, ""));
}

// ------------------------------------------------- the view stays in place

/// One frame of the page in a scroll area like the app's, 500 tall; `jump`
/// scrolls it there first. The offset it ends at comes back with it.
fn scrolled_frame(
    ctx: &egui::Context,
    snapshot: &LunaSnapshot,
    index: &Arc<Index>,
    page: &mut PageState,
    events: Vec<egui::Event>,
    jump: Option<f32>,
) -> (TreeUpdate, Vec<Do>, f32) {
    let mut out = Vec::new();
    let palette = Palette::dark();
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 500.0),
            )),
            events,
            ..Default::default()
        },
        |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let mut area = egui::ScrollArea::vertical()
                    .id_salt("test-page")
                    .auto_shrink([false, false]);
                if let Some(y) = jump {
                    area = area.vertical_scroll_offset(y);
                }
                let scroll = area.show(ui, |ui| {
                    scroll_anchor::content_start(ui);
                    out = draw(ui, &palette, Locale::default(), snapshot, index, NOW, page);
                });
                scroll_anchor::finish(
                    ui.ctx(),
                    scroll.id,
                    scroll.state.offset.y,
                    scroll.content_size.y - scroll.inner_rect.height(),
                    scroll.inner_rect.top(),
                );
            });
        },
    );
    output.textures_delta.clear();
    let offset = scroll_anchor::offset(ctx);
    (
        output.platform_output.accesskit_update.unwrap(),
        out,
        offset,
    )
}

/// The themes page scrolled to show the Lunallena card at the top, settled.
fn scrolled_to_a_theme_card(
    ctx: &egui::Context,
    snapshot: &LunaSnapshot,
    index: &Arc<Index>,
    page: &mut PageState,
) -> TreeUpdate {
    scrolled_frame(ctx, snapshot, index, page, vec![], None);
    scrolled_frame(ctx, snapshot, index, page, vec![], Some(10_000.0));
    scrolled_frame(ctx, snapshot, index, page, vec![], None).0
}

/// Where the catalogue card of a theme sits (its label opens with the name
/// and a comma; the installed row's does not).
fn card_y(tree: &TreeUpdate, name: &str) -> f64 {
    let lead = format!("{name}, ");
    tree.nodes
        .iter()
        .filter(|(_, n)| {
            n.label()
                .or(n.value())
                .is_some_and(|l| l.starts_with(&lead))
        })
        .map(|(_, n)| top(n).0)
        .min_by(|a, b| a.partial_cmp(b).unwrap())
        .unwrap_or_else(|| panic!("{name} has no card"))
}

/// The topmost button with this label that is within the 500 points shown.
fn visible_button(tree: &TreeUpdate, label: &str) -> NodeId {
    tree.nodes
        .iter()
        .filter(|(_, n)| n.label() == Some(label) && n.role() == Role::Button)
        .filter(|(_, n)| (0.0..460.0).contains(&top(n).0))
        .min_by(|a, b| top(&a.1).partial_cmp(&top(&b.1)).unwrap())
        .map(|(id, _)| *id)
        .unwrap_or_else(|| panic!("{label} is not in view"))
}

fn installed_theme(url: String, name: &str) -> ThemeInfo {
    ThemeInfo {
        url,
        enabled: true,
        name: Some(name.into()),
        ..ThemeInfo::default()
    }
}

#[test]
fn installing_a_theme_keeps_the_card_clicked_where_it_was() {
    let (snapshot, index) = fixture::sample(NOW);
    let index = Arc::new(index);
    let ctx = context();
    let mut page = PageState {
        tab: Tab::Themes,
        ..PageState::default()
    };
    let tree = scrolled_to_a_theme_card(&ctx, &snapshot, &index, &mut page);
    let (was, offset) = (card_y(&tree, "Sugarcoat"), scroll_anchor::offset(&ctx));
    assert!(offset > 100.0, "the page is scrolled: {offset}");
    let apply = tree
        .nodes
        .iter()
        .find(|(_, n)| {
            n.role() == Role::Button && n.label().is_some_and(|l| l.starts_with("Sugarcoat,"))
        })
        .map(|(id, _)| *id)
        .expect("Sugarcoat card");
    let (_, out, _) = scrolled_frame(&ctx, &snapshot, &index, &mut page, vec![click(apply)], None);
    assert!(matches!(out.as_slice(), [Do::ApplyTheme(..)]), "{out:?}");
    // The runtime installs it: Community grid stays completely rock-solid (zero jump).
    let mut installed = snapshot.clone();
    installed
        .themes
        .push(installed_theme(store_index::CATALOG[7].url(), "Sugarcoat"));
    let (tree, _, after) = scrolled_frame(&ctx, &installed, &index, &mut page, vec![], None);
    assert_eq!(card_y(&tree, "Sugarcoat"), was);
    let (tree, _, again) = scrolled_frame(&ctx, &installed, &index, &mut page, vec![], None);
    assert_eq!((card_y(&tree, "Sugarcoat"), again), (was, after));
}

#[test]
fn removing_a_theme_keeps_the_cards_in_view_where_they_were() {
    let (mut snapshot, index) = fixture::sample(NOW);
    snapshot.themes.push(installed_theme(
        store_index::CATALOG[5].url(),
        "Cotton Candy",
    ));
    let index = Arc::new(index);
    let ctx = context();
    let mut page = PageState {
        tab: Tab::Themes,
        ..PageState::default()
    };
    scrolled_frame(&ctx, &snapshot, &index, &mut page, vec![], None);
    scrolled_frame(&ctx, &snapshot, &index, &mut page, vec![], Some(10_000.0));
    let (tree, _, _) = scrolled_frame(&ctx, &snapshot, &index, &mut page, vec![], None);
    let was = card_y(&tree, "Sugarcoat");
    // Hover Cotton Candy to reveal Delete theme floating action.
    let cc_bounds = tree
        .nodes
        .iter()
        .find(|(_, n)| {
            n.role() == Role::Button && n.label().is_some_and(|l| l.starts_with("Cotton Candy,"))
        })
        .and_then(|(_, n)| n.bounds())
        .expect("Cotton Candy card bounds");
    let center = egui::pos2(
        ((cc_bounds.x0 + cc_bounds.x1) * 0.5) as f32,
        ((cc_bounds.y0 + cc_bounds.y1) * 0.5) as f32,
    );
    let (hovered, _, _) = scrolled_frame(
        &ctx,
        &snapshot,
        &index,
        &mut page,
        vec![egui::Event::PointerMoved(center)],
        None,
    );
    let remove = visible_button(&hovered, "Delete theme");
    let (_, out, _) = scrolled_frame(
        &ctx,
        &snapshot,
        &index,
        &mut page,
        vec![egui::Event::PointerMoved(center), click(remove)],
        None,
    );
    assert_eq!(out, vec![Do::UninstallTheme(store_index::CATALOG[5].url())]);
    // Removing it keeps Sugarcoat at the exact same position.
    let (snapshot, ..) = fixture::sample(NOW);
    let (tree, _, _) = scrolled_frame(&ctx, &snapshot, &index, &mut page, vec![], None);
    assert_eq!(card_y(&tree, "Sugarcoat"), was);
}

#[test]
fn removing_a_plugin_keeps_the_ones_below_where_they_were() {
    let (mut snapshot, index) = fixture::sample(NOW);
    // Ensure an odd plugin count so removing one shrinks the 2-column grid by 1 row.
    snapshot
        .plugins
        .extend((0..9).map(|n| info(&format!("Extra{n}"))));
    if snapshot.plugins.len().is_multiple_of(2) {
        snapshot.plugins.push(info("ExtraTail"));
    }
    let index = Arc::new(index);
    let ctx = context();
    let mut page = PageState::default();
    let last = snapshot.plugins.last().unwrap().name.clone();
    // Scrolled to the end of the list.
    scrolled_frame(&ctx, &snapshot, &index, &mut page, vec![], None);
    scrolled_frame(&ctx, &snapshot, &index, &mut page, vec![], Some(10_000.0));
    let (tree, _, offset) = scrolled_frame(&ctx, &snapshot, &index, &mut page, vec![], None);
    assert!(offset > 100.0, "the page is scrolled: {offset}");
    let was = pos_of(&tree, &last).0;
    // Open the right-column card's overflow menu on the top visible row and uninstall it;
    // the rows below must stay visually pinned at the exact same screen Y.
    let mut visible_more: Vec<((f64, f64), NodeId)> = tree
        .nodes
        .iter()
        .filter(|(_, n)| {
            n.role() == Role::Button
                && n.label()
                    .is_some_and(|l| l.starts_with("More actions for "))
        })
        .filter(|(_, n)| (0.0..460.0).contains(&top(n).0))
        .map(|(id, n)| (top(n), *id))
        .collect();
    visible_more.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let more = visible_more[1].1;
    scrolled_frame(&ctx, &snapshot, &index, &mut page, vec![click(more)], None);
    let (menu_tree, _, _) = scrolled_frame(&ctx, &snapshot, &index, &mut page, vec![], None);
    let remove = find(&menu_tree, "Uninstall plugin", Role::Button);
    let (_, out, _) = scrolled_frame(
        &ctx,
        &snapshot,
        &index,
        &mut page,
        vec![click(remove)],
        None,
    );
    let [Do::Uninstall(gone)] = out.as_slice() else {
        panic!("{out:?}");
    };
    let mut rest = snapshot.clone();
    rest.plugins.retain(|p| p.name != *gone);
    let (tree, _, after) = scrolled_frame(&ctx, &rest, &index, &mut page, vec![], None);
    assert!(after < offset, "the page followed: {offset} -> {after}");
    assert_eq!(pos_of(&tree, &last).0, was);
}

#[test]
fn each_tab_comes_back_scrolled_where_it_was_left() {
    let (snapshot, index) = fixture::sample(NOW);
    let index = Arc::new(index);
    let ctx = context();
    let mut page = PageState {
        tab: Tab::Themes,
        ..PageState::default()
    };
    let tree = scrolled_to_a_theme_card(&ctx, &snapshot, &index, &mut page);
    let themes_at = scroll_anchor::offset(&ctx);
    assert!(themes_at > 100.0);
    let tab = |tree: &TreeUpdate, label: &str| {
        tree.nodes
            .iter()
            .find(|(_, n)| n.label() == Some(label) && n.role() != Role::Label)
            .map(|(id, _)| *id)
            .unwrap()
    };
    // The store opens at its top.
    let go = click(tab(&tree, "Store"));
    let (_, _, store_at) = scrolled_frame(&ctx, &snapshot, &index, &mut page, vec![go], None);
    assert_eq!((page.tab, store_at), (Tab::Store, 0.0));
    scrolled_frame(&ctx, &snapshot, &index, &mut page, vec![], Some(150.0));
    let (tree, _, store_at) = scrolled_frame(&ctx, &snapshot, &index, &mut page, vec![], None);
    assert_eq!(store_at, 150.0);
    // The themes come back where they were.
    let go = click(tab(&tree, "Themes"));
    let (_, _, back) = scrolled_frame(&ctx, &snapshot, &index, &mut page, vec![go], None);
    assert_eq!((page.tab, back), (Tab::Themes, themes_at));
    let (tree, _, same) = scrolled_frame(&ctx, &snapshot, &index, &mut page, vec![], None);
    assert_eq!(same, themes_at);
    // And the store, where it was left.
    let go = click(tab(&tree, "Store"));
    let (_, _, store) = scrolled_frame(&ctx, &snapshot, &index, &mut page, vec![go], None);
    assert_eq!((page.tab, store), (Tab::Store, 150.0));
}

/// A theme whose every rule sits under `@media (prefers-color-scheme:
/// light)` (the adaptive Cotton Candy files) draws nothing while the app is
/// in Dark: its Active pill and its My Themes card say it shows only in
/// Light mode and offer a quick mode switch. In Light nothing is said.
#[test]
fn a_theme_for_one_mode_says_so_in_the_other() {
    let (snapshot, index) = fixture::sample(NOW);
    let index = Arc::new(index);
    let ctx = context();
    let css =
        "@media (prefers-color-scheme: light) { :root { --wave-color-solid-base-fill: #f0f0f8; } }";
    let adaptive = ThemeInfo {
        url: "https://raw.githubusercontent.com/o/r/HEAD/adaptive.css".into(),
        enabled: true,
        name: Some("Adaptive".into()),
        preview: Some(Arc::new(crate::ui::theme_preview::resolve_both(css))),
        ..ThemeInfo::default()
    };
    let snapshot = LunaSnapshot {
        themes: vec![adaptive],
        ..snapshot
    };
    let mut page = PageState {
        tab: Tab::Themes,
        themes_sub: store::ThemesSubTab::MyThemes,
        ..PageState::default()
    };
    let dark = Palette::dark();
    let (update, _) = page_frame_with(&ctx, &dark, &snapshot, &index, &mut page, vec![]);
    assert!(has_text(&update, "Active: Adaptive"));
    assert!(has_text(&update, "Switch to Light"));
    let notes = texts(&update)
        .iter()
        .filter(|t| t.contains("Shows only in Light mode"))
        .count();
    // Both the Active pill and the My Themes card note it.
    assert!(notes >= 2, "{:?}", texts(&update));
    assert!(!has_text(&update, "Shows only in Dark mode"));
    let light = Palette::light();
    let (update, _) = page_frame_with(&ctx, &light, &snapshot, &index, &mut page, vec![]);
    assert!(has_text(&update, "Active: Adaptive"));
    assert!(!has_text(&update, "Shows only in"), "{:?}", texts(&update));
}

// ------------------------------------------------- Wave 13 redesign tests

#[test]
fn plugin_settings_drawer_opens_switches_views_and_closes_on_escape_and_x() {
    let ctx = context();
    let mut p = info("DiscordRPC");
    p.has_settings = true;
    p.settings = Some(tree());
    p.permissions = vec![crate::luna::Permission::RunPrograms];
    p.programs = vec!["/usr/bin/discord".into()];
    p.logs = vec![crate::luna::LogLine {
        at: std::time::SystemTime::now(),
        level: LogLevel::Info,
        message: "rpc connected".into(),
    }];
    let snapshot = LunaSnapshot {
        plugins: vec![p],
        ..LunaSnapshot::default()
    };
    let mut page = PageState::default();

    // Open via compact card's Settings button.
    press(
        &ctx,
        &snapshot,
        &mut page,
        "Settings DiscordRPC",
        Role::Button,
    );
    assert_eq!(page.drawer_plugin.as_deref(), Some("DiscordRPC"));
    assert_eq!(page.drawer_view, drawer::DrawerView::Settings);
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(has_text(&update, "Display on pause"));

    // Switch to Permissions view via footer segmented control.
    press(&ctx, &snapshot, &mut page, "Permissions", Role::Button);
    assert_eq!(page.drawer_view, drawer::DrawerView::Permissions);
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(has_text(
        &update,
        "Runs programs on your computer (asks you first)"
    ));

    // Switch to Logs view via footer segmented control.
    press(&ctx, &snapshot, &mut page, "Logs", Role::Button);
    assert_eq!(page.drawer_view, drawer::DrawerView::Logs);
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(has_text(&update, "rpc connected"));

    // Escape closes the drawer.
    let esc = egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    page_frame(&ctx, &snapshot, &mut page, vec![esc]);
    assert_eq!(page.drawer_plugin, None);

    // Re-open and close via header X button.
    press(
        &ctx,
        &snapshot,
        &mut page,
        "Settings DiscordRPC",
        Role::Button,
    );
    assert_eq!(page.drawer_plugin.as_deref(), Some("DiscordRPC"));
    press(&ctx, &snapshot, &mut page, "Close", Role::Button);
    assert_eq!(page.drawer_plugin, None);
}

#[test]
fn store_installed_jump_switches_to_plugins_and_opens_drawer() {
    let ctx = context();
    let mut listed = store_plugin("Lyrics.mjs", true);
    listed.url = "https://store/Lyrics".into();
    let mut installed = info("Lyrics");
    installed.url = "https://store/Lyrics".into();
    installed.has_settings = true;
    installed.settings = Some(tree());
    let snapshot = LunaSnapshot {
        stores: vec![store("https://store", "Store A", vec![listed])],
        plugins: vec![installed],
        ..LunaSnapshot::default()
    };
    let mut page = PageState {
        tab: Tab::Store,
        ..PageState::default()
    };
    // Clicking the Installed button on a store card jumps straight to Plugins + opens its drawer.
    press(&ctx, &snapshot, &mut page, "Installed", Role::Button);
    assert_eq!(page.tab, Tab::Plugins);
    assert_eq!(page.drawer_plugin.as_deref(), Some("Lyrics"));
    assert_eq!(page.drawer_view, drawer::DrawerView::Settings);
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(has_text(&update, "Display on pause"));
}

#[test]
fn collapsible_install_strip_toggles_and_auto_reveals() {
    let ctx = context();
    let snapshot = LunaSnapshot::default();
    let mut page = PageState::default();

    // Collapsed by default.
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(find_opt(&update, "Install from URL", Role::TextInput).is_none());

    // Clicking + Install opens it, clicking Close collapses it.
    press(&ctx, &snapshot, &mut page, "+ Install", Role::Button);
    assert!(page.install_open);
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(find_opt(&update, "Install from URL", Role::TextInput).is_some());
    press(&ctx, &snapshot, &mut page, "Close", Role::Button);
    assert!(!page.install_open);

    // Non-empty error auto-reveals the strip even when install_open is false.
    page.install.error = Some("Invalid URL".into());
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(find_opt(&update, "Install from URL", Role::TextInput).is_some());
    assert!(has_text(&update, "Invalid URL"));
}

#[test]
fn settings_dev_log_levels_and_shortcuts_render_cleanly() {
    use crate::luna::{LogLine, LunaShortcutInfo};
    let ctx = context();
    let line = |level, message: &str| LogLine {
        at: std::time::SystemTime::now(),
        level,
        message: message.into(),
    };
    let mut p = info("Alpha");
    p.logs = vec![
        line(LogLevel::Error, "err-msg"),
        line(LogLevel::Warn, "warn-msg"),
        line(LogLevel::Info, "info-msg"),
    ];
    let snapshot = LunaSnapshot {
        plugins: vec![p],
        shortcuts: vec![LunaShortcutInfo {
            id: "alpha-mini".into(),
            plugin: "Alpha".into(),
            label: "Toggle Mini".into(),
            keys: "Ctrl+Shift+M".into(),
            enabled: true,
        }],
        ..LunaSnapshot::default()
    };
    let mut page = PageState {
        tab: Tab::Settings,
        ..PageState::default()
    };
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(has_text(&update, "Toggle Mini"));
    assert!(has_text(&update, "Ctrl+Shift+M"));
    // Developer log defaults to Off: live console is hidden even when logs exist.
    assert!(!has_text(&update, "err-msg"));
    assert!(!has_text(&update, "warn-msg"));
    assert!(!has_text(&update, "info-msg"));
    // Developer log segmented order is strictly left-to-right: Off | Errors | Warnings | Info.
    let xs: Vec<f64> = ["Off", "Errors", "Warnings", "Info"]
        .iter()
        .map(|lbl| bounds(&update, lbl, Role::Button).x0)
        .collect();
    assert!(
        xs.windows(2).all(|w| w[0] < w[1]),
        "Developer log pills out of order: {xs:?}"
    );

    // Selecting Info shows all non-debug levels.
    press(&ctx, &snapshot, &mut page, "Info", Role::Button);
    assert_eq!(page.dev_log_filter, settings_tab::DevLogFilter::Info);
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(has_text(&update, "err-msg"));
    assert!(has_text(&update, "warn-msg"));
    assert!(has_text(&update, "info-msg"));

    // Selecting Errors filters out Warn & Info lines.
    press(&ctx, &snapshot, &mut page, "Errors", Role::Button);
    assert_eq!(page.dev_log_filter, settings_tab::DevLogFilter::Errors);
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(has_text(&update, "err-msg"));
    assert!(!has_text(&update, "warn-msg"));
    assert!(!has_text(&update, "info-msg"));

    // Selecting Warnings includes Error & Warn, excludes Info.
    press(&ctx, &snapshot, &mut page, "Warnings", Role::Button);
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(has_text(&update, "err-msg"));
    assert!(has_text(&update, "warn-msg"));
    assert!(!has_text(&update, "info-msg"));

    // Selecting Off hides the console again even though logs exist.
    press(&ctx, &snapshot, &mut page, "Off", Role::Button);
    assert_eq!(page.dev_log_filter, settings_tab::DevLogFilter::Off);
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(!has_text(&update, "err-msg"));
    assert!(!has_text(&update, "warn-msg"));
    assert!(!has_text(&update, "info-msg"));

    // Empty shortcuts displays concise placeholder.
    let empty_sc = LunaSnapshot::default();
    let (update, _) = page_frame(&ctx, &empty_sc, &mut page, vec![]);
    assert!(has_text(&update, "None registered"));
}

// ------------------------------------------------- Wave 14D polish regressions

#[test]
fn segmented_sort_order_is_left_to_right_in_store_and_themes() {
    let (snapshot, index) = fixture::sample(NOW);
    let index = Arc::new(index);
    let ctx = context();
    let dark = Palette::dark();
    for tab in [Tab::Store, Tab::Themes] {
        let mut page = PageState {
            tab,
            ..PageState::default()
        };
        let (update, _) = page_frame_with(&ctx, &dark, &snapshot, &index, &mut page, vec![]);
        let xs: Vec<f64> = ["Popular", "Updated", "Name"]
            .iter()
            .map(|lbl| bounds(&update, lbl, Role::Button).x0)
            .collect();
        assert!(
            xs.windows(2).all(|w| w[0] < w[1]),
            "{tab:?} sort pills reversed: {xs:?}"
        );
    }
}

#[test]
fn drawer_escape_respects_modal_text_blur_key_capture_and_scrim_blocks_clicks() {
    let ctx = context();
    let mut p = info("DiscordRPC");
    p.has_settings = true;
    p.settings = Some(tree());
    p.has_stored = true;
    let snapshot = LunaSnapshot {
        plugins: vec![p],
        ..LunaSnapshot::default()
    };
    let index = Arc::new(Index::default());
    let dark = Palette::dark();
    let esc = || egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };

    // 1. Higher-priority modal / Theme Studio open blocks drawer Escape.
    let mut page = PageState {
        drawer_plugin: Some("DiscordRPC".into()),
        ..PageState::default()
    };
    run(&ctx, vec![esc()], |ui| {
        draw_with(
            ui,
            &dark,
            Locale::default(),
            &snapshot,
            &index,
            NOW,
            &mut page,
            None,
            None,
            true,
        );
    });
    assert_eq!(
        page.drawer_plugin.as_deref(),
        Some("DiscordRPC"),
        "higher modal must prevent drawer from closing on Escape"
    );

    // 2. Active KeyCapture blocks drawer Escape so KeyCapture can cancel itself.
    let pass_nr = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("luna-key-capture-pass"), pass_nr));
    page_frame(&ctx, &snapshot, &mut page, vec![esc()]);
    assert_eq!(
        page.drawer_plugin.as_deref(),
        Some("DiscordRPC"),
        "active KeyCapture must prevent drawer from closing on Escape"
    );
    ctx.data_mut(|d| d.remove::<u64>(egui::Id::new("luna-key-capture-pass")));

    // 3. Escape blurring a focused TextEdit inside the drawer does not close the drawer.
    let (update, _) = page_frame(&ctx, &snapshot, &mut page, vec![]);
    let text_bounds = update
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::TextInput)
        .filter_map(|(_, n)| n.bounds())
        .max_by(|a, b| a.x0.partial_cmp(&b.x0).unwrap())
        .expect("drawer TextEdit bounds");
    let text_pt = egui::pos2(
        ((text_bounds.x0 + text_bounds.x1) * 0.5) as f32,
        ((text_bounds.y0 + text_bounds.y1) * 0.5) as f32,
    );
    page_frame(
        &ctx,
        &snapshot,
        &mut page,
        vec![
            egui::Event::PointerMoved(text_pt),
            egui::Event::PointerButton {
                pos: text_pt,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: text_pt,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert!(
        ctx.text_edit_focused(),
        "clicking drawer TextEdit must focus it"
    );
    super::super::keys::note_text_edit_focus(&ctx);
    page_frame(&ctx, &snapshot, &mut page, vec![esc()]);
    assert!(!ctx.text_edit_focused());
    assert_eq!(
        page.drawer_plugin.as_deref(),
        Some("DiscordRPC"),
        "Escape that blurs a TextEdit must not close the drawer"
    );

    // 4. Scrim stays interactable while a MUI select popup is open and does NOT
    //    dismiss the drawer or leak clicks to the underlying plugin card switch.
    let open_pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("luna-select-open-pass"), open_pass));
    let scrim_pt = egui::pos2(80.0, 200.0);
    let (_, out) = page_frame(
        &ctx,
        &snapshot,
        &mut page,
        vec![
            egui::Event::PointerMoved(scrim_pt),
            egui::Event::PointerButton {
                pos: scrim_pt,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: scrim_pt,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert_eq!(
        page.drawer_plugin.as_deref(),
        Some("DiscordRPC"),
        "clicking scrim while popup open must not close drawer"
    );
    assert!(
        out.is_empty(),
        "scrim must block click-through while popup open: {out:?}"
    );
    ctx.data_mut(|d| d.remove::<u64>(egui::Id::new("luna-select-open-pass")));

    // 5. Normal Escape closes the drawer cleanly and clears drawer-open pass marker.
    page_frame(&ctx, &snapshot, &mut page, vec![]);
    assert!(drawer_open_last_pass(&ctx));
    page_frame(&ctx, &snapshot, &mut page, vec![esc()]);
    assert_eq!(page.drawer_plugin, None);
    assert!(!drawer_open_last_pass(&ctx));
}

#[test]
fn narrow_960px_themes_sub_bar_wraps_without_overlapping_active_pill() {
    let (snapshot, index) = fixture::sample(NOW);
    let index = Arc::new(index);
    let ctx = context();
    let dark = Palette::dark();
    let mut page = PageState {
        tab: Tab::Themes,
        themes_sub: store::ThemesSubTab::Community,
        ..PageState::default()
    };
    // 672px content column matches 960x720 window with standard sidebar.
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(672.0, 720.0),
            )),
            ..Default::default()
        },
        |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                draw(
                    ui,
                    &dark,
                    Locale::default(),
                    &snapshot,
                    &index,
                    NOW,
                    &mut page,
                );
            });
        },
    );
    output.textures_delta.clear();
    let tree = output.platform_output.accesskit_update.unwrap();
    let comm = tree
        .nodes
        .iter()
        .find(|(_, n)| {
            n.role() == Role::Button && n.label().is_some_and(|l| l.starts_with("Community"))
        })
        .and_then(|(_, n)| n.bounds())
        .expect("Community sub-tab bounds");
    let active = tree
        .nodes
        .iter()
        .find(|(_, n)| {
            n.role() == Role::Button && n.label().is_some_and(|l| l.starts_with("Active: "))
        })
        .and_then(|(_, n)| n.bounds())
        .expect("Active theme pill bounds");
    let overlaps =
        comm.x0 < active.x1 && active.x0 < comm.x1 && comm.y0 < active.y1 && active.y0 < comm.y1;
    assert!(
        !overlaps,
        "Active pill {active:?} overlaps Community tab {comm:?} at 672px width"
    );
}

#[test]
fn drawer_footer_stays_completely_inside_drawer_rect_above_player_bar() {
    let ctx = context();
    let mut p = info("ImmersiveBloom");
    p.has_settings = true;
    p.settings = Some(tree());
    p.has_stored = true;
    let snapshot = LunaSnapshot {
        plugins: vec![p],
        ..LunaSnapshot::default()
    };
    let index = Arc::new(Index::default());
    let dark = Palette::dark();
    let mut page = PageState {
        drawer_plugin: Some("ImmersiveBloom".into()),
        ..PageState::default()
    };
    let mut tree = None;
    for _ in 0..2 {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1440.0, 900.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    draw(
                        ui,
                        &dark,
                        Locale::default(),
                        &snapshot,
                        &index,
                        NOW,
                        &mut page,
                    );
                });
            },
        );
        output.textures_delta.clear();
        tree = output.platform_output.accesskit_update;
    }
    let tree = tree.unwrap();
    let scr = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 900.0));
    let expected = drawer::drawer_rect(
        scr,
        super::super::titlebar::height(&ctx),
        super::super::player_bar::reserved_height(&ctx),
        false,
    );
    for lbl in [
        "Settings",
        "Permissions",
        "Logs",
        "Reset to defaults",
        "Uninstall plugin",
    ] {
        // Pick the bottommost matching button (inside the drawer footer).
        let b = tree
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::Button && n.label() == Some(lbl))
            .filter_map(|(_, n)| n.bounds())
            .max_by(|a, b| a.y1.partial_cmp(&b.y1).unwrap())
            .unwrap_or_else(|| panic!("missing footer button {lbl:?}"));
        assert!(
            b.y1 <= f64::from(expected.bottom()) - 4.0,
            "footer button {lbl:?} ({b:?}) clips bottom of drawer ({expected:?})"
        );
    }
}

// ------------------------------------------------- Wave 17E tests

#[test]
fn wave17e_creator_profile_multi_author_isolation_uid_merge_and_back_nav() {
    let ctx = context();
    let mut p_inrixia_1 = store_plugin("DiscordRPC.mjs", false);
    p_inrixia_1.url = format!("{INRIXIA_STORE}/DiscordRPC");
    p_inrixia_1.name = Some("DiscordRPC".into());
    p_inrixia_1.author = Some("Inrixia".into());

    let mut p_inrixia_2 = store_plugin("RealMAX.mjs", true);
    p_inrixia_2.url = format!("{INRIXIA_STORE}/RealMAX");
    p_inrixia_2.name = Some("RealMAX".into());
    p_inrixia_2.author = Some("Inrixia".into());

    let mut p_nick = store_plugin("CoverTheme.mjs", false);
    p_nick.url = format!("{INRIXIA_STORE}/CoverTheme");
    p_nick.name = Some("CoverTheme".into());
    p_nick.author = Some("Nick Oates".into());
    p_nick.author_url = Some("https://github.com/n1ckoates".into());

    let mut inrixia_store = store(
        INRIXIA_STORE,
        "Inrixia",
        vec![p_inrixia_1, p_inrixia_2, p_nick],
    );
    inrixia_store.author = Some("Inrixia".into());

    // Single-author vMohammad store + UID-only installed plugin unify cleanly.
    let vm_base = "https://github.com/vMohammad24/luna-plugins/releases/download/latest";
    let mut p_vm = store_plugin("mpv.mjs", false);
    p_vm.url = format!("{vm_base}/mpv");
    p_vm.name = Some("@vmohammad/mpv".into());
    p_vm.author = Some("vMohammad".into());
    p_vm.author_url = Some("https://vmohammad.dev".into());
    p_vm.author_avatar = Some("https://avatars.githubusercontent.com/u/62218284?v=4".into());
    let mut vm_store = store(vm_base, "@vMohammad24/luna-plugins", vec![p_vm]);
    vm_store.author = Some("vMohammad".into());

    let mut inst_inrixia = info("RealMAX");
    inst_inrixia.url = format!("{INRIXIA_STORE}/RealMAX");
    inst_inrixia.author = Some("Inrixia".into());

    let mut inst_vm_uid = info("@vmohammad/offline");
    inst_vm_uid.url = "http://127.0.0.1:3000/offline".into();
    inst_vm_uid.author = Some("SomeoneElse".into());
    inst_vm_uid.author_avatar = Some("https://avatars.githubusercontent.com/u/62218284?v=4".into());

    let snapshot = LunaSnapshot {
        stores: vec![inrixia_store, vm_store],
        plugins: vec![inst_inrixia, inst_vm_uid],
        ..LunaSnapshot::default()
    };
    let blur_url = "https://raw.githubusercontent.com/Inrixia/TidaLuna-Plugins/HEAD/blur.css";
    let index = Arc::new(Index {
        themes: vec![store_index::CatalogTheme {
            url: blur_url.into(),
            name: "Blur".into(),
            author: "Inrixia".into(),
            stars: 42,
            updated: Some(NOW - 3 * 86_400),
            ..store_index::CatalogTheme::default()
        }],
        ..Index::default()
    });

    let c_idx = creators::CreatorIndex::build(&snapshot, &index, None, 1);
    let inrixia = c_idx
        .profile(&author::AuthorId::GitHub("inrixia".into()))
        .expect("Inrixia profile");
    assert_eq!(inrixia.plugins.len(), 2, "deduped & zero Nick Oates leak");
    assert_eq!(inrixia.themes.len(), 1, "Blur theme unified into Inrixia");
    let nick = c_idx
        .profile(&author::AuthorId::GitHub("n1ckoates".into()))
        .expect("Nick Oates profile");
    assert_eq!(nick.plugins.len(), 1);
    assert_eq!(nick.plugins[0].raw_name, "CoverTheme");
    let vm = c_idx
        .profile(&author::AuthorId::GitHub("vmohammad24".into()))
        .expect("vMohammad24 profile");
    assert_eq!(
        vm.plugins.len(),
        2,
        "GitHubUid(62218284) unified into vmohammad24"
    );

    // Open Creator Profile from Plugin Settings drawer -> Back button returns to Plugin Settings.
    let mut page = PageState {
        tab: Tab::Plugins,
        drawer_plugin: Some("RealMAX".into()),
        ..PageState::default()
    };
    // Warm up the newly opened Area drawer sizing pass (matches drawer footer test).
    page_frame_with(&ctx, &Palette::dark(), &snapshot, &index, &mut page, vec![]);
    let (tree, _) = page_frame_with(&ctx, &Palette::dark(), &snapshot, &index, &mut page, vec![]);
    let author_link = find(&tree, "@Inrixia", Role::Link);
    page_frame_with(
        &ctx,
        &Palette::dark(),
        &snapshot,
        &index,
        &mut page,
        vec![click(author_link)],
    );
    assert_eq!(
        page.drawer_creator,
        Some(author::AuthorId::GitHub("inrixia".into()))
    );
    assert_eq!(page.drawer_plugin, None);
    page_frame_with(&ctx, &Palette::dark(), &snapshot, &index, &mut page, vec![]);
    let (creator_tree, _) =
        page_frame_with(&ctx, &Palette::dark(), &snapshot, &index, &mut page, vec![]);
    assert!(has_text(&creator_tree, "2 Plugins"));
    assert!(has_text(&creator_tree, "1 Theme"));
    let back_btn = find(&creator_tree, "Back", Role::Button);
    page_frame_with(
        &ctx,
        &Palette::dark(),
        &snapshot,
        &index,
        &mut page,
        vec![click(back_btn)],
    );
    assert_eq!(page.drawer_creator, None);
    assert_eq!(page.drawer_plugin.as_deref(), Some("RealMAX"));
}

#[test]
fn wave17e_compact_age_civil_date_and_store_two_col_detail_drawer() {
    assert_eq!(store::compact_age(NOW, 0), None);
    assert_eq!(store::compact_age(NOW, NOW + 200_000), None);
    assert_eq!(
        store::compact_age(NOW, NOW - 20).as_deref(),
        Some("just now")
    );
    assert_eq!(
        store::compact_age(NOW, NOW - 300).as_deref(),
        Some("5m ago")
    );
    assert_eq!(
        store::compact_age(NOW, NOW - 4 * 3_600).as_deref(),
        Some("4h ago")
    );
    assert_eq!(
        store::compact_age(NOW, NOW - 3 * 86_400).as_deref(),
        Some("3d ago")
    );
    assert_eq!(
        store::compact_age(NOW, NOW - 14 * 86_400).as_deref(),
        Some("2w ago")
    );
    assert_eq!(
        store::compact_age(NOW, NOW - 95 * 86_400).as_deref(),
        Some("3mo ago")
    );
    assert_eq!(
        store::compact_age(NOW, NOW - 400 * 86_400).as_deref(),
        Some("1y ago")
    );
    assert_eq!(store::civil_from_days(0), (1970, 1, 1));
    assert_eq!(store::civil_from_days(20_447), (2025, 12, 25));
    let tip = store::exact_date_tooltip(20_449 * 86_400, 20_447 * 86_400);
    assert_eq!(tip, "Updated Dec 25, 2025 (2d ago)");

    let ctx = context();
    let vis_url = "https://github.com/visiuun/tidaluna-plugins/releases/download/latest";
    let mut p1 = store_plugin("true-taste.mjs", false);
    p1.url = format!("{vis_url}/true-taste");
    p1.name = Some("@visiuun/true-taste".into());
    p1.author = Some("visiuun".into());
    p1.description = Some("Highlights lossless mastering details.".into());

    let mut p2 = store_plugin("immersive-bloom.mjs", false);
    p2.url = format!("{vis_url}/immersive-bloom");
    p2.name = Some("@visiuun/immersive-bloom".into());
    p2.author = Some("visiuun".into());
    p2.description = Some("Soft reactive glows along window edges.".into());

    let snapshot = LunaSnapshot {
        stores: vec![store(vis_url, "@visiuun/tidaluna-plugins", vec![p1, p2])],
        ..LunaSnapshot::default()
    };
    let mut plugin_dates = std::collections::HashMap::new();
    plugin_dates.insert(
        format!("{vis_url}/true-taste"),
        store_index::PluginDates {
            updated: Some(NOW - 3 * 86_400),
            added: Some(NOW - 10 * 86_400),
            stars: 42,
        },
    );
    plugin_dates.insert(
        format!("{vis_url}/immersive-bloom"),
        store_index::PluginDates {
            updated: Some(NOW - 14 * 86_400),
            added: Some(NOW - 20 * 86_400),
            stars: 35,
        },
    );
    let index = Arc::new(Index {
        plugins: plugin_dates,
        ..Index::default()
    });
    let mut page = PageState {
        tab: Tab::Store,
        ..PageState::default()
    };
    let (tree, _) = page_frame_with(&ctx, &Palette::dark(), &snapshot, &index, &mut page, vec![]);
    assert!(has_text(&tree, "True Taste"));
    assert!(has_text(&tree, "Immersive Bloom"));
    assert!(has_text(&tree, "3d ago"));
    // Both cards sit on the same row in 2-col layout at 1040px.
    let y1 = pos_of(&tree, "True Taste").0;
    let y2 = pos_of(&tree, "Immersive Bloom").0;
    assert!((y1 - y2).abs() < 4.0, "2-col layout: y1={y1} y2={y2}");

    // Clicking the card body opens the Store Plugin Detail drawer.
    let card_node = tree
        .nodes
        .iter()
        .find(|(_, n)| {
            n.role() == Role::Button
                && n.label()
                    .or(n.value())
                    .is_some_and(|l| l.starts_with("@visiuun/true-taste"))
        })
        .map(|(id, _)| *id)
        .expect("store card node");
    page_frame_with(
        &ctx,
        &Palette::dark(),
        &snapshot,
        &index,
        &mut page,
        vec![click(card_node)],
    );
    assert_eq!(
        page.drawer_store_plugin.as_deref(),
        Some(format!("{vis_url}/true-taste").as_str())
    );
    page_frame_with(&ctx, &Palette::dark(), &snapshot, &index, &mut page, vec![]);
    let (detail_tree, _) =
        page_frame_with(&ctx, &Palette::dark(), &snapshot, &index, &mut page, vec![]);
    assert!(has_text(
        &detail_tree,
        "Highlights lossless mastering details."
    ));
    assert!(has_text(&detail_tree, "@visiuun/true-taste"));
}

#[test]
fn wave17e_themes_style_filters_isolated_polarity_and_three_col_grid() {
    use crate::native_theme::NativeThemeStore;
    let builtins = NativeThemeStore::all_builtins();
    assert_eq!(builtins.len(), 12);
    assert_eq!(
        builtins
            .iter()
            .filter(|t| store::matches_native_style(t, store::ThemeStyleFilter::Glass))
            .count(),
        3,
        "Frosted Glass, Cotton Candy, Starlight"
    );
    assert_eq!(
        builtins
            .iter()
            .filter(|t| store::matches_native_style(t, store::ThemeStyleFilter::Floating))
            .count(),
        2,
        "Cotton Candy, Starlight"
    );
    assert_eq!(
        builtins
            .iter()
            .filter(|t| store::matches_native_style(t, store::ThemeStyleFilter::Light))
            .count(),
        7,
        "Adaptive built-ins with light variants"
    );

    // Isolated polarity: when a themed Light palette is active in Dark app mode,
    // preview_dark_ctx uses ctx.theme() (Dark), NOT palette.dark (Light).
    let ctx = context();
    ctx.set_theme(egui::ThemePreference::Dark);
    let mut light_themed = Palette::light();
    light_themed.themed = true;
    assert!(store::preview_dark_ctx(&ctx, &light_themed));
    assert!(!store::preview_dark_ctx(&ctx, &Palette::light()));

    // Render Themes tab with NativeThemesCtx and check 3-col layout + style filter pills.
    let nt_store = NativeThemeStore::default();
    let native = Some(NativeThemesCtx {
        store: &nt_store,
        active_id: None,
    });
    let snapshot = LunaSnapshot::default();
    let index = Arc::new(Index::default());
    let mut page = PageState {
        tab: Tab::Themes,
        themes_sub: store::ThemesSubTab::BuiltIn,
        ..PageState::default()
    };
    let dark = Palette::dark();
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1040.0, 900.0),
            )),
            ..Default::default()
        },
        |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                draw_with(
                    ui,
                    &dark,
                    Locale::default(),
                    &snapshot,
                    &index,
                    NOW,
                    &mut page,
                    native,
                    None,
                    false,
                );
            });
        },
    );
    output.textures_delta.clear();
    let tree = output.platform_output.accesskit_update.unwrap();
    for pill in ["All", "Dark", "Light", "Glass", "Floating"] {
        assert!(has_text(&tree, pill), "missing style filter {pill}");
    }
    // 3 columns: first 3 built-ins (Default, AMOLED Midnight, Frosted Glass) share row 0;
    // 4th (Cotton Candy) wraps to row 1.
    let y0 = pos_of(&tree, "Default").0;
    let y2 = pos_of(&tree, "Frosted Glass").0;
    let y3 = pos_of(&tree, "Cotton Candy").0;
    assert!((y0 - y2).abs() < 4.0, "3-col row 0: y0={y0} y2={y2}");
    assert!(y3 > y0 + 180.0, "4th card wraps to row 1: y0={y0} y3={y3}");
}

#[test]
fn wave17e_ui_accent_tidal_default_and_permissions_dot_split() {
    use crate::luna::{Access, Permission};
    assert_eq!(
        ui_accent(&Palette::dark()),
        Color32::from_rgb(228, 228, 231)
    );
    assert_ne!(ui_accent(&Palette::dark()), Palette::dark().accent);
    assert_eq!(ui_accent(&Palette::light()), Palette::light().text);
    let mut themed = Palette::dark();
    themed.themed = true;
    themed.accent = Color32::from_rgb(0xF9, 0xA8, 0xD4);
    assert_eq!(ui_accent(&themed), themed.accent);

    // Passive capabilities alone produce managed_permission_count == 0 (no dot!).
    let mut normal = info("@otomir23/oneko");
    normal.permissions = vec![
        Permission::Dom,
        Permission::Network,
        Permission::PluginFiles,
    ];
    let empty_snap = LunaSnapshot::default();
    assert_eq!(drawer::managed_permission_count(&normal, &empty_snap), 0);

    // Managed grants or session denials light up the dot.
    let mut granted = normal.clone();
    granted.grants = vec![Access::OpenApi];
    assert_eq!(drawer::managed_permission_count(&granted, &empty_snap), 1);
    let mut denied_snap = LunaSnapshot::default();
    denied_snap
        .denied_permissions
        .insert(normal.name.clone(), vec![Access::OpenApi]);
    assert_eq!(drawer::managed_permission_count(&normal, &denied_snap), 1);

    // Permissions view cleanly separates Allowed permissions, Denied this session, and Capabilities,
    // and filters denied permissions out of passive lists.
    let ctx = context();
    let dark = Palette::dark();
    let mut p = info("@visiuun/true-taste");
    p.permissions = vec![Permission::Dom, Access::OpenApi.permission()];
    p.grants = vec![Access::Credentials];
    let mut p_snap = LunaSnapshot::default();
    p_snap
        .denied_permissions
        .insert(p.name.clone(), vec![Access::OpenApi]);
    let mut out = Vec::new();
    let tree = run(&ctx, vec![], |ui| {
        drawer::draw_permissions_view(ui, &dark, Locale::default(), &p, &p_snap, &mut out);
    });
    assert!(has_text(&tree, "Allowed permissions"));
    assert!(has_text(&tree, "Denied this session"));
    assert!(has_text(&tree, "Capabilities"));
    assert!(!has_text(
        &tree,
        "Uses TIDAL's official API as you (asks you first)"
    ));

    // Disabled plugin offers inline Enable plugin button inside drawer Settings view.
    let mut disabled = info("@visiuun/true-taste");
    disabled.enabled = false;
    disabled.settings = None;
    let snapshot = LunaSnapshot {
        plugins: vec![disabled],
        ..LunaSnapshot::default()
    };
    let index = Arc::new(Index::default());
    let mut page = PageState {
        drawer_plugin: Some("@visiuun/true-taste".into()),
        ..PageState::default()
    };
    page_frame_with(&ctx, &dark, &snapshot, &index, &mut page, vec![]);
    let (tree, _) = page_frame_with(&ctx, &dark, &snapshot, &index, &mut page, vec![]);
    let en_btn = find(&tree, "Enable plugin", Role::Button);
    let (_, actions) = page_frame_with(
        &ctx,
        &dark,
        &snapshot,
        &index,
        &mut page,
        vec![click(en_btn)],
    );
    assert_eq!(
        actions,
        vec![Do::SetEnabled("@visiuun/true-taste".into(), true)]
    );
}

#[test]
fn wave17e_drawer_footer_never_clips_when_confirming_or_resized_under_accent_border() {
    let ctx = context();
    let mut p = info("@visiuun/true-taste");
    p.has_settings = true;
    p.settings = Some(tree());
    p.has_stored = true;
    let snapshot = LunaSnapshot {
        plugins: vec![p],
        ..LunaSnapshot::default()
    };
    let index = Arc::new(Index::default());
    let dark = Palette::dark();
    let mut page = PageState {
        drawer_plugin: Some("@visiuun/true-taste".into()),
        confirm: Some(Confirm::ResetPlugin("@visiuun/true-taste".into())),
        ..PageState::default()
    };

    // Frame 1 at tall 1440x1200, then Frame 2 shrunk to 1024x560 while confirming Reset.
    let mut last_tree = None;
    for (w, h) in [(1440.0_f32, 1200.0_f32), (1024.0, 560.0), (1024.0, 560.0)] {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(w, h),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    draw(
                        ui,
                        &dark,
                        Locale::default(),
                        &snapshot,
                        &index,
                        NOW,
                        &mut page,
                    );
                });
            },
        );
        output.textures_delta.clear();
        last_tree = output.platform_output.accesskit_update;
    }
    let tree = last_tree.unwrap();
    let scr = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024.0, 560.0));
    let expected = drawer::drawer_rect(
        scr,
        super::super::titlebar::height(&ctx),
        super::super::player_bar::reserved_height(&ctx),
        false,
    );
    for lbl in ["Reset @visiuun/true-taste", "Cancel"] {
        let b = tree
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::Button && n.label() == Some(lbl))
            .filter_map(|(_, n)| n.bounds())
            .max_by(|a, b| a.y1.partial_cmp(&b.y1).unwrap())
            .unwrap_or_else(|| panic!("missing confirm button {lbl:?}"));
        assert!(
            b.y1 <= f64::from(expected.bottom()) - 4.0,
            "confirm button {lbl:?} ({b:?}) clips bottom of resized drawer ({expected:?})"
        );
    }
}

#[test]
fn wave18a_permissions_drawer_shows_once_grants_and_denied_programs_and_writes() {
    use crate::luna::{Access, Permission};
    let ctx = context();
    let dark = Palette::dark();
    let mut p = info("@visiuun/true-taste");
    p.permissions = vec![Permission::Dom];

    let mut snap = LunaSnapshot::default();
    snap.once_grants
        .insert(p.name.clone(), vec![Access::OpenApi]);
    snap.once_programs
        .insert(p.name.clone(), vec!["/usr/bin/mpv".into()]);
    snap.once_account_writes.insert(p.name.clone());
    snap.denied_programs
        .insert(p.name.clone(), vec!["/usr/bin/ffmpeg".into()]);
    snap.denied_account_writes.insert(p.name.clone());

    assert_eq!(drawer::managed_permission_count(&p, &snap), 5);

    let mut out = Vec::new();
    let tree = run(&ctx, vec![], |ui| {
        drawer::draw_permissions_view(ui, &dark, Locale::default(), &p, &snap, &mut out);
    });
    assert!(has_text(&tree, "Allowed permissions"));
    assert!(has_text(&tree, "Allowed programs"));
    assert!(has_text(&tree, "Denied this session"));
    assert!(has_text(&tree, "This session"));
    assert!(has_text(&tree, "/usr/bin/mpv"));
    assert!(has_text(&tree, "/usr/bin/ffmpeg"));

    let ask_again = find(&tree, "Ask again", Role::Button);
    out.clear();
    let _ = run(&ctx, vec![click(ask_again)], |ui| {
        drawer::draw_permissions_view(ui, &dark, Locale::default(), &p, &snap, &mut out);
    });
    assert_eq!(out, vec![Do::ClearDenied(p.name.clone())]);
}

/// The user types in a plugin's text setting: the plugin is told of each edit
/// and of Enter as they come, and that the field was left. The field shows
/// what was typed until the plugin has heard of it, then what the plugin made
/// of it, and keeps the focus on Enter.
#[test]
fn a_text_setting_goes_to_the_plugin_as_it_is_typed() {
    // A plain `<input>`, and Luna's own.
    for mui in [None, Some("LunaTextSetting".to_owned())] {
        let ctx = context();
        let node = |value: &str, heard| SettingsNode::Text {
            id: "field1".into(),
            meta: SettingsMeta {
                title: Some("Device".into()),
                mui: mui.clone(),
                ..SettingsMeta::default()
            },
            value: value.into(),
            secure: false,
            multiline: None,
            placeholder: None,
            heard,
        };
        let field = |update: &TreeUpdate| {
            let id = find(update, "Device", Role::TextInput);
            let of = update.nodes.iter().find(|(i, _)| *i == id);
            of.expect("the field").1.clone()
        };
        let shown = |update: &TreeUpdate| field(update).value().unwrap_or_default().to_owned();
        let (update, _) = frame(&ctx, &node("", 0), Vec::new());
        let at = field(&update).bounds().expect("its box");
        let at = egui::pos2(
            ((at.x0 + at.x1) / 2.0) as f32,
            ((at.y0 + at.y1) / 2.0) as f32,
        );
        let click = |at| {
            [true, false].map(|pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            })
        };
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let text = |t: &str| vec![egui::Event::Text(t.into())];
        frame(&ctx, &node("", 0), vec![egui::Event::PointerMoved(at)]);
        let (_, did) = frame(&ctx, &node("", 0), click(at).to_vec());
        assert_eq!(did, []);
        let (_, did) = frame(&ctx, &node("", 0), text("a"));
        let [(_, SettingValue::Field(FieldInput::Typed { text: t, edit }))] = &did[..] else {
            panic!("the edit: {did:?}");
        };
        assert_eq!(t, "a");
        let first = *edit;
        // The plugin has not heard of it yet.
        let (update, did) = frame(&ctx, &node("", 0), Vec::new());
        assert_eq!((shown(&update).as_str(), did.len()), ("a", 0));
        // It has, and writes capitals; the next letter goes after them.
        let (update, _) = frame(&ctx, &node("CODE A", first), Vec::new());
        assert_eq!(shown(&update), "CODE A");
        let (_, did) = frame(&ctx, &node("CODE A", first), text("b"));
        let [(_, SettingValue::Field(FieldInput::Typed { text: t, edit }))] = &did[..] else {
            panic!("the edit: {did:?}");
        };
        assert_eq!(t, "CODE Ab");
        let second = *edit;
        assert!(second > first);
        let said = |did| ("field1".to_string(), SettingValue::Field(did));
        let (_, did) = frame(&ctx, &node("CODE AB", second), vec![key(egui::Key::Enter)]);
        assert_eq!(did, [said(FieldInput::Key("Enter".into()))]);
        // The plugin empties the field; the user is still in it.
        let (update, _) = frame(&ctx, &node("", second), Vec::new());
        assert_eq!(shown(&update), "");
        let (_, did) = frame(&ctx, &node("", second), text("c"));
        let [(_, SettingValue::Field(FieldInput::Typed { text: t, .. }))] = &did[..] else {
            panic!("the edit: {did:?}");
        };
        assert_eq!(t, "c");
        let away = egui::pos2(5.0, 700.0);
        frame(
            &ctx,
            &node("", second),
            vec![egui::Event::PointerMoved(away)],
        );
        let (update, did) = frame(&ctx, &node("", second), click(away).to_vec());
        assert_eq!(did, [said(FieldInput::Left)]);
        // Not lost on the way, if the plugin has yet to hear of the last edit.
        assert_eq!(shown(&update), "c");
        // It is left once.
        for _ in 0..2 {
            let (_, did) = frame(&ctx, &node("", second), Vec::new());
            assert_eq!(did, []);
        }
    }
}

/// Applying a store theme that is not imported imports it, also when a
/// "Save as new" copy of it is still there.
#[test]
fn applying_a_store_theme_does_not_apply_a_saved_copy_of_it() {
    let _guard = crate::luna::themes::test_cache_lock();
    crate::luna::themes::clear_cached_themes();
    let root = crate::paths::unique_test_dir("apply-store-theme-test");
    let mut app = App::new(
        &crate::backend::Waker::default(),
        crate::paths::AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        },
        crate::settings::Settings::default(),
        crate::app::AppOptions {
            media_controls: false,
            restore_sign_in: false,
            tray: false,
        },
    );
    let url = "https://example.com/ocean.css";
    app.native_themes
        .save(crate::native_theme::NativeTheme {
            id: "user:ocean-copy".into(),
            source_url: Some(url.into()),
            ..Default::default()
        })
        .unwrap();
    let mut themes = serde_json::Map::new();
    themes.insert(
        url.into(),
        json!({ "css": ":root { --wave-color-solid-accent-fill: #c02030; }" }),
    );
    crate::luna::themes::sync_cached_themes(&themes, |_| (None, None));
    app.plugins.start_luna(root.join("luna"));
    let runtime = app.plugins.luna.clone().expect("started");
    apply_luna_theme_native(
        &mut app,
        &runtime,
        &LunaSnapshot::default(),
        &Index::default(),
        url.into(),
        true,
    );
    assert!(
        matches!(app.actions.as_slice(), [Action::ImportCssTheme { .. }]),
        "the store theme is imported"
    );
    crate::luna::themes::clear_cached_themes();
    app.backend.shutdown();
}

/// A creator's page offers the theme itself, not a saved copy of it.
#[test]
fn a_creators_theme_is_not_its_saved_copy() {
    let url = "https://raw.githubusercontent.com/someone/themes/HEAD/ocean.css";
    let index = Index {
        themes: vec![store_index::CatalogTheme {
            url: url.into(),
            name: "Ocean".into(),
            author: "someone".into(),
            ..store_index::CatalogTheme::default()
        }],
        ..Index::default()
    };
    let mut native = crate::native_theme::NativeThemeStore::default();
    for (id, expected) in [
        ("user:ocean-copy", None),
        ("luna:ocean", Some("luna:ocean")),
    ] {
        native
            .save(crate::native_theme::NativeTheme {
                id: id.into(),
                source_url: Some(url.into()),
                ..Default::default()
            })
            .unwrap();
        let ctx = NativeThemesCtx {
            store: &native,
            active_id: None,
        };
        let creators =
            creators::CreatorIndex::build(&LunaSnapshot::default(), &index, Some(ctx), 1);
        let someone = creators
            .profile(&author::AuthorId::GitHub("someone".into()))
            .expect("profile");
        assert_eq!(someone.themes.len(), 1);
        assert_eq!(someone.themes[0].native_id.as_deref(), expected);
    }
}

/// A pending install or update is settled whichever tab is shown: the creator
/// drawer starts them from the Plugins and Themes tabs too.
#[test]
fn a_pending_store_install_is_settled_on_every_tab() {
    let url = "https://a/X".to_string();
    for tab in [Tab::Plugins, Tab::Themes, Tab::Settings] {
        let ctx = context();
        let mut snapshot = LunaSnapshot::default();
        let mut page = PageState {
            tab,
            drawer_creator: Some(author::AuthorId::Name("dev".into())),
            store_pending: HashMap::from([(url.clone(), (0, 0.0))]),
            ..PageState::default()
        };
        // Still on its way: the page asks to be drawn again.
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            draw(
                ui,
                &Palette::dark(),
                Locale::default(),
                &snapshot,
                &Arc::new(Index::default()),
                NOW,
                &mut page,
            );
        });
        output.textures_delta.clear();
        assert_eq!(page.store_pending.len(), 1, "{tab:?}");
        assert!(
            output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
                <= std::time::Duration::from_millis(250),
            "{tab:?} does not wait for the outcome"
        );
        snapshot.install_outcomes = vec![InstallOutcome {
            seq: 1,
            url: url.clone(),
            result: Ok("X".into()),
        }];
        let (_, out) = page_frame(&ctx, &snapshot, &mut page, vec![]);
        assert!(page.store_pending.is_empty(), "{tab:?} keeps the spinner");
        assert!(
            out.contains(&Do::Toast("Loaded plugin X!".into())),
            "{tab:?}: {out:?}"
        );
    }
}

/// An update of a plugin that is off installs the new build and leaves the
/// plugin off: "Loaded plugin X!" was not so.
#[test]
fn an_update_of_a_plugin_that_is_off_does_not_say_it_loaded() {
    let url = "https://a/X".to_string();
    for (enabled, said) in [(true, "Loaded plugin X!"), (false, "X updated to 1.2.0")] {
        let ctx = context();
        let snapshot = LunaSnapshot {
            plugins: vec![PluginInfo {
                enabled,
                ..info("X")
            }],
            install_outcomes: vec![InstallOutcome {
                seq: 1,
                url: url.clone(),
                result: Ok("X".into()),
            }],
            ..LunaSnapshot::default()
        };
        let mut page = PageState {
            tab: Tab::Store,
            store_pending: HashMap::from([(url.clone(), (0, 0.0))]),
            ..PageState::default()
        };
        let (_, out) = page_frame(&ctx, &snapshot, &mut page, vec![]);
        assert_eq!(out, vec![Do::Toast(said.into())]);
    }
}

/// "Reload theme" on a saved copy, which is the user's own, brought back the
/// theme it was made from; without the plugin runtime it did nothing.
#[test]
fn only_an_imported_theme_can_be_reloaded() {
    let url = "https://example.com/ocean.css";
    let mut native = crate::native_theme::NativeThemeStore::default();
    for (id, name) in [("luna:ocean", "Ocean"), ("user:ocean-copy", "Ocean Copy")] {
        native
            .save(crate::native_theme::NativeTheme {
                id: id.into(),
                name: name.into(),
                source_url: Some(url.into()),
                ..Default::default()
            })
            .unwrap();
    }
    let themes = NativeThemesCtx {
        store: &native,
        active_id: None,
    };
    let offered = |name: &str, plugins: bool| {
        let ctx = context();
        let mine = store::ThemesSubTab::MyThemes;
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("standalone-themes-sub"), mine));
        let mut page = PageState {
            tab: Tab::Themes,
            themes_sub: mine,
            ..PageState::default()
        };
        let mut draw = |events| {
            run(&ctx, events, |ui| {
                let palette = Palette::dark();
                if plugins {
                    draw_with(
                        ui,
                        &palette,
                        Locale::default(),
                        &LunaSnapshot::default(),
                        &Arc::new(Index::default()),
                        NOW,
                        &mut page,
                        Some(themes),
                        None,
                        false,
                    );
                } else {
                    store::native_themes_standalone(ui, &palette, themes, &mut Vec::new());
                }
            })
        };
        draw(vec![]);
        let tree = draw(vec![]);
        let card = tree
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::Button && n.label() == Some(name))
            .find_map(|(_, n)| n.bounds())
            .unwrap_or_else(|| panic!("no card of {name}: {:?}", texts(&tree)));
        let middle = egui::pos2(
            ((card.x0 + card.x1) * 0.5) as f32,
            ((card.y0 + card.y1) * 0.5) as f32,
        );
        let hovered = draw(vec![egui::Event::PointerMoved(middle)]);
        assert!(has_text(&hovered, "Delete theme"), "{name}");
        has_text(&hovered, "Reload theme")
    };
    assert!(offered("Ocean", true));
    assert!(!offered("Ocean Copy", true));
    assert!(!offered("Ocean", false), "nothing fetches it");
}

/// Plugin `Xylo` by Dev, listed by two stores and installed from `from`, with
/// a newer build waiting.
fn xylo_installed_from(from: &str) -> LunaSnapshot {
    let mut a = listed("https://a/Xylo", "Xylo", "Dev");
    a.installed = true;
    let mut b = listed("https://b/Xylo", "Xylo", "Dev");
    b.installed = true;
    let mut plugin = info("Xylo");
    plugin.url = from.into();
    plugin.author = Some("Dev".into());
    plugin.update_available = true;
    LunaSnapshot {
        stores: vec![
            store_of("https://a", vec![a]),
            store_of("https://b", vec![b]),
        ],
        plugins: vec![plugin],
        ..LunaSnapshot::default()
    }
}

/// Press `Update Xylo` on a settled page; what it did.
fn press_update_xylo(snapshot: &LunaSnapshot, page: &mut PageState) -> Vec<Do> {
    let ctx = context();
    page_frame(&ctx, snapshot, page, vec![]);
    page_frame(&ctx, snapshot, page, vec![]);
    press(&ctx, snapshot, page, "Update Xylo", Role::Button)
}

/// An Update button updates the installed plugin from where it was installed,
/// whatever address the listing has.
#[test]
fn update_buttons_use_the_installed_plugins_address() {
    let from = "https://b/Xylo";
    // The creator drawer lists the first store's copy.
    let snapshot = xylo_installed_from(from);
    let mut page = PageState {
        tab: Tab::Plugins,
        drawer_creator: Some(author::AuthorId::Name("dev".into())),
        ..PageState::default()
    };
    let out = press_update_xylo(&snapshot, &mut page);
    assert_eq!(out, vec![Do::Update(from.into())], "creator drawer");
    assert!(page.store_pending.contains_key(from));

    // Installed from an address no store lists: the Store card and the Store
    // detail drawer.
    let direct = "https://direct/Xylo";
    let snapshot = xylo_installed_from(direct);
    let mut page = PageState {
        tab: Tab::Store,
        ..PageState::default()
    };
    let out = press_update_xylo(&snapshot, &mut page);
    assert_eq!(out, vec![Do::Update(direct.into())], "store card");
    assert!(page.store_pending.contains_key(direct));

    let mut page = PageState {
        tab: Tab::Settings,
        drawer_store_plugin: Some("https://a/Xylo".into()),
        ..PageState::default()
    };
    let out = press_update_xylo(&snapshot, &mut page);
    assert_eq!(out, vec![Do::Update(direct.into())], "store detail drawer");
    assert!(page.store_pending.contains_key(direct));
}

/// What a plugin once tried to use, but was refused or only allowed for that
/// session, is not listed as allowed.
#[test]
fn permissions_do_not_list_what_was_never_granted_as_allowed() {
    use crate::luna::{Access, Permission};
    let palette = Palette::dark();
    let draw = |plugin: &PluginInfo| {
        let ctx = context();
        let mut out = Vec::new();
        run(&ctx, vec![], |ui| {
            extras(ui, &palette, Locale::default(), plugin, &mut out)
        })
    };
    for perm in [
        Permission::RunPrograms,
        Permission::AccountWrites,
        Permission::TidalSignIn,
        Permission::SaveAudio,
    ] {
        let mut plugin = info("Refused");
        plugin.permissions = vec![perm];
        let tree = draw(&plugin);
        assert!(!has_text(&tree, "Allowed permissions"), "{perm:?}");
        assert!(!has_text(&tree, perm.describe()), "{perm:?}");
    }
    // Beside a real grant, only the granted one is summed up.
    let mut plugin = info("Partly");
    plugin.permissions = vec![Permission::TidalSignIn, Permission::RunPrograms];
    plugin.grants = vec![Access::Credentials];
    let tree = draw(&plugin);
    assert!(has_text(&tree, Permission::TidalSignIn.describe()));
    assert!(!has_text(&tree, Permission::RunPrograms.describe()));
}

/// Reloading the local dev store must not save its address as a store of its
/// own.
#[test]
fn reloading_the_dev_store_does_not_add_it_as_a_store() {
    let snapshot = LunaSnapshot {
        dev_store: Some(store("http://127.0.0.1:3000", "Mine [DEV]", vec![])),
        ..LunaSnapshot::default()
    };
    let mut page = PageState {
        tab: Tab::Store,
        store_sub: store::StoreSubTab::Stores,
        ..PageState::default()
    };
    let out = press(
        &context(),
        &snapshot,
        &mut page,
        "Reload store",
        Role::Button,
    );
    assert!(!out.iter().any(|d| matches!(d, Do::AddStore(_))), "{out:?}");
    assert_eq!(out, vec![Do::ReloadDevStore]);
}

/// `Popular` waits for the stars: until they load the list is sorted by
/// update, and the choice itself is not changed.
#[test]
fn popular_stays_chosen_while_the_stars_have_not_loaded() {
    use crate::plugins::store_index::PluginDates;
    let alpha = listed("https://a/Alpha", "Alpha", "Dev");
    let zulu = listed("https://a/Zulu", "Zulu", "Dev");
    let snapshot = LunaSnapshot {
        stores: vec![store_of("https://a", vec![alpha, zulu])],
        ..LunaSnapshot::default()
    };
    let index = |stars: u32| {
        let dates = |updated: i64, stars: u32| PluginDates {
            updated: Some(updated),
            stars,
            ..PluginDates::default()
        };
        Arc::new(Index {
            plugins: HashMap::from([
                ("https://a/Alpha".to_string(), dates(NOW - 86_400, 0)),
                ("https://a/Zulu".to_string(), dates(NOW - 864_000, stars)),
            ]),
            themes: vec![store_index::CatalogTheme {
                url: "https://a/one.css".into(),
                name: "One".into(),
                author: "Dev".into(),
                stars,
                ..store_index::CatalogTheme::default()
            }],
            ..Index::default()
        })
    };
    for tab in [Tab::Store, Tab::Themes] {
        let ctx = context();
        let mut page = PageState {
            tab,
            themes_sub: store::ThemesSubTab::Community,
            ..PageState::default()
        };
        let dark = Palette::dark();
        page_frame_with(&ctx, &dark, &snapshot, &index(0), &mut page, vec![]);
        let (tree, _) = page_frame_with(&ctx, &dark, &snapshot, &index(90), &mut page, vec![]);
        let chosen = if tab == Tab::Store {
            page.plugin_sort
        } else {
            page.theme_sort
        };
        assert_eq!(chosen, store::Sort::Popular, "{tab:?}");
        if tab == Tab::Store {
            assert!(pos_of(&tree, "Install Zulu") < pos_of(&tree, "Install Alpha"));
        }
    }
}

/// Every run of text the page paints at rest in a column `column` points
/// wide, with where it is.
fn painted_text(
    snapshot: &LunaSnapshot,
    index: &Arc<Index>,
    page: &mut PageState,
    locale: Locale,
    column: f32,
) -> Vec<(String, egui::Rect)> {
    fn walk(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
            egui::Shape::Text(t) => {
                let r = t.visual_bounding_rect();
                if r.is_positive() && r.intersects(clip) {
                    out.push((t.galley.text().to_string(), r));
                }
            }
            _ => {}
        }
    }
    let ctx = context();
    let mut found = Vec::new();
    for _ in 0..4 {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    // The test panel pads the page by 8 on each side.
                    egui::vec2(column + 16.0, 1800.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    draw(ui, &Palette::dark(), locale, snapshot, index, NOW, page);
                });
            },
        );
        output.textures_delta.clear();
        found.clear();
        for c in &output.shapes {
            walk(&c.shape, c.clip_rect, &mut found);
        }
    }
    found
}

/// At the window's smallest size the page's column is 472 points, and 283 with
/// the lyrics panel open. Nothing may run off it or be drawn over something
/// else, in any language.
#[test]
fn the_narrowest_page_keeps_its_text_inside_and_apart() {
    use clap::ValueEnum as _;
    let (snapshot, index) = fixture::sample(NOW);
    let index = Arc::new(index);
    let mut wrong = Vec::new();
    for (locale, column) in Locale::value_variants()
        .iter()
        .flat_map(|l| [283.0_f32, 340.0, 410.0, 472.0].map(move |w| (l, w)))
    {
        for (tab, stores, mine) in [
            (Tab::Plugins, false, false),
            (Tab::Store, false, false),
            (Tab::Store, true, false),
            (Tab::Themes, false, false),
            (Tab::Themes, false, true),
            (Tab::Settings, false, false),
        ] {
            let mut page = PageState {
                tab,
                ..PageState::default()
            };
            if stores {
                page.store_sub = store::StoreSubTab::Stores;
            }
            if mine {
                page.themes_sub = store::ThemesSubTab::MyThemes;
            }
            let texts = painted_text(&snapshot, &index, &mut page, *locale, column);
            assert!(!texts.is_empty());
            let at = format!("{locale:?} {column} {tab:?} stores={stores} mine={mine}");
            for (i, (a, r)) in texts.iter().enumerate() {
                if r.left() < 8.0 - 1.5 || r.right() > 8.0 + column + 1.5 {
                    wrong.push(format!(
                        "{at}: {a:?} runs off at {}..{}",
                        r.left(),
                        r.right()
                    ));
                }
                for (b, q) in &texts[i + 1..] {
                    let o = r.intersect(*q);
                    if o.width() > 2.0 && o.height() > 3.0 {
                        wrong.push(format!("{at}: {a:?} is drawn over {b:?}"));
                    }
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} faults:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// Where a settings row has room for one line, its switch and the text beside
/// it are level with its button.
#[test]
fn a_settings_row_with_room_keeps_its_controls_level() {
    let (snapshot, index) = fixture::sample(NOW);
    let mut page = PageState {
        tab: Tab::Settings,
        ..PageState::default()
    };
    let texts = painted_text(
        &snapshot,
        &Arc::new(index),
        &mut page,
        Locale::default(),
        900.0,
    );
    let middle = |what: &str| {
        let found = texts.iter().find(|(text, _)| text == what);
        found.unwrap_or_else(|| panic!("no {what:?}")).1.center().y
    };
    let off = middle("Include plugin code") - middle("Export Settings");
    assert!(off.abs() < 2.0, "{off} lower than the button");
}
