//! The device's power, session and network state, and what the app may
//! spend because of it.
//!
//! fastframe-power reads the system: energy saver, battery, display, lock,
//! the network's reach and cost, sleep and wake. The app reads its
//! [`Conditions`] and [`Event`]s in the logic pass, which runs with or
//! without a window, and turns the conditions into a [`Budget`] for its
//! drawing and polling here.

pub use fastframe_power::{Ack, Activity, Conditions, Event, Power};

use std::time::{Duration, Instant};

use crate::player::{LocalState, Playback};

/// How much the app may spend on drawing and polling.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Budget {
    /// As designed.
    #[default]
    Normal,
    /// The user asked to save energy, or the window is not in focus:
    /// animations run at half rate.
    Saver,
    /// Nobody can see the window (none shown, the display off or the session
    /// locked): nothing is drawn and polling slows down.
    Background,
}

/// The budget for `conditions`, given whether a window is shown and focused.
pub fn budget(conditions: Conditions, window_shown: bool, focused: bool) -> Budget {
    if !window_shown || conditions.display_off || conditions.locked {
        Budget::Background
    } else if conditions.saver || !focused {
        Budget::Saver
    } else {
        Budget::Normal
    }
}

/// Whether local playback is doing work the user is waiting for, which
/// macOS must not slow down with App Nap while another app is in front:
/// playing or loading on a connected engine. Pause, stop, an output error
/// and a disconnection all let the app nap again; remote playback never
/// holds it awake.
pub fn playback_needs_activity(local: &LocalState) -> bool {
    local.connected
        && local.error.is_none()
        && (local.loading || matches!(local.playback, Playback::Playing | Playback::Loading))
}

/// How long the window is away before its memory is given back, so that one
/// minimised by mistake or for a moment keeps it.
const REST_AFTER: Duration = Duration::from_secs(10);
/// How often it is given back again while the window stays away: each song
/// that plays takes a little more.
const REST_AGAIN: Duration = Duration::from_secs(300);

/// Gives the memory back to the system while no window shows (minimised or
/// closed to the tray; one that others cover may show again at any moment).
/// The pages stay the app's: those it uses again, as playback does at once,
/// come back as they are touched.
#[derive(Debug, Default)]
pub struct Rest {
    /// When the memory is next given back, while the window is away.
    next: Option<Instant>,
}

impl Rest {
    /// Called every logic pass. How long until the memory is due to be given
    /// back: zero when that is now, and `None` while a window shows.
    pub fn due(&mut self, shown: bool, now: Instant) -> Option<Duration> {
        if shown {
            self.next = None;
            return None;
        }
        let next = self.next.get_or_insert(now + REST_AFTER);
        let left = next.saturating_duration_since(now);
        if left.is_zero() {
            *next = now + REST_AGAIN;
        }
        Some(left)
    }
}

/// Takes every page out of the process's working set. Windows would do it by
/// itself, but only once memory runs short for the other programs.
#[cfg(windows)]
pub fn give_memory_back() {
    use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let before = working_set_mb();
    // SAFETY: the handle stands for this process and needs no closing.
    if unsafe { K32EmptyWorkingSet(GetCurrentProcess()) } == 0 {
        let error = std::io::Error::last_os_error();
        log::debug!("memory not given back: {error}");
        return;
    }
    let after = working_set_mb();
    log::info!("window away: memory in use from {before} to {after} MB");
}

/// The memory this process has in use, shared parts included.
#[cfg(windows)]
fn working_set_mb() -> usize {
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: the counters are plain numbers, and `size` is their size.
    let counters = unsafe {
        let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size);
        counters
    };
    counters.WorkingSetSize / (1024 * 1024)
}

/// Other systems have no such call.
#[cfg(not(windows))]
pub fn give_memory_back() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_is_given_back_now_and_then_while_the_window_is_away() {
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let secs = |secs| Some(Duration::from_secs(secs));
        let mut rest = Rest::default();
        assert_eq!(rest.due(true, at(0)), None, "shown");
        assert_eq!(rest.due(false, at(1)), Some(REST_AFTER));
        assert_eq!(rest.due(false, at(5)), secs(6));
        assert_eq!(rest.due(true, at(6)), None, "back before it was due");
        assert_eq!(rest.due(false, at(20)), Some(REST_AFTER), "counts again");
        assert_eq!(rest.due(false, at(31)), secs(0), "now");
        assert_eq!(rest.due(false, at(32)), secs(299), "not at every pass");
        assert_eq!(rest.due(false, at(331)), secs(0), "and again");
        assert_eq!(rest.due(false, at(332)), secs(299));
        assert_eq!(rest.due(true, at(340)), None);
        assert_eq!(rest.due(false, at(341)), Some(REST_AFTER), "next time");
    }

    #[test]
    fn nothing_is_drawn_when_nobody_can_see_it() {
        let normal = Conditions::default();
        assert_eq!(budget(normal, true, true), Budget::Normal);
        assert_eq!(budget(normal, false, true), Budget::Background, "no window");
        for conditions in [
            Conditions {
                display_off: true,
                ..normal
            },
            Conditions {
                locked: true,
                ..normal
            },
        ] {
            assert_eq!(budget(conditions, true, true), Budget::Background);
        }
    }

    /// Demo runs and tests get a fixed `Power`, and the device's own state
    /// (Low Power Mode on a Mac) must not leak into what they see.
    #[test]
    fn a_fixed_monitor_keeps_its_conditions() {
        let given = Conditions {
            online: false,
            ..Conditions::default()
        };
        let power = Power::fixed(given);
        assert_eq!(power.conditions(), given);
    }

    #[test]
    fn saving_energy_or_losing_focus_halves_the_animations() {
        let normal = Conditions::default();
        let saving = Conditions {
            saver: true,
            ..normal
        };
        assert_eq!(budget(saving, true, true), Budget::Saver);
        assert_eq!(budget(normal, true, false), Budget::Saver);
        assert_eq!(
            budget(
                Conditions {
                    on_battery: true,
                    ..normal
                },
                true,
                true
            ),
            Budget::Normal,
            "battery alone is not a request to save"
        );
    }

    /// #789: local playback holds off App Nap while it plays or loads, and
    /// lets go on pause, stop, an output error or a disconnection.
    #[test]
    fn only_local_playback_at_work_needs_an_activity() {
        let mut local = LocalState {
            connected: true,
            playback: Playback::Playing,
            ..LocalState::default()
        };
        assert!(playback_needs_activity(&local));
        local.playback = Playback::Loading;
        assert!(playback_needs_activity(&local));
        local.playback = Playback::Paused;
        local.loading = true;
        assert!(playback_needs_activity(&local), "the next track is loading");
        local.loading = false;
        for playback in [Playback::Paused, Playback::Stopped] {
            local.playback = playback;
            assert!(!playback_needs_activity(&local));
        }
        local.playback = Playback::Playing;
        local.error = Some("output unavailable".into());
        assert!(!playback_needs_activity(&local));
        local.error = None;
        local.connected = false;
        assert!(!playback_needs_activity(&local));
        assert!(!playback_needs_activity(&LocalState::default()));
    }
}
