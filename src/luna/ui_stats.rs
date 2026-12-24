//! Low-overhead runtime profiling counters for the Luna UI and runtime threads.
//!
//! - `TIDALFAST_LUNA_UI_STATS=1`: logs a 10-second breakdown of UI-thread Luna
//!   phase durations and counts (`gate_wait`, `input_verdict`, `luna_sync`,
//!   `dom_anchors_build`, `underlay_flush`, `plugin_slots`, `luna_canvas`,
//!   `backdrop_passes`, `shadow_callbacks`).
//! - `TIDALFAST_LUNA_STATS=1`: extends the existing Luna worker thread report
//!   with `wait_layout`, `localStorage`, `redux_parts`, and `run_gc` counters.
//!
//! Both gates cache their env-var lookup in a `OnceLock<bool>` so recording
//! costs a single branch when disabled.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

static UI_ENABLED: OnceLock<bool> = OnceLock::new();
static LUNA_ENABLED: OnceLock<bool> = OnceLock::new();

#[inline]
pub fn ui_enabled() -> bool {
    *UI_ENABLED.get_or_init(|| std::env::var_os("TIDALFAST_LUNA_UI_STATS").is_some())
}

#[inline]
pub fn luna_enabled() -> bool {
    *LUNA_ENABLED.get_or_init(|| std::env::var_os("TIDALFAST_LUNA_STATS").is_some())
}

#[derive(Default)]
struct PhaseStat {
    count: AtomicU64,
    total_us: AtomicU64,
    max_us: AtomicU64,
}

impl PhaseStat {
    const fn new() -> Self {
        Self {
            count: AtomicU64::new(0),
            total_us: AtomicU64::new(0),
            max_us: AtomicU64::new(0),
        }
    }

    #[inline]
    fn record(&self, elapsed: Duration) {
        let us = elapsed.as_micros().min(u128::from(u64::MAX)) as u64;
        self.count.fetch_add(1, Ordering::Relaxed);
        self.total_us.fetch_add(us, Ordering::Relaxed);
        self.max_us.fetch_max(us, Ordering::Relaxed);
    }

    fn take(&self) -> (u64, f64, f64) {
        let count = self.count.swap(0, Ordering::Relaxed);
        let total_ms = self.total_us.swap(0, Ordering::Relaxed) as f64 / 1000.0;
        let max_ms = self.max_us.swap(0, Ordering::Relaxed) as f64 / 1000.0;
        (count, total_ms, max_ms)
    }
}

/// RAII scope timer for UI-thread phases (zero cost when `TIDALFAST_LUNA_UI_STATS` is unset).
pub struct UiTimer {
    start: Option<Instant>,
    stat: &'static PhaseStat,
}

impl Drop for UiTimer {
    #[inline]
    fn drop(&mut self) {
        if let Some(start) = self.start {
            self.stat.record(start.elapsed());
        }
    }
}

#[inline]
fn start_ui(stat: &'static PhaseStat) -> UiTimer {
    UiTimer {
        start: ui_enabled().then(Instant::now),
        stat,
    }
}

// ---- UI-thread counters ---------------------------------------------------

static GATE_WAIT: PhaseStat = PhaseStat::new();
static GATE_TIMEOUTS: AtomicU64 = AtomicU64::new(0);
static GATE_BYPASSES: AtomicU64 = AtomicU64::new(0);

static INPUT_VERDICT: PhaseStat = PhaseStat::new();
static INPUT_TIMEOUTS: AtomicU64 = AtomicU64::new(0);

static LUNA_SYNC: PhaseStat = PhaseStat::new();
static DOM_BUILD: PhaseStat = PhaseStat::new();
static DOM_FAST_CLOCK: AtomicU64 = AtomicU64::new(0);
static DOM_SCROLL_SKIPPED: AtomicU64 = AtomicU64::new(0);

static UNDERLAY_FLUSH: PhaseStat = PhaseStat::new();
static UNDERLAY_SKIPPED: AtomicU64 = AtomicU64::new(0);
static UNDERLAY_CACHE_HITS: AtomicU64 = AtomicU64::new(0);
static UNDERLAY_SHAPES: AtomicU64 = AtomicU64::new(0);

static PLUGIN_SLOTS: PhaseStat = PhaseStat::new();
static LUNA_CANVAS: PhaseStat = PhaseStat::new();
static CANVAS_BYTES_COPIED: AtomicU64 = AtomicU64::new(0);

static BACKDROP_PASSES: PhaseStat = PhaseStat::new();
static SHADOW_CALLBACKS: PhaseStat = PhaseStat::new();

#[inline]
pub fn record_gate_bypass() {
    if ui_enabled() {
        GATE_BYPASSES.fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub fn record_gate_wait(elapsed: Duration, timed_out: bool) {
    if ui_enabled() {
        GATE_WAIT.record(elapsed);
        if timed_out {
            GATE_TIMEOUTS.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[inline]
pub fn record_input_verdict(elapsed: Duration, timed_out: bool) {
    if ui_enabled() {
        INPUT_VERDICT.record(elapsed);
        if timed_out {
            INPUT_TIMEOUTS.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[inline]
pub fn time_luna_sync() -> UiTimer {
    start_ui(&LUNA_SYNC)
}

#[inline]
pub fn time_dom_build() -> UiTimer {
    start_ui(&DOM_BUILD)
}

#[inline]
pub fn record_dom_fast_clock() {
    if ui_enabled() {
        DOM_FAST_CLOCK.fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub fn record_dom_scroll_skipped() {
    if ui_enabled() {
        DOM_SCROLL_SKIPPED.fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub fn time_underlay_flush() -> UiTimer {
    start_ui(&UNDERLAY_FLUSH)
}

#[inline]
pub fn record_underlay_skipped() {
    if ui_enabled() {
        UNDERLAY_SKIPPED.fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub fn record_underlay_cache_hit() {
    if ui_enabled() {
        UNDERLAY_CACHE_HITS.fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub fn record_underlay_shapes(count: usize) {
    if ui_enabled() {
        UNDERLAY_SHAPES.fetch_add(count as u64, Ordering::Relaxed);
    }
}

#[inline]
pub fn time_plugin_slots() -> UiTimer {
    start_ui(&PLUGIN_SLOTS)
}

#[inline]
pub fn time_luna_canvas() -> UiTimer {
    start_ui(&LUNA_CANVAS)
}

#[inline]
pub fn record_canvas_bytes(bytes: usize) {
    if ui_enabled() {
        CANVAS_BYTES_COPIED.fetch_add(bytes as u64, Ordering::Relaxed);
    }
}

#[inline]
pub fn time_backdrop_pass() -> UiTimer {
    start_ui(&BACKDROP_PASSES)
}

#[inline]
pub fn time_shadow_callback() -> UiTimer {
    start_ui(&SHADOW_CALLBACKS)
}

static LAST_UI_REPORT: OnceLock<Mutex<Instant>> = OnceLock::new();

/// Emit a 10-second UI-thread summary when `TIDALFAST_LUNA_UI_STATS=1`.
#[inline]
pub fn maybe_report_ui() {
    if !ui_enabled() {
        return;
    }
    maybe_report_ui_slow();
}

#[cold]
fn maybe_report_ui_slow() {
    let lock = LAST_UI_REPORT.get_or_init(|| Mutex::new(Instant::now()));
    let Ok(mut since) = lock.lock() else {
        return;
    };
    let elapsed = since.elapsed();
    if elapsed < Duration::from_secs(10) {
        return;
    }
    *since = Instant::now();
    drop(since);

    let secs = elapsed.as_secs_f64();
    let (gc, gtot, gmax) = GATE_WAIT.take();
    let gto = GATE_TIMEOUTS.swap(0, Ordering::Relaxed);
    let gbyp = GATE_BYPASSES.swap(0, Ordering::Relaxed);

    let (ic, itot, imax) = INPUT_VERDICT.take();
    let ito = INPUT_TIMEOUTS.swap(0, Ordering::Relaxed);

    let (sc, stot, smax) = LUNA_SYNC.take();
    let (dc, dtot, dmax) = DOM_BUILD.take();
    let dfast = DOM_FAST_CLOCK.swap(0, Ordering::Relaxed);
    let dscroll = DOM_SCROLL_SKIPPED.swap(0, Ordering::Relaxed);

    let (uc, utot, umax) = UNDERLAY_FLUSH.take();
    let uskip = UNDERLAY_SKIPPED.swap(0, Ordering::Relaxed);
    let ucache = UNDERLAY_CACHE_HITS.swap(0, Ordering::Relaxed);
    let ushapes = UNDERLAY_SHAPES.swap(0, Ordering::Relaxed);

    let (pc, ptot, pmax) = PLUGIN_SLOTS.take();
    let (cc, ctot, cmax) = LUNA_CANVAS.take();
    let cbytes = CANVAS_BYTES_COPIED.swap(0, Ordering::Relaxed);

    let (bc, btot, bmax) = BACKDROP_PASSES.take();
    let (shc, shtot, shmax) = SHADOW_CALLBACKS.take();

    log::info!(
        target: "luna",
        "ui_stats {secs:.1}s: gate {gc} ({gtot:.1}ms, max {gmax:.1}ms, to {gto}, bypass {gbyp}); \
         input {ic} ({itot:.1}ms, max {imax:.1}ms, to {ito}); \
         sync {sc} ({stot:.1}ms, max {smax:.1}ms); \
         dom_build {dc} ({dtot:.1}ms, max {dmax:.1}ms, fast_clock {dfast}, scroll_skip {dscroll}); \
         underlay {uc} ({utot:.1}ms, max {umax:.1}ms, skip {uskip}, cache {ucache}, shapes {ushapes}); \
         slots {pc} ({ptot:.1}ms, max {pmax:.1}ms); \
         canvas {cc} ({ctot:.1}ms, max {cmax:.1}ms, {:.1} MB); \
         backdrop {bc} ({btot:.1}ms, max {bmax:.1}ms); \
         shadow {shc} ({shtot:.1}ms, max {shmax:.1}ms)",
        cbytes as f64 / (1024.0 * 1024.0),
    );
}

// ---- Luna-thread extra counters (reported by TIDALFAST_LUNA_STATS=1) ------

static WAIT_LAYOUT: PhaseStat = PhaseStat::new();
static WAIT_LAYOUT_TIMEOUTS: AtomicU64 = AtomicU64::new(0);
static WAIT_LAYOUT_ABORTED: AtomicU64 = AtomicU64::new(0);

static LS_GETS: AtomicU64 = AtomicU64::new(0);
static LS_SETS: AtomicU64 = AtomicU64::new(0);
static LS_BYTES: AtomicU64 = AtomicU64::new(0);

static REDUX_PARTS: [AtomicU64; 4] = [
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
];
static REDUX_CURRENT_DELTA: AtomicU64 = AtomicU64::new(0);

static RUN_GC: PhaseStat = PhaseStat::new();
static RUN_GC_SKIPPED: AtomicU64 = AtomicU64::new(0);

#[inline]
pub fn record_wait_layout(elapsed: Duration, timed_out: bool, aborted_for_input: bool) {
    if luna_enabled() {
        WAIT_LAYOUT.record(elapsed);
        if timed_out {
            WAIT_LAYOUT_TIMEOUTS.fetch_add(1, Ordering::Relaxed);
        }
        if aborted_for_input {
            WAIT_LAYOUT_ABORTED.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[inline]
pub fn record_local_storage_get(bytes: usize) {
    if luna_enabled() {
        LS_GETS.fetch_add(1, Ordering::Relaxed);
        LS_BYTES.fetch_add(bytes as u64, Ordering::Relaxed);
    }
}

#[inline]
pub fn record_local_storage_set(bytes: usize) {
    if luna_enabled() {
        LS_SETS.fetch_add(1, Ordering::Relaxed);
        LS_BYTES.fetch_add(bytes as u64, Ordering::Relaxed);
    }
}

/// `part_idx`: 0 = queue, 1 = songs, 2 = favorites, 3 = lists.
#[inline]
pub fn record_redux_part(part_idx: usize) {
    if luna_enabled() && part_idx < REDUX_PARTS.len() {
        REDUX_PARTS[part_idx].fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub fn record_redux_current_delta() {
    if luna_enabled() {
        REDUX_CURRENT_DELTA.fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub fn record_run_gc(elapsed: Duration) {
    if luna_enabled() {
        RUN_GC.record(elapsed);
    }
}

#[inline]
pub fn record_run_gc_skipped() {
    if luna_enabled() {
        RUN_GC_SKIPPED.fetch_add(1, Ordering::Relaxed);
    }
}

/// Snapshot and reset Luna-thread extra counters for `LoopStats::report()`.
pub(crate) fn take_luna_extra_summary() -> String {
    let (wlc, wltot, wlmax) = WAIT_LAYOUT.take();
    let wlto = WAIT_LAYOUT_TIMEOUTS.swap(0, Ordering::Relaxed);
    let wlab = WAIT_LAYOUT_ABORTED.swap(0, Ordering::Relaxed);
    let lsg = LS_GETS.swap(0, Ordering::Relaxed);
    let lss = LS_SETS.swap(0, Ordering::Relaxed);
    let lsb = LS_BYTES.swap(0, Ordering::Relaxed);
    let pq = REDUX_PARTS[0].swap(0, Ordering::Relaxed);
    let ps = REDUX_PARTS[1].swap(0, Ordering::Relaxed);
    let pf = REDUX_PARTS[2].swap(0, Ordering::Relaxed);
    let pl = REDUX_PARTS[3].swap(0, Ordering::Relaxed);
    let pd = REDUX_CURRENT_DELTA.swap(0, Ordering::Relaxed);
    let (gcc, gctot, gcmax) = RUN_GC.take();
    let gcskip = RUN_GC_SKIPPED.swap(0, Ordering::Relaxed);
    format!(
        "wait_layout {wlc} ({wltot:.1}ms, max {wlmax:.1}ms, to {wlto}, abort {wlab}); \
         ls get {lsg}/set {lss} ({:.1} kB); \
         redux parts q:{pq} s:{ps} f:{pf} l:{pl} cur:{pd}; \
         gc {gcc} ({gctot:.1}ms, max {gcmax:.1}ms, skip {gcskip})",
        lsb as f64 / 1024.0,
    )
}
