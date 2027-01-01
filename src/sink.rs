//! Audio output for local playback.
//!
//! the rodio sink panics if no output device is available. Release
//! builds abort on that panic. This sink opens the device when playback starts
//! and reports a device it cannot open through the UI, from the first write
//! (see `start`). Tidalfast can then remain available as a remote
//! until an output appears.
//!
//! fastframe-audio owns the device stream: it pauses with playback, so a
//! paused player costs no audio work (#636), follows the system's default
//! output and reopens after a failure. rodio's mixer and queue fill it.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering, fence};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use fastframe_audio::{Buffer, BufferSize, Maintained, OutputOptions, Reason, Render};
use rodio::Source;

use crate::resample::Resampler;

/// The output chain is stereo: every packet holds interleaved frames of a
/// left and a right sample.
pub const CHANNELS: usize = 2;
const NUM_CHANNELS: u16 = CHANNELS as u16;

/// The rate assumed before any music says otherwise: CD audio.
pub const DEFAULT_RATE: u32 = 44_100;

/// The rate the shared output device last opened at, 0 before it has: what
/// the music is converted to, for the account Settings gives of the output.
pub static SHARED_DEVICE_RATE: AtomicU32 = AtomicU32::new(0);

/// Interleaved stereo sound at the rate it was decoded at. The chain runs at
/// the music's own rate, so hi-res audio reaches the output untouched and
/// is converted at most once, to the device's rate, in [`RodioSink`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Packet {
    pub rate: u32,
    pub samples: Vec<f64>,
}

impl Packet {
    pub fn new(rate: u32, samples: Vec<f64>) -> Self {
        Self { rate, samples }
    }

    pub fn frames(&self) -> usize {
        self.samples.len() / CHANNELS
    }
}

/// Why an output could not take sound.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum OutputError {
    /// The device would not open.
    #[error("{0}")]
    Refused(String),
    /// There is no device open to write to.
    #[error("{0}")]
    NotConnected(String),
    /// The device failed while playing.
    #[error("{0}")]
    Write(String),
}

pub type OutputResult<T> = Result<T, OutputError>;

/// One stage of the output chain: the equalizer and limiter
/// ([`crate::processing::Processing`]) in front of the device ([`RodioSink`]). The
/// engine owns the chain on its own thread.
pub trait AudioSink {
    /// Sound is about to flow: open the device, or have it play again.
    fn start(&mut self) -> OutputResult<()>;
    /// Sound stops immediately (pause or abort): fade down quickly, discard
    /// unplayed queued audio, and let the device rest.
    fn stop(&mut self) -> OutputResult<()>;
    /// Natural end of audio (end of queue or non-gapless boundary): play out
    /// what is queued without fading it away, then let the device rest.
    fn drain(&mut self) -> OutputResult<()> {
        self.stop()
    }
    /// Queues a packet, blocking while the queue is full.
    fn write(&mut self, packet: Packet) -> OutputResult<()>;
    /// The rate the next packets come at, said before `start`, so an output
    /// that is about to open can ask its device for that rate and play the
    /// music without converting it.
    fn prefer_rate(&mut self, _rate: u32) {}
    /// The format of the track whose packets come next, said when it
    /// changes. Only the bit-perfect output, which opens the device at the
    /// track's own bit depth, needs it.
    fn track_format(&mut self, _format: &crate::tidal_engine::StreamFormat) {}
}

/// The gain the output applies after the equalizer: the volume slider.
pub trait Gain {
    fn gain(&self) -> f64;
}

/// Full gain, for chains whose volume is applied somewhere else.
pub struct Unity;

impl Gain for Unity {
    fn gain(&self) -> f64 {
        1.0
    }
}

/// The backend name Settings uses for this sink.
pub const NAME: &str = "rodio";

/// Told about output failures, with a message fit for the interface.
pub type ErrorHook = Arc<dyn Fn(String) + Send + Sync>;

/// Reported when the system has no audio output at all. The interface
/// recognises it and shows it in the user's language.
pub const NO_DEVICE: &str =
    "No audio output device was found. Connect or enable one, then press play again.";

/// Opens the output: the device by name, else the default, asking for a
/// sample rate and starting the volume ramp at `initial_volume`.
type Opener = fn(Option<&str>, u32, u32, f32, &AudioControl) -> Result<Output, OpenError>;

/// Maximum queued rodio chunks before `write` blocks, about 200 ms of audio.
const QUEUE_LIMIT: usize = 12;

/// How much of a full queue rodio plays before `write` is woken to top it
/// up. the engine's packets hold 4 to 13 ms of sound, so polling every 10 ms
/// (or waking for every packet) kept the decoder thread awake about 100
/// times a second; this wakes it about 30 times.
const REFILL: Duration = Duration::from_millis(20);

/// Longest `write` waits for rodio before it looks at the device again: a
/// stream that has failed or stopped playing finishes no chunk to wake it.
const QUEUE_WAIT: Duration = Duration::from_millis(50);

/// Maximum time `drain` waits for the queue to play out.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);
/// The longest the music queued before a change of rate is given to play out
/// before the stream moves to the new rate.
const FOLLOW_TIMEOUT: Duration = Duration::from_secs(15);

/// Length of each side of an interrupted-track fade.
const INTERRUPT_FADE: Duration = Duration::from_millis(20);

/// The longest a seek waits for that fade: a device that has stopped asking
/// for sound never finishes it.
const SEEK_FADE_WAIT: Duration = Duration::from_millis(150);

/// How long Play takes to come up, and Pause and Stop to go down.
const TRANSPORT_FADE: Duration = Duration::from_millis(50);

/// Smooths slider and mute changes at the device's sample rate.
const VOLUME_RAMP: Duration = Duration::from_millis(30);

/// Default Windows device buffer length in milliseconds.
///
/// Small platform defaults can click under load (#88). A 100 ms buffer avoids
/// these underruns while keeping controls responsive.
pub const DEFAULT_BUFFER_MS: u32 = 100;

/// Allowed Windows device buffer range. Lower values can click; higher values
/// delay playback controls.
pub const BUFFER_MS_RANGE: std::ops::RangeInclusive<u32> = 20..=500;

/// A decoder transition the output follows, whichever engine reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputEvent {
    /// A loaded track started.
    TrackChanged,
    /// The decoder moved to a new position.
    Seeked,
    /// Playback stopped.
    Stopped,
}

/// Coordinates an explicit track replacement with the audio thread.
///
/// the engine deliberately leaves a gapless sink running between tracks. That
/// is right when one track reaches its end, but an explicit skip otherwise
/// leaves the old queued audio in front of the replacement. The old signal is
/// faded on rodio's output thread before its queue is discarded; writes stay
/// gated until the engine reports that the replacement track is loaded.
/// A confirmed seek also discards queued audio, without gating packets from
/// the decoder that has already moved to the requested position.
pub struct AudioControl {
    target: Mutex<AudioTarget>,
    waiting_for_track: AtomicBool,
    reset_output: AtomicBool,
    reset_processing: AtomicBool,
    drain_on_stop: AtomicBool,
    /// How long ago the sample being handed over now will be heard, in
    /// microseconds: what the output has queued plus the device's latency.
    output_delay_us: AtomicU64,
}

#[derive(Default)]
struct AudioTarget {
    sink: Weak<rodio::Sink>,
    envelope: Option<Arc<Envelope>>,
    exclusive_interrupt: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl AudioControl {
    pub fn new(_buffer_ms: u32) -> Arc<Self> {
        Arc::new(Self {
            target: Mutex::new(AudioTarget::default()),
            waiting_for_track: AtomicBool::new(false),
            reset_output: AtomicBool::new(false),
            reset_processing: AtomicBool::new(false),
            drain_on_stop: AtomicBool::new(false),
            output_delay_us: AtomicU64::new(0),
        })
    }

    /// Marks the next `stop` as a natural drain so wrappers that delegate
    /// `drain` through `stop` still let the underlying sink play out its queue.
    pub(crate) fn mark_drain(&self) {
        self.drain_on_stop.store(true, Ordering::SeqCst);
    }

    pub(crate) fn clear_drain(&self) {
        self.drain_on_stop.store(false, Ordering::SeqCst);
    }

    pub(crate) fn take_drain(&self) -> bool {
        self.drain_on_stop.swap(false, Ordering::SeqCst)
    }

    /// Requests the EQ and limiter stage to reset its filter and look-ahead
    /// state on the next packet without replacing the output sink envelope.
    pub(crate) fn reset_processing(&self) {
        self.reset_processing.store(true, Ordering::SeqCst);
    }

    /// The sinks say how long a sample they were just given waits before the
    /// device plays it.
    pub(crate) fn set_output_delay(&self, delay: Duration) {
        let micros = u64::try_from(delay.as_micros()).unwrap_or(u64::MAX);
        self.output_delay_us.store(micros, Ordering::Relaxed);
    }

    /// How long the sound handed to the output last waited to be heard: the
    /// decoder's position runs this far ahead of the speakers.
    pub fn output_delay(&self) -> Duration {
        Duration::from_micros(self.output_delay_us.load(Ordering::Relaxed))
    }

    /// Follows confirmed decoder transitions, including seeks requested by
    /// another client. Natural track changes retain gapless audio.
    pub(crate) fn handle_event(&self, event: OutputEvent) {
        match event {
            OutputEvent::TrackChanged => self.track_changed(),
            OutputEvent::Seeked => {
                let (sink, envelope, exclusive_interrupt) = {
                    let target = self.target.lock().unwrap_or_else(PoisonError::into_inner);
                    (
                        target.sink.upgrade(),
                        target.envelope.clone(),
                        target.exclusive_interrupt.clone(),
                    )
                };
                if let Some(flush) = exclusive_interrupt {
                    flush();
                }
                if let Some(sink) = sink {
                    // Cut off mid wave the old sound would click: take it
                    // down first, then discard it.
                    if let Some(envelope) = envelope
                        && !sink.empty()
                        && !sink.is_paused()
                    {
                        envelope.fade_out();
                        let deadline = Instant::now() + SEEK_FADE_WAIT;
                        while !envelope.silent() && !sink.empty() && Instant::now() < deadline {
                            thread::sleep(Duration::from_millis(1));
                        }
                    }
                    sink.stop();
                }
                self.clear_drain();
                self.reset_output.store(true, Ordering::SeqCst);
                self.reset_processing.store(true, Ordering::SeqCst);
                self.set_output_delay(Duration::ZERO);
                // Previous can rewind the current track after interrupting
                // it. Release that gate, but never close it for a seek:
                // the decoder is already sending audio from the new position.
                self.track_changed();
            }
            OutputEvent::Stopped => self.stopped(),
        }
    }

    /// Starts fading out the current output before a user-requested track
    /// change without blocking the caller, so the engine begins fetching the
    /// replacement track immediately while the old signal fades down.
    /// Repeated skips share the same handoff.
    pub fn interrupt(&self) {
        if self.waiting_for_track.swap(true, Ordering::SeqCst) {
            return;
        }
        let (envelope, exclusive_interrupt) = {
            let target = self.target.lock().unwrap_or_else(PoisonError::into_inner);
            (target.envelope.clone(), target.exclusive_interrupt.clone())
        };
        if let Some(flush) = exclusive_interrupt {
            flush();
        }
        if let Some(envelope) = envelope {
            envelope.fade_out();
        }
        self.clear_drain();
        self.reset_output.store(true, Ordering::SeqCst);
        self.reset_processing.store(true, Ordering::SeqCst);
        self.set_output_delay(Duration::ZERO);
    }

    /// Opens the write gate once the engine has left the old decoder behind.
    pub fn track_changed(&self) {
        self.waiting_for_track.store(false, Ordering::SeqCst);
    }

    /// Releases the gate if the requested replacement stopped instead.
    pub fn stopped(&self) {
        self.waiting_for_track.store(false, Ordering::SeqCst);
    }

    pub(crate) fn waiting_for_track(&self) -> bool {
        self.waiting_for_track.load(Ordering::SeqCst)
    }

    /// The processing wrapper owns a separate reset from the output queue.
    /// Keep it pending while old decoder packets are still being discarded.
    pub(crate) fn take_processing_reset(&self) -> bool {
        !self.waiting_for_track() && self.reset_processing.swap(false, Ordering::SeqCst)
    }

    fn take_reset(&self) -> bool {
        self.reset_output.swap(false, Ordering::SeqCst)
    }

    fn register(&self, sink: &Arc<rodio::Sink>, envelope: Arc<Envelope>) {
        let mut target = self.target.lock().unwrap_or_else(PoisonError::into_inner);
        target.sink = Arc::downgrade(sink);
        target.envelope = Some(envelope);
    }

    /// Registers a hook for an exclusive output so skips and confirmed seeks
    /// flush its ring buffer and wake any blocked writer immediately.
    pub(crate) fn register_exclusive(&self, hook: Arc<dyn Fn() + Send + Sync>) {
        let mut target = self.target.lock().unwrap_or_else(PoisonError::into_inner);
        target.exclusive_interrupt = Some(hook);
    }

    pub(crate) fn clear_exclusive(&self) {
        let mut target = self.target.lock().unwrap_or_else(PoisonError::into_inner);
        target.exclusive_interrupt = None;
    }
}

/// Frames handed to rodio, and frames it has finished with.
/// The difference is what is still queued.
struct Queued {
    appended: AtomicU64,
    consumed: AtomicU64,
    /// While `write` waits for room, the queued level at or below which it
    /// is woken; zero while nothing waits.
    wake_at: AtomicU64,
}

impl Queued {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            appended: AtomicU64::new(0),
            consumed: AtomicU64::new(0),
            wake_at: AtomicU64::new(0),
        })
    }

    /// Frames handed over and not yet played.
    fn frames(&self) -> u64 {
        self.appended
            .load(Ordering::Relaxed)
            .saturating_sub(self.consumed.load(Ordering::Relaxed))
    }

    /// Sleeps the writer until rodio has played `refill` frames of what is
    /// queued, or `QUEUE_WAIT` has passed.
    fn wait_for_room(&self, refill: u64) {
        let wake_at = self.frames().saturating_sub(refill).max(1);
        self.wake_at.store(wake_at, Ordering::Relaxed);
        // Pairs with the fence in `drained`: either the chunk that reaches
        // the level sees it, or this sees that chunk already gone.
        fence(Ordering::SeqCst);
        if self.frames() > wake_at {
            thread::park_timeout(QUEUE_WAIT);
        }
        self.wake_at.store(0, Ordering::Relaxed);
    }

    /// rodio has finished with a chunk: wakes `writer` once the queue has
    /// drained to the level it waits for, and only then.
    fn drained(&self, writer: &thread::Thread) {
        fence(Ordering::SeqCst);
        let wake_at = self.wake_at.load(Ordering::Relaxed);
        if wake_at != 0
            && self.frames() <= wake_at
            && self
                .wake_at
                .compare_exchange(wake_at, 0, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        {
            writer.unpark();
        }
    }
}

/// The range a level moves over, as a fixed point fraction of full gain.
const SCALE: u32 = 1 << 24;

/// A sample-clocked gain shared by every chunk in one rodio queue.
struct Envelope {
    level: AtomicU32,
    target: AtomicU32,
    /// How far `level` moves each frame. Set per fade, so a ramp can be cut
    /// to fit the sound that is left to carry it.
    step: AtomicU32,
    /// The step for this envelope's nominal length, and its slowest.
    full_step: u32,
}

impl Envelope {
    /// Resting fully open, for a signal that is already sounding.
    fn open(sample_rate: u32, length: Duration) -> Arc<Self> {
        Self::at(sample_rate, length, SCALE)
    }

    /// Resting closed, and staying there until something raises it.
    fn closed(sample_rate: u32, length: Duration) -> Arc<Self> {
        Self::at(sample_rate, length, 0)
    }

    /// Closed, and already on its way up.
    fn rising(sample_rate: u32, length: Duration) -> Arc<Self> {
        let envelope = Self::closed(sample_rate, length);
        envelope.fade_in();
        envelope
    }

    fn at(sample_rate: u32, length: Duration, level: u32) -> Arc<Self> {
        let full_step = step_over(fade_frames(sample_rate, length));
        Arc::new(Self {
            level: AtomicU32::new(level),
            target: AtomicU32::new(level),
            step: AtomicU32::new(full_step),
            full_step,
        })
    }

    fn fade_in(&self) {
        self.step.store(self.full_step, Ordering::Relaxed);
        self.target.store(SCALE, Ordering::Relaxed);
    }

    fn fade_out(&self) {
        self.step.store(self.full_step, Ordering::Relaxed);
        self.target.store(0, Ordering::Relaxed);
    }

    /// Fades out over `frames` of sound, or the nominal length if that is
    /// shorter.
    fn fade_out_over(&self, frames: u64) {
        let frames = frames.clamp(1, u64::from(u32::MAX)) as u32;
        self.step
            .store(step_over(frames).max(self.full_step), Ordering::Relaxed);
        self.target.store(0, Ordering::Relaxed);
    }

    /// Puts the envelope at silence at once, wherever its ramp had reached.
    /// Callers use this once the sound has stopped and there is no longer
    /// anything for a ramp to ride.
    fn close(&self) {
        self.step.store(self.full_step, Ordering::Relaxed);
        self.target.store(0, Ordering::Relaxed);
        self.level.store(0, Ordering::Relaxed);
    }

    fn silent(&self) -> bool {
        self.level.load(Ordering::Relaxed) == 0
    }

    /// Returns this frame's gain, then moves one frame toward the target.
    fn next_gain(&self) -> f32 {
        let level = self.level.load(Ordering::Relaxed);
        let target = self.target.load(Ordering::Relaxed);
        if level != target {
            let step = self.step.load(Ordering::Relaxed);
            let next = if level < target {
                level.saturating_add(step).min(target)
            } else {
                level.saturating_sub(step).max(target)
            };
            self.level.store(next, Ordering::Relaxed);
        }
        level as f32 / SCALE as f32
    }
}

/// The per-frame movement that crosses the whole range in `frames`.
fn step_over(frames: u32) -> u32 {
    SCALE.div_ceil(frames.max(1)).max(1)
}

fn fade_frames(sample_rate: u32, length: Duration) -> u32 {
    (u64::from(sample_rate) * length.as_millis() as u64 / 1_000).max(1) as u32
}

/// Frames consumed per atomic flush to [`Queued::consumed`]. Cuts per-frame
/// atomic RMWs by 256x while keeping `output_delay` accurate within ~5.8 ms
/// at 44.1 kHz (and exact whenever a chunk finishes or is dropped).
const CONSUMED_BATCH: u32 = 256;

/// Applies the shared interruption envelope on rodio's output thread, so it
/// can smooth audio that was already queued when the user changes track.
struct TransitionSource {
    inner: rodio::buffer::SamplesBuffer,
    /// Smooths a track the listener replaced part way through.
    interrupt: Arc<Envelope>,
    /// Carries Play and Pause.
    transport: Arc<Envelope>,
    /// The count this chunk's frames belong to.
    queued: Arc<Queued>,
    /// Frames of this chunk not yet handed on.
    remaining: u32,
    /// Consumed frames accumulated locally before flushing to `queued`.
    consumed_batch: u32,
    channel: usize,
    gain: f32,
    /// The thread that queued this chunk, which may be waiting in `write`
    /// for room.
    writer: thread::Thread,
}

impl TransitionSource {
    fn new(
        inner: rodio::buffer::SamplesBuffer,
        interrupt: Arc<Envelope>,
        transport: Arc<Envelope>,
        queued: Arc<Queued>,
        frames: u32,
    ) -> Self {
        Self {
            inner,
            interrupt,
            transport,
            queued,
            remaining: frames,
            consumed_batch: 0,
            channel: 0,
            gain: 1.0,
            writer: thread::current(),
        }
    }

    fn flush_consumed(&mut self) {
        if self.consumed_batch > 0 {
            let batch = std::mem::take(&mut self.consumed_batch);
            self.queued
                .consumed
                .fetch_add(u64::from(batch), Ordering::Relaxed);
        }
    }
}

impl Drop for TransitionSource {
    /// rodio drops whole sources on `stop`, which every track change does, so
    /// a chunk can end without being played. Settling up here is what stops
    /// the count drifting away from the queue it is meant to describe.
    ///
    /// rodio drops a chunk once it has taken it out of the sink's count, so
    /// this is also where a writer waiting for room learns of it.
    fn drop(&mut self) {
        let settle = u64::from(self.consumed_batch) + u64::from(self.remaining);
        self.consumed_batch = 0;
        self.remaining = 0;
        if settle > 0 {
            self.queued.consumed.fetch_add(settle, Ordering::Relaxed);
        }
        self.queued.drained(&self.writer);
    }
}

impl Iterator for TransitionSource {
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {
        let Some(sample) = self.inner.next() else {
            self.flush_consumed();
            return None;
        };
        if self.channel == 0 {
            // Both step every frame. They are independent ramps that happen
            // to share a signal, so a skip during a pause rides them at once.
            self.gain = self.interrupt.next_gain() * self.transport.next_gain();
            if self.remaining > 0 {
                self.remaining -= 1;
                self.consumed_batch += 1;
                if self.consumed_batch >= CONSUMED_BATCH {
                    self.flush_consumed();
                }
            }
        }
        self.channel = (self.channel + 1) % NUM_CHANNELS as usize;
        Some(sample * self.gain)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl Source for TransitionSource {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
    }

    fn channels(&self) -> rodio::ChannelCount {
        self.inner.channels()
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
}

pub struct RodioSink {
    /// The output device name from Settings; `None` means the default.
    device: Option<String>,
    output: Option<Output>,
    on_error: ErrorHook,
    /// Player volume, applied at output so changes affect queued audio.
    volume: Box<dyn Gain + Send>,
    applied_volume: f32,
    /// The music's rate: what the device is asked for when it opens.
    rate: u32,
    /// Rates the device was asked for and did not give, so Tidalfast's own
    /// converter handles those instead of reopening at every track change.
    refused: Vec<u32>,
    /// How much sound to ask the device to hold, in milliseconds. Taken
    /// when the stream opens, so a change lands with the next restart.
    buffer_ms: u32,
    control: Arc<AudioControl>,
    open: Opener,
}

struct Output {
    device: fastframe_audio::Output<MixerRender>,
    volume: Arc<AtomicU32>,
    /// Where a mixer made for a new stream format waits for this thread.
    made: MixerSlot,
    mixer: rodio::mixer::Mixer,
    sink: Arc<rodio::Sink>,
    /// The rate the mixer runs at, and the converter to it from the rate
    /// the music arrives at, when they differ.
    sample_rate: u32,
    resampler: Option<(u32, Resampler)>,
    /// The rate this device was asked for when it opened.
    asked: u32,
    envelope: Arc<Envelope>,
    /// The Play and Pause ramp, kept across track changes so a skip during a
    /// fade does not snap the level back.
    transport: Arc<Envelope>,
    /// How much sound is queued, so Pause can cut its ramp to fit.
    queued: Arc<Queued>,
    /// Whether this track has supplied audio since its last stop.
    fed: bool,
    last_write: Option<Instant>,
}

/// What [`Output::run`] observed while maintaining the device stream.
struct RunOutcome {
    /// The mixer queue was replaced and needs the player volume applied again.
    replaced: bool,
    /// The system default output switched to another device.
    default_changed: bool,
}

/// Whether a reopen reason means a different output device may now be active,
/// so sample rates refused by the previous device should be retried.
fn clears_refused(reason: Reason) -> bool {
    matches!(reason, Reason::DefaultChanged)
}

impl Output {
    fn failed(&self) -> bool {
        self.device.failed()
    }

    /// Plays from `mixer`, made for the format the device now runs at, with
    /// a fresh queue and ramps measured at its rate.
    fn attach(&mut self, (mixer, sample_rate): MadeMixer, control: &AudioControl) {
        let sink = Arc::new(rodio::Sink::connect_new(&mixer));
        let envelope = Envelope::open(sample_rate, INTERRUPT_FADE);
        control.register(&sink, Arc::clone(&envelope));
        SHARED_DEVICE_RATE.store(sample_rate, Ordering::Relaxed);
        self.resampler = None;
        self.mixer = mixer;
        self.sink = sink;
        self.sample_rate = sample_rate;
        self.envelope = envelope;
        // The first sound has silence to come up from instead of a hard edge.
        self.transport = Envelope::closed(sample_rate, TRANSPORT_FADE);
        self.queued = Queued::new();
        self.fed = false;
        self.last_write = None;
    }

    /// Has the device ask for sound, reopening it if it failed, moved to a
    /// new default output, stopped playing, or was let go after a long
    /// pause.
    fn run(&mut self, control: &AudioControl) -> Result<RunOutcome, OpenError> {
        self.device.resume();
        for error in self.device.take_errors() {
            if error.is_fatal() {
                log::error!("audio stream error: {error}");
            } else {
                log::warn!("audio stream error: {error}");
            }
        }
        let mut default_changed = false;
        match self.device.maintain() {
            Maintained::Reopened {
                device,
                sample_rate,
                reason,
                ..
            } => {
                default_changed = clears_refused(reason);
                match reason {
                    // A stream can stop asking for sound without reporting an
                    // error, and then nothing would ever make room (#731).
                    Reason::Stalled => log::warn!(
                        "the audio output stopped playing; opened it again: {device} at {sample_rate} Hz"
                    ),
                    Reason::Failed | Reason::DefaultChanged | Reason::Resumed => {
                        log::info!(
                            "audio output reopened ({reason:?}): {device} at {sample_rate} Hz"
                        )
                    }
                }
            }
            Maintained::Failed(error) => return Err(error.into()),
            Maintained::Unchanged | Maintained::Released => {}
        }
        let made = self
            .made
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some(mixer) = made else {
            return Ok(RunOutcome {
                replaced: false,
                default_changed,
            });
        };
        self.attach(mixer, control);
        Ok(RunOutcome {
            replaced: true,
            default_changed,
        })
    }
}

impl Output {
    /// `samples` at the mixer's rate: passed through when the music
    /// already runs at it, converted once otherwise. The converter keeps
    /// its history from packet to packet, and starts afresh for music at
    /// another rate.
    fn at_device_rate(&mut self, rate: u32, samples: Vec<f32>) -> Vec<f32> {
        convert(&mut self.resampler, rate, self.sample_rate, samples)
    }
}

/// `samples` from `rate` to `device_rate`, through `resampler`, which is
/// made, kept or dropped to suit.
fn convert(
    resampler: &mut Option<(u32, Resampler)>,
    rate: u32,
    device_rate: u32,
    samples: Vec<f32>,
) -> Vec<f32> {
    if rate == device_rate || rate == 0 {
        *resampler = None;
        return samples;
    }
    if resampler.as_ref().is_none_or(|(from, _)| *from != rate) {
        log::info!("the output runs at {device_rate} Hz; the music is converted from {rate} Hz");
        *resampler = Resampler::new(rate, device_rate, CHANNELS).map(|made| (rate, made));
    }
    match resampler {
        Some((_, resampler)) => resampler.process(&samples),
        None => samples,
    }
}

/// A mixer and the rate it runs at.
type MadeMixer = (rodio::mixer::Mixer, u32);

type MixerSlot = Arc<Mutex<Option<MadeMixer>>>;

/// A linear gain ramp, shared by every channel of an output frame.
#[derive(Default)]
struct VolumeRamp {
    current: f32,
    target: f32,
    remaining: u32,
    sample_rate: u32,
}

impl VolumeRamp {
    /// Starts already settled at `gain` so opening or reopening a stream does
    /// not square a 0-to-volume ramp on top of the transport fade-in envelope.
    fn at(gain: f32) -> Self {
        Self {
            current: gain,
            target: gain,
            remaining: 0,
            sample_rate: 0,
        }
    }

    fn next_gain(&mut self, target: f32, sample_rate: u32) -> f32 {
        if target != self.target || sample_rate != self.sample_rate {
            self.target = target;
            self.sample_rate = sample_rate;
            self.remaining = if target == self.current {
                0
            } else {
                fade_frames(sample_rate, VOLUME_RAMP)
            };
        }
        let gain = self.current;
        if self.remaining > 0 {
            self.current += (self.target - self.current) / self.remaining as f32;
            self.remaining -= 1;
            if self.remaining == 0 {
                self.current = self.target;
            }
        }
        gain
    }
}

/// Fills the device from rodio's mixer, or with silence before there is one.
///
/// fastframe-audio configures it on the sink's thread whenever it opens a
/// stream. A stream in the format the mixer already has keeps it, so a
/// reopen on another device carries on from the same sample; another rate or
/// channel count gets a new mixer, which waits in `made` for the sink.
struct MixerRender {
    volume: Arc<AtomicU32>,
    ramp: VolumeRamp,
    source: Option<rodio::mixer::MixerSource>,
    format: (u32, u16),
    made: MixerSlot,
}

impl Render for MixerRender {
    fn configure(&mut self, sample_rate: u32, channels: u16) {
        if self.source.is_some() && self.format == (sample_rate, channels) {
            return;
        }
        let (mixer, source) = rodio::mixer::mixer(
            channels as rodio::ChannelCount,
            sample_rate as rodio::SampleRate,
        );
        self.source = Some(source);
        self.format = (sample_rate, channels);
        *self.made.lock().unwrap_or_else(PoisonError::into_inner) = Some((mixer, sample_rate));
    }

    fn render(&mut self, out: &mut [f32]) {
        match &mut self.source {
            Some(source) => {
                let target = f32::from_bits(self.volume.load(Ordering::Relaxed));
                // Luna plugins' analysers read the frames before the volume.
                let tap = crate::audio_tap::armed();
                for frame in out.chunks_mut(usize::from(self.format.1).max(1)) {
                    let gain = self.ramp.next_gain(target, self.format.0);
                    if tap {
                        for sample in frame.iter_mut() {
                            *sample = source.next().unwrap_or(0.0);
                        }
                        crate::audio_tap::push(frame, self.format.0);
                        for sample in frame {
                            *sample *= gain;
                        }
                    } else {
                        for sample in frame {
                            *sample = source.next().unwrap_or(0.0) * gain;
                        }
                    }
                }
            }
            None => out.fill(0.0),
        }
    }
}

impl RodioSink {
    pub fn new(
        device: Option<String>,
        on_error: ErrorHook,
        volume: Box<dyn Gain + Send>,
        buffer_ms: u32,
        control: Arc<AudioControl>,
    ) -> Self {
        Self {
            device,
            output: None,
            on_error,
            volume,
            applied_volume: -1.0,
            rate: DEFAULT_RATE,
            refused: Vec::new(),
            buffer_ms,
            control,
            open: open_output,
        }
    }

    fn apply_volume(&mut self) {
        let factor = self.volume.gain() as f32;
        if let Some(output) = &self.output
            && factor != self.applied_volume
        {
            output.volume.store(factor.to_bits(), Ordering::Relaxed);
            self.applied_volume = factor;
        }
    }

    /// Opens the output if it is not open, and has it ask for sound.
    fn open_if_needed(&mut self) -> Result<(), OpenError> {
        match &mut self.output {
            Some(output) => {
                let outcome = output.run(&self.control)?;
                if outcome.default_changed {
                    self.refused.clear();
                }
                if outcome.replaced {
                    self.applied_volume = -1.0;
                }
            }
            None => {
                let asked = rate_to_ask(crate::resample::system(), self.rate);
                let initial_volume = self.volume.gain() as f32;
                let output = (self.open)(
                    self.device.as_deref(),
                    self.buffer_ms,
                    asked,
                    initial_volume,
                    &self.control,
                )?;
                if let Some(rate) = refused_rate(asked, output.sample_rate)
                    && !self.refused.contains(&rate)
                {
                    log::info!(
                        "the device does not take {rate} Hz; the music is converted by Tidalfast"
                    );
                    self.refused.push(rate);
                }
                self.output = Some(output);
                self.applied_volume = initial_volume;
            }
        }
        Ok(())
    }

    /// With the system converting, moves to a stream at the rate of music
    /// that now arrives at another one, so the OS does the conversion as it
    /// does for the TIDAL app. The music already queued plays out first, so
    /// a gapless change of rate has no cut; a stream that does not take the
    /// rate is remembered, and the music is converted here instead.
    fn follow_rate(&mut self, rate: u32) -> Result<(), OpenError> {
        let Some(output) = &mut self.output else {
            return Ok(());
        };
        if !should_follow(
            crate::resample::system(),
            rate,
            output.sample_rate,
            &self.refused,
        ) {
            return Ok(());
        }
        log::info!(
            "reopening the audio output for {rate} Hz music (it runs at {} Hz)",
            output.sample_rate
        );
        let deadline = Instant::now() + FOLLOW_TIMEOUT;
        while !output.sink.empty()
            && !output.sink.is_paused()
            && !output.failed()
            && Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(10));
        }
        // What the device itself still holds.
        thread::sleep(output.device.clock().latency());
        self.output = None;
        self.rate = rate;
        self.open_if_needed()
    }

    /// As `open_if_needed`, reporting a failure to the interface.
    fn ensure_open(&mut self) -> OutputResult<()> {
        self.open_if_needed().map_err(|error| {
            let message = error.to_string();
            log::error!("{message}");
            (self.on_error)(message.clone());
            OutputError::Refused(message)
        })
    }

    /// Lets a quiet device go when the music now runs at a rate it was not
    /// asked for, so this start opens it at that rate and nothing is
    /// converted. A device that gave another rate than asked is asked once
    /// per rate, not at every Play.
    fn reopen_for_rate(&mut self) {
        if let Some(output) = &self.output
            && should_reopen_for_rate(
                crate::resample::system(),
                self.rate,
                output.asked,
                output.sample_rate,
                &self.refused,
            )
            && output.device.is_paused()
            && output.sink.empty()
        {
            log::info!(
                "reopening the audio output for {} Hz music (it runs at {} Hz)",
                self.rate,
                output.sample_rate
            );
            self.output = None;
        }
    }
}

impl AudioSink for RodioSink {
    fn prefer_rate(&mut self, rate: u32) {
        if rate > 0 {
            self.rate = rate;
        }
    }

    /// Never fails: an output that cannot open is reported by the first
    /// `write` instead (#623).
    ///
    /// the engine starts the sink from inside its playing loop and, when
    /// `start` fails, pauses and then carries on as if it were still
    /// playing. It finds itself paused, calls that an invalid state and
    /// exits the process. A failed `write` pauses too, but at a point
    /// where the engine expects it, so playback stops with a message and
    /// the app stays up as a remote.
    fn start(&mut self) -> OutputResult<()> {
        take_precedence();
        self.reopen_for_rate();
        if let Err(error) = self.open_if_needed() {
            log::debug!("audio output not open at start: {error}");
            return Ok(());
        }
        self.apply_volume();
        if let Some(output) = &mut self.output {
            output.transport.fade_in();
            output.sink.play();
        }
        Ok(())
    }

    /// Never fails: the engine exits the process when a sink cannot stop.
    fn stop(&mut self) -> OutputResult<()> {
        if self.control.take_drain() {
            return self.drain();
        }
        // Nothing waits to be heard once this is done: Play starts from an
        // empty queue, so the lyrics must not wait for the old one.
        self.control.set_output_delay(Duration::ZERO);
        if let Some(output) = &mut self.output {
            // Pause or abort: wait only for the short 50 ms fade-out instead
            // of playing silence through the remaining queued packets, then
            // discard unplayed audio cleanly.
            if !output.sink.empty() && !output.failed() && !output.device.is_paused() {
                output.transport.fade_out_over(output.queued.frames());
                let wait = Duration::from_millis(u64::from(self.buffer_ms))
                    .saturating_add(TRANSPORT_FADE * 2);
                let deadline = Instant::now() + wait;
                while !output.transport.silent()
                    && !output.sink.empty()
                    && !output.failed()
                    && Instant::now() < deadline
                {
                    thread::sleep(Duration::from_millis(1));
                }
            }
            // Permanently silence the old transport envelope so discarded
            // sources on the old sink can never sound on resume.
            output.transport.close();
            output.sink.stop();
            // With the queue silenced, the device can stop asking for sound
            // until Play: a paused app costs no audio work (#636).
            output.device.pause();
            let sink = Arc::new(rodio::Sink::connect_new(&output.mixer));
            let envelope = Envelope::open(output.sample_rate, INTERRUPT_FADE);
            self.control.register(&sink, Arc::clone(&envelope));
            output.sink = sink;
            output.envelope = envelope;
            output.transport = Envelope::closed(output.sample_rate, TRANSPORT_FADE);
            output.queued = Queued::new();
            output.resampler = None;
            output.fed = false;
            output.last_write = None;
        }
        Ok(())
    }

    /// Plays out queued audio without fading it away, then pauses the device.
    fn drain(&mut self) -> OutputResult<()> {
        let _ = self.control.take_drain();
        self.control.set_output_delay(Duration::ZERO);
        if let Some(output) = &mut self.output {
            let deadline = Instant::now() + DRAIN_TIMEOUT;
            while !output.sink.empty()
                && !output.sink.is_paused()
                && !output.failed()
                && Instant::now() < deadline
            {
                thread::sleep(Duration::from_millis(10));
            }
            if output.fed && !output.failed() && !output.device.is_paused() {
                let remaining = deadline.saturating_duration_since(Instant::now());
                let latency = output.device.clock().latency().min(remaining);
                if !latency.is_zero() {
                    thread::sleep(latency);
                }
            }
            output.sink.pause();
            output.device.pause();
            output.transport.close();
            output.fed = false;
            output.last_write = None;
        }
        Ok(())
    }

    fn write(&mut self, packet: Packet) -> OutputResult<()> {
        let rate = if packet.rate == 0 {
            DEFAULT_RATE
        } else {
            packet.rate
        };
        let samples = packet.samples;
        if self.control.waiting_for_track() {
            // Muting must not remove decoder backpressure. Otherwise cached
            // audio races to EndOfTrack while Connect is still handling the
            // replacement load, and that old event can skip the chosen song.
            // Pace one discarded packet, then let the engine process commands.
            let frames = samples.len() / CHANNELS;
            thread::sleep(Duration::from_secs_f64(frames as f64 / f64::from(rate)));
            return Ok(());
        }
        // A device that opens here, for sound arriving without a Play
        // first, still asks for the music's rate.
        if self.output.is_none() {
            self.rate = rate;
        }
        let samples: Vec<f32> = samples.into_iter().map(|sample| sample as f32).collect();
        // Sound arriving without a Play first still has a device to go to.
        self.ensure_open()?;
        if self.control.take_reset()
            && let Some(output) = &mut self.output
        {
            if !output.envelope.silent()
                && !output.sink.empty()
                && !output.failed()
                && !output.device.is_paused()
            {
                let wait = Duration::from_millis(u64::from(self.buffer_ms))
                    .saturating_add(INTERRUPT_FADE * 2);
                let deadline = Instant::now() + wait;
                while !output.envelope.silent()
                    && !output.sink.empty()
                    && !output.failed()
                    && Instant::now() < deadline
                {
                    thread::sleep(Duration::from_millis(1));
                }
            }
            output.envelope.close();
            output.sink.stop();
            let sink = Arc::new(rodio::Sink::connect_new(&output.mixer));
            let envelope = Envelope::rising(output.sample_rate, INTERRUPT_FADE);
            self.control.register(&sink, Arc::clone(&envelope));
            output.sink = sink;
            output.envelope = envelope;
            output.queued = Queued::new();
            output.resampler = None;
            output.fed = false;
            output.last_write = None;
            self.applied_volume = -1.0;
        }
        if self
            .output
            .as_ref()
            .is_some_and(|output| output.sample_rate != rate)
        {
            let followed = self.follow_rate(rate);
            if let Err(error) = followed {
                let message = error.to_string();
                log::error!("{message}");
                (self.on_error)(message.clone());
                return Err(OutputError::Refused(message));
            }
            self.applied_volume = -1.0;
        }
        self.apply_volume();
        let Some(output) = &mut self.output else {
            return Err(OutputError::NotConnected(
                "the audio output is not open".into(),
            ));
        };
        let samples = output.at_device_rate(rate, samples);
        let now = Instant::now();
        if output.fed && output.sink.empty() && !output.sink.is_paused() {
            let late_ms = output
                .last_write
                .map(|last| now.duration_since(last).as_millis())
                .unwrap_or(0);
            log::warn!("audio queue ran dry; next packet arrived after {late_ms} ms");
        }
        output.transport.fade_in();
        let frames = (samples.len() / NUM_CHANNELS as usize) as u32;
        let source = rodio::buffer::SamplesBuffer::new(
            NUM_CHANNELS as rodio::ChannelCount,
            output.sample_rate as rodio::SampleRate,
            samples,
        );
        // What is queued, then the device's own buffer, before this
        // starts to be heard.
        let queued = Duration::from_secs_f64(
            output.queued.frames() as f64 / f64::from(output.sample_rate.max(1)),
        );
        self.control
            .set_output_delay(queued + output.device.clock().latency());
        output
            .queued
            .appended
            .fetch_add(u64::from(frames), Ordering::Relaxed);
        output.sink.append(TransitionSource::new(
            source,
            Arc::clone(&output.envelope),
            Arc::clone(&output.transport),
            Arc::clone(&output.queued),
            frames,
        ));
        output.fed = true;
        output.last_write = Some(now);
        // Let rodio drain a little; without this the whole track would be
        // decoded into memory at once. A full queue sleeps until rodio has
        // played `REFILL` of it, then is topped up in one go.
        let refill = u64::from(output.sample_rate) * REFILL.as_millis() as u64 / 1_000;
        while output.sink.len() > QUEUE_LIMIT {
            // Headphones that connect, a new default output, a device that
            // went away or a stream that stopped asking for sound: the
            // output moves to the one to use now and the music carries on.
            // Only an output that will not open stops it.
            match output.run(&self.control) {
                Ok(outcome) if !output.failed() => {
                    if outcome.default_changed {
                        self.refused.clear();
                    }
                    if outcome.replaced {
                        self.applied_volume = -1.0;
                    }
                }
                Ok(_) | Err(_) => {
                    let message = "The audio output stopped working".to_string();
                    (self.on_error)(message.clone());
                    return Err(OutputError::Write(message));
                }
            }
            if output.sink.len() <= QUEUE_LIMIT {
                break;
            }
            output.queued.wait_for_room(refill);
        }
        self.apply_volume();
        Ok(())
    }
}

/// Keeps the thread that feeds the output ahead of other work, so queued
/// audio does not run out while the machine is busy (#88): on Windows it
/// joins the Multimedia Class Scheduler as an "Audio" task, the way the
/// device's own thread does, once per thread and for the thread's life.
/// Where MMCSS refuses it is still raised a step above normal. Either way
/// it is let out of power throttling (EcoQoS), which otherwise slows the
/// threads of an app in the background.
///
/// Linux requires rtkit; CoreAudio owns its real-time callback on macOS.
#[cfg(windows)]
pub(crate) fn take_precedence() {
    use std::cell::OnceCell;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Threading::{
        AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, GetCurrentThread,
        SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
    };

    /// This thread's place in MMCSS, left when the thread exits.
    struct Task(HANDLE);

    impl Drop for Task {
        fn drop(&mut self) {
            // SAFETY: the handle came from `AvSetMmThreadCharacteristicsW`
            // on this thread, whose thread-local owner is dropped here.
            unsafe {
                AvRevertMmThreadCharacteristics(self.0);
            }
        }
    }

    thread_local! {
        static TASK: OnceCell<Option<Task>> = const { OnceCell::new() };
    }

    TASK.with(|task| {
        task.get_or_init(|| {
            let name: Vec<u16> = "Audio".encode_utf16().chain([0]).collect();
            let mut index = 0u32;
            // SAFETY: `name` is NUL-terminated UTF-16 that outlives the
            // call, and `index` is a valid place for the task index.
            let handle = unsafe { AvSetMmThreadCharacteristicsW(name.as_ptr(), &mut index) };
            if handle.is_null() {
                log::debug!(
                    "the audio writer could not join MMCSS: {}",
                    std::io::Error::last_os_error()
                );
                // SAFETY: the current thread's pseudo-handle needs no
                // closing, and the call takes nothing else.
                unsafe {
                    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
                }
                return None;
            }
            Some(Task(handle))
        });
    });
    unthrottle();
}

#[cfg(not(windows))]
pub(crate) fn take_precedence() {}

/// Raises a thread that prepares sound ahead of the output (the decoder) a
/// step above normal and lets it out of power throttling, so it keeps its
/// lead on a busy machine; it is not real-time work, so it does not join
/// MMCSS.
#[cfg(windows)]
pub(crate) fn above_normal() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
    };
    // SAFETY: the current thread's pseudo-handle needs no closing, and the
    // call takes nothing else.
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }
    unthrottle();
}

#[cfg(not(windows))]
pub(crate) fn above_normal() {}

/// Opts the current thread out of EcoQoS execution-speed throttling.
#[cfg(windows)]
pub(crate) fn unthrottle() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadInformation, THREAD_POWER_THROTTLING_CURRENT_VERSION,
        THREAD_POWER_THROTTLING_EXECUTION_SPEED, THREAD_POWER_THROTTLING_STATE,
        ThreadPowerThrottling,
    };
    let state = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        // Controlled, and off.
        ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: 0,
    };
    // SAFETY: the pseudo-handle needs no closing, and `state` is a valid
    // structure of the size given, alive for the call.
    unsafe {
        SetThreadInformation(
            GetCurrentThread(),
            ThreadPowerThrottling,
            (&raw const state).cast(),
            size_of::<THREAD_POWER_THROTTLING_STATE>() as u32,
        );
    }
}

#[derive(Debug, thiserror::Error)]
enum OpenError {
    #[error("{NO_DEVICE}")]
    NoDevice,
    #[error("{0}")]
    Device(fastframe_audio::OpenError),
}

impl From<fastframe_audio::OpenError> for OpenError {
    fn from(error: fastframe_audio::OpenError) -> Self {
        match error {
            fastframe_audio::OpenError::NoDevice => Self::NoDevice,
            other => Self::Device(other),
        }
    }
}

/// What the output asks of the device: stereo at the music's rate first, so
/// nothing is converted, then whatever the device takes. A named device
/// that has gone falls back to the default. The fixed buffer addresses
/// Windows shared-mode underruns (#88); CoreAudio, ALSA, PulseAudio and
/// PipeWire keep their proven driver-selected periods.
fn output_options(preferred: Option<&str>, buffer_ms: u32, rate: u32) -> OutputOptions {
    // No rate means the device's own, which Tidalfast's converter then
    // converts to.
    let device = match preferred.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => fastframe_audio::Device::Named(name.to_string()),
        None => fastframe_audio::Device::Default,
    };
    let buffer_ms = buffer_ms.clamp(*BUFFER_MS_RANGE.start(), *BUFFER_MS_RANGE.end());
    OutputOptions {
        device,
        channels: NUM_CHANNELS,
        sample_rate: (rate > 0).then_some(rate),
        buffer: Buffer::FixedOnWindows(BufferSize::Duration(Duration::from_millis(u64::from(
            buffer_ms,
        )))),
        follow_default: true,
        ..OutputOptions::default()
    }
}

/// The rate to open the device at: the music's own when the system converts
/// (as the TIDAL app does), and `0`, the device's own, when Tidalfast does.
fn rate_to_ask(system: bool, music: u32) -> u32 {
    if system { music } else { 0 }
}

/// The rate a device was asked for and did not give.
fn refused_rate(asked: u32, got: u32) -> Option<u32> {
    (asked > 0 && asked != got).then_some(asked)
}

/// Whether music at `rate` is worth a stream of its own, for the system to
/// convert: only when it does the converting, the stream runs at another
/// rate and the device has not already refused this one.
fn should_follow(system: bool, rate: u32, stream_rate: u32, refused: &[u32]) -> bool {
    system && rate != stream_rate && !refused.contains(&rate)
}

/// Whether a paused output should be dropped before Play so it reopens at
/// `rate`: skips rates the device already refused to avoid reopening across
/// pauses.
fn should_reopen_for_rate(
    system: bool,
    rate: u32,
    asked: u32,
    stream_rate: u32,
    refused: &[u32],
) -> bool {
    system && asked != rate && stream_rate != rate && !refused.contains(&rate)
}

fn open_output(
    preferred: Option<&str>,
    buffer_ms: u32,
    rate: u32,
    initial_volume: f32,
    control: &AudioControl,
) -> Result<Output, OpenError> {
    let made = MixerSlot::default();
    let volume = Arc::new(AtomicU32::new(initial_volume.to_bits()));
    let render = MixerRender {
        volume: Arc::clone(&volume),
        ramp: VolumeRamp::at(initial_volume),
        source: None,
        format: (0, 0),
        made: Arc::clone(&made),
    };
    let device = fastframe_audio::Output::open(output_options(preferred, buffer_ms, rate), render)?;
    log::info!("audio output: {}", device.device_name());
    // The open configured the renderer, which made the mixer.
    let (mixer, sample_rate) = made
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .ok_or(OpenError::NoDevice)?;
    let mut output = Output {
        device,
        volume,
        made,
        sink: Arc::new(rodio::Sink::connect_new(&mixer)),
        mixer: mixer.clone(),
        sample_rate,
        resampler: None,
        asked: rate,
        envelope: Envelope::open(sample_rate, INTERRUPT_FADE),
        transport: Envelope::closed(sample_rate, TRANSPORT_FADE),
        queued: Queued::new(),
        fed: false,
        last_write: None,
    };
    output.attach((mixer, sample_rate), control);
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The threads that prepare and write sound run above normal work,
    /// and asking again on the same thread changes nothing.
    #[cfg(windows)]
    #[test]
    fn sound_threads_run_above_normal() {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, GetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
        };
        std::thread::spawn(|| {
            above_normal();
            // SAFETY: the current thread's pseudo-handle needs no closing.
            let priority = unsafe { GetThreadPriority(GetCurrentThread()) };
            assert_eq!(priority, THREAD_PRIORITY_ABOVE_NORMAL);
            take_precedence();
            take_precedence();
        })
        .join()
        .unwrap();
    }

    #[test]
    fn volume_changes_take_thirty_ms_at_each_output_rate() {
        for rate in [44_100, 48_000, 96_000] {
            let frames = rate * 30 / 1_000;
            let mut ramp = VolumeRamp::default();
            for target in [1.0, 0.25, 0.0, 0.8] {
                let start = ramp.current;
                for frame in 0..frames {
                    let gain = ramp.next_gain(target, rate);
                    let expected = start + (target - start) * frame as f32 / frames as f32;
                    assert!((gain - expected).abs() < 0.0001);
                }
                assert_eq!(ramp.next_gain(target, rate), target);
                assert_eq!(ramp.remaining, 0);
            }
        }
    }

    #[test]
    fn retargeting_volume_continues_from_the_current_gain() {
        let mut ramp = VolumeRamp::default();
        for _ in 0..480 {
            ramp.next_gain(1.0, 48_000);
        }
        let current = ramp.current;
        assert!(current > 0.0 && current < 1.0);
        assert_eq!(ramp.next_gain(0.0, 48_000), current);
        for _ in 1..1440 {
            ramp.next_gain(0.0, 48_000);
        }
        assert_eq!(ramp.next_gain(0.0, 48_000), 0.0);
    }

    #[test]
    fn rendered_volume_is_stereo_linked_and_spans_callbacks() {
        let volume = Arc::new(AtomicU32::new(1.0f32.to_bits()));
        let made = MixerSlot::default();
        let mut render = MixerRender {
            volume: Arc::clone(&volume),
            ramp: VolumeRamp::default(),
            source: None,
            format: (0, 0),
            made: Arc::clone(&made),
        };
        render.configure(48_000, 2);
        let (mixer, _) = made.lock().unwrap().take().unwrap();
        mixer.add(rodio::buffer::SamplesBuffer::new(
            2,
            48_000,
            vec![1.0; 10_000],
        ));
        let mut rising = Vec::new();
        for _ in 0..6 {
            let mut block = [0.0; 480];
            render.render(&mut block);
            rising.extend(block);
        }
        assert_eq!(rising[0], 0.0);
        assert!(rising.windows(2).all(|pair| pair[0] <= pair[1]));
        assert!(
            rising
                .as_chunks::<2>()
                .0
                .iter()
                .all(|pair| pair[0] == pair[1])
        );
        let mut settled = [0.0; 2];
        render.render(&mut settled);
        assert_eq!(settled, [1.0; 2]);
        volume.store(0.0f32.to_bits(), Ordering::Relaxed);
        let mut falling = vec![0.0; 2882];
        render.render(&mut falling);
        assert_eq!(falling[0], 1.0);
        assert_eq!(&falling[2880..], &[0.0; 2]);
        assert!(falling.windows(2).all(|pair| pair[0] >= pair[1]));
        assert!(
            falling
                .as_chunks::<2>()
                .0
                .iter()
                .all(|pair| pair[0] == pair[1])
        );
    }
    /// The buffer setting reaches the device on Windows only (#88), and a
    /// settings file with a wild number in it still opens a stream: the
    /// range is the range whoever wrote the file thought of.
    #[test]
    fn the_buffer_follows_the_setting_within_its_range() {
        let buffer = |ms| output_options(None, ms, DEFAULT_RATE).buffer;
        let fixed = |ms| Buffer::FixedOnWindows(BufferSize::Duration(Duration::from_millis(ms)));
        assert_eq!(buffer(100), fixed(100));
        assert_eq!(buffer(0), fixed(u64::from(*BUFFER_MS_RANGE.start())));
        assert_eq!(buffer(100_000), fixed(u64::from(*BUFFER_MS_RANGE.end())));
    }

    /// The music's own rate is asked for first, so nothing is converted, and
    /// a blank device name means the system's default.
    #[test]
    fn the_output_asks_for_the_musics_rate_on_the_chosen_device() {
        let options = output_options(Some("USB DAC"), DEFAULT_BUFFER_MS, 96_000);
        assert_eq!(
            options.device,
            fastframe_audio::Device::Named("USB DAC".into())
        );
        assert_eq!(options.sample_rate, Some(96_000));
        assert_eq!(options.channels, NUM_CHANNELS);
        assert!(options.follow_default);
        for blank in [None, Some(""), Some("  ")] {
            assert_eq!(
                output_options(blank, DEFAULT_BUFFER_MS, DEFAULT_RATE).device,
                fastframe_audio::Device::Default
            );
        }
    }

    /// With the system converting, the device is asked for the music's rate
    /// and follows each new rate, until it refuses one; then Tidalfast
    /// converts that rate. Otherwise the device keeps its own rate.
    #[test]
    fn the_system_converts_unless_the_device_refuses_the_rate() {
        assert_eq!(rate_to_ask(true, 96_000), 96_000);
        assert_eq!(rate_to_ask(false, 96_000), 0);
        assert_eq!(output_options(None, DEFAULT_BUFFER_MS, 0).sample_rate, None);
        assert_eq!(refused_rate(96_000, 96_000), None);
        assert_eq!(refused_rate(96_000, 48_000), Some(96_000));
        assert_eq!(refused_rate(0, 48_000), None);
        // A gapless change of rate reopens the stream once...
        assert!(should_follow(true, 96_000, 44_100, &[]));
        assert!(!should_follow(true, 44_100, 44_100, &[]));
        // ...but not for a rate the device refused, nor when Tidalfast converts.
        assert!(!should_follow(true, 96_000, 48_000, &[96_000]));
        assert!(!should_follow(false, 96_000, 48_000, &[]));
        // The refused rate falls back to the converter.
        let mut resampler = None;
        let out = convert(&mut resampler, 96_000, 48_000, vec![0.0; 4_800 * CHANNELS]);
        assert!(resampler.is_some() && out.len() < 4_800 * CHANNELS);
    }

    /// Music at the device's rate passes through untouched; music at
    /// another is converted once, keeping its converter from packet to
    /// packet, and a new rate gets a new converter.
    #[test]
    fn music_is_converted_only_when_the_device_runs_at_another_rate() {
        let mut resampler = None;
        let packet = vec![0.25f32; 9_600 * CHANNELS];
        let same = convert(&mut resampler, 96_000, 96_000, packet.clone());
        assert_eq!(same, packet, "bit for bit at the device's rate");
        assert!(resampler.is_none());

        let mut frames = 0;
        for _ in 0..10 {
            frames += convert(&mut resampler, 96_000, 48_000, packet.clone()).len() / CHANNELS;
        }
        assert_eq!(resampler.as_ref().map(|(from, _)| *from), Some(96_000));
        // A second of 96 kHz music is about a second at 48 kHz, less the
        // few frames the filter holds back.
        assert!((48_000 - frames) < 64, "{frames} frames");

        convert(&mut resampler, 192_000, 48_000, packet.clone());
        assert_eq!(resampler.as_ref().map(|(from, _)| *from), Some(192_000));
        convert(&mut resampler, 48_000, 48_000, packet);
        assert!(resampler.is_none());
    }

    /// A stream reopened in the format the mixer already plays keeps it, so
    /// what is queued carries on; another rate gets a new mixer for the sink
    /// to pick up.
    #[test]
    fn only_a_new_format_makes_a_new_mixer() {
        let made = MixerSlot::default();
        let mut render = MixerRender {
            volume: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            ramp: VolumeRamp::default(),
            source: None,
            format: (0, 0),
            made: Arc::clone(&made),
        };
        let mut out = [1.0; 8];
        render.render(&mut out);
        assert_eq!(out, [0.0; 8], "silence before there is a mixer");

        render.configure(44_100, 2);
        let (mixer, rate) = made.lock().unwrap().take().expect("a first mixer");
        assert_eq!(rate, 44_100);
        render.configure(44_100, 2);
        assert!(made.lock().unwrap().is_none(), "the same format keeps it");
        render.configure(48_000, 2);
        assert_eq!(
            made.lock().unwrap().as_ref().map(|made| made.1),
            Some(48_000)
        );
        drop(mixer);
    }

    /// A machine without audio (CI, a PC with nothing plugged in) must get
    /// an error and a message for the interface, never a panic. A machine
    /// with audio opens its default device.
    #[test]
    fn starting_without_a_device_is_an_error_not_a_panic() {
        let reported: Arc<Mutex<Option<String>>> = Arc::default();
        let store = Arc::clone(&reported);
        let mut sink = RodioSink::new(
            Some("no such device".into()),
            Arc::new(move |message| *store.lock().unwrap() = Some(message)),
            Box::new(Unity),
            DEFAULT_BUFFER_MS,
            AudioControl::new(DEFAULT_BUFFER_MS),
        );
        match sink.start() {
            Ok(()) => assert!(reported.lock().unwrap().is_none()),
            Err(OutputError::Refused(message)) => {
                assert_eq!(reported.lock().unwrap().as_deref(), Some(message.as_str()));
            }
            Err(other) => panic!("unexpected error: {other}"),
        }
        assert!(sink.stop().is_ok());
    }

    /// #636: a paused player stops the device asking for sound, and Play,
    /// or sound arriving without one, starts it again. Needs an output, so
    /// a machine without audio has nothing to check.
    #[test]
    fn pause_stops_the_device_and_play_starts_it_again() {
        let mut sink = RodioSink::new(
            None,
            Arc::new(|_| {}),
            Box::new(Unity),
            DEFAULT_BUFFER_MS,
            AudioControl::new(DEFAULT_BUFFER_MS),
        );
        assert!(sink.start().is_ok());
        let running = |sink: &RodioSink| {
            sink.output
                .as_ref()
                .map(|output| !output.device.is_paused())
        };
        if running(&sink).is_none() {
            return;
        }
        // Silence, so a test run plays nothing on the speakers.
        let packet = || Packet::new(DEFAULT_RATE, vec![0.0; 441 * CHANNELS]);
        sink.write(packet()).unwrap();
        assert_eq!(running(&sink), Some(true));

        assert!(sink.stop().is_ok());
        assert_eq!(running(&sink), Some(false), "paused, the device is quiet");
        assert!(sink.stop().is_ok(), "stopping twice is harmless");

        assert!(sink.start().is_ok());
        assert_eq!(running(&sink), Some(true), "Play starts it again");

        assert!(sink.stop().is_ok());
        sink.write(packet()).unwrap();
        assert_eq!(running(&sink), Some(true), "and so does sound");
        assert!(sink.stop().is_ok());
    }

    fn no_device(
        _: Option<&str>,
        _: u32,
        _: u32,
        _: f32,
        _: &AudioControl,
    ) -> Result<Output, OpenError> {
        Err(OpenError::NoDevice)
    }

    /// #623: a PC with no output at all. the engine exits the process when
    /// `start` fails from its playing loop, but pauses cleanly when `write`
    /// fails, so the failure has to surface from `write`, reported to the
    /// interface once per attempt to play.
    #[test]
    fn with_no_output_at_all_playing_fails_at_the_first_packet_not_at_start() {
        let reported: Arc<Mutex<Vec<String>>> = Arc::default();
        let store = Arc::clone(&reported);
        let mut sink = RodioSink {
            open: no_device,
            ..RodioSink::new(
                None,
                Arc::new(move |message| store.lock().unwrap().push(message)),
                Box::new(Unity),
                DEFAULT_BUFFER_MS,
                AudioControl::new(DEFAULT_BUFFER_MS),
            )
        };
        let packet = || Packet::new(DEFAULT_RATE, vec![0.0; 441 * CHANNELS]);

        for attempt in 1..=2 {
            assert!(sink.start().is_ok(), "the engine exits when start fails");
            assert_eq!(reported.lock().unwrap().len(), attempt - 1);

            let Err(OutputError::Refused(message)) = sink.write(packet()) else {
                panic!("the first packet must report the missing output");
            };
            assert_eq!(message, NO_DEVICE);
            assert_eq!(reported.lock().unwrap().len(), attempt);
            assert_eq!(reported.lock().unwrap().last().unwrap(), NO_DEVICE);

            // the engine pauses on the failed write, which stops the sink.
            assert!(sink.stop().is_ok());
        }
    }

    /// A rate that keeps a ramp short enough to step through in a test.
    const RATE: u32 = 1_000;

    /// Ramps that stay out of the way, for tests about something else.
    fn wide_open() -> (Arc<Envelope>, Arc<Envelope>) {
        (
            Envelope::open(RATE, INTERRUPT_FADE),
            Envelope::open(RATE, TRANSPORT_FADE),
        )
    }

    /// A chunk of full scale sound, counted into `queued` the way `write`
    /// counts one, and shaped by the ramps it is handed.
    fn chunk(
        frames: u32,
        interrupt: &Arc<Envelope>,
        transport: &Arc<Envelope>,
        queued: &Arc<Queued>,
    ) -> TransitionSource {
        queued
            .appended
            .fetch_add(u64::from(frames), Ordering::Relaxed);
        TransitionSource::new(
            rodio::buffer::SamplesBuffer::new(
                NUM_CHANNELS,
                RATE,
                vec![1.0; frames as usize * NUM_CHANNELS as usize],
            ),
            Arc::clone(interrupt),
            Arc::clone(transport),
            Arc::clone(queued),
            frames,
        )
    }

    /// The gain each frame comes out at. The sound is full scale, so every
    /// sample is the gain that shaped it.
    fn gains(frames: u32, interrupt: &Arc<Envelope>, transport: &Arc<Envelope>) -> Vec<f32> {
        chunk(frames, interrupt, transport, &Queued::new())
            .step_by(NUM_CHANNELS as usize)
            .collect()
    }

    /// Asserts a ramp still sounds for every one of `frames`, and is silent
    /// on the frame after.
    fn falls_silent_after(envelope: &Envelope, frames: u32) {
        for step in 0..frames {
            assert!(envelope.next_gain() > 0.0, "silent {step} frames early");
        }
        assert_eq!(envelope.next_gain(), 0.0);
        assert!(envelope.silent());
    }

    /// A skip, a seek and a pause leave nothing queued, so the lyrics do not
    /// go on waiting for the queue that was there.
    #[test]
    fn nothing_is_waiting_to_be_heard_once_the_queue_is_gone() {
        let queued = Duration::from_millis(1_300);
        let control = AudioControl::new(DEFAULT_BUFFER_MS);
        control.set_output_delay(queued);
        control.interrupt();
        assert_eq!(control.output_delay(), Duration::ZERO, "a skip");
        control.track_changed();

        control.set_output_delay(queued);
        control.handle_event(OutputEvent::Seeked);
        assert_eq!(control.output_delay(), Duration::ZERO, "a seek");

        control.set_output_delay(queued);
        let mut sink = RodioSink::new(
            None,
            Arc::new(|error| panic!("no audio device should be opened: {error}")),
            Box::new(Unity),
            DEFAULT_BUFFER_MS,
            Arc::clone(&control),
        );
        assert!(sink.stop().is_ok());
        assert_eq!(control.output_delay(), Duration::ZERO, "a pause");
    }

    #[test]
    fn an_interrupted_decoder_cannot_race_to_the_end_while_a_new_track_loads() {
        let control = AudioControl::new(DEFAULT_BUFFER_MS);
        control.interrupt();
        let mut sink = RodioSink::new(
            None,
            Arc::new(|error| panic!("no audio device should be opened: {error}")),
            Box::new(Unity),
            DEFAULT_BUFFER_MS,
            control,
        );
        // Paced at the packet's own rate: ten milliseconds each, whatever
        // the rate.
        let started = Instant::now();
        for rate in [44_100, 48_000, 96_000, 192_000] {
            let frames = rate as usize / 100;
            sink.write(Packet::new(rate, vec![0.0; frames * CHANNELS]))
                .unwrap();
        }
        assert!(
            started.elapsed() >= Duration::from_millis(40),
            "discarded audio must retain backpressure until the new load reaches the decoder"
        );
        assert!(sink.output.is_none());
    }

    /// A seek while the music plays takes the old sound down over its short
    /// ramp: cut off mid wave, it would click.
    #[test]
    fn a_seek_fades_the_old_sound_out_instead_of_cutting_it() {
        let control = AudioControl::new(DEFAULT_BUFFER_MS);
        let (sink, output) = rodio::Sink::new();
        let sink = Arc::new(sink);
        let interrupt = Envelope::open(DEFAULT_RATE, INTERRUPT_FADE);
        control.register(&sink, Arc::clone(&interrupt));
        // Five seconds at full scale, so every sample is its gain.
        let frames = 5 * DEFAULT_RATE;
        sink.append(TransitionSource::new(
            rodio::buffer::SamplesBuffer::new(
                NUM_CHANNELS,
                DEFAULT_RATE,
                vec![1.0; frames as usize * CHANNELS],
            ),
            interrupt,
            Envelope::open(DEFAULT_RATE, TRANSPORT_FADE),
            Queued::new(),
            frames,
        ));
        // The device, taking a few milliseconds of sound at a time.
        let done = Arc::new(AtomicBool::new(false));
        let device = {
            let done = Arc::clone(&done);
            thread::spawn(move || {
                let mut output = output;
                let mut heard = Vec::new();
                while !done.load(Ordering::SeqCst) {
                    heard.extend(output.by_ref().take(441 * CHANNELS));
                    thread::sleep(Duration::from_millis(2));
                }
                heard.extend(output.take(441 * CHANNELS));
                heard
            })
        };
        thread::sleep(Duration::from_millis(30));

        control.handle_event(OutputEvent::Seeked);
        thread::sleep(Duration::from_millis(30));
        done.store(true, Ordering::SeqCst);

        let heard = device.join().unwrap();
        assert_eq!(heard.first(), Some(&1.0));
        assert_eq!(heard.last(), Some(&0.0));
        let step = heard
            .chunks(CHANNELS)
            .zip(heard.chunks(CHANNELS).skip(1))
            .map(|(a, b)| (a[0] - b[0]).abs())
            .fold(0.0, f32::max);
        assert!(step < 0.01, "the level jumped by {step}");
    }

    #[test]
    fn confirmed_seek_discards_the_old_position_without_gating_new_packets() {
        let control = AudioControl::new(DEFAULT_BUFFER_MS);
        let (sink, mut output) = rodio::Sink::new();
        let sink = Arc::new(sink);
        let (interrupt, transport) = wide_open();
        let queued = Queued::new();
        control.register(&sink, Arc::clone(&interrupt));
        sink.append(chunk(500, &interrupt, &transport, &queued));
        assert_eq!(output.next(), Some(1.0));

        control.handle_event(OutputEvent::Seeked);

        // Rodio checks stop every 5 ms of output. After that, none of the
        // half-second of sound from before the seek may still play.
        output
            .by_ref()
            .take(20 * NUM_CHANNELS as usize)
            .for_each(drop);
        assert!(output.take(50).all(|sample| sample == 0.0));
        assert_eq!(queued.frames(), 0);
        assert!(!control.waiting_for_track());
        assert!(control.take_reset(), "the next packet gets a fresh queue");
    }

    #[test]
    fn track_changes_and_position_updates_preserve_gapless_queued_audio() {
        let control = AudioControl::new(DEFAULT_BUFFER_MS);
        let (sink, mut output) = rodio::Sink::new();
        let sink = Arc::new(sink);
        let (interrupt, transport) = wide_open();
        control.register(&sink, Arc::clone(&interrupt));
        sink.append(chunk(500, &interrupt, &transport, &Queued::new()));
        assert_eq!(output.next(), Some(1.0));
        // Position reports are not output events at all; only the track
        // change reaches the output, and it keeps the queued audio.
        control.handle_event(OutputEvent::TrackChanged);
        assert!(output.by_ref().take(100).all(|sample| sample == 1.0));
        assert!(!control.take_reset());
    }

    #[test]
    fn a_previous_that_rewinds_releases_the_interrupted_track_gate() {
        let control = AudioControl::new(DEFAULT_BUFFER_MS);
        control.interrupt();
        assert!(control.waiting_for_track());

        control.handle_event(OutputEvent::Seeked);
        assert!(!control.waiting_for_track());
        assert!(control.take_reset());
    }

    #[test]
    fn an_interrupted_signal_fades_out_and_a_replacement_fades_in() {
        let frames = fade_frames(RATE, INTERRUPT_FADE);
        let (interrupt, transport) = wide_open();
        interrupt.fade_out();

        let faded = gains(frames + 2, &interrupt, &transport);
        assert_eq!(faded[0], 1.0);
        assert_eq!(faded[frames as usize], 0.0);

        let incoming = Envelope::rising(RATE, INTERRUPT_FADE);
        let risen = gains(frames + 2, &incoming, &transport);
        assert_eq!(risen[0], 0.0);
        assert_eq!(risen[frames as usize], 1.0);
    }

    /// One gain per frame rather than per sample, so the two channels of a
    /// frame stay level with each other.
    #[test]
    fn both_channels_of_a_frame_share_a_gain() {
        let (interrupt, transport) = wide_open();
        interrupt.fade_out();

        let played: Vec<_> = chunk(8, &interrupt, &transport, &Queued::new()).collect();
        for pair in played.chunks(NUM_CHANNELS as usize) {
            assert_eq!(pair[0], pair[1]);
        }
    }

    /// A fresh output has played nothing, so the first Play must have silence
    /// to come up from rather than starting already open.
    #[test]
    fn the_first_play_ramps_up_instead_of_starting_open() {
        let transport = Envelope::closed(RATE, TRANSPORT_FADE);
        assert!(transport.silent());
        for _ in 0..fade_frames(RATE, TRANSPORT_FADE) {
            assert_eq!(transport.next_gain(), 0.0);
        }

        transport.fade_in();
        assert_eq!(transport.next_gain(), 0.0);
        assert!(transport.next_gain() > 0.0);
    }

    #[test]
    fn a_pause_reaches_silence_only_after_the_whole_ramp() {
        let transport = Envelope::open(RATE, TRANSPORT_FADE);
        transport.fade_out();
        falls_silent_after(&transport, fade_frames(RATE, TRANSPORT_FADE));
    }

    /// An underrun leaves the pause with no frames to fade through,
    /// so the ramp never moves and the level is still up.
    /// Settling it at the stop is what keeps the next Play coming up
    /// from silence rather than resuming at full gain.
    #[test]
    fn a_pause_with_nothing_queued_still_resumes_from_silence() {
        let transport = Envelope::open(RATE, TRANSPORT_FADE);
        transport.fade_out_over(0);
        // No frame is pulled here, because there is none to pull. That is
        // the underrun, and it leaves the ramp exactly where it started.
        assert!(!transport.silent());

        transport.close();
        assert!(transport.silent());

        transport.fade_in();
        assert_eq!(transport.next_gain(), 0.0);
        assert!(transport.next_gain() > 0.0);
    }

    /// The ramp is clocked by the sound, not by the wall, so it cannot run
    /// past the audio it is shaping however long it is left waiting.
    #[test]
    fn the_fade_advances_with_the_music_not_the_clock() {
        let transport = Envelope::open(RATE, TRANSPORT_FADE);
        transport.fade_out();
        thread::sleep(TRANSPORT_FADE * 2);
        assert_eq!(transport.next_gain(), 1.0);
    }

    /// Skipping during a pause rides both ramps at once, and the shorter one
    /// decides when silence arrives.
    #[test]
    fn a_skip_during_a_pause_carries_both_ramps() {
        let frames = fade_frames(RATE, INTERRUPT_FADE);
        let (interrupt, transport) = wide_open();
        interrupt.fade_out();
        transport.fade_out();

        let faded = gains(frames + 2, &interrupt, &transport);
        assert_eq!(faded[0], 1.0);
        assert_eq!(faded[frames as usize], 0.0);
        assert!(faded.windows(2).all(|pair| pair[0] >= pair[1]));
    }

    #[test]
    fn a_short_queue_still_gets_a_whole_ramp() {
        let left = 20;
        assert!(left < fade_frames(RATE, TRANSPORT_FADE));

        let transport = Envelope::open(RATE, TRANSPORT_FADE);
        transport.fade_out_over(u64::from(left));
        falls_silent_after(&transport, left);
    }

    #[test]
    fn a_deep_queue_does_not_stretch_the_ramp() {
        let nominal = fade_frames(RATE, TRANSPORT_FADE);
        let transport = Envelope::open(RATE, TRANSPORT_FADE);
        transport.fade_out_over(u64::from(nominal) * 10);
        falls_silent_after(&transport, nominal);
    }

    #[test]
    fn playing_a_chunk_takes_it_out_of_the_count() {
        let queued = Queued::new();
        let (interrupt, transport) = wide_open();

        let played = chunk(40, &interrupt, &transport, &queued);
        assert_eq!(queued.frames(), 40);
        assert_eq!(played.count(), 40 * NUM_CHANNELS as usize);
        assert_eq!(queued.frames(), 0);
    }

    /// rodio discards whole sources on a track change. Their frames never
    /// play, so without settling up on drop the count would keep claiming
    /// sound that no longer exists.
    #[test]
    fn a_discarded_chunk_stops_counting_as_queued() {
        let queued = Queued::new();
        let (interrupt, transport) = wide_open();

        drop(chunk(40, &interrupt, &transport, &queued));
        assert_eq!(queued.frames(), 0);
    }

    /// A writer waiting for room sleeps through the chunks that leave the
    /// queue above its level, and the one that reaches it wakes the writer,
    /// once. Polling instead woke the decoder thread every 10 ms.
    #[test]
    fn a_waiting_writer_wakes_once_the_queue_has_drained_enough() {
        let queued = Queued::new();
        let (interrupt, transport) = wide_open();
        let mut chunks: Vec<_> = (0..4)
            .map(|_| chunk(10, &interrupt, &transport, &queued))
            .collect();
        queued.wake_at.store(20, Ordering::SeqCst);

        drop(chunks.remove(0));
        assert_eq!(queued.frames(), 30);
        assert_eq!(queued.wake_at.load(Ordering::SeqCst), 20, "still asleep");

        drop(chunks.remove(0));
        assert_eq!(queued.wake_at.load(Ordering::SeqCst), 0, "woken, once");
        // The chunks were queued from this thread, so the wake is its own:
        // the token is waiting, and parking returns at once.
        let started = Instant::now();
        thread::park_timeout(Duration::from_secs(5));
        assert!(started.elapsed() < Duration::from_secs(1));

        drop(chunks);
        assert_eq!(queued.frames(), 0);
    }

    /// A stream that has stopped consuming finishes no chunk, so the wait
    /// gives up by itself and `write` gets to have the device maintained,
    /// which reopens a stream that stopped playing (Reason::Stalled).
    #[test]
    fn waiting_for_room_gives_up_when_nothing_plays() {
        let queued = Queued::new();
        queued.appended.store(1_000, Ordering::SeqCst);
        let started = Instant::now();
        queued.wait_for_room(100);
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(queued.wake_at.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn reopen_for_rate_respects_refused_and_default_change_clears_refused() {
        assert!(!should_reopen_for_rate(
            true,
            96_000,
            44_100,
            48_000,
            &[96_000],
        ));
        assert!(should_reopen_for_rate(true, 96_000, 44_100, 48_000, &[]));
        assert!(!should_reopen_for_rate(false, 96_000, 44_100, 48_000, &[]));
        assert!(clears_refused(Reason::DefaultChanged));
        assert!(!clears_refused(Reason::Failed));
        assert!(!clears_refused(Reason::Resumed));
        assert!(!clears_refused(Reason::Stalled));
    }

    #[test]
    fn interrupt_and_seek_invoke_the_registered_exclusive_hook() {
        let control = AudioControl::new(DEFAULT_BUFFER_MS);
        let hits = Arc::new(AtomicU32::new(0));
        let count = Arc::clone(&hits);
        control.register_exclusive(Arc::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
        }));

        control.interrupt();
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        control.track_changed();

        control.handle_event(OutputEvent::Seeked);
        assert_eq!(hits.load(Ordering::SeqCst), 2);

        control.clear_exclusive();
        control.interrupt();
        assert_eq!(hits.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn volume_ramp_initialized_at_gain_does_not_fade_in_from_zero() {
        let mut ramp = VolumeRamp::at(0.75);
        for _ in 0..256 {
            assert_eq!(ramp.next_gain(0.75, 96_000), 0.75);
            assert_eq!(ramp.remaining, 0);
        }
        // Subsequent slider changes still ramp smoothly over 30 ms.
        assert_eq!(ramp.next_gain(0.25, 96_000), 0.75);
        assert!(ramp.remaining > 0);
    }

    #[test]
    fn audio_control_drain_flag_and_processing_reset() {
        let control = AudioControl::new(DEFAULT_BUFFER_MS);
        assert!(!control.take_drain());
        control.mark_drain();
        assert!(control.take_drain());
        assert!(!control.take_drain());

        control.mark_drain();
        control.handle_event(OutputEvent::Seeked);
        assert!(!control.take_drain(), "seek clears pending drain");

        control.mark_drain();
        control.interrupt();
        assert!(!control.take_drain(), "interrupt clears pending drain");
        control.track_changed();
        let _ = control.take_processing_reset();

        control.reset_processing();
        assert!(control.take_processing_reset());
        assert!(!control.take_processing_reset());
    }

    #[test]
    fn interrupt_does_not_block_waiting_for_audio_fade() {
        let control = AudioControl::new(DEFAULT_BUFFER_MS);
        let (sink, _output) = rodio::Sink::new();
        let sink = Arc::new(sink);
        let (interrupt, transport) = wide_open();
        control.register(&sink, Arc::clone(&interrupt));
        sink.append(chunk(500, &interrupt, &transport, &Queued::new()));

        let started = Instant::now();
        control.interrupt();
        let elapsed = started.elapsed();

        assert!(
            elapsed < Duration::from_millis(30),
            "interrupt must not block caller thread waiting for fade-out; took {elapsed:?}"
        );
        assert!(control.waiting_for_track());
        assert_eq!(control.output_delay(), Duration::ZERO);
        assert!(control.take_reset());
        // Envelope must already be ramping down toward silence.
        assert_eq!(interrupt.target.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn transition_source_batches_consumed_updates_and_settles_on_exhaustion_or_drop() {
        let queued = Queued::new();
        let (interrupt, transport) = wide_open();
        let total = CONSUMED_BATCH * 2 + 50;
        let mut source = chunk(total, &interrupt, &transport, &queued);

        // First CONSUMED_BATCH - 1 frames stay batched locally.
        for _ in 0..((CONSUMED_BATCH - 1) as usize * NUM_CHANNELS as usize) {
            assert_eq!(source.next(), Some(1.0));
        }
        assert_eq!(queued.frames(), u64::from(total));

        // The 256th frame flushes the batch.
        assert_eq!(source.next(), Some(1.0));
        assert_eq!(source.next(), Some(1.0));
        assert_eq!(queued.frames(), u64::from(total - CONSUMED_BATCH));

        // A second full batch flushes cleanly, leaving 50 frames.
        for _ in 0..(CONSUMED_BATCH as usize * NUM_CHANNELS as usize) {
            assert_eq!(source.next(), Some(1.0));
        }
        assert_eq!(queued.frames(), 50);

        // Partial progress plus drop settles both batched and remaining frames.
        for _ in 0..(20 * NUM_CHANNELS as usize) {
            assert_eq!(source.next(), Some(1.0));
        }
        assert_eq!(queued.frames(), 50);
        drop(source);
        assert_eq!(queued.frames(), 0);

        // Exhausting a sub-batch chunk flushes on `None` even before drop,
        // and dropping afterward does not double-count.
        let mut short = chunk(40, &interrupt, &transport, &queued);
        for _ in 0..(40 * NUM_CHANNELS as usize) {
            assert_eq!(short.next(), Some(1.0));
        }
        assert_eq!(queued.frames(), 40);
        assert_eq!(short.next(), None);
        assert_eq!(queued.frames(), 0);
        drop(short);
        assert_eq!(queued.frames(), 0);
    }
}
