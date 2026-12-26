//! The desktop's light or dark preference on Linux, and whether it wants
//! animations.
//!
//! winit reports no system theme on X11 and none on most Wayland desktops,
//! so "Follow system" would always stay dark. The desktop portal publishes
//! the preference as `org.freedesktop.appearance color-scheme` on GNOME, KDE
//! and inside Flatpak, and GNOME's portal serves its "Animations" switch as
//! `org.gnome.desktop.interface enable-animations`. A thread of its own reads
//! them and follows their change signal, so a slow or absent session bus
//! never holds up the window.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use zbus::zvariant::{OwnedValue, Value};

const UNKNOWN: u8 = 0;
const DARK: u8 = 1;
const LIGHT: u8 = 2;

const NAMESPACE: &str = "org.freedesktop.appearance";
const KEY: &str = "color-scheme";
/// Standardised in xdg-desktop-portal 1.21 (0 = no preference, 1 = reduced motion).
const REDUCED_MOTION_KEY: &str = "reduced-motion";

const ANIMATIONS_NAMESPACE: &str = "org.gnome.desktop.interface";
const ANIMATIONS_KEY: &str = "enable-animations";
const ANIMATED: u8 = 1;
const STILL: u8 = 2;

/// The latest preferences the portal reported.
pub struct SystemAppearance {
    scheme: Arc<AtomicU8>,
    reduced_motion: Arc<AtomicU8>,
    animations: Arc<AtomicU8>,
}

impl SystemAppearance {
    pub fn spawn(wake: impl Fn() + Send + 'static) -> Self {
        let scheme = Arc::new(AtomicU8::new(UNKNOWN));
        let reduced_motion = Arc::new(AtomicU8::new(UNKNOWN));
        let animations = Arc::new(AtomicU8::new(UNKNOWN));
        let shared = (scheme.clone(), reduced_motion.clone(), animations.clone());
        let spawned = std::thread::Builder::new()
            .name("tidalfast-appearance".to_string())
            .spawn(move || {
                if let Err(error) = watch(&shared.0, &shared.1, &shared.2, &wake) {
                    log::debug!("the desktop's colour scheme is unavailable: {error}");
                }
            });
        if let Err(error) = spawned {
            log::warn!("unable to watch the desktop's colour scheme: {error}");
        }
        Self {
            scheme,
            reduced_motion,
            animations,
        }
    }

    /// A desktop that always prefers `dark`, for tests elsewhere.
    #[cfg(test)]
    pub fn fixed(dark: bool) -> Self {
        let scheme = Arc::new(AtomicU8::new(if dark { DARK } else { LIGHT }));
        Self {
            scheme,
            reduced_motion: Arc::new(AtomicU8::new(UNKNOWN)),
            animations: Arc::new(AtomicU8::new(UNKNOWN)),
        }
    }

    /// Whether the desktop prefers dark, once the portal has answered.
    pub fn dark(&self) -> Option<bool> {
        match self.scheme.load(Ordering::Relaxed) {
            DARK => Some(true),
            LIGHT => Some(false),
            _ => None,
        }
    }

    /// Whether the desktop wants animations, once the portal has answered.
    /// Prefers the standard `org.freedesktop.appearance` `reduced-motion` key
    /// and falls back to GNOME's `enable-animations` when unavailable.
    pub fn animations(&self) -> Option<bool> {
        effective_animations(
            self.reduced_motion.load(Ordering::Relaxed),
            self.animations.load(Ordering::Relaxed),
        )
    }
}

fn effective_animations(reduced_motion: u8, gnome_animations: u8) -> Option<bool> {
    let active = if reduced_motion != UNKNOWN {
        reduced_motion
    } else {
        gnome_animations
    };
    match active {
        ANIMATED => Some(true),
        STILL => Some(false),
        _ => None,
    }
}

fn watch(
    scheme: &AtomicU8,
    reduced_motion: &AtomicU8,
    animations: &AtomicU8,
    wake: &dyn Fn(),
) -> zbus::Result<()> {
    let connection = zbus::blocking::Connection::session()?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
    )?;
    // Subscribe before reading, so a change in between is not missed.
    let changes = proxy.receive_signal("SettingChanged")?;
    // `ReadOne` arrived in version 2 of the interface; `Read` wraps the
    // same answer in one more variant.
    let read_portal = |ns: &str, key: &str| -> zbus::Result<OwnedValue> {
        proxy
            .call("ReadOne", &(ns, key))
            .or_else(|_| proxy.call("Read", &(ns, key)))
    };
    if let Some(value) = read_portal(NAMESPACE, KEY)
        .ok()
        .as_deref()
        .and_then(color_scheme)
    {
        publish(scheme, value, wake);
    }
    if let Some(value) = read_portal(NAMESPACE, REDUCED_MOTION_KEY)
        .ok()
        .as_deref()
        .and_then(color_scheme)
    {
        publish_reduced_motion(reduced_motion, animations, value, wake);
    }
    if let Some(enabled) = read_portal(ANIMATIONS_NAMESPACE, ANIMATIONS_KEY)
        .ok()
        .as_deref()
        .and_then(flag)
    {
        publish_animations(reduced_motion, animations, enabled, wake);
    }
    for message in changes {
        let Ok((namespace, key, value)) =
            message.body().deserialize::<(String, String, OwnedValue)>()
        else {
            continue;
        };
        if namespace == NAMESPACE
            && key == KEY
            && let Some(value) = color_scheme(&value)
        {
            publish(scheme, value, wake);
        } else if namespace == NAMESPACE
            && key == REDUCED_MOTION_KEY
            && let Some(value) = color_scheme(&value)
        {
            publish_reduced_motion(reduced_motion, animations, value, wake);
        } else if namespace == ANIMATIONS_NAMESPACE
            && key == ANIMATIONS_KEY
            && let Some(enabled) = flag(&value)
        {
            publish_animations(reduced_motion, animations, enabled, wake);
        }
    }
    Ok(())
}

fn publish_reduced_motion(
    reduced_motion: &AtomicU8,
    animations: &AtomicU8,
    value: u32,
    wake: &dyn Fn(),
) {
    let gnome = animations.load(Ordering::Relaxed);
    let next = if value == 1 { STILL } else { ANIMATED };
    let prev = reduced_motion.swap(next, Ordering::Relaxed);
    if effective_animations(prev, gnome) != effective_animations(next, gnome) {
        wake();
    }
}

fn publish_animations(
    reduced_motion: &AtomicU8,
    animations: &AtomicU8,
    enabled: bool,
    wake: &dyn Fn(),
) {
    let portal = reduced_motion.load(Ordering::Relaxed);
    let next = if enabled { ANIMATED } else { STILL };
    let prev = animations.swap(next, Ordering::Relaxed);
    if effective_animations(portal, prev) != effective_animations(portal, next) {
        wake();
    }
}

/// Unwraps a switch from the one or two variants it arrives in.
fn flag(value: &Value<'_>) -> Option<bool> {
    match value {
        Value::Bool(value) => Some(*value),
        Value::Value(inner) => flag(inner),
        _ => None,
    }
}

fn publish(scheme: &AtomicU8, value: u32, wake: &dyn Fn()) {
    let next = stored(value);
    if scheme.swap(next, Ordering::Relaxed) != next {
        wake();
    }
}

/// The portal's value: 1 prefers dark, 2 prefers light, 0 states no
/// preference, which desktops draw light.
fn stored(value: u32) -> u8 {
    if value == 1 { DARK } else { LIGHT }
}

/// Unwraps the number from the one or two variants it arrives in.
fn color_scheme(value: &Value<'_>) -> Option<u32> {
    match value {
        Value::U32(value) => Some(*value),
        Value::Value(inner) => color_scheme(inner),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_portals_answer_is_read_through_either_wrapping() {
        assert_eq!(color_scheme(&Value::U32(1)), Some(1));
        assert_eq!(
            color_scheme(&Value::Value(Box::new(Value::U32(2)))),
            Some(2)
        );
        assert_eq!(color_scheme(&Value::Str("dark".into())), None);
    }

    /// Reads the running desktop's portal. Needs a session bus with
    /// xdg-desktop-portal, so it only runs when asked for.
    #[test]
    #[ignore]
    fn the_desktop_portal_answers() {
        let appearance = SystemAppearance::spawn(|| {});
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while appearance.dark().is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(
            appearance.dark().is_some(),
            "the portal gave no colour scheme"
        );
    }

    #[test]
    fn no_preference_is_drawn_light() {
        assert_eq!(stored(1), DARK);
        assert_eq!(stored(2), LIGHT);
        assert_eq!(stored(0), LIGHT);
    }

    #[test]
    fn a_change_wakes_the_window_once() {
        let scheme = AtomicU8::new(UNKNOWN);
        let woken = std::cell::Cell::new(0);
        let wake = || woken.set(woken.get() + 1);
        publish(&scheme, 1, &wake);
        publish(&scheme, 1, &wake);
        publish(&scheme, 2, &wake);
        assert_eq!(woken.get(), 2);
        let appearance = SystemAppearance {
            scheme: Arc::new(AtomicU8::new(scheme.load(Ordering::Relaxed))),
            reduced_motion: Arc::new(AtomicU8::new(UNKNOWN)),
            animations: Arc::new(AtomicU8::new(UNKNOWN)),
        };
        assert_eq!(appearance.dark(), Some(false));
    }

    #[test]
    fn the_animations_switch_is_read_through_either_wrapping() {
        assert_eq!(flag(&Value::Bool(false)), Some(false));
        assert_eq!(flag(&Value::Value(Box::new(Value::Bool(true)))), Some(true));
        assert_eq!(flag(&Value::U32(1)), None);
        let reduced_motion = AtomicU8::new(UNKNOWN);
        let animations = AtomicU8::new(UNKNOWN);
        let woken = std::cell::Cell::new(0);
        let wake = || woken.set(woken.get() + 1);
        publish_animations(&reduced_motion, &animations, false, &wake);
        publish_animations(&reduced_motion, &animations, false, &wake);
        assert_eq!(woken.get(), 1);
        let appearance = SystemAppearance {
            scheme: Arc::new(AtomicU8::new(UNKNOWN)),
            reduced_motion: Arc::new(AtomicU8::new(reduced_motion.load(Ordering::Relaxed))),
            animations: Arc::new(AtomicU8::new(animations.load(Ordering::Relaxed))),
        };
        assert_eq!(appearance.animations(), Some(false));
    }

    #[test]
    fn portal_reduced_motion_takes_precedence_over_gnome_animations() {
        let reduced_motion = AtomicU8::new(UNKNOWN);
        let animations = AtomicU8::new(UNKNOWN);
        let woken = std::cell::Cell::new(0);
        let wake = || woken.set(woken.get() + 1);

        // Standard portal key sets reduced motion (1 => animations off, 0 => on).
        publish_reduced_motion(&reduced_motion, &animations, 1, &wake);
        assert_eq!(woken.get(), 1);
        assert_eq!(
            effective_animations(
                reduced_motion.load(Ordering::Relaxed),
                animations.load(Ordering::Relaxed),
            ),
            Some(false)
        );

        // GNOME's fallback key does not override an explicit portal preference.
        publish_animations(&reduced_motion, &animations, true, &wake);
        assert_eq!(woken.get(), 1);
        assert_eq!(
            effective_animations(
                reduced_motion.load(Ordering::Relaxed),
                animations.load(Ordering::Relaxed),
            ),
            Some(false)
        );

        // Switching portal reduced-motion back to 0 enables animations and wakes once.
        publish_reduced_motion(&reduced_motion, &animations, 0, &wake);
        assert_eq!(woken.get(), 2);
        assert_eq!(
            effective_animations(
                reduced_motion.load(Ordering::Relaxed),
                animations.load(Ordering::Relaxed),
            ),
            Some(true)
        );
    }
}
