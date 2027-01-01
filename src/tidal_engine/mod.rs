//! Local playback of TIDAL streams.
//!
//! This is the playback engine behind the same
//! surface: the backend sends [`PlayerCommand`]s and receives
//! [`EngineEvent::State`] snapshots. The engine keeps its own queue (what
//! what a remote controller would otherwise do), asks the backend's [`Catalog`] for
//! tracks and streams, downloads and decodes each track on threads of its
//! own, and plays through Tidalfast's output chain, so the equalizer
//! carries on unchanged. The chain runs at each
//! track's own sample rate and converts once, to the device's, if at all.
//!
//! Tracks played are kept in a bounded disk cache, and tracks can be kept
//! for offline listening ([`store`]); both are played without asking TIDAL.
//! Tracks can overlap by a crossfade ([`crossfade`]) instead of joining
//! gaplessly.
//!
//! One engine thread owns the queue, the decoders and the output. Nothing
//! it does blocks on the network: catalogue calls run on short-lived
//! workers that post their answers back, and each track resolves, downloads
//! and decodes on its own thread ([`decode`]). The only wait on the engine
//! thread is the output's backpressure while it writes sound.

mod adaptive;
pub mod buffer;
pub mod catalog;
pub mod crossfade;
pub mod dash;
pub mod decode;
mod dedupe;
pub mod exclusive;
pub mod hls;
mod output;
pub mod queue;
mod recent;
pub mod store;
pub mod ts;
mod types;
pub mod video;
mod workers;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};

pub use catalog::{Catalog, Quality, StreamInfo};
pub use output::volume_gain;
pub use queue::QueueView;
pub use store::{ContentCache, DISK_FULL, OfflineEvent, OfflineJob, OfflineStore, OfflineTrack};
pub(crate) use types::Heard;
pub use types::{
    AudioOrigin, BlockedSet, DeviceFormat, EngineConfig, EngineEvent, Interrupted, LoadSpec,
    LocalState, LocalTrack, MAX_CROSSFADE_MS, Notify, OutputStatus, Playback, PlayerCommand,
    RepeatMode, SourceUrl, StreamFormat,
};

use crate::sink::{AudioControl, AudioSink, OutputEvent, Packet};
use crossfade::{Crossfade, TailEnergy};
use decode::{Poll, Source, Status, TrackStream};
use queue::{Advance, Queue, Start};

/// How long before a track's end the next one starts loading, at least:
/// a crossfade starts it earlier still.
const PRELOAD: Duration = Duration::from_secs(15);
/// Minimum playback position before an already-downloaded cached track eagerly
/// preloads the next track for instant manual skips (avoids wasting requests
/// during rapid skip bursts).
const EARLY_PRELOAD_AFTER_MS: u32 = 3_000;
/// Track list chunk size when resolving remaining list items in the background.
const LIST_RESOLVE_CHUNK: usize = 30;
/// How long a read on a stream's connection may wait for bytes before the
/// connection counts as stalled and the download reconnects.
const READ_TIMEOUT: Duration = Duration::from_secs(15);
/// Previous restarts the playing song once it is this far in.
const RESTART_AFTER_MS: u32 = 3_000;
/// How often the state is reported while playing.
const REPORT: Duration = Duration::from_secs(1);
/// How often a paused song whose sound is still loading is looked at.
const PAUSED_LOOK: Duration = Duration::from_millis(500);
/// Unplayable tracks skipped in a row before playback stops.
const MAX_FAILURES: u32 = 5;
/// How long a playing song may wait for its next sound (the network is
/// behind) before it shows as loading, with its position held, rather than
/// as playing on.
const STALL: Duration = Duration::from_secs(1);
/// Songs autoplay is asked to start from before it gives up: TIDAL has no
/// station for some songs (one taken down, say).
const AUTOPLAY_SEEDS: usize = 3;
/// What the listener is told, once, while the playing song waits for the
/// network: TIDAL could not be reached, which says nothing about the song.
pub const NETWORK_WAIT: &str =
    "No internet connection. Tidalfast will carry on when you're back online";
/// How long a song that could not reach TIDAL waits before it asks again,
/// at first; each try that fails doubles it, up to [`RETRY_MAX`].
const RETRY_FIRST: Duration = Duration::from_secs(2);
/// The longest wait between two tries, so the song carries on soon after
/// the network is back without asking TIDAL over and over while it is not.
const RETRY_MAX: Duration = Duration::from_secs(15);

/// How long a queued song whose details TIDAL did not give (it was busy,
/// or could not be reached) waits before they are asked once more.
const LOOK_UP_AGAIN: Duration = if cfg!(test) {
    Duration::from_millis(100)
} else {
    Duration::from_secs(3)
};

/// The wait before try `tries` (from 0) to reach TIDAL again.
fn retry_pause(tries: u32) -> Duration {
    RETRY_FIRST.saturating_mul(1 << tries.min(8)).min(RETRY_MAX)
}

/// What a replaced engine was playing, for the engine that replaces it.
#[derive(Clone, Debug)]
pub enum PlaybackResume {
    /// The whole queue, its order and the position, from a live engine.
    Queue(Arc<Snapshot>),
    /// One track at a position.
    Track(LoadSpec),
}

/// An engine's queue and position.
#[derive(Clone, Debug)]
pub struct Snapshot {
    queue: Queue,
    position_ms: u32,
    playing: bool,
}

enum Msg {
    Command(PlayerCommand),
    Context {
        id: u64,
        spec: LoadSpec,
        result: Result<Vec<LocalTrack>>,
        /// Where in `result` the clicked row is ([`row_position`]).
        at: Option<usize>,
    },
    /// The song a load names, ready to start before its context is read.
    Early {
        id: u64,
        spec: LoadSpec,
        track: LocalTrack,
    },
    /// The context of a load that started early, read up to its song (or
    /// all of it, or nothing when it cannot be read).
    Placed {
        id: u64,
        tracks: Vec<LocalTrack>,
        /// Where in `tracks` the clicked row is ([`row_position`]).
        at: Option<usize>,
    },
    /// Later pages of the context a load started on its first page.
    ContextMore {
        id: u64,
        tracks: Vec<LocalTrack>,
    },
    Autoplay {
        id: u64,
        result: Result<Vec<LocalTrack>>,
    },
    /// The details of queued songs: `uris` as asked, `again` for the second
    /// and last ask.
    Tracks {
        uris: Vec<String>,
        again: bool,
        result: Result<Vec<LocalTrack>>,
    },
    Restore(Arc<Snapshot>),
    /// The system says the network is back: whatever waits for it tries
    /// again now.
    NetworkBack,
    Shutdown,
}

pub struct Engine {
    sender: Sender<Msg>,
    offline: Option<Arc<OfflineStore>>,
    state: Arc<Mutex<LocalState>>,
    queue: Arc<Mutex<Queue>>,
    volume: output::Volume,
    audio: Arc<AudioControl>,
    smooth_skip_armed: Arc<AtomicBool>,
    notify: Notify,
    shut: AtomicBool,
    /// Times the engine's thread has woken, for tests.
    #[cfg(test)]
    wakes: Arc<AtomicU64>,
}

/// Makes an output in place of the device's.
pub(crate) type SinkFactory = Arc<dyn Fn() -> Box<dyn AudioSink> + Send + Sync>;

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Engine {
    /// Starts the engine. Nothing plays, and no device opens, until a load.
    pub fn new(config: EngineConfig, catalog: Arc<dyn Catalog>, notify: Notify) -> Result<Self> {
        Self::with_exclusive(config, catalog, notify, exclusive::platform_opener())
    }

    /// As [`Engine::new`], with the device the bit-perfect output opens.
    pub(crate) fn with_exclusive(
        config: EngineConfig,
        catalog: Arc<dyn Catalog>,
        notify: Notify,
        exclusive: exclusive::Opener,
    ) -> Result<Self> {
        Self::with_outputs(config, catalog, notify, exclusive, None)
    }

    /// As [`Engine::with_exclusive`], with the output made by `make_sink`
    /// in place of the shared device output: tests play through to the
    /// end of songs without making a sound.
    pub(crate) fn with_outputs(
        config: EngineConfig,
        catalog: Arc<dyn Catalog>,
        notify: Notify,
        exclusive: exclusive::Opener,
        make_sink: Option<SinkFactory>,
    ) -> Result<Self> {
        let state = Arc::new(Mutex::new(LocalState {
            volume: config.initial_volume,
            connected: true,
            output: OutputStatus {
                bit_perfect_requested: config.bit_perfect,
                volume_locked: config.bit_perfect,
                ..OutputStatus::default()
            },
            ..LocalState::default()
        }));
        let mut fresh_queue = Queue::default();
        // Recent plays live beside the other state files; a test with no
        // state folder keeps them in memory.
        if let Some(dir) = config.volume_dir.parent() {
            fresh_queue.remember_in(dir.join("recent_plays.json"));
        }
        let queue = Arc::new(Mutex::new(fresh_queue));
        let volume = output::Volume::new(config.initial_volume);
        let audio = AudioControl::new(config.buffer_ms);
        let smooth_skip_armed = Arc::new(AtomicBool::new(false));
        let core_smooth_skip_armed = Arc::clone(&smooth_skip_armed);
        let (sender, receiver) = mpsc::channel();
        let cache = config.audio_cache_dir.as_ref().map(|dir| {
            // Kept in its own subfolder of the audio cache.
            Arc::new(ContentCache::new(
                dir.join("tidal"),
                config.audio_cache_limit,
            ))
        });
        let offline = config
            .offline_dir
            .clone()
            .map(|dir| Arc::new(OfflineStore::open(dir)));
        let stores = (cache, offline.clone());
        let parts = (
            config,
            catalog,
            Arc::clone(&state),
            Arc::clone(&queue),
            Arc::clone(&notify),
            volume.clone(),
            Arc::clone(&audio),
            sender.clone(),
        );
        #[cfg(test)]
        let wakes = Arc::new(AtomicU64::new(0));
        #[cfg(test)]
        let core_wakes = Arc::clone(&wakes);
        thread::Builder::new()
            .name("tidal-engine".into())
            .spawn(move || {
                // This thread writes the sound: it keeps ahead of other
                // work, whichever output it writes to.
                crate::sink::take_precedence();
                // Made here: the output and its converter stay on this thread.
                let (config, catalog, state, queue, notify, volume, audio, sender) = parts;
                let (cache, offline) = stores;
                Core {
                    source: None,
                    cache,
                    offline,
                    outgoing: None,
                    tail_energy: TailEnergy::default(),
                    catalog,
                    state,
                    queue,
                    notify,
                    volume,
                    audio,
                    smooth_skip_armed: core_smooth_skip_armed,
                    sender,
                    sink: None,
                    sink_running: false,
                    exclusive,
                    make_sink,
                    told_format: None,
                    current: None,
                    next: None,
                    playing: false,
                    announced: false,
                    sounded: false,
                    factor: 1.0,
                    prefer_album: false,
                    shuffle_since_load: None,
                    load_play: None,
                    load_steps: 0,
                    placing: None,
                    load_id: 0,
                    live_load: Arc::default(),
                    autoplay_id: None,
                    autoplay_back: 0,
                    autoplay_asked: false,
                    autoplay_waiting: false,
                    retry_at: None,
                    autoplay_retry_at: None,
                    tries: 0,
                    back_while_trying: false,
                    failures: 0,
                    last_report: Instant::now(),
                    waiting_since: None,
                    stalled: false,
                    replacement: None,
                    replacement_own: false,
                    carrier_ms: None,
                    replaced_at: None,
                    adaptive: config
                        .adaptive
                        .then(|| adaptive::Adaptive::new(config.quality)),
                    config,
                    looking_up: Default::default(),
                    look_up_again: None,
                    #[cfg(test)]
                    wakes: core_wakes,
                }
                .run(receiver)
            })
            .map_err(|error| anyhow!("unable to start the playback engine: {error}"))?;
        notify(EngineEvent::State(lock(&state).clone()));
        Ok(Self {
            sender,
            offline,
            state,
            queue,
            volume,
            audio,
            smooth_skip_armed,
            notify,
            shut: AtomicBool::new(false),
            #[cfg(test)]
            wakes,
        })
    }

    /// Times the engine's thread has woken, by a message or a timeout.
    #[cfg(test)]
    pub(crate) fn wakes(&self) -> u64 {
        self.wakes.load(Ordering::SeqCst)
    }

    pub fn command(&self, command: PlayerCommand) -> Result<()> {
        match command {
            PlayerCommand::Volume(volume) => return self.note_volume(volume, false),
            PlayerCommand::VolumePreview(volume) => return self.note_volume(volume, true),
            _ => {}
        }
        let skip_interrupt = matches!(command, PlayerCommand::Next)
            && self.smooth_skip_armed.load(Ordering::Relaxed);
        let interrupts_audio =
            command_interrupts_audio(&lock(&self.state), &command) && !skip_interrupt;
        if interrupts_audio {
            self.audio.interrupt();
        }
        let sent = self
            .sender
            .send(Msg::Command(command))
            .map_err(|_| anyhow!("the playback engine has stopped"));
        if interrupts_audio && sent.is_err() {
            self.audio.stopped();
        }
        sent
    }

    /// Applies a level at once. The kept level is reported; a preview, the
    /// slider mid-drag, is not.
    fn note_volume(&self, volume: u16, preview: bool) -> Result<()> {
        self.volume.set(volume);
        let snapshot = {
            let mut state = lock(&self.state);
            state.volume = volume;
            state.clone()
        };
        if !preview {
            (self.notify)(EngineEvent::State(snapshot));
        }
        Ok(())
    }

    /// The tracks kept for offline listening, when the engine keeps any.
    /// [`OfflineStore::download`] fills it; the engine plays what it holds
    /// without asking TIDAL.
    pub fn offline(&self) -> Option<Arc<OfflineStore>> {
        self.offline.clone()
    }

    /// The queue as it stands, with up to `next_up` songs of the context.
    pub fn queue(&self, next_up: usize) -> QueueView {
        lock(&self.queue).view(next_up)
    }

    /// Playback state to resume after replacing this engine.
    pub fn interrupted(&self) -> Option<Interrupted> {
        lock(&self.state).interrupted()
    }

    /// What this engine is heard at, kept past the engine itself: the next
    /// engine starts there.
    // The backend switches to this engine in the integration phase; until
    // then only the tests call it.
    #[allow(dead_code)]
    pub(crate) fn heard(&self) -> Heard {
        Heard::new(Arc::clone(&self.state))
    }

    /// The queue and position to pick up in the engine that replaces this.
    pub fn resume_point(&self) -> Option<PlaybackResume> {
        let interrupted = self.interrupted()?;
        let queue = lock(&self.queue).clone();
        if queue
            .current()
            .is_some_and(|current| current.uri == interrupted.uri)
        {
            return Some(PlaybackResume::Queue(Arc::new(Snapshot {
                queue,
                position_ms: interrupted.position_ms,
                playing: interrupted.playing,
            })));
        }
        Some(PlaybackResume::Track(LoadSpec {
            uris: vec![interrupted.uri],
            position_ms: interrupted.position_ms,
            play: interrupted.playing,
            ..LoadSpec::default()
        }))
    }

    pub fn resume(&self, resume: PlaybackResume) -> Result<()> {
        match resume {
            PlaybackResume::Queue(snapshot) => self
                .sender
                .send(Msg::Restore(snapshot))
                .map_err(|_| anyhow!("the playback engine has stopped")),
            PlaybackResume::Track(spec) => self.command(PlayerCommand::Load(spec)),
        }
    }

    /// The system says the network is back: a song waiting for it tries
    /// TIDAL again now rather than at its next try.
    pub fn network_back(&self) {
        let _ = self.sender.send(Msg::NetworkBack);
    }

    pub fn shutdown(&self) {
        if !self.shut.swap(true, Ordering::SeqCst) {
            let _ = self.sender.send(Msg::Shutdown);
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// How long a plugin's source for the playing song may take to have sound.
const SOURCE_PATIENCE: Duration = Duration::from_secs(5);

fn command_interrupts_audio(state: &LocalState, command: &PlayerCommand) -> bool {
    state.playback == Playback::Playing
        && matches!(
            command,
            PlayerCommand::Next | PlayerCommand::Previous | PlayerCommand::Load(_)
        )
}

fn set<T: PartialEq>(target: &mut T, value: T) -> bool {
    if *target == value {
        false
    } else {
        *target = value;
        true
    }
}

/// A song that started before its context was read: what the listener
/// asked of the queue meanwhile waits for the context.
struct Placing {
    uri: String,
    /// Songs to move by once the context is in: on for Next, or the song
    /// ending or failing, with nothing after it yet; back for Previous
    /// with nothing before it yet.
    steps: i32,
    /// The song stopped sounding for those moves: something starts once
    /// the context is in, the song itself again when they cancel out.
    waiting: bool,
}

/// The engine thread's state.
struct Core {
    config: EngineConfig,
    catalog: Arc<dyn Catalog>,
    /// Where tracks come from; made on this thread, since a blocking HTTP
    /// client must not be made or dropped inside the backend's runtime.
    source: Option<std::result::Result<Source, String>>,
    /// Played tracks kept on disk.
    cache: Option<Arc<ContentCache>>,
    /// Tracks kept for offline listening.
    offline: Option<Arc<OfflineStore>>,
    /// The previous track, fading out under the current one.
    outgoing: Option<Crossfade>,
    /// Tracks consecutive quiet outro audio for early quiet-tail crossfades.
    tail_energy: TailEnergy,
    state: Arc<Mutex<LocalState>>,
    queue: Arc<Mutex<Queue>>,
    notify: Notify,
    volume: output::Volume,
    audio: Arc<AudioControl>,
    smooth_skip_armed: Arc<AtomicBool>,
    sender: Sender<Msg>,
    sink: Option<Box<dyn AudioSink>>,
    sink_running: bool,
    /// Opens the device for the bit-perfect output.
    exclusive: exclusive::Opener,
    /// Makes the output in place of the usual chain, for tests.
    make_sink: Option<SinkFactory>,
    /// The track format the sink was last told.
    told_format: Option<StreamFormat>,
    current: Option<TrackStream>,
    /// The track after this one, loading ahead of time.
    next: Option<TrackStream>,
    /// Whether the listener wants sound.
    playing: bool,
    /// The current track's start has been reported.
    announced: bool,
    /// A song of this load has had sound: a song that cannot be played at
    /// the end of the context then goes on into autoplay, but a load whose
    /// only song cannot be played does not start some other music.
    sounded: bool,
    factor: f64,
    prefer_album: bool,
    /// Shuffle as the listener set it after the latest load was asked for:
    /// a context still being read starts in this mode, not the one the
    /// load was asked with.
    shuffle_since_load: Option<bool>,
    /// Whether the load still resolving plays when its song starts: the
    /// load's own wish, turned round by Play or Space meanwhile. `None`
    /// with no load waiting for its song.
    load_play: Option<bool>,
    /// Next (one on) and Previous (one back) pressed while a load still
    /// waits for its song: they move from that song once it is known, in
    /// the context it starts, never in the queue it replaces.
    load_steps: i32,
    /// The song the latest load named plays already while its context is
    /// read up to it ([`Msg::Early`]).
    placing: Option<Placing>,
    load_id: u64,
    /// `load_id` as workers read it, so a context still being read page by
    /// page stops once another load replaces it.
    live_load: Arc<AtomicU64>,
    autoplay_id: Option<u64>,
    /// How many songs back from the last one autoplay was seeded with.
    autoplay_back: usize,
    /// Autoplay was asked ahead of this song's end. Once is enough: an
    /// answer of nothing is not asked again on every packet.
    autoplay_asked: bool,
    /// The context ended and waits for autoplay's answer.
    autoplay_waiting: bool,
    /// The playing song could not reach TIDAL: it stays the playing song,
    /// at its position, and is opened again then.
    retry_at: Option<Instant>,
    /// The context ended while TIDAL could not be reached: autoplay is
    /// asked again then.
    autoplay_retry_at: Option<Instant>,
    /// Tries to reach TIDAL that failed in a row, for the wait before the
    /// next ([`retry_pause`]).
    tries: u32,
    /// The system said the network is back while a try to reach TIDAL was
    /// on its way: should that try fail, the next one goes at once.
    back_while_trying: bool,
    failures: u32,
    last_report: Instant,
    /// When the playing song began waiting for its next sound.
    waiting_since: Option<Instant>,
    /// It has waited past [`STALL`] and shows as loading.
    stalled: bool,
    /// The playing track's URI and the plugin source it plays from in
    /// place of TIDAL's stream ([`PlayerCommand::ReplaceAudio`]).
    replacement: Option<(String, String)>,
    /// That source is a song of the plugin's own: it ends without a next
    /// song ([`PlayerCommand::ReplaceAudio`]).
    replacement_own: bool,
    /// Where the TIDAL song was when the plugin's own song took its place.
    carrier_ms: Option<u32>,
    /// When the playing song was opened from that source, until it has
    /// sound.
    replaced_at: Option<Instant>,
    /// The quality the next song streams at, with adaptive streaming on.
    adaptive: Option<adaptive::Adaptive>,
    /// Queued songs whose details are being asked of TIDAL: a song queued
    /// again meanwhile is not asked twice.
    looking_up: std::collections::HashSet<String>,
    /// Queued songs TIDAL gave no details for, asked once more then.
    look_up_again: Option<(Instant, Vec<String>)>,
    #[cfg(test)]
    wakes: Arc<AtomicU64>,
}

impl Core {
    fn run(mut self, receiver: Receiver<Msg>) {
        loop {
            let first = match self.idle_time() {
                // Nothing to look at until a message comes.
                None => receiver.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(timeout) if timeout.is_zero() => {
                    receiver.try_recv().map_err(|error| match error {
                        mpsc::TryRecvError::Empty => RecvTimeoutError::Timeout,
                        mpsc::TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
                    })
                }
                Some(timeout) => receiver.recv_timeout(timeout),
            };
            #[cfg(test)]
            self.wakes.fetch_add(1, Ordering::SeqCst);
            match first {
                Ok(Msg::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(message) => {
                    if !self.handle(message) {
                        break;
                    }
                    let mut stop = false;
                    while let Ok(message) = receiver.try_recv() {
                        if matches!(message, Msg::Shutdown) || !self.handle(message) {
                            stop = true;
                            break;
                        }
                    }
                    if stop {
                        break;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.step();
            self.refresh_smooth_skip_armed();
        }
        self.smooth_skip_armed.store(false, Ordering::Relaxed);
        lock(&self.queue).flush_recent();
        self.current = None;
        self.next = None;
        self.config.video.hub.set_playing(false);
        let mut state = lock(&self.state);
        state.playback = Playback::Stopped;
        state.position_at = None;
        state.loading = false;
    }

    /// How long to wait for a message before looking at the audio again;
    /// `None` while nothing can change without one: no song, or a paused
    /// song whose sound is ready ([`Self::step`] does nothing then).
    fn idle_time(&mut self) -> Option<Duration> {
        let audio = self.audio_idle_time();
        let Some((at, _)) = &self.look_up_again else {
            return audio;
        };
        let look_up = at.saturating_duration_since(Instant::now());
        Some(audio.map_or(look_up, |audio| audio.min(look_up)))
    }

    /// [`Self::idle_time`] for the playing song alone.
    fn audio_idle_time(&mut self) -> Option<Duration> {
        // Waiting for the network: nothing to do until the next try.
        if let Some(at) = self.retry_at.or(self.autoplay_retry_at) {
            return Some(at.saturating_duration_since(Instant::now()));
        }
        let stream = self.current.as_mut()?;
        if !stream.ready() {
            if self.announced && !self.playing && self.replaced_at.is_none() {
                // Paused while its sound loads: nothing waits on it.
                return Some(PAUSED_LOOK);
            }
            // Decoding or downloading: look again soon.
            Some(Duration::from_millis(5))
        } else if self.playing || !self.announced {
            Some(Duration::ZERO)
        } else {
            None
        }
    }

    fn report(&mut self) {
        self.last_report = Instant::now();
        let delay = self.audio.output_delay().as_millis() as u32;
        let snapshot = {
            let mut state = lock(&self.state);
            state.output_delay_ms = delay;
            state.clone()
        };
        self.config
            .video
            .hub
            .set_playing(snapshot.playback == Playback::Playing);
        (self.notify)(EngineEvent::State(snapshot));
    }

    fn update(&mut self, change: impl FnOnce(&mut LocalState) -> bool) {
        let changed = change(&mut lock(&self.state));
        if changed {
            self.report();
        }
    }

    fn source(&mut self) -> std::result::Result<Source, String> {
        let config = &self.config;
        let catalog = &self.catalog;
        let (cache, offline) = (&self.cache, &self.offline);
        self.source
            .get_or_insert_with(|| {
                stream_client(&config.proxy).map(|client| Source::Remote {
                    catalog: Arc::clone(catalog),
                    quality: config.quality,
                    chosen: config.quality,
                    client,
                    cache: cache.clone(),
                    offline: offline.clone(),
                    video: config.video.clone(),
                })
            })
            .clone()
    }

    /// Opens a song to play next, at the quality adaptive streaming has
    /// for it.
    fn open(&mut self, track: LocalTrack, start_ms: u32) -> TrackStream {
        self.open_at(track, start_ms, None)
    }

    /// Opens a song; `keep` is the quality it already played at, for the
    /// same song opened again (a song changes quality only between songs).
    fn open_at(&mut self, track: LocalTrack, start_ms: u32, keep: Option<Quality>) -> TrackStream {
        if let Some((_, url)) = self
            .replacement
            .as_ref()
            .filter(|(uri, _)| *uri == track.uri)
        {
            let url = url.clone();
            return match stream_client(&self.config.proxy) {
                Ok(client) => TrackStream::open(Source::Replaced { client, url }, track, start_ms),
                Err(error) => TrackStream::failed(track, error),
            };
        }
        let wanted = keep.unwrap_or_else(|| self.next_quality());
        if wanted != self.config.quality && !video::is_video_uri(&track.uri) {
            log::info!(
                "{} is asked at {} (adaptive streaming; chosen {})",
                track.uri,
                wanted.api_name(),
                self.config.quality.api_name()
            );
        }
        match self.source() {
            Ok(mut source) => {
                if let Source::Remote { quality, .. } = &mut source {
                    *quality = wanted;
                }
                TrackStream::open(source, track, start_ms)
            }
            Err(error) => TrackStream::failed(track, error),
        }
    }

    /// The quality to ask the next song at: the chosen one, or with
    /// adaptive streaming on, what the playing song's download says the
    /// connection keeps up with.
    fn next_quality(&mut self) -> Quality {
        let Some(adaptive) = &mut self.adaptive else {
            return self.config.quality;
        };
        let Some(stream) = self
            .current
            .as_ref()
            .filter(|stream| stream.asked().is_some())
        else {
            return adaptive.quality();
        };
        // Nothing came off the network for a song played from a kept copy.
        let Some(reading) = stream.meter().take().filter(|reading| reading.bytes > 0) else {
            return adaptive.quality();
        };
        // The stream's own rate, once all of it is in, for the quality
        // TIDAL gave.
        let whole = reading
            .whole
            .zip(stream.duration_ms().filter(|ms| *ms > 0))
            .zip(stream.format().and_then(|format| format.quality))
            .map(|((bytes, ms), quality)| (quality, bytes * 8 * 1000 / u64::from(ms)));
        let sample = adaptive::Sample {
            bytes: reading.bytes,
            micros: reading.micros,
            finished: reading.finished,
            stalled: false,
            stream: whole,
        };
        let kbps = (reading.bytes * 8 * 1000)
            .checked_div(reading.micros)
            .unwrap_or_default();
        log::info!(
            "adaptive streaming: {} came at {kbps} kbit/s ({} bytes in {} ms{})",
            stream.track.uri,
            reading.bytes,
            reading.micros / 1000,
            if reading.finished { ", all of it" } else { "" }
        );
        if let Some(quality) = adaptive.observe(sample) {
            log::info!(
                "adaptive streaming: the next songs stream at {} (the connection gave {kbps} kbit/s)",
                quality.api_name()
            );
        }
        adaptive.quality()
    }

    /// Returns false to stop the engine.
    fn handle(&mut self, message: Msg) -> bool {
        match message {
            Msg::Command(command) => self.command(command),
            Msg::Context {
                id,
                spec,
                result,
                at,
            } => {
                if id == self.load_id {
                    self.context_loaded(spec, result, at);
                }
            }
            Msg::Early { id, spec, track } => {
                if id == self.load_id {
                    self.start_early(spec, track);
                }
            }
            Msg::Placed { id, tracks, at } => {
                if id == self.load_id {
                    self.placed(tracks, at);
                }
            }
            Msg::ContextMore { id, tracks } => {
                if id == self.load_id && lock(&self.queue).extend_context(tracks) {
                    self.check_preload();
                    self.update(|_| true);
                }
            }
            Msg::Autoplay { id, result } => self.autoplay_answered(id, result),
            Msg::Tracks {
                uris,
                again,
                result,
            } => self.tracks_found(uris, again, result),
            Msg::Restore(snapshot) => self.restore(&snapshot),
            Msg::NetworkBack => {
                let now = Instant::now();
                if self.retry_at.is_some() {
                    log::info!("the network is back; trying TIDAL again");
                    self.retry_at = Some(now);
                } else if self.tries > 0 {
                    // A try is on its way, asked while the network was
                    // still away: if it fails, the next goes at once.
                    self.back_while_trying = true;
                }
                if self.autoplay_retry_at.is_some() {
                    self.autoplay_retry_at = Some(now);
                }
                self.tries = 0;
            }
            Msg::Shutdown => return false,
        }
        true
    }

    fn command(&mut self, command: PlayerCommand) {
        match command {
            PlayerCommand::SetBlocked(blocked) => {
                lock(&self.queue).set_blocked(blocked);
                self.check_preload();
            }
            PlayerCommand::Toggle => self.toggle(),
            PlayerCommand::Play => self.set_playing(true),
            PlayerCommand::Pause => self.set_playing(false),
            PlayerCommand::Next => self.next_track(),
            PlayerCommand::Previous => self.previous(),
            PlayerCommand::ClearQueue => {
                lock(&self.queue).clear_queued();
                self.check_preload();
            }
            PlayerCommand::AddToQueue(uri) => {
                // A song the queue holds already (one the app cleared to
                // reorder Playing next, or one of the context) keeps its
                // details; only a new one is looked up.
                let known = lock(&self.queue).known(&uri);
                let look_up = known.is_none();
                lock(&self.queue).add(known.unwrap_or_else(|| LocalTrack {
                    uri: uri.clone(),
                    ..LocalTrack::default()
                }));
                self.check_preload();
                if look_up {
                    self.look_up(vec![uri], false);
                }
            }
            PlayerCommand::SkipContext { uri, occurrence } => {
                lock(&self.queue).skip_context(&uri, occurrence);
                self.check_preload();
            }
            PlayerCommand::Seek(position_ms) => self.seek(position_ms),
            PlayerCommand::Volume(volume) | PlayerCommand::VolumePreview(volume) => {
                self.volume.set(volume);
                self.update(|state| set(&mut state.volume, volume));
            }
            PlayerCommand::Shuffle(shuffle) => {
                self.shuffle_since_load = Some(shuffle);
                let prefer_album = {
                    let mut queue = lock(&self.queue);
                    queue.set_shuffle(shuffle);
                    prefer_album_gain(queue.context_uri(), shuffle, queue.is_autoplay())
                };
                self.prefer_album = prefer_album;
                self.check_preload();
                self.update(|state| set(&mut state.shuffle, shuffle));
            }
            PlayerCommand::Repeat(mode) => {
                lock(&self.queue).set_repeat(mode);
                self.check_preload();
                self.update(|state| set(&mut state.repeat, mode));
            }
            PlayerCommand::Load(spec) => self.load(spec),
            PlayerCommand::ReplaceAudio {
                uri,
                url,
                own,
                carrier,
            } => self.replace_audio(uri, url.map(|u| u.0), own, carrier.map(|track| *track)),
            PlayerCommand::PreloadNext => self.preload_next_now(),
            PlayerCommand::PreloadTrack(uri) => self.preload_uri(uri),
            PlayerCommand::Transfer => {}
        }
    }

    /// Asks TIDAL, on a worker, for the details of queued songs added by
    /// their address alone, unless an ask for them is on its way already.
    fn look_up(&mut self, uris: Vec<String>, again: bool) {
        let uris: Vec<String> = uris
            .into_iter()
            .filter(|uri| self.looking_up.insert(uri.clone()))
            .collect();
        if uris.is_empty() {
            return;
        }
        let catalog = Arc::clone(&self.catalog);
        let offline = self.offline.clone();
        let sender = self.sender.clone();
        spawn_worker(move || {
            let result = catalog
                .tracks(&uris)
                .or_else(|error| offline_tracks(offline.as_deref(), &uris).ok_or(error));
            let _ = sender.send(Msg::Tracks {
                uris,
                again,
                result,
            });
        });
    }

    /// TIDAL's answer for queued songs fills their slots. A song it gave
    /// nothing for (a busy moment, the network away) is asked once more a
    /// little later, so its slot does not stay bare.
    fn tracks_found(&mut self, uris: Vec<String>, again: bool, result: Result<Vec<LocalTrack>>) {
        for uri in &uris {
            self.looking_up.remove(uri);
        }
        let tracks = result.unwrap_or_else(|error| {
            log::warn!("queued track metadata: {error:#}");
            Vec::new()
        });
        lock(&self.queue).fill(&tracks);
        if let Some(current) = &self.current
            && let Some(track) = tracks.iter().find(|t| t.uri == current.track.uri)
        {
            let track = track.clone();
            self.update(|state| {
                if state.track.as_ref().is_some_and(|t| t.title.is_empty()) {
                    state.track = Some(track);
                    true
                } else {
                    false
                }
            });
        }
        let missing: Vec<String> = {
            let queue = lock(&self.queue);
            uris.into_iter()
                .filter(|uri| !tracks.iter().any(|track| &track.uri == uri) && queue.lacks(uri))
                .collect()
        };
        if missing.is_empty() {
            return;
        }
        if again {
            log::warn!("no details for queued songs {missing:?}");
            return;
        }
        match &mut self.look_up_again {
            Some((_, later)) => later.extend(missing),
            None => self.look_up_again = Some((Instant::now() + LOOK_UP_AGAIN, missing)),
        }
    }

    fn bump_load(&mut self) {
        self.load_id += 1;
        self.live_load.store(self.load_id, Ordering::SeqCst);
    }

    fn load(&mut self, spec: LoadSpec) {
        self.bump_load();
        self.shuffle_since_load = None;
        self.placing = None;
        self.load_play = Some(spec.play);
        self.load_steps = 0;
        let id = self.load_id;
        self.autoplay_id = None;
        self.autoplay_waiting = false;
        self.end_network_wait();
        self.sounded = false;
        // The old track stops feeding the output while the new one resolves,
        // so it cannot end and move the queue on in the meantime.
        self.current = None;
        self.drop_next();
        self.outgoing = None;
        self.tail_energy.reset();
        if spec.context_uri.is_none() && spec.uris.is_empty() {
            self.load_play = None;
            self.stop_sink();
            self.audio.stopped();
            self.update(|state| set(&mut state.error, Some("Nothing to play".into())));
            return;
        }
        if !spec.play {
            self.stop_sink();
        }
        if let Some(repeat) = spec.repeat {
            lock(&self.queue).set_repeat(repeat);
        }
        let repeat = lock(&self.queue).repeat();
        log::info!(
            "loading {} ({} songs named, autoplay {}, play {})",
            spec.context_uri.as_deref().unwrap_or("a list of songs"),
            spec.uris.len(),
            spec.autoplay,
            spec.play
        );
        let play = spec.play;
        self.update(|state| {
            if state.playback == Playback::Stopped {
                state.playback = Playback::Loading;
            }
            state.held_paused = !play;
            state.loading = true;
            state.error = None;
            state.repeat = repeat;
            true
        });
        // A single-track play whose metadata is already known starts immediately
        // without a redundant track-lookup round-trip to TIDAL.
        if !spec.autoplay
            && spec.fallback.is_empty()
            && let Some(context) = spec.context_uri.as_deref()
            && crate::util::uri_kind(context) == Some("track")
            && let Some(track) = spec
                .offset_track
                .as_deref()
                .filter(|track| track.uri == context)
                .cloned()
        {
            self.context_loaded(spec, Ok(vec![track]), Some(0));
            return;
        }
        let catalog = Arc::clone(&self.catalog);
        let offline = self.offline.clone();
        let sender = self.sender.clone();
        let live = Arc::clone(&self.live_load);
        let queue = Arc::clone(&self.queue);
        spawn_worker(move || {
            if streams_in_pages(&spec) {
                load_in_pages(
                    catalog.as_ref(),
                    offline.as_deref(),
                    &queue,
                    &live,
                    id,
                    spec,
                    &sender,
                );
                return;
            }
            if let Some((target_idx, track)) = early_list_track(&spec) {
                load_list_early(
                    catalog.as_ref(),
                    offline.as_deref(),
                    &live,
                    id,
                    spec,
                    target_idx,
                    track,
                    &sender,
                );
                return;
            }
            let result = resolve_or_fall_back(catalog.as_ref(), offline.as_deref(), &spec);
            let _ = sender.send(Msg::Context {
                id,
                spec,
                result,
                at: None,
            });
        });
    }

    fn context_loaded(
        &mut self,
        spec: LoadSpec,
        result: Result<Vec<LocalTrack>>,
        at: Option<usize>,
    ) {
        let tracks = match result {
            Ok(tracks) => tracks,
            Err(error) if spec.autoplay => {
                // The music that ended stays ended; there is nothing wrong
                // to tell the listener about.
                log::warn!("autoplay has nothing to follow with: {error:#}");
                self.stop_draining();
                return;
            }
            Err(error) => {
                log::warn!("unable to load playback: {error:#}");
                self.load_failed(format!("{error:#}"));
                return;
            }
        };
        // The clicked row's own entry, for a song listed more than once;
        // otherwise the song's first entry.
        let start = if let Some(at) = at {
            Start::Index(at)
        } else if let Some(uri) = spec.offset_uri.clone() {
            Start::Uri(uri)
        } else if let Some(index) = spec.offset_index {
            Start::Index(index as usize)
        } else {
            Start::Beginning
        };
        // Shuffle switched while the context was read (a song far down a
        // long playlist waits for every page before it) is the mode it
        // starts in: the load's own mode is older than the listener's.
        let shuffle = self
            .shuffle_since_load
            .take()
            .unwrap_or_else(|| spec.shuffle.unwrap_or(false));
        let context_uri = spec.context_uri.clone();
        let named = spec.offset_uri.is_some() || spec.offset_index.is_some();
        let first = {
            let mut queue = lock(&self.queue);
            // A load that finds nothing to play must leave the queue as it
            // was: the playing song keeps its own context.
            let before = (!spec.autoplay).then(|| queue.clone());
            // A station never brings back what played lately.
            let tracks = if spec.autoplay {
                queue.autoplay_fresh(tracks)
            } else {
                tracks
            };
            let first = queue.load(context_uri.clone(), tracks, start, shuffle);
            // A context of nothing but blocked songs has nothing to play
            // either, unless the listener named one.
            let first = first.filter(|first| named || !queue.blocked().hit(first));
            queue.follow_order(&spec.order, &spec.played);
            // A station plays on like autoplay's continuation.
            queue.set_autoplay(spec.autoplay);
            if let (None, Some(before)) = (&first, before) {
                *queue = before;
            }
            first
        };
        let Some(first) = first else {
            if spec.autoplay {
                log::info!("autoplay has nothing to follow with");
                self.stop_draining();
            } else {
                self.load_failed("There is nothing to play here".into());
            }
            return;
        };
        let steps = std::mem::take(&mut self.load_steps);
        if steps == 0 {
            return self.begin_load(first, shuffle, &spec, spec.position_ms);
        }
        // Next or Previous while the song was on its way: the song it
        // leads to starts instead, from its beginning.
        log::info!("moving {steps} from {} as asked while it loaded", first.uri);
        let target = step(&mut lock(&self.queue), first, steps);
        match target {
            Some(track) => self.begin_load(track, shuffle, &spec, 0),
            None => {
                self.playing = self.load_play.take().unwrap_or(spec.play);
                self.update(|state| set(&mut state.shuffle, shuffle));
                self.context_ended(false);
            }
        }
    }

    /// Starts a load's first song, playing as the listener last asked.
    fn begin_load(&mut self, first: LocalTrack, shuffle: bool, spec: &LoadSpec, position_ms: u32) {
        self.prefer_album = prefer_album_gain(spec.context_uri.as_deref(), shuffle, spec.autoplay);
        self.update(|state| set(&mut state.shuffle, shuffle));
        self.next = None;
        self.failures = 0;
        let play = self.load_play.take().unwrap_or(spec.play);
        self.start_track(first, position_ms, play, false);
    }

    /// The song the load names starts now, alone in its context, while the
    /// context is read up to it: a row far down a long playlist plays at
    /// once instead of after every page before it. [`Self::placed`] puts
    /// the context around it.
    fn start_early(&mut self, spec: LoadSpec, track: LocalTrack) {
        let shuffle = self
            .shuffle_since_load
            .take()
            .unwrap_or_else(|| spec.shuffle.unwrap_or(false));
        let uri = track.uri.clone();
        let first = {
            let mut queue = lock(&self.queue);
            let start = Start::Uri(uri.clone());
            let first = queue.load(spec.context_uri.clone(), vec![track], start, shuffle);
            queue.set_autoplay(false);
            // Alone until its context is placed round it: Next, Previous
            // and its end wait for that context, also with Repeat all.
            queue.hold_for_context(true);
            first
        };
        let Some(first) = first else {
            return;
        };
        let steps = std::mem::take(&mut self.load_steps);
        self.placing = Some(Placing {
            uri: uri.clone(),
            steps,
            waiting: steps != 0,
        });
        if steps != 0 {
            // Next or Previous came before the song could start: it does
            // not start, and the move waits for the context, in silence.
            log::info!("{uri} waits for its context: moving {steps} from it was asked");
            self.playing = self.load_play.take().unwrap_or(spec.play);
            if !self.playing {
                self.stop_sink();
            }
            let held = !self.playing;
            self.update(|state| {
                let mut changed = set(&mut state.shuffle, shuffle);
                changed |= set(&mut state.held_paused, held);
                changed |= set(&mut state.loading, true);
                changed
            });
            return;
        }
        log::info!("{uri} starts before the rest of its context is read");
        self.begin_load(first, shuffle, &spec, spec.position_ms);
    }

    /// The context of a song that started early is in: the queue holds it
    /// around that song, and what the listener asked meanwhile (Next, or
    /// the song's end) moves on now.
    fn placed(&mut self, tracks: Vec<LocalTrack>, at: Option<usize>) {
        let Some(placing) = self.placing.take() else {
            return;
        };
        let placed = lock(&self.queue).place(tracks, &placing.uri, at);
        if !placed {
            log::warn!(
                "the context of {} could not be placed around it",
                placing.uri
            );
        }
        // A song with nothing after it yet took the row's details only.
        let current = lock(&self.queue).current().cloned();
        if let Some(current) = current {
            self.update(|state| match &mut state.track {
                Some(track) if track.uri == current.uri && track.title.is_empty() => {
                    *track = current;
                    true
                }
                _ => false,
            });
        }
        self.check_preload();
        self.update(|_| true);
        if !placing.waiting {
            return;
        }
        let from = lock(&self.queue).current().cloned();
        let target = from.and_then(|from| step(&mut lock(&self.queue), from, placing.steps));
        match target {
            Some(track) => {
                let play = self.playing;
                self.start_track(track, 0, play, false);
            }
            None => self.context_ended(false),
        }
    }

    /// Next (`step` 1), the end of the song (1), or Previous (-1) with no
    /// song there yet while the context of a song that started early is
    /// still being read: the move waits for the context, in silence.
    /// `false` when nothing is read.
    fn wait_for_context(&mut self, step: i32, natural: bool) -> bool {
        let Some(placing) = &mut self.placing else {
            return false;
        };
        placing.steps += step;
        placing.waiting = true;
        log::info!("the song {step} from here waits for the rest of the context");
        self.current = None;
        self.drop_next();
        self.outgoing = None;
        self.tail_energy.reset();
        if natural {
            self.drain_sink();
        } else {
            self.stop_sink();
        }
        self.update(|state| set(&mut state.loading, true));
        true
    }

    fn load_failed(&mut self, error: String) {
        self.load_play = None;
        self.audio.stopped();
        let has_track = self.current.is_some();
        if !has_track {
            // Nothing plays: the device stops asking for sound, as at any
            // other stop, rather than run on silent until the next Play.
            self.playing = false;
            self.stop_sink();
        }
        self.update(|state| {
            state.error = Some(error);
            state.loading = false;
            if !has_track {
                state.playback = Playback::Stopped;
                state.position_at = None;
            }
            true
        });
    }

    /// Makes `track` the playing one. `natural` is the end of the previous
    /// track, which keeps the output running for a gapless join.
    fn start_track(&mut self, track: LocalTrack, position_ms: u32, play: bool, natural: bool) {
        self.end_network_wait();
        let preloaded = self
            .next
            .take()
            .filter(|next| position_ms == 0 && next.track.uri == track.uri)
            // One loaded ahead while TIDAL could not be reached asks again.
            .and_then(|mut next| match next.status() {
                Status::Failed(error) if catalog::is_unreachable(&error) => None,
                _ => Some(next),
            });
        if !natural {
            self.outgoing = None;
        }
        self.tail_energy.reset();
        if !play {
            self.stop_sink();
        } else if natural && !self.config.gapless && self.outgoing.is_none() {
            self.drain_sink();
        }
        log::info!(
            "next song {} at {position_ms} ms ({}{})",
            track.uri,
            if natural {
                "the last one ended"
            } else {
                "chosen"
            },
            if preloaded.is_some() {
                ", loaded ahead"
            } else {
                ""
            }
        );
        // A plugin's source is for the song it was given for (played again
        // with repeat, it stays, as TIDAL's player keeps its element).
        if self
            .replacement
            .as_ref()
            .is_some_and(|(uri, _)| *uri != track.uri)
        {
            self.replacement = None;
            self.replacement_own = false;
        }
        let preloaded = preloaded.filter(|_| self.replacement.is_none());
        let stream = match preloaded {
            Some(stream) => stream,
            None => self.open(track.clone(), position_ms),
        };
        self.replaced_at = self.replacement.is_some().then(Instant::now);
        self.current = Some(stream);
        self.announced = false;
        self.waiting_since = None;
        self.stalled = false;
        self.autoplay_asked = false;
        self.playing = play;
        let context_uri = lock(&self.queue).context_uri().map(str::to_string);
        self.update(|state| {
            state.context_uri = context_uri;
            state.replay_pending = state
                .track
                .as_ref()
                .is_some_and(|previous| previous.uri == track.uri);
            state.track = Some(track);
            state.track_sequence = state.track_sequence.wrapping_add(1);
            state.preloading = None;
            state.error = None;
            state.loading = true;
            state.format = None;
            state.position_ms = position_ms;
            state.position_at = None;
            state.held_paused = !play;
            state.replace_failed = false;
            if state.playback == Playback::Stopped {
                state.playback = Playback::Loading;
            }
            true
        });
    }

    /// Reports the current track as started, once it has sound ready.
    fn announce(&mut self) {
        self.announced = true;
        self.replaced_at = None;
        self.sounded = true;
        self.failures = 0;
        self.tries = 0;
        self.back_while_trying = false;
        let Some(stream) = &self.current else {
            return;
        };
        let position_ms = stream.held_position().unwrap_or(stream.position_ms());
        let loudness = stream.loudness().unwrap_or_default();
        let duration = stream.duration_ms();
        let format = stream.format().cloned();
        log::info!(
            "{} has sound at {position_ms} ms of {}: {}",
            stream.track.uri,
            duration.map_or_else(|| "an unknown length".to_string(), |ms| format!("{ms} ms")),
            format.as_ref().map_or_else(
                || "unknown format".to_string(),
                |format| format!(
                    "{} {} Hz {:?} from {:?}",
                    format.codec, format.sample_rate, format.quality, format.origin
                )
            )
        );
        // Bit-perfect plays the samples as they are: no ReplayGain.
        self.factor = if self.config.normalisation && !self.config.bit_perfect {
            loudness.factor(self.prefer_album)
        } else {
            1.0
        };
        self.audio.handle_event(OutputEvent::TrackChanged);
        let playing = self.playing;
        let own_length = duration.filter(|_| self.replacement_own);
        self.update(|state| {
            state.loading = false;
            state.position_ms = position_ms;
            state.playback = if playing {
                Playback::Playing
            } else {
                Playback::Paused
            };
            state.position_at = playing.then(Instant::now);
            state.format = format;
            if let Some(track) = &mut state.track
                && track.duration_ms == 0
                && let Some(duration) = duration
            {
                track.duration_ms = duration;
            }
            if std::mem::take(&mut state.replay_pending) {
                state.seek_sequence = state.seek_sequence.wrapping_add(1);
            }
            state.source_ms = own_length;
            // Back online: the wait is over.
            if state.error.as_deref() == Some(NETWORK_WAIT) {
                state.error = None;
            }
            true
        });
    }

    /// Moves the audio along: starts a loaded track, writes one packet,
    /// handles the end, preloads, and reports the position.
    fn step(&mut self) {
        if self
            .look_up_again
            .as_ref()
            .is_some_and(|(at, _)| Instant::now() >= *at)
            && let Some((_, uris)) = self.look_up_again.take()
        {
            let uris: Vec<String> = {
                let queue = lock(&self.queue);
                uris.into_iter().filter(|uri| queue.lacks(uri)).collect()
            };
            self.look_up(uris, true);
        }
        if let Some(at) = self.autoplay_retry_at
            && Instant::now() >= at
        {
            self.autoplay_retry_at = None;
            log::info!("asking for autoplay again");
            self.ask_autoplay(self.autoplay_back);
        }
        if let Some(at) = self.retry_at {
            if Instant::now() < at {
                return;
            }
            // The same song, from where it was: opened again, it asks TIDAL
            // again (a kept copy needs nothing of it).
            log::info!("trying TIDAL again for the playing song");
            self.retry_at = None;
            self.reopen(None);
            return;
        }
        let Some(stream) = &mut self.current else {
            return;
        };
        if !stream.ready() {
            return self.waiting();
        }
        self.waiting_since = None;
        if self.stalled {
            self.stall_over();
        }
        let Some(stream) = &mut self.current else {
            return;
        };
        if !self.announced {
            match stream.status() {
                Status::Failed(error) => return self.failed(error),
                Status::Ended => return self.track_ended(),
                Status::Audio | Status::Pending => self.announce(),
            }
        }
        if !self.playing {
            return;
        }
        let Some(stream) = &mut self.current else {
            return;
        };
        // The position is where the packet starts, and the output says how long
        // that waits from now: writing it can take the packet's whole length.
        let handed_over = Instant::now();
        let polled = loop {
            match stream.poll() {
                Poll::Pcm {
                    rate, mut samples, ..
                } => {
                    if let Some(outgoing) = &mut self.outgoing
                        && outgoing.is_trimming_incoming()
                    {
                        if self.factor != 1.0 {
                            for sample in &mut samples {
                                *sample *= self.factor;
                            }
                        }
                        if outgoing.trim_incoming_silence(&mut samples) {
                            continue;
                        }
                        break Some((rate, samples, true));
                    }
                    break Some((rate, samples, false));
                }
                Poll::Pending => {
                    if let Some(outgoing) = &mut self.outgoing {
                        outgoing.stop_trimming_incoming();
                    }
                    break None;
                }
                Poll::Ended => return self.track_ended(),
                Poll::Failed(error) => return self.failed(error),
            }
        };
        if let Some((rate, samples, already_scaled)) = polled {
            self.write_scaled(rate, samples, already_scaled);
        }
        self.preload();
        self.maybe_crossfade();
        if self.playing && self.last_report.elapsed() >= REPORT {
            let position_ms = self.current.as_ref().map_or(0, TrackStream::position_ms);
            {
                let mut state = lock(&self.state);
                state.position_ms = position_ms;
                state.position_at = Some(handed_over);
            }
            self.report();
        }
    }

    /// The playing song has nothing to play yet: once that has lasted
    /// [`STALL`], it shows as loading, at the position it reached, so the
    /// interface does not count on past sound that is not playing and then
    /// jump back.
    fn waiting(&mut self) {
        // A plugin's source that does not answer soon (the listener's own
        // server is off) gives way to TIDAL's stream, rather than leave the
        // song silent while the download rides out an outage.
        if self
            .replaced_at
            .is_some_and(|at| at.elapsed() >= SOURCE_PATIENCE)
        {
            self.replaced_at = None;
            return self.failed("it did not answer".into());
        }
        if !self.announced || !self.playing || self.stalled {
            return;
        }
        let since = *self.waiting_since.get_or_insert_with(Instant::now);
        if since.elapsed() < STALL {
            return;
        }
        log::info!("the song waits for the network");
        self.stalled = true;
        // Ran dry while its download runs: the network is behind, and the
        // next song is asked lower. Nothing changes for this one.
        if let Some(adaptive) = &mut self.adaptive
            && self
                .current
                .as_ref()
                .is_some_and(|stream| stream.asked().is_some() && stream.meter().running())
            && let Some(quality) = adaptive.observe(adaptive::Sample::stall())
        {
            log::info!(
                "adaptive streaming: the next songs stream at {} (the song ran dry)",
                quality.api_name()
            );
        }
        let position_ms = self.current.as_ref().map_or(0, TrackStream::position_ms);
        self.update(|state| {
            state.loading = true;
            state.position_ms = position_ms;
            state.position_at = None;
            true
        });
    }

    /// Sound again after a stall: the song plays on from where it held.
    fn stall_over(&mut self) {
        self.stalled = false;
        let position_ms = self.current.as_ref().map_or(0, |stream| {
            stream.held_position().unwrap_or(stream.position_ms())
        });
        let playing = self.playing;
        self.update(|state| {
            state.loading = false;
            state.position_ms = position_ms;
            state.position_at = playing.then(Instant::now);
            true
        });
    }

    fn write_scaled(&mut self, rate: u32, mut samples: Vec<f64>, already_scaled: bool) {
        if !already_scaled && self.factor != 1.0 {
            for sample in &mut samples {
                *sample *= self.factor;
            }
        }
        if let Some(outgoing) = &mut self.outgoing {
            outgoing.mix_at(rate, &mut samples);
            if outgoing.finished() {
                self.outgoing = None;
            }
        } else if self.crossfade_ms() > 0 {
            self.tail_energy.observe(rate, &samples);
        }
        if self.sink.is_none()
            && let Some(make) = &self.make_sink
        {
            self.sink = Some(make());
        }
        if self.sink.is_none() {
            self.sink = Some(output::build(
                &self.config,
                Arc::clone(&self.state),
                Arc::clone(&self.notify),
                &self.volume,
                Arc::clone(&self.audio),
                &self.exclusive,
            ));
        }
        let format = self
            .current
            .as_ref()
            .and_then(|stream| stream.format().cloned());
        let Some(sink) = &mut self.sink else {
            return;
        };
        if let Some(format) = format
            && self.told_format.as_ref() != Some(&format)
        {
            sink.track_format(&format);
            self.told_format = Some(format);
        }
        if !self.sink_running {
            sink.prefer_rate(rate);
            let _ = sink.start();
            self.sink_running = true;
        }
        if let Err(error) = sink.write(Packet::new(rate, samples)) {
            // The sink has told the interface why; playback pauses here.
            log::warn!("audio output failed; pausing: {error}");
            self.pause();
        }
    }

    fn stop_sink(&mut self) {
        self.audio.clear_drain();
        if self.sink_running
            && let Some(sink) = &mut self.sink
        {
            let _ = sink.stop();
        }
        self.sink_running = false;
    }

    fn drain_sink(&mut self) {
        if self.sink_running
            && let Some(sink) = &mut self.sink
        {
            self.audio.mark_drain();
            let _ = sink.drain();
        }
        self.audio.clear_drain();
        self.sink_running = false;
    }

    fn pause(&mut self) {
        self.playing = false;
        self.outgoing = None;
        self.tail_energy.reset();
        let delay_ms = if self.sink_running {
            u32::try_from(self.audio.output_delay().as_millis()).unwrap_or(u32::MAX)
        } else {
            0
        };
        self.stop_sink();
        // Rewind the stream back to what was actually heard before the queued
        // output buffer was discarded, so Resume never skips forward.
        if delay_ms > 0
            && self.retry_at.is_none()
            && let Some(stream) = &mut self.current
        {
            let raw_ms = stream.position_ms();
            let heard_ms = raw_ms.saturating_sub(delay_ms);
            if heard_ms < raw_ms {
                stream.rewind(heard_ms);
                self.audio.reset_processing();
            }
        }
        let position_ms = self.current.as_ref().map_or(0, TrackStream::position_ms);
        let announced = self.announced;
        let stalled = std::mem::take(&mut self.stalled);
        self.waiting_since = None;
        self.update(|state| {
            let mut changed = set(&mut state.held_paused, true);
            if announced {
                changed |= set(&mut state.playback, Playback::Paused);
            }
            if stalled {
                changed |= set(&mut state.loading, false);
            }
            changed |= set(&mut state.position_ms, position_ms);
            changed |= set(&mut state.position_at, None);
            changed
        });
    }

    fn toggle(&mut self) {
        let playing = if self.current.is_none() && self.autoplay_waiting {
            true
        } else if self.current.is_none()
            && let Some(play) = self.load_play
        {
            play
        } else if self.current.is_none() && self.placing.is_some() {
            self.playing
        } else if self.current.is_none() {
            false
        } else {
            self.playing
        };
        self.set_playing(!playing);
    }

    /// Idempotent Play (`want_play = true`) or Pause (`want_play = false`).
    fn set_playing(&mut self, want_play: bool) {
        if self.current.is_none() && self.autoplay_waiting {
            // The songs ended and autoplay's answer is still on its way:
            // the music still reads as playing, so Pause stops it while Play
            // keeps waiting.
            if !want_play {
                log::info!("paused while waiting for autoplay");
                self.stop();
            }
            return;
        }
        if self.current.is_none()
            && let Some(play) = self.load_play
        {
            // A load still on its way to its song: Play or Pause decides
            // whether it plays when it starts. The song of the queue it
            // replaces does not start again meanwhile.
            if play != want_play {
                self.load_play = Some(want_play);
                let held = !want_play;
                log::info!(
                    "{} once the loading song starts",
                    if held { "paused" } else { "playing" }
                );
                self.update(|state| set(&mut state.held_paused, held));
            }
            if !want_play {
                self.stop_sink();
            }
            return;
        }
        if self.current.is_none() && self.placing.is_some() {
            // The next song waits for the context: it plays or not as asked.
            if self.playing != want_play {
                self.playing = want_play;
                let held = !want_play;
                self.update(|state| set(&mut state.held_paused, held));
            }
            if !want_play {
                self.stop_sink();
            }
            return;
        }
        if self.current.is_none() {
            // Stopped at the end: Play starts the last song again; Pause is a no-op.
            let next = if want_play {
                lock(&self.queue).current().cloned()
            } else {
                None
            };
            if let Some(track) = next {
                self.start_track(track, 0, true, false);
            }
            return;
        }
        if !want_play {
            if self.playing {
                self.pause();
            }
            return;
        }
        if self.playing {
            return;
        }
        self.playing = true;
        if self.retry_at.is_some() {
            // Waiting for the network: Play tries TIDAL again now, and the
            // song plays once it has sound.
            self.retry_at = Some(Instant::now());
            self.update(|state| set(&mut state.held_paused, false));
            return;
        }
        if self.announced {
            let position_ms = self.current.as_ref().map_or(0, TrackStream::position_ms);
            self.update(|state| {
                state.playback = Playback::Playing;
                state.held_paused = false;
                state.position_ms = position_ms;
                state.position_at = Some(Instant::now());
                true
            });
        } else {
            // Still loading: it plays once it has sound.
            self.update(|state| set(&mut state.held_paused, false));
        }
    }

    /// Next or Previous while a load still waits for its song, or while
    /// the song of one that started early is held for its context: the
    /// move is from that song, once it is known. The queue being replaced
    /// plays nothing more meanwhile.
    fn step_while_loading(&mut self, step: i32) -> bool {
        if self.current.is_some() {
            return false;
        }
        if self.load_play.is_some() {
            self.load_steps += step;
            log::info!("moving {} once the loading song is known", self.load_steps);
            return true;
        }
        match &mut self.placing {
            Some(placing) if placing.waiting => {
                placing.steps += step;
                true
            }
            _ => false,
        }
    }

    fn next_track(&mut self) {
        if self.step_while_loading(1) {
            return;
        }
        let advance = lock(&self.queue).advance(false);
        match advance {
            Advance::Track(track) => {
                let play = self.playing || self.current.is_none();
                let crossfade_ms = self.crossfade_ms();
                let next_ready = self
                    .next
                    .as_mut()
                    .is_some_and(|nxt| nxt.track.uri == track.uri && nxt.ready());
                let can_skip_fade = play
                    && self.announced
                    && self.sink_running
                    && crossfade_ms > 0
                    && self.outgoing.is_none()
                    && self.replacement.is_none()
                    && next_ready
                    && self
                        .current
                        .as_ref()
                        .is_some_and(|cur| can_crossfade_tracks(&cur.track, &track));
                if can_skip_fade
                    && let (Some(from_rate), Some(to_rate)) = (
                        self.current
                            .as_ref()
                            .and_then(|c| c.format())
                            .map(|f| f.sample_rate)
                            .filter(|r| *r > 0),
                        self.next
                            .as_ref()
                            .and_then(|n| n.format())
                            .map(|f| f.sample_rate)
                            .filter(|r| *r > 0),
                    )
                    && let Some(old) = self.current.take()
                {
                    let fade_ms = crossfade::MANUAL_SKIP_FADE_MS.min(crossfade_ms);
                    let frames = (u64::from(fade_ms) * u64::from(to_rate) / 1000).max(1) as usize;
                    log::info!(
                        "smooth-skipping into {} over {fade_ms} ms ({from_rate} Hz -> {to_rate} Hz)",
                        track.uri
                    );
                    self.outgoing = Some(
                        Crossfade::with_rates(old, self.factor, from_rate, to_rate, frames)
                            .with_leading_silence_trim(true),
                    );
                    self.smooth_skip_armed.store(false, Ordering::Relaxed);
                    self.tail_energy.reset();
                    self.start_track(track, 0, true, true);
                    return;
                }
                if self.playing {
                    self.audio.interrupt();
                }
                self.start_track(track, 0, play, false);
            }
            Advance::NeedAutoplay => {
                if !self.wait_for_context(1, false) {
                    self.context_ended(false);
                }
            }
        }
    }

    fn previous(&mut self) {
        if self.step_while_loading(-1) {
            return;
        }
        if self.current.is_none() {
            let track = {
                let mut queue = lock(&self.queue);
                queue.previous().or_else(|| queue.current().cloned())
            };
            if let Some(track) = track {
                self.autoplay_waiting = false;
                self.autoplay_id = None;
                self.next = None;
                self.start_track(track, 0, true, false);
            } else {
                self.audio.stopped();
            }
            return;
        }
        let position = lock(&self.state).position_now();
        if position > RESTART_AFTER_MS {
            return self.seek(0);
        }
        let previous = lock(&self.queue).previous();
        match previous {
            Some(track) => {
                let play = self.playing;
                self.next = None;
                self.start_track(track, 0, play, false);
            }
            // The song above it is not known yet: Previous goes there once
            // its context is in.
            None if self.wait_for_context(-1, false) => {}
            None => self.seek(0),
        }
    }

    /// The playing track goes on from a plugin's source, or back to TIDAL's
    /// stream, from where it is: the same song, so nothing is reported as a
    /// new one.
    fn replace_audio(
        &mut self,
        uri: String,
        url: Option<String>,
        own: bool,
        carrier: Option<LocalTrack>,
    ) {
        log::debug!(
            "plugin source for {uri}: {} (own song {own}, {})",
            if url.is_some() { "set" } else { "cleared" },
            if self.current.is_some() {
                "a song is loaded"
            } else {
                "nothing is loaded"
            }
        );
        if self.current.is_none() {
            // Nothing is loaded (the music ended, or stopped): a song of the
            // plugin's own can still take the place of the last song, which
            // the player bar and the plugin still show. It is a carrier: no
            // new song is reported (a plugin that heard one would end its
            // own song), only the source and the playing state change.
            // A remembered song nobody has played since the start is not in
            // the queue yet: the plugin still names it, by its address.
            if !(own && url.is_some()) {
                return;
            }
            let track = lock(&self.queue)
                .current()
                .filter(|track| track.uri == uri)
                .cloned()
                .or(carrier.filter(|track| track.uri == uri))
                .unwrap_or_else(|| LocalTrack {
                    uri: uri.clone(),
                    ..LocalTrack::default()
                });
            // The song the player bar shows is the carrier, under the same
            // sequence number: it is not a new song.
            let shown = track.clone();
            self.update(|state| {
                let same = state.track.as_ref().is_some_and(|t| t.uri == shown.uri);
                if !same {
                    state.track = Some(shown);
                }
                state.error = None;
                !same
            });
            self.current = Some(TrackStream::failed(track, String::new()));
        }
        let Some(stream) = &self.current else {
            return;
        };
        if stream.track.uri != uri {
            // Said about a song that is no longer playing.
            return;
        }
        let wanted = url.map(|url| (uri, url));
        let own = own && wanted.is_some();
        if wanted == self.replacement && own == self.replacement_own {
            return;
        }
        let had = self.replacement.is_some();
        // A song of the plugin's own starts over, and plays.
        let restart = own && wanted != self.replacement;
        let was_own = self.replacement_own;
        if restart && !was_own {
            self.carrier_ms = self
                .current
                .as_ref()
                .map(|stream| stream.held_position().unwrap_or(stream.position_ms()));
        }
        self.replacement = wanted;
        self.replacement_own = own;
        if !had && self.replacement.is_none() {
            return;
        }
        log::info!(
            "{} plays from {}",
            stream.track.uri,
            if self.replacement.is_some() {
                "a plugin's source"
            } else {
                "TIDAL's stream again"
            }
        );
        self.update(|state| set(&mut state.replace_failed, false));
        let back = (was_own && !own).then(|| self.carrier_ms.take()).flatten();
        self.reopen(if restart { Some(0) } else { back });
        if restart && !self.playing {
            self.toggle();
        }
        if was_own && !own && self.playing {
            // The plugin let its own song go: the TIDAL song waits, where it was.
            self.pause();
        }
    }

    /// Opens the playing track again where it is, from wherever
    /// [`Self::open`] now finds it.
    fn reopen(&mut self, start_ms: Option<u32>) {
        let Some(stream) = self.current.take() else {
            return;
        };
        let position_ms =
            start_ms.unwrap_or_else(|| stream.held_position().unwrap_or(stream.position_ms()));
        let track = stream.track.clone();
        // At the quality it was playing at: adaptive streaming changes it
        // only between songs.
        let keep = stream.asked();
        drop(stream);
        self.retry_at = None;
        self.current = Some(self.open_at(track, position_ms, keep));
        self.replaced_at = self.replacement.is_some().then(Instant::now);
        self.announced = false;
        self.waiting_since = None;
        self.outgoing = None;
        self.tail_energy.reset();
        self.audio.handle_event(OutputEvent::Seeked);
    }

    fn seek(&mut self, position_ms: u32) {
        let Some(stream) = &mut self.current else {
            self.audio.stopped();
            return;
        };
        let limit = stream
            .duration_ms()
            .or(Some(stream.track.duration_ms).filter(|ms| *ms > 0))
            .unwrap_or(u32::MAX);
        let position_ms = position_ms.min(limit.saturating_sub(1));
        if self.retry_at.is_some() {
            // Waiting for the network: its decoder has given up, so the
            // song asks TIDAL again now, from the new place.
            self.reopen(Some(position_ms));
        } else {
            stream.seek(position_ms);
        }
        self.waiting_since = None;
        self.outgoing = None;
        self.tail_energy.reset();
        self.audio.handle_event(OutputEvent::Seeked);
        // A song still waiting for the network holds its new place too.
        let playing = self.playing && self.announced && !self.stalled;
        self.update(|state| {
            state.position_ms = position_ms;
            state.position_at = playing.then(Instant::now);
            state.seek_sequence = state.seek_sequence.wrapping_add(1);
            true
        });
    }

    fn track_ended(&mut self) {
        // An abnormally short incoming track ending while a prior crossfade is
        // still active must never bleed the old outgoing track into track N+2.
        self.outgoing = None;
        if let Some(stream) = &self.current {
            log::info!("{} ended at {} ms", stream.track.uri, stream.position_ms());
            if self.replacement_own
                && self
                    .replacement
                    .as_ref()
                    .is_some_and(|(uri, _)| *uri == stream.track.uri)
            {
                // A song of the plugin's own: its player decides what is next.
                self.drain_sink();
                self.pause();
                self.update(|state| {
                    state.replace_ended = state.replace_ended.wrapping_add(1);
                    true
                });
                return;
            }
        }
        if let Some(uri) = self.current.as_ref().map(|stream| stream.track.uri.clone()) {
            let mut state = lock(&self.state);
            state.track_ended_seq = state.track_ended_seq.wrapping_add(1);
            if state.track_ended_seq == 0 {
                state.track_ended_seq = 1;
            }
            state.ended_uri = Some(uri);
        }
        let advance = lock(&self.queue).advance(true);
        match advance {
            Advance::Track(track) => self.start_track(track, 0, true, true),
            Advance::NeedAutoplay => {
                if self.wait_for_context(1, true) {
                    self.report();
                } else {
                    self.context_ended(true);
                }
            }
        }
    }

    /// The current song cannot be played: it is skipped, and playback
    /// carries on with the next one, past the end of the context into
    /// autoplay too. Only a run of failures in a row stops it.
    fn failed(&mut self, error: String) {
        if let Some(stream) = &self.current
            && self
                .replacement
                .as_ref()
                .is_some_and(|(uri, _)| *uri == stream.track.uri)
        {
            // The plugin's source failed (its server is down, the file is
            // gone): the song goes on from TIDAL's stream.
            log::warn!(
                "the plugin's source for {} cannot be played, playing TIDAL's stream: {error}",
                stream.track.uri
            );
            self.replacement = None;
            self.replacement_own = false;
            self.update(|state| set(&mut state.replace_failed, true));
            self.reopen(None);
            return;
        }
        if catalog::is_unreachable(&error) {
            // No answer from TIDAL says nothing about the song.
            return self.wait_for_network(&error);
        }
        let skipped = self.current.as_ref().map(|stream| stream.track.clone());
        let uri = skipped.as_ref().map_or("", |track| track.uri.as_str());
        log::warn!("{uri} cannot be played, skipping it: {error}");
        self.failures += 1;
        let went_on = if self.failures >= MAX_FAILURES {
            log::warn!("{MAX_FAILURES} songs in a row could not be played; stopping");
            self.stop();
            false
        } else {
            let advance = lock(&self.queue).advance(false);
            match advance {
                Advance::Track(track) => {
                    let play = self.playing;
                    self.start_track(track, 0, play, false);
                    true
                }
                Advance::NeedAutoplay if self.wait_for_context(1, false) => true,
                Advance::NeedAutoplay if self.playing && self.sounded => {
                    self.context_ended(false);
                    self.autoplay_waiting
                }
                Advance::NeedAutoplay => {
                    self.stop();
                    false
                }
            }
        };
        let message = skipped_message(skipped.as_ref(), &error, went_on);
        // Said after the skip, which clears the previous track's error.
        self.update(|state| set(&mut state.error, Some(message)));
    }

    /// The playing song could not reach TIDAL (the network is down, or
    /// TIDAL's servers are): it is not skipped. It stays the playing song,
    /// silent, its position held, showing as loading, and tries again after
    /// a pause that grows with each try, or at once when the system says
    /// the network is back. The listener is told once, not at every try.
    fn wait_for_network(&mut self, error: &str) {
        let Some(stream) = &self.current else {
            return;
        };
        let position_ms = stream.held_position().unwrap_or(stream.position_ms());
        let pause = if std::mem::take(&mut self.back_while_trying) {
            Duration::ZERO
        } else {
            retry_pause(self.tries)
        };
        self.tries = self.tries.saturating_add(1);
        log::warn!(
            "{} waits for the network at {position_ms} ms, trying again in {} s: {error}",
            stream.track.uri,
            pause.as_secs()
        );
        self.retry_at = Some(Instant::now() + pause);
        self.waiting_since = None;
        self.outgoing = None;
        self.tail_energy.reset();
        self.update(|state| {
            let mut changed = set(&mut state.loading, true);
            changed |= set(&mut state.position_ms, position_ms);
            changed |= set(&mut state.position_at, None);
            changed |= set(&mut state.error, Some(NETWORK_WAIT.to_string()));
            changed
        });
    }

    /// Nothing waits for the network any more: another song, another load,
    /// or a stop.
    fn end_network_wait(&mut self) {
        self.retry_at = None;
        self.autoplay_retry_at = None;
        self.tries = 0;
        self.back_while_trying = false;
    }

    /// The context has no more songs: autoplay continues it, if allowed.
    fn context_ended(&mut self, natural: bool) {
        if !self.config.autoplay {
            log::info!("the end of the songs, and autoplay is off; stopping");
            return self.finish_stop(natural);
        }
        log::info!("the end of the songs; continuing with autoplay");
        self.autoplay_waiting = true;
        self.current = None;
        self.update(|state| set(&mut state.loading, true));
        if self.autoplay_id.is_none() {
            self.ask_autoplay(0);
        }
    }

    /// Asks for the station that follows the latest non-video song at or
    /// before `back` steps from the last one reached.
    fn ask_autoplay(&mut self, back: usize) {
        let found = {
            let queue = lock(&self.queue);
            next_autoplay_seed(&queue, back)
        };
        let Some((chosen, seed)) = found else {
            if self.autoplay_waiting {
                log::info!("autoplay has no song to start from");
                self.stop_draining();
            }
            return;
        };
        self.autoplay_back = chosen;
        self.bump_load();
        let id = self.load_id;
        self.autoplay_id = Some(id);
        let catalog = Arc::clone(&self.catalog);
        let sender = self.sender.clone();
        spawn_worker(move || {
            let result = catalog.autoplay(&seed);
            let _ = sender.send(Msg::Autoplay { id, result });
        });
    }

    fn autoplay_answered(&mut self, id: u64, result: Result<Vec<LocalTrack>>) {
        if self.autoplay_id != Some(id) {
            return;
        }
        self.autoplay_id = None;
        let back = self.autoplay_back;
        let result = result.map(|tracks| {
            let mut queue = lock(&self.queue);
            // The songs are the radio of the song autoplay was seeded with.
            let station = queue
                .seed_back(back)
                .and_then(|seed| crate::util::station_uri(&seed.uri));
            queue.continue_with(tracks, station)
        });
        match result {
            Ok(true) => {
                log::info!("autoplay continues");
                self.prefer_album = false;
            }
            Err(error) if catalog::is_unreachable(&format!("{error:#}")) => {
                // No answer from TIDAL: the other songs would get none
                // either. Asked ahead of the end, it is asked again when the
                // songs end; once they have, autoplay waits for the network.
                log::warn!("autoplay could not reach TIDAL: {error:#}");
                if self.autoplay_waiting {
                    let pause = retry_pause(self.tries);
                    self.tries = self.tries.saturating_add(1);
                    self.autoplay_retry_at = Some(Instant::now() + pause);
                    self.update(|state| {
                        let mut changed = set(&mut state.loading, true);
                        changed |= set(&mut state.error, Some(NETWORK_WAIT.to_string()));
                        changed
                    });
                }
                return;
            }
            outcome => {
                match outcome {
                    Err(error) => log::warn!("autoplay: {error:#}"),
                    Ok(_) => log::info!("autoplay found nothing to follow that song with"),
                }
                // Another song of the context may have a station.
                let back = self.autoplay_back + 1;
                if back < AUTOPLAY_SEEDS && lock(&self.queue).seed_back(back).is_some() {
                    self.ask_autoplay(back);
                } else if self.autoplay_waiting {
                    self.autoplay_waiting = false;
                    self.stop_draining();
                }
                return;
            }
        }
        if std::mem::take(&mut self.autoplay_waiting) {
            let advance = lock(&self.queue).advance(true);
            if let Advance::Track(track) = advance {
                self.start_track(track, 0, true, false);
            }
        }
    }

    /// Nothing more to play (immediate stop, discarding queued audio).
    fn stop(&mut self) {
        self.finish_stop(false);
    }

    /// Nothing more to play after a natural end (draining queued audio first).
    fn stop_draining(&mut self) {
        self.finish_stop(true);
    }

    fn finish_stop(&mut self, drain: bool) {
        log::info!("playback stopped");
        self.load_play = None;
        self.load_steps = 0;
        if self.placing.take().is_some() {
            lock(&self.queue).hold_for_context(false);
        }
        self.current = None;
        self.drop_next();
        self.outgoing = None;
        self.tail_energy.reset();
        self.playing = false;
        self.autoplay_waiting = false;
        self.end_network_wait();
        self.waiting_since = None;
        self.stalled = false;
        if drain {
            self.drain_sink();
        } else {
            self.stop_sink();
        }
        self.audio.stopped();
        self.audio.handle_event(OutputEvent::Stopped);
        self.update(|state| {
            let mut changed = set(&mut state.playback, Playback::Stopped);
            changed |= set(&mut state.loading, false);
            changed |= set(&mut state.format, None);
            changed |= set(&mut state.position_ms, 0);
            changed |= set(&mut state.position_at, None);
            changed
        });
    }

    /// Opens the next track once the current one is near its end.
    fn preload(&mut self) {
        if self.next.is_some() {
            return;
        }
        let Some(stream) = &self.current else {
            return;
        };
        let duration = stream
            .duration_ms()
            .or(Some(stream.track.duration_ms).filter(|ms| *ms > 0));
        let Some(duration) = duration else {
            return;
        };
        let remaining = duration.saturating_sub(stream.position_ms());
        let crossfade_ms = self.crossfade_ms();
        let lookahead = if crossfade_ms > 0 {
            u64::from(crossfade_ms) + u64::from(crossfade::TAIL_SILENCE_LOOKAHEAD_MS) + 10_000
        } else {
            0
        };
        let ahead = PRELOAD.max(Duration::from_millis(lookahead));
        let near_end = u128::from(remaining) <= ahead.as_millis();
        // Once the current song has played past the rapid-skip window and its
        // full stream is already on disk, eagerly preload the next song into
        // the disk cache so manual Next skips start immediately without
        // competing for bandwidth or bloating RAM.
        let early_track = !near_end
            && self.cache.is_some()
            && self.announced
            && stream.position_ms() >= EARLY_PRELOAD_AFTER_MS
            && stream.download_finished();
        if !near_end && !early_track {
            return;
        }
        let peek = lock(&self.queue).peek();
        match peek {
            Advance::Track(track) => {
                log::info!("loading {} ahead, {remaining} ms before the end", track.uri);
                let uri = track.uri.clone();
                self.next = Some(self.open(track, 0));
                self.update(|state| {
                    state.preloading = Some(uri);
                    state.preload_sequence = state.preload_sequence.wrapping_add(1);
                    true
                });
            }
            // Nothing after it yet while its context is read, or while preloading early.
            Advance::NeedAutoplay if early_track || self.placing.is_some() => {}
            Advance::NeedAutoplay => {
                if self.config.autoplay && self.autoplay_id.is_none() && !self.autoplay_asked {
                    self.autoplay_asked = true;
                    self.ask_autoplay(0);
                }
            }
        }
    }

    /// No crossfade while bit-perfect: mixing two tracks alters both.
    fn crossfade_ms(&self) -> u32 {
        if self.config.bit_perfect {
            return 0;
        }
        self.config.crossfade_ms.min(MAX_CROSSFADE_MS)
    }

    /// Tells [`Engine::command`] whether a manual Next click can smoothly
    /// crossfade straight into the already-preloaded track without calling
    /// `audio.interrupt()` first (which would dip the sink to silence).
    fn refresh_smooth_skip_armed(&mut self) {
        let base_ready = self.playing
            && self.announced
            && self.sink_running
            && self.crossfade_ms() > 0
            && self.outgoing.is_none()
            && self.replacement.is_none();
        let armed = if base_ready
            && let (Some(current), Some(next)) = (self.current.as_ref(), self.next.as_mut())
        {
            current.format().is_some_and(|f| f.sample_rate > 0)
                && next.ready()
                && next.format().is_some_and(|f| f.sample_rate > 0)
                && can_crossfade_tracks(&current.track, &next.track)
        } else {
            false
        };
        if self.smooth_skip_armed.load(Ordering::Relaxed) != armed {
            self.smooth_skip_armed.store(armed, Ordering::Relaxed);
        }
    }

    /// Starts the next track under the end of this one, when a crossfade
    /// is set, the next track is decoded and ready, and this one is within
    /// the crossfade (or quiet-outro lookahead) of its end. Resamples across
    /// different sample rates and preserves gapless consecutive album tracks.
    fn maybe_crossfade(&mut self) {
        let crossfade_ms = self.crossfade_ms();
        if crossfade_ms == 0 || self.outgoing.is_some() || !self.playing {
            return;
        }
        let (Some(current), Some(next)) = (&mut self.current, &mut self.next) else {
            return;
        };
        let shuffled = {
            let queue = lock(&self.queue);
            if !matches!(queue.peek(), Advance::Track(t) if t.uri == next.track.uri) {
                return;
            }
            queue.shuffle()
        };
        if !can_crossfade_tracks(&current.track, &next.track) {
            return;
        }
        if self.config.gapless
            && !shuffled
            && is_consecutive_album_track(&current.track, &next.track)
        {
            return;
        }
        let Some(duration) = current
            .duration_ms()
            .or(Some(current.track.duration_ms).filter(|ms| *ms > 0))
        else {
            return;
        };
        let position = current.position_ms();
        let remaining = duration.saturating_sub(position);
        let in_fixed_window = remaining <= crossfade_ms;
        let in_quiet_tail = !in_fixed_window
            && self.tail_energy.quiet_tail_ready()
            && position >= crossfade::TAIL_SILENCE_MIN_PLAYED_MS
            && remaining <= crossfade_ms.saturating_add(crossfade::TAIL_SILENCE_LOOKAHEAD_MS)
            && remaining <= duration / 2;
        if (!in_fixed_window && !in_quiet_tail) || remaining < 50 || !next.ready() {
            return;
        }
        let fade_ms = remaining.min(crossfade_ms);
        // No longer than the next song: the fading one would still play when
        // that ended, to be cut off with nothing after it.
        let next_dur = next
            .duration_ms()
            .or(Some(next.track.duration_ms).filter(|ms| *ms > 0));
        if next_dur.is_some_and(|next_ms| fade_ms > next_ms) {
            return;
        }
        let (Some(from), Some(to)) = (current.format(), next.format()) else {
            return;
        };
        if from.sample_rate == 0 || to.sample_rate == 0 {
            return;
        }
        let from_rate = from.sample_rate;
        let to_rate = to.sample_rate;
        let advance = lock(&self.queue).advance(true);
        let Advance::Track(track) = advance else {
            return;
        };
        let Some(old) = self.current.take() else {
            return;
        };
        let ended_uri = old.track.uri.clone();
        {
            let mut state = lock(&self.state);
            state.track_ended_seq = state.track_ended_seq.wrapping_add(1);
            if state.track_ended_seq == 0 {
                state.track_ended_seq = 1;
            }
            state.ended_uri = Some(ended_uri);
        }
        let frames = (u64::from(fade_ms) * u64::from(to_rate) / 1000).max(1) as usize;
        log::info!(
            "crossfading into {} over {fade_ms} ms ({from_rate} Hz -> {to_rate} Hz{})",
            track.uri,
            if in_quiet_tail { ", quiet tail" } else { "" }
        );
        // Set first, so a join without gapless keeps the output running.
        self.outgoing = Some(
            Crossfade::with_rates(old, self.factor, from_rate, to_rate, frames)
                .with_leading_silence_trim(true),
        );
        self.tail_energy.reset();
        // The incoming track is the preloaded one, so it starts at once.
        self.start_track(track, 0, true, true);
    }

    /// Drops a preloaded track the queue no longer plays next.
    fn check_preload(&mut self) {
        let Some(next) = &self.next else {
            return;
        };
        let still = matches!(lock(&self.queue).peek(), Advance::Track(track) if track.uri == next.track.uri);
        if !still {
            self.drop_next();
        }
    }

    /// Drops the song opened ahead, if any: nothing is opened ahead now, so
    /// the next opening, of the same song too, is a preload of its own.
    fn drop_next(&mut self) {
        self.next = None;
        self.update(|state| set(&mut state.preloading, None));
    }

    /// Opens the next queued track ahead immediately when requested by a
    /// plugin (`player/PRELOAD_NEXT_ITEM`), replacing any stale preloaded track.
    fn preload_next_now(&mut self) {
        self.check_preload();
        if self.next.is_some() {
            return;
        }
        let peek = lock(&self.queue).peek();
        if let Advance::Track(track) = peek {
            let uri = track.uri.clone();
            log::info!("preloading next track {uri} on request");
            self.next = Some(self.open(track, 0));
            self.update(|state| {
                state.preloading = Some(uri);
                state.preload_sequence = state.preload_sequence.wrapping_add(1);
                true
            });
        }
    }

    /// Opens a specific track URI ahead when requested by a plugin
    /// (`player/PRELOAD_ITEM`), without clobbering a preloaded stream that
    /// already matches the real upcoming track.
    fn preload_uri(&mut self, uri: String) {
        if self.next.as_ref().is_some_and(|n| n.track.uri == uri) {
            return;
        }
        let peek = lock(&self.queue).peek();
        if let Some(next) = &self.next
            && matches!(&peek, Advance::Track(t) if t.uri == next.track.uri)
        {
            return;
        }
        let track = match peek {
            Advance::Track(t) if t.uri == uri => t,
            _ => lock(&self.queue).known(&uri).unwrap_or_else(|| LocalTrack {
                uri: uri.clone(),
                ..LocalTrack::default()
            }),
        };
        log::info!("preloading {uri} on request");
        self.next = Some(self.open(track, 0));
        self.update(|state| {
            state.preloading = Some(uri);
            state.preload_sequence = state.preload_sequence.wrapping_add(1);
            true
        });
    }

    fn restore(&mut self, snapshot: &Snapshot) {
        let (track, shuffle, repeat, prefer_album) = {
            let mut queue = lock(&self.queue);
            let blocked = queue.blocked().clone();
            *queue = snapshot.queue.clone();
            queue.set_blocked(blocked);
            // No context is on its way to the restored queue.
            queue.hold_for_context(false);
            let shuffle = queue.shuffle();
            let prefer_album = prefer_album_gain(queue.context_uri(), shuffle, queue.is_autoplay());
            (
                queue.current().cloned(),
                shuffle,
                queue.repeat(),
                prefer_album,
            )
        };
        self.prefer_album = prefer_album;
        self.bump_load();
        self.load_play = None;
        self.load_steps = 0;
        self.placing = None;
        self.update(|state| {
            let mut changed = set(&mut state.shuffle, shuffle);
            changed |= set(&mut state.repeat, repeat);
            changed
        });
        if let Some(track) = track {
            self.next = None;
            self.start_track(track, snapshot.position_ms, snapshot.playing, false);
        }
    }
}

/// Whether ReplayGain should use album loudness rather than track loudness:
/// unshuffled playback of an album context (never autoplay).
fn prefer_album_gain(context_uri: Option<&str>, shuffle: bool, autoplay: bool) -> bool {
    !shuffle
        && !autoplay
        && context_uri
            .and_then(crate::util::uri_kind)
            .is_some_and(|kind| kind == "album")
}

/// What the listener is told about a song that was skipped: which one, in
/// a few words. The cause, in TIDAL's words, goes to the log.
fn skipped_message(track: Option<&LocalTrack>, error: &str, went_on: bool) -> String {
    let name = track
        .map(|track| track.title.trim())
        .filter(|title| !title.is_empty())
        .map_or_else(|| "A song".to_string(), |title| format!("“{title}”"));
    let what = if error.starts_with(video::UNPLAYABLE) {
        // TIDAL's own words for a video it will not show here.
        video::UNPLAYABLE.to_string()
    } else if error.contains("isn't available") {
        format!("{name} isn't available on TIDAL")
    } else {
        format!("{name} couldn't be played")
    };
    if went_on {
        format!("{what}, so it was skipped")
    } else {
        what
    }
}

/// The client streams are fetched with: in `reqwest::blocking` 0.12,
/// `ClientBuilder::timeout` sets the header-wait and per-`Response::read()`
/// idle timeout (not a total transfer timeout), so progressive Hi-Res FLAC
/// transfers longer than [`READ_TIMEOUT`] continue while bytes arrive and
/// reconnect only if a read stalls past [`READ_TIMEOUT`].
fn stream_client(
    proxy: &crate::settings::ProxyConfig,
) -> std::result::Result<reqwest::blocking::Client, String> {
    crate::http::blocking_builder(proxy).and_then(|builder| {
        builder
            .connect_timeout(Duration::from_secs(10))
            .timeout(READ_TIMEOUT)
            .build()
            .map_err(|error| error.to_string())
    })
}

/// The kept details of `uris` that are kept offline, in order; `None` if
/// none is.
fn offline_tracks(offline: Option<&OfflineStore>, uris: &[String]) -> Option<Vec<LocalTrack>> {
    let offline = offline?;
    let tracks: Vec<LocalTrack> = uris.iter().filter_map(|uri| offline.track(uri)).collect();
    (!tracks.is_empty()).then_some(tracks)
}

/// Every track kept offline, as a context to play.
pub const OFFLINE_CONTEXT: &str = "tidal:offline";

/// The tracks a load plays: its context's, its URIs', or the autoplay
/// station that follows its context. Without TIDAL, tracks kept offline
/// still play: their own details stand in for the catalogue's.
fn resolve(
    catalog: &dyn Catalog,
    offline: Option<&OfflineStore>,
    spec: &LoadSpec,
) -> Result<Vec<LocalTrack>> {
    if let Some(offline) = offline
        && spec.context_uri.as_deref() == Some(OFFLINE_CONTEXT)
    {
        return Ok(offline.list().into_iter().map(|kept| kept.track).collect());
    }
    let error = match resolve_online(catalog, spec) {
        Ok(tracks) => return Ok(tracks),
        Err(error) => error,
    };
    let kept = match &spec.context_uri {
        _ if spec.autoplay => None,
        Some(context) if crate::util::uri_kind(context) == Some("track") => {
            offline_tracks(offline, std::slice::from_ref(context))
        }
        Some(context) => offline
            .map(|offline| offline.context_tracks(context))
            .filter(|tracks| !tracks.is_empty()),
        None => offline_tracks(offline, &spec.uris),
    };
    match kept {
        Some(tracks) => {
            log::info!("TIDAL is out of reach ({error:#}); playing what is kept offline");
            Ok(tracks)
        }
        None => Err(error),
    }
}

/// [`resolve`], except that a context which cannot be read, or which does
/// not hold the song the load starts at, is replaced by the load's fallback
/// songs when it has any: a restored session continues its saved queue
/// rather than whatever else would play.
fn resolve_or_fall_back(
    catalog: &dyn Catalog,
    offline: Option<&OfflineStore>,
    spec: &LoadSpec,
) -> Result<Vec<LocalTrack>> {
    let result = resolve(catalog, offline, spec);
    if spec.fallback.is_empty() || spec.autoplay {
        return result;
    }
    let holds_start = match (&result, &spec.offset_uri) {
        (Ok(tracks), Some(start)) => tracks.iter().any(|track| track.uri == *start),
        (Ok(tracks), None) => !tracks.is_empty(),
        (Err(_), _) => false,
    };
    if holds_start {
        return result;
    }
    let kept = catalog
        .tracks(&spec.fallback)
        .ok()
        .filter(|tracks| !tracks.is_empty())
        .or_else(|| offline_tracks(offline, &spec.fallback));
    match kept {
        Some(tracks) => {
            log::info!("continuing the saved queue instead of the context");
            Ok(tracks)
        }
        None => result,
    }
}

fn resolve_online(catalog: &dyn Catalog, spec: &LoadSpec) -> Result<Vec<LocalTrack>> {
    if spec.autoplay {
        let context = spec
            .context_uri
            .as_deref()
            .ok_or_else(|| anyhow!("autoplay needs a context"))?;
        let seed = if crate::util::uri_kind(context) == Some("track") {
            crate::util::uri_id(context).map(str::to_string)
        } else {
            catalog
                .context_tracks(context)?
                .iter()
                .rev()
                // A playlist's video is no seed for a song radio.
                .find(|track| !crate::tidal_engine::video::is_video_uri(&track.uri))
                .and_then(|track| crate::util::uri_id(&track.uri).map(str::to_string))
        };
        let seed = seed.ok_or_else(|| anyhow!("nothing to base autoplay on"))?;
        return catalog.autoplay(&seed);
    }
    match &spec.context_uri {
        Some(context) if matches!(crate::util::uri_kind(context), Some("track" | "video")) => {
            catalog.tracks(std::slice::from_ref(context))
        }
        Some(context) => catalog.context_tracks(context),
        None => catalog.tracks(&spec.uris),
    }
}

/// How many songs of a context are kept loaded ahead of the playing one
/// while the rest is still being read.
const READ_AHEAD: usize = 200;

/// How many pages a shuffle reads at most to find a first song it has not
/// played lately.
const SHUFFLE_PAGES_TO_WAIT: usize = 4;

/// A load that can start on the first page of its context: a plain play
/// of a context. A saved session, which continues its own queue, and
/// autoplay, which reads the context's last song, need all of it.
fn streams_in_pages(spec: &LoadSpec) -> bool {
    !spec.autoplay
        && spec.fallback.is_empty()
        && spec.order.is_empty()
        && spec.played.is_empty()
        && spec.context_uri.as_deref().is_some_and(|context| {
            context != OFFLINE_CONTEXT
                && !matches!(crate::util::uri_kind(context), Some("track" | "video"))
        })
}

/// The song a load of a context names, to start before the context is
/// read: the one the clicked row gave the details of. A load without them
/// (a plugin's, or a row the content settings refuse) waits for the pages
/// up to its song, which also leaves out a song the settings refuse.
fn early_track(spec: &LoadSpec) -> Option<LocalTrack> {
    let uri = spec.offset_uri.as_deref()?;
    spec.offset_track
        .as_deref()
        .filter(|track| track.uri == uri && crate::util::uri_kind(uri) == Some("track"))
        .cloned()
}

/// For a plain track list (`context_uri.is_none()`, `uris.len() > 1`), returns
/// the starting index and pre-known track when it can begin immediately while
/// the rest of the list resolves in the background.
fn early_list_track(spec: &LoadSpec) -> Option<(usize, LocalTrack)> {
    if spec.autoplay
        || spec.context_uri.is_some()
        || spec.uris.len() <= 1
        || !spec.fallback.is_empty()
        || !spec.order.is_empty()
        || !spec.played.is_empty()
    {
        return None;
    }
    let track = spec.offset_track.as_deref()?;
    if crate::util::uri_kind(&track.uri) != Some("track") {
        return None;
    }
    let target_idx = if let Some(index) = spec.offset_index {
        let idx = index as usize;
        (spec.uris.get(idx).map(String::as_str) == Some(track.uri.as_str())).then_some(idx)?
    } else if let Some(uri) = spec.offset_uri.as_deref() {
        (uri == track.uri)
            .then(|| spec.uris.iter().position(|entry| entry == uri))
            .flatten()?
    } else {
        (spec.uris.first().map(String::as_str) == Some(track.uri.as_str())).then_some(0)?
    };
    Some((target_idx, track.clone()))
}

/// Starts a plain track list immediately on `track` (`Msg::Early`), then
/// resolves the list in chunks so `Next`/`Previous` work promptly and a newer
/// load cancels remaining lookups cleanly.
#[allow(clippy::too_many_arguments)]
fn load_list_early(
    catalog: &dyn Catalog,
    offline: Option<&OfflineStore>,
    live: &AtomicU64,
    id: u64,
    spec: LoadSpec,
    target_idx: usize,
    track: LocalTrack,
    sender: &Sender<Msg>,
) {
    let target_uri = track.uri.clone();
    if sender
        .send(Msg::Early {
            id,
            spec: spec.clone(),
            track,
        })
        .is_err()
    {
        return;
    }
    let mut held = Vec::new();
    let mut placed = false;
    let mut resolved_at = None;
    let mut offset = 0usize;
    while offset < spec.uris.len() {
        if live.load(Ordering::SeqCst) != id {
            return;
        }
        let end = (offset + LIST_RESOLVE_CHUNK).min(spec.uris.len());
        let slice = &spec.uris[offset..end];
        let chunk_tracks = catalog
            .tracks(slice)
            .or_else(|error| offline_tracks(offline, slice).ok_or(error))
            .unwrap_or_default();
        if live.load(Ordering::SeqCst) != id {
            return;
        }
        if !placed {
            let chunk_start = held.len();
            if target_idx >= offset && target_idx < end {
                let rel = target_idx - offset;
                if chunk_tracks.get(rel).is_some_and(|t| t.uri == target_uri) {
                    resolved_at = Some(chunk_start + rel);
                }
            }
            held.extend(chunk_tracks);
            if end > target_idx || end == spec.uris.len() {
                placed = true;
                let tracks = std::mem::take(&mut held);
                if sender
                    .send(Msg::Placed {
                        id,
                        tracks,
                        at: resolved_at,
                    })
                    .is_err()
                {
                    return;
                }
            }
        } else if !chunk_tracks.is_empty()
            && sender
                .send(Msg::ContextMore {
                    id,
                    tracks: chunk_tracks,
                })
                .is_err()
        {
            return;
        }
        offset = end;
    }
    if !placed && live.load(Ordering::SeqCst) == id {
        let _ = sender.send(Msg::Placed {
            id,
            tracks: held,
            at: resolved_at,
        });
    }
}

/// Reads the context page by page. The load starts as soon as a page holds
/// what it starts at (any song, when it starts anywhere); later pages
/// follow as [`Msg::ContextMore`]. A context that cannot be read at all
/// goes the whole way round [`resolve_or_fall_back`], for what is kept
/// offline. A song named with the clicked row's details ([`early_track`])
/// starts first, as [`Msg::Early`]: the pages up to it then go as
/// [`Msg::Placed`] instead of starting anything.
fn load_in_pages(
    catalog: &dyn Catalog,
    offline: Option<&OfflineStore>,
    queue: &Mutex<Queue>,
    live: &AtomicU64,
    id: u64,
    spec: LoadSpec,
    sender: &Sender<Msg>,
) {
    let Some(context) = spec.context_uri.clone() else {
        return;
    };
    let early = match early_track(&spec) {
        Some(track) => {
            let spec = spec.clone();
            if sender.send(Msg::Early { id, spec, track }).is_err() {
                return;
            }
            true
        }
        None => false,
    };
    let mut held: Vec<LocalTrack> = Vec::new();
    // Each held song's own entry in the context, to find the clicked row.
    let mut rows: Vec<u32> = Vec::new();
    let mut started = false;
    // A shuffle from nowhere in particular waits (for a few pages at most)
    // for a song not played lately, so it does not open on the same few
    // top songs every time.
    let lately =
        (spec.shuffle == Some(true) && spec.offset_uri.is_none() && spec.offset_index.is_none())
            .then(|| lock(queue).recent_in(&context));
    let mut pages = 0;
    let outcome = catalog.context_rows(&context, &mut |page| {
        if live.load(Ordering::SeqCst) != id {
            return false;
        }
        if started {
            // A catalogue as long as an artist's is read as the queue nears
            // its end, not all at the start.
            while lock(queue).ahead() > READ_AHEAD {
                if live.load(Ordering::SeqCst) != id {
                    return false;
                }
                thread::sleep(Duration::from_millis(500));
            }
            if live.load(Ordering::SeqCst) != id {
                return false;
            }
            let tracks = page.into_iter().map(|(_, track)| track).collect();
            return sender.send(Msg::ContextMore { id, tracks }).is_ok();
        }
        for (row, track) in page {
            rows.push(row);
            held.push(track);
        }
        pages += 1;
        let ready = !held.is_empty()
            && lately.as_ref().is_none_or(|lately| {
                pages >= SHUFFLE_PAGES_TO_WAIT || held.iter().any(|track| !lately.hit(track))
            })
            && spec
                .offset_uri
                .as_ref()
                .is_none_or(|uri| held.iter().any(|track| track.uri == *uri))
            // A song listed again further down waits for the page that
            // holds the clicked row.
            && spec
                .offset_row
                .is_none_or(|row| rows.last().is_some_and(|last| *last >= row))
            && spec
                .offset_index
                .is_none_or(|index| (index as usize) < held.len());
        if ready {
            started = true;
            let at = row_position(&spec, &held, &rows);
            let tracks = std::mem::take(&mut held);
            let message = if early {
                Msg::Placed { id, tracks, at }
            } else {
                Msg::Context {
                    id,
                    spec: spec.clone(),
                    result: Ok(tracks),
                    at,
                }
            };
            return sender.send(message).is_ok();
        }
        true
    });
    if started || live.load(Ordering::SeqCst) != id {
        if let (true, Err(error)) = (started, outcome) {
            log::warn!("the rest of {context} could not be read: {error:#}");
        }
        return;
    }
    // Every page is in without the start in it, or the first could not be
    // read: what the load did before pages, with the same fallbacks.
    let (result, at) = match outcome {
        Ok(()) if !held.is_empty() => {
            let at = row_position(&spec, &held, &rows);
            (Ok(held), at)
        }
        _ => (resolve_or_fall_back(catalog, offline, &spec), None),
    };
    if early {
        // The song plays on; it is all there is when nothing can be read.
        let tracks = result.unwrap_or_else(|error| {
            log::warn!("{context} could not be read: {error:#}");
            Vec::new()
        });
        let _ = sender.send(Msg::Placed { id, tracks, at });
        return;
    }
    let _ = sender.send(Msg::Context {
        id,
        spec,
        result,
        at,
    });
}

/// Where the clicked row of a playlist is among the songs read so far,
/// whose own entries in the playlist are `rows`: the entry
/// [`LoadSpec::offset_row`] names, when it still holds the song. A song
/// listed twice then starts where it was clicked, as in TIDAL, and Next up
/// follows from there. `None` leaves the start to the song's first entry.
fn row_position(spec: &LoadSpec, tracks: &[LocalTrack], rows: &[u32]) -> Option<usize> {
    let uri = spec.offset_uri.as_deref()?;
    let row = spec.offset_row?;
    let at = rows.iter().position(|held| *held == row)?;
    tracks.get(at).filter(|track| track.uri == uri).map(|_| at)
}

/// The song `steps` from `from`, the queue's playing song, moving the
/// queue there: on by Next, back by Previous (which stays on the first
/// song). `None` when Next runs past the end of the context.
fn step(queue: &mut Queue, from: LocalTrack, steps: i32) -> Option<LocalTrack> {
    let mut track = from;
    for _ in 0..steps.max(0) {
        match queue.advance(false) {
            Advance::Track(next) => track = next,
            Advance::NeedAutoplay => return None,
        }
    }
    for _ in 0..(-steps).max(0) {
        match queue.previous() {
            Some(previous) => track = previous,
            None => break,
        }
    }
    Some(track)
}

fn spawn_worker(work: impl FnOnce() + Send + 'static) {
    if let Err(error) = thread::Builder::new()
        .name("tidal-catalog".into())
        .spawn(work)
    {
        log::error!("unable to start a catalogue request: {error}");
    }
}

/// Crossfade only joins audio tracks: overlapping a music video would cut its
/// picture short.
fn can_crossfade_tracks(current: &LocalTrack, next: &LocalTrack) -> bool {
    !current.is_video() && !next.is_video()
}

/// True when `next` immediately follows `current` on the same album and disc
/// (so sequential album playback preserves intentional gapless segues).
fn is_consecutive_album_track(current: &LocalTrack, next: &LocalTrack) -> bool {
    let (Some(a), Some(b)) = (&current.album_uri, &next.album_uri) else {
        return false;
    };
    if a.is_empty() || a != b {
        return false;
    }
    if current.disc_number.unwrap_or(1) != next.disc_number.unwrap_or(1) {
        return false;
    }
    matches!(
        (current.track_number, next.track_number),
        (Some(curr), Some(nxt)) if nxt == curr.saturating_add(1)
    )
}

/// Scans backwards from `start_back` up to [`AUTOPLAY_SEEDS`] to find the
/// latest non-video seed track for autoplay.
fn next_autoplay_seed(queue: &Queue, start_back: usize) -> Option<(usize, String)> {
    (start_back..AUTOPLAY_SEEDS).find_map(|step| {
        let track = queue.seed_back(step)?;
        // TIDAL's radio starts from songs, not videos.
        if track.is_video() {
            return None;
        }
        let id = crate::util::uri_id(&track.uri)?.to_string();
        Some((step, id))
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod video_safety_tests {
    use super::*;
    use crate::tidal_engine::decode::tests::wav;
    use std::sync::mpsc::Receiver;

    fn local_track(uri: &str) -> LocalTrack {
        LocalTrack {
            uri: uri.to_string(),
            title: uri.to_string(),
            duration_ms: 8_000,
            ..LocalTrack::default()
        }
    }

    #[test]
    fn crossfade_rejects_current_or_next_video() {
        let song_a = local_track("tidal:track:1");
        let song_b = local_track("tidal:track:2");
        let video = local_track("tidal:video:5");
        assert!(can_crossfade_tracks(&song_a, &song_b));
        assert!(!can_crossfade_tracks(&video, &song_b));
        assert!(!can_crossfade_tracks(&song_a, &video));
        assert!(!can_crossfade_tracks(&video, &video));
    }

    #[test]
    fn consecutive_album_track_detection_preserves_sequential_album_joins() {
        let mut t1 = local_track("tidal:track:1");
        t1.album_uri = Some("tidal:album:99".into());
        t1.disc_number = Some(1);
        t1.track_number = Some(1);

        let mut t2 = local_track("tidal:track:2");
        t2.album_uri = Some("tidal:album:99".into());
        t2.disc_number = Some(1);
        t2.track_number = Some(2);

        let mut t3 = local_track("tidal:track:3");
        t3.album_uri = Some("tidal:album:99".into());
        t3.disc_number = Some(1);
        t3.track_number = Some(3);

        let mut disc2_t2 = t2.clone();
        disc2_t2.disc_number = Some(2);

        let mut other_album = t2.clone();
        other_album.album_uri = Some("tidal:album:100".into());

        assert!(is_consecutive_album_track(&t1, &t2));
        assert!(is_consecutive_album_track(&t2, &t3));
        assert!(!is_consecutive_album_track(&t1, &t3), "skipped track");
        assert!(!is_consecutive_album_track(&t2, &t1), "reverse order");
        assert!(
            !is_consecutive_album_track(&t1, &disc2_t2),
            "different disc"
        );
        assert!(
            !is_consecutive_album_track(&t1, &other_album),
            "different album"
        );
        assert!(
            !is_consecutive_album_track(
                &local_track("tidal:track:1"),
                &local_track("tidal:track:2")
            ),
            "missing album metadata"
        );
    }

    #[test]
    fn autoplay_seed_scan_skips_trailing_videos_and_handles_video_only_queues() {
        let mut mixed = Queue::seeded(0);
        mixed.load(
            Some("tidal:playlist:mixed".into()),
            vec![
                local_track("tidal:track:10"),
                local_track("tidal:video:20"),
                local_track("tidal:video:21"),
            ],
            queue::Start::Index(2),
            false,
        );
        assert_eq!(next_autoplay_seed(&mixed, 0), Some((2, "10".into())));
        assert_eq!(next_autoplay_seed(&mixed, 3), None);

        let mut video_only = Queue::seeded(0);
        video_only.load(
            Some("tidal:playlist:vids".into()),
            vec![local_track("tidal:video:30"), local_track("tidal:video:31")],
            queue::Start::Index(1),
            false,
        );
        assert_eq!(next_autoplay_seed(&video_only, 0), None);
    }

    struct MixedAutoplayCatalog {
        song_url: String,
        playlist_url: String,
        autoplay_seeds: Mutex<Vec<String>>,
    }

    impl Catalog for MixedAutoplayCatalog {
        fn context_tracks(&self, _: &str) -> Result<Vec<LocalTrack>> {
            Err(anyhow!("no contexts"))
        }

        fn tracks(&self, uris: &[String]) -> Result<Vec<LocalTrack>> {
            Ok(uris.iter().map(|uri| local_track(uri)).collect())
        }

        fn stream(&self, _: &str, quality: Quality) -> Result<StreamInfo> {
            Ok(StreamInfo {
                urls: vec![self.song_url.clone()],
                mime: "audio/wav".into(),
                codec: "pcm".into(),
                quality,
                ..StreamInfo::default()
            })
        }

        fn video_stream(&self, _: &str) -> Result<StreamInfo> {
            Ok(StreamInfo {
                urls: vec![self.playlist_url.clone()],
                ..StreamInfo::default()
            })
        }

        fn autoplay(&self, seed_track_id: &str) -> Result<Vec<LocalTrack>> {
            lock(&self.autoplay_seeds).push(seed_track_id.to_string());
            Ok(vec![local_track(&format!("tidal:track:9{seed_track_id}"))])
        }
    }

    fn wait_state(states: &Receiver<LocalState>, test: impl Fn(&LocalState) -> bool) -> LocalState {
        loop {
            let state = states
                .recv_timeout(Duration::from_secs(20))
                .expect("engine never reached expected state");
            if test(&state) {
                return state;
            }
        }
    }

    fn make_engine(catalog: Arc<MixedAutoplayCatalog>) -> (Engine, Receiver<LocalState>) {
        let (sender, states) = mpsc::channel();
        let sender = Mutex::new(sender);
        let notify: Notify = Arc::new(move |event| {
            if let EngineEvent::State(state) = event {
                let _ = lock(&sender).send(state);
            }
        });
        let config = EngineConfig {
            device_name: "Tidalfast".into(),
            quality: Quality::Lossless,
            adaptive: false,
            normalisation: true,
            autoplay: true,
            gapless: true,
            audio_device: None,
            initial_volume: u16::MAX / 2,
            volume_dir: std::path::PathBuf::new(),
            audio_cache_dir: None,
            audio_cache_limit: None,
            crossfade_ms: 0,
            offline_dir: None,
            buffer_ms: crate::sink::DEFAULT_BUFFER_MS,
            eq: crate::eq::shared(),
            proxy: crate::settings::ProxyConfig::Off,
            bit_perfect: false,
            release_device_when_paused: true,
            video: Default::default(),
        };
        let engine = Engine::new(config, catalog as Arc<dyn Catalog>, notify).unwrap();
        wait_state(&states, |s| s.connected);
        (engine, states)
    }

    #[test]
    fn engine_autoplay_skips_trailing_video_and_stops_on_video_only_playlist() {
        use super::ts::fixture::playable_segment;
        let song = tests::serve(wav(decode::RATE, 1.0), None);
        let seg = tests::serve(playable_segment(900_000, 100), None);
        let hls = tests::serve(
            format!("#EXTM3U\n#EXTINF:4,\n{}\n#EXT-X-ENDLIST\n", seg.url).into_bytes(),
            None,
        );

        // Mixed list ending on a video: advancing past the video seeds from track 7.
        let mixed_catalog = Arc::new(MixedAutoplayCatalog {
            song_url: song.url.clone(),
            playlist_url: hls.url.clone(),
            autoplay_seeds: Mutex::new(Vec::new()),
        });
        let (engine, states) = make_engine(Arc::clone(&mixed_catalog));
        engine
            .command(PlayerCommand::Load(LoadSpec {
                uris: vec!["tidal:track:7".into(), "tidal:video:5".into()],
                offset_uri: Some("tidal:video:5".into()),
                play: false,
                ..LoadSpec::default()
            }))
            .unwrap();
        wait_state(&states, |s| {
            s.playback == Playback::Paused
                && !s.loading
                && s.track.as_ref().is_some_and(|t| t.uri == "tidal:video:5")
        });
        engine.command(PlayerCommand::Next).unwrap();
        let auto = wait_state(&states, |s| {
            !s.loading && s.track.as_ref().is_some_and(|t| t.uri == "tidal:track:97")
        });
        assert_eq!(auto.context_uri.as_deref(), Some("tidal:station:track:7"));
        assert_eq!(
            lock(&mixed_catalog.autoplay_seeds)
                .first()
                .map(String::as_str),
            Some("7")
        );
        engine.shutdown();

        // Video-only list on a fresh engine: advancing past the end stops cleanly
        // without calling autoplay.
        let video_catalog = Arc::new(MixedAutoplayCatalog {
            song_url: song.url.clone(),
            playlist_url: hls.url.clone(),
            autoplay_seeds: Mutex::new(Vec::new()),
        });
        let (engine, states) = make_engine(Arc::clone(&video_catalog));
        engine
            .command(PlayerCommand::Load(LoadSpec {
                uris: vec!["tidal:video:5".into()],
                play: false,
                ..LoadSpec::default()
            }))
            .unwrap();
        wait_state(&states, |s| {
            s.playback == Playback::Paused
                && !s.loading
                && s.track.as_ref().is_some_and(|t| t.uri == "tidal:video:5")
        });
        engine.command(PlayerCommand::Next).unwrap();
        wait_state(&states, |s| s.playback == Playback::Stopped && !s.loading);
        assert!(lock(&video_catalog.autoplay_seeds).is_empty());
        engine.shutdown();
    }

    struct SilentSink;

    impl AudioSink for SilentSink {
        fn start(&mut self) -> crate::sink::OutputResult<()> {
            Ok(())
        }
        fn stop(&mut self) -> crate::sink::OutputResult<()> {
            Ok(())
        }
        fn write(&mut self, packet: Packet) -> crate::sink::OutputResult<()> {
            let frames = packet.samples.len() / 2;
            let rate = packet.rate.max(1);
            thread::sleep(Duration::from_secs_f64(frames as f64 / f64::from(rate)));
            Ok(())
        }
    }

    fn make_silent_engine(
        catalog: Arc<dyn Catalog>,
        autoplay: bool,
    ) -> (Engine, Receiver<LocalState>) {
        let (sender, states) = mpsc::channel();
        let sender = Mutex::new(sender);
        let notify: Notify = Arc::new(move |event| {
            if let EngineEvent::State(state) = event {
                let _ = lock(&sender).send(state);
            }
        });
        let config = EngineConfig {
            device_name: "Tidalfast".into(),
            quality: Quality::Lossless,
            adaptive: false,
            normalisation: true,
            autoplay,
            gapless: true,
            audio_device: None,
            initial_volume: u16::MAX / 2,
            volume_dir: std::path::PathBuf::new(),
            audio_cache_dir: None,
            audio_cache_limit: None,
            crossfade_ms: 0,
            offline_dir: None,
            buffer_ms: crate::sink::DEFAULT_BUFFER_MS,
            eq: crate::eq::shared(),
            proxy: crate::settings::ProxyConfig::Off,
            bit_perfect: false,
            release_device_when_paused: true,
            video: Default::default(),
        };
        let engine = Engine::with_outputs(
            config,
            catalog,
            notify,
            exclusive::platform_opener(),
            Some(Arc::new(|| Box::new(SilentSink) as Box<dyn AudioSink>)),
        )
        .unwrap();
        wait_state(&states, |s| s.connected);
        (engine, states)
    }

    #[test]
    fn prefer_album_gain_restores_after_unshuffling_and_rejects_autoplay() {
        assert!(prefer_album_gain(Some("tidal:album:1"), false, false));
        assert!(!prefer_album_gain(Some("tidal:album:1"), true, false));
        assert!(!prefer_album_gain(Some("tidal:album:1"), false, true));
        assert!(!prefer_album_gain(Some("tidal:playlist:1"), false, false));
        assert!(!prefer_album_gain(None, false, false));
    }

    #[test]
    fn resolve_online_handles_video_context_uri() {
        let catalog = MixedAutoplayCatalog {
            song_url: String::new(),
            playlist_url: String::new(),
            autoplay_seeds: Mutex::new(Vec::new()),
        };
        let tracks = resolve_online(
            &catalog,
            &LoadSpec {
                context_uri: Some("tidal:video:42".into()),
                ..LoadSpec::default()
            },
        )
        .expect("video context URI should resolve via catalog.tracks");
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].uri, "tidal:video:42");
    }

    #[test]
    fn explicit_play_and_pause_commands_are_idempotent() {
        let song = tests::serve(wav(decode::RATE, 4.0), None);
        let catalog = Arc::new(MixedAutoplayCatalog {
            song_url: song.url.clone(),
            playlist_url: String::new(),
            autoplay_seeds: Mutex::new(Vec::new()),
        });
        let (engine, states) = make_silent_engine(catalog, false);
        engine
            .command(PlayerCommand::Load(LoadSpec {
                uris: vec!["tidal:track:1".into()],
                play: false,
                ..LoadSpec::default()
            }))
            .unwrap();
        wait_state(&states, |s| s.playback == Playback::Paused && !s.loading);

        // Two rapid Play commands stay playing rather than toggling back to paused.
        engine.command(PlayerCommand::Play).unwrap();
        engine.command(PlayerCommand::Play).unwrap();
        engine
            .command(PlayerCommand::Repeat(RepeatMode::Context))
            .unwrap();
        let after_plays = wait_state(&states, |s| s.repeat == RepeatMode::Context);
        assert_eq!(after_plays.playback, Playback::Playing);

        // Two rapid Pause commands stay paused rather than toggling back to playing.
        engine.command(PlayerCommand::Pause).unwrap();
        engine.command(PlayerCommand::Pause).unwrap();
        engine
            .command(PlayerCommand::Repeat(RepeatMode::Off))
            .unwrap();
        let after_pauses = wait_state(&states, |s| s.repeat == RepeatMode::Off);
        assert_eq!(after_pauses.playback, Playback::Paused);
        engine.shutdown();
    }

    #[test]
    fn previous_at_end_of_queue_steps_back_or_replays_last_track() {
        let song = tests::serve(wav(decode::RATE, 4.0), None);
        let catalog = Arc::new(MixedAutoplayCatalog {
            song_url: song.url.clone(),
            playlist_url: String::new(),
            autoplay_seeds: Mutex::new(Vec::new()),
        });
        let (engine, states) = make_silent_engine(catalog, false);
        engine
            .command(PlayerCommand::Load(LoadSpec {
                uris: vec!["tidal:track:1".into(), "tidal:track:2".into()],
                offset_uri: Some("tidal:track:2".into()),
                play: false,
                ..LoadSpec::default()
            }))
            .unwrap();
        wait_state(&states, |s| {
            s.playback == Playback::Paused
                && !s.loading
                && s.track.as_ref().is_some_and(|t| t.uri == "tidal:track:2")
        });
        // Advance past end of queue with autoplay off so current becomes None.
        engine.command(PlayerCommand::Next).unwrap();
        wait_state(&states, |s| s.playback == Playback::Stopped && !s.loading);

        engine.command(PlayerCommand::Previous).unwrap();
        let resumed = wait_state(&states, |s| {
            s.playback == Playback::Playing
                && !s.loading
                && s.track.as_ref().is_some_and(|t| t.uri == "tidal:track:1")
        });
        assert_eq!(resumed.track.unwrap().uri, "tidal:track:1");
        engine.shutdown();

        // Single-track queue stopped at end replays that track on Previous.
        let catalog2 = Arc::new(MixedAutoplayCatalog {
            song_url: song.url.clone(),
            playlist_url: String::new(),
            autoplay_seeds: Mutex::new(Vec::new()),
        });
        let (engine2, states2) = make_silent_engine(catalog2, false);
        engine2
            .command(PlayerCommand::Load(LoadSpec {
                uris: vec!["tidal:track:9".into()],
                play: false,
                ..LoadSpec::default()
            }))
            .unwrap();
        wait_state(&states2, |s| {
            s.playback == Playback::Paused
                && !s.loading
                && s.track.as_ref().is_some_and(|t| t.uri == "tidal:track:9")
        });
        engine2.command(PlayerCommand::Next).unwrap();
        wait_state(&states2, |s| s.playback == Playback::Stopped && !s.loading);

        engine2.command(PlayerCommand::Previous).unwrap();
        let replayed = wait_state(&states2, |s| {
            s.playback == Playback::Playing
                && !s.loading
                && s.track.as_ref().is_some_and(|t| t.uri == "tidal:track:9")
        });
        assert_eq!(replayed.track.unwrap().uri, "tidal:track:9");
        engine2.shutdown();
    }

    /// The output says how long a packet waits from when it is handed over, so
    /// the position's clock starts there too, however long writing it took.
    #[test]
    fn the_position_is_timed_from_when_its_sound_is_handed_over() {
        const WRITE: Duration = Duration::from_millis(150);

        /// When each packet came, and how much sound came before it.
        type Handed = Arc<Mutex<Vec<(Instant, f64)>>>;
        struct SlowSink(Handed, f64);
        impl AudioSink for SlowSink {
            fn start(&mut self) -> crate::sink::OutputResult<()> {
                Ok(())
            }
            fn stop(&mut self) -> crate::sink::OutputResult<()> {
                Ok(())
            }
            fn write(&mut self, packet: Packet) -> crate::sink::OutputResult<()> {
                lock(&self.0).push((Instant::now(), self.1));
                self.1 += packet.frames() as f64 * 1_000.0 / f64::from(packet.rate.max(1));
                thread::sleep(WRITE);
                Ok(())
            }
        }

        let song = tests::serve(wav(decode::RATE, 4.0), None);
        let catalog = Arc::new(MixedAutoplayCatalog {
            song_url: song.url.clone(),
            playlist_url: String::new(),
            autoplay_seeds: Mutex::new(Vec::new()),
        });
        let (sender, states) = mpsc::channel();
        let sender = Mutex::new(sender);
        let notify: Notify = Arc::new(move |event| {
            if let EngineEvent::State(state) = event {
                let _ = lock(&sender).send(state);
            }
        });
        let handed = Handed::default();
        let sink_handed = Arc::clone(&handed);
        let engine = Engine::with_outputs(
            EngineConfig {
                device_name: "Tidalfast".into(),
                quality: Quality::Lossless,
                adaptive: false,
                normalisation: true,
                autoplay: false,
                gapless: true,
                audio_device: None,
                initial_volume: u16::MAX / 2,
                volume_dir: std::path::PathBuf::new(),
                audio_cache_dir: None,
                audio_cache_limit: None,
                crossfade_ms: 0,
                offline_dir: None,
                buffer_ms: crate::sink::DEFAULT_BUFFER_MS,
                eq: crate::eq::shared(),
                proxy: crate::settings::ProxyConfig::Off,
                bit_perfect: false,
                release_device_when_paused: true,
                video: Default::default(),
            },
            catalog,
            notify,
            exclusive::platform_opener(),
            Some(Arc::new(move || {
                Box::new(SlowSink(Arc::clone(&sink_handed), 0.0)) as Box<dyn AudioSink>
            })),
        )
        .unwrap();
        wait_state(&states, |s| s.connected);
        engine
            .command(PlayerCommand::Load(LoadSpec {
                uris: vec!["tidal:track:1".into()],
                play: true,
                ..LoadSpec::default()
            }))
            .unwrap();
        // Past the report that the song plays, which comes before any sound.
        let state = wait_state(&states, |s| {
            s.playback == Playback::Playing && s.position_ms > 0
        });
        let at = state.position_at.expect("a playing song's clock runs");
        let handed = lock(&handed);
        let (came, _) = handed
            .iter()
            .find(|(_, before)| (before - f64::from(state.position_ms)).abs() < 2.0)
            .expect("the position is where a packet starts");
        let late = at.saturating_duration_since(*came);
        assert!(late < WRITE / 2, "timed {late:?} after it was handed over");
        drop(handed);
        engine.shutdown();
    }

    #[test]
    fn pause_rewinds_by_output_delay_and_natural_end_drains_sink() {
        use std::sync::atomic::AtomicUsize;

        struct TrackingSink {
            audio: Arc<std::sync::OnceLock<Arc<AudioControl>>>,
            delay: Duration,
            fast: Arc<AtomicBool>,
            writes: Arc<AtomicUsize>,
            stops: Arc<AtomicUsize>,
            drains: Arc<AtomicUsize>,
        }

        impl AudioSink for TrackingSink {
            fn start(&mut self) -> crate::sink::OutputResult<()> {
                Ok(())
            }
            fn stop(&mut self) -> crate::sink::OutputResult<()> {
                self.stops.fetch_add(1, Ordering::SeqCst);
                if let Some(audio) = self.audio.get() {
                    audio.set_output_delay(Duration::ZERO);
                }
                Ok(())
            }
            fn drain(&mut self) -> crate::sink::OutputResult<()> {
                self.drains.fetch_add(1, Ordering::SeqCst);
                if let Some(audio) = self.audio.get() {
                    audio.set_output_delay(Duration::ZERO);
                }
                Ok(())
            }
            fn write(&mut self, packet: Packet) -> crate::sink::OutputResult<()> {
                if let Some(audio) = self.audio.get() {
                    audio.set_output_delay(self.delay);
                }
                self.writes.fetch_add(1, Ordering::SeqCst);
                if !self.fast.load(Ordering::SeqCst) {
                    let frames = packet.samples.len() / 2;
                    let rate = packet.rate.max(1);
                    thread::sleep(Duration::from_secs_f64(frames as f64 / f64::from(rate)));
                }
                Ok(())
            }
        }

        let song = tests::serve(wav(decode::RATE, 4.0), None);
        let catalog = Arc::new(MixedAutoplayCatalog {
            song_url: song.url.clone(),
            playlist_url: String::new(),
            autoplay_seeds: Mutex::new(Vec::new()),
        });
        let (sender, states) = mpsc::channel();
        let sender = Mutex::new(sender);
        let notify: Notify = Arc::new(move |event| {
            if let EngineEvent::State(state) = event {
                let _ = lock(&sender).send(state);
            }
        });
        let audio_slot = Arc::new(std::sync::OnceLock::new());
        let fast = Arc::new(AtomicBool::new(false));
        let writes = Arc::new(AtomicUsize::new(0));
        let stops = Arc::new(AtomicUsize::new(0));
        let drains = Arc::new(AtomicUsize::new(0));
        let config = EngineConfig {
            device_name: "Tidalfast".into(),
            quality: Quality::Lossless,
            adaptive: false,
            normalisation: true,
            autoplay: false,
            gapless: true,
            audio_device: None,
            initial_volume: u16::MAX / 2,
            volume_dir: std::path::PathBuf::new(),
            audio_cache_dir: None,
            audio_cache_limit: None,
            crossfade_ms: 0,
            offline_dir: None,
            buffer_ms: crate::sink::DEFAULT_BUFFER_MS,
            eq: crate::eq::shared(),
            proxy: crate::settings::ProxyConfig::Off,
            bit_perfect: false,
            release_device_when_paused: true,
            video: Default::default(),
        };
        let sink_audio = Arc::clone(&audio_slot);
        let sink_fast = Arc::clone(&fast);
        let sink_writes = Arc::clone(&writes);
        let sink_stops = Arc::clone(&stops);
        let sink_drains = Arc::clone(&drains);
        let engine = Engine::with_outputs(
            config,
            catalog,
            notify,
            exclusive::platform_opener(),
            Some(Arc::new(move || {
                Box::new(TrackingSink {
                    audio: Arc::clone(&sink_audio),
                    delay: Duration::from_millis(1_500),
                    fast: Arc::clone(&sink_fast),
                    writes: Arc::clone(&sink_writes),
                    stops: Arc::clone(&sink_stops),
                    drains: Arc::clone(&sink_drains),
                }) as Box<dyn AudioSink>
            })),
        )
        .unwrap();
        let _ = audio_slot.set(Arc::clone(&engine.audio));
        wait_state(&states, |s| s.connected);

        engine
            .command(PlayerCommand::Load(LoadSpec {
                uris: vec!["tidal:track:1".into()],
                position_ms: 2_000,
                play: true,
                ..LoadSpec::default()
            }))
            .unwrap();
        wait_state(&states, |s| s.playback == Playback::Playing && !s.loading);
        let deadline = Instant::now() + Duration::from_secs(5);
        while writes.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(writes.load(Ordering::SeqCst) >= 1);

        engine.command(PlayerCommand::Pause).unwrap();
        let paused = wait_state(&states, |s| s.playback == Playback::Paused);
        assert_eq!(stops.load(Ordering::SeqCst), 1, "pause calls stop");
        assert_eq!(drains.load(Ordering::SeqCst), 0, "pause does not drain");
        assert!(
            paused.position_ms < 1_500,
            "pause must rewind by 1500 ms output delay from ~2000 ms, got {} ms",
            paused.position_ms
        );

        // Resume at full speed and play to the natural end of the track.
        fast.store(true, Ordering::SeqCst);
        engine.command(PlayerCommand::Play).unwrap();
        wait_state(&states, |s| s.playback == Playback::Stopped && !s.loading);
        assert_eq!(drains.load(Ordering::SeqCst), 1, "natural end drains sink");
        engine.shutdown();
    }

    #[test]
    fn single_track_and_list_loads_with_offset_track_start_without_waiting_for_catalog() {
        use std::sync::Condvar;

        struct BlockingTracksCatalog {
            song_url: String,
            release: Mutex<bool>,
            ready: Condvar,
        }

        impl Catalog for BlockingTracksCatalog {
            fn context_tracks(&self, _: &str) -> Result<Vec<LocalTrack>> {
                Err(anyhow!("unexpected context_tracks"))
            }
            fn tracks(&self, uris: &[String]) -> Result<Vec<LocalTrack>> {
                let mut released = lock(&self.release);
                while !*released {
                    released = self
                        .ready
                        .wait(released)
                        .unwrap_or_else(PoisonError::into_inner);
                }
                Ok(uris.iter().map(|uri| local_track(uri)).collect())
            }
            fn stream(&self, _: &str, quality: Quality) -> Result<StreamInfo> {
                Ok(StreamInfo {
                    urls: vec![self.song_url.clone()],
                    mime: "audio/wav".into(),
                    codec: "pcm".into(),
                    quality,
                    ..StreamInfo::default()
                })
            }
            fn autoplay(&self, _: &str) -> Result<Vec<LocalTrack>> {
                Ok(Vec::new())
            }
        }

        let song = tests::serve(wav(decode::RATE, 1.0), None);
        let catalog = Arc::new(BlockingTracksCatalog {
            song_url: song.url.clone(),
            release: Mutex::new(false),
            ready: Condvar::new(),
        });
        let (engine, states) = make_silent_engine(Arc::clone(&catalog) as Arc<dyn Catalog>, false);

        // 1. Single track with offset_track starts immediately without calling catalog.tracks().
        engine
            .command(PlayerCommand::Load(LoadSpec {
                context_uri: Some("tidal:track:11".into()),
                offset_track: Some(Box::new(local_track("tidal:track:11"))),
                play: false,
                ..LoadSpec::default()
            }))
            .unwrap();
        let single_deadline = Instant::now() + Duration::from_secs(2);
        let single = loop {
            let left = single_deadline.saturating_duration_since(Instant::now());
            assert!(
                !left.is_zero(),
                "single track blocked waiting on catalog.tracks"
            );
            let state = states.recv_timeout(left).expect("single track timed out");
            if !state.loading
                && state.playback == Playback::Paused
                && state
                    .track
                    .as_ref()
                    .is_some_and(|t| t.uri == "tidal:track:11")
            {
                break state;
            }
        };
        assert_eq!(single.track.unwrap().uri, "tidal:track:11");

        // 2. Plain track list with offset_track starts chosen track immediately while catalog.tracks blocks.
        engine
            .command(PlayerCommand::Load(LoadSpec {
                uris: vec![
                    "tidal:track:21".into(),
                    "tidal:track:22".into(),
                    "tidal:track:23".into(),
                ],
                offset_index: Some(1),
                offset_track: Some(Box::new(local_track("tidal:track:22"))),
                play: false,
                ..LoadSpec::default()
            }))
            .unwrap();
        let list_deadline = Instant::now() + Duration::from_secs(2);
        let list = loop {
            let left = list_deadline.saturating_duration_since(Instant::now());
            assert!(
                !left.is_zero(),
                "track list blocked waiting on catalog.tracks"
            );
            let state = states.recv_timeout(left).expect("track list timed out");
            if !state.loading
                && state.playback == Playback::Paused
                && state
                    .track
                    .as_ref()
                    .is_some_and(|t| t.uri == "tidal:track:22")
            {
                break state;
            }
        };
        assert_eq!(list.track.unwrap().uri, "tidal:track:22");

        // Release background resolution and verify queue places remaining tracks around track 22.
        *lock(&catalog.release) = true;
        catalog.ready.notify_all();
        let place_deadline = Instant::now() + Duration::from_secs(3);
        while engine.queue(10).next_up.is_empty() && Instant::now() < place_deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            engine.queue(10).next_up.first().map(|t| t.uri.as_str()),
            Some("tidal:track:23")
        );
        engine.shutdown();
    }

    #[test]
    fn cached_playing_track_preloads_next_early_after_download_finishes() {
        struct LongTrackCatalog {
            song_url: String,
        }
        impl Catalog for LongTrackCatalog {
            fn context_tracks(&self, _: &str) -> Result<Vec<LocalTrack>> {
                Ok(vec![
                    LocalTrack {
                        uri: "tidal:track:101".into(),
                        title: "One".into(),
                        duration_ms: 120_000,
                        ..LocalTrack::default()
                    },
                    LocalTrack {
                        uri: "tidal:track:102".into(),
                        title: "Two".into(),
                        duration_ms: 120_000,
                        ..LocalTrack::default()
                    },
                ])
            }
            fn tracks(&self, uris: &[String]) -> Result<Vec<LocalTrack>> {
                Ok(uris.iter().map(|u| local_track(u)).collect())
            }
            fn stream(&self, _: &str, quality: Quality) -> Result<StreamInfo> {
                Ok(StreamInfo {
                    urls: vec![self.song_url.clone()],
                    mime: "audio/wav".into(),
                    codec: "pcm".into(),
                    quality,
                    ..StreamInfo::default()
                })
            }
            fn autoplay(&self, _: &str) -> Result<Vec<LocalTrack>> {
                Ok(Vec::new())
            }
        }

        struct CappedSink {
            frames: Arc<AtomicU64>,
            stop_at_frames: u64,
            done: Arc<AtomicBool>,
        }
        impl AudioSink for CappedSink {
            fn start(&mut self) -> crate::sink::OutputResult<()> {
                Ok(())
            }
            fn stop(&mut self) -> crate::sink::OutputResult<()> {
                self.done.store(true, Ordering::SeqCst);
                Ok(())
            }
            fn write(&mut self, packet: Packet) -> crate::sink::OutputResult<()> {
                let total = self
                    .frames
                    .fetch_add((packet.samples.len() / 2) as u64, Ordering::SeqCst)
                    + (packet.samples.len() / 2) as u64;
                if total >= self.stop_at_frames {
                    // Hold playback around ~4 s (remaining ~21 s > 15 s PRELOAD)
                    // until shutdown so only early preload can trigger.
                    while !self.done.load(Ordering::SeqCst) {
                        thread::sleep(Duration::from_millis(10));
                    }
                }
                Ok(())
            }
        }

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let cache_dir = std::env::temp_dir().join(format!(
            "tidalfast-early-preload-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&cache_dir).unwrap();
        // 25 seconds of audio; sink holds at ~4 s so remaining is ~21 s (> 15 s PRELOAD).
        let song = tests::serve(wav(decode::RATE, 25.0), None);
        let catalog = Arc::new(LongTrackCatalog {
            song_url: song.url.clone(),
        });
        let (sender, states) = mpsc::channel();
        let sender = Mutex::new(sender);
        let notify: Notify = Arc::new(move |event| {
            if let EngineEvent::State(state) = event {
                let _ = lock(&sender).send(state);
            }
        });
        let frames = Arc::new(AtomicU64::new(0));
        let done = Arc::new(AtomicBool::new(false));
        let sink_frames = Arc::clone(&frames);
        let sink_done = Arc::clone(&done);
        let config = EngineConfig {
            device_name: "Tidalfast".into(),
            quality: Quality::Lossless,
            adaptive: false,
            normalisation: true,
            autoplay: false,
            gapless: true,
            audio_device: None,
            initial_volume: u16::MAX / 2,
            volume_dir: std::path::PathBuf::new(),
            audio_cache_dir: Some(cache_dir.clone()),
            audio_cache_limit: Some(64 * 1024 * 1024),
            crossfade_ms: 0,
            offline_dir: None,
            buffer_ms: crate::sink::DEFAULT_BUFFER_MS,
            eq: crate::eq::shared(),
            proxy: crate::settings::ProxyConfig::Off,
            bit_perfect: false,
            release_device_when_paused: true,
            video: Default::default(),
        };
        let engine = Engine::with_outputs(
            config,
            catalog,
            notify,
            exclusive::platform_opener(),
            Some(Arc::new(move || {
                Box::new(CappedSink {
                    frames: Arc::clone(&sink_frames),
                    stop_at_frames: u64::from(decode::RATE) * 4,
                    done: Arc::clone(&sink_done),
                }) as Box<dyn AudioSink>
            })),
        )
        .unwrap();
        wait_state(&states, |s| s.connected);
        engine
            .command(PlayerCommand::Load(LoadSpec {
                context_uri: Some("tidal:album:99".into()),
                play: true,
                ..LoadSpec::default()
            }))
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(4);
        let mut saw_early_preload = false;
        while Instant::now() < deadline {
            let left = deadline.saturating_duration_since(Instant::now());
            let Ok(state) = states.recv_timeout(left) else {
                break;
            };
            if state.preloading.as_deref() == Some("tidal:track:102")
                && state
                    .track
                    .as_ref()
                    .is_some_and(|t| t.uri == "tidal:track:101")
            {
                saw_early_preload = true;
                break;
            }
        }
        done.store(true, Ordering::SeqCst);
        engine.shutdown();
        let _ = std::fs::remove_dir_all(&cache_dir);
        assert!(
            saw_early_preload,
            "next track should preload early once download completes and track passes 3 s"
        );
    }

    #[test]
    fn pausing_during_load_or_loading_paused_stops_active_sink() {
        use std::sync::Condvar;
        use std::sync::atomic::AtomicUsize;

        struct BlockingContextCatalog {
            song_url: String,
            state: Mutex<(bool, bool)>,
            changed: Condvar,
        }

        impl Catalog for BlockingContextCatalog {
            fn context_tracks(&self, _: &str) -> Result<Vec<LocalTrack>> {
                let mut state = lock(&self.state);
                state.0 = true;
                self.changed.notify_all();
                while !state.1 {
                    state = self
                        .changed
                        .wait(state)
                        .unwrap_or_else(PoisonError::into_inner);
                }
                Ok(vec![local_track("tidal:track:2")])
            }
            fn tracks(&self, uris: &[String]) -> Result<Vec<LocalTrack>> {
                Ok(uris.iter().map(|uri| local_track(uri)).collect())
            }
            fn stream(&self, _: &str, quality: Quality) -> Result<StreamInfo> {
                Ok(StreamInfo {
                    urls: vec![self.song_url.clone()],
                    mime: "audio/wav".into(),
                    codec: "pcm".into(),
                    quality,
                    ..StreamInfo::default()
                })
            }
            fn autoplay(&self, _: &str) -> Result<Vec<LocalTrack>> {
                Ok(Vec::new())
            }
        }

        struct CountingSink {
            starts: Arc<AtomicUsize>,
            stops: Arc<AtomicUsize>,
            writes: Arc<AtomicUsize>,
        }

        impl AudioSink for CountingSink {
            fn start(&mut self) -> crate::sink::OutputResult<()> {
                self.starts.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
            fn stop(&mut self) -> crate::sink::OutputResult<()> {
                self.stops.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
            fn write(&mut self, packet: Packet) -> crate::sink::OutputResult<()> {
                self.writes.fetch_add(1, Ordering::SeqCst);
                let frames = packet.samples.len() / 2;
                let rate = packet.rate.max(1);
                thread::sleep(Duration::from_secs_f64(frames as f64 / f64::from(rate)));
                Ok(())
            }
        }

        let song = tests::serve(wav(decode::RATE, 4.0), None);
        let catalog = Arc::new(BlockingContextCatalog {
            song_url: song.url.clone(),
            state: Mutex::new((false, false)),
            changed: Condvar::new(),
        });
        let (sender, states) = mpsc::channel();
        let sender = Mutex::new(sender);
        let notify: Notify = Arc::new(move |event| {
            if let EngineEvent::State(state) = event {
                let _ = lock(&sender).send(state);
            }
        });
        let starts = Arc::new(AtomicUsize::new(0));
        let stops = Arc::new(AtomicUsize::new(0));
        let writes = Arc::new(AtomicUsize::new(0));
        let config = EngineConfig {
            device_name: "Tidalfast".into(),
            quality: Quality::Lossless,
            adaptive: false,
            normalisation: true,
            autoplay: false,
            gapless: true,
            audio_device: None,
            initial_volume: u16::MAX / 2,
            volume_dir: std::path::PathBuf::new(),
            audio_cache_dir: None,
            audio_cache_limit: None,
            crossfade_ms: 0,
            offline_dir: None,
            buffer_ms: crate::sink::DEFAULT_BUFFER_MS,
            eq: crate::eq::shared(),
            proxy: crate::settings::ProxyConfig::Off,
            bit_perfect: false,
            release_device_when_paused: true,
            video: Default::default(),
        };
        let sink_starts = Arc::clone(&starts);
        let sink_stops = Arc::clone(&stops);
        let sink_writes = Arc::clone(&writes);
        let engine = Engine::with_outputs(
            config,
            Arc::clone(&catalog) as Arc<dyn Catalog>,
            notify,
            exclusive::platform_opener(),
            Some(Arc::new(move || {
                Box::new(CountingSink {
                    starts: Arc::clone(&sink_starts),
                    stops: Arc::clone(&sink_stops),
                    writes: Arc::clone(&sink_writes),
                }) as Box<dyn AudioSink>
            })),
        )
        .unwrap();
        wait_state(&states, |s| s.connected);

        // 1. Start playing track 1 so the output sink is active.
        engine
            .command(PlayerCommand::Load(LoadSpec {
                uris: vec!["tidal:track:1".into()],
                play: true,
                ..LoadSpec::default()
            }))
            .unwrap();
        wait_state(&states, |s| s.playback == Playback::Playing && !s.loading);
        let deadline = Instant::now() + Duration::from_secs(3);
        while writes.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(starts.load(Ordering::SeqCst), 1);
        assert_eq!(stops.load(Ordering::SeqCst), 0);

        // 2. Start a slow load, then pause before context resolution finishes.
        engine
            .command(PlayerCommand::Load(LoadSpec {
                context_uri: Some("tidal:playlist:slow".into()),
                play: true,
                ..LoadSpec::default()
            }))
            .unwrap();
        let entered_deadline = Instant::now() + Duration::from_secs(3);
        let mut state = lock(&catalog.state);
        while !state.0 {
            let left = entered_deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "context_tracks was never called");
            state = catalog
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        drop(state);

        engine.command(PlayerCommand::Pause).unwrap();
        let stop_deadline = Instant::now() + Duration::from_secs(3);
        while stops.load(Ordering::SeqCst) < 1 && Instant::now() < stop_deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            stops.load(Ordering::SeqCst),
            1,
            "pausing during an in-flight load must stop the active sink immediately"
        );

        // Release context load; track 2 settles into Paused without restarting the sink.
        lock(&catalog.state).1 = true;
        catalog.changed.notify_all();
        wait_state(&states, |s| {
            !s.loading
                && s.playback == Playback::Paused
                && s.track.as_ref().is_some_and(|t| t.uri == "tidal:track:2")
        });
        assert_eq!(starts.load(Ordering::SeqCst), 1);
        assert_eq!(stops.load(Ordering::SeqCst), 1);

        // 3. Resume playback, then issue a paused Load (play: false).
        let before_writes = writes.load(Ordering::SeqCst);
        engine.command(PlayerCommand::Play).unwrap();
        wait_state(&states, |s| s.playback == Playback::Playing);
        let play_deadline = Instant::now() + Duration::from_secs(3);
        while writes.load(Ordering::SeqCst) == before_writes && Instant::now() < play_deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(starts.load(Ordering::SeqCst), 2);

        engine
            .command(PlayerCommand::Load(LoadSpec {
                uris: vec!["tidal:track:1".into()],
                play: false,
                ..LoadSpec::default()
            }))
            .unwrap();
        wait_state(&states, |s| {
            !s.loading
                && s.playback == Playback::Paused
                && s.track.as_ref().is_some_and(|t| t.uri == "tidal:track:1")
        });
        assert_eq!(
            stops.load(Ordering::SeqCst),
            2,
            "loading with play: false must stop the active sink"
        );
        assert_eq!(starts.load(Ordering::SeqCst), 2);
        engine.shutdown();
    }
}
