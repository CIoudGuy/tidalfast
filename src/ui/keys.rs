//! Keyboard shortcuts.

use std::borrow::Cow;

use egui::{Key, Modifiers};

use crate::app::App;
use crate::i18n::{Locale, gettext, pgettext};
use crate::model::{Action, Dialog, Page};

pub(super) const fn platform_shortcut<'a>(ctrl: &'a str, cmd: &'a str) -> &'a str {
    if cfg!(target_os = "macos") { cmd } else { ctrl }
}

pub(super) const SIDEBAR_SHORTCUT: &str = platform_shortcut("Ctrl+B", "Cmd+B");
pub(super) const QUIT_SHORTCUT: &str = platform_shortcut("Ctrl+Q", "Cmd+Q");

const LAST_TEXT_EDIT_FOCUS_KEY: &str = "keys-last-text-edit-focus";

/// Records the focused `TextEdit` `Id` (if any) at the end of a UI pass.
///
/// egui's `Focus::begin_pass` clears focus on `Key::Escape` before `ui::show`
/// and `keys::handle` run, so `ctx.text_edit_focused()` is already `false` on
/// the Escape frame itself. Checking this recorded `Id` against
/// `Memory::had_focus_last_frame` lets `handle` recognize that Escape just
/// blurred a text field instead of targeting panels behind it.
pub(crate) fn note_text_edit_focus(ctx: &egui::Context) {
    let focused = ctx
        .memory(|memory| memory.focused())
        .filter(|&id| egui::TextEdit::load_state(ctx, id).is_some());
    ctx.data_mut(|data| data.insert_temp(egui::Id::new(LAST_TEXT_EDIT_FOCUS_KEY), focused));
}

/// Whether egui's `Focus::begin_pass` just blurred a `TextEdit` on this pass
/// (e.g. when the user pressed `Escape` while typing inside a text field).
pub(crate) fn escape_blurred_text_edit(ctx: &egui::Context) -> bool {
    !ctx.text_edit_focused()
        && ctx
            .data(|data| data.get_temp::<Option<egui::Id>>(egui::Id::new(LAST_TEXT_EDIT_FOCUS_KEY)))
            .flatten()
            .is_some_and(|id| {
                ctx.memory(|memory| memory.had_focus_last_frame(id) && !memory.has_focus(id))
                    && egui::TextEdit::load_state(ctx, id).is_some()
            })
}

pub fn handle(app: &mut App, ctx: &egui::Context, signed_in: bool) {
    // A focused song row still takes shortcuts; only an active text field
    // claims single keys and arrow-based edits.
    let editing_text = ctx.text_edit_focused();
    let escape_blurred_text_edit = escape_blurred_text_edit(ctx);
    if editing_text {
        note_text_edit_focus(ctx);
    }
    // The update dialog is a modal too, though it is no `Dialog`.
    let update_open = app.show_update && app.update.is_some();
    let modal_open = app.dialog.is_some()
        || update_open
        || app.has_pending_plugin_install()
        || app.plugins.pending_program().is_some()
        || app.plugins.pending_permission().is_some()
        || app.plugins.pending_message_box().is_some();
    let mut actions = Vec::new();
    ctx.input_mut(|input| {
        let mut key = |modifiers: Modifiers, key: Key, action: Action| {
            if input.consume_key(modifiers, key) {
                actions.push(action);
            }
        };
        if !signed_in {
            // While signed out, only window-level shortcuts apply.
            if !cfg!(target_os = "macos") {
                key(Modifiers::NONE, Key::F11, Action::ToggleWindowFullscreen);
            }
            key(Modifiers::COMMAND, Key::Q, Action::Quit);
            key(Modifiers::COMMAND, Key::W, Action::CloseWindow);
            return;
        }
        if modal_open {
            // While a modal dialog or Luna prompt is open, allow only
            // Quit / CloseWindow here (Escape is handled below).
            key(Modifiers::COMMAND, Key::Q, Action::Quit);
            key(Modifiers::COMMAND, Key::W, Action::CloseWindow);
            return;
        }
        // egui ignores an extra Shift when it matches, so a Shift shortcut
        // is looked for before the plain one it extends: Ctrl+B would
        // otherwise take Ctrl+Shift+B, and Ctrl+Q Ctrl+Shift+Q.
        key(
            Modifiers::COMMAND | Modifiers::SHIFT,
            Key::A,
            Action::OpenUri("artist".into()),
        );
        key(
            Modifiers::COMMAND | Modifiers::SHIFT,
            Key::B,
            Action::OpenUri("album".into()),
        );
        key(
            Modifiers::COMMAND | Modifiers::SHIFT,
            Key::M,
            Action::ToggleCompactMode,
        );
        if !cfg!(target_os = "macos") {
            key(Modifiers::NONE, Key::F11, Action::ToggleWindowFullscreen);
        }
        // Cmd+Shift+Q is Log Out, taken by the window server.
        if cfg!(target_os = "macos") {
            key(Modifiers::COMMAND, Key::U, Action::ToggleQueuePanel);
        } else {
            key(
                Modifiers::COMMAND | Modifiers::SHIFT,
                Key::Q,
                Action::ToggleQueuePanel,
            );
        }
        key(Modifiers::COMMAND, Key::S, Action::ToggleShuffle);
        key(Modifiers::COMMAND, Key::F, Action::FocusSearch);
        key(Modifiers::COMMAND, Key::B, Action::ToggleSidebar);
        key(Modifiers::COMMAND, Key::Comma, Action::Open(Page::Settings));
        key(Modifiers::COMMAND, Key::Q, Action::Quit);
        // The platform's close key. macOS only closes a window from its
        // menu, which winit does not install.
        key(Modifiers::COMMAND, Key::W, Action::CloseWindow);
        // winit installs its own macOS app menu, whose Hide item owns Cmd+H
        // before the window is offered the key.
        if cfg!(target_os = "macos") {
            key(
                Modifiers::COMMAND | Modifiers::SHIFT,
                Key::H,
                Action::Open(Page::Home),
            );
        } else {
            key(Modifiers::COMMAND, Key::H, Action::Open(Page::Home));
        }
        key(Modifiers::COMMAND, Key::L, Action::Open(Page::LikedSongs));
        key(
            Modifiers::COMMAND,
            Key::Slash,
            Action::ShowDialog(Dialog::Shortcuts),
        );
        // In a text field these keys move the caret: Ctrl or Alt by a word,
        // Cmd to the end of the line, Up and Down to the end of the text.
        // Taking them here skipped songs while a search was being typed.
        if !editing_text {
            // Space always controls the current song, even when a song row
            // or button has focus. Enter still activates the focused control.
            key(Modifiers::NONE, Key::Space, Action::TogglePlay);
            key(Modifiers::ALT, Key::ArrowLeft, Action::Back);
            key(Modifiers::ALT, Key::ArrowRight, Action::Forward);
            key(Modifiers::COMMAND, Key::OpenBracket, Action::Back);
            key(Modifiers::COMMAND, Key::CloseBracket, Action::Forward);
            key(Modifiers::COMMAND, Key::ArrowLeft, Action::Previous);
            key(Modifiers::COMMAND, Key::ArrowRight, Action::Next);
            key(Modifiers::COMMAND, Key::ArrowUp, Action::VolumeBy(5));
            key(Modifiers::COMMAND, Key::ArrowDown, Action::VolumeBy(-5));
        }
        if !editing_text {
            key(
                Modifiers::NONE,
                Key::Questionmark,
                Action::ShowDialog(Dialog::Shortcuts),
            );
            key(
                Modifiers::SHIFT,
                Key::Questionmark,
                Action::ShowDialog(Dialog::Shortcuts),
            );
            key(Modifiers::SHIFT, Key::ArrowLeft, Action::SeekBy(-10_000));
            key(Modifiers::SHIFT, Key::ArrowRight, Action::SeekBy(10_000));
            key(Modifiers::NONE, Key::M, Action::ToggleMute);
            key(Modifiers::NONE, Key::S, Action::ToggleShuffle);
            key(Modifiers::NONE, Key::R, Action::CycleRepeat);
            key(Modifiers::NONE, Key::Q, Action::ToggleQueuePanel);
            key(Modifiers::NONE, Key::L, Action::ToggleLyricsPanel);
            key(Modifiers::NONE, Key::Slash, Action::FocusSearch);
        }
    });
    if signed_in
        && !modal_open
        && !editing_text
        && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::B))
        && let Some(now) = app.now_playing()
    {
        actions.push(Action::ToggleSaved(now.uri));
    }
    // Resolve the "open current artist/album" placeholders.
    for action in actions {
        match action {
            Action::OpenUri(kind) if kind == "artist" => {
                if let Some(id) = app
                    .now_playing()
                    .and_then(|now| now.artists.first().and_then(|artist| artist.id.clone()))
                {
                    app.actions.push(Action::Open(Page::Artist(id)));
                }
            }
            Action::OpenUri(kind) if kind == "album" => {
                if let Some(now) = app.now_playing()
                    && let Some(id) = now.album_id
                {
                    app.actions.push(Action::Open(Page::Album(id)));
                }
            }
            other => app.actions.push(other),
        }
    }
    if !signed_in {
        return;
    }
    if !modal_open {
        // Map mouse back and forward buttons to navigation.
        let (back, forward) = ctx.input(|input| {
            (
                input.pointer.button_pressed(egui::PointerButton::Extra1),
                input.pointer.button_pressed(egui::PointerButton::Extra2),
            )
        });
        if back {
            app.actions.push(Action::Back);
        }
        if forward {
            app.actions.push(Action::Forward);
        }
    }
    if ctx.input(|input| input.key_pressed(Key::Escape)) {
        if egui::Popup::is_any_open(ctx) {
            return;
        }
        if update_open
            || app.has_pending_plugin_install()
            || app.plugins.pending_program().is_some()
            || app.plugins.pending_permission().is_some()
            || app.plugins.pending_message_box().is_some()
        {
            return;
        }
        if app.dialog.is_some() {
            app.actions.push(Action::CloseDialog);
        } else if app.search.dropdown {
            app.search.dropdown = false;
            app.search.highlight = None;
            ctx.data_mut(|data| {
                data.insert_temp::<Option<usize>>(
                    egui::Id::new("search-dropdown-last-highlight"),
                    None,
                );
            });
            ctx.memory_mut(|memory| memory.surrender_focus(egui::Id::new("global-search")));
            ctx.request_repaint();
        } else if editing_text
            || escape_blurred_text_edit
            || ctx
                .data(|data| data.get_temp::<bool>(egui::Id::new("collection-flyout").with("open")))
                .unwrap_or(false)
        {
            // Let the focused text field or sidebar collection flyout consume Escape.
        } else if ctx
            .data(|data| data.get_temp::<bool>(egui::Id::new("sound-output-open")))
            .unwrap_or(false)
        {
            ctx.data_mut(|data| data.insert_temp(egui::Id::new("sound-output-open"), false));
            ctx.request_repaint();
        } else if egui::DragAndDrop::has_any_payload(ctx) {
            egui::DragAndDrop::clear_payload(ctx);
            ctx.request_repaint();
        } else if app.picked_rows(app.page()).is_some() {
            app.clear_picked_rows();
            ctx.request_repaint();
        } else if app.theme_studio.is_open()
            || ctx.data(|d| {
                d.get_temp::<u64>(egui::Id::new(super::theme_studio::STUDIO_OPEN_PASS_KEY))
                    .is_some_and(|p| p + 1 >= ctx.cumulative_pass_nr())
            })
            || (matches!(app.page(), Page::Plugins) && super::plugins::drawer_open_last_pass(ctx))
        {
            // Let Theme Studio or the Plugin Settings slide-over drawer consume Escape.
        } else if app.lyrics_fullscreen.is_some() {
            app.actions.push(Action::SetLyricsFullscreen(false));
        } else if super::plugin_dom::fullscreen_emulated() {
            // Chromium leaves the fullscreen a page asked for on Escape: the
            // fullscreen emulated for a plugin in a window that keeps its
            // mode ends so too, and plugins see it end.
            super::plugin_dom::emulate_fullscreen(false);
            ctx.request_repaint();
        } else if app.show_lyrics_panel {
            app.actions.push(Action::ToggleLyricsPanel);
        } else if app.show_queue_panel {
            app.actions.push(Action::ToggleQueuePanel);
        } else if app.now_playing_view {
            app.actions.push(Action::CloseNowPlaying);
        } else if ctx.input(|input| input.viewport().fullscreen.unwrap_or(false)) {
            app.actions.push(Action::ToggleWindowFullscreen);
        }
    }
}

/// The rows of the keyboard shortcuts dialog: the keys, then what they do.
/// Key names stay as the keyboard prints them; words around them, and
/// every description, are translated.
pub fn shortcuts(locale: Locale) -> Vec<(Cow<'static, str>, Cow<'static, str>)> {
    let keys = |text: &'static str| Cow::Borrowed(text);
    let mut rows = vec![
        (
            pgettext(locale, "key", "Space"),
            gettext(locale, "Play or pause"),
        ),
        (
            keys(platform_shortcut("Ctrl+←  /  Ctrl+→", "Cmd+←  /  Cmd+→")),
            gettext(locale, "Previous or next"),
        ),
        (
            keys("Shift+←  /  Shift+→"),
            gettext(locale, "Seek 10 seconds"),
        ),
        (
            keys(platform_shortcut("Ctrl+↑  /  Ctrl+↓", "Cmd+↑  /  Cmd+↓")),
            gettext(locale, "Volume up or down"),
        ),
        (keys("M"), gettext(locale, "Mute or unmute")),
        (
            keys("B"),
            gettext(locale, "Add or remove the playing track from My Collection"),
        ),
        (
            keys(platform_shortcut("Ctrl+S  /  S", "Cmd+S  /  S")),
            gettext(locale, "Toggle shuffle"),
        ),
        (keys("R"), gettext(locale, "Cycle repeat")),
        (keys("Q"), gettext(locale, "Show the queue")),
        (keys("L"), gettext(locale, "Show the lyrics")),
        (keys("Esc"), gettext(locale, "Lyrics: leave full screen")),
        (
            keys("Shift+↑  /  Shift+↓"),
            gettext(locale, "Track list: extend or shrink the selection"),
        ),
        (keys("Delete"), gettext(locale, "Remove from this playlist")),
        (
            keys(platform_shortcut("Ctrl+A", "Cmd+A")),
            gettext(locale, "Track list: select all"),
        ),
        (
            keys(platform_shortcut("Ctrl+C", "Cmd+C")),
            gettext(locale, "Track list: copy the selected tracks' links"),
        ),
        (
            keys(platform_shortcut("Ctrl+X", "Cmd+X")),
            gettext(locale, "Playlist: cut the selected tracks"),
        ),
        (
            keys(platform_shortcut("Ctrl+V", "Cmd+V")),
            gettext(locale, "Playlist: add the pasted track links"),
        ),
        (
            if cfg!(target_os = "macos") {
                // Translators: Keep the key names. Only the word "or" is translated.
                gettext(locale, "Cmd+F  or  /")
            } else {
                // Translators: Keep the key names. Only the word "or" is translated.
                gettext(locale, "Ctrl+F  or  /")
            },
            gettext(locale, "Search"),
        ),
        (
            keys(SIDEBAR_SHORTCUT),
            gettext(locale, "Show or hide the sidebar"),
        ),
        (keys("Alt+←  /  Alt+→"), gettext(locale, "Back or forward")),
        (
            keys(platform_shortcut("Ctrl+[  /  Ctrl+]", "Cmd+[  /  Cmd+]")),
            gettext(locale, "Previous or next page"),
        ),
        (
            keys(platform_shortcut("Ctrl+H", "Cmd+Shift+H")),
            gettext(locale, "Home"),
        ),
        (
            keys(platform_shortcut("Ctrl+L", "Cmd+L")),
            gettext(locale, "Tracks"),
        ),
        (
            keys(platform_shortcut("Ctrl+Shift+A", "Cmd+Shift+A")),
            gettext(locale, "Go to the playing artist"),
        ),
        (
            keys(platform_shortcut("Ctrl+Shift+B", "Cmd+Shift+B")),
            gettext(locale, "Go to the playing album"),
        ),
        (
            keys(platform_shortcut("Ctrl+,", "Cmd+,")),
            gettext(locale, "Settings"),
        ),
        (
            if cfg!(target_os = "macos") {
                // Translators: Keep the key names. Only the word "or" is translated.
                gettext(locale, "Cmd+/ or ?")
            } else {
                // Translators: Keep the key names. Only the word "or" is translated.
                gettext(locale, "Ctrl+/ or ?")
            },
            gettext(locale, "Keyboard shortcuts"),
        ),
        (
            keys(platform_shortcut("Ctrl+Shift+M", "Cmd+Shift+M")),
            gettext(locale, "Compact mode"),
        ),
        (
            keys(platform_shortcut("Ctrl+W", "Cmd+W")),
            gettext(locale, "Close the window"),
        ),
        (keys(QUIT_SHORTCUT), gettext(locale, "Quit")),
    ];
    if !cfg!(target_os = "macos") {
        let insert_at = rows.len().saturating_sub(2);
        rows.insert(insert_at, (keys("F11"), gettext(locale, "Full screen")));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::AppOptions;
    use crate::paths::AppDirs;
    use crate::settings::Settings;

    /// A text field edits with the arrow keys: Ctrl or Alt moves a word,
    /// Cmd moves to the end of the line, and Ctrl or Cmd with Up or Down
    /// to either end of the text. While a field has focus those keys are
    /// the field's, and the shortcuts on them wait until it lets go.
    #[test]
    fn a_focused_text_field_keeps_the_arrow_keys_it_edits_with() {
        let root =
            std::env::temp_dir().join(format!("tidalfast-text-arrows-test-{}", std::process::id()));
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let mut app = App::new(
            &crate::backend::Waker::default(),
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        );
        crate::demo::populate(&mut app);

        // The modifiers as the platform reports its command key.
        let command = if cfg!(target_os = "macos") {
            Modifiers::MAC_CMD | Modifiers::COMMAND
        } else {
            Modifiers::CTRL | Modifiers::COMMAND
        };
        let ctx = egui::Context::default();
        let field = egui::Id::new("keys-test-field");
        let row = egui::Id::new("keys-test-row");
        let mut text = String::from("find this song");
        let end = text.chars().count();
        // Shortcuts first, then the page, as `ui::show` draws a frame.
        let frame = |app: &mut App, text: &mut String, events: Vec<egui::Event>| {
            app.actions.clear();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    handle(app, ui.ctx(), true);
                    ui.add(egui::TextEdit::singleline(text).id(field));
                    if ui
                        .interact(
                            egui::Rect::from_min_size(
                                egui::pos2(0.0, 100.0),
                                egui::vec2(200.0, 28.0),
                            ),
                            row,
                            egui::Sense::click(),
                        )
                        .clicked()
                    {
                        app.actions.push(Action::Open(Page::Home));
                    }
                },
            );
            output.textures_delta.clear();
            format!("{:?}", app.actions)
        };
        let press = |key: Key, modifiers: Modifiers| {
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }]
        };
        let caret_at = |index: usize| {
            let mut state = egui::TextEdit::load_state(&ctx, field).expect("the field's state");
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(
                    egui::text::CCursor::new(index),
                )));
            state.store(&ctx, field);
        };
        let caret = || {
            egui::TextEdit::load_state(&ctx, field)
                .and_then(|state| state.cursor.char_range())
                .map(|range| range.primary.index)
        };

        frame(&mut app, &mut text, vec![]);
        ctx.memory_mut(|memory| memory.request_focus(field));
        frame(&mut app, &mut text, vec![]);
        assert!(ctx.memory(|memory| memory.has_focus(field)));

        // Cmd+Left goes to the start of the line; Ctrl+Left back a word.
        let command_left = if cfg!(target_os = "macos") { 0 } else { 10 };
        for (keys, modifiers, lands, what) in [
            (
                Key::ArrowLeft,
                command,
                command_left,
                "the previous-song shortcut",
            ),
            (Key::ArrowLeft, Modifiers::ALT, 10, "the back shortcut"),
            (Key::ArrowUp, command, 0, "the volume shortcut"),
        ] {
            caret_at(end);
            assert_eq!(
                frame(&mut app, &mut text, press(keys, modifiers)),
                "[]",
                "{what} took {keys:?} from the focused field"
            );
            assert_eq!(
                caret(),
                Some(egui::text::CCursor::new(lands).index),
                "{keys:?} with {modifiers:?} moves the caret"
            );
        }
        assert_eq!(text, "find this song");

        // Space belongs to text editing while the field has focus.
        caret_at(end);
        let mut space = press(Key::Space, Modifiers::NONE);
        space.push(egui::Event::Text(" ".into()));
        assert_eq!(frame(&mut app, &mut text, space), "[]");
        assert_eq!(text, "find this song ");

        // With nothing being typed into, the shortcuts are the app's again.
        ctx.memory_mut(|memory| memory.surrender_focus(field));
        frame(&mut app, &mut text, vec![]);
        assert_eq!(
            frame(&mut app, &mut text, press(Key::ArrowRight, command)),
            format!("{:?}", [Action::Next])
        );
        assert_eq!(
            frame(&mut app, &mut text, press(Key::ArrowLeft, Modifiers::ALT)),
            format!("{:?}", [Action::Back])
        );
        // A focused non-text row still receives player/navigation shortcuts.
        ctx.memory_mut(|memory| memory.request_focus(row));
        frame(&mut app, &mut text, vec![]);
        assert!(ctx.memory(|memory| memory.has_focus(row)));
        assert!(!ctx.text_edit_focused());
        assert_eq!(
            frame(&mut app, &mut text, press(Key::Space, Modifiers::NONE)),
            format!("{:?}", [Action::TogglePlay]),
            "a focused row must not steal Space from play/pause"
        );
        assert_eq!(
            frame(&mut app, &mut text, press(Key::Enter, Modifiers::NONE)),
            format!("{:?}", [Action::Open(Page::Home)]),
            "Enter still activates the focused row"
        );
        assert_eq!(
            frame(&mut app, &mut text, press(Key::ArrowRight, command)),
            format!("{:?}", [Action::Next])
        );
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn shortcut_constants_name_the_platform_modifier() {
        let expected = if cfg!(target_os = "macos") {
            ["Cmd+B", "Cmd+Q"]
        } else {
            ["Ctrl+B", "Ctrl+Q"]
        };
        assert_eq!([SIDEBAR_SHORTCUT, QUIT_SHORTCUT], expected);
    }

    #[test]
    fn shortcut_dialog_never_names_the_other_command_modifier() {
        let other = if cfg!(target_os = "macos") {
            "Ctrl+"
        } else {
            "Cmd+"
        };
        for (keys, _) in shortcuts(Locale::English) {
            assert!(!keys.contains(other), "wrong modifier in {keys}");
        }
    }

    #[test]
    fn shortcut_dialog_names_platform_reserved_alternatives() {
        let label = |description: &str| {
            shortcuts(Locale::English)
                .into_iter()
                .find(|(_, candidate)| candidate == description)
                .map(|(keys, _)| keys)
                .unwrap()
        };
        if cfg!(target_os = "macos") {
            assert_eq!(label("Home"), "Cmd+Shift+H");
        } else {
            assert_eq!(label("Home"), "Ctrl+H");
        }
    }

    /// Chromium leaves an element's fullscreen on Escape (betterFullscreen
    /// asks for it): the fullscreen emulated in a test window that keeps
    /// its mode did not end.
    #[test]
    fn escape_leaves_the_fullscreen_emulated_for_a_plugin() {
        let root = std::env::temp_dir().join(format!(
            "tidalfast-escape-fullscreen-test-{}",
            std::process::id()
        ));
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let mut app = App::new(
            &crate::backend::Waker::default(),
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        );
        crate::demo::populate(&mut app);
        app.now_playing_view = true;
        crate::ui::plugin_dom::emulate_fullscreen(true);
        let ctx = egui::Context::default();
        let escape = || egui::RawInput {
            events: vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut output = ctx.run_ui(escape(), |_ui| handle(&mut app, &ctx, true));
        output.textures_delta.clear();
        assert!(!crate::ui::plugin_dom::fullscreen_emulated());
        // The key ends the fullscreen only: the view stays open.
        assert!(
            !app.actions
                .iter()
                .any(|a| matches!(a, Action::CloseNowPlaying)),
            "{:?}",
            app.actions
        );
        let mut output = ctx.run_ui(escape(), |_ui| handle(&mut app, &ctx, true));
        output.textures_delta.clear();
        assert!(
            app.actions
                .iter()
                .any(|a| matches!(a, Action::CloseNowPlaying))
        );
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn b_toggles_the_playing_song_in_liked_songs() {
        let root = std::env::temp_dir().join(format!(
            "tidalfast-like-shortcut-test-{}",
            std::process::id()
        ));
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let mut app = App::new(
            &crate::backend::Waker::default(),
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        );
        crate::demo::populate(&mut app);

        let ctx = egui::Context::default();
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: Key::B,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |_ui| handle(&mut app, &ctx, true));
        output.textures_delta.clear();

        assert!(matches!(
            app.actions.as_slice(),
            [Action::ToggleSaved(uri)] if uri == "tidal:track:trk0"
        ));
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    /// egui ignores an extra Shift when it matches a shortcut, so the
    /// plain Ctrl+Q would also take Ctrl+Shift+Q if it were looked for
    /// first.
    #[test]
    fn a_shift_shortcut_is_not_taken_by_the_plain_one_it_extends() {
        let root = std::env::temp_dir().join(format!(
            "tidalfast-shift-shortcut-test-{}",
            std::process::id()
        ));
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let mut app = App::new(
            &crate::backend::Waker::default(),
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        );
        crate::demo::populate(&mut app);
        let album = app.now_playing().and_then(|now| now.album_id);
        assert!(album.is_some(), "the demo song has an album to go to");

        // The modifiers as the platform reports its command key.
        let command = if cfg!(target_os = "macos") {
            Modifiers::MAC_CMD | Modifiers::COMMAND
        } else {
            Modifiers::CTRL | Modifiers::COMMAND
        };
        let ctx = egui::Context::default();
        let press = |app: &mut App, key: Key, modifiers: Modifiers| {
            app.actions.clear();
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| handle(app, ui.ctx(), true));
            output.textures_delta.clear();
            format!("{:?}", app.actions)
        };

        let shift = command | Modifiers::SHIFT;
        // macOS shows the queue on Cmd+U; Cmd+Shift+Q is Log Out.
        if !cfg!(target_os = "macos") {
            assert_eq!(
                press(&mut app, Key::Q, shift),
                format!("{:?}", [Action::ToggleQueuePanel]),
                "the queue shortcut shows the queue"
            );
        }
        assert_eq!(
            press(&mut app, Key::Q, command),
            format!("{:?}", [Action::Quit]),
            "the quit shortcut still quits"
        );
        assert_eq!(
            press(&mut app, Key::B, shift),
            format!("{:?}", [Action::Open(Page::Album(album.unwrap()))]),
            "the album shortcut goes to the album"
        );
        assert_eq!(
            press(&mut app, Key::B, command),
            format!("{:?}", [Action::ToggleSidebar]),
            "the sidebar shortcut still toggles the sidebar"
        );
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn command_s_toggles_shuffle_and_appears_in_shortcuts() {
        let root = std::env::temp_dir().join(format!(
            "tidalfast-shuffle-shortcut-test-{}",
            std::process::id()
        ));
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let mut app = App::new(
            &crate::backend::Waker::default(),
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        );
        crate::demo::populate(&mut app);

        let command = if cfg!(target_os = "macos") {
            Modifiers::MAC_CMD | Modifiers::COMMAND
        } else {
            Modifiers::CTRL | Modifiers::COMMAND
        };
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: Key::S,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: command,
            }],
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |_ui| handle(&mut app, &ctx, true));
        output.textures_delta.clear();
        assert!(
            matches!(app.actions.as_slice(), [Action::ToggleShuffle]),
            "Ctrl/Cmd+S must toggle shuffle, got {:?}",
            app.actions
        );

        let expected = platform_shortcut("Ctrl+S", "Cmd+S");
        let entry = shortcuts(Locale::English)
            .into_iter()
            .find(|(_, desc)| desc == "Toggle shuffle")
            .expect("Toggle shuffle entry in shortcuts");
        assert!(
            entry.0.contains(expected),
            "shortcuts dialog must list {expected}, got {:?}",
            entry.0
        );

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn escape_closes_queue_panel_before_now_playing() {
        let root = crate::paths::unique_test_dir("escape-queue-panel");
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let mut app = App::new(
            &crate::backend::Waker::default(),
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        );
        app.now_playing_view = true;
        app.show_queue_panel = true;
        let ctx = egui::Context::default();
        let escape = || egui::RawInput {
            events: vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        };

        let mut out = ctx.run_ui(escape(), |_ui| handle(&mut app, &ctx, true));
        out.textures_delta.clear();
        assert!(
            matches!(app.actions.as_slice(), [Action::ToggleQueuePanel]),
            "first Escape should close queue panel, got {:?}",
            app.actions
        );

        app.show_queue_panel = false;
        app.actions.clear();
        let mut out = ctx.run_ui(escape(), |_ui| handle(&mut app, &ctx, true));
        out.textures_delta.clear();
        assert!(
            matches!(app.actions.as_slice(), [Action::CloseNowPlaying]),
            "second Escape should close Now Playing, got {:?}",
            app.actions
        );

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    /// The update dialog closes itself on Escape; the same press closed the
    /// panel behind it, and single keys still acted behind it.
    #[test]
    fn the_update_dialog_keeps_keys_from_what_is_behind_it() {
        let root = crate::paths::unique_test_dir("keys-under-update");
        let mut app = App::new(
            &crate::backend::Waker::default(),
            AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        );
        app.update = Some(crate::updates::Release {
            version: "9.9.9".into(),
            url: "https://example.invalid/".into(),
        });
        app.show_update = true;
        app.show_queue_panel = true;
        let ctx = egui::Context::default();
        for key in [Key::Escape, Key::Q] {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |_ui| handle(&mut app, &ctx, true),
            );
            out.textures_delta.clear();
            assert!(app.actions.is_empty(), "{key:?}: {:?}", app.actions);
        }
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn focused_non_text_row_keeps_single_key_and_shift_arrow_shortcuts() {
        let root = crate::paths::unique_test_dir("keys-row-single-key");
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let mut app = App::new(
            &crate::backend::Waker::default(),
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        );
        crate::demo::populate(&mut app);
        let ctx = egui::Context::default();
        let row = egui::Id::new("keys-single-key-row");
        let mut run_key = |key: Key, modifiers: Modifiers| {
            app.actions.clear();
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers,
                    }],
                    ..Default::default()
                },
                |ui| {
                    handle(&mut app, ui.ctx(), true);
                    let _ = ui.interact(
                        egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(200.0, 28.0)),
                        row,
                        egui::Sense::click(),
                    );
                },
            );
            out.textures_delta.clear();
            format!("{:?}", app.actions)
        };
        let mut init_out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let _ = ui.interact(
                egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(200.0, 28.0)),
                row,
                egui::Sense::click(),
            );
        });
        init_out.textures_delta.clear();
        ctx.memory_mut(|m| m.request_focus(row));
        assert_eq!(
            run_key(Key::M, Modifiers::NONE),
            format!("{:?}", [Action::ToggleMute])
        );
        assert_eq!(
            run_key(Key::ArrowRight, Modifiers::SHIFT),
            format!("{:?}", [Action::SeekBy(10_000)])
        );
        assert_eq!(
            run_key(Key::B, Modifiers::NONE),
            format!("{:?}", [Action::ToggleSaved("tidal:track:trk0".into())])
        );
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn escape_precedence_dismisses_overlays_selection_panels_then_fullscreen() {
        let root = crate::paths::unique_test_dir("keys-escape-precedence");
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let mut app = App::new(
            &crate::backend::Waker::default(),
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        );
        let ctx = egui::Context::default();
        app.search.dropdown = true;
        ctx.memory_mut(|m| m.request_focus(egui::Id::new("global-search")));
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("sound-output-open"), true));
        let page = app.page().clone();
        app.pick_row(&page, "v", 0, crate::model::RowPick::Only, 3);
        app.show_lyrics_panel = true;
        app.show_queue_panel = true;
        app.now_playing_view = true;

        let escape = |fullscreen: bool| {
            let mut input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
                ..Default::default()
            };
            input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .fullscreen = Some(fullscreen);
            input
        };

        // 1. Search dropdown closes and surrenders focus.
        let mut out = ctx.run_ui(escape(true), |_| handle(&mut app, &ctx, true));
        out.textures_delta.clear();
        assert!(!app.search.dropdown);
        assert!(!ctx.memory(|m| m.has_focus(egui::Id::new("global-search"))));
        assert!(app.actions.is_empty());

        // 2. Sound output popover closes.
        let mut out = ctx.run_ui(escape(true), |_| handle(&mut app, &ctx, true));
        out.textures_delta.clear();
        assert!(!ctx.data(|d| {
            d.get_temp::<bool>(egui::Id::new("sound-output-open"))
                .unwrap_or(false)
        }));
        assert!(app.actions.is_empty());

        // 3. Active drag clears (egui's DragAndDrop plugin also aborts on Escape).
        egui::DragAndDrop::set_payload(&ctx, 1u8);
        let mut out = ctx.run_ui(escape(true), |_| handle(&mut app, &ctx, true));
        out.textures_delta.clear();
        assert!(!egui::DragAndDrop::has_any_payload(&ctx));
        assert!(app.actions.is_empty());

        // 4. Picked rows clear.
        let mut out = ctx.run_ui(escape(true), |_| handle(&mut app, &ctx, true));
        out.textures_delta.clear();
        assert!(app.picked_rows(app.page()).is_none());
        assert!(app.actions.is_empty());

        // 5. Lyrics panel closes.
        let mut out = ctx.run_ui(escape(true), |_| handle(&mut app, &ctx, true));
        out.textures_delta.clear();
        assert!(matches!(
            app.actions.as_slice(),
            [Action::ToggleLyricsPanel]
        ));
        app.show_lyrics_panel = false;
        app.actions.clear();

        // 6. Queue panel closes.
        let mut out = ctx.run_ui(escape(true), |_| handle(&mut app, &ctx, true));
        out.textures_delta.clear();
        assert!(matches!(app.actions.as_slice(), [Action::ToggleQueuePanel]));
        app.show_queue_panel = false;
        app.actions.clear();

        // 7. Now Playing closes.
        let mut out = ctx.run_ui(escape(true), |_| handle(&mut app, &ctx, true));
        out.textures_delta.clear();
        assert!(matches!(app.actions.as_slice(), [Action::CloseNowPlaying]));
        app.now_playing_view = false;
        app.actions.clear();

        // 8. Window fullscreen exits.
        let mut out = ctx.run_ui(escape(true), |_| handle(&mut app, &ctx, true));
        out.textures_delta.clear();
        assert!(matches!(
            app.actions.as_slice(),
            [Action::ToggleWindowFullscreen]
        ));

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn compact_mode_and_f11_shortcuts_bind_and_document() {
        let root = crate::paths::unique_test_dir("keys-compact-f11");
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let mut app = App::new(
            &crate::backend::Waker::default(),
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        );
        let ctx = egui::Context::default();
        let command = if cfg!(target_os = "macos") {
            Modifiers::MAC_CMD | Modifiers::COMMAND
        } else {
            Modifiers::CTRL | Modifiers::COMMAND
        };
        let mut out = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: Key::M,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: command | Modifiers::SHIFT,
                }],
                ..Default::default()
            },
            |_| handle(&mut app, &ctx, true),
        );
        out.textures_delta.clear();
        assert!(matches!(
            app.actions.as_slice(),
            [Action::ToggleCompactMode]
        ));

        let list = shortcuts(Locale::English);
        assert!(list.iter().any(
            |(k, d)| k == platform_shortcut("Ctrl+Shift+M", "Cmd+Shift+M") && d == "Compact mode"
        ));
        if !cfg!(target_os = "macos") {
            app.actions.clear();
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key: Key::F11,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |_| handle(&mut app, &ctx, true),
            );
            out.textures_delta.clear();
            assert!(matches!(
                app.actions.as_slice(),
                [Action::ToggleWindowFullscreen]
            ));
            assert!(list.iter().any(|(k, d)| k == "F11" && d == "Full screen"));
        }

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn signed_out_allows_only_window_shortcuts() {
        let root = crate::paths::unique_test_dir("keys-signed-out");
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let mut app = App::new(
            &crate::backend::Waker::default(),
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        );
        app.now_playing_view = true;
        app.show_queue_panel = true;
        let ctx = egui::Context::default();
        let command = if cfg!(target_os = "macos") {
            Modifiers::MAC_CMD | Modifiers::COMMAND
        } else {
            Modifiers::CTRL | Modifiers::COMMAND
        };
        let mut send = |events: Vec<egui::Event>| {
            app.actions.clear();
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |_| handle(&mut app, &ctx, false),
            );
            out.textures_delta.clear();
            format!("{:?}", app.actions)
        };
        let key_event = |key: Key, modifiers: Modifiers| {
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }]
        };

        for (key, modifiers) in [
            (Key::Space, Modifiers::NONE),
            (Key::S, command),
            (Key::F, command),
            (Key::M, command | Modifiers::SHIFT),
            (Key::Questionmark, Modifiers::NONE),
            (Key::Slash, command),
            (Key::ArrowLeft, Modifiers::ALT),
            (Key::B, Modifiers::NONE),
            (Key::Escape, Modifiers::NONE),
        ] {
            assert_eq!(
                send(key_event(key, modifiers)),
                "[]",
                "signed-out shortcut {key:?} ({modifiers:?}) must be ignored"
            );
        }
        assert_eq!(
            send(vec![egui::Event::PointerButton {
                pos: egui::Pos2::ZERO,
                button: egui::PointerButton::Extra1,
                pressed: true,
                modifiers: Modifiers::NONE,
            }]),
            "[]",
            "signed-out mouse Back must be ignored"
        );
        assert_eq!(
            send(key_event(Key::Q, command)),
            format!("{:?}", [Action::Quit])
        );
        assert_eq!(
            send(key_event(Key::W, command)),
            format!("{:?}", [Action::CloseWindow])
        );
        if !cfg!(target_os = "macos") {
            assert_eq!(
                send(key_event(Key::F11, Modifiers::NONE)),
                format!("{:?}", [Action::ToggleWindowFullscreen])
            );
        }

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn modal_dialog_blocks_background_shortcuts_and_mouse_nav_but_keeps_quit_close_escape() {
        let root = crate::paths::unique_test_dir("keys-modal-block");
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let mut app = App::new(
            &crate::backend::Waker::default(),
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        );
        crate::demo::populate(&mut app);
        app.dialog = Some(Dialog::Shortcuts);

        let ctx = egui::Context::default();
        let command = if cfg!(target_os = "macos") {
            Modifiers::MAC_CMD | Modifiers::COMMAND
        } else {
            Modifiers::CTRL | Modifiers::COMMAND
        };
        let mut send = |events: Vec<egui::Event>| {
            app.actions.clear();
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |_| handle(&mut app, &ctx, true),
            );
            out.textures_delta.clear();
            format!("{:?}", app.actions)
        };
        let key_event = |key: Key, modifiers: Modifiers| {
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }]
        };

        for (key, modifiers) in [
            (Key::Space, Modifiers::NONE),
            (Key::Questionmark, Modifiers::NONE),
            (Key::Questionmark, Modifiers::SHIFT),
            (Key::Slash, command),
            (Key::M, command | Modifiers::SHIFT),
            (Key::H, command),
            (Key::ArrowLeft, Modifiers::ALT),
            (Key::B, Modifiers::NONE),
            (Key::F11, Modifiers::NONE),
        ] {
            assert_eq!(
                send(key_event(key, modifiers)),
                "[]",
                "modal dialog must block {key:?} ({modifiers:?})"
            );
        }
        for button in [egui::PointerButton::Extra1, egui::PointerButton::Extra2] {
            assert_eq!(
                send(vec![egui::Event::PointerButton {
                    pos: egui::Pos2::ZERO,
                    button,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                }]),
                "[]",
                "modal dialog must block mouse {button:?}"
            );
        }
        assert_eq!(
            send(key_event(Key::Q, command)),
            format!("{:?}", [Action::Quit])
        );
        assert_eq!(
            send(key_event(Key::W, command)),
            format!("{:?}", [Action::CloseWindow])
        );
        assert_eq!(
            send(key_event(Key::Escape, Modifiers::NONE)),
            format!("{:?}", [Action::CloseDialog])
        );

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn escape_returns_early_while_editing_text_or_collection_flyout_open() {
        let root = crate::paths::unique_test_dir("keys-escape-text-flyout");
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let mut app = App::new(
            &crate::backend::Waker::default(),
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        );
        app.show_queue_panel = true;
        app.now_playing_view = true;

        let ctx = egui::Context::default();
        let field = egui::Id::new("escape-edit-field");
        let mut text = String::from("filter");
        let escape = || egui::RawInput {
            events: vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        };

        // Focus a TextEdit so `ctx.text_edit_focused()` is true on the next frame.
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.add(egui::TextEdit::singleline(&mut text).id(field));
            note_text_edit_focus(ui.ctx());
        });
        out.textures_delta.clear();
        ctx.memory_mut(|m| m.request_focus(field));
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            handle(&mut app, ui.ctx(), true);
            ui.add(egui::TextEdit::singleline(&mut text).id(field));
            note_text_edit_focus(ui.ctx());
        });
        out.textures_delta.clear();
        assert!(ctx.text_edit_focused());

        // First Escape blurs the TextEdit and must not dismiss panels behind it.
        let mut out = ctx.run_ui(escape(), |ui| {
            handle(&mut app, ui.ctx(), true);
            ui.add(egui::TextEdit::singleline(&mut text).id(field));
            note_text_edit_focus(ui.ctx());
        });
        out.textures_delta.clear();
        assert!(!ctx.text_edit_focused());
        assert!(
            app.actions.is_empty(),
            "Escape while editing text must not close panels: {:?}",
            app.actions
        );

        // Second Escape (now that the field is blurred) closes the queue panel.
        let mut out = ctx.run_ui(escape(), |ui| {
            handle(&mut app, ui.ctx(), true);
            ui.add(egui::TextEdit::singleline(&mut text).id(field));
            note_text_edit_focus(ui.ctx());
        });
        out.textures_delta.clear();
        assert!(matches!(app.actions.as_slice(), [Action::ToggleQueuePanel]));
        app.actions.clear();

        // With the sidebar collection flyout open, Escape must not close panels.
        let flyout_open = egui::Id::new("collection-flyout").with("open");
        ctx.data_mut(|d| d.insert_temp(flyout_open, true));
        let mut out = ctx.run_ui(escape(), |_| handle(&mut app, &ctx, true));
        out.textures_delta.clear();
        assert!(
            app.actions.is_empty(),
            "Escape while collection flyout is open must not close panels: {:?}",
            app.actions
        );

        // Once the flyout closes, Escape resumes dismissing the queue panel.
        ctx.data_mut(|d| d.insert_temp(flyout_open, false));
        let mut out = ctx.run_ui(escape(), |_| handle(&mut app, &ctx, true));
        out.textures_delta.clear();
        assert!(matches!(app.actions.as_slice(), [Action::ToggleQueuePanel]));

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn plugin_install_confirm_modal_blocks_shortcuts_and_escape_behind_modal() {
        let root = crate::paths::unique_test_dir("keys-plugin-install-confirm");
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let mut app = App::new(
            &crate::backend::Waker::default(),
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        );
        app.settings.plugins.luna_enabled = true;
        app.show_queue_panel = true;
        app.now_playing_view = true;
        app.deliver_plugin_link(
            "tidaluna://settings/store?installFromURL=https%3A%2F%2Fexample.com%2Fplugin".into(),
        );
        assert!(app.has_pending_plugin_install());
        app.actions.clear();

        let ctx = egui::Context::default();
        let command = if cfg!(target_os = "macos") {
            Modifiers::MAC_CMD | Modifiers::COMMAND
        } else {
            Modifiers::CTRL | Modifiers::COMMAND
        };
        let mut send = |events: Vec<egui::Event>| {
            app.actions.clear();
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |_| handle(&mut app, &ctx, true),
            );
            out.textures_delta.clear();
            format!("{:?}", app.actions)
        };
        let key_event = |key: Key, modifiers: Modifiers| {
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }]
        };

        for (key, modifiers) in [
            (Key::Space, Modifiers::NONE),
            (Key::Q, Modifiers::NONE),
            (Key::L, Modifiers::NONE),
            (Key::S, Modifiers::NONE),
            (Key::Questionmark, Modifiers::SHIFT),
            (Key::Escape, Modifiers::NONE),
        ] {
            assert_eq!(
                send(key_event(key, modifiers)),
                "[]",
                "plugin install confirmation modal must block {key:?} ({modifiers:?})"
            );
        }
        assert_eq!(
            send(vec![egui::Event::PointerButton {
                pos: egui::Pos2::ZERO,
                button: egui::PointerButton::Extra1,
                pressed: true,
                modifiers: Modifiers::NONE,
            }]),
            "[]",
            "plugin install confirmation modal must block mouse Back"
        );
        assert_eq!(
            send(key_event(Key::Q, command)),
            format!("{:?}", [Action::Quit])
        );
        assert_eq!(
            send(key_event(Key::W, command)),
            format!("{:?}", [Action::CloseWindow])
        );

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }
}
