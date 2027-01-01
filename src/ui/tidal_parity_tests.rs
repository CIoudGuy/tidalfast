use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use egui::{Key, Modifiers, Pos2, Rect, pos2, vec2};

use crate::api::models::{
    Album, Artist, ArtistRef, Mix, Owner, PlayableItem, Playlist, Profile, SavedAlbum, ShelfItem,
    Track,
};
use crate::app::{App, AppOptions};
use crate::backend::{AuthStatus, Event};
use crate::model::{
    Action, AlbumPage, ArtistPage, ArtistSection, Credit, Dialog, Loadable, Page, PagedList,
    TrackCredits,
};
use crate::paths::AppDirs;
use crate::settings::{Settings, ThemeChoice};

struct Harness {
    root: PathBuf,
    ctx: egui::Context,
    app: App,
    screen: Rect,
    nodes: HashMap<egui::accesskit::NodeId, egui::accesskit::Node>,
    root_id: Option<egui::accesskit::NodeId>,
    focus: egui::accesskit::NodeId,
}

impl Harness {
    fn new(tag: &str) -> Self {
        let root = crate::paths::unique_test_dir(tag);
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let waker = crate::backend::Waker::default();
        waker.attach(&ctx);
        let mut app = App::new(
            &waker,
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        );
        app.attach(&ctx);
        app.motion.force(true);
        crate::motion::apply(&ctx, true);
        app.offline = true;
        app.network_reachable = false;
        app.reveal_theme_changes = false;
        app.auth = AuthStatus::Connected {
            username: "Demo".into(),
        };
        app.user = Some(crate::api::models::User {
            id: "100".into(),
            display_name: Some("Demo".into()),
            ..Default::default()
        });
        Self {
            root,
            ctx,
            app,
            screen: Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0)),
            nodes: HashMap::new(),
            root_id: None,
            focus: egui::accesskit::NodeId(0),
        }
    }

    fn record_tree(&mut self, output: &egui::FullOutput) {
        let Some(update) = output.platform_output.accesskit_update.as_ref() else {
            return;
        };
        if let Some(tree) = &update.tree {
            self.nodes.clear();
            self.root_id = Some(tree.root);
        }
        for (id, node) in &update.nodes {
            self.nodes.insert(*id, node.clone());
        }
        self.focus = update.focus;
    }

    fn active_nodes(&self) -> Vec<(egui::accesskit::NodeId, &egui::accesskit::Node)> {
        let Some(root) = self.root_id else {
            return self.nodes.iter().map(|(id, n)| (*id, n)).collect();
        };
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(node) = self.nodes.get(&id) {
                out.push((id, node));
                for &child in node.children() {
                    stack.push(child);
                }
            }
        }
        out
    }

    fn button_rect(&self, label: &str) -> Option<Rect> {
        self.active_nodes().into_iter().find_map(|(_, node)| {
            (node.label() == Some(label)
                && matches!(
                    node.role(),
                    egui::accesskit::Role::Button
                        | egui::accesskit::Role::Link
                        | egui::accesskit::Role::Tab
                ))
            .then(|| node.bounds())
            .flatten()
            .map(|b| {
                Rect::from_min_max(
                    pos2(b.x0 as f32, b.y0 as f32),
                    pos2(b.x1 as f32, b.y1 as f32),
                )
            })
        })
    }

    fn button_center(&self, label: &str) -> Option<Pos2> {
        self.button_rect(label).map(|r| r.center())
    }

    fn has_label_containing(&self, needle: &str) -> bool {
        self.active_nodes().into_iter().any(|(_, node)| {
            node.label().is_some_and(|l| l.contains(needle))
                || node.value().is_some_and(|v| v.contains(needle))
        })
    }

    fn run_ui(
        &mut self,
        events: Vec<egui::Event>,
        mut f: impl FnMut(&mut App, &mut egui::Ui),
    ) -> egui::FullOutput {
        let mut output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(self.screen),
                events,
                ..Default::default()
            },
            |ui| f(&mut self.app, ui),
        );
        output.textures_delta.clear();
        self.record_tree(&output);
        for action in std::mem::take(&mut self.app.actions) {
            self.app.apply(action, &self.ctx);
        }
        output
    }

    fn full_frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        let mut output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(self.screen),
                events,
                ..Default::default()
            },
            |ui| self.app.frame_ui(ui),
        );
        output.textures_delta.clear();
        self.record_tree(&output);
        output
    }

    fn click_full(&mut self, pos: Pos2) -> egui::FullOutput {
        self.full_frame(vec![egui::Event::PointerMoved(pos)]);
        self.full_frame(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ]);
        self.full_frame(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ]);
        self.full_frame(vec![])
    }

    fn click_ui(
        &mut self,
        pos: Pos2,
        f: &mut impl FnMut(&mut App, &mut egui::Ui),
    ) -> egui::FullOutput {
        self.run_ui(vec![egui::Event::PointerMoved(pos)], |app, ui| f(app, ui));
        self.run_ui(
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
            |app, ui| f(app, ui),
        );
        self.run_ui(
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
            ],
            |app, ui| f(app, ui),
        )
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn sample_track(id: &str, name: &str) -> Track {
    Track {
        uri: format!("tidal:track:{id}"),
        id: Some(id.to_string()),
        name: name.to_string(),
        artists: vec![ArtistRef {
            id: Some("42".into()),
            name: "Artist One".into(),
            ..Default::default()
        }],
        duration_ms: 210_000,
        ..Default::default()
    }
}

#[test]
fn avatar_menu_logout_opens_confirmation_before_signout() {
    let mut h = Harness::new("parity-avatar-logout");
    h.full_frame(vec![]);
    let avatar_pos = h.button_center("Account").expect("account menu button");
    h.click_full(avatar_pos);
    let logout_pos = h
        .button_center("Log out")
        .expect("Log out row in avatar menu");
    h.click_full(logout_pos);
    h.full_frame(vec![]);

    assert!(matches!(h.app.dialog, Some(Dialog::ConfirmSignOut)));
    assert!(
        h.app.is_connected(),
        "avatar Log out must ask for confirmation before signing out"
    );
    assert!(h.button_center("Cancel").is_some());
    assert!(h.button_center("Log out").is_some());

    // Next frame keeps modal intact.
    h.full_frame(vec![]);
    assert!(matches!(h.app.dialog, Some(Dialog::ConfirmSignOut)));
    assert!(h.button_center("Cancel").is_some());
}

#[test]
fn settings_account_sign_out_opens_confirmation_before_signout() {
    let mut h = Harness::new("parity-settings-signout");
    h.screen = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 1200.0));
    h.app.open(Page::Settings);
    h.full_frame(vec![]);
    let account_tab = h.button_center("Account").expect("Account tab in Settings");
    h.click_full(account_tab);
    let sign_out_pos = h
        .button_center("Sign out")
        .expect("Sign out button in Settings");
    h.click_full(sign_out_pos);
    h.full_frame(vec![]);

    assert!(matches!(h.app.dialog, Some(Dialog::ConfirmSignOut)));
    assert!(
        h.app.is_connected(),
        "Settings Sign out must confirm before dispatching SignOut"
    );
}

#[test]
fn logout_confirmation_escape_backdrop_cancel_and_confirm() {
    let mut h = Harness::new("parity-logout-modal");
    h.app.dialog = Some(Dialog::ConfirmSignOut);
    h.full_frame(vec![]);
    h.full_frame(vec![]);
    let cancel_node = h
        .active_nodes()
        .into_iter()
        .find(|(_, n)| n.label() == Some("Cancel") && n.role() == egui::accesskit::Role::Button)
        .map(|(id, _)| id)
        .expect("Cancel button");
    assert_eq!(h.focus, cancel_node, "Cancel should default-focus");

    // Escape closes cleanly without signing out.
    h.full_frame(vec![egui::Event::Key {
        key: Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    assert!(h.app.dialog.is_none());
    assert!(h.app.is_connected());

    // Backdrop click outside dialog closes cleanly without signing out.
    h.app.dialog = Some(Dialog::ConfirmSignOut);
    h.full_frame(vec![]);
    h.full_frame(vec![]);
    h.click_full(pos2(8.0, 8.0));
    assert!(h.app.dialog.is_none());
    assert!(h.app.is_connected());

    // Cancel button closes cleanly without signing out.
    h.app.dialog = Some(Dialog::ConfirmSignOut);
    h.app.open(Page::Search);
    h.full_frame(vec![]);
    h.full_frame(vec![]);
    let cancel_pos = h.button_center("Cancel").expect("Cancel pill");
    h.click_full(cancel_pos);
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.page(), &Page::Search);
    assert!(h.app.is_connected());

    // Confirming "Log out" dispatches Action::SignOut, resets page to Home, and closes dialog.
    h.app.dialog = Some(Dialog::ConfirmSignOut);
    h.app.open(Page::Search);
    h.full_frame(vec![]);
    h.full_frame(vec![]);
    let confirm_pos = h
        .button_center("Log out")
        .expect("destructive Log out pill");
    h.click_full(confirm_pos);
    assert!(h.app.dialog.is_none());
    assert_eq!(
        h.app.page(),
        &Page::Home,
        "confirming Log out must dispatch Action::SignOut and reset history to Home"
    );
}

#[test]
fn track_menu_shows_credits_for_any_numeric_track_and_hides_non_numeric() {
    let mut h = Harness::new("parity-track-credits-menu");
    let numeric_other = PlayableItem::Track(sample_track("987654", "Any Other Song").into());
    h.run_ui(vec![], |app, ui| {
        crate::ui::widgets::item_menu(ui, app, &numeric_other, None, None);
    });
    let credits_pos = h
        .button_center("Credits")
        .expect("Credits must be shown for any numeric TIDAL track");
    let mut draw = |app: &mut App, ui: &mut egui::Ui| {
        crate::ui::widgets::item_menu(ui, app, &numeric_other, None, None);
    };
    h.click_ui(credits_pos, &mut draw);
    assert!(
        matches!(&h.app.dialog, Some(Dialog::TrackCredits { track }) if track.uri == "tidal:track:987654")
    );

    // Non-numeric demo/local track (not playing) hides Credits cleanly.
    let local_track = PlayableItem::Track(
        Track {
            uri: "tidal:track:local-demo".into(),
            id: None,
            name: "Local File".into(),
            ..Default::default()
        }
        .into(),
    );
    h.run_ui(vec![], |app, ui| {
        crate::ui::widgets::item_menu(ui, app, &local_track, None, None);
    });
    assert!(h.button_center("Credits").is_none());

    // Video URI item hides Credits cleanly.
    let video = PlayableItem::Track(
        Track {
            uri: "tidal:video:12345".into(),
            id: Some("12345".into()),
            name: "Music Video".into(),
            ..Default::default()
        }
        .into(),
    );
    h.run_ui(vec![], |app, ui| {
        crate::ui::widgets::item_menu(ui, app, &video, None, None);
    });
    assert!(h.button_center("Credits").is_none());
}

#[test]
fn track_credits_dialog_renders_contributors_navigates_and_drops_stale_responses() {
    let mut h = Harness::new("parity-credits-dialog");
    h.app.offline = false;
    let t1 = sample_track("111", "First");
    let t2 = sample_track("222", "Second");

    h.app.open_track_credits(t1.clone());
    let first_serial = h.app.track_credits_serial;
    h.app.open_track_credits(t2.clone());
    assert!(h.app.track_credits_serial > first_serial);

    // Deliver stale response for t1 -> must be ignored.
    h.app.handle_backend_events(vec![Event::TrackCredits {
        uri: t1.uri.clone(),
        serial: first_serial,
        result: Ok(TrackCredits {
            roles: vec![Credit {
                role: "Stale Role".into(),
                contributors: vec![ArtistRef {
                    id: Some("999".into()),
                    name: "Stale Artist".into(),
                    ..Default::default()
                }],
            }],
            ..Default::default()
        }),
    }]);
    assert!(matches!(h.app.track_credits, Loadable::Loading));

    // Deliver current response for t2.
    h.app.handle_backend_events(vec![Event::TrackCredits {
        uri: t2.uri.clone(),
        serial: h.app.track_credits_serial,
        result: Ok(TrackCredits {
            roles: vec![Credit {
                role: "Producer".into(),
                contributors: vec![ArtistRef {
                    id: Some("777".into()),
                    name: "Alice Producer".into(),
                    ..Default::default()
                }],
            }],
            released: Some("2025".into()),
            label: Some("Warp".into()),
        }),
    }]);

    h.full_frame(vec![]);
    h.full_frame(vec![]);
    assert!(!h.has_label_containing("Stale"));
    assert!(h.has_label_containing("Producer"));
    assert!(h.has_label_containing("2025"));
    assert!(h.has_label_containing("Warp"));
    let link_pos = h
        .button_center("Alice Producer")
        .expect("clickable contributor link");
    h.click_full(link_pos);
    assert!(h.app.dialog.is_none(), "clicking contributor closes dialog");
    assert_eq!(h.app.page(), &Page::Artist("777".into()));
}

#[test]
fn track_credits_dialog_handles_offline_404_and_network_errors() {
    let mut h = Harness::new("parity-credits-errors");
    let track = sample_track("333", "Error Track");

    // Offline mode error offers Go online.
    h.app.offline = false;
    h.app.settings.offline_mode = true;
    h.app.open_track_credits(track.clone());
    assert!(matches!(h.app.track_credits, Loadable::Failed(_)));
    h.full_frame(vec![]);
    h.full_frame(vec![]);
    let go_online = h.button_center("Go online").expect("Go online button");
    h.click_full(go_online);
    assert!(!h.app.settings.offline_mode);

    // 404 shows empty/friendly message + Try again.
    h.app.open_track_credits(track);
    h.app.track_credits = Loadable::Failed("HTTP 404 Not Found".into());
    h.full_frame(vec![]);
    h.full_frame(vec![]);
    assert!(h.has_label_containing("No credits for this track."));
    assert!(h.button_center("Try again").is_some());

    // Network error sanitizes URLs + offers Try again.
    h.app.track_credits = Loadable::Failed(
        "error sending request for url (https://api.tidal.com/v1/tracks/333/credits)".into(),
    );
    h.full_frame(vec![]);
    h.full_frame(vec![]);
    assert!(!h.has_label_containing("https://"));
    assert!(h.has_label_containing("Network connection error"));
    assert!(h.button_center("Try again").is_some());
}

#[test]
fn card_hover_heart_and_more_do_not_bleed_clicks_and_keep_popup_open() {
    let mut h = Harness::new("parity-card-hover");
    let album = ShelfItem::Album(Album {
        uri: "tidal:album:555".into(),
        id: "555".into(),
        name: "Hover Album".into(),
        artists: vec![ArtistRef {
            id: Some("10".into()),
            name: "Artist".into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    h.app.saved.insert("tidal:album:555".into(), false);

    // Hover card at center so overlay appears via home::tidal_card_marked.
    h.run_ui(vec![], |app, ui| {
        crate::ui::home::tidal_card_marked(app, ui, &album, false, Default::default());
    });
    let card_box = h.button_rect("Hover Album, Artist").expect("card rect");
    h.run_ui(
        vec![egui::Event::PointerMoved(card_box.center())],
        |app, ui| {
            crate::ui::home::tidal_card_marked(app, ui, &album, false, Default::default());
        },
    );
    assert!(h.button_center("Add to My Collection").is_some());
    assert!(h.button_center("More options").is_some());

    // Direct widgets::card test to verify click isolation & popup lifetime.
    let last_card = std::cell::Cell::new(None);
    let mut draw = |app: &mut App, ui: &mut egui::Ui| {
        let more_id = crate::ui::widgets::menu_id(ui, "test-more", "tidal:album:555");
        let mut cover = crate::ui::widgets::CardCover::square(false);
        cover.heart = Some(app.is_saved("tidal:album:555"));
        cover.more_menu = Some(more_id);
        let resp = crate::ui::widgets::card(ui, app, None, "Hover Album", "Artist", cover);
        if resp.heart {
            app.actions
                .push(Action::ToggleSaved("tidal:album:555".into()));
        }
        if let Some(more) = &resp.more {
            crate::ui::widgets::menu_popup(more)
                .id(more_id)
                .frame(crate::ui::widgets::menu_frame(&app.palette))
                .show(|ui| {
                    let _ = crate::ui::widgets::menu_item(ui, &app.palette, None, "Add to queue");
                });
        }
        last_card.set(Some((resp.clicked, resp.play, resp.heart, more_id)));
    };

    h.run_ui(vec![], &mut draw);
    let direct_rect = h
        .button_rect("Hover Album, Artist")
        .expect("direct card rect");
    h.run_ui(
        vec![egui::Event::PointerMoved(direct_rect.center())],
        &mut draw,
    );
    let heart_direct = h
        .button_center("Add to My Collection")
        .expect("direct Heart");
    let more_direct = h.button_center("More options").expect("direct ...");

    h.click_ui(heart_direct, &mut draw);
    let (clicked, play, heart, _) = last_card.get().unwrap();
    assert!(heart, "Heart button must trigger");
    assert!(!clicked, "Heart click must not bleed to card.clicked");
    assert!(!play, "Heart click must not trigger card.play");
    assert_eq!(h.app.is_saved("tidal:album:555"), Some(true));

    // Click ... without bleeding, and keep popup open when pointer leaves card.
    h.click_ui(more_direct, &mut draw);
    let (clicked, play, heart, more_id) = last_card.get().unwrap();
    assert!(!clicked && !play && !heart);
    assert!(egui::Popup::is_id_open(&h.ctx, more_id));

    h.run_ui(
        vec![egui::Event::PointerMoved(pos2(900.0, 700.0))],
        &mut draw,
    );
    assert!(
        egui::Popup::is_id_open(&h.ctx, more_id),
        "moving cursor out of card while ... popup is open must keep popup alive"
    );
    assert!(h.has_label_containing("Add to queue"));
}

#[test]
fn card_hover_handles_none_saved_luna_hiding_light_theme_and_narrow_width() {
    let mut h = Harness::new("parity-card-edge-cases");
    h.app.apply(Action::SetTheme(ThemeChoice::Light), &h.ctx);
    h.screen = Rect::from_min_size(Pos2::ZERO, vec2(120.0, 300.0));

    // is_saved == None renders unsaved Heart cleanly at narrow width and light theme.
    h.run_ui(vec![], |app, ui| {
        let more_id = crate::ui::widgets::menu_id(ui, "narrow-more", "tidal:album:1");
        let mut cover = crate::ui::widgets::CardCover::square(false);
        cover.heart = Some(app.is_saved("tidal:album:1"));
        cover.more_menu = Some(more_id);
        crate::ui::widgets::card(ui, app, None, "Narrow Album", "Artist", cover);
    });
    let narrow_rect = h
        .button_rect("Narrow Album, Artist")
        .expect("narrow card rect");
    h.run_ui(
        vec![egui::Event::PointerMoved(narrow_rect.center())],
        |app, ui| {
            let more_id = crate::ui::widgets::menu_id(ui, "narrow-more", "tidal:album:1");
            let mut cover = crate::ui::widgets::CardCover::square(false);
            cover.heart = Some(app.is_saved("tidal:album:1"));
            cover.more_menu = Some(more_id);
            crate::ui::widgets::card(ui, app, None, "Narrow Album", "Artist", cover);
        },
    );
    let play_rect = h.button_rect("Play");
    let heart_rect = h.button_rect("Add to My Collection");
    let more_rect = h.button_rect("More options");
    if let (Some(p), Some(hr)) = (play_rect, heart_rect) {
        assert!(
            p.right() <= hr.left(),
            "Play and Heart must never overlap: {p:?} vs {hr:?}"
        );
    }
    if let (Some(p), Some(mr)) = (play_rect, more_rect) {
        assert!(
            p.right() <= mr.left(),
            "Play and ... must never overlap: {p:?} vs {mr:?}"
        );
    }

    // Luna DOM hiding hides card_favorite(0) and card_menu(0).
    let mut lh = Harness::new("parity-card-luna");
    lh.screen = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0));
    let mut overlay = crate::luna::dom::DomOverlay::default();
    let hidden_override = crate::luna::dom::HostOverride {
        style: crate::luna::dom::Style {
            display: Some("none".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    overlay.hosts.insert(
        crate::luna::dom_anchors::keys::card_favorite(0),
        hidden_override.clone(),
    );
    overlay.hosts.insert(
        crate::luna::dom_anchors::keys::card_menu(0),
        hidden_override,
    );
    crate::ui::plugin_dom::test_overlay(Some(overlay));
    lh.run_ui(vec![], |app, ui| {
        crate::ui::plugin_dom::test_page_frame();
        let more_id = crate::ui::widgets::menu_id(ui, "luna-more", "tidal:album:1");
        let mut cover = crate::ui::widgets::CardCover::square(false);
        cover.heart = Some(Some(false));
        cover.more_menu = Some(more_id);
        crate::ui::widgets::card(ui, app, None, "Luna Album", "Artist", cover);
    });
    let luna_rect = lh
        .button_rect("Luna Album, Artist")
        .expect("luna card rect");
    lh.run_ui(
        vec![egui::Event::PointerMoved(luna_rect.center())],
        |app, ui| {
            crate::ui::plugin_dom::test_page_frame();
            let more_id = crate::ui::widgets::menu_id(ui, "luna-more", "tidal:album:1");
            let mut cover = crate::ui::widgets::CardCover::square(false);
            cover.heart = Some(Some(false));
            cover.more_menu = Some(more_id);
            crate::ui::widgets::card(ui, app, None, "Luna Album", "Artist", cover);
        },
    );
    crate::ui::plugin_dom::test_overlay(None);
    assert!(lh.button_rect("Add to My Collection").is_none());
    assert!(lh.button_rect("More options").is_none());
}

#[test]
fn profile_follow_and_share_copy_link() {
    let mut h = Harness::new("parity-profile");
    h.app.profiles.insert(
        "202".into(),
        Loadable::Loaded(Profile {
            id: "202".into(),
            name: "Guest Artist".into(),
            artist_id: Some("999".into()),
            ..Default::default()
        }),
    );
    h.app.profiles.insert(
        "100".into(),
        Loadable::Loaded(Profile {
            id: "100".into(),
            name: "Demo".into(),
            artist_id: Some("888".into()),
            ..Default::default()
        }),
    );

    h.run_ui(vec![], |app, ui| {
        crate::ui::profile::show(app, ui, "202");
    });
    let follow_pos = h
        .button_center("Follow")
        .expect("Follow pill on linked profile");
    let share_pos = h.button_center("Share").expect("Share pill on profile");

    let mut draw_other = |app: &mut App, ui: &mut egui::Ui| {
        crate::ui::profile::show(app, ui, "202");
    };
    h.click_ui(follow_pos, &mut draw_other);
    h.run_ui(vec![], &mut draw_other);
    assert_eq!(h.app.is_saved("tidal:artist:999"), Some(true));
    assert!(h.button_center("Following").is_some());

    h.click_ui(share_pos, &mut draw_other);
    let after_share = h.run_ui(vec![], &mut draw_other);
    assert!(
        after_share
            .platform_output
            .commands
            .contains(&egui::OutputCommand::CopyText(
                "https://tidal.com/user/202".into()
            ))
    );

    // Own profile offers My Activity and Share, never Follow.
    h.run_ui(vec![], |app, ui| {
        crate::ui::profile::show(app, ui, "100");
    });
    assert!(h.button_center("My Activity").is_some());
    assert!(h.button_center("Share").is_some());
    assert!(h.button_center("Follow").is_none());
}

#[test]
fn shortcuts_ctrl_brackets_navigate_back_and_forward() {
    let mut h = Harness::new("parity-shortcuts");
    h.app.open(Page::Search);
    assert_eq!(h.app.page(), &Page::Search);

    h.full_frame(vec![egui::Event::Key {
        key: Key::OpenBracket,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    }]);
    assert_eq!(h.app.page(), &Page::Home);

    h.full_frame(vec![egui::Event::Key {
        key: Key::CloseBracket,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    }]);
    assert_eq!(h.app.page(), &Page::Search);
}

#[test]
fn spatial_badges_disclose_stereo_without_breaking_quality_badge() {
    use crate::ui::collection::{QualityBadge, SpatialBadge};

    let atmos = vec!["LOSSLESS".into(), "DOLBY_ATMOS".into()];
    assert_eq!(QualityBadge::of(&atmos), Some(QualityBadge::High));
    let badge = SpatialBadge::of(&atmos).expect("DOLBY_ATMOS spatial badge");
    assert_eq!(badge, SpatialBadge::DolbyAtmos);
    assert!(badge.label().contains("PLAYS AS STEREO"));

    let sony = vec!["SONY_360RA".into()];
    assert_eq!(QualityBadge::of(&sony), None);
    let badge360 = SpatialBadge::of(&sony).expect("SONY_360RA spatial badge");
    assert_eq!(badge360, SpatialBadge::Sony360);
    assert!(badge360.label().contains("PLAYS AS STEREO"));
}

#[test]
fn collection_and_artist_cards_offer_hover_heart_and_more_without_click_bleed() {
    let mut h = Harness::new("parity-collection-artist-hover");
    let album = Album {
        uri: "tidal:album:701".into(),
        id: "701".into(),
        name: "Col Album".into(),
        artists: vec![ArtistRef {
            id: Some("10".into()),
            name: "Artist".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let playlist = Playlist {
        uri: "tidal:playlist:702".into(),
        id: "702".into(),
        name: "Col Playlist".into(),
        owner: Owner {
            id: Some("other-user".into()),
            display_name: Some("Curator".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let mix = Mix {
        uri: "tidal:mix:703".into(),
        id: "703".into(),
        name: "Col Mix".into(),
        subtitle: Some("Mix sub".into()),
        ..Default::default()
    };

    h.app.library.albums = PagedList {
        items: vec![SavedAlbum {
            added_at: None,
            album: album.clone(),
        }],
        loaded_once: true,
        ..Default::default()
    };
    h.app.library.playlists = Loadable::Loaded(vec![playlist.clone()]);
    h.app.library.mixes = PagedList {
        items: vec![mix],
        loaded_once: true,
        ..Default::default()
    };

    for (page, card_label, uri) in [
        (Page::Albums, "Col Album, Artist", "tidal:album:701"),
        (
            Page::Playlists,
            "Col Playlist, Curator",
            "tidal:playlist:702",
        ),
        (Page::Mixes, "Col Mix, Mix sub", "tidal:mix:703"),
    ] {
        h.app.saved.insert(uri.into(), false);
        h.app.open(page.clone());
        h.full_frame(vec![]);
        let card_rect = h.button_rect(card_label).expect(card_label);
        h.full_frame(vec![egui::Event::PointerMoved(card_rect.center())]);
        let heart_pos = h
            .button_center("Add to My Collection")
            .expect("collection card hover Heart");
        assert!(
            h.button_center("More options").is_some(),
            "collection card hover ... missing on {card_label}"
        );
        h.click_full(heart_pos);
        assert_eq!(h.app.is_saved(uri), Some(true));
        assert_eq!(
            h.app.page(),
            &page,
            "Heart click on {card_label} must not bleed to navigation"
        );
    }

    // Artist section cards (Albums & Playlists) also expose Heart and ... on hover.
    let key = ArtistSection::Albums.filter().unwrap().groups().to_string();
    let mut albums_map = std::collections::HashMap::new();
    albums_map.insert(
        key,
        PagedList {
            items: vec![album],
            loaded_once: true,
            ..Default::default()
        },
    );
    h.app.artist_pages.insert(
        "10".into(),
        ArtistPage {
            artist: Loadable::Loaded(Artist {
                id: "10".into(),
                uri: "tidal:artist:10".into(),
                name: "Artist".into(),
                ..Default::default()
            }),
            albums: albums_map,
            playlists_all: Loadable::Loaded(vec![playlist]),
            ..Default::default()
        },
    );

    for (section, card_label, uri) in [
        (
            ArtistSection::Albums,
            "Col Album, Artist",
            "tidal:album:701",
        ),
        (
            ArtistSection::Playlists,
            "Col Playlist, Curator",
            "tidal:playlist:702",
        ),
    ] {
        h.app.saved.insert(uri.into(), false);
        let section_page = Page::ArtistSection("10".into(), section);
        h.app.open(section_page.clone());
        h.full_frame(vec![]);
        let card_rect = h.button_rect(card_label).expect(card_label);
        h.full_frame(vec![egui::Event::PointerMoved(card_rect.center())]);
        let heart_pos = h
            .button_center("Add to My Collection")
            .expect("artist section card hover Heart");
        assert!(
            h.button_center("More options").is_some(),
            "artist section card hover ... missing on {card_label}"
        );
        h.click_full(heart_pos);
        assert_eq!(h.app.is_saved(uri), Some(true));
        assert_eq!(h.app.page(), &section_page);
    }
}

#[test]
fn track_credits_go_online_clears_http_offline_before_retry_and_avoids_stuck_go_online() {
    let mut h = Harness::new("parity-credits-go-online-order");
    let track = sample_track("444", "Race Track");

    // 1. Offline mode enabled: SetOfflineMode(false) must clear crate::http::offline_mode()
    // synchronously BEFORE RetryTrackCredits dispatches Command::TrackCredits.
    h.app.offline = false;
    h.app
        .handle_backend_events(vec![Event::NetworkStatus(true)]);
    h.app.settings.offline_mode = true;
    crate::http::set_offline_mode(true);
    h.app.open_track_credits(track.clone());
    assert!(matches!(h.app.track_credits, Loadable::Failed(_)));

    h.app.apply(Action::SetOfflineMode(false), &h.ctx);
    assert!(
        !crate::http::offline_mode(),
        "SetOfflineMode(false) must clear http offline flag immediately before RetryTrackCredits"
    );
    h.app.apply(Action::RetryTrackCredits, &h.ctx);
    assert!(matches!(h.app.track_credits, Loadable::Loading));

    // 2. When settings.offline_mode is false (e.g. demo/OS offline), never show a stuck Go online button.
    h.app.offline = true;
    h.app.settings.offline_mode = false;
    h.app.open_track_credits(track);
    h.full_frame(vec![]);
    h.full_frame(vec![]);
    assert!(
        h.button_center("Go online").is_none(),
        "must not show stuck Go online button when settings.offline_mode is already false"
    );
    assert!(h.button_center("Try again").is_some());
    crate::http::set_offline_mode(false);
}

#[test]
fn menu_contrast_on_unstyled_dark_menu_over_light_page_and_light_menu_over_dark_page() {
    use crate::theme::Palette;
    use crate::ui::widgets::{
        action_hover, menu_disabled_color, menu_leading_icon_color, menu_secondary_color,
        menu_text_color,
    };

    // Case 1: Light-page theme with unstyled #2d2d2d dark menus.
    let mut unstyled_light_page = Palette::light();
    unstyled_light_page.themed = true;
    unstyled_light_page.own_menu = false;
    unstyled_light_page.overlay = Palette::TIDAL_MENU;
    assert!(unstyled_light_page.unstyled_dark_menu());

    let dark_bg = Palette::TIDAL_MENU;
    let text = menu_text_color(&unstyled_light_page);
    let icon = menu_leading_icon_color(&unstyled_light_page, text);
    let disabled = menu_disabled_color(&unstyled_light_page);
    let secondary = menu_secondary_color(&unstyled_light_page);
    let hover = action_hover(&unstyled_light_page);
    assert!(crate::ui::plugin_dom::contrast(text, dark_bg) >= 4.5);
    assert!(crate::ui::plugin_dom::contrast(icon, dark_bg) >= 4.5);
    assert!(crate::ui::plugin_dom::contrast(disabled, dark_bg) >= 3.0);
    assert!(crate::ui::plugin_dom::contrast(secondary, dark_bg) >= 4.5);
    let [hr, hg, hb, ha] = hover.to_srgba_unmultiplied();
    assert!(hr > 128 && hg > 128 && hb > 128 && ha > 0);

    // Case 2: Dark-page theme with an explicit light THEME_MENU (#ffffff).
    let mut dark_page = Palette::dark();
    dark_page.themed = true;
    dark_page.own_menu = true;

    let mut overlay = crate::luna::dom::DomOverlay::default();
    overlay.hosts.insert(
        crate::luna::dom_anchors::keys::THEME_MENU.to_string(),
        crate::luna::dom::HostOverride {
            style: crate::luna::dom::Style {
                background_color: Some("#ffffff".into()),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    crate::ui::plugin_dom::test_overlay(Some(overlay));
    crate::ui::plugin_dom::test_page_frame();

    let light_bg = egui::Color32::WHITE;
    let text = menu_text_color(&dark_page);
    let icon = menu_leading_icon_color(&dark_page, text);
    let disabled = menu_disabled_color(&dark_page);
    let secondary = menu_secondary_color(&dark_page);
    let hover = action_hover(&dark_page);
    crate::ui::plugin_dom::test_overlay(None);

    assert!(crate::ui::plugin_dom::contrast(text, light_bg) >= 4.5);
    assert!(crate::ui::plugin_dom::contrast(icon, light_bg) >= 4.5);
    assert!(crate::ui::plugin_dom::contrast(disabled, light_bg) >= 3.0);
    assert!(crate::ui::plugin_dom::contrast(secondary, light_bg) >= 4.5);
    assert!(
        hover.r() < 128 && hover.g() < 128 && hover.b() < 128 && hover.a() > 0,
        "explicit light menu hover must be a dark wash, got {hover:?}"
    );
}

#[test]
fn escape_does_not_close_confirm_sign_out_while_popup_is_open() {
    let mut h = Harness::new("parity-escape-popup-over-modal");
    h.app.dialog = Some(Dialog::ConfirmSignOut);
    let popup_id = egui::Id::new("test-popup-over-modal");
    egui::Popup::open_id(&h.ctx, popup_id);

    // Draw full UI + an open popup over the modal.
    for _ in 0..2 {
        let mut output = h.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(h.screen),
                ..Default::default()
            },
            |ui| {
                h.app.frame_ui(ui);
                let (_, anchor) = ui.allocate_exact_size(vec2(40.0, 24.0), egui::Sense::click());
                egui::Popup::menu(&anchor).id(popup_id).show(|ui| {
                    let _ = ui.button("Popup item");
                });
            },
        );
        output.textures_delta.clear();
    }
    assert!(egui::Popup::is_any_open(&h.ctx));
    assert!(matches!(h.app.dialog, Some(Dialog::ConfirmSignOut)));

    // Escape while popup is open must close only the popup, keeping ConfirmSignOut open.
    let mut output = h.ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(h.screen),
            events: vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ui| {
            h.app.frame_ui(ui);
            let (_, anchor) = ui.allocate_exact_size(vec2(40.0, 24.0), egui::Sense::click());
            egui::Popup::menu(&anchor).id(popup_id).show(|ui| {
                let _ = ui.button("Popup item");
            });
        },
    );
    output.textures_delta.clear();
    assert!(
        matches!(h.app.dialog, Some(Dialog::ConfirmSignOut)),
        "Escape must not dismiss ConfirmSignOut while an overlay popup is open"
    );

    // Subsequent Escape with no popup open closes ConfirmSignOut cleanly.
    h.full_frame(vec![]);
    assert!(!egui::Popup::is_any_open(&h.ctx));
    h.full_frame(vec![egui::Event::Key {
        key: Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    assert!(h.app.dialog.is_none());
}

#[test]
fn rapid_double_click_on_sign_out_does_not_dismiss_confirm_sign_out() {
    let mut h = Harness::new("parity-double-click-signout");
    h.screen = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 1200.0));
    h.app.open(Page::Settings);
    h.full_frame(vec![]);
    let account_tab = h.button_center("Account").expect("Account tab");
    h.click_full(account_tab);
    let sign_out_pos = h.button_center("Sign out").expect("Sign out button");

    // Rapid double-click at sign_out_pos: click 1 opens ConfirmSignOut, click 2 lands
    // immediately at the exact same coordinates (over backdrop).
    h.click_full(sign_out_pos);
    assert!(matches!(h.app.dialog, Some(Dialog::ConfirmSignOut)));
    h.click_full(sign_out_pos);
    assert!(
        matches!(h.app.dialog, Some(Dialog::ConfirmSignOut)),
        "rapid second click at trigger coordinates must not immediately dismiss ConfirmSignOut"
    );

    // Clicking elsewhere on the backdrop dismisses cleanly.
    h.click_full(pos2(8.0, 8.0));
    assert!(h.app.dialog.is_none());
}

#[test]
fn spatial_badge_wraps_within_narrow_hero_width_without_overflow() {
    let mut h = Harness::new("parity-spatial-wrap");
    h.screen = Rect::from_min_size(Pos2::ZERO, vec2(500.0, 800.0));
    let album = Album {
        id: "900".into(),
        uri: "tidal:album:900".into(),
        name: "Narrow Spatial Album".into(),
        artists: vec![ArtistRef {
            id: Some("1".into()),
            name: "Artist".into(),
            ..Default::default()
        }],
        release_date: Some("2024-05-01".into()),
        quality_tags: vec!["HIRES_LOSSLESS".into(), "DOLBY_ATMOS".into()],
        ..Default::default()
    };
    h.app.album_pages.insert(
        "900".into(),
        AlbumPage {
            album: Loadable::Loaded(album),
            tracks: PagedList {
                items: vec![sample_track("901", "Track 1")],
                loaded_once: true,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    h.app.open(Page::Album("900".into()));
    for size in [vec2(500.0, 800.0), vec2(640.0, 800.0), vec2(720.0, 800.0)] {
        h.screen = Rect::from_min_size(Pos2::ZERO, size);
        let out = h.full_frame(vec![]);

        let mut quality_rect = None;
        let mut badge_rect = None;
        let mut release_rect = None;
        for clipped in &out.shapes {
            if let egui::Shape::Text(text) = &clipped.shape {
                let s = text.galley.text();
                if s == "MAX" && quality_rect.is_none() {
                    quality_rect = Some(clipped.shape.visual_bounding_rect());
                } else if s.contains("PLAYS AS STEREO") && badge_rect.is_none() {
                    badge_rect = Some(clipped.shape.visual_bounding_rect());
                } else if s.contains("2024") && release_rect.is_none() {
                    release_rect = Some(clipped.shape.visual_bounding_rect());
                }
            }
        }
        let quality_rect =
            quality_rect.unwrap_or_else(|| panic!("rendered QualityBadge MAX on {size:?}"));
        let badge_rect = badge_rect.expect("rendered SpatialBadge text");
        let release_rect = release_rect.expect("rendered release date text");
        assert!(
            quality_rect.right() <= h.screen.right(),
            "QualityBadge overflowed narrow viewport {size:?}: {quality_rect:?} vs {:?}",
            h.screen
        );
        assert!(
            badge_rect.right() <= h.screen.right(),
            "SpatialBadge overflowed narrow viewport {size:?}: {badge_rect:?} vs {:?}",
            h.screen
        );
        assert!(
            badge_rect.top() > release_rect.bottom(),
            "SpatialBadge should wrap onto next line on narrow viewport {size:?}: badge={badge_rect:?}, release={release_rect:?}"
        );
        assert!(
            badge_rect.top() > quality_rect.bottom(),
            "SpatialBadge should render cleanly below QualityBadge on narrow viewport {size:?}: spatial={badge_rect:?}, quality={quality_rect:?}"
        );
    }

    // With plugin_dom active, PAGE_QUALITY anchor overrides apply on narrow hero.
    h.screen = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 800.0));
    let mut quality_overlay = crate::luna::dom::DomOverlay::default();
    quality_overlay.hosts.insert(
        crate::luna::dom_anchors::keys::PAGE_QUALITY.to_string(),
        crate::luna::dom::HostOverride {
            text: Some("Ultra".into()),
            ..Default::default()
        },
    );
    crate::ui::plugin_dom::test_overlay(Some(quality_overlay));
    let out = h.run_ui(vec![], |app, ui| {
        crate::ui::plugin_dom::test_page_frame();
        crate::ui::collection::album(app, ui, "900");
    });
    crate::ui::plugin_dom::test_overlay(None);
    let has_ultra = out.shapes.iter().any(|clipped| {
        matches!(&clipped.shape, egui::Shape::Text(text) if text.galley.text() == "ULTRA")
    });
    assert!(
        has_ultra,
        "narrow stacked_hero_with_spatial must honor PAGE_QUALITY anchor"
    );
}

#[test]
fn keyboard_focusing_card_heart_or_more_keeps_overlay_visible() {
    let mut h = Harness::new("parity-card-keyboard-focus");
    fn draw_focus_card(app: &mut App, ui: &mut egui::Ui) {
        let more_id = crate::ui::widgets::menu_id(ui, "kb-more", "tidal:album:888");
        let mut cover = crate::ui::widgets::CardCover::square(false);
        cover.heart = Some(Some(false));
        cover.more_menu = Some(more_id);
        crate::ui::widgets::card(ui, app, None, "Focus Album", "Artist", cover);
    }

    let focused_label = |h: &Harness| -> Option<String> {
        h.active_nodes()
            .into_iter()
            .find(|(id, _)| *id == h.focus)
            .and_then(|(_, n)| n.label().map(str::to_string))
    };

    let tab_frame = |h: &mut Harness| {
        h.run_ui(
            vec![
                egui::Event::PointerMoved(pos2(900.0, 700.0)),
                egui::Event::Key {
                    key: Key::Tab,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                },
            ],
            draw_focus_card,
        );
    };

    // Move pointer far outside card and focus the card via Tab/keyboard.
    h.run_ui(
        vec![egui::Event::PointerMoved(pos2(900.0, 700.0))],
        draw_focus_card,
    );
    for _ in 0..4 {
        tab_frame(&mut h);
        if focused_label(&h).as_deref() == Some("Focus Album, Artist") {
            break;
        }
    }
    assert_eq!(
        focused_label(&h).as_deref(),
        Some("Focus Album, Artist"),
        "card should receive focus"
    );
    assert!(
        h.button_center("Add to My Collection").is_some(),
        "focusing card should reveal Heart button"
    );

    // Tab onto Play, then Heart, then More options; overlay must stay visible across frames on each.
    for target in ["Play", "Add to My Collection", "More options"] {
        tab_frame(&mut h);
        h.run_ui(
            vec![egui::Event::PointerMoved(pos2(900.0, 700.0))],
            draw_focus_card,
        );
        h.run_ui(
            vec![egui::Event::PointerMoved(pos2(900.0, 700.0))],
            draw_focus_card,
        );
        assert_eq!(
            focused_label(&h).as_deref(),
            Some(target),
            "focus should land on {target}"
        );
        assert!(
            h.button_center("Add to My Collection").is_some(),
            "keyboard-focusing {target} must keep Heart visible"
        );
        assert!(
            h.button_center("More options").is_some(),
            "keyboard-focusing {target} must keep More options visible"
        );
    }
}

#[test]
fn menu_contrast_translucent_picked_menu_and_overline() {
    use crate::theme::Palette;
    use crate::ui::plugin_dom::{contrast, test_overlay, test_page_frame};
    use crate::ui::widgets::{
        effective_menu_bg, menu_disabled_color, menu_secondary_color, menu_text_color,
    };

    fn text_color_for(shapes: &[egui::epaint::ClippedShape], needle: &str) -> egui::Color32 {
        shapes
            .iter()
            .find_map(|clipped| {
                let egui::Shape::Text(t) = &clipped.shape else {
                    return None;
                };
                if t.galley.text() != needle {
                    return None;
                }
                if let Some(c) = t.override_text_color {
                    return Some(c);
                }
                let vertex = t.galley.rows.first().and_then(|r| {
                    r.row
                        .glyphs
                        .first()
                        .and_then(|g| r.row.visuals.mesh.vertices.get(g.first_vertex as usize))
                });
                Some(match vertex.map(|v| v.color) {
                    Some(c) if c != egui::Color32::PLACEHOLDER => c,
                    _ => t.fallback_color,
                })
            })
            .unwrap_or_else(|| panic!("expected rendered text {needle:?}"))
    }

    let mut h = Harness::new("parity-menu-contrast-edges");
    let song = crate::api::models::PlayableItem::Track(sample_track("10", "Menu Track").into());

    // 1. Unstyled #2d2d2d over light page: picked_menu heading, overline, secondary, disabled.
    let mut unstyled_light = Palette::light();
    unstyled_light.themed = true;
    unstyled_light.own_menu = false;
    unstyled_light.overlay = Palette::TIDAL_MENU;
    test_overlay(None);
    let bg_unstyled = effective_menu_bg(&unstyled_light);
    assert_eq!(bg_unstyled, Palette::TIDAL_MENU);
    assert!(contrast(menu_text_color(&unstyled_light), bg_unstyled) >= 4.5);
    assert!(contrast(menu_secondary_color(&unstyled_light), bg_unstyled) >= 4.5);
    assert!(contrast(menu_disabled_color(&unstyled_light), bg_unstyled) >= 3.0);

    h.app.palette = unstyled_light;
    let out = h.run_ui(vec![], |app, ui| {
        crate::ui::menus::picked_menu(ui, app, std::slice::from_ref(&song), None);
        crate::ui::menus::overline(ui, &app.palette, "Recent");
    });
    assert!(contrast(text_color_for(&out.shapes, "1 track"), bg_unstyled) >= 4.5);
    assert!(contrast(text_color_for(&out.shapes, "RECENT"), bg_unstyled) >= 4.5);

    // 2. Explicit own_menu #FFFFFF over dark page: picked_menu heading, overline, secondary, disabled.
    let mut light_over_dark = Palette::dark();
    light_over_dark.themed = true;
    light_over_dark.own_menu = true;

    let mut white_overlay = crate::luna::dom::DomOverlay::default();
    white_overlay.hosts.insert(
        crate::luna::dom_anchors::keys::THEME_MENU.to_string(),
        crate::luna::dom::HostOverride {
            style: crate::luna::dom::Style {
                background_color: Some("#ffffff".into()),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    test_overlay(Some(white_overlay));
    test_page_frame();

    let bg_white = effective_menu_bg(&light_over_dark);
    assert_eq!(bg_white, egui::Color32::WHITE);
    assert!(contrast(menu_secondary_color(&light_over_dark), bg_white) >= 4.5);
    assert!(contrast(menu_disabled_color(&light_over_dark), bg_white) >= 3.0);

    h.app.palette = light_over_dark;
    let out = h.run_ui(vec![], |app, ui| {
        crate::ui::menus::picked_menu(ui, app, std::slice::from_ref(&song), None);
        crate::ui::menus::overline(ui, &app.palette, "Recent");
    });
    assert!(
        contrast(text_color_for(&out.shapes, "1 track"), bg_white) >= 4.5,
        "picked_menu heading on #FFFFFF menu over dark page must stay legible"
    );
    assert!(
        contrast(text_color_for(&out.shapes, "RECENT"), bg_white) >= 4.5,
        "overline on #FFFFFF menu over dark page must stay legible"
    );

    // 3. Translucent THEME_MENU rgba(255,255,255,0.15) over #2d2d2d -> #4C4C4C.
    test_overlay(None);
    let mut translucent_dark = Palette::dark();
    translucent_dark.themed = true;
    translucent_dark.own_menu = false;
    translucent_dark.overlay = Palette::TIDAL_MENU;

    let mut glass_overlay = crate::luna::dom::DomOverlay::default();
    glass_overlay.hosts.insert(
        crate::luna::dom_anchors::keys::THEME_MENU.to_string(),
        crate::luna::dom::HostOverride {
            style: crate::luna::dom::Style {
                background_color: Some("rgba(255, 255, 255, 0.15)".into()),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    test_overlay(Some(glass_overlay));
    test_page_frame();

    let bg_glass = effective_menu_bg(&translucent_dark);
    assert_eq!(bg_glass, egui::Color32::from_rgb(76, 76, 76));
    assert!(
        contrast(menu_secondary_color(&translucent_dark), bg_glass) >= 4.5,
        "secondary color over #4C4C4C must reach >= 4.5"
    );
    assert!(
        contrast(menu_disabled_color(&translucent_dark), bg_glass) >= 3.0,
        "disabled color over #4C4C4C must reach >= 3.0"
    );

    h.app.palette = translucent_dark;
    let out = h.run_ui(vec![], |app, ui| {
        crate::ui::menus::overline(ui, &app.palette, "Recent");
    });
    test_overlay(None);
    assert!(
        contrast(text_color_for(&out.shapes, "RECENT"), bg_glass) >= 4.5,
        "overline over translucent #4C4C4C menu must reach >= 4.5"
    );
}

#[test]
fn escape_does_not_close_confirm_sign_out_when_pre_dialog_popup_closes_in_frame() {
    let mut h = Harness::new("parity-escape-pre-dialog-popup");
    h.app.dialog = Some(Dialog::ConfirmSignOut);
    let popup_id = egui::Id::new("test-pre-dialog-popup");
    egui::Popup::open_id(&h.ctx, popup_id);

    let draw_pre_dialog_order = |app: &mut App, events: Vec<egui::Event>| {
        let mut output = h.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(h.screen),
                events,
                ..Default::default()
            },
            |ui| {
                let ctx = ui.ctx().clone();
                let ctx = &ctx;
                crate::ui::dialogs::note_popup_open_before_ui(ctx);
                let (_, anchor) = ui.allocate_exact_size(vec2(40.0, 24.0), egui::Sense::click());
                egui::Popup::menu(&anchor).id(popup_id).show(|ui| {
                    let _ = ui.button("Pre-dialog popup item");
                });
                crate::ui::dialogs::show(app, ctx);
            },
        );
        output.textures_delta.clear();
    };

    // Settle modal and pre-dialog popup across 2 frames.
    for _ in 0..2 {
        draw_pre_dialog_order(&mut h.app, vec![]);
    }
    assert!(egui::Popup::is_any_open(&h.ctx));
    assert!(matches!(h.app.dialog, Some(Dialog::ConfirmSignOut)));

    // Escape closes the pre-dialog popup during the page phase before dialogs::show runs;
    // dialogs::show must see that a popup was open at frame start and keep ConfirmSignOut open.
    draw_pre_dialog_order(
        &mut h.app,
        vec![egui::Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(
        !egui::Popup::is_any_open(&h.ctx),
        "Escape should close the pre-dialog popup during UI draw"
    );
    assert!(
        matches!(h.app.dialog, Some(Dialog::ConfirmSignOut)),
        "ConfirmSignOut must stay open when a pre-dialog popup consumed Escape this frame"
    );
    assert!(
        !h.app
            .actions
            .iter()
            .any(|a| matches!(a, Action::CloseDialog)),
        "CloseDialog must not be emitted on the frame a pre-dialog popup closes"
    );

    // A subsequent Escape when no popup is open at frame start dismisses ConfirmSignOut.
    draw_pre_dialog_order(
        &mut h.app,
        vec![egui::Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(
        h.app
            .actions
            .iter()
            .any(|a| matches!(a, Action::CloseDialog)),
        "Subsequent Escape with no popup open must emit Action::CloseDialog"
    );
}

fn overlay_with(pairs: &[(&str, crate::luna::dom::Style)]) -> crate::luna::dom::DomOverlay {
    let mut hosts = std::collections::BTreeMap::new();
    for (k, s) in pairs {
        hosts.insert(
            (*k).to_string(),
            crate::luna::dom::HostOverride {
                style: s.clone(),
                ..Default::default()
            },
        );
    }
    crate::luna::dom::DomOverlay {
        hosts: hosts.into(),
        ..Default::default()
    }
}

#[test]
fn m4_player_bar_and_now_playing_anchor_rects_and_title_span_classes() {
    use crate::luna::dom::HostNode;
    use crate::luna::dom_anchors::{self, NowPlaying, NowPlayingTab, PlayerPart, keys};

    let mut frame = dom_anchors::sample_frame();
    let p = frame.player.as_mut().unwrap();
    p.rects[PlayerPart::Title as usize] = Some([86.0, 824.0, 120.0, 22.0]);
    p.rects[PlayerPart::Artist as usize] = Some([86.0, 846.0, 90.0, 18.0]);
    p.rects[PlayerPart::Favorite as usize] = Some([220.0, 840.0, 24.0, 24.0]);
    p.rects[PlayerPart::TrackMore as usize] = Some([250.0, 840.0, 24.0, 24.0]);
    p.rects[PlayerPart::CurrentTime as usize] = Some([486.0, 871.0, 32.0, 16.0]);
    p.rects[PlayerPart::Duration as usize] = Some([1081.0, 871.0, 32.0, 16.0]);
    p.rects[PlayerPart::Quality as usize] = Some([1461.0, 836.0, 80.0, 24.0]);
    p.rects[PlayerPart::QualityLabel as usize] = Some([1470.0, 840.0, 62.0, 16.0]);

    frame.now_playing = Some(NowPlaying {
        rect: Some([0.0, 28.0, 1280.0, 772.0]),
        header_rect: Some([0.0, 28.0, 1280.0, 64.0]),
        artwork_rect: Some([340.0, 150.0, 400.0, 400.0]),
        expand_rect: Some([1190.0, 44.0, 28.0, 28.0]),
        close_rect: Some([1226.0, 44.0, 28.0, 28.0]),
        tabs: vec![NowPlayingTab {
            name: "credits",
            label: "Credits".into(),
            pressed: false,
            rect: Some([1100.0, 43.0, 72.0, 30.0]),
        }],
        ..Default::default()
    });

    let tree = dom_anchors::build(&frame);
    let node = |k: &str| -> &HostNode {
        tree.nodes
            .iter()
            .find(|n| n.key == k)
            .unwrap_or_else(|| panic!("missing node {k}"))
    };
    let cls = |k: &str| {
        node(k)
            .attrs
            .iter()
            .find(|(a, _)| a == "class")
            .map(|(_, v)| v.as_ref())
            .unwrap_or("")
    };

    for key in [
        keys::TRACK_CONTENT,
        keys::TITLE_STACK,
        keys::ACTIONS,
        keys::CURRENT_TIME_WRAP,
        keys::DURATION_WRAP,
        keys::QUALITY,
        keys::QUALITY_GRADIENT_HIGH,
        keys::QUALITY_TEXT,
        keys::QUALITY_LABEL,
        keys::FAVORITE_ICON,
        keys::NP_HEADER,
        keys::NP_BUTTONS,
        keys::NP_CONTENT_BUTTONS,
        keys::NP_ACTION_BUTTONS,
    ] {
        assert!(node(key).rect.is_some(), "{key} must have a rect");
    }
    assert!(
        node(&format!("{}:icon", keys::NP_EXPAND)).rect.is_some(),
        "NP_EXPAND:icon must have a rect"
    );
    assert!(
        node(&format!("{}:icon", keys::NP_CLOSE)).rect.is_some(),
        "NP_CLOSE:icon must have a rect"
    );
    assert_eq!(
        node(keys::NP_FULLSCREEN).rect,
        None,
        "NP_FULLSCREEN must remain None when not fullscreen"
    );
    let title_cls = cls(keys::TITLE_SPAN);
    assert!(title_cls.contains("_marketText_1lyag_1"));
    assert!(title_cls.contains("_semibold20_1lyag_246"));
}

#[test]
fn m4_artist_home_byline_thumb_and_bpm_key_anchor_rects() {
    use crate::luna::dom::HostNode;
    use crate::luna::dom_anchors::{
        self, ArtistMeta, ShelfHeader, Tile, TileKind, TrackList, TrackRow, keys,
    };

    let mut frame = dom_anchors::sample_frame();
    frame.sidebar.thumbs.push(Some([18.0, 350.0, 36.0, 36.0]));
    if let Some(page) = frame.page.as_mut() {
        page.page_id = Some("album".into());
        page.data = Some([288.0, 110.0, 1264.0, 240.0]);
        page.hero = Some([288.0, 110.0, 240.0, 240.0]);
        page.detail = Some([560.0, 158.0, 200.0, 120.0]);
        page.byline_picture = Some(([560.0, 210.0, 20.0, 20.0], None));
        page.byline_names = vec![("Artist".into(), Some([590.0, 210.0, 48.0, 20.0]), true)];
        page.artist_header = Some([288.0, 86.0, 1000.0, 360.0]);
        page.artist_name = Some([304.0, 340.0, 240.0, 38.0]);
        page.artist_meta = Some(ArtistMeta {
            fans: Some(("100 fans".into(), Some([304.0, 384.0, 80.0, 22.0]))),
            ..Default::default()
        });
        page.tiles = vec![Tile {
            kind: TileKind::Album,
            title: "Album Tile".into(),
            subtitle: "Artist One".into(),
            rect: Some([288.0, 160.0, 300.0, 64.0]),
            image: Some([296.0, 168.0, 48.0, 48.0]),
            title_rect: Some([356.0, 170.0, 120.0, 18.0]),
            subtitle_rect: Some([356.0, 192.0, 120.0, 18.0]),
            ..Default::default()
        }];
        page.shelves.push(Some([288.0, 290.0, 900.0, 200.0]));
        page.shelf_headers.push(Some(ShelfHeader {
            title: "Picked".into(),
            rect: Some([288.0, 260.0, 900.0, 28.0]),
            title_rect: Some([288.0, 260.0, 120.0, 26.0]),
            ..Default::default()
        }));
    }
    if let Some(menu) = frame.context_menu.as_mut() {
        menu.rect = Some([500.0, 68.0, 240.0, 200.0]);
        if let Some(first) = menu.items.first_mut() {
            first.rect = Some([504.0, 146.0, 232.0, 42.0]);
        }
    }
    frame.lists.push(TrackList {
        id: "playlist:test-dj".into(),
        rect: Some([288.0, 500.0, 900.0, 200.0]),
        header_rect: Some([288.0, 464.0, 900.0, 36.0]),
        time_header_rect: Some([1040.0, 464.0, 40.0, 36.0]),
        bpm_header_rect: Some([1090.0, 464.0, 40.0, 36.0]),
        key_header_rect: Some([1140.0, 464.0, 40.0, 36.0]),
        rows: vec![TrackRow {
            index: 0,
            track_id: "55".into(),
            title: "Track".into(),
            rect: Some([288.0, 500.0, 900.0, 48.0]),
            actions_rect: Some([1180.0, 500.0, 90.0, 48.0]),
            bpm_rect: Some([1090.0, 500.0, 50.0, 48.0]),
            key_rect: Some([1140.0, 500.0, 40.0, 48.0]),
            ..Default::default()
        }],
        ..Default::default()
    });

    let tree = dom_anchors::build(&frame);
    let node = |k: &str| -> &HostNode {
        tree.nodes
            .iter()
            .find(|n| n.key == k)
            .unwrap_or_else(|| panic!("missing node {k}"))
    };
    let cls = |k: &str| {
        node(k)
            .attrs
            .iter()
            .find(|(a, _)| a == "class")
            .map(|(_, v)| v.as_ref())
            .unwrap_or("")
    };

    for key in [
        keys::ARTIST_DATA,
        keys::ARTIST_DETAIL,
        keys::ARTIST_TEXT,
        keys::PAGE_BYLINE,
        keys::PAGE_BYLINE_TEXT,
        keys::FEED_TILES,
        "thumb:0:overlay",
        &format!("{}:artist", keys::tile_subtitle(0)),
        "list:playlist:test-dj:bpm-col",
        "list:playlist:test-dj:key-col",
        "list:playlist:test-dj:context-col",
        "row:playlist:test-dj:0:bpm",
        "row:playlist:test-dj:0:key",
        &keys::menu_item(0),
    ] {
        assert!(node(key).rect.is_some(), "{key} must have a rect");
    }
    assert!(cls(keys::FEED_TILES).contains("_grid_3e11370"));
    assert!(cls(keys::FEED_TILES).contains("_container_2ff27fa"));
    assert!(cls(&format!("{}:artist", keys::tile_subtitle(0))).contains("_artistText_a1c7611"));
    assert!(cls(keys::PAGE_BYLINE_TEXT).contains("_descriptionText_f6de630"));
}

#[test]
fn m4_granular_claims_and_leaf_text_colors() {
    use std::sync::Arc;

    use crate::luna::dom::{HostNode, Style};
    use crate::luna::dom_anchors::{self, keys};
    use crate::ui::{plugin_dom, theme_layout};

    let mut h = Harness::new("m4-granular-claims");
    let track = sample_track("t1", "Leaf Track");
    h.app.track_cache.insert("t1".into(), track);
    h.app.resume_track = Some("tidal:track:t1".into());
    let pink = "rgb(255, 105, 180)";
    let green = "rgb(50, 220, 120)";
    let border_green = "2px solid rgb(50, 220, 120)";
    let border_blue = "2px solid rgb(40, 120, 240)";
    let overlay = overlay_with(&[
        (
            keys::BAR,
            Style {
                background_color: Some(green.into()),
                border: Some(border_blue.into()),
                ..Default::default()
            },
        ),
        (
            keys::BAR_MENU,
            Style {
                color: Some(pink.into()),
                border: Some(border_green.into()),
                ..Default::default()
            },
        ),
        (
            keys::BAR_TITLE,
            Style {
                color: Some(pink.into()),
                ..Default::default()
            },
        ),
        (
            keys::PAGE_SMALL_HEADER,
            Style {
                background_color: Some(green.into()),
                border: Some(border_blue.into()),
                ..Default::default()
            },
        ),
        (
            keys::HEADER,
            Style {
                background_color: Some(green.into()),
                border: Some(border_blue.into()),
                ..Default::default()
            },
        ),
        (
            keys::SIDEBAR_NAV,
            Style {
                border: Some(border_blue.into()),
                ..Default::default()
            },
        ),
        (
            keys::SIDEBAR,
            Style {
                border: Some(border_green.into()),
                ..Default::default()
            },
        ),
        (
            keys::QUEUE_PANEL,
            Style {
                border: Some(border_blue.into()),
                ..Default::default()
            },
        ),
        (
            "chooser-search",
            Style {
                border: Some(border_blue.into()),
                ..Default::default()
            },
        ),
        (
            "list:collection:title-col:sort",
            Style {
                color: Some(pink.into()),
                ..Default::default()
            },
        ),
        (
            "row:collection:0:explicit",
            Style {
                color: Some(pink.into()),
                border: Some(border_blue.into()),
                ..Default::default()
            },
        ),
        (
            keys::TITLE_SPAN,
            Style {
                color: Some(pink.into()),
                ..Default::default()
            },
        ),
        (
            keys::CURRENT_TIME_WRAP,
            Style {
                color: Some(pink.into()),
                ..Default::default()
            },
        ),
        (
            keys::DURATION_WRAP,
            Style {
                color: Some(pink.into()),
                ..Default::default()
            },
        ),
        (
            keys::now_playing_tab("credits").as_str(),
            Style {
                color: Some(pink.into()),
                ..Default::default()
            },
        ),
    ]);

    plugin_dom::test_overlay(Some(overlay));
    plugin_dom::test_clear_underlay();
    let _ = plugin_dom::test_frame_reset(None);

    h.app.now_playing_view = false;
    h.app.show_queue_panel = true;
    let tab = theme_layout::HeaderTab {
        width: 300.0,
        left_fraction: 0.0,
        left: 240.0,
        shift_fraction: 0.0,
        shift: 0.0,
        margin_top: 0.0,
        padding: [14.0, 12.0, 10.0, 16.0],
        radius: egui::CornerRadius::ZERO,
        fixed: false,
    };

    let mut sticky_bar = Rect::NOTHING;
    let mut search_rect = Rect::NOTHING;
    let mut explicit_rect = Rect::NOTHING;
    let mut out = h.ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(h.screen),
            ..Default::default()
        },
        |ui| {
            crate::ui::titlebar::show(&mut h.app, ui);
            crate::ui::sidebar::show(&mut h.app, ui);
            crate::ui::player_bar::show(&mut h.app, ui);
            crate::ui::queue::floating_panel(&mut h.app, ui);
            egui::CentralPanel::default().show(ui, |ui| {
                crate::ui::topbar::show_tab(&mut h.app, ui, tab, h.screen);
                crate::ui::sticky::note_hero(
                    ui,
                    crate::ui::sticky::HeroNote {
                        title: "Album".into(),
                        color: None,
                        cover: None,
                        round: false,
                        liked: false,
                        byline: Vec::new(),
                        avatar: None,
                    },
                );
                crate::ui::sticky::note_actions(
                    ui,
                    crate::ui::sticky::ActionsNote {
                        bottom: -100.0,
                        uri: "tidal:album:1".into(),
                        view: None,
                        filtered: false,
                        saved: None,
                        saved_icons: (crate::theme::Icon::Heart, crate::theme::Icon::Heart),
                        saved_tooltips: ("Add".into(), "Remove".into()),
                        owned_playlist: None,
                        reload: None,
                        name: "Album".into(),
                        save_radio: None,
                        credits: None,
                    },
                );
                let sticky_area = ui.max_rect();
                crate::ui::sticky::show(&mut h.app, ui, sticky_area);
                sticky_bar = Rect::from_min_size(
                    sticky_area.min,
                    vec2(sticky_area.width(), crate::ui::sticky::BAR_HEIGHT),
                );
                plugin_dom::test_part_painted(ui, keys::PAGE_SMALL_HEADER);
                ui.add_space(crate::ui::sticky::BAR_HEIGHT + 8.0);
                let mut q = String::new();
                let search_resp = crate::ui::widgets::search_field_in(
                    ui,
                    &h.app.palette,
                    h.app.locale,
                    egui::Id::new("m4-chooser"),
                    &mut q,
                    "Filter",
                    200.0,
                    crate::ui::widgets::CHOOSER_SEARCH,
                );
                search_rect = search_resp.rect;
                let _ = crate::ui::widgets::table_header(
                    ui,
                    &h.app.palette,
                    h.app.locale,
                    false,
                    false,
                    false,
                    false,
                    true,
                    None,
                    Some("collection"),
                );
                let before_explicit = ui.cursor();
                crate::ui::widgets::explicit_badge_key(
                    ui,
                    &h.app.palette,
                    Some("row:collection:0:explicit"),
                );
                explicit_rect = Rect::from_min_size(before_explicit.min, vec2(16.0, 16.0));
                let _ = crate::ui::now_playing::pill_tab(
                    ui,
                    crate::model::NowPlayingTab::Credits,
                    "Credits",
                    false,
                );

                let frame = plugin_dom::test_frame_reset(None);
                let mut tree = dom_anchors::build(&frame);
                let to_arr = |r: Rect| [r.min.x, r.min.y, r.width(), r.height()];
                let ensure_node = |nodes: &mut Vec<HostNode>, key: &str, r: Rect| {
                    if let Some(existing) = nodes.iter_mut().find(|n| n.key == key) {
                        if existing.rect.is_none() {
                            existing.rect = Some(to_arr(r));
                        }
                    } else {
                        nodes.push(HostNode {
                            key: key.into(),
                            tag: "div".into(),
                            rect: Some(to_arr(r)),
                            ..HostNode::default()
                        });
                    }
                };
                let sidebar_top = if crate::ui::titlebar::visible(ui.ctx()) {
                    crate::ui::titlebar::HEIGHT
                } else {
                    0.0
                };
                let sidebar_rect = Rect::from_min_max(
                    pos2(0.0, sidebar_top),
                    pos2(
                        240.0,
                        h.screen.bottom() - crate::ui::player_bar::reserved_height(ui.ctx()),
                    ),
                );
                ensure_node(&mut tree.nodes, keys::SIDEBAR, sidebar_rect);
                ensure_node(&mut tree.nodes, keys::SIDEBAR_NAV, sidebar_rect);
                ensure_node(&mut tree.nodes, keys::PAGE_SMALL_HEADER, sticky_bar);
                ensure_node(&mut tree.nodes, "chooser-search", search_rect);
                ensure_node(&mut tree.nodes, "row:collection:0:explicit", explicit_rect);
                plugin_dom::test_underlay_flush(ui.ctx(), Arc::new(tree));
            });
        },
    );
    out.textures_delta.clear();

    // Sticky bar claimed fill (painted green natively via surface) while leaving border unclaimed
    // so underlay paints the blue border along its edge without double-painting fill.
    let green_c32 = egui::Color32::from_rgb(50, 220, 120);
    let blue_c32 = egui::Color32::from_rgb(40, 120, 240);
    assert_eq!(
        plugin_dom::test_colour_at(
            &out.shapes,
            pos2(sticky_bar.left() + 1.0, sticky_bar.top() + 1.0),
            egui::Color32::BLACK
        ),
        blue_c32,
        "sticky small header must have blue underlay border painted on edge"
    );
    assert_eq!(
        plugin_dom::test_colour_at(&out.shapes, sticky_bar.center(), egui::Color32::BLACK),
        green_c32,
        "sticky small header interior must be green native fill (not double-painted or overwritten)"
    );
    // SIDEBAR outer edge is green; SIDEBAR_NAV nests inside SIDEBAR's border-box with blue border.
    let sidebar_top = if crate::ui::titlebar::visible(&h.ctx) {
        crate::ui::titlebar::HEIGHT
    } else {
        0.0
    };
    assert_eq!(
        plugin_dom::test_colour_at(
            &out.shapes,
            pos2(120.0, sidebar_top + 1.0),
            egui::Color32::BLACK
        ),
        green_c32,
        "SIDEBAR outer top border must be painted green"
    );
    assert_eq!(
        plugin_dom::test_colour_at(&out.shapes, pos2(1.0, 400.0), egui::Color32::BLACK),
        green_c32,
        "SIDEBAR outer left border must be painted green"
    );
    assert_eq!(
        plugin_dom::test_colour_at(
            &out.shapes,
            pos2(120.0, sidebar_top + 3.0),
            egui::Color32::BLACK
        ),
        blue_c32,
        "SIDEBAR_NAV nested inner top border must be painted blue"
    );
    assert_eq!(
        plugin_dom::test_colour_at(&out.shapes, pos2(3.0, 400.0), egui::Color32::BLACK),
        blue_c32,
        "SIDEBAR_NAV nested inner left border must be painted blue"
    );

    // Verify per-target pink text presence across all tested leaf anchors.
    let pink_c32 = egui::Color32::from_rgb(255, 105, 180);
    fn collect_text(shape: &egui::Shape, out: &mut Vec<(String, egui::Color32)>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect_text(s, out)),
            egui::Shape::Text(t) => {
                let color = t
                    .override_text_color
                    .or_else(|| {
                        t.galley
                            .job
                            .sections
                            .first()
                            .map(|s| s.format.color)
                            .filter(|c| *c != egui::Color32::PLACEHOLDER)
                    })
                    .unwrap_or(t.fallback_color);
                out.push((t.galley.text().to_string(), color));
            }
            _ => {}
        }
    }
    let mut texts = Vec::new();
    for cs in &out.shapes {
        collect_text(&cs.shape, &mut texts);
    }
    let has_pink = |needle: &str| {
        texts
            .iter()
            .any(|(txt, col)| txt.contains(needle) && *col == pink_c32)
    };
    assert!(has_pink("TITLE"), "table_header TITLE must paint pink");
    assert!(has_pink("E"), "explicit_badge_key must paint pink");
    assert!(
        has_pink("Credits"),
        "now_playing Credits pill must paint pink"
    );
    assert!(
        has_pink("Leaf Track"),
        "player_bar TITLE_SPAN must paint pink"
    );
    assert!(
        texts
            .iter()
            .any(|(txt, col)| txt == "0:00" && *col == pink_c32),
        "CURRENT_TIME_WRAP / DURATION_WRAP must paint pink"
    );
    if crate::ui::titlebar::visible(&h.ctx) {
        assert!(has_pink("Tidalfast"), "titlebar BAR_TITLE must paint pink");
    }

    // Verify now_playing video mode emits f.now_playing and player_bar emits Quality rects when local format is None.
    let mut track = sample_track("111", "Video Song");
    track.uri = "tidal:video:111".into();
    h.app.track_cache.insert("video:111".into(), track);
    h.app.resume_track = Some("tidal:video:111".into());
    h.app.now_playing_view = true;
    for _ in 0..2 {
        let _ = plugin_dom::test_frame_reset(None);
        h.run_ui(vec![], |app, ui| {
            crate::ui::player_bar::show(app, ui);
            crate::ui::now_playing::show(app, ui);
        });
    }
    let tree = dom_anchors::build(&plugin_dom::test_frame_reset(None));
    assert!(
        tree.nodes
            .iter()
            .any(|n| n.key == keys::NOW_PLAYING && n.rect.is_some()),
        "music video now playing view must record nowPlaying rect"
    );
    assert!(
        tree.nodes
            .iter()
            .any(|n| n.key == keys::QUALITY && n.rect.is_some()),
        "local preview without decoded StreamFormat must still emit quality pill rect"
    );
    assert!(
        tree.nodes
            .iter()
            .any(|n| n.key == keys::QUALITY_LABEL && n.rect.is_some()),
        "local preview without decoded StreamFormat must still emit quality label rect"
    );

    plugin_dom::test_overlay(None);
    plugin_dom::test_clear_underlay();
}

#[test]
fn m4_gate_repair_no_full_rect_occlusion_and_native_claim_fixes() {
    use crate::luna::dom::{HostNode, Style};
    use crate::luna::dom_anchors::{self, NowPlaying, PlayerPart, Tile, TileKind, keys};
    use crate::ui::plugin_dom;

    // 1. DOM anchor non-occlusion: BAR_ICONS, FAVORITE_ICON, NP_EXPAND:icon, NP_CLOSE:icon,
    //    tile-subtitle:0:artist, PAGE_BYLINE_TEXT, QUALITY_BADGE/QUALITY_GRADIENT_*.
    let mut frame = dom_anchors::sample_frame();
    let p = frame.player.as_mut().unwrap();
    p.rects[PlayerPart::Shuffle as usize] = Some([500.0, 840.0, 32.0, 32.0]);
    p.rects[PlayerPart::Play as usize] = Some([560.0, 836.0, 40.0, 40.0]);
    p.rects[PlayerPart::Favorite as usize] = Some([220.0, 840.0, 24.0, 24.0]);
    p.rects[PlayerPart::Quality as usize] = Some([1460.0, 830.0, 121.0, 40.0]);
    frame.now_playing = Some(NowPlaying {
        expand_rect: Some([1190.0, 44.0, 28.0, 28.0]),
        close_rect: Some([1226.0, 44.0, 28.0, 28.0]),
        ..Default::default()
    });
    if let Some(page) = frame.page.as_mut() {
        page.page_id = Some("album".into());
        page.data = Some([288.0, 110.0, 1264.0, 240.0]);
        page.detail = Some([560.0, 158.0, 200.0, 120.0]);
        page.byline_picture = Some(([560.0, 210.0, 20.0, 20.0], None));
        page.byline_names = vec![("Artist".into(), Some([590.0, 210.0, 48.0, 20.0]), true)];
        page.tiles = vec![Tile {
            kind: TileKind::Album,
            title: "Album Tile".into(),
            subtitle: "Artist One".into(),
            rect: Some([288.0, 160.0, 300.0, 64.0]),
            subtitle_rect: Some([356.0, 192.0, 180.0, 18.0]),
            ..Default::default()
        }];
    }
    let tree = dom_anchors::build(&frame);
    let node = |k: &str| -> &HostNode {
        tree.nodes
            .iter()
            .find(|n| n.key == k)
            .unwrap_or_else(|| panic!("missing node {k}"))
    };
    let shuffle_btn = node(keys::SHUFFLE).rect.unwrap();
    let shuffle_ico = node("shuffle:icon").rect.unwrap();
    assert!(shuffle_ico[2] < shuffle_btn[2] && shuffle_ico[3] < shuffle_btn[3]);
    assert_eq!(node("shuffle:icon:use").rect, None);
    let play_btn = node(keys::PLAY).rect.unwrap();
    let play_ico = node("play-pause:icon").rect.unwrap();
    assert_eq!([play_ico[2], play_ico[3]], [20.0, 20.0]);
    assert!(play_ico[2] < play_btn[2]);
    let fav_ico = node(keys::FAVORITE_ICON).rect.unwrap();
    assert_eq!([fav_ico[2], fav_ico[3]], [16.0, 16.0]);
    assert_eq!(node(keys::FAVORITE_ICON_USE).rect, None);
    let np_close_ico = node(&format!("{}:icon", keys::NP_CLOSE)).rect.unwrap();
    assert_eq!([np_close_ico[2], np_close_ico[3]], [16.0, 16.0]);
    let np_expand_ico = node(&format!("{}:icon", keys::NP_EXPAND)).rect.unwrap();
    assert_eq!([np_expand_ico[2], np_expand_ico[3]], [16.0, 16.0]);
    let sub_rect = node(&keys::tile_subtitle(0)).rect.unwrap();
    let artist_rect = node(&format!("{}:artist", keys::tile_subtitle(0)))
        .rect
        .unwrap();
    assert!(artist_rect[2] < sub_rect[2]);
    let byline = node(keys::PAGE_BYLINE).rect.unwrap();
    let byline_text = node(keys::PAGE_BYLINE_TEXT).rect.unwrap();
    assert!(byline_text[0] > byline[0] && byline_text[2] < byline[2]);
    let q_container = node(keys::QUALITY).rect.unwrap();
    let q_badge = node(keys::QUALITY_BADGE).rect.unwrap();
    let q_grad = node(keys::QUALITY_GRADIENT_HIGH).rect.unwrap();
    assert!(q_badge[3] < q_container[3]);
    assert!(q_grad[2] < q_badge[2] && q_grad[3] < q_badge[3]);

    // 2. widgets::card bakes title_ink into title_galley, and hidden BPM/KEY cells paint nothing.
    let mut h = Harness::new("m4-gate-repairs");
    let pink = "rgb(255, 105, 180)";
    let pink_c32 = egui::Color32::from_rgb(255, 105, 180);
    let mut track = sample_track("222", "Hidden DJ Track");
    track.audio_analysis = Some(crate::api::models::AudioAnalysis {
        bpm: Some(128),
        key: Some("C".into()),
        key_scale: Some("MAJOR".into()),
    });
    let card_title_key = keys::card_title(0);
    let overlay = overlay_with(&[
        (
            card_title_key.as_str(),
            Style {
                color: Some(pink.into()),
                ..Default::default()
            },
        ),
        (
            "row:album:test:0:bpm",
            Style {
                display: Some("none".into()),
                ..Default::default()
            },
        ),
        (
            "row:album:test:0:key",
            Style {
                display: Some("none".into()),
                ..Default::default()
            },
        ),
        (
            keys::CONTEXT_MENU,
            Style {
                background_color: Some("rgb(20, 40, 80)".into()),
                ..Default::default()
            },
        ),
        (
            keys::NP_CLOSE,
            Style {
                color: Some(pink.into()),
                ..Default::default()
            },
        ),
        (
            keys::NP_EXPAND,
            Style {
                color: Some(pink.into()),
                ..Default::default()
            },
        ),
        (
            keys::PAGE_PLAY,
            Style {
                background_color: Some("rgb(80, 20, 140)".into()),
                ..Default::default()
            },
        ),
    ]);
    plugin_dom::test_overlay(Some(overlay));
    let _ = plugin_dom::test_frame_reset(None);
    plugin_dom::note(|f| f.page = Some(dom_anchors::Page::default()));
    let item = crate::api::models::PlayableItem::Track(track.into());
    let row_ctx = crate::model::RowContext::Context {
        uri: "tidal:album:test".into(),
        editable_playlist: None,
    };
    let out = h.run_ui(vec![], |app, ui| {
        let _ = crate::ui::widgets::card(
            ui,
            app,
            None,
            "Card Title",
            "Card Sub",
            crate::ui::widgets::CardCover::square(false),
        );
        crate::ui::widgets::with_dj_columns(|| {
            let _ = crate::ui::widgets::track_row(
                ui,
                app,
                crate::ui::widgets::TrackRow {
                    index: 0,
                    number: Some(1),
                    item: &item,
                    context: &row_ctx,
                    show_cover: false,
                    numbered: true,
                    show_album: false,
                    added_at: None,
                    show_added: false,
                    added_by: None,
                    show_added_by: false,
                    compact: false,
                    shift: 0.0,
                    picked: false,
                    picked_songs: &[],
                },
            );
        });
        let _ = crate::ui::collection::header_round_pill(
            ui,
            &app.palette,
            crate::theme::Icon::PlayFilled,
            "Play",
            true,
        );
        let frame = crate::ui::widgets::menu_frame(&app.palette);
        assert_eq!(frame.fill, egui::Color32::from_rgb(20, 40, 80));
        assert_eq!(
            crate::ui::now_playing::header_icon_ink(keys::NP_CLOSE, crate::ui::now_playing::GREY),
            pink_c32
        );
        assert_eq!(
            crate::ui::now_playing::header_icon_ink(keys::NP_EXPAND, crate::ui::now_playing::GREY),
            pink_c32
        );
    });
    let mut painted_texts = Vec::new();
    fn gather_texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Color32)>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| gather_texts(s, out)),
            egui::Shape::Text(t) => {
                let col = t
                    .galley
                    .job
                    .sections
                    .first()
                    .map(|s| s.format.color)
                    .unwrap_or(t.fallback_color);
                out.push((t.galley.text().to_string(), col));
            }
            _ => {}
        }
    }
    for cs in &out.shapes {
        gather_texts(&cs.shape, &mut painted_texts);
    }
    assert!(
        painted_texts
            .iter()
            .any(|(txt, col)| txt == "Card Title" && *col == pink_c32),
        "widgets::card must bake title_ink into title_galley"
    );
    assert!(
        !painted_texts
            .iter()
            .any(|(txt, _)| txt == "128" || txt == "8B"),
        "hidden BPM and KEY cells must paint nothing"
    );
    assert!(
        out.shapes.iter().any(|cs| matches!(
            &cs.shape,
            egui::Shape::Circle(c) if c.fill == egui::Color32::from_rgb(80, 20, 140)
        )),
        "header_round_pill must apply themed fill"
    );

    // 3. Closed queue-button must not paint queue disc or falsely claim QUEUE fill.
    plugin_dom::test_clear_underlay();
    let mut q_track = sample_track("333", "Queue Track");
    q_track.uri = "tidal:track:333".into();
    h.app.track_cache.insert("333".into(), q_track);
    h.app.resume_track = Some("tidal:track:333".into());
    h.app.show_queue_panel = false;
    plugin_dom::test_overlay(Some(overlay_with(&[(
        keys::QUEUE,
        Style {
            background_color: Some("rgb(30, 180, 90)".into()),
            ..Default::default()
        },
    )])));
    let _ = plugin_dom::test_frame_reset(None);
    let mut q_out = h.run_ui(vec![], |app, ui| {
        crate::ui::player_bar::show(app, ui);
        let built = dom_anchors::build(&plugin_dom::test_frame_reset(None));
        plugin_dom::test_underlay_flush(ui.ctx(), std::sync::Arc::new(built));
    });
    q_out.textures_delta.clear();
    let _ = plugin_dom::test_frame_reset(None);
    fn has_rect_fill(shape: &egui::Shape, target: egui::Color32) -> bool {
        match shape {
            egui::Shape::Vec(v) => v.iter().any(|s| has_rect_fill(s, target)),
            egui::Shape::Rect(r) => r.fill == target,
            _ => false,
        }
    }
    let queue_filled_by_underlay = q_out
        .shapes
        .iter()
        .any(|cs| has_rect_fill(&cs.shape, egui::Color32::from_rgb(30, 180, 90)));
    assert!(
        queue_filled_by_underlay,
        "closed queue-button must not claim QUEUE fill so underlay paints its themed background"
    );

    // 4. Covered now-playing full frame keeps titlebar BAR_TITLE above backdrop.
    if crate::ui::titlebar::visible(&h.ctx) {
        h.app.now_playing_view = true;
        plugin_dom::test_overlay(Some(overlay_with(&[(
            keys::BAR_TITLE,
            Style {
                color: Some(pink.into()),
                ..Default::default()
            },
        )])));
        let _ = plugin_dom::test_frame_reset(None);
        let full_out = h.full_frame(vec![]);
        let mut full_texts = Vec::new();
        for cs in &full_out.shapes {
            gather_texts(&cs.shape, &mut full_texts);
        }
        assert!(
            full_texts
                .iter()
                .any(|(txt, col)| txt.contains("Tidalfast") && *col == pink_c32),
            "BAR_TITLE must remain visible above now_playing backdrop"
        );
    }

    // 5. Narrow album tile subtitle (4 < w < 12) must not panic in clamp, and right-only
    //    SIDEBAR_NAV border must be claimed natively without claiming SIDEBAR border.
    let mut narrow_frame = dom_anchors::sample_frame();
    if let Some(page) = narrow_frame.page.as_mut() {
        page.tiles = vec![Tile {
            kind: TileKind::Album,
            title: "Narrow".into(),
            subtitle: "Sub".into(),
            rect: Some([288.0, 160.0, 300.0, 64.0]),
            subtitle_rect: Some([356.0, 192.0, 8.0, 18.0]),
            ..Default::default()
        }];
    }
    let narrow_tree = dom_anchors::build(&narrow_frame);
    let narrow_artist = narrow_tree
        .nodes
        .iter()
        .find(|n| n.key == format!("{}:artist", keys::tile_subtitle(0)))
        .and_then(|n| n.rect)
        .unwrap();
    assert!(narrow_artist[2] < 8.0);

    h.app.now_playing_view = false;
    plugin_dom::test_clear_underlay();
    plugin_dom::test_overlay(Some(overlay_with(&[
        (
            keys::SIDEBAR,
            Style {
                border: Some("2px solid rgb(50, 220, 120)".into()),
                ..Default::default()
            },
        ),
        (
            keys::SIDEBAR_NAV,
            Style {
                border: Some("2px solid rgb(200, 60, 120)".into()),
                border_width: Some("0px 2px 0px 0px".into()),
                ..Default::default()
            },
        ),
    ])));
    let _ = plugin_dom::test_frame_reset(None);
    let s_out = h.run_ui(vec![], |app, ui| {
        crate::ui::sidebar::show(app, ui);
        let built = dom_anchors::build(&plugin_dom::test_frame_reset(None));
        plugin_dom::test_underlay_flush(ui.ctx(), std::sync::Arc::new(built));
    });
    fn has_painted_fill(shape: &egui::Shape, target: egui::Color32) -> bool {
        match shape {
            egui::Shape::Vec(v) => v.iter().any(|s| has_painted_fill(s, target)),
            egui::Shape::Rect(r) => r.fill == target,
            egui::Shape::Mesh(m) => m.vertices.iter().any(|v| v.color == target),
            _ => false,
        }
    }
    assert!(
        s_out
            .shapes
            .iter()
            .any(|cs| has_painted_fill(&cs.shape, egui::Color32::from_rgb(200, 60, 120))),
        "right-only SIDEBAR_NAV border must paint natively"
    );
    assert_eq!(
        plugin_dom::test_colour_at(&s_out.shapes, pos2(1.0, 400.0), egui::Color32::BLACK),
        egui::Color32::from_rgb(50, 220, 120),
        "SIDEBAR border must remain unclaimed so underlay paints it"
    );

    plugin_dom::test_overlay(None);
    plugin_dom::test_clear_underlay();
}

#[test]
fn native_dialogs_and_backdrop_render_above_floating_plugin_overlays() {
    let mut h = Harness::new("parity-dialog-zorder");
    let float_id = egui::Id::new(("luna-float", 9001u64));
    let backdrop_layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("dialog-backdrop"));
    let dialog_layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("dialog"));
    let float_layer = egui::LayerId::new(egui::Order::Foreground, float_id);

    // 1. Open and close a dialog once so `dialog` already exists in egui's layer list.
    h.app.dialog = Some(Dialog::ConfirmSignOut);
    h.run_ui(vec![], |app, ui| {
        crate::ui::dialogs::show(app, ui.ctx());
    });
    h.app.dialog = None;
    h.run_ui(vec![], |app, ui| {
        crate::ui::dialogs::show(app, ui.ctx());
    });

    // 2. Now create a brand-new floating plugin overlay on Order::Foreground (e.g. zIndex > 0 canvas)
    //    and re-open the native dialog. Both backdrop and dialog must sit above luna-float.
    h.app.dialog = Some(Dialog::ConfirmSignOut);
    h.run_ui(vec![], |app, ui| {
        egui::Area::new(float_id)
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                ui.allocate_exact_size(vec2(400.0, 400.0), egui::Sense::hover());
            });
        crate::ui::dialogs::show(app, ui.ctx());
    });

    let layers: Vec<egui::LayerId> = h.ctx.memory(|m| m.layer_ids().collect());
    let pos_of = |target: egui::LayerId| {
        layers
            .iter()
            .position(|l| *l == target)
            .unwrap_or_else(|| panic!("missing layer {target:?} in {layers:?}"))
    };
    let float_pos = pos_of(float_layer);
    let backdrop_pos = pos_of(backdrop_layer);
    let dialog_pos = pos_of(dialog_layer);
    assert!(
        backdrop_pos > float_pos,
        "dialog-backdrop ({backdrop_pos}) must render above luna-float ({float_pos})"
    );
    assert!(
        dialog_pos > backdrop_pos,
        "dialog ({dialog_pos}) must render above dialog-backdrop ({backdrop_pos})"
    );
}

#[test]
fn shortcuts_dialog_keycaps_clear_the_vertical_scrollbar() {
    let mut h = Harness::new("parity-shortcuts-gutter");
    // 1600x900 at 1.1 scale -> ~1454x818 points, where shortcuts list scrolls vertically.
    h.screen = Rect::from_min_size(Pos2::ZERO, vec2(1454.5, 818.2));
    h.app.dialog = Some(Dialog::Shortcuts);
    h.full_frame(vec![]);
    let out = h.full_frame(vec![]);

    let keycap_fill = egui::Color32::from_rgb(70, 70, 72);
    let mut keycap_rects = Vec::new();
    fn collect_rects(shape: &egui::Shape, keycap_fill: egui::Color32, keycaps: &mut Vec<Rect>) {
        match shape {
            egui::Shape::Vec(v) => v
                .iter()
                .for_each(|s| collect_rects(s, keycap_fill, keycaps)),
            egui::Shape::Rect(r)
                if r.fill == keycap_fill && (r.rect.height() - 26.0).abs() < 1.0 =>
            {
                keycaps.push(r.rect);
            }
            _ => {}
        }
    }
    for cs in &out.shapes {
        collect_rects(&cs.shape, keycap_fill, &mut keycap_rects);
    }
    let card = h.app.dialog_rect.expect("dialog_rect must be recorded");
    // Card has 24pt padding on each side; scrollbar sits at card.max.x - 24.0.
    let scroll_right = card.max.x - 24.0;
    let body_keycaps: Vec<Rect> = keycap_rects
        .into_iter()
        .filter(|r| r.min.y > card.min.y + 80.0)
        .collect();
    assert!(!body_keycaps.is_empty(), "body keycaps must be painted");
    let max_right = body_keycaps
        .iter()
        .map(|r| r.max.x)
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        max_right <= scroll_right - 14.0,
        "right-column keycaps ({max_right}) must clear vertical scrollbar at {scroll_right} (card: {card:?})"
    );
}

#[test]
fn multipage_playlist_header_keeps_total_duration() {
    let mut h = Harness::new("parity-multipage-playlist-duration");
    let playlist = Playlist {
        id: "pl-multi".into(),
        uri: "tidal:playlist:pl-multi".into(),
        name: "Big Playlist".into(),
        owner: Owner {
            id: Some("100".into()),
            display_name: Some("Demo".into()),
            uri: None,
        },
        tracks: Some(crate::api::models::TrackCount { total: 593 }),
        duration_secs: Some(36 * 3600 + 58 * 60 + 22),
        ..Default::default()
    };
    let mut pl_page = crate::model::PlaylistPage {
        playlist: Loadable::Loaded(playlist),
        ..Default::default()
    };
    pl_page.items.absorb(
        0,
        crate::api::models::Page {
            items: vec![crate::api::models::PlaylistItem {
                added_at: None,
                is_local: false,
                added_by: None,
                item: Some(PlayableItem::Track(sample_track("1", "Song One").into())),
                track: None,
            }],
            total: 593,
            limit: 100,
            offset: 0,
            next: Some("100".into()),
        },
    );
    assert!(!pl_page.items.is_complete());
    h.app.playlist_pages.insert("pl-multi".into(), pl_page);
    h.app.open(Page::Playlist("pl-multi".into()));

    h.full_frame(vec![]);
    let out = h.full_frame(vec![]);
    let mut texts = Vec::new();
    fn gather(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| gather(s, out)),
            egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
            _ => {}
        }
    }
    for cs in &out.shapes {
        gather(&cs.shape, &mut texts);
    }
    assert!(
        texts
            .iter()
            .any(|t| t.eq_ignore_ascii_case("593 tracks (36:58:22)")),
        "multi-page playlist header must include total duration from playlist.duration_secs; got: {texts:?}"
    );
}

#[test]
fn home_recently_played_renders_three_column_compact_grid() {
    let mut h = Harness::new("parity-home-recently-played-compact");
    h.screen = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0));
    h.app.offline = false;
    h.app.network_reachable = true;
    h.app.home.recently_played = Loadable::Loaded(std::sync::Arc::new(Vec::new()));
    h.app.home.top_artists = Loadable::Loaded(std::sync::Arc::new(Vec::new()));
    h.app.home.top_tracks = Loadable::Loaded(std::sync::Arc::new(Vec::new()));
    h.app.home.recommendations = Loadable::Loaded(std::sync::Arc::new(Vec::new()));

    let recent_items = vec![
        ShelfItem::Artist(Artist {
            id: "a1".into(),
            uri: "tidal:artist:a1".into(),
            name: "J. Cole".into(),
            ..Default::default()
        }),
        ShelfItem::Album(Album {
            id: "alb1".into(),
            uri: "tidal:album:alb1".into(),
            name: "Recovery".into(),
            artists: vec![ArtistRef {
                id: Some("a2".into()),
                name: "Eminem".into(),
                ..Default::default()
            }],
            explicit: true,
            ..Default::default()
        }),
        ShelfItem::Playlist(Playlist {
            id: "p1".into(),
            uri: "tidal:playlist:p1".into(),
            name: "e2".into(),
            owner: Owner {
                id: Some("100".into()),
                display_name: Some("Demo".into()),
                uri: None,
            },
            ..Default::default()
        }),
        ShelfItem::Artist(Artist {
            id: "a3".into(),
            uri: "tidal:artist:a3".into(),
            name: "Offset".into(),
            ..Default::default()
        }),
        ShelfItem::Album(Album {
            id: "alb2".into(),
            uri: "tidal:album:alb2".into(),
            name: "GNX".into(),
            artists: vec![ArtistRef {
                id: Some("a4".into()),
                name: "Kendrick Lamar".into(),
                ..Default::default()
            }],
            ..Default::default()
        }),
        ShelfItem::Artist(Artist {
            id: "a5".into(),
            uri: "tidal:artist:a5".into(),
            name: "Logic".into(),
            ..Default::default()
        }),
    ];
    h.app.home.shelves = Loadable::Loaded(std::sync::Arc::new(vec![crate::api::models::Shelf {
        title: "Recently played".into(),
        items: recent_items,
        more: Some("home/pages/CONTINUE_LISTEN_TO".into()),
        layout: crate::api::models::ShelfLayout::Compact,
        module_id: "CONTINUE_LISTEN_TO".into(),
        ..Default::default()
    }]));
    h.app.open(Page::Home);

    let out = h.run_ui(vec![], |app, ui| {
        crate::ui::home::show(app, ui);
    });

    let mut big_covers = 0usize;
    let mut compact_covers = Vec::new();
    fn scan_covers(shape: &egui::Shape, big: &mut usize, compact: &mut Vec<Rect>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| scan_covers(s, big, compact)),
            egui::Shape::Rect(r) => {
                if (r.rect.width() - 56.0).abs() < 0.5 && (r.rect.height() - 56.0).abs() < 0.5 {
                    compact.push(r.rect);
                } else if r.rect.width() >= 180.0 && (r.rect.width() - r.rect.height()).abs() < 2.0
                {
                    *big += 1;
                }
            }
            egui::Shape::Circle(c) => {
                if (c.radius - 28.0).abs() < 0.5 {
                    compact.push(Rect::from_center_size(c.center, vec2(56.0, 56.0)));
                } else if c.radius >= 90.0 {
                    *big += 1;
                }
            }
            _ => {}
        }
    }
    for cs in &out.shapes {
        scan_covers(&cs.shape, &mut big_covers, &mut compact_covers);
    }
    assert_eq!(
        big_covers, 0,
        "Recently played must not render 204px shelf cards"
    );
    assert_eq!(
        compact_covers.len(),
        6,
        "Recently played must render 6 compact 56px item covers; got {compact_covers:?}"
    );
    let mut xs: Vec<i32> = compact_covers
        .iter()
        .map(|r| r.min.x.round() as i32)
        .collect();
    xs.sort_unstable();
    xs.dedup();
    let mut ys: Vec<i32> = compact_covers
        .iter()
        .map(|r| r.min.y.round() as i32)
        .collect();
    ys.sort_unstable();
    ys.dedup();
    assert_eq!(xs.len(), 3, "expected 3 columns at 1280px, got {xs:?}");
    assert_eq!(ys.len(), 2, "expected 2 rows for 6 items, got {ys:?}");
}

#[test]
fn ctrl_f_focus_search_selects_existing_query_so_typing_replaces_it() {
    let mut h = Harness::new("parity-ctrl-f-select-all");
    h.app.search.query = "nf".into();
    // Draw once to instantiate the topbar search TextEdit widget.
    h.full_frame(vec![]);

    // Trigger FocusSearch (as Ctrl+F / '/' does).
    h.app.apply(Action::FocusSearch, &h.ctx);
    h.full_frame(vec![]);
    // Typing on the focused search field must replace "nf", not append to it.
    h.full_frame(vec![egui::Event::Text("j cole".into())]);
    assert_eq!(
        h.app.search.query, "j cole",
        "FocusSearch must select existing query so typing replaces it"
    );
}

#[test]
fn compact_home_items_drag_tracks_and_open_video_actions() {
    let mut h = Harness::new("parity-compact-drag-video");
    h.screen = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0));
    h.app.offline = false;
    h.app.network_reachable = true;
    h.app.home.recently_played = Loadable::Loaded(std::sync::Arc::new(Vec::new()));
    h.app.home.top_artists = Loadable::Loaded(std::sync::Arc::new(Vec::new()));
    h.app.home.top_tracks = Loadable::Loaded(std::sync::Arc::new(Vec::new()));
    h.app.home.recommendations = Loadable::Loaded(std::sync::Arc::new(Vec::new()));

    let mut track = sample_track("tr1", "Track One");
    track.uri = "tidal:track:tr1".into();
    let video = crate::api::models::Video {
        id: "vid1".into(),
        name: "Video One".into(),
        artist: "Video Artist".into(),
        artists: vec![ArtistRef {
            id: Some("va1".into()),
            name: "Video Artist".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let album = Album {
        id: "alb1".into(),
        uri: "tidal:album:alb1".into(),
        name: "Album One".into(),
        artists: vec![ArtistRef {
            id: Some("aa1".into()),
            name: "Album Artist".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    h.app.home.shelves = Loadable::Loaded(std::sync::Arc::new(vec![crate::api::models::Shelf {
        title: "Recently played".into(),
        items: vec![
            ShelfItem::Track(track),
            ShelfItem::Video(video),
            ShelfItem::Album(album),
        ],
        layout: crate::api::models::ShelfLayout::Compact,
        module_id: "CONTINUE_LISTEN_TO".into(),
        ..Default::default()
    }]));
    h.app.open(Page::Home);

    let out = h.run_ui(vec![], |app, ui| {
        crate::ui::home::show(app, ui);
    });
    h.record_tree(&out);

    let button_rect = |title: &str| -> Rect {
        let node = h
            .active_nodes()
            .into_iter()
            .find_map(|(_, n)| {
                (n.role() == egui::accesskit::Role::Button && n.label() == Some(title)).then_some(n)
            })
            .unwrap_or_else(|| panic!("missing button node for {title:?}"));
        let b = node.bounds().expect("button node must have bounds");
        Rect::from_min_max(
            pos2(b.x0 as f32, b.y0 as f32),
            pos2(b.x1 as f32, b.y1 as f32),
        )
    };
    let track_rect = button_rect("Track One");
    let video_rect = button_rect("Video One");
    let album_rect = button_rect("Album One");

    // 1. Dragging a compact ShelfItem::Track must set DragTrack (not DragContext).
    let start = track_rect.center();
    h.run_ui(
        vec![
            egui::Event::PointerMoved(start),
            egui::Event::PointerButton {
                pos: start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
        |app, ui| {
            crate::ui::home::show(app, ui);
        },
    );
    let mut track_drag_payload = None;
    let mut track_context_payload = false;
    h.run_ui(
        vec![egui::Event::PointerMoved(start + vec2(48.0, 0.0))],
        |app, ui| {
            crate::ui::home::show(app, ui);
            track_drag_payload = egui::DragAndDrop::payload::<crate::model::DragTrack>(ui.ctx());
            track_context_payload =
                egui::DragAndDrop::has_payload_of_type::<crate::model::DragContext>(ui.ctx());
        },
    );
    assert!(
        !track_context_payload,
        "compact ShelfItem::Track must not set DragContext"
    );
    let dragged_track =
        track_drag_payload.expect("compact ShelfItem::Track must start DragTrack drag");
    assert_eq!(dragged_track.items.len(), 1);
    assert_eq!(dragged_track.items[0].uri(), "tidal:track:tr1");
    h.run_ui(
        vec![egui::Event::PointerButton {
            pos: start + vec2(48.0, 0.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
        |app, ui| {
            crate::ui::home::show(app, ui);
        },
    );

    // 2. Dragging a compact ShelfItem::Album must set DragContext.
    let alb_start = album_rect.center();
    h.run_ui(
        vec![
            egui::Event::PointerMoved(alb_start),
            egui::Event::PointerButton {
                pos: alb_start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
        |app, ui| {
            crate::ui::home::show(app, ui);
        },
    );
    let mut album_context_payload = None;
    h.run_ui(
        vec![egui::Event::PointerMoved(alb_start + vec2(48.0, 0.0))],
        |app, ui| {
            crate::ui::home::show(app, ui);
            album_context_payload =
                egui::DragAndDrop::payload::<crate::model::DragContext>(ui.ctx());
        },
    );
    let dragged_album =
        album_context_payload.expect("compact ShelfItem::Album must set DragContext");
    assert_eq!(dragged_album.uri, "tidal:album:alb1");
    h.run_ui(
        vec![egui::Event::PointerButton {
            pos: alb_start + vec2(48.0, 0.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
        |app, ui| {
            crate::ui::home::show(app, ui);
        },
    );

    // 3. Clicking the body of a compact ShelfItem::Video (outside 56px cover) must play it.
    let video_body = pos2(video_rect.left() + 80.0, video_rect.center().y);
    assert!(video_body.x < video_rect.right() - 36.0);
    let mut video_click_actions = Vec::new();
    h.click_ui(video_body, &mut |app, ui| {
        crate::ui::home::show(app, ui);
        video_click_actions.extend(app.actions.iter().cloned());
    });
    assert!(
        video_click_actions.iter().any(|a| matches!(
            a,
            Action::PlayUris { uris, index: 0 } if uris.as_slice() == ["tidal:video:vid1"]
        )),
        "clicking compact ShelfItem::Video body must dispatch PlayUris; got {video_click_actions:?}"
    );

    // 4. Clicking the "..." menu button of compact ShelfItem::Video must render video menu items.
    let video_more = pos2(video_rect.right() - 16.0, video_rect.center().y);
    h.click_ui(video_more, &mut |app, ui| {
        crate::ui::home::show(app, ui);
    });
    let menu_out = h.run_ui(vec![], |app, ui| {
        crate::ui::home::show(app, ui);
    });
    let mut texts = Vec::new();
    fn gather_menu_text(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| gather_menu_text(s, out)),
            egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
            _ => {}
        }
    }
    for cs in &menu_out.shapes {
        gather_menu_text(&cs.shape, &mut texts);
    }
    assert!(
        texts.iter().any(|t| t == "Play next") && texts.iter().any(|t| t == "Open on TIDAL"),
        "compact ShelfItem::Video menu must render video actions; got {texts:?}"
    );
}

#[test]
fn upload_dialog_with_open_popup_stays_above_floating_plugin_overlays() {
    let mut h = Harness::new("parity-upload-popup-zorder");
    let float_id = egui::Id::new(("luna-float", 9002u64));
    let popup_id = egui::Id::new("upload-test-popup");
    let backdrop_layer =
        egui::LayerId::new(egui::Order::Foreground, egui::Id::new("dialog-backdrop"));
    let dialog_layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::new("dialog"));
    let float_layer = egui::LayerId::new(egui::Order::Foreground, float_id);
    let popup_layer = egui::LayerId::new(egui::Order::Foreground, popup_id);

    // 1. Open Dialog::Upload and an Order::Foreground popup inside it.
    h.app.dialog = Some(Dialog::Upload(Box::new(
        crate::uploads::UploadDialog::Organize { files: Vec::new() },
    )));
    h.run_ui(vec![], |app, ui| {
        crate::ui::dialogs::show(app, ui.ctx());
        let anchor = ui.button("Upload menu anchor");
        egui::Popup::open_id(ui.ctx(), popup_id);
        egui::Popup::menu(&anchor).id(popup_id).show(|ui| {
            let _ = ui.button("Upload popup item");
        });
    });

    // 2. Next frame (like mod.rs): spawn a brand-new Order::Foreground luna-float Area BEFORE
    //    dialogs::show while the upload popup remains open. Backdrop + Upload must sit above
    //    luna-float, and the popup must remain on top of Upload.
    h.run_ui(vec![], |app, ui| {
        let anchor = ui.button("Upload menu anchor");
        egui::Popup::menu(&anchor).id(popup_id).show(|ui| {
            let _ = ui.button("Upload popup item");
        });
        egui::Area::new(float_id)
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                ui.allocate_exact_size(vec2(400.0, 400.0), egui::Sense::hover());
            });
        crate::ui::dialogs::show(app, ui.ctx());
    });

    let layers: Vec<egui::LayerId> = h.ctx.memory(|m| m.layer_ids().collect());
    let pos_of = |target: egui::LayerId| {
        layers
            .iter()
            .position(|l| *l == target)
            .unwrap_or_else(|| panic!("missing layer {target:?} in {layers:?}"))
    };
    let float_pos = pos_of(float_layer);
    let backdrop_pos = pos_of(backdrop_layer);
    let dialog_pos = pos_of(dialog_layer);
    let popup_pos = pos_of(popup_layer);
    assert!(
        backdrop_pos > float_pos,
        "Upload backdrop ({backdrop_pos}) must render above luna-float ({float_pos}) even with popup open"
    );
    assert!(
        dialog_pos > backdrop_pos,
        "Upload dialog ({dialog_pos}) must render above backdrop ({backdrop_pos})"
    );
    assert!(
        popup_pos > dialog_pos,
        "Upload popup ({popup_pos}) must remain above Upload dialog ({dialog_pos})"
    );
}
