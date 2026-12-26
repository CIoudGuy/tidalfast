//! Studio microphone capture (`cpal`) and 16-bit PCM WAV encoding for TIDAL
//! 2.49.0's Upload Record overlay (capped at 30 minutes = 1800 seconds).

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, I24, Sample, SampleFormat, SizedSample, U24};

/// TIDAL 2.49.0 caps browser/desktop recordings at 30 minutes (1800 seconds).
pub const MAX_RECORDING_SECS: u32 = 1800;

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

struct CaptureState {
    samples: Mutex<Vec<i16>>,
    max_samples: usize,
    peak_bits: AtomicU32,
    sample_rate: u32,
    channels: u16,
}

impl CaptureState {
    fn push_slice<T>(&self, data: &[T])
    where
        T: Sample,
        f32: FromSample<T>,
    {
        let mut peak = 0.0_f32;
        let mut guard = match self.samples.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let remaining = self.max_samples.saturating_sub(guard.len());
        if remaining == 0 {
            self.peak_bits.store(0.0_f32.to_bits(), Ordering::Relaxed);
            return;
        }
        let take = data.len().min(remaining);
        guard.reserve(take);
        for &sample in &data[..take] {
            let f = f32::from_sample(sample).clamp(-1.0, 1.0);
            peak = peak.max(f.abs());
            guard.push(float_to_pcm16(f));
        }
        self.peak_bits.store(peak.to_bits(), Ordering::Relaxed);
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

pub struct WavRecorder {
    stream: cpal::Stream,
    state: Arc<CaptureState>,
    started_at: Instant,
}

fn build_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    state: Arc<CaptureState>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    device
        .build_input_stream(
            config,
            move |data: &[T], _| state.push_slice(data),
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
        let max_samples = (sample_rate as usize)
            .saturating_mul(usize::from(channels))
            .saturating_mul(MAX_RECORDING_SECS as usize);
        let state = Arc::new(CaptureState {
            samples: Mutex::new(Vec::new()),
            max_samples,
            peak_bits: AtomicU32::new(0.0_f32.to_bits()),
            sample_rate,
            channels,
        });
        let config = supported.config();
        let stream = match format {
            SampleFormat::F32 => build_stream::<f32>(&device, config, Arc::clone(&state))?,
            SampleFormat::I16 => build_stream::<i16>(&device, config, Arc::clone(&state))?,
            SampleFormat::U16 => build_stream::<u16>(&device, config, Arc::clone(&state))?,
            SampleFormat::I32 => build_stream::<i32>(&device, config, Arc::clone(&state))?,
            SampleFormat::U32 => build_stream::<u32>(&device, config, Arc::clone(&state))?,
            SampleFormat::I24 => build_stream::<I24>(&device, config, Arc::clone(&state))?,
            SampleFormat::U24 => build_stream::<U24>(&device, config, Arc::clone(&state))?,
            SampleFormat::I8 => build_stream::<i8>(&device, config, Arc::clone(&state))?,
            SampleFormat::U8 => build_stream::<u8>(&device, config, Arc::clone(&state))?,
            SampleFormat::F64 => build_stream::<f64>(&device, config, Arc::clone(&state))?,
            other => {
                return Err(format!("Unsupported microphone sample format: {other}"));
            }
        };
        stream
            .play()
            .map_err(|e| format!("Could not start microphone capture: {e}"))?;
        Ok(Self {
            stream,
            state,
            started_at: Instant::now(),
        })
    }

    pub fn peak_level(&self) -> f32 {
        f32::from_bits(self.state.peak_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0)
    }

    pub fn elapsed_secs(&self) -> f32 {
        let recorded_samples = self.state.samples.lock().map(|g| g.len()).unwrap_or(0);
        if recorded_samples > 0 {
            let denom = (self.state.sample_rate as f32) * f32::from(self.state.channels);
            (recorded_samples as f32 / denom).min(MAX_RECORDING_SECS as f32)
        } else {
            self.started_at
                .elapsed()
                .as_secs_f32()
                .min(MAX_RECORDING_SECS as f32)
        }
    }

    pub fn stop_to_temp_wav(self) -> Result<PathBuf, String> {
        let Self { stream, state, .. } = self;
        drop(stream);
        let samples = {
            let mut guard = match state.samples.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            std::mem::take(&mut *guard)
        };
        if samples.is_empty() {
            return Err("No audio was captured from the microphone.".into());
        }
        let wav = encode_wav_pcm16(state.sample_rate, state.channels, &samples)?;
        let path = std::env::temp_dir().join(format!(
            "tidalfast-recording-{}.wav",
            crate::play_report::uuid_v4()
        ));
        std::fs::write(&path, wav)
            .map_err(|e| format!("Could not save recording to {}: {e}", path.display()))?;
        Ok(path)
    }
}

/// Encodes interleaved signed 16-bit PCM samples into a standard RIFF/WAVE file.
pub fn encode_wav_pcm16(
    sample_rate: u32,
    channels: u16,
    samples: &[i16],
) -> Result<Vec<u8>, String> {
    if sample_rate == 0 || channels == 0 {
        return Err("Invalid WAV sample rate or channel count.".into());
    }
    let data_bytes = samples
        .len()
        .checked_mul(2)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| "Recording exceeds WAV size limit.".to_string())?;
    let riff_size = 36u32
        .checked_add(data_bytes)
        .ok_or_else(|| "Recording exceeds WAV size limit.".to_string())?;
    let block_align = channels.saturating_mul(2);
    let byte_rate = sample_rate.saturating_mul(u32::from(block_align));

    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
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
    fn capture_state_enforces_duration_cap_and_tracks_peak() {
        let state = CaptureState {
            samples: Mutex::new(Vec::new()),
            max_samples: 4,
            peak_bits: AtomicU32::new(0.0_f32.to_bits()),
            sample_rate: 48_000,
            channels: 2,
        };
        state.push_slice(&[0.0_f32, -0.5_f32, 0.75_f32]);
        assert!((f32::from_bits(state.peak_bits.load(Ordering::Relaxed)) - 0.75).abs() < 1e-6);
        assert_eq!(state.samples.lock().unwrap().len(), 3);

        // Exceeding max_samples clips cleanly at the cap.
        state.push_slice(&[1.5_f32, -1.5_f32, 0.25_f32]);
        let guard = state.samples.lock().unwrap();
        assert_eq!(guard.len(), 4);
        assert_eq!(guard[3], i16::MAX);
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
