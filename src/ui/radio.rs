//! Radio and mix pages. A radio is TIDAL's mix for a song, playlist, album,
//! or artist; a mix is one of TIDAL's generated lists (My Mix, Daily
//! Discovery, a saved radio). Both are laid out as a playlist, with the
//! songs they show being the songs they play.

use std::sync::Arc;

use crate::api::models::{PlayableItem, Track};
use crate::app::App;
use crate::i18n::{Locale, gettext};
use crate::model::{Loadable, Page, RowContext};
use crate::theme::Icon;
use crate::util;

use super::collection::{
    Actions, Hero, HeroArt, Table, actions_row, hero, hero_images, remember_table_items, table,
    table_items_hit,
};
use super::skeleton;
use super::widgets;

pub fn radio(app: &mut App, ui: &mut egui::Ui, seed: &str) {
    let key = Page::Radio(seed.to_string());
    let Some(station) = util::station_uri(seed) else {
        return;
    };
    if !app.radio_pages.contains_key(seed) {
        app.ensure_loaded(key.clone());
    }
    let Some(page) = app.radio_pages.get(seed) else {
        return;
    };
    let locale = app.locale;
    let name = app
        .radio_name(seed)
        .or_else(|| page.name.clone())
        .unwrap_or_else(|| gettext(locale, "Radio").into_owned());
    let mut images = app.radio_images(seed);
    if images.is_empty() {
        images.clone_from(&page.images);
    }
    let generation = page.generation;
    let refreshing = page.refreshing;
    let state = match &page.songs {
        Loadable::Loaded(songs) => Ok(Some((
            songs.len(),
            songs
                .iter()
                .map(|song| song.duration_ms as u64)
                .sum::<u64>(),
            featuring(locale, songs),
        ))),
        Loadable::Failed(error) => Err(error.clone()),
        Loadable::Loading | Loadable::NotLoaded => Ok(None),
    };
    let seed_page = match util::uri_kind(seed) {
        Some("track") => None,
        _ => Page::from_uri(seed),
    };

    let mut byline = Vec::new();
    if let Some(seed_page) = seed_page {
        byline.push((based_on(locale, seed).into_owned(), Some(seed_page)));
    }
    let mut description = None;
    let mut meta = Vec::new();
    if let Ok(Some((count, duration, artists))) = &state {
        meta.push(super::collection::tracks_and_time(
            locale,
            u32::try_from(*count).unwrap_or(u32::MAX),
            Some(*duration),
        ));
        description.clone_from(artists);
    }
    hero(
        app,
        ui,
        Hero {
            images: hero_images(&images, None, false, HeroArt::of(app)),
            liked: false,
            kind: gettext(locale, "Radio"),
            title: &name,
            description,
            byline,
            avatar: None,
            round: false,
            meta,
            badge: None,
            title_color: None,
            radio: true,
            add_collaborator: None,
            stack_narrow: false,
        },
    );

    match state {
        Ok(Some(_)) => {}
        Ok(None) => {
            if !app.network_reachable {
                super::downloads::offline_blank(app, ui);
                return;
            }
            ui.add_enabled_ui(false, |ui| {
                actions_row(
                    app,
                    ui,
                    radio_actions(seed, &station, &name, None, false),
                    None,
                )
            });
            skeleton::track_rows(ui, &app.palette, 10, 64.0, skeleton::Columns::MIX);
            return;
        }
        Err(error) => {
            ui.add_enabled_ui(false, |ui| {
                actions_row(
                    app,
                    ui,
                    radio_actions(seed, &station, &name, None, false),
                    None,
                )
            });
            widgets::error_row(ui, app, &error, Some(key));
            return;
        }
    }
    let names = app.user_names_revision;
    let items = match table_items_hit(app, &key, generation, generation, names) {
        Some(items) => items,
        None => {
            let rows = app
                .radio_pages
                .get(seed)
                .and_then(|page| page.songs.get())
                .into_iter()
                .flatten()
                .map(|track| (PlayableItem::Track(track.clone().into()), None, None))
                .collect();
            remember_table_items(app, key.clone(), generation, generation, names, rows)
        }
    };
    let uris: Arc<[String]> = items
        .iter()
        .map(|(item, _, _)| item.uri().to_string())
        .collect::<Vec<_>>()
        .into();
    let sort = app.table_sorts.get(&key).copied();
    let table_view =
        super::collection::prepare_table_view(ui, app, &key, &items, "", sort, generation);
    let view_uris = table_view
        .view_uris
        .as_ref()
        .map(Arc::clone)
        .unwrap_or_else(|| Arc::clone(&uris));
    actions_row(
        app,
        ui,
        radio_actions(seed, &station, &name, Some(view_uris), !refreshing),
        None,
    );
    // TIDAL's mix table starts 64 under the controls, 16 lower than an
    // album's.
    ui.add_space(16.0);
    table(
        app,
        ui,
        Table {
            items: &items,
            row_offset: 0,
            pagination: None,
            context: RowContext::View {
                uris,
                context_uri: station,
                editable_playlist: None,
            },
            show_album: true,
            show_cover: true,
            numbered: false,
            show_added: false,
            show_added_by: false,
            page: key,
            loading: false,
            error: None,
            can_load_more: false,
            filter: "",
            items_revision: generation,
            volumes: &[],
        },
    );
}

/// A TIDAL mix, by its id.
pub fn mix(app: &mut App, ui: &mut egui::Ui, id: &str) {
    let key = Page::Mix(id.to_string());
    if !app.mix_pages.contains_key(id) {
        app.ensure_loaded(key.clone());
    }
    let Some(page) = app.mix_pages.get(id) else {
        return;
    };
    let palette = app.palette;
    let locale = app.locale;
    let uri = format!("tidal:mix:{id}");
    let (name, subtitle, images, title_color) = match page.mix.get() {
        Some(mix) => (
            mix.name.clone(),
            mix.subtitle.clone(),
            mix.images.clone(),
            mix_title_color_for(mix.title_color.as_deref(), &palette),
        ),
        None => (gettext(locale, "Mix").into_owned(), None, Vec::new(), None),
    };
    let generation = page.generation;
    let revision = page.tracks.revision;
    let songs_empty = page.tracks.items.is_empty();
    let description = subtitle.or_else(|| featuring(locale, &page.tracks.items));
    let loading = page.tracks.loading || !page.tracks.loaded_once;
    let error = page.tracks.error.clone().or_else(|| match &page.mix {
        Loadable::Failed(error) => Some(error.clone()),
        _ => None,
    });
    if songs_empty && !app.network_reachable {
        super::downloads::offline_blank(app, ui);
        return;
    }
    // TIDAL's mix header has no track count or length, only the title in
    // the mix's colour and its artists.
    hero(
        app,
        ui,
        Hero {
            images: hero_images(&images, None, false, HeroArt::of(app)),
            liked: false,
            kind: gettext(locale, "Mix"),
            title: &name,
            description,
            byline: Vec::new(),
            avatar: None,
            round: false,
            meta: Vec::new(),
            badge: None,
            title_color,
            radio: true,
            add_collaborator: None,
            stack_narrow: false,
        },
    );
    let names = app.user_names_revision;
    let items = match table_items_hit(app, &key, generation, revision, names) {
        Some(items) => items,
        None => {
            let rows = app
                .mix_pages
                .get(id)
                .map(|page| {
                    page.tracks
                        .items
                        .iter()
                        .map(|track| (PlayableItem::Track(track.clone().into()), None, None))
                        .collect()
                })
                .unwrap_or_default();
            remember_table_items(app, key.clone(), generation, revision, names, rows)
        }
    };
    let saved = app.is_saved(&uri).unwrap_or(false);
    let uris: Arc<[String]> = items
        .iter()
        .map(|(item, _, _)| item.uri().to_string())
        .collect::<Vec<_>>()
        .into();
    let sort = app.table_sorts.get(&key).copied();
    let table_view =
        super::collection::prepare_table_view(ui, app, &key, &items, "", sort, revision);
    let offline_view = (!app.network_reachable)
        .then(|| super::collection::offline_kept_uris(app, Some(&uri), &items, &table_view.visible))
        .flatten();
    let mix_view = if !app.network_reachable {
        offline_view.clone()
    } else {
        table_view
            .view_uris
            .as_ref()
            .map(Arc::clone)
            .or_else(|| (!uris.is_empty()).then(|| Arc::clone(&uris)))
    };
    let actions = Actions {
        play_uri: Some(uri.clone()),
        view: mix_view,
        saved: Some((uri.clone(), saved)),
        saved_icons: (Icon::Heart, Icon::HeartFilled),
        saved_tooltips: (
            gettext(locale, "Add to My Collection"),
            gettext(locale, "Remove from My Collection"),
        ),
        owned_playlist: None,
        reload: Some((key.clone(), loading)),
        name: &name,
        save_radio: None,
    };
    if !app.network_reachable && offline_view.is_none() {
        super::collection::disabled_actions_row(app, ui, actions, None);
    } else {
        actions_row(app, ui, actions, None);
    }
    let can_load_more = app
        .mix_pages
        .get(id)
        .is_some_and(|page| page.tracks.can_load_more());
    // TIDAL's mix table starts 64 under the controls, 16 lower than an
    // album's.
    ui.add_space(16.0);
    table(
        app,
        ui,
        Table {
            items: &items,
            row_offset: 0,
            pagination: None,
            context: RowContext::View {
                uris,
                context_uri: uri,
                editable_playlist: None,
            },
            show_album: true,
            show_cover: true,
            numbered: false,
            show_added: false,
            show_added_by: false,
            page: key,
            loading,
            error: error.as_deref(),
            can_load_more,
            filter: "",
            items_revision: revision,
            volumes: &[],
        },
    );
}

/// A `#rrggbb` colour from TIDAL.
/// A mix title's colour: the mix's own, which TIDAL 2.46.0 writes on the
/// title itself (`h2._titleText_e186d6e[style="color: ..."]`, captured), so
/// a theme's root `--track-vibrant-color` (Abyss Neptune's white) no longer
/// reaches it; only a rule naming the title does, which the header's
/// anchor carries.
pub(crate) fn mix_title_color(own: Option<&str>) -> Option<egui::Color32> {
    own.and_then(hex_color)
}

/// Mix title colour adjusted for WCAG AA contrast on Light surfaces.
pub(crate) fn mix_title_color_for(
    own: Option<&str>,
    palette: &crate::theme::Palette,
) -> Option<egui::Color32> {
    mix_title_color(own).map(|color| super::collection::contrast_title_color(color, palette))
}

fn hex_color(text: &str) -> Option<egui::Color32> {
    let hex = text.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    Some(egui::Color32::from_rgb(
        (value >> 16) as u8,
        (value >> 8) as u8,
        value as u8,
    ))
}

fn radio_actions<'a>(
    seed: &str,
    station: &str,
    name: &'a str,
    view: Option<Arc<[String]>>,
    loaded: bool,
) -> Actions<'a> {
    Actions {
        play_uri: Some(station.to_string()),
        view,
        saved: None,
        saved_icons: (Icon::CirclePlus, Icon::CircleCheck),
        saved_tooltips: Default::default(),
        owned_playlist: None,
        reload: Some((Page::Radio(seed.to_string()), !loaded)),
        name,
        save_radio: Some(seed.to_string()),
    }
}

/// What the radio is based on, linking to the seed's page.
fn based_on(locale: Locale, seed: &str) -> std::borrow::Cow<'static, str> {
    match util::uri_kind(seed) {
        Some("playlist") => gettext(locale, "Based on this playlist"),
        Some("album") => gettext(locale, "Based on this album"),
        Some("artist") => gettext(locale, "Based on this artist"),
        _ => gettext(locale, "Based on this track"),
    }
}

/// "With A, B and C": the first few artists the mix plays.
fn featuring(locale: Locale, songs: &[Track]) -> Option<String> {
    let mut names: Vec<&str> = Vec::new();
    for artist in songs.iter().flat_map(|song| &song.artists) {
        if !artist.name.is_empty() && !names.contains(&artist.name.as_str()) {
            names.push(&artist.name);
        }
        if names.len() == 4 {
            break;
        }
    }
    match names.as_slice() {
        [] => None,
        // Translators: {first} is an artist name.
        [first] => Some(gettext(locale, "With {first}").replace("{first}", first)),
        [first, second] => Some(
            // Translators: {first} and {second} are artist names.
            gettext(locale, "With {first} and {second}")
                .replace("{first}", first)
                .replace("{second}", second),
        ),
        [first, second, third] => Some(
            // Translators: {first}, {second} and {third} are artist names.
            gettext(locale, "With {first}, {second} and {third}")
                .replace("{first}", first)
                .replace("{second}", second)
                .replace("{third}", third),
        ),
        [first, second, third, ..] => Some(
            // Translators: {first}, {second} and {third} are artist names; more follow.
            gettext(locale, "With {first}, {second}, {third} and more")
                .replace("{first}", first)
                .replace("{second}", second)
                .replace("{third}", third),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::featuring;
    use crate::api::models::{ArtistRef, Track};
    use crate::i18n::Locale;

    fn by(names: &[&str]) -> Track {
        Track {
            artists: names
                .iter()
                .map(|name| ArtistRef {
                    name: (*name).into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_radio_names_its_first_artists() {
        assert_eq!(featuring(Locale::English, &[]), None);
        assert_eq!(
            featuring(Locale::English, &[by(&["Björk"])]).as_deref(),
            Some("With Björk")
        );
        assert_eq!(
            featuring(Locale::English, &[by(&["Björk", "Arca"]), by(&["Björk"])]).as_deref(),
            Some("With Björk and Arca")
        );
        assert_eq!(
            featuring(
                Locale::English,
                &[by(&["A"]), by(&["B"]), by(&["C"]), by(&["D"]), by(&["E"])]
            )
            .as_deref(),
            Some("With A, B, C and more")
        );
    }

    #[test]
    fn mix_page_updates_cached_rows_when_tracks_arrive() {
        let root = crate::paths::unique_test_dir("mix-table-cache");
        let mut app = crate::app::App::new(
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
        let id = "daily-discovery";
        let page_key = crate::model::Page::Mix(id.to_string());
        app.mix_pages.insert(id.to_string(), Default::default());

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 600.0));
        let input = egui::RawInput {
            screen_rect: Some(rect),
            ..Default::default()
        };
        // Frame 1: tracks not loaded yet (generation 0, revision 0).
        let mut out = ctx.run_ui(input.clone(), |ui| {
            super::mix(&mut app, ui, id);
        });
        out.textures_delta.clear();
        assert_eq!(
            super::table_items_hit(&app, &page_key, 0, 0, app.user_names_revision)
                .map(|rows| rows.len()),
            Some(0)
        );

        // Tracks arrive on the same generation (0), bumping tracks.revision to 1.
        let track = Track {
            id: Some("101".into()),
            uri: "tidal:track:101".into(),
            name: "Daybreak".into(),
            duration_ms: 180_000,
            ..by(&["Nujabes"])
        };
        app.mix_pages
            .get_mut(id)
            .unwrap()
            .tracks
            .restore_cached(vec![track], 1, None);
        let revision = app.mix_pages[id].tracks.revision;
        assert_eq!(app.mix_pages[id].generation, 0);
        assert!(revision > 0);

        // Frame 2: cache must miss the stale revision-0 entry and populate the loaded track.
        let mut out = ctx.run_ui(input, |ui| {
            super::mix(&mut app, ui, id);
        });
        out.textures_delta.clear();
        let cached = super::table_items_hit(&app, &page_key, 0, revision, app.user_names_revision)
            .expect("updated mix cache entry");
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].0.uri(), "tidal:track:101");

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn light_mode_mix_title_color_meets_wcag_aa_contrast() {
        let light = crate::theme::Palette::light();
        let adjusted = super::mix_title_color_for(Some("#f4e87c"), &light)
            .expect("valid hex should yield an adjusted color");
        // Yellow #f4e87c on white #ffffff has poor contrast (~1.25:1); after
        // contrast adjustment it must be substantially darkened for Light mode.
        assert!(
            adjusted.r() < 150 && adjusted.g() < 150,
            "expected darkened Light-mode mix title color, got {adjusted:?}"
        );
    }
}
