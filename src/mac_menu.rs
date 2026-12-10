//! Native macOS application menu bar (File, Edit, View, Playback, Window, Help)
//! and the Dock menu's playback items.

use std::borrow::Cow;
use std::sync::Mutex;

use crate::i18n::{Locale, gettext};

static LOCALE: Mutex<Locale> = Mutex::new(Locale::English);

fn active_locale() -> Locale {
    *LOCALE.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuCommand {
    PlayPause,
    Next,
    Previous,
    SeekForward,
    SeekBackward,
    ToggleShuffle,
    CycleRepeat,
    VolumeUp,
    VolumeDown,
    ToggleMute,
    Home,
    Search,
    LikedSongs,
    Sidebar,
    Queue,
    Settings,
    CheckForUpdates,
    Shortcuts,
    Back,
    Forward,
    OpenRepo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

/// The Dock menu's first item, which names what a click will do.
pub fn dock_play_pause_label(playing: bool) -> &'static str {
    if playing { "Pause" } else { "Play" }
}

/// Localized Dock menu Play/Pause label routed through `crate::i18n::gettext`.
pub fn dock_play_pause_label_for(playing: bool, locale: Locale) -> Cow<'static, str> {
    gettext(locale, dock_play_pause_label(playing))
}

/// Key equivalent for a menu bar command when safe to register globally on
/// `NSMenuItem`. Arrow chords (`Cmd+Arrow` and `Shift+Arrow`) return `None`
/// because AppKit dispatches menu key equivalents ahead of focused text
/// fields, which would steal cursor movement and selection; `ui/keys.rs`
/// handles them when no text field is focused.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn menu_key_equivalent(command: MenuCommand) -> Option<&'static str> {
    match command {
        MenuCommand::Settings => Some(","),
        MenuCommand::Cut => Some("x"),
        MenuCommand::Copy => Some("c"),
        MenuCommand::Paste => Some("v"),
        MenuCommand::SelectAll => Some("a"),
        MenuCommand::Back => Some("["),
        MenuCommand::Forward => Some("]"),
        MenuCommand::Home => Some("H"),
        MenuCommand::Search => Some("f"),
        MenuCommand::LikedSongs => Some("l"),
        MenuCommand::Sidebar => Some("b"),
        MenuCommand::Queue => Some("u"),
        MenuCommand::Shortcuts => Some("/"),
        MenuCommand::PlayPause
        | MenuCommand::Next
        | MenuCommand::Previous
        | MenuCommand::SeekForward
        | MenuCommand::SeekBackward
        | MenuCommand::ToggleShuffle
        | MenuCommand::CycleRepeat
        | MenuCommand::VolumeUp
        | MenuCommand::VolumeDown
        | MenuCommand::ToggleMute
        | MenuCommand::CheckForUpdates
        | MenuCommand::OpenRepo => None,
    }
}

#[cfg(not(target_os = "macos"))]
pub fn init() {}

#[cfg(not(target_os = "macos"))]
pub fn set_waker(_wake: impl Fn() + Send + Sync + 'static) {}

#[cfg(not(target_os = "macos"))]
pub fn drain_commands() -> Vec<MenuCommand> {
    Vec::new()
}

#[cfg(not(target_os = "macos"))]
pub fn drain_dock_commands() -> Vec<MenuCommand> {
    Vec::new()
}

#[cfg(not(target_os = "macos"))]
pub fn set_playing(_playing: bool) {}

#[cfg(not(target_os = "macos"))]
pub fn set_locale(locale: Locale) {
    *LOCALE.lock().unwrap_or_else(|e| e.into_inner()) = locale;
}

#[cfg(target_os = "macos")]
pub use mac_impl::*;

#[cfg(target_os = "macos")]
mod mac_impl {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, MethodImplementation, Sel};
    use objc2::{MainThreadOnly, define_class, sel};
    use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSMenu, NSMenuItem};
    use objc2_foundation::{MainThreadMarker, NSObject, NSString, ns_string};
    use std::cell::{OnceCell, RefCell};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    use crate::i18n::{Locale, gettext};

    use super::{
        LOCALE, MenuCommand, active_locale, dock_play_pause_label_for, menu_key_equivalent,
    };

    static COMMANDS: Mutex<Vec<MenuCommand>> = Mutex::new(Vec::new());
    static WAKER: Mutex<Option<Box<dyn Fn() + Send + Sync>>> = Mutex::new(None);
    /// Dock menu picks. They have their own queue because the Dock answers
    /// while the app lives in the tray without a window, when only the
    /// application's background frame is running to read them.
    static DOCK_COMMANDS: Mutex<Vec<MenuCommand>> = Mutex::new(Vec::new());
    /// Whether music is playing, so the Dock menu offers Play or Pause.
    static PLAYING: AtomicBool = AtomicBool::new(false);

    thread_local! {
        /// The object the menu items call. Only the main thread touches it.
        static HANDLER: OnceCell<Retained<TidalfastMenuHandler>> = const { OnceCell::new() };
        /// Retained menu items paired with their gettext source keys so
        /// `set_locale` refreshes native macOS menu labels live.
        static LOCALIZED_ITEMS: RefCell<Vec<(Retained<NSMenuItem>, &'static str)>> =
            const { RefCell::new(Vec::new()) };
        /// Retained submenus paired with their gettext source keys.
        static LOCALIZED_MENUS: RefCell<Vec<(Retained<NSMenu>, &'static str)>> =
            const { RefCell::new(Vec::new()) };
    }

    pub fn set_locale(locale: Locale) {
        *LOCALE.lock().unwrap_or_else(|e| e.into_inner()) = locale;
        if MainThreadMarker::new().is_none() {
            return;
        }
        LOCALIZED_ITEMS.with(|items| {
            for (item, key) in items.borrow().iter() {
                let text = gettext(locale, key);
                item.setTitle(&NSString::from_str(&text));
            }
        });
        LOCALIZED_MENUS.with(|menus| {
            for (menu, key) in menus.borrow().iter() {
                let text = gettext(locale, key);
                menu.setTitle(&NSString::from_str(&text));
            }
        });
    }

    pub fn set_waker(wake: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut w) = WAKER.lock() {
            *w = Some(Box::new(wake));
        }
    }

    fn push_command(cmd: MenuCommand) {
        if let Ok(mut list) = COMMANDS.lock() {
            list.push(cmd);
        }
        if let Ok(w) = WAKER.lock()
            && let Some(wake) = w.as_ref()
        {
            wake();
        }
    }

    pub fn drain_commands() -> Vec<MenuCommand> {
        if let Ok(mut list) = COMMANDS.lock() {
            std::mem::take(&mut *list)
        } else {
            Vec::new()
        }
    }

    pub(crate) fn push_dock_command(cmd: MenuCommand) {
        if let Ok(mut list) = DOCK_COMMANDS.lock() {
            list.push(cmd);
        }
        if let Ok(w) = WAKER.lock()
            && let Some(wake) = w.as_ref()
        {
            wake();
        }
    }

    /// The Dock menu's picks since the last call: Play/Pause, Next and
    /// Previous only.
    pub fn drain_dock_commands() -> Vec<MenuCommand> {
        if let Ok(mut list) = DOCK_COMMANDS.lock() {
            std::mem::take(&mut *list)
        } else {
            Vec::new()
        }
    }

    /// Keeps the Dock menu's Play/Pause label matching reality. AppKit asks
    /// for the menu each time it opens, so the next one reads this.
    pub fn set_playing(playing: bool) {
        PLAYING.store(playing, Ordering::Relaxed);
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "TidalfastMenuHandler"]
        pub struct TidalfastMenuHandler;

        impl TidalfastMenuHandler {
            #[unsafe(method(openSettings:))]
            fn open_settings(&self, _sender: &NSObject) {
                push_command(MenuCommand::Settings);
            }

            #[unsafe(method(checkForUpdates:))]
            fn check_for_updates(&self, _sender: &NSObject) {
                push_command(MenuCommand::CheckForUpdates);
            }

            #[unsafe(method(playPause:))]
            fn play_pause(&self, _sender: &NSObject) {
                push_command(MenuCommand::PlayPause);
            }

            #[unsafe(method(nextTrack:))]
            fn next_track(&self, _sender: &NSObject) {
                push_command(MenuCommand::Next);
            }

            #[unsafe(method(previousTrack:))]
            fn previous_track(&self, _sender: &NSObject) {
                push_command(MenuCommand::Previous);
            }

            #[unsafe(method(seekForward:))]
            fn seek_forward(&self, _sender: &NSObject) {
                push_command(MenuCommand::SeekForward);
            }

            #[unsafe(method(seekBackward:))]
            fn seek_backward(&self, _sender: &NSObject) {
                push_command(MenuCommand::SeekBackward);
            }

            #[unsafe(method(toggleShuffle:))]
            fn toggle_shuffle(&self, _sender: &NSObject) {
                push_command(MenuCommand::ToggleShuffle);
            }

            #[unsafe(method(cycleRepeat:))]
            fn cycle_repeat(&self, _sender: &NSObject) {
                push_command(MenuCommand::CycleRepeat);
            }

            #[unsafe(method(volumeUp:))]
            fn volume_up(&self, _sender: &NSObject) {
                push_command(MenuCommand::VolumeUp);
            }

            #[unsafe(method(volumeDown:))]
            fn volume_down(&self, _sender: &NSObject) {
                push_command(MenuCommand::VolumeDown);
            }

            #[unsafe(method(toggleMute:))]
            fn toggle_mute(&self, _sender: &NSObject) {
                push_command(MenuCommand::ToggleMute);
            }

            #[unsafe(method(openHome:))]
            fn open_home(&self, _sender: &NSObject) {
                push_command(MenuCommand::Home);
            }

            #[unsafe(method(focusSearch:))]
            fn focus_search(&self, _sender: &NSObject) {
                push_command(MenuCommand::Search);
            }

            #[unsafe(method(openLikedSongs:))]
            fn open_liked_songs(&self, _sender: &NSObject) {
                push_command(MenuCommand::LikedSongs);
            }

            #[unsafe(method(toggleSidebar:))]
            fn toggle_sidebar(&self, _sender: &NSObject) {
                push_command(MenuCommand::Sidebar);
            }

            #[unsafe(method(toggleQueue:))]
            fn toggle_queue(&self, _sender: &NSObject) {
                push_command(MenuCommand::Queue);
            }

            #[unsafe(method(goBack:))]
            fn go_back(&self, _sender: &NSObject) {
                push_command(MenuCommand::Back);
            }

            #[unsafe(method(goForward:))]
            fn go_forward(&self, _sender: &NSObject) {
                push_command(MenuCommand::Forward);
            }

            #[unsafe(method(showShortcuts:))]
            fn show_shortcuts(&self, _sender: &NSObject) {
                push_command(MenuCommand::Shortcuts);
            }

            #[unsafe(method(openRepo:))]
            fn open_repo(&self, _sender: &NSObject) {
                push_command(MenuCommand::OpenRepo);
            }

            // The Edit items answer to this handler rather than to the
            // responder chain: winit's view implements none of the standard
            // editing selectors, so a menu item aimed there does nothing,
            // while its key equivalent still takes the chord away from the
            // window. Routed through egui, the same item and chord work.
            #[unsafe(method(editCut:))]
            fn edit_cut(&self, _sender: &NSObject) {
                push_command(MenuCommand::Cut);
            }

            #[unsafe(method(editCopy:))]
            fn edit_copy(&self, _sender: &NSObject) {
                push_command(MenuCommand::Copy);
            }

            #[unsafe(method(editPaste:))]
            fn edit_paste(&self, _sender: &NSObject) {
                push_command(MenuCommand::Paste);
            }

            #[unsafe(method(editSelectAll:))]
            fn edit_select_all(&self, _sender: &NSObject) {
                push_command(MenuCommand::SelectAll);
            }

            #[unsafe(method(dockPlayPause:))]
            fn dock_play_pause(&self, _sender: &NSObject) {
                push_dock_command(MenuCommand::PlayPause);
            }

            #[unsafe(method(dockNextTrack:))]
            fn dock_next_track(&self, _sender: &NSObject) {
                push_dock_command(MenuCommand::Next);
            }

            #[unsafe(method(dockPreviousTrack:))]
            fn dock_previous_track(&self, _sender: &NSObject) {
                push_dock_command(MenuCommand::Previous);
            }
        }
    );

    /// Builds the Dock menu afresh, so Play/Pause names the current state.
    /// AppKit appends its own items (Options, Show All Windows, Hide, Quit)
    /// below a separator.
    fn dock_menu(mtm: MainThreadMarker) -> Option<Retained<NSMenu>> {
        let handler = HANDLER.with(|slot| slot.get().cloned())?;
        let target: &NSObject = &handler;
        let menu = NSMenu::initWithTitle(mtm.alloc(), ns_string!(""));
        menu.setAutoenablesItems(false);
        let playing = PLAYING.load(Ordering::Relaxed);
        let locale = active_locale();
        menu.addItem(&create_item(
            mtm,
            &NSString::from_str(&dock_play_pause_label_for(playing, locale)),
            Some(sel!(dockPlayPause:)),
            ns_string!(""),
            None,
            Some(target),
        ));
        menu.addItem(&create_item(
            mtm,
            &NSString::from_str(&gettext(locale, "Next")),
            Some(sel!(dockNextTrack:)),
            ns_string!(""),
            None,
            Some(target),
        ));
        menu.addItem(&create_item(
            mtm,
            &NSString::from_str(&gettext(locale, "Previous")),
            Some(sel!(dockPreviousTrack:)),
            ns_string!(""),
            None,
            Some(target),
        ));
        Some(menu)
    }

    extern "C-unwind" fn application_dock_menu(
        _delegate: *mut AnyObject,
        _selector: Sel,
        _application: *mut NSApplication,
    ) -> *mut NSMenu {
        let Some(mtm) = MainThreadMarker::new() else {
            return std::ptr::null_mut();
        };
        match dock_menu(mtm) {
            Some(menu) => Retained::autorelease_return(menu),
            None => std::ptr::null_mut(),
        }
    }

    /// Answers `applicationDockMenu:` on winit's application delegate, which
    /// is where AppKit asks for a Dock menu each time it opens.
    fn install_dock_menu(app: &NSApplication) {
        let Some(delegate) = app.delegate() else {
            log::warn!("the macOS application delegate is unavailable");
            return;
        };
        let delegate: &AnyObject = AsRef::<AnyObject>::as_ref(&*delegate);
        let class = delegate.class();
        let selector = sel!(applicationDockMenu:);
        if class.responds_to(selector) {
            return;
        }
        let implementation: extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut NSApplication,
        ) -> *mut NSMenu = application_dock_menu;
        // Safety: the class is winit's delegate, which lives for the whole
        // process, and the encoding matches the function: an object returned
        // from self, _cmd and one object argument.
        let installed = unsafe {
            objc2::ffi::class_addMethod(
                class as *const AnyClass as *mut AnyClass,
                selector,
                implementation.__imp(),
                c"@@:@".as_ptr(),
            )
        };
        if !installed.as_bool() {
            log::warn!("the macOS Dock menu could not be installed");
        }
    }

    fn create_item(
        mtm: MainThreadMarker,
        title: &NSString,
        action: Option<Sel>,
        key: &NSString,
        masks: Option<NSEventModifierFlags>,
        target: Option<&NSObject>,
    ) -> Retained<NSMenuItem> {
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(mtm.alloc(), title, action, key)
        };
        if let Some(masks) = masks {
            item.setKeyEquivalentModifierMask(masks);
        }
        if let Some(target) = target {
            unsafe { item.setTarget(Some(target)) };
        }
        item
    }

    fn create_localized_item(
        mtm: MainThreadMarker,
        key: &'static str,
        action: Option<Sel>,
        key_eq: &NSString,
        masks: Option<NSEventModifierFlags>,
        target: Option<&NSObject>,
    ) -> Retained<NSMenuItem> {
        let title = gettext(active_locale(), key);
        let item = create_item(
            mtm,
            &NSString::from_str(&title),
            action,
            key_eq,
            masks,
            target,
        );
        LOCALIZED_ITEMS.with(|items| items.borrow_mut().push((item.clone(), key)));
        item
    }

    fn create_menu(
        mtm: MainThreadMarker,
        key: &'static str,
    ) -> (Retained<NSMenuItem>, Retained<NSMenu>) {
        let title = gettext(active_locale(), key);
        let title_ns = NSString::from_str(&title);
        let container_item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                mtm.alloc(),
                &title_ns,
                None,
                ns_string!(""),
            )
        };
        let menu = NSMenu::initWithTitle(mtm.alloc(), &title_ns);
        menu.setAutoenablesItems(false);
        container_item.setSubmenu(Some(&menu));
        LOCALIZED_ITEMS.with(|items| items.borrow_mut().push((container_item.clone(), key)));
        LOCALIZED_MENUS.with(|menus| menus.borrow_mut().push((menu.clone(), key)));
        (container_item, menu)
    }

    pub fn init() {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        let Some(menubar) = app.mainMenu() else {
            return;
        };

        static INITIALIZED: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        if INITIALIZED.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }

        let handler: Retained<TidalfastMenuHandler> =
            unsafe { objc2::msg_send![mtm.alloc::<TidalfastMenuHandler>(), init] };
        let target: &NSObject = &handler;

        // 1. Update and Settings items in app menu (first menu)
        if let Some(app_menu_item) = menubar.itemAtIndex(0)
            && let Some(app_menu) = app_menu_item.submenu()
        {
            let update_item = create_localized_item(
                mtm,
                "Check for Updates…",
                Some(sel!(checkForUpdates:)),
                ns_string!(""),
                None,
                Some(target),
            );
            let settings_item = create_localized_item(
                mtm,
                "Settings…",
                Some(sel!(openSettings:)),
                ns_string!(","),
                None,
                Some(target),
            );
            let sep = NSMenuItem::separatorItem(mtm);
            app_menu.insertItem_atIndex(&update_item, 1);
            app_menu.insertItem_atIndex(&settings_item, 2);
            app_menu.insertItem_atIndex(&sep, 3);
        }

        // 2. File menu
        let (file_item, file_menu) = create_menu(mtm, "File");
        file_menu.addItem(&create_localized_item(
            mtm,
            "Close Window",
            Some(sel!(performClose:)),
            ns_string!("w"),
            None,
            None,
        ));
        menubar.addItem(&file_item);

        // 3. Edit menu. No Undo and Redo: egui's text fields handle Cmd+Z
        // themselves, and a menu item holding that chord would take it
        // from them.
        let (edit_item, edit_menu) = create_menu(mtm, "Edit");
        edit_menu.addItem(&create_localized_item(
            mtm,
            "Cut",
            Some(sel!(editCut:)),
            ns_string!("x"),
            None,
            Some(target),
        ));
        edit_menu.addItem(&create_localized_item(
            mtm,
            "Copy",
            Some(sel!(editCopy:)),
            ns_string!("c"),
            None,
            Some(target),
        ));
        edit_menu.addItem(&create_localized_item(
            mtm,
            "Paste",
            Some(sel!(editPaste:)),
            ns_string!("v"),
            None,
            Some(target),
        ));
        edit_menu.addItem(&create_localized_item(
            mtm,
            "Select All",
            Some(sel!(editSelectAll:)),
            ns_string!("a"),
            None,
            Some(target),
        ));
        menubar.addItem(&edit_item);

        // 4. Playback menu
        // Cmd+arrow and Shift+arrow have no key equivalents here on purpose:
        // a menu key equivalent fires ahead of the focused view, so binding
        // them would steal line/document caret movement and selection from
        // text fields. `ui/keys.rs` handles those chords when `!editing_text`.
        let key_for = |cmd: MenuCommand| NSString::from_str(menu_key_equivalent(cmd).unwrap_or(""));
        let (playback_item, playback_menu) = create_menu(mtm, "Playback");
        playback_menu.addItem(&create_localized_item(
            mtm,
            "Play / Pause",
            Some(sel!(playPause:)),
            &key_for(MenuCommand::PlayPause),
            None,
            Some(target),
        ));
        playback_menu.addItem(&create_localized_item(
            mtm,
            "Next Track",
            Some(sel!(nextTrack:)),
            &key_for(MenuCommand::Next),
            None,
            Some(target),
        ));
        playback_menu.addItem(&create_localized_item(
            mtm,
            "Previous Track",
            Some(sel!(previousTrack:)),
            &key_for(MenuCommand::Previous),
            None,
            Some(target),
        ));
        playback_menu.addItem(&NSMenuItem::separatorItem(mtm));
        playback_menu.addItem(&create_localized_item(
            mtm,
            "Seek Forward (10s)",
            Some(sel!(seekForward:)),
            &key_for(MenuCommand::SeekForward),
            None,
            Some(target),
        ));
        playback_menu.addItem(&create_localized_item(
            mtm,
            "Seek Backward (10s)",
            Some(sel!(seekBackward:)),
            &key_for(MenuCommand::SeekBackward),
            None,
            Some(target),
        ));
        playback_menu.addItem(&NSMenuItem::separatorItem(mtm));
        playback_menu.addItem(&create_localized_item(
            mtm,
            "Shuffle",
            Some(sel!(toggleShuffle:)),
            &key_for(MenuCommand::ToggleShuffle),
            None,
            Some(target),
        ));
        playback_menu.addItem(&create_localized_item(
            mtm,
            "Repeat",
            Some(sel!(cycleRepeat:)),
            &key_for(MenuCommand::CycleRepeat),
            None,
            Some(target),
        ));
        playback_menu.addItem(&NSMenuItem::separatorItem(mtm));
        playback_menu.addItem(&create_localized_item(
            mtm,
            "Increase Volume",
            Some(sel!(volumeUp:)),
            &key_for(MenuCommand::VolumeUp),
            None,
            Some(target),
        ));
        playback_menu.addItem(&create_localized_item(
            mtm,
            "Decrease Volume",
            Some(sel!(volumeDown:)),
            &key_for(MenuCommand::VolumeDown),
            None,
            Some(target),
        ));
        playback_menu.addItem(&create_localized_item(
            mtm,
            "Mute",
            Some(sel!(toggleMute:)),
            &key_for(MenuCommand::ToggleMute),
            None,
            Some(target),
        ));
        menubar.addItem(&playback_item);

        // 5. View menu
        let (view_item, view_menu) = create_menu(mtm, "View");
        view_menu.addItem(&create_localized_item(
            mtm,
            "Back",
            Some(sel!(goBack:)),
            ns_string!("["),
            Some(NSEventModifierFlags::Command),
            Some(target),
        ));
        view_menu.addItem(&create_localized_item(
            mtm,
            "Forward",
            Some(sel!(goForward:)),
            ns_string!("]"),
            Some(NSEventModifierFlags::Command),
            Some(target),
        ));
        view_menu.addItem(&NSMenuItem::separatorItem(mtm));
        view_menu.addItem(&create_localized_item(
            mtm,
            "Home",
            Some(sel!(openHome:)),
            ns_string!("H"),
            Some(NSEventModifierFlags::Command | NSEventModifierFlags::Shift),
            Some(target),
        ));
        view_menu.addItem(&create_localized_item(
            mtm,
            "Search",
            Some(sel!(focusSearch:)),
            ns_string!("f"),
            Some(NSEventModifierFlags::Command),
            Some(target),
        ));
        view_menu.addItem(&create_localized_item(
            mtm,
            "Tracks",
            Some(sel!(openLikedSongs:)),
            ns_string!("l"),
            Some(NSEventModifierFlags::Command),
            Some(target),
        ));
        view_menu.addItem(&create_localized_item(
            mtm,
            "Toggle Sidebar",
            Some(sel!(toggleSidebar:)),
            ns_string!("b"),
            Some(NSEventModifierFlags::Command),
            Some(target),
        ));
        view_menu.addItem(&create_localized_item(
            mtm,
            "Queue",
            Some(sel!(toggleQueue:)),
            ns_string!("u"),
            Some(NSEventModifierFlags::Command),
            Some(target),
        ));
        view_menu.addItem(&NSMenuItem::separatorItem(mtm));
        view_menu.addItem(&create_localized_item(
            mtm,
            "Toggle Full Screen",
            Some(sel!(toggleFullScreen:)),
            ns_string!("f"),
            Some(NSEventModifierFlags::Control | NSEventModifierFlags::Command),
            None,
        ));
        menubar.addItem(&view_item);

        // 6. Window menu
        let (window_item, window_menu) = create_menu(mtm, "Window");
        window_menu.addItem(&create_localized_item(
            mtm,
            "Minimize",
            Some(sel!(performMiniaturize:)),
            ns_string!("m"),
            Some(NSEventModifierFlags::Command),
            None,
        ));
        window_menu.addItem(&create_localized_item(
            mtm,
            "Zoom",
            Some(sel!(performZoom:)),
            ns_string!(""),
            None,
            None,
        ));
        window_menu.addItem(&NSMenuItem::separatorItem(mtm));
        window_menu.addItem(&create_localized_item(
            mtm,
            "Bring All to Front",
            Some(sel!(arrangeInFront:)),
            ns_string!(""),
            None,
            None,
        ));
        menubar.addItem(&window_item);

        // 7. Help menu
        let (help_item, help_menu) = create_menu(mtm, "Help");
        help_menu.addItem(&create_localized_item(
            mtm,
            "Keyboard Shortcuts",
            Some(sel!(showShortcuts:)),
            ns_string!("/"),
            Some(NSEventModifierFlags::Command),
            Some(target),
        ));
        help_menu.addItem(&create_localized_item(
            mtm,
            "Tidalfast on GitHub",
            Some(sel!(openRepo:)),
            ns_string!(""),
            None,
            Some(target),
        ));
        menubar.addItem(&help_item);

        // NSMenuItem does not retain its target, and this one has to answer
        // for as long as the menu bar and the Dock menu exist. It is a single
        // object kept for the life of the main thread.
        HANDLER.with(|slot| {
            let _ = slot.set(handler);
        });
        install_dock_menu(&app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dock_menu_offers_what_a_click_will_do() {
        assert_eq!(dock_play_pause_label(true), "Pause");
        assert_eq!(dock_play_pause_label(false), "Play");
        assert_eq!(
            dock_play_pause_label_for(false, Locale::German),
            gettext(Locale::German, "Play")
        );
        assert_eq!(
            dock_play_pause_label_for(true, Locale::German),
            gettext(Locale::German, "Pause")
        );
    }

    #[test]
    fn arrow_playback_commands_do_not_register_global_menu_key_equivalents() {
        for cmd in [
            MenuCommand::Next,
            MenuCommand::Previous,
            MenuCommand::VolumeUp,
            MenuCommand::VolumeDown,
            MenuCommand::SeekForward,
            MenuCommand::SeekBackward,
        ] {
            assert_eq!(menu_key_equivalent(cmd), None, "{cmd:?}");
        }
    }
}
