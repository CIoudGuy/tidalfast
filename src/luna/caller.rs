//! Which plugin's code is running, read from the engine's own call stack.
//!
//! Every plugin module is loaded under the name `plugin:<name>@<generation>`
//! and every `.native` file under `native:<name>@<file>`; QuickJS records
//! that name in each function's bytecode. Walking the live frames (innermost
//! first) and taking the first one that is not the runtime's own shim code
//! names the plugin whose code made the current call. Unlike an
//! `Error().stack` string, no plugin can forge this: function names,
//! `Error.prepareStackTrace` and `Error.stackTraceLimit` do not reach it, and
//! the only way to give code another plugin's module name went with the
//! hidden `__eval`.

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;

use rquickjs::Ctx;

/// Frames looked at, innermost first. Native (C/Rust) frames have no
/// module name and are passed over.
const MAX_LEVELS: isize = 128;

/// Who is running the current JavaScript.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Caller {
    /// Only the runtime's own code is on the stack.
    Host,
    /// A plugin's module or `.native` code is the innermost non-shim code.
    Plugin(String),
    /// Code with no plugin's name is innermost (`eval`, `new Function`):
    /// nobody can be held responsible, so nothing is granted for it.
    Unknown,
}

impl Caller {
    pub(super) fn plugin(&self) -> Option<&str> {
        match self {
            Caller::Plugin(p) => Some(p),
            _ => None,
        }
    }
}

/// The plugin a module name belongs to (`plugin:<enc>@<gen>`,
/// `native:<enc>@<file>`).
pub(super) fn module_plugin(name: &str) -> Option<String> {
    let rest = name
        .strip_prefix("plugin:")
        .or_else(|| name.strip_prefix("native:"))?;
    let (enc, _) = rest.split_once('@')?;
    if enc.is_empty() {
        return None;
    }
    urlencoding::decode(enc).ok().map(|s| s.into_owned())
}

fn is_shim(name: &str) -> bool {
    name.starts_with("luna:") || name.starts_with("luna-shim:")
}

/// The innermost plugin on the live call stack.
pub(super) fn caller(ctx: &Ctx<'_>) -> Caller {
    for level in 0..MAX_LEVELS {
        let Some(atom) = ctx.script_or_module_name(level) else {
            continue;
        };
        let Ok(name) = atom.to_string() else {
            continue;
        };
        if is_shim(&name) {
            continue;
        }
        return match module_plugin(&name) {
            Some(p) => Caller::Plugin(p),
            None => Caller::Unknown,
        };
    }
    Caller::Host
}

/// Whether all code on the live call stack but the runtime's is `plugin`'s.
pub(super) fn alone(ctx: &Ctx<'_>, plugin: &str) -> bool {
    (0..MAX_LEVELS)
        .filter_map(|level| ctx.script_or_module_name(level)?.to_string().ok())
        .all(|name| is_shim(&name) || module_plugin(&name).as_deref() == Some(plugin))
}

/// Whom a runaway is blamed on: the innermost plugin on the stack, also
/// through code of its own `eval` (it ran that code).
pub(super) fn blamed(ctx: &Ctx<'_>) -> Caller {
    for level in 0..MAX_LEVELS {
        let Some(name) = ctx
            .script_or_module_name(level)
            .and_then(|a| a.to_string().ok())
        else {
            continue;
        };
        if let Some(p) = module_plugin(&name) {
            return Caller::Plugin(p);
        }
    }
    Caller::Host
}

/// `stack` without the error's name and `message` it begins with.
pub(super) fn frames<'a>(message: &str, stack: &'a str) -> &'a str {
    const AT: &str = "    at ";
    if stack.starts_with(AT) {
        return stack;
    }
    match stack.find("\n    at ") {
        Some(i) => &stack[i + 1..],
        None if stack.contains(message) => "",
        None => stack,
    }
}

/// Interrupt-handler calls in a row, past the deadline, that found no
/// plugin on the stack before the runaway is stopped anyway.
const MAX_DEFERRALS: u32 = 200;

thread_local! {
    /// The Luna context on this thread, for the interrupt handler (which
    /// gets no context of its own).
    static CONTEXT: Cell<Option<NonNull<rquickjs::qjs::JSContext>>> = const { Cell::new(None) };
    /// Who was running when the watchdog last fired, until the failure it
    /// caused is handled.
    static BLAME: RefCell<Option<Caller>> = const { RefCell::new(None) };
    static DEFERRALS: Cell<u32> = const { Cell::new(0) };
    /// Set whenever [`interrupt_now`] deferred a `Caller::Host` poll so the
    /// microtask pump can nudge QuickJS's `interrupt_counter` by one tick and
    /// break even-divisor phase locks (e.g. `() => Promise.resolve().then(f)`).
    static DEFERRED_SHIFT: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn set_context(ctx: Option<NonNull<rquickjs::qjs::JSContext>>) {
    CONTEXT.with(|c| c.set(ctx));
}

fn note(who: Caller) {
    DEFERRALS.with(|d| d.set(0));
    BLAME.with(|b| {
        let mut b = b.borrow_mut();
        if b.is_none() {
            *b = Some(who);
        }
    });
}

/// The watchdog stops what `ctx` runs: remember who is running (the first
/// interrupt counts; unwinding may call the handler again).
pub(super) fn note_interrupt(ctx: &Ctx<'_>) {
    note(blamed(ctx));
}

/// The interrupt handler found the deadline passed: whether to stop now.
/// QuickJS also polls as a function is entered, before its frame is on the
/// stack (a promise job starting); then the stack shows no plugin, so the
/// stop waits for a poll that does (the next ones come within microseconds
/// of running JavaScript), for at most [`MAX_DEFERRALS`] polls.
pub(super) fn interrupt_now() -> bool {
    let Some(raw) = CONTEXT.with(Cell::get) else {
        return true;
    };
    // SAFETY: the pointer is the live Luna context of this thread (set
    // after it was created, cleared before it goes); the handler runs on
    // this thread while that context executes JavaScript.
    let ctx = unsafe { Ctx::from_raw(raw) };
    let who = blamed(&ctx);
    if who == Caller::Host {
        let n = DEFERRALS.with(|d| {
            let n = d.get() + 1;
            d.set(n);
            n
        });
        if n <= MAX_DEFERRALS {
            DEFERRED_SHIFT.with(|f| f.set(true));
            return false;
        }
    }
    note(who);
    true
}

/// The interrupt handler found host-only (`Caller::Host`) code past the
/// budget: never blame a plugin that entered meanwhile; defer briefly in case
/// a promise reaction is entering a plugin frame, then abort the turn as
/// `Caller::Host` (logging without disabling any plugin).
pub(super) fn interrupt_host() -> bool {
    let Some(raw) = CONTEXT.with(Cell::get) else {
        return true;
    };
    // SAFETY: the pointer is the live Luna context of this thread (set
    // after it was created, cleared before it goes); the handler runs on
    // this thread while that context executes JavaScript.
    let ctx = unsafe { Ctx::from_raw(raw) };
    let who = blamed(&ctx);
    if who != Caller::Host {
        DEFERRALS.with(|d| d.set(0));
        return false;
    }
    let n = DEFERRALS.with(|d| {
        let n = d.get() + 1;
        d.set(n);
        n
    });
    if n <= MAX_DEFERRALS {
        DEFERRED_SHIFT.with(|f| f.set(true));
        return false;
    }
    note(Caller::Host);
    true
}

/// A new watchdog budget starts.
pub(super) fn new_turn() {
    DEFERRALS.with(|d| d.set(0));
    DEFERRED_SHIFT.with(|f| f.set(false));
    BLAME.with(|b| {
        b.borrow_mut().take();
    });
}

/// Returns whether [`interrupt_now`] deferred a `Caller::Host` poll since the
/// last check, clearing the flag.
pub(super) fn take_deferred() -> bool {
    DEFERRED_SHIFT.with(|f| f.replace(false))
}

/// Who the last watchdog interrupt caught, if one happened since the last
/// call.
pub(super) fn take_blame() -> Option<Caller> {
    BLAME.with(|b| b.borrow_mut().take())
}

/// The plugin a stack string names (first frame with a plugin module), for
/// log attribution only: a stack string can be shaped by the code that
/// threw, so nothing is granted or blamed on it.
pub(super) fn plugin_from_stack(stack: &str) -> Option<String> {
    for line in stack.lines() {
        let Some(inner) = line.trim_end().strip_suffix(')') else {
            continue;
        };
        let Some((_, file)) = inner.rsplit_once(" (") else {
            continue;
        };
        // FILE:LINE:COL
        let file = file
            .rsplit_once(':')
            .and_then(|(f, _)| f.rsplit_once(':'))
            .map_or(file, |(f, _)| f);
        if let Some(p) = module_plugin(file) {
            return Some(p);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_names_name_their_plugin() {
        assert_eq!(module_plugin("plugin:A%20b@3").as_deref(), Some("A b"));
        assert_eq!(
            module_plugin("native:%40scope%2Fx@x/y.native.ts").as_deref(),
            Some("@scope/x")
        );
        assert_eq!(module_plugin("luna:core.js"), None);
        assert_eq!(module_plugin("<input>"), None);
        assert_eq!(module_plugin("plugin:@1"), None);
    }

    #[test]
    fn stack_strings_are_read_from_the_file_part() {
        let s = "    at f (luna:prelude.js:10:3)\n    at plugin:B@1 (plugin:A@2:5:7)\n";
        assert_eq!(plugin_from_stack(s).as_deref(), Some("A"));
        assert_eq!(plugin_from_stack("    at x (native)\n"), None);
    }

    #[test]
    fn new_turn_clears_stale_blame_and_deferrals() {
        note(Caller::Plugin("OldPlugin".into()));
        DEFERRED_SHIFT.with(|f| f.set(true));
        DEFERRALS.with(|d| d.set(7));
        new_turn();
        assert_eq!(take_blame(), None);
        assert!(!take_deferred());
        assert_eq!(DEFERRALS.with(Cell::get), 0);
    }
}
