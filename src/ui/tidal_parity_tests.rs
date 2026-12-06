use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use egui::{Key, Modifiers, Pos2, Rect, pos2, vec2};

use crate::api::models::{Album, ArtistRef, PlayableItem, Profile, ShelfItem, Track};
use crate::app::{App, AppOptions};
use crate::backend::{AuthStatus, Event};
use crate::model::{Action, Credit, Dialog, Loadable, Page, TrackCredits};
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
    let avatar_pos = h.button_center("Demo").expect("avatar button");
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
    let numeric_other = PlayableItem::Track(sample_track("987654", "Any Other Song"));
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
    let local_track = PlayableItem::Track(Track {
        uri: "tidal:track:local-demo".into(),
        id: None,
        name: "Local File".into(),
        ..Default::default()
    });
    h.run_ui(vec![], |app, ui| {
        crate::ui::widgets::item_menu(ui, app, &local_track, None, None);
    });
    assert!(h.button_center("Credits").is_none());

    // Video URI item hides Credits cleanly.
    let video = PlayableItem::Track(Track {
        uri: "tidal:video:12345".into(),
        id: Some("12345".into()),
        name: "Music Video".into(),
        ..Default::default()
    });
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
