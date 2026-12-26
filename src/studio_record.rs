//! Studio microphone capture (`cpal`) and streaming 16-bit PCM WAV writer for
//! TIDAL 2.49.0's Upload Record overlay (capped at 30 minutes = 1800 seconds).

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, I24, Sample, SampleFormat, SizedSample, U24};

/// TIDAL 2.49.0 caps browser/desktop recordings at 30 minutes (1800 seconds).
pub const MAX_RECORDING_SECS: u32 = 1800;

const CHUNK_SAMPLES: usize = 1024;
const CHANNEL_CAPACITY: usize = 128;
const RECORDING_PREFIX: &str = "tidalfast-recording-";
const STALE_RECORDING_AGE: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicDevice {
    pub name: String,
    pub is_default: bool,
}

fn device_name(device: &cpal::Device) -> String {
    device
        .description()
        .ok()
        .map(|d| d.name().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| device.to_string())
}

pub fn list_microphones() -> Vec<MicDevice> {
    let host = cpal::default_host();
    let default_dev = host.default_input_device();
    let default_id = default_dev.as_ref().and_then(|d| d.id().ok());
    let default_name = default_dev.as_ref().map(device_name);

    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for dev in devices {
        let name = device_name(&dev);
        if name.is_empty() {
            continue;
        }
        let is_default = match (&default_id, dev.id().ok()) {
            (Some(a), Some(b)) => a == &b,
            _ => default_name.as_deref() == Some(name.as_str()),
        };
        if !out.iter().any(|existing: &MicDevice| existing.name == name) {
            out.push(MicDevice { name, is_default });
        }
    }
    out.sort_by(|a, b| {
        b.is_default
            .cmp(&a.is_default)
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

/// Removes orphaned temporary recording files older than 24 hours.
pub fn prune_stale_recordings() {
    prune_stale_recordings_in(&std::env::temp_dir(), STALE_RECORDING_AGE);
}

fn prune_stale_recordings_in(dir: &Path, max_age: Duration) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.starts_with(RECORDING_PREFIX) || !name.ends_with(".wav") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let stale = meta
            .modified()
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age >= max_age);
        if stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

struct PcmChunk {
    samples: [i16; CHUNK_SAMPLES],
    len: usize,
}

struct CaptureShared {
    max_samples: usize,
    captured_samples: AtomicUsize,
    peak_bits: AtomicU32,
    abort: AtomicBool,
    failed: AtomicBool,
    sample_rate: u32,
    channels: u16,
}

struct CaptureSink {
    tx: SyncSender<PcmChunk>,
    shared: Arc<CaptureShared>,
}

impl CaptureSink {
    fn push_slice<T>(&self, data: &[T])
    where
        T: Sample,
        f32: FromSample<T>,
    {
        if self.shared.abort.load(Ordering::Relaxed) || self.shared.failed.load(Ordering::Relaxed) {
            return;
        }
        let already = self.shared.captured_samples.load(Ordering::Relaxed);
        let remaining = self.shared.max_samples.saturating_sub(already);
        if remaining == 0 {
            self.shared
                .peak_bits
                .store(0.0_f32.to_bits(), Ordering::Relaxed);
            return;
        }
        let take = data.len().min(remaining);
        let mut peak = 0.0_f32;
        let mut accepted = 0usize;
        for part in data[..take].chunks(CHUNK_SAMPLES) {
            let mut chunk = PcmChunk {
                samples: [0i16; CHUNK_SAMPLES],
                len: part.len(),
            };
            for (dst, &sample) in chunk.samples[..part.len()].iter_mut().zip(part) {
                let f = f32::from_sample(sample).clamp(-1.0, 1.0);
                peak = peak.max(f.abs());
                *dst = float_to_pcm16(f);
            }
            if self.tx.try_send(chunk).is_ok() {
                accepted += part.len();
            } else {
                break;
            }
        }
        if accepted > 0 {
            self.shared
                .captured_samples
                .fetch_add(accepted, Ordering::Relaxed);
        }
        self.shared
            .peak_bits
            .store(peak.to_bits(), Ordering::Relaxed);
    }
}

fn float_to_pcm16(sample: f32) -> i16 {
    let clamped = sample.clamp(-1.0, 1.0);
    if clamped >= 1.0 {
        i16::MAX
    } else if clamped <= -1.0 {
        i16::MIN
    } else {
        (clamped * 32767.0).round() as i16
    }
}

fn create_private_recording_file(dir: &Path) -> Result<(PathBuf, File), String> {
    for _ in 0..8 {
        let path = dir.join(format!(
            "{RECORDING_PREFIX}{}.wav",
            crate::play_report::uuid_v4()
        ));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(format!(
                    "Could not create recording file {}: {err}",
                    path.display()
                ));
            }
        }
    }
    Err("Could not allocate a unique temporary recording file.".into())
}

fn wav_header_pcm16(sample_rate: u32, channels: u16, data_bytes: u32) -> Result<[u8; 44], String> {
    if sample_rate == 0 || channels == 0 {
        return Err("Invalid WAV sample rate or channel count.".into());
    }
    let riff_size = 36u32
        .checked_add(data_bytes)
        .ok_or_else(|| "Recording exceeds WAV size limit.".to_string())?;
    let block_align = channels.saturating_mul(2);
    let byte_rate = sample_rate.saturating_mul(u32::from(block_align));
    let mut header = [0u8; 44];
    header[0..4].copy_from_slice(b"RIFF");
    header[4..8].copy_from_slice(&riff_size.to_le_bytes());
    header[8..12].copy_from_slice(b"WAVE");
    header[12..16].copy_from_slice(b"fmt ");
    header[16..20].copy_from_slice(&16u32.to_le_bytes());
    header[20..22].copy_from_slice(&1u16.to_le_bytes());
    header[22..24].copy_from_slice(&channels.to_le_bytes());
    header[24..28].copy_from_slice(&sample_rate.to_le_bytes());
    header[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    header[32..34].copy_from_slice(&block_align.to_le_bytes());
    header[34..36].copy_from_slice(&16u16.to_le_bytes());
    header[36..40].copy_from_slice(b"data");
    header[40..44].copy_from_slice(&data_bytes.to_le_bytes());
    Ok(header)
}

fn write_pcm_stream(
    file: File,
    rx: Receiver<PcmChunk>,
    shared: &CaptureShared,
) -> Result<u64, String> {
    let placeholder = wav_header_pcm16(shared.sample_rate, shared.channels, 0)?;
    let mut writer = BufWriter::with_capacity(64 * 1024, file);
    if let Err(err) = writer.write_all(&placeholder) {
        shared.failed.store(true, Ordering::Release);
        return Err(format!("Could not write WAV header: {err}"));
    }

    let mut samples_written: u64 = 0;
    let max_samples = shared.max_samples as u64;
    let mut buf = [0u8; CHUNK_SAMPLES * 2];
    while let Ok(chunk) = rx.recv() {
        if shared.abort.load(Ordering::Acquire) {
            return Ok(0);
        }
        let remaining = max_samples.saturating_sub(samples_written) as usize;
        let take = chunk.len.min(CHUNK_SAMPLES).min(remaining);
        if take == 0 {
            continue;
        }
        for (dst, &sample) in buf
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(&chunk.samples[..take])
        {
            *dst = sample.to_le_bytes();
        }
        if let Err(err) = writer.write_all(&buf[..take * 2]) {
            shared.failed.store(true, Ordering::Release);
            return Err(format!("Could not write recording audio: {err}"));
        }
        samples_written = samples_written.saturating_add(take as u64);
    }

    if shared.abort.load(Ordering::Acquire) {
        return Ok(0);
    }
    let mut file = writer
        .into_inner()
        .map_err(|err| format!("Could not flush recording audio: {}", err.error()))?;
    let data_bytes = samples_written
        .checked_mul(2)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| "Recording exceeds WAV size limit.".to_string())?;
    let header = wav_header_pcm16(shared.sample_rate, shared.channels, data_bytes)?;
    file.seek(SeekFrom::Start(0))
        .and_then(|_| file.write_all(&header))
        .and_then(|_| file.flush())
        .map_err(|err| format!("Could not finalize WAV header: {err}"))?;
    Ok(samples_written)
}

pub struct WavRecorder {
    stream: Option<cpal::Stream>,
    writer: Option<JoinHandle<Result<u64, String>>>,
    path: PathBuf,
    shared: Arc<CaptureShared>,
    started_at: Instant,
    keep_file: bool,
}

fn build_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    sink: CaptureSink,
) -> Result<cpal::Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    device
        .build_input_stream(
            config,
            move |data: &[T], _| sink.push_slice(data),
            |err| log::warn!("Studio mic stream error: {err}"),
            None,
        )
        .map_err(|e| format!("Could not open microphone stream: {e}"))
}

impl WavRecorder {
    pub fn start(device_name_opt: Option<&str>) -> Result<Self, String> {
        let host = cpal::default_host();
        let device = match device_name_opt.map(str::trim).filter(|s| !s.is_empty()) {
            Some(wanted) => host
                .input_devices()
                .map_err(|e| format!("Could not enumerate microphones: {e}"))?
                .find(|dev| device_name(dev) == wanted)
                .ok_or_else(|| format!("Microphone \"{wanted}\" is no longer available."))?,
            None => host
                .default_input_device()
                .ok_or_else(|| "No microphone found.".to_string())?,
        };
        let supported = device
            .default_input_config()
            .map_err(|e| format!("Could not read microphone format: {e}"))?;
        let sample_rate = supported.sample_rate().max(1);
        let channels = supported.channels().max(1);
        let format = supported.sample_format();
        let max_wav_samples = usize::try_from((u32::MAX - 36) / 2).unwrap_or(usize::MAX);
        let max_samples = (sample_rate as usize)
            .saturating_mul(usize::from(channels))
            .saturating_mul(MAX_RECORDING_SECS as usize)
            .min(max_wav_samples);

        let (path, file) = create_private_recording_file(&std::env::temp_dir())?;
        let shared = Arc::new(CaptureShared {
            max_samples,
            captured_samples: AtomicUsize::new(0),
            peak_bits: AtomicU32::new(0.0_f32.to_bits()),
            abort: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            sample_rate,
            channels,
        });
        let (tx, rx) = mpsc::sync_channel(CHANNEL_CAPACITY);
        let writer_shared = Arc::clone(&shared);
        let writer = thread::Builder::new()
            .name("studio-wav-writer".into())
            .spawn(move || write_pcm_stream(file, rx, &writer_shared))
            .map_err(|e| {
                let _ = std::fs::remove_file(&path);
                format!("Could not start recording writer: {e}")
            })?;

        let sink = CaptureSink {
            tx,
            shared: Arc::clone(&shared),
        };
        let config = supported.config();
        let stream_res = match format {
            SampleFormat::F32 => build_stream::<f32>(&device, config, sink),
            SampleFormat::I16 => build_stream::<i16>(&device, config, sink),
            SampleFormat::U16 => build_stream::<u16>(&device, config, sink),
            SampleFormat::I32 => build_stream::<i32>(&device, config, sink),
            SampleFormat::U32 => build_stream::<u32>(&device, config, sink),
            SampleFormat::I24 => build_stream::<I24>(&device, config, sink),
            SampleFormat::U24 => build_stream::<U24>(&device, config, sink),
            SampleFormat::I8 => build_stream::<i8>(&device, config, sink),
            SampleFormat::U8 => build_stream::<u8>(&device, config, sink),
            SampleFormat::F64 => build_stream::<f64>(&device, config, sink),
            other => Err(format!("Unsupported microphone sample format: {other}")),
        };
        let stream = match stream_res {
            Ok(stream) => stream,
            Err(err) => {
                shared.abort.store(true, Ordering::Release);
                let _ = writer.join();
                let _ = std::fs::remove_file(&path);
                return Err(err);
            }
        };
        if let Err(e) = stream.play() {
            shared.abort.store(true, Ordering::Release);
            drop(stream);
            let _ = writer.join();
            let _ = std::fs::remove_file(&path);
            return Err(format!("Could not start microphone capture: {e}"));
        }
        Ok(Self {
            stream: Some(stream),
            writer: Some(writer),
            path,
            shared,
            started_at: Instant::now(),
            keep_file: false,
        })
    }

    pub fn peak_level(&self) -> f32 {
        f32::from_bits(self.shared.peak_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0)
    }

    pub fn has_error(&self) -> bool {
        self.shared.failed.load(Ordering::Acquire)
    }

    pub fn elapsed_secs(&self) -> f32 {
        let recorded_samples = self.shared.captured_samples.load(Ordering::Relaxed);
        if recorded_samples > 0 {
            let denom = (self.shared.sample_rate as f32) * f32::from(self.shared.channels);
            (recorded_samples as f32 / denom).min(MAX_RECORDING_SECS as f32)
        } else {
            self.started_at
                .elapsed()
                .as_secs_f32()
                .min(MAX_RECORDING_SECS as f32)
        }
    }

    pub fn stop_to_temp_wav(mut self) -> Result<PathBuf, String> {
        drop(self.stream.take());
        let written = match self.writer.take() {
            Some(handle) => handle
                .join()
                .map_err(|_| "Recording writer stopped unexpectedly.".to_string())??,
            None => 0,
        };
        if written == 0 {
            let _ = std::fs::remove_file(&self.path);
            return Err("No audio was captured from the microphone.".into());
        }
        self.keep_file = true;
        Ok(std::mem::take(&mut self.path))
    }
}

impl Drop for WavRecorder {
    fn drop(&mut self) {
        if !self.keep_file {
            self.shared.abort.store(true, Ordering::Release);
        }
        drop(self.stream.take());
        if let Some(handle) = self.writer.take() {
            let _ = handle.join();
        }
        if !self.keep_file && !self.path.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Encodes interleaved signed 16-bit PCM samples into a standard RIFF/WAVE file.
pub fn encode_wav_pcm16(
    sample_rate: u32,
    channels: u16,
    samples: &[i16],
) -> Result<Vec<u8>, String> {
    let data_bytes = samples
        .len()
        .checked_mul(2)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| "Recording exceeds WAV size limit.".to_string())?;
    let header = wav_header_pcm16(sample_rate, channels, data_bytes)?;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(&header);
    for &sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_valid_16bit_pcm_riff_wave_header_and_samples() {
        let samples = [0i16, 16_384, -16_384, i16::MAX, i16::MIN, 42];
        let wav = encode_wav_pcm16(48_000, 2, &samples).unwrap();
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()), 36 + 12);
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(u32::from_le_bytes(wav[16..20].try_into().unwrap()), 16);
        assert_eq!(u16::from_le_bytes(wav[20..22].try_into().unwrap()), 1);
        assert_eq!(u16::from_le_bytes(wav[22..24].try_into().unwrap()), 2);
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 48_000);
        assert_eq!(u32::from_le_bytes(wav[28..32].try_into().unwrap()), 192_000);
        assert_eq!(u16::from_le_bytes(wav[32..34].try_into().unwrap()), 4);
        assert_eq!(u16::from_le_bytes(wav[34..36].try_into().unwrap()), 16);
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 12);
        assert_eq!(wav.len(), 44 + 12);
        let decoded: Vec<i16> = wav[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(decoded, samples);
    }

    #[test]
    fn streaming_capture_patches_wav_header_enforces_cap_and_tracks_peak() {
        let dir = std::env::temp_dir().join(format!(
            "tidalfast-stream-wav-test-{}",
            crate::play_report::uuid_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let (path, file) = create_private_recording_file(&dir).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let shared = Arc::new(CaptureShared {
            max_samples: 4,
            captured_samples: AtomicUsize::new(0),
            peak_bits: AtomicU32::new(0.0_f32.to_bits()),
            abort: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            sample_rate: 48_000,
            channels: 2,
        });
        let (tx, rx) = mpsc::sync_channel(8);
        let writer_shared = Arc::clone(&shared);
        let handle = thread::spawn(move || write_pcm_stream(file, rx, &writer_shared));

        let sink = CaptureSink {
            tx,
            shared: Arc::clone(&shared),
        };
        sink.push_slice(&[0.0_f32, -0.5_f32, 0.75_f32]);
        assert!((f32::from_bits(shared.peak_bits.load(Ordering::Relaxed)) - 0.75).abs() < 1e-6);
        assert_eq!(shared.captured_samples.load(Ordering::Relaxed), 3);

        // Exceeding max_samples clips cleanly at the cap.
        sink.push_slice(&[1.5_f32, -1.5_f32, 0.25_f32]);
        assert_eq!(shared.captured_samples.load(Ordering::Relaxed), 4);
        drop(sink);

        let written = handle.join().unwrap().unwrap();
        assert_eq!(written, 4);

        let raw = std::fs::read(path).unwrap();
        let expected = encode_wav_pcm16(
            48_000,
            2,
            &[
                float_to_pcm16(0.0),
                float_to_pcm16(-0.5),
                float_to_pcm16(0.75),
                i16::MAX,
            ],
        )
        .unwrap();
        assert_eq!(raw, expected);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn prune_stale_recordings_only_deletes_matching_stale_files() {
        let dir = std::env::temp_dir().join(format!(
            "tidalfast-prune-rec-test-{}",
            crate::play_report::uuid_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let rec = dir.join("tidalfast-recording-test.wav");
        let keep = dir.join("other.wav");
        std::fs::write(&rec, b"wav").unwrap();
        std::fs::write(&keep, b"wav").unwrap();

        prune_stale_recordings_in(&dir, Duration::from_secs(3600));
        assert!(rec.exists());
        assert!(keep.exists());

        prune_stale_recordings_in(&dir, Duration::ZERO);
        assert!(!rec.exists());
        assert!(keep.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn float_to_pcm16_clamps_endpoints_cleanly() {
        assert_eq!(float_to_pcm16(0.0), 0);
        assert_eq!(float_to_pcm16(1.0), i16::MAX);
        assert_eq!(float_to_pcm16(2.0), i16::MAX);
        assert_eq!(float_to_pcm16(-1.0), i16::MIN);
        assert_eq!(float_to_pcm16(-2.0), i16::MIN);
    }
}
