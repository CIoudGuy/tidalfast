//! WASAPI exclusive mode, the bit-perfect output on Windows.
//!
//! cpal, under fastframe-audio, only opens shared-mode streams, which
//! Windows mixes and converts to the device's mix format. This opens the
//! endpoint itself in exclusive, event-driven mode at a format probed with
//! `IsFormatSupported`, on a render thread of its own that holds every COM
//! object. The engine queues bytes; the thread hands them to the device a
//! period at a time and plays silence when the queue runs dry.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering, fence};
use std::sync::mpsc;
use std::sync::{Arc, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Devices::Properties::DEVPKEY_Device_FriendlyName;
use windows::Win32::Foundation::{
    CloseHandle, E_NOINTERFACE, E_POINTER, HANDLE, PROPERTYKEY, S_OK, WAIT_OBJECT_0,
};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED, AUDCLNT_E_DEVICE_IN_USE, AUDCLNT_E_DEVICE_INVALIDATED,
    AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED, AUDCLNT_E_UNSUPPORTED_FORMAT,
    AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, DEVICE_STATE,
    DEVICE_STATE_ACTIVE, EDataFlow, ERole, IAudioClient, IAudioRenderClient, IMMDevice,
    IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Vtbl, MMDeviceEnumerator,
    WAVE_FORMAT_PCM, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0, eConsole, eRender,
};
use windows::Win32::Media::KernelStreaming::{
    KSDATAFORMAT_SUBTYPE_PCM, SPEAKER_FRONT_LEFT, SPEAKER_FRONT_RIGHT, WAVE_FORMAT_EXTENSIBLE,
};
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, STGM_READ,
};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW, GetCurrentThread,
    ResetEvent, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL, WaitForSingleObject,
};
use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, PCWSTR, w};

use super::ring::{Shared, start_at};
use super::{Capabilities, Device, DeviceFormat, PROBED_RATES, Refusal, Want, candidates};

/// `QueryHardwareSupport`'s bit for a volume control in hardware
/// (`endpointvolume.h`), which the windows crate does not carry.
const ENDPOINT_HARDWARE_SUPPORT_VOLUME: u32 = 0x1;
/// How long the render thread waits for the device to ask for sound
/// before calling it gone.
const EVENT_TIMEOUT_MS: u32 = 2_000;
/// How long an open may take before the engine gives up on it.
const OPEN_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) struct Wasapi {
    name: String,
    format: DeviceFormat,
    /// Bytes queued before `write` waits.
    capacity: usize,
    /// The device's period, which the last queued sound takes to play.
    period: Duration,
    /// The endpoint has a volume control in hardware.
    hardware_volume: bool,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

/// Opens `name`, or the default output, exclusively for `want`.
pub(super) fn open(
    name: Option<&str>,
    want: Want,
    buffer: Duration,
) -> Result<Box<dyn Device>, Refusal> {
    let shared = Arc::new(Shared::default());
    let (opened, answer) = mpsc::channel();
    let name = name
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string);
    let render = Arc::clone(&shared);
    let thread = thread::Builder::new()
        .name("wasapi-exclusive".into())
        .spawn(move || render_thread(name.as_deref(), want, render, &opened))
        .map_err(|error| {
            Refusal::Failed(format!("unable to start the exclusive output: {error}"))
        })?;
    match answer.recv_timeout(OPEN_TIMEOUT) {
        Ok(Ok(Opened {
            name,
            format,
            period,
            hardware_volume,
        })) => {
            let rate = u64::from(format.sample_rate);
            let capacity =
                (rate * buffer.as_millis() as u64 / 1000) as usize * format.block_align();
            shared.change(|ring| ring.start_at = start_at(capacity, format.block_align()));
            Ok(Box::new(Wasapi {
                name,
                format,
                capacity: capacity.max(format.block_align()),
                period,
                hardware_volume,
                shared,
                thread: Some(thread),
            }))
        }
        Ok(Err(refusal)) => {
            let _ = thread.join();
            Err(refusal)
        }
        Err(_) => {
            shared.change(|ring| ring.closing = true);
            Err(Refusal::Failed(
                "the audio device did not answer in time".into(),
            ))
        }
    }
}

impl Device for Wasapi {
    fn name(&self) -> &str {
        &self.name
    }

    fn format(&self) -> DeviceFormat {
        self.format
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.shared.write(bytes, self.capacity)
    }

    fn play(&mut self) {
        self.shared.change(|ring| ring.playing = true);
    }

    fn drain(&mut self, timeout: Duration) {
        if self.shared.drain(timeout) {
            // The last of it is in the device's buffer, two periods deep.
            thread::sleep(self.period * 2);
        }
    }

    fn flush(&mut self) {
        self.shared.change(|ring| ring.data.clear());
    }

    fn pause(&mut self) {
        self.shared.change(|ring| ring.playing = false);
    }

    fn has_volume(&self) -> bool {
        self.hardware_volume
    }

    fn set_volume(&mut self, gain: f64) {
        self.shared.change(|ring| ring.volume = Some(gain));
    }

    fn interrupt_hook(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
        let shared = Arc::clone(&self.shared);
        Some(Arc::new(move || {
            shared.change(|ring| ring.data.clear());
        }))
    }

    fn is_lost(&self) -> bool {
        self.shared.lock().failed.is_some()
    }
}

impl Drop for Wasapi {
    fn drop(&mut self) {
        self.shared.change(|ring| ring.closing = true);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Opened {
    name: String,
    format: DeviceFormat,
    period: Duration,
    hardware_volume: bool,
}

fn render_thread(
    name: Option<&str>,
    want: Want,
    shared: Arc<Shared>,
    opened: &mpsc::Sender<Result<Opened, Refusal>>,
) {
    // SAFETY: COM is initialised on this thread, which owns every COM
    // object below, and uninitialised only after they are dropped.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    {
        // SAFETY: the stream's COM objects are made and used on this thread.
        match unsafe { Stream::open(name, want, &shared) } {
            Ok(stream) => {
                let _ = opened.send(Ok(Opened {
                    name: stream.name.clone(),
                    format: stream.format,
                    period: stream.period,
                    hardware_volume: stream.volume.is_some(),
                }));
                stream.run(&shared);
            }
            Err(refusal) => {
                let _ = opened.send(Err(refusal));
            }
        }
    }
    if com.is_ok() {
        // SAFETY: pairs the successful CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
}

/// Whether a Windows default-device change event means the console render
/// endpoint switched away from `opened_id`.
fn should_switch_default(
    flow: EDataFlow,
    role: ERole,
    opened_id: &str,
    new_id: Option<&str>,
) -> bool {
    flow == eRender
        && role == eConsole
        && new_id.is_none_or(|id| !id.eq_ignore_ascii_case(opened_id))
}

/// Minimal COM object implementing `IMMNotificationClient` so WASAPI exclusive
/// mode notices Windows default-output switches (such as plugging in a USB DAC)
/// when following the default device.
#[repr(C)]
struct DefaultWatchClient {
    _vtbl: &'static IMMNotificationClient_Vtbl,
    refs: AtomicU32,
    endpoint_id: String,
    changed: Arc<AtomicBool>,
    shared: Arc<Shared>,
}

static DEFAULT_WATCH_VTBL: IMMNotificationClient_Vtbl = IMMNotificationClient_Vtbl {
    base__: IUnknown_Vtbl {
        QueryInterface: watch_query_interface,
        AddRef: watch_add_ref,
        Release: watch_release,
    },
    OnDeviceStateChanged: watch_on_device_state_changed,
    OnDeviceAdded: watch_on_device_added,
    OnDeviceRemoved: watch_on_device_removed,
    OnDefaultDeviceChanged: watch_on_default_device_changed,
    OnPropertyValueChanged: watch_on_property_value_changed,
};

unsafe extern "system" fn watch_query_interface(
    this: *mut c_void,
    iid: *const GUID,
    interface: *mut *mut c_void,
) -> HRESULT {
    if iid.is_null() || interface.is_null() {
        return E_POINTER;
    }
    // SAFETY: `iid` and `interface` are non-null COM pointers; `this` points
    // to a live `DefaultWatchClient`.
    unsafe {
        let iid = *iid;
        if iid == <IUnknown as Interface>::IID || iid == <IMMNotificationClient as Interface>::IID {
            let client = &*(this as *const DefaultWatchClient);
            client.refs.fetch_add(1, Ordering::Relaxed);
            *interface = this;
            S_OK
        } else {
            *interface = std::ptr::null_mut();
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn watch_add_ref(this: *mut c_void) -> u32 {
    // SAFETY: `this` points to a live `DefaultWatchClient`.
    let client = unsafe { &*(this as *const DefaultWatchClient) };
    client.refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn watch_release(this: *mut c_void) -> u32 {
    let ptr = this as *mut DefaultWatchClient;
    // SAFETY: `ptr` points to a `Box::into_raw` `DefaultWatchClient` with a
    // positive refcount.
    let prev = unsafe { (*ptr).refs.fetch_sub(1, Ordering::Release) };
    if prev == 1 {
        fence(Ordering::Acquire);
        // SAFETY: last reference dropped; reclaim the boxed allocation once.
        unsafe { drop(Box::from_raw(ptr)) };
    }
    prev - 1
}

unsafe extern "system" fn watch_on_device_state_changed(
    _this: *mut c_void,
    _device_id: PCWSTR,
    _new_state: DEVICE_STATE,
) -> HRESULT {
    S_OK
}

unsafe extern "system" fn watch_on_device_added(_this: *mut c_void, _device_id: PCWSTR) -> HRESULT {
    S_OK
}

unsafe extern "system" fn watch_on_device_removed(
    _this: *mut c_void,
    _device_id: PCWSTR,
) -> HRESULT {
    S_OK
}

unsafe extern "system" fn watch_on_default_device_changed(
    this: *mut c_void,
    flow: EDataFlow,
    role: ERole,
    device_id: PCWSTR,
) -> HRESULT {
    // SAFETY: `this` points to a live `DefaultWatchClient` while registered.
    let client = unsafe { &*(this as *const DefaultWatchClient) };
    let new_id = if device_id.is_null() {
        None
    } else {
        // SAFETY: MMDevice provides a valid NUL-terminated UTF-16 string.
        unsafe { device_id.to_string() }.ok()
    };
    if should_switch_default(flow, role, &client.endpoint_id, new_id.as_deref()) {
        client.changed.store(true, Ordering::Release);
        // Wake a paused render thread under the ring lock so no wakeup is lost.
        client.shared.change(|_| {});
    }
    S_OK
}

unsafe extern "system" fn watch_on_property_value_changed(
    _this: *mut c_void,
    _device_id: PCWSTR,
    _key: PROPERTYKEY,
) -> HRESULT {
    S_OK
}

fn new_watch_client(
    endpoint_id: String,
    changed: Arc<AtomicBool>,
    shared: Arc<Shared>,
) -> IMMNotificationClient {
    let boxed = Box::new(DefaultWatchClient {
        _vtbl: &DEFAULT_WATCH_VTBL,
        refs: AtomicU32::new(1),
        endpoint_id,
        changed,
        shared,
    });
    let raw = Box::into_raw(boxed).cast::<c_void>();
    // SAFETY: `raw` is a valid COM object with refcount 1 whose vtable starts
    // with `IUnknown_Vtbl` and matches `IMMNotificationClient_Vtbl`.
    unsafe { IMMNotificationClient::from_raw(raw) }
}

/// Active `IMMNotificationClient` registration for the system default output.
struct DefaultWatch {
    enumerator: IMMDeviceEnumerator,
    client: IMMNotificationClient,
    changed: Arc<AtomicBool>,
}

impl DefaultWatch {
    unsafe fn register(
        enumerator: IMMDeviceEnumerator,
        endpoint_id: String,
        shared: Arc<Shared>,
    ) -> Option<Self> {
        let changed = Arc::new(AtomicBool::new(false));
        let client = new_watch_client(endpoint_id, Arc::clone(&changed), shared);
        // SAFETY: COM call on this thread's enumerator with a valid client.
        unsafe { enumerator.RegisterEndpointNotificationCallback(&client) }.ok()?;
        Some(Self {
            enumerator,
            client,
            changed,
        })
    }

    fn changed(&self) -> bool {
        self.changed.load(Ordering::Acquire)
    }
}

impl Drop for DefaultWatch {
    fn drop(&mut self) {
        // SAFETY: pairs RegisterEndpointNotificationCallback in `register`.
        unsafe {
            let _ = self
                .enumerator
                .UnregisterEndpointNotificationCallback(&self.client);
        }
    }
}

/// Owned Win32 event handle closed on drop.
///
/// Placed after `client` and `render` in [`Stream`] so the WASAPI COM
/// interfaces are always released before the event handle is closed.
struct EventHandle(HANDLE);

impl EventHandle {
    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for EventHandle {
    fn drop(&mut self) {
        // SAFETY: the event handle was created by CreateEventW for this owner alone.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// An exclusive stream, open and not yet playing.
struct Stream {
    name: String,
    format: DeviceFormat,
    period: Duration,
    /// Unregistered before the COM audio interfaces and thread COM exit.
    watch: Option<DefaultWatch>,
    /// The endpoint's volume control, when it is in hardware.
    volume: Option<EndpointVolume>,
    render: IAudioRenderClient,
    client: IAudioClient,
    /// Closed only after `render` and `client` have been released.
    event: EventHandle,
    frames: u32,
}

/// An endpoint's own volume control, used only when it is in hardware:
/// exclusive mode skips Windows' software volume, so moving a software
/// control would do nothing. The level it had is put back when the device
/// is let go, so other apps find it as they left it.
struct EndpointVolume {
    control: IAudioEndpointVolume,
    min_db: f32,
    max_db: f32,
    original_db: f32,
    original_mute: bool,
}

impl EndpointVolume {
    /// The device's control, when it is in hardware.
    unsafe fn open(device: &IMMDevice) -> Option<Self> {
        // SAFETY: COM calls on this thread's objects, with pointers to locals.
        unsafe {
            let control: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
            let support = control.QueryHardwareSupport().ok()?;
            if support & ENDPOINT_HARDWARE_SUPPORT_VOLUME == 0 {
                return None;
            }
            let (mut min_db, mut max_db, mut step) = (0f32, 0f32, 0f32);
            control
                .GetVolumeRange(&mut min_db, &mut max_db, &mut step)
                .ok()?;
            let original_db = control.GetMasterVolumeLevel().ok()?;
            let original_mute = control.GetMute().ok()?.as_bool();
            Some(Self {
                control,
                min_db,
                max_db,
                original_db,
                original_mute,
            })
        }
    }

    /// Sets the control to `gain` below the level Windows had it at, as
    /// the shared output's volume multiplies Windows' own; zero mutes.
    fn set(&self, gain: f64) {
        // SAFETY: plain COM calls on this thread's control; no event context.
        unsafe {
            let Some(db) = super::relative_db(self.original_db, gain, self.min_db, self.max_db)
            else {
                let _ = self.control.SetMute(true, std::ptr::null());
                return;
            };
            let _ = self.control.SetMasterVolumeLevel(db, std::ptr::null());
            let _ = self.control.SetMute(false, std::ptr::null());
        }
    }
}

impl Drop for EndpointVolume {
    fn drop(&mut self) {
        // SAFETY: plain COM calls on this thread's control.
        unsafe {
            let _ = self
                .control
                .SetMasterVolumeLevel(self.original_db, std::ptr::null());
            let _ = self.control.SetMute(self.original_mute, std::ptr::null());
        }
    }
}

/// A format as Windows describes it.
fn wave_format(format: &DeviceFormat, extensible: bool) -> WAVEFORMATEXTENSIBLE {
    let block = format.block_align() as u16;
    let tag = if extensible {
        WAVE_FORMAT_EXTENSIBLE as u16
    } else {
        WAVE_FORMAT_PCM as u16
    };
    let extra = if extensible {
        (size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>()) as u16
    } else {
        0
    };
    WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: tag,
            nChannels: format.channels,
            nSamplesPerSec: format.sample_rate,
            nAvgBytesPerSec: format.sample_rate * u32::from(block),
            nBlockAlign: block,
            wBitsPerSample: format.container_bits,
            cbSize: extra,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 {
            wValidBitsPerSample: format.valid_bits,
        },
        dwChannelMask: if format.channels == 2 {
            SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT
        } else {
            0
        },
        SubFormat: if format.float {
            KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
        } else {
            KSDATAFORMAT_SUBTYPE_PCM
        },
    }
}

fn refusal(error: &windows::core::Error, name: &str, want: Want) -> Refusal {
    let code: HRESULT = error.code();
    if code == AUDCLNT_E_DEVICE_IN_USE {
        Refusal::InUse(format!("{name} is in use by another app"))
    } else if code == AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED {
        Refusal::NotAllowed(format!(
            "Windows does not allow apps exclusive control of {name} (Sound settings, device properties, Advanced)"
        ))
    } else if code == AUDCLNT_E_UNSUPPORTED_FORMAT {
        unsupported(name, want)
    } else if code == AUDCLNT_E_DEVICE_INVALIDATED {
        Refusal::NoDevice(format!("{name} is no longer available"))
    } else {
        Refusal::Failed(format!("{name} would not open exclusively: {error}"))
    }
}

fn unsupported(name: &str, want: Want) -> Refusal {
    Refusal::Unsupported(format!(
        "{name} does not play {} audio in exclusive mode",
        want.describe()
    ))
}

/// The endpoint's name as Windows shows it, which is also the name cpal
/// gives it, so the output device setting means the same device here.
unsafe fn friendly_name(device: &IMMDevice) -> Option<String> {
    // SAFETY: the property store and the strings it hands out are freed
    // here, once each.
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ).ok()?;
        let key = PROPERTYKEY {
            fmtid: DEVPKEY_Device_FriendlyName.fmtid,
            pid: DEVPKEY_Device_FriendlyName.pid,
        };
        let mut value = store.GetValue(&key).ok()?;
        let text = PropVariantToStringAlloc(&value).ok();
        let _ = PropVariantClear(&mut value);
        let text = text?;
        let name = text.to_string().ok();
        CoTaskMemFree(Some(text.0 as *const _));
        name
    }
}

/// The endpoint's Windows MMDevice identifier, freed after copying.
unsafe fn endpoint_id(device: &IMMDevice) -> Option<String> {
    // SAFETY: `GetId` allocates a CoTaskMem string freed once below.
    unsafe {
        let raw = device.GetId().ok()?;
        let id = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const _));
        id
    }
}

/// The endpoint named `name`, else the default one, with its name.
unsafe fn endpoint(
    enumerator: &IMMDeviceEnumerator,
    name: Option<&str>,
) -> Result<(IMMDevice, String), Refusal> {
    // SAFETY: plain COM calls on objects owned by this thread.
    unsafe {
        if let Some(wanted) = name {
            if let Ok(devices) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) {
                for index in 0..devices.GetCount().unwrap_or(0) {
                    if let Ok(device) = devices.Item(index)
                        && let Some(found) = friendly_name(&device)
                        && found == wanted
                    {
                        return Ok((device, found));
                    }
                }
            }
            log::warn!("audio device {wanted:?} is not available; using the default output");
        }
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(|_| Refusal::NoDevice(crate::sink::NO_DEVICE.into()))?;
        let name = friendly_name(&device).unwrap_or_else(|| "The audio device".into());
        Ok((device, name))
    }
}

impl Stream {
    /// Opens the endpoint exclusively at the first format of `want`'s
    /// candidates it takes.
    unsafe fn open(name: Option<&str>, want: Want, shared: &Arc<Shared>) -> Result<Self, Refusal> {
        // SAFETY: COM calls on this thread's objects; every format pointer
        // points at a local that outlives the call.
        unsafe {
            let follow_default = name.is_none();
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|error| Refusal::Failed(format!("audio devices: {error}")))?;
            let (device, name) = endpoint(&enumerator, name)?;
            let activate = || -> Result<IAudioClient, Refusal> {
                device
                    .Activate::<IAudioClient>(CLSCTX_ALL, None)
                    .map_err(|error| refusal(&error, &name, want))
            };
            let mut client = activate()?;
            let mut chosen = None;
            'probe: for format in candidates(want) {
                // Some drivers only know plain PCM for 16 and packed 24 bits.
                let plain = !format.float && format.container_bits == format.valid_bits;
                for extensible in [true, false] {
                    if !extensible && !plain {
                        continue;
                    }
                    let wave = wave_format(&format, extensible);
                    let supported = client.IsFormatSupported(
                        AUDCLNT_SHAREMODE_EXCLUSIVE,
                        (&raw const wave).cast::<WAVEFORMATEX>(),
                        None,
                    );
                    if supported.0 == 0 {
                        chosen = Some((format, wave));
                        break 'probe;
                    }
                    if supported == AUDCLNT_E_DEVICE_IN_USE {
                        return Err(Refusal::InUse(format!("{name} is in use by another app")));
                    }
                    if supported == AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED {
                        return Err(refusal(&supported.into(), &name, want));
                    }
                }
            }
            let Some((format, wave)) = chosen else {
                return Err(unsupported(&name, want));
            };
            let pointer = (&raw const wave).cast::<WAVEFORMATEX>();
            let mut period = 0i64;
            client
                .GetDevicePeriod(Some(&mut period), None)
                .map_err(|error| refusal(&error, &name, want))?;
            let initialize = |client: &IAudioClient, period: i64| {
                client.Initialize(
                    AUDCLNT_SHAREMODE_EXCLUSIVE,
                    AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                    period,
                    period,
                    pointer,
                    None,
                )
            };
            if let Err(error) = initialize(&client, period) {
                if error.code() != AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED {
                    return Err(refusal(&error, &name, want));
                }
                // The period has to be a whole number of the device's
                // blocks: ask again for the aligned size it offers.
                let frames = client
                    .GetBufferSize()
                    .map_err(|error| refusal(&error, &name, want))?;
                period =
                    (10_000_000.0 * f64::from(frames) / f64::from(format.sample_rate) + 0.5) as i64;
                client = activate()?;
                initialize(&client, period).map_err(|error| refusal(&error, &name, want))?;
            }
            let event = EventHandle(
                CreateEventW(None, false, false, None)
                    .map_err(|error| Refusal::Failed(format!("{error}")))?,
            );
            let made = (|| -> windows::core::Result<(u32, IAudioRenderClient)> {
                client.SetEventHandle(event.raw())?;
                Ok((client.GetBufferSize()?, client.GetService()?))
            })();
            let (frames, render) = match made {
                Ok(made) => made,
                Err(error) => {
                    // Release the COM audio client before closing the event handle.
                    drop(client);
                    drop(event);
                    return Err(refusal(&error, &name, want));
                }
            };
            let watch = if follow_default && let Some(id) = endpoint_id(&device) {
                DefaultWatch::register(enumerator, id, Arc::clone(shared))
            } else {
                None
            };
            Ok(Self {
                name,
                format,
                period: Duration::from_nanos(period.max(0) as u64 * 100),
                watch,
                volume: EndpointVolume::open(&device),
                render,
                client,
                event,
                frames,
            })
        }
    }

    fn default_changed(&self) -> bool {
        self.watch.as_ref().is_some_and(DefaultWatch::changed)
    }

    /// Hands the device a period of queued sound, silence where the queue
    /// runs out.
    unsafe fn fill(&self, shared: &Shared) -> windows::core::Result<()> {
        let block = self.format.block_align();
        let length = self.frames as usize * block;
        // SAFETY: GetBuffer gives `frames` frames of writable memory until
        // ReleaseBuffer.
        unsafe {
            let buffer = self.render.GetBuffer(self.frames)?;
            let out = std::slice::from_raw_parts_mut(buffer, length);
            shared.take_into(out, block);
            self.render.ReleaseBuffer(self.frames, 0)
        }
    }

    /// Plays until the device is let go, default output switches, or fails.
    fn run(self, shared: &Shared) {
        enum Action {
            Close,
            DefaultChanged,
            Volume(f64),
            Pause,
            Play,
        }
        enum StopReason {
            Closed,
            DefaultChanged,
            Error(windows::core::Error),
        }

        let mut task = 0u32;
        // SAFETY: joins this thread to MMCSS's Pro Audio class, undone
        // below on the same thread.
        let mmcss = match unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task) } {
            Ok(handle) => Some(handle),
            Err(error) => {
                log::debug!("exclusive output could not join MMCSS Pro Audio: {error}");
                // SAFETY: the current thread's pseudo-handle needs no closing,
                // and raising priority requires no other resources.
                let _ =
                    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) };
                None
            }
        };
        crate::sink::unthrottle();
        let mut started = false;
        let stop_reason = loop {
            let action = {
                let mut ring = shared.lock();
                loop {
                    if ring.closing {
                        break Action::Close;
                    }
                    if self.default_changed() {
                        break Action::DefaultChanged;
                    }
                    if let Some(gain) = ring.volume.take() {
                        break Action::Volume(gain);
                    }
                    if started && !ring.playing {
                        break Action::Pause;
                    }
                    // A stream that has not started waits for a queue to
                    // start on, so it does not begin on one packet and
                    // play silence between the next ones.
                    if ring.playing && (started || ring.ready_to_start()) {
                        break Action::Play;
                    }
                    ring = shared
                        .changed
                        .wait(ring)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            };
            match action {
                Action::Close => break StopReason::Closed,
                Action::DefaultChanged => break StopReason::DefaultChanged,
                Action::Volume(gain) => {
                    // Set outside the queue's lock: a USB device's control can
                    // take a few milliseconds to answer.
                    if let Some(control) = &self.volume {
                        control.set(gain);
                    }
                    continue;
                }
                Action::Pause => {
                    // Stop and reset the hardware buffer so resuming starts
                    // from an empty buffer instead of failing with
                    // AUDCLNT_E_BUFFER_TOO_LARGE.
                    // SAFETY: stops and resets this thread's own client and event.
                    unsafe {
                        let _ = self.client.Stop();
                        let _ = self.client.Reset();
                        let _ = ResetEvent(self.event.raw());
                    }
                    started = false;
                    continue;
                }
                Action::Play => {}
            }
            if !started {
                // SAFETY: this thread's own client and buffer.
                let begun = unsafe { self.fill(shared).and_then(|()| self.client.Start()) };
                if let Err(error) = begun {
                    break StopReason::Error(error);
                }
                started = true;
            }
            // SAFETY: waits on this stream's own event.
            if unsafe { WaitForSingleObject(self.event.raw(), EVENT_TIMEOUT_MS) } != WAIT_OBJECT_0 {
                break StopReason::Error(windows::core::Error::new(
                    AUDCLNT_E_DEVICE_INVALIDATED,
                    "the audio device stopped asking for sound",
                ));
            }
            if self.default_changed() {
                break StopReason::DefaultChanged;
            }
            {
                let ring = shared.lock();
                if ring.closing || !ring.playing {
                    continue;
                }
            }
            // SAFETY: this thread's own client and buffer.
            if let Err(error) = unsafe { self.fill(shared) } {
                break StopReason::Error(error);
            }
        };
        if started {
            // SAFETY: stops this thread's own client.
            let _ = unsafe { self.client.Stop() };
        }
        match stop_reason {
            StopReason::Closed => {}
            StopReason::DefaultChanged => {
                let message = format!("default audio device changed from {}", self.name);
                log::info!("exclusive output: {message}; reopening");
                shared.fail(message);
            }
            StopReason::Error(error) => {
                let message = if error.code() == AUDCLNT_E_DEVICE_INVALIDATED {
                    format!("{} was disconnected", self.name)
                } else {
                    format!("{}: {error}", self.name)
                };
                log::warn!("exclusive output failed: {message}");
                shared.fail(message);
            }
        }
        if let Some(mmcss) = mmcss {
            // SAFETY: reverts the registration made above on this thread.
            let _ = unsafe { AvRevertMmThreadCharacteristics(mmcss) };
        }
    }
}

/// What `name`, or the default output, takes exclusively, asked with
/// `IsFormatSupported`, which does not open the device.
pub(super) fn capabilities(name: Option<&str>) -> Result<Capabilities, Refusal> {
    let name = name
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string);
    thread::Builder::new()
        .name("wasapi-probe".into())
        .spawn(move || {
            // SAFETY: COM is initialised on this thread, which owns every
            // COM object the probe makes, and uninitialised after them.
            let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            // SAFETY: the probe's COM objects are made and used here.
            let result = unsafe { probe(name.as_deref()) };
            if com.is_ok() {
                // SAFETY: pairs the successful CoInitializeEx above.
                unsafe { CoUninitialize() };
            }
            result
        })
        .map_err(|error| Refusal::Failed(error.to_string()))?
        .join()
        .unwrap_or_else(|_| Err(Refusal::Failed("the device probe failed".into())))
}

unsafe fn probe(name: Option<&str>) -> Result<Capabilities, Refusal> {
    // SAFETY: COM calls on this thread's objects; every format pointer
    // points at a local that outlives the call.
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|error| Refusal::Failed(format!("audio devices: {error}")))?;
        let (device, name) = endpoint(&enumerator, name)?;
        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|error| Refusal::Failed(format!("{name}: {error}")))?;
        let mut found = Capabilities::default();
        for rate in PROBED_RATES {
            let mut takes = false;
            for (container_bits, valid_bits, float) in [
                (16, 16, false),
                (24, 24, false),
                (32, 24, false),
                (32, 32, false),
                (32, 32, true),
            ] {
                let format = DeviceFormat {
                    sample_rate: rate,
                    channels: 2,
                    container_bits,
                    valid_bits,
                    float,
                };
                let plain = !float && container_bits == valid_bits;
                for extensible in [true, false] {
                    if !extensible && !plain {
                        continue;
                    }
                    let wave = wave_format(&format, extensible);
                    let supported = client.IsFormatSupported(
                        AUDCLNT_SHAREMODE_EXCLUSIVE,
                        (&raw const wave).cast::<WAVEFORMATEX>(),
                        None,
                    );
                    if supported == AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED {
                        return Err(refusal(
                            &supported.into(),
                            &name,
                            Want {
                                sample_rate: rate,
                                bits: None,
                                channels: 2,
                            },
                        ));
                    }
                    if supported.0 == 0 {
                        takes = true;
                        if float {
                            found.float = true;
                        } else if !found.bits.contains(&valid_bits) {
                            found.bits.push(valid_bits);
                        }
                        break;
                    }
                }
            }
            if takes {
                found.rates.push(rate);
            }
        }
        found.bits.sort_unstable();
        if found.rates.is_empty() {
            return Err(Refusal::Unsupported(format!(
                "{name} takes none of the usual formats exclusively"
            )));
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What Windows is told about each format the device may be opened at
    /// matches the bytes `encode` writes: container size, valid bits (24
    /// in 32 read from the top), block size, rate, stereo mask, and PCM or
    /// float.
    #[test]
    fn wave_formats_describe_the_bytes_written() {
        for bits in [Some(16), Some(24), None] {
            for rate in [44_100, 96_000, 192_000] {
                let want = Want {
                    sample_rate: rate,
                    bits,
                    channels: 2,
                };
                for format in candidates(want) {
                    for extensible in [true, false] {
                        let wave = wave_format(&format, extensible);
                        let header = wave.Format;
                        let block = header.nBlockAlign;
                        assert_eq!(block, format.container_bits / 8 * 2, "{format:?}");
                        assert_eq!({ header.nChannels }, 2);
                        assert_eq!({ header.nSamplesPerSec }, rate);
                        assert_eq!({ header.nAvgBytesPerSec }, rate * u32::from(block));
                        assert_eq!({ header.wBitsPerSample }, format.container_bits);
                        let mut bytes = Vec::new();
                        super::super::encode(&[0.5, -0.5], &format, &mut bytes);
                        assert_eq!(bytes.len(), usize::from(block), "{format:?}");
                        if extensible {
                            assert_eq!(u32::from(header.wFormatTag), WAVE_FORMAT_EXTENSIBLE);
                            assert_eq!({ header.cbSize }, 22);
                            // SAFETY: the union's only member.
                            let valid = unsafe { wave.Samples.wValidBitsPerSample };
                            assert_eq!(valid, format.valid_bits);
                            assert_eq!({ wave.dwChannelMask }, 0x3);
                            let sub = wave.SubFormat;
                            if format.float {
                                assert_eq!(sub, KSDATAFORMAT_SUBTYPE_IEEE_FLOAT);
                            } else {
                                assert_eq!(sub, KSDATAFORMAT_SUBTYPE_PCM);
                            }
                        } else {
                            assert_eq!(u32::from(header.wFormatTag), WAVE_FORMAT_PCM);
                            assert_eq!({ header.cbSize }, 0);
                        }
                    }
                }
            }
        }
    }

    /// Opens the default output exclusively and plays a moment of silence.
    /// Needs a real device that is free, so it only runs when asked:
    /// `cargo test -- --ignored exclusive_silence`.
    #[test]
    #[ignore = "opens the real default audio device"]
    fn exclusive_silence_plays_on_the_default_output() {
        for (rate, bits) in [(44_100, Some(16)), (48_000, Some(24)), (96_000, Some(24))] {
            let want = Want {
                sample_rate: rate,
                bits,
                channels: 2,
            };
            match open(None, want, Duration::from_millis(200)) {
                Ok(mut device) => {
                    let format = device.format();
                    println!("{}: {format:?}", device.name());
                    device.play();
                    let silence = vec![0u8; rate as usize / 5 * format.block_align()];
                    device.write(&silence).unwrap();
                    device.drain(Duration::from_secs(2));
                }
                Err(refusal) => println!("{rate} Hz {bits:?}: {refusal:?}"),
            }
        }
    }

    #[test]
    fn default_watch_client_flags_only_console_render_switches() {
        let changed = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Shared::default());
        let client = new_watch_client("endpoint-a".into(), Arc::clone(&changed), shared);
        let same: Vec<u16> = "ENDPOINT-A".encode_utf16().chain([0]).collect();
        let other: Vec<u16> = "endpoint-b".encode_utf16().chain([0]).collect();

        // SAFETY: valid NUL-terminated UTF-16 buffers passed to our COM client.
        unsafe {
            // Capture flow and communications role are ignored.
            client
                .OnDefaultDeviceChanged(EDataFlow(1), eConsole, PCWSTR(other.as_ptr()))
                .unwrap();
            client
                .OnDefaultDeviceChanged(eRender, ERole(2), PCWSTR(other.as_ptr()))
                .unwrap();
            // Same endpoint (case-insensitively) is ignored.
            client
                .OnDefaultDeviceChanged(eRender, eConsole, PCWSTR(same.as_ptr()))
                .unwrap();
            assert!(!changed.load(Ordering::Acquire));

            // A different console render endpoint triggers a switch.
            client
                .OnDefaultDeviceChanged(eRender, eConsole, PCWSTR(other.as_ptr()))
                .unwrap();
            assert!(changed.load(Ordering::Acquire));
        }
    }

    #[test]
    fn event_handle_closes_cleanly_after_preceding_fields_drop() {
        let order = Arc::new(std::sync::Mutex::new(Vec::<&'static str>::new()));

        struct First(Arc<std::sync::Mutex<Vec<&'static str>>>);
        impl Drop for First {
            fn drop(&mut self) {
                self.0.lock().unwrap().push("com");
            }
        }

        struct Second {
            order: Arc<std::sync::Mutex<Vec<&'static str>>>,
            handle: Option<EventHandle>,
        }
        impl Drop for Second {
            fn drop(&mut self) {
                self.handle.take();
                self.order.lock().unwrap().push("event");
            }
        }

        struct Ordered {
            _first: First,
            _second: Second,
        }

        // SAFETY: CreateEventW returns an owned Win32 event handle wrapped in EventHandle.
        let raw = unsafe { CreateEventW(None, false, false, None) }.unwrap();
        let ordered = Ordered {
            _first: First(Arc::clone(&order)),
            _second: Second {
                order: Arc::clone(&order),
                handle: Some(EventHandle(raw)),
            },
        };
        drop(ordered);
        assert_eq!(*order.lock().unwrap(), ["com", "event"]);
    }
}
