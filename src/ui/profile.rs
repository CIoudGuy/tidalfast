//! A TIDAL profile page: the round picture, the name, follower and
//! following counts when TIDAL gives them, a My Activity link, and the
//! profile's public playlists.

use egui::{Rect, Sense, Vec2, pos2, vec2};

use crate::api::models::{ShelfItem, pick_image};
use crate::app::App;
use crate::i18n::{gettext, pgettext};
use crate::model::{Loadable, Page};
use crate::theme::{self, Icon};

use super::skeleton;
use super::widgets;

/// The picture's size, as an album's cover.
const PICTURE: f32 = 240.0;

/// The profile page of the user with `id`.
pub fn show(app: &mut App, ui: &mut egui::Ui, id: &str) {
    let palette = app.palette;
    let Some(entry) = app.profiles.remove(id) else {
        if !app.network_reachable {
            super::downloads::offline_blank(app, ui);
            return;
        }
        skeleton::loading(ui, ("profile", id));
        skeleton::page_header(ui, &palette, true);
        skeleton::collection_grid(ui, &palette, 1, super::home::DETAILED_CARD_TEXT, false);
        return;
    };
    let Loadable::Loaded(profile) = entry else {
        let failed = match &entry {
            Loadable::Failed(message) => Some(message.clone()),
            _ => None,
        };
        app.profiles.insert(id.to_string(), entry);
        if let Some(message) = failed {
            ui.add_space(super::collection::HERO_TOP);
            widgets::error_row(ui, app, &message, Some(Page::Profile(id.to_string())));
        } else {
            if !app.network_reachable {
                super::downloads::offline_blank(app, ui);
                return;
            }
            skeleton::loading(ui, ("profile", id));
            skeleton::page_header(ui, &palette, true);
            skeleton::collection_grid(ui, &palette, 1, super::home::DETAILED_CARD_TEXT, false);
        }
        return;
    };
    show_loaded(app, ui, id, &profile);
    app.profiles
        .insert(id.to_string(), Loadable::Loaded(profile));
}

fn show_loaded(app: &mut App, ui: &mut egui::Ui, id: &str, profile: &crate::api::models::Profile) {
    let palette = app.palette;
    skeleton::fade_in(ui, ("profile", id));
    ui.add_space(super::collection::HERO_TOP);
    let size = if ui.available_width() > 720.0 {
        PICTURE
    } else {
        160.0
    };
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), size), Sense::hover());
    let picture = Rect::from_min_size(row.min, Vec2::splat(size));
    // A theme's rules for the picture (the cotton candy family's tinted
    // rounded square) restyle it; without them it is the round picture.
    let themed = super::plugin_dom::profile_picture(picture);
    // A picture a plugin put in its `img` is the one shown.
    let image = super::plugin_dom::picture(|| crate::luna::dom_anchors::keys::PROFILE_PIC_IMG)
        .or_else(|| pick_image(&profile.images, app.art_px(size)).map(str::to_string));
    widgets::paint_themed_cover(
        ui,
        &palette,
        themed,
        egui::Id::new(("profile-picture", id)),
        image.as_deref(),
        picture,
        size / 2.0,
        false,
        Icon::User,
        Some(app.backend.art()),
    );
    // The name and the counts beside the picture, centred on it, wrapped and
    // clipped so narrow viewports never overflow past the right edge.
    let left = picture.right() + 32.0;
    let text_right = row.right().max(left + 1.0);
    let text_width = (text_right - left).max(1.0);
    let counts = [
        (
            profile.followers,
            pgettext(app.locale, "profile", "Followers"),
        ),
        (
            profile.following,
            pgettext(app.locale, "profile", "Following"),
        ),
    ];
    let shown: Vec<_> = counts
        .iter()
        .filter_map(|(count, label)| count.map(|count| (count, label)))
        .collect();
    let pairs: Vec<_> = shown
        .into_iter()
        .map(|(count, label)| {
            let number =
                ui.painter()
                    .layout_no_wrap(count.to_string(), theme::bold(14.0), palette.text);
            let text = ui.painter().layout_no_wrap(
                label.to_string(),
                theme::semibold(14.0),
                palette.secondary,
            );
            let pair_w = number.size().x + 6.0 + text.size().x;
            (number, text, pair_w)
        })
        .collect();
    let mut stat_rows = if pairs.is_empty() { 0usize } else { 1usize };
    let mut probe_x = left;
    for (_, _, pair_w) in &pairs {
        if probe_x > left && probe_x + pair_w > text_right {
            stat_rows += 1;
            probe_x = left;
        }
        probe_x += pair_w + 20.0;
    }
    let stats_height = stat_rows as f32 * 22.0;
    let block = 40.0
        + if stat_rows > 0 {
            10.0 + stats_height
        } else {
            0.0
        };
    let mut y = (row.center().y - block / 2.0).max(row.top());
    let text_clip = Rect::from_min_max(pos2(left, row.top()), pos2(text_right, row.bottom()))
        .intersect(ui.clip_rect());
    let clipped = ui.painter().with_clip_rect(text_clip);
    let name = crate::bidi::layout(
        ui.painter(),
        &profile.name,
        theme::bold(32.0),
        palette.text,
        text_width,
        1,
        Some(crate::bidi::ELLIPSIS),
    );
    clipped.galley(
        pos2(left, y + 20.0 - name.size().y / 2.0),
        name,
        palette.text,
    );
    y += 50.0;
    let mut x = left;
    for (number, text, pair_w) in pairs {
        if x > left && x + pair_w > text_right {
            x = left;
            y += 22.0;
        }
        let num_w = number.size().x;
        clipped.galley(pos2(x, y), number, palette.text);
        x += num_w + 6.0;
        let label_w = text.size().x;
        clipped.galley(pos2(x, y), text, palette.secondary);
        x += label_w + 20.0;
    }

    // My Activity: TIDAL's monthly top artists. Only for the signed-in
    // account's own profile; TIDAL keeps it private.
    // Profile actions: My Activity (own profile), Follow (when linked to an
    // artistId; TIDAL desktop has no user-to-user follow endpoint), and Share.
    ui.add_space(32.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        if app.user_id() == Some(id) {
            let label = gettext(app.locale, "My Activity");
            if widgets::tidal_pill(ui, &label, false).clicked() {
                app.actions
                    .push(crate::model::Action::Open(Page::MyActivity));
            }
        } else if let Some(artist_id) = profile.artist_id.as_deref() {
            let artist_uri = format!("tidal:artist:{artist_id}");
            let followed = app.is_saved(&artist_uri).unwrap_or(false);
            let label = if followed {
                gettext(app.locale, "Following")
            } else {
                gettext(app.locale, "Follow")
            };
            if widgets::tidal_pill(ui, &label, followed).clicked() {
                app.actions
                    .push(crate::model::Action::ToggleSaved(artist_uri));
            }
        }
        let share_label = gettext(app.locale, "Share");
        if widgets::tidal_pill(ui, &share_label, false).clicked() {
            app.actions
                .push(crate::model::Action::CopyLink(format!("tidal:user:{id}")));
        }
    });
    ui.add_space(40.0);

    widgets::section_header_link(ui, &palette, &gettext(app.locale, "Playlists"), None);
    ui.add_space(16.0);
    if profile.playlists.is_empty() {
        theme::subtle(
            ui,
            &palette,
            &gettext(app.locale, "No public playlists yet."),
        );
        return;
    }
    ui.push_id(("profile-playlists", id), |ui| {
        widgets::grid(ui, |ui| {
            for playlist in &profile.playlists {
                super::home::tidal_card(app, ui, &ShelfItem::Playlist(playlist.clone()), true);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_shows_offline_state_when_unloaded_offline() {
        let root = crate::paths::unique_test_dir("profile-offline");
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
        app.settings.offline_mode = true;
        app.network_reachable = false;
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 600.0))),
                ..Default::default()
            },
            |ui| show(&mut app, ui, "user-42"),
        );
        out.textures_delta.clear();
        let has_offline = out.shapes.iter().any(|c| match &c.shape {
            egui::Shape::Text(t) => t.galley.text().contains("Offline mode"),
            _ => false,
        });
        assert!(has_offline, "expected offline state for unloaded Profile");
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }
}
