//! Native audio decoding for the WebCodecs `AudioDecoder` API in Luna plugins
//! (the JavaScript surface lives in `js/media.js`).
//!
//! Uses `rusty_aac` for AAC-LC and HE-AAC (with SBR reconstruction at the full
//! output sample rate) and `symphonia` for FLAC, MP3, ALAC, and AAC fallback,
//! plus direct PCM decoding. Decoders live in a per-thread table so they are
//! automatically dropped when a Luna runtime thread exits and never collide
//! across parallel runtimes.

use std::cell::RefCell;
use std::collections::HashMap;

use rquickjs::{ArrayBuffer, Ctx, Exception, Function, Object};
use symphonia::core::audio::{Channels, SampleBuffer};
use symphonia::core::codecs::{
    CODEC_TYPE_AAC, CODEC_TYPE_ALAC, CODEC_TYPE_FLAC, CODEC_TYPE_MP3, CodecParameters, Decoder,
    DecoderOptions,
};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::Packet;

/// Maximum live `AudioDecoder` instances per Luna runtime thread.
const MAX_DECODERS: usize = 32;
/// Maximum encoded chunk size accepted per `decode()` call (16 MiB).
const MAX_CHUNK_BYTES: usize = 16 * 1024 * 1024;
/// Maximum codec description (`AudioSpecificConfig` / extra data) size (64 KiB).
const MAX_DESC_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PcmFormat {
    F32,
    S16,
    S24,
    S32,
    U8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CodecKind {
    Aac,
    Flac,
    Mp3,
    Alac,
    Pcm(PcmFormat),
}

impl CodecKind {
    fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim().to_ascii_lowercase();
        match s.as_str() {
            "aac" | "mp4a.40.1" | "mp4a.40.2" | "mp4a.40.02" | "mp4a.40.5" | "mp4a.40.05"
            | "mp4a.40.23" | "mp4a.40.29" => Some(Self::Aac),
            _ if s.starts_with("mp4a.40.") => Some(Self::Aac),
            "flac" => Some(Self::Flac),
            "mp3" | "mp4a.69" | "mp4a.6b" => Some(Self::Mp3),
            "alac" => Some(Self::Alac),
            "pcm" | "pcm-f32" => Some(Self::Pcm(PcmFormat::F32)),
            "pcm-s16" => Some(Self::Pcm(PcmFormat::S16)),
            "pcm-s24" => Some(Self::Pcm(PcmFormat::S24)),
            "pcm-s32" => Some(Self::Pcm(PcmFormat::S32)),
            "pcm-u8" => Some(Self::Pcm(PcmFormat::U8)),
            _ => None,
        }
    }
}

enum Backend {
    Aac {
        decoder: Box<rusty_aac::AacDecoder>,
        asc: Box<[u8]>,
        fallback_rate: u32,
        fallback_channels: usize,
    },
    Symphonia {
        decoder: Box<dyn Decoder>,
        params: CodecParameters,
        fallback_rate: u32,
        fallback_channels: usize,
        sample_buf: Option<(symphonia::core::audio::SignalSpec, SampleBuffer<f32>)>,
    },
    Pcm {
        format: PcmFormat,
        sample_rate: u32,
        channels: usize,
    },
}

struct DecodedPlanar {
    sample_rate: u32,
    channels: usize,
    frames: usize,
    /// Planar `f32` samples packed as little-endian bytes (`[ch0..., ch1...]`).
    bytes: Vec<u8>,
}

/// Synthesizes a 2-byte ISO/IEC 14496-3 AAC-LC `AudioSpecificConfig` when a
/// caller configures `mp4a.40.2` without an explicit `description` buffer.
fn default_aac_asc(sample_rate: u32, channels: usize) -> Option<[u8; 2]> {
    const RATES: [u32; 13] = [
        96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025,
        8_000, 7_350,
    ];
    let freq_idx = RATES.iter().position(|&r| r == sample_rate)? as u8;
    let chan_cfg: u8 = match channels {
        1..=6 => channels as u8,
        8 => 7,
        _ => return None,
    };
    let aot: u8 = 2; // AAC-LC
    Some([
        (aot << 3) | (freq_idx >> 1),
        ((freq_idx & 1) << 7) | (chan_cfg << 3),
    ])
}

/// Synthesizes a minimal 34-byte FLAC `STREAMINFO` block (RFC 9639) when a
/// caller configures `flac` without an explicit `description` buffer.
fn default_flac_streaminfo(sample_rate: u32, channels: usize) -> [u8; 34] {
    let mut info = [0u8; 34];
    // Min / max block size (16..65535).
    info[0..2].copy_from_slice(&16u16.to_be_bytes());
    info[2..4].copy_from_slice(&65535u16.to_be_bytes());
    // 20-bit sample_rate | 3-bit (channels - 1) | 5-bit (bps - 1 = 15) | 36-bit total_samples (0).
    let packed: u64 = (u64::from(sample_rate & 0xF_FFFF) << 44)
        | (u64::from(((channels.saturating_sub(1)) as u8) & 0x7) << 41)
        | (15u64 << 36);
    info[10..18].copy_from_slice(&packed.to_be_bytes());
    info
}

fn flac_streaminfo(desc: Option<&[u8]>, sample_rate: u32, channels: usize) -> Vec<u8> {
    if let Some(b) = desc {
        if b.len() >= 42 && &b[0..4] == b"fLaC" {
            return b[8..42].to_vec();
        }
        if b.len() >= 38 && (b[0] & 0x7f) == 0 && b[1] == 0 && b[2] == 0 && b[3] == 34 {
            return b[4..38].to_vec();
        }
        if !b.is_empty() {
            return b.to_vec();
        }
    }
    default_flac_streaminfo(sample_rate, channels).to_vec()
}

fn symphonia_channels(channels: usize) -> Option<Channels> {
    match channels {
        1 => Some(Channels::FRONT_LEFT),
        2 => Some(Channels::FRONT_LEFT | Channels::FRONT_RIGHT),
        3 => Some(Channels::FRONT_LEFT | Channels::FRONT_RIGHT | Channels::FRONT_CENTRE),
        4 => Some(
            Channels::FRONT_LEFT
                | Channels::FRONT_RIGHT
                | Channels::REAR_LEFT
                | Channels::REAR_RIGHT,
        ),
        6 => Some(
            Channels::FRONT_LEFT
                | Channels::FRONT_RIGHT
                | Channels::FRONT_CENTRE
                | Channels::LFE1
                | Channels::REAR_LEFT
                | Channels::REAR_RIGHT,
        ),
        _ => None,
    }
}

fn f32_slice_to_le_bytes(samples: &[f32]) -> Vec<u8> {
    let mut out = vec![0u8; samples.len() * 4];
    for (dst, &s) in out.as_chunks_mut::<4>().0.iter_mut().zip(samples) {
        *dst = s.to_le_bytes();
    }
    out
}

fn deinterleave_planar_bytes(interleaved: &[f32], channels: usize, frames: usize) -> Vec<u8> {
    if channels == 1 {
        let len = frames.min(interleaved.len());
        return f32_slice_to_le_bytes(&interleaved[..len]);
    }
    let mut out = vec![0u8; channels * frames * 4];
    for ch in 0..channels {
        let plane = &mut out[ch * frames * 4..(ch + 1) * frames * 4];
        for (frame, dst) in plane.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let s = interleaved
                .get(frame * channels + ch)
                .copied()
                .unwrap_or(0.0);
            *dst = s.to_le_bytes();
        }
    }
    out
}

impl Backend {
    fn open(
        codec: &str,
        sample_rate: u32,
        channels: usize,
        desc: Option<&[u8]>,
    ) -> Result<Self, String> {
        if sample_rate == 0 || sample_rate > 384_000 {
            return Err(format!("Unsupported sample rate: {sample_rate}"));
        }
        if channels == 0 || channels > 8 {
            return Err(format!("Unsupported channel count: {channels}"));
        }
        let kind =
            CodecKind::parse(codec).ok_or_else(|| format!("Unsupported audio codec: {codec}"))?;
        match kind {
            CodecKind::Aac => {
                let asc: Vec<u8> = match desc {
                    Some(b) if !b.is_empty() => b.to_vec(),
                    _ => default_aac_asc(sample_rate, channels)
                        .ok_or_else(|| {
                            format!(
                                "AAC codec requires AudioSpecificConfig description for {sample_rate} Hz / {channels} ch"
                            )
                        })?
                        .to_vec(),
                };
                if let Ok(decoder) = rusty_aac::AacDecoder::with_config_bytes(&asc) {
                    let out_rate = decoder.output_sample_rate().unwrap_or(sample_rate);
                    return Ok(Self::Aac {
                        decoder: Box::new(decoder),
                        asc: asc.into_boxed_slice(),
                        fallback_rate: out_rate,
                        fallback_channels: channels,
                    });
                }
                let mut params = CodecParameters::new();
                params
                    .for_codec(CODEC_TYPE_AAC)
                    .with_sample_rate(sample_rate)
                    .with_extra_data(asc.into_boxed_slice());
                if let Some(ch) = symphonia_channels(channels) {
                    params.with_channels(ch);
                }
                Self::open_symphonia(params, sample_rate, channels)
            }
            CodecKind::Flac => {
                let mut params = CodecParameters::new();
                params
                    .for_codec(CODEC_TYPE_FLAC)
                    .with_sample_rate(sample_rate)
                    .with_extra_data(
                        flac_streaminfo(desc, sample_rate, channels).into_boxed_slice(),
                    );
                if let Some(ch) = symphonia_channels(channels) {
                    params.with_channels(ch);
                }
                Self::open_symphonia(params, sample_rate, channels)
            }
            CodecKind::Mp3 => {
                let mut params = CodecParameters::new();
                params
                    .for_codec(CODEC_TYPE_MP3)
                    .with_sample_rate(sample_rate);
                if let Some(ch) = symphonia_channels(channels) {
                    params.with_channels(ch);
                }
                Self::open_symphonia(params, sample_rate, channels)
            }
            CodecKind::Alac => {
                let mut params = CodecParameters::new();
                params
                    .for_codec(CODEC_TYPE_ALAC)
                    .with_sample_rate(sample_rate);
                if let Some(ch) = symphonia_channels(channels) {
                    params.with_channels(ch);
                }
                if let Some(b) = desc
                    && !b.is_empty()
                {
                    params.with_extra_data(b.to_vec().into_boxed_slice());
                }
                Self::open_symphonia(params, sample_rate, channels)
            }
            CodecKind::Pcm(format) => Ok(Self::Pcm {
                format,
                sample_rate,
                channels,
            }),
        }
    }

    fn open_symphonia(
        params: CodecParameters,
        fallback_rate: u32,
        fallback_channels: usize,
    ) -> Result<Self, String> {
        let decoder = symphonia::default::get_codecs()
            .make(&params, &DecoderOptions::default())
            .map_err(|e| format!("Unsupported audio codec configuration: {e}"))?;
        Ok(Self::Symphonia {
            decoder,
            params,
            fallback_rate,
            fallback_channels,
            sample_buf: None,
        })
    }

    fn reset(&mut self) {
        match self {
            Self::Aac { decoder, asc, .. } => {
                if let Ok(fresh) = rusty_aac::AacDecoder::with_config_bytes(asc) {
                    **decoder = fresh;
                }
            }
            Self::Symphonia {
                decoder,
                params,
                sample_buf,
                ..
            } => {
                decoder.reset();
                *sample_buf = None;
                if let Ok(fresh) =
                    symphonia::default::get_codecs().make(params, &DecoderOptions::default())
                {
                    *decoder = fresh;
                }
            }
            Self::Pcm { .. } => {}
        }
    }

    fn decode(&mut self, data: &[u8]) -> Result<Option<DecodedPlanar>, String> {
        if data.is_empty() {
            return Ok(None);
        }
        match self {
            Self::Aac {
                decoder,
                fallback_rate,
                fallback_channels,
                ..
            } => match decoder.decode(data, None) {
                Ok(audio) if audio.frames() > 0 => {
                    let channels = usize::from(audio.channels).max(*fallback_channels);
                    let frames = audio.frames();
                    let sample_rate = if audio.sample_rate > 0 {
                        audio.sample_rate
                    } else {
                        *fallback_rate
                    };
                    let bytes = deinterleave_planar_bytes(&audio.samples, channels, frames);
                    Ok(Some(DecodedPlanar {
                        sample_rate,
                        channels,
                        frames,
                        bytes,
                    }))
                }
                Ok(_) | Err(rusty_aac::Error::Again | rusty_aac::Error::Eof) => Ok(None),
                Err(rusty_aac::Error::InvalidData(e)) => Err(format!("AAC decode error: {e}")),
                Err(e) => Err(format!("Unsupported AAC stream: {e}")),
            },
            Self::Symphonia {
                decoder,
                fallback_rate,
                fallback_channels,
                sample_buf,
                ..
            } => {
                let packet = Packet::new_from_slice(0, 0, 0, data);
                let decoded = match decoder.decode(&packet) {
                    Ok(buf) => buf,
                    Err(SymphoniaError::DecodeError(e)) => {
                        return Err(format!("Audio decode error: {e}"));
                    }
                    Err(e) => return Err(format!("Audio decode failed: {e}")),
                };
                let frames = decoded.frames();
                if frames == 0 {
                    return Ok(None);
                }
                let spec = *decoded.spec();
                let channels = spec.channels.count().max(*fallback_channels);
                let sample_rate = if spec.rate > 0 {
                    spec.rate
                } else {
                    *fallback_rate
                };
                let needed = decoded.capacity() * spec.channels.count();
                let reuse = sample_buf
                    .as_ref()
                    .is_some_and(|(s, b)| *s == spec && b.capacity() >= needed);
                if !reuse {
                    *sample_buf = Some((
                        spec,
                        SampleBuffer::<f32>::new(decoded.capacity() as u64, spec),
                    ));
                }
                let (_, buf) = sample_buf.as_mut().expect("sample buffer initialized");
                buf.copy_interleaved_ref(decoded);
                let bytes = deinterleave_planar_bytes(buf.samples(), channels, frames);
                Ok(Some(DecodedPlanar {
                    sample_rate,
                    channels,
                    frames,
                    bytes,
                }))
            }
            Self::Pcm {
                format,
                sample_rate,
                channels,
            } => {
                let ch = *channels;
                let bytes_per_sample = match format {
                    PcmFormat::U8 => 1,
                    PcmFormat::S16 => 2,
                    PcmFormat::S24 => 3,
                    PcmFormat::S32 | PcmFormat::F32 => 4,
                };
                let frame_stride = ch * bytes_per_sample;
                let frames = data.len() / frame_stride;
                if frames == 0 {
                    return Ok(None);
                }
                let mut interleaved = Vec::with_capacity(frames * ch);
                for sample_bytes in data[..frames * frame_stride].chunks_exact(bytes_per_sample) {
                    let v = match format {
                        PcmFormat::U8 => (f32::from(sample_bytes[0]) - 128.0) / 128.0,
                        PcmFormat::S16 => {
                            let s = i16::from_le_bytes([sample_bytes[0], sample_bytes[1]]);
                            f32::from(s) / 32768.0
                        }
                        PcmFormat::S24 => {
                            let sign = if sample_bytes[2] & 0x80 != 0 {
                                0xff
                            } else {
                                0x00
                            };
                            let s = i32::from_le_bytes([
                                sample_bytes[0],
                                sample_bytes[1],
                                sample_bytes[2],
                                sign,
                            ]);
                            (s as f32) / 8_388_608.0
                        }
                        PcmFormat::S32 => {
                            let s = i32::from_le_bytes([
                                sample_bytes[0],
                                sample_bytes[1],
                                sample_bytes[2],
                                sample_bytes[3],
                            ]);
                            (s as f32) / 2_147_483_648.0
                        }
                        PcmFormat::F32 => f32::from_le_bytes([
                            sample_bytes[0],
                            sample_bytes[1],
                            sample_bytes[2],
                            sample_bytes[3],
                        ]),
                    };
                    interleaved.push(v);
                }
                let bytes = deinterleave_planar_bytes(&interleaved, ch, frames);
                Ok(Some(DecodedPlanar {
                    sample_rate: *sample_rate,
                    channels: ch,
                    frames,
                    bytes,
                }))
            }
        }
    }
}

#[derive(Default)]
struct State {
    next_id: u64,
    decoders: HashMap<u64, Backend>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn slice_from_ab<'js>(
    ctx: &Ctx<'js>,
    buf: Option<ArrayBuffer<'js>>,
    off: f64,
    len: f64,
    limit: usize,
) -> rquickjs::Result<Option<Vec<u8>>> {
    let Some(ab) = buf else {
        return Ok(None);
    };
    // SAFETY: copied synchronously before returning to JavaScript.
    let all =
        unsafe { ab.as_bytes() }.ok_or_else(|| Exception::throw_type(ctx, "detached buffer"))?;
    let start = (off.max(0.0) as usize).min(all.len());
    let count = (len.max(0.0) as usize).min(all.len() - start);
    if count > limit {
        return Err(Exception::throw_range(
            ctx,
            "WebCodecs buffer exceeds maximum size",
        ));
    }
    Ok(Some(all[start..start + count].to_vec()))
}

fn js_is_supported<'js>(
    ctx: Ctx<'js>,
    codec: String,
    sample_rate: f64,
    channels: f64,
    desc_buf: Option<ArrayBuffer<'js>>,
    desc_off: f64,
    desc_len: f64,
) -> rquickjs::Result<bool> {
    if !sample_rate.is_finite() || !channels.is_finite() || sample_rate <= 0.0 || channels <= 0.0 {
        return Ok(false);
    }
    let desc = slice_from_ab(&ctx, desc_buf, desc_off, desc_len, MAX_DESC_BYTES)?;
    Ok(Backend::open(
        &codec,
        sample_rate.round() as u32,
        channels.round() as usize,
        desc.as_deref(),
    )
    .is_ok())
}

fn js_open<'js>(
    ctx: Ctx<'js>,
    codec: String,
    sample_rate: f64,
    channels: f64,
    desc_buf: Option<ArrayBuffer<'js>>,
    desc_off: f64,
    desc_len: f64,
) -> rquickjs::Result<f64> {
    if !sample_rate.is_finite() || !channels.is_finite() || sample_rate <= 0.0 || channels <= 0.0 {
        return Err(Exception::throw_type(
            &ctx,
            "Invalid AudioDecoderConfig sampleRate or numberOfChannels",
        ));
    }
    let desc = slice_from_ab(&ctx, desc_buf, desc_off, desc_len, MAX_DESC_BYTES)?;
    let backend = Backend::open(
        &codec,
        sample_rate.round() as u32,
        channels.round() as usize,
        desc.as_deref(),
    )
    .map_err(|e| Exception::throw_message(&ctx, &e))?;
    STATE.with(|cell| {
        let mut s = cell.borrow_mut();
        if s.decoders.len() >= MAX_DECODERS {
            return Err(Exception::throw_range(
                &ctx,
                "Too many open AudioDecoder instances",
            ));
        }
        s.next_id += 1;
        let id = s.next_id;
        s.decoders.insert(id, backend);
        Ok(id as f64)
    })
}

fn js_decode<'js>(
    ctx: Ctx<'js>,
    id: f64,
    buf: ArrayBuffer<'js>,
    off: f64,
    len: f64,
) -> rquickjs::Result<Option<Object<'js>>> {
    // Borrow encoded bytes directly from the ArrayBuffer without a per-packet Vec copy.
    let decoded = {
        // SAFETY: slice does not escape this block and no JS runs while borrowed.
        let all = unsafe { buf.as_bytes() }
            .ok_or_else(|| Exception::throw_type(&ctx, "detached buffer"))?;
        let start = (off.max(0.0) as usize).min(all.len());
        let count = (len.max(0.0) as usize).min(all.len() - start);
        if count > MAX_CHUNK_BYTES {
            return Err(Exception::throw_range(
                &ctx,
                "WebCodecs buffer exceeds maximum size",
            ));
        }
        let chunk = &all[start..start + count];
        STATE.with(|cell| {
            let mut s = cell.borrow_mut();
            let dec = s
                .decoders
                .get_mut(&(id as u64))
                .ok_or_else(|| "AudioDecoder is closed".to_string())?;
            dec.decode(chunk)
        })
    };
    let decoded = decoded.map_err(|e| Exception::throw_message(&ctx, &e))?;
    super::worker::pace_native_work();
    let Some(audio) = decoded else {
        return Ok(None);
    };
    let out = Object::new(ctx.clone())?;
    out.set("sampleRate", audio.sample_rate as f64)?;
    out.set("channels", audio.channels as f64)?;
    out.set("frames", audio.frames as f64)?;
    out.set("data", ArrayBuffer::new(ctx, audio.bytes)?)?;
    Ok(Some(out))
}

fn js_reset(id: f64) {
    STATE.with(|cell| {
        if let Some(dec) = cell.borrow_mut().decoders.get_mut(&(id as u64)) {
            dec.reset();
        }
    });
}

fn js_close(id: f64) {
    STATE.with(|cell| {
        cell.borrow_mut().decoders.remove(&(id as u64));
    });
}

/// Drops every live decoder owned by the current Luna runtime thread.
pub(super) fn shutdown() {
    STATE.with(|cell| {
        cell.borrow_mut().decoders.clear();
    });
}

/// Installs `__webcodecs` (`isSupported`, `open`, `decode`, `reset`, `close`)
/// on the global object; `js/media.js` captures it and lockdown deletes it.
pub(super) fn install(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    let o = Object::new(ctx.clone())?;
    o.set("isSupported", Function::new(ctx.clone(), js_is_supported)?)?;
    o.set("open", Function::new(ctx.clone(), js_open)?)?;
    o.set("decode", Function::new(ctx.clone(), js_decode)?)?;
    o.set("reset", Function::new(ctx.clone(), js_reset)?)?;
    o.set("close", Function::new(ctx.clone(), js_close)?)?;
    ctx.globals().set("__webcodecs", o)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    #[test]
    fn codec_support_recognizes_aac_flac_mp3_alac_pcm_and_rejects_unknown() {
        assert!(Backend::open("mp4a.40.2", 44_100, 2, None).is_ok());
        assert!(Backend::open("mp4a.40.5", 44_100, 2, None).is_ok());
        assert!(Backend::open("flac", 44_100, 2, None).is_ok());
        assert!(Backend::open("mp3", 44_100, 2, None).is_ok());
        assert!(Backend::open("pcm-f32", 48_000, 2, None).is_ok());
        assert!(Backend::open("bogus-codec", 44_100, 2, None).is_err());
        assert!(Backend::open("mp4a.40.2", 0, 2, None).is_err());
        assert!(Backend::open("mp4a.40.2", 44_100, 0, None).is_err());
    }

    #[test]
    fn pcm_decoder_deinterleaves_stereo_into_exact_planar_f32() {
        let mut dec = Backend::open("pcm-f32", 48_000, 2, None).expect("open pcm-f32");
        let interleaved: [f32; 6] = [0.25, -0.5, 0.75, -0.25, 1.0, -1.0];
        let raw = f32_slice_to_le_bytes(&interleaved);
        let out = dec.decode(&raw).expect("decode").expect("audio");
        assert_eq!(out.sample_rate, 48_000);
        assert_eq!(out.channels, 2);
        assert_eq!(out.frames, 3);
        let planar: Vec<f32> = out
            .bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&c| f32::from_le_bytes(c))
            .collect();
        assert_eq!(&planar[0..3], &[0.25, 0.75, 1.0]);
        assert_eq!(&planar[3..6], &[-0.5, -0.25, -1.0]);
    }

    #[test]
    fn he_aac_packets_decode_at_full_sbr_sample_rate() {
        let fixture = include_bytes!("../tidal_engine/fixtures/he-aac.mp4");
        let mss = MediaSourceStream::new(
            Box::new(Cursor::new(fixture.as_slice())),
            Default::default(),
        );
        let probed = symphonia::default::get_probe()
            .format(
                &Default::default(),
                mss,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .expect("probe he-aac fixture");
        let mut reader = probed.format;
        let track = reader.default_track().expect("audio track").clone();
        let asc = track
            .codec_params
            .extra_data
            .as_deref()
            .expect("AudioSpecificConfig");
        let sr = track.codec_params.sample_rate.unwrap_or(22_050);
        let ch = track.codec_params.channels.map_or(2, |c| c.count());
        let mut dec = Backend::open("mp4a.40.5", sr, ch, Some(asc)).expect("open HE-AAC");
        let mut total_frames = 0usize;
        let mut out_rate = 0u32;
        let mut peak = 0.0f32;
        while let Ok(pkt) = reader.next_packet() {
            if let Some(decoded) = dec.decode(&pkt.data).expect("decode AAC frame") {
                out_rate = decoded.sample_rate;
                total_frames += decoded.frames;
                for &c in decoded.bytes.as_chunks::<4>().0 {
                    let s = f32::from_le_bytes(c);
                    peak = peak.max(s.abs());
                }
            }
        }
        assert_eq!(out_rate, 44_100, "HE-AAC SBR must decode at 44.1 kHz");
        assert!(total_frames > 4096, "decoded frames: {total_frames}");
        assert!(
            peak > 0.05,
            "decoded audio must be non-silent (peak={peak})"
        );
    }
}
