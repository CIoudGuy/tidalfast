//! The overlap of one track's end with the next one's start.
//!
//! When a track nears its end and the next one is decoded and ready, the
//! engine makes the next one the playing track and keeps the old one here,
//! still decoding. Each packet of the new track then has the old one mixed
//! under it: the new fading in and the old fading out on equal-power
//! curves, so the loudness holds steady through the join.
//!
//! When the two tracks have different sample rates (e.g. 44.1 kHz Lossless
//! into 96 kHz Hi-Res Max), the outgoing track is resampled on the fly with
//! 4-tap Catmull-Rom cubic interpolation (preceded by a 2-pole Butterworth
//! anti-aliasing lowpass when downsampling) so crossfades work seamlessly
//! across mixed-rate playlists.

use std::collections::VecDeque;

use super::decode::{Poll, TrackStream};

/// Length of the recovery fade that brings `incoming` smoothly to 1.0 when
/// the outgoing track exhausts before the scheduled overlap finishes.
const RECOVERY_FADE_MS: usize = 30;

/// Snappy overlap used when manually pressing Next into a preloaded track
/// while crossfade is enabled.
pub const MANUAL_SKIP_FADE_MS: u32 = 350;

/// How far ahead of `crossfade_ms` we watch for a quiet fade-out tail so we
/// don't wait through several seconds of near-silence before starting the next
/// track.
pub const TAIL_SILENCE_LOOKAHEAD_MS: u32 = 6_000;

/// Minimum consecutive quiet duration before triggering an early quiet-tail
/// crossfade (avoids false triggers on brief musical rests).
pub const TAIL_SILENCE_HOLD_MS: u32 = 400;

/// Minimum elapsed playback before early quiet-tail detection may fire, so
/// very short interludes are never cut short.
pub const TAIL_SILENCE_MIN_PLAYED_MS: u32 = 15_000;

/// RMS threshold (~ -48 dBFS) below which a track's outro counts as quiet.
const TAIL_SILENCE_RMS_THRESHOLD: f64 = 0.003_981;

/// Peak amplitude threshold (~ -55 dBFS) for pure digital leading silence at
/// the start of an incoming track during a crossfade.
const LEADING_SILENCE_PEAK_THRESHOLD: f64 = 0.001_778;

/// Cap on how much leading digital silence may be trimmed at the start of an
/// incoming track during a crossfade.
const MAX_LEADING_SILENCE_TRIM_MS: u32 = 1_500;

/// Micro-ramp applied to the first audible frames after trimming leading
/// silence so there is never an audible click.
const TRIM_DECLICK_MS: usize = 5;

/// Linear ramp bringing incoming gain from `start` to 1.0 over `total` frames
/// after the outgoing stream runs dry early.
struct RecoveryRamp {
    start: f64,
    total: usize,
    step: usize,
}

/// 2-pole Butterworth lowpass filter (Direct Form II Transposed) used as an
/// anti-aliasing pre-filter when downsampling the outgoing track during a
/// cross-rate crossfade.
#[derive(Clone, Copy, Debug)]
struct BiquadLowpass {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1_l: f64,
    z2_l: f64,
    z1_r: f64,
    z2_r: f64,
}

impl BiquadLowpass {
    fn new(sample_rate: u32, cutoff_hz: f64) -> Self {
        let sr = f64::from(sample_rate.max(1));
        let fc = cutoff_hz.clamp(20.0, 0.49 * sr);
        let w0 = 2.0 * std::f64::consts::PI * fc / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        // Butterworth Q = 1 / sqrt(2) -> alpha = sin(w0) / sqrt(2).
        let alpha = sin_w0 * std::f64::consts::FRAC_1_SQRT_2;
        let a0 = 1.0 + alpha;
        let b0 = ((1.0 - cos_w0) * 0.5) / a0;
        let b1 = (1.0 - cos_w0) / a0;
        let b2 = b0;
        let a1 = (-2.0 * cos_w0) / a0;
        let a2 = (1.0 - alpha) / a0;
        Self {
            b0,
            b1,
            b2,
            a1,
            a2,
            z1_l: 0.0,
            z2_l: 0.0,
            z1_r: 0.0,
            z2_r: 0.0,
        }
    }

    #[inline]
    fn process_stereo(&mut self, l: f64, r: f64) -> [f64; 2] {
        let out_l = self.b0 * l + self.z1_l;
        self.z1_l = self.b1 * l - self.a1 * out_l + self.z2_l;
        self.z2_l = self.b2 * l - self.a2 * out_l;

        let out_r = self.b0 * r + self.z1_r;
        self.z1_r = self.b1 * r - self.a1 * out_r + self.z2_r;
        self.z2_r = self.b2 * r - self.a2 * out_r;

        [out_l, out_r]
    }
}

/// 4-tap Catmull-Rom cubic Hermite stereo resampler with optional anti-aliasing
/// pre-filter for downsampling.
struct StereoResampler {
    source_rate: u32,
    target_rate: u32,
    /// Source frames advanced per output frame (`source_rate / target_rate`).
    step: f64,
    /// Fractional index into `buf`; valid interpolation sits at `pos >= 1.0`.
    pos: f64,
    /// Stereo source frames (already gain-scaled and anti-alias filtered).
    buf: VecDeque<[f64; 2]>,
    seeded: bool,
    lowpass: Option<BiquadLowpass>,
}

impl StereoResampler {
    fn new(source_rate: u32, target_rate: u32) -> Self {
        let source_rate = source_rate.max(1);
        let target_rate = target_rate.max(1);
        let lowpass = (source_rate > target_rate)
            .then(|| BiquadLowpass::new(source_rate, 0.45 * f64::from(target_rate)));
        Self {
            source_rate,
            target_rate,
            step: f64::from(source_rate) / f64::from(target_rate),
            pos: 1.0,
            buf: VecDeque::new(),
            seeded: false,
            lowpass,
        }
    }

    fn reconfigure(&mut self, source_rate: u32, target_rate: u32) {
        let source_rate = source_rate.max(1);
        let target_rate = target_rate.max(1);
        if self.source_rate == source_rate && self.target_rate == target_rate {
            return;
        }
        self.source_rate = source_rate;
        self.target_rate = target_rate;
        self.step = f64::from(source_rate) / f64::from(target_rate);
        self.lowpass = (source_rate > target_rate)
            .then(|| BiquadLowpass::new(source_rate, 0.45 * f64::from(target_rate)));
    }

    fn push_interleaved(&mut self, samples: &[f64], factor: f64) {
        let (pairs, _) = samples.as_chunks::<2>();
        self.buf.reserve(pairs.len() + 1);
        for &[raw_l, raw_r] in pairs {
            let l = raw_l * factor;
            let r = raw_r * factor;
            let frame = match &mut self.lowpass {
                Some(lp) => lp.process_stereo(l, r),
                None => [l, r],
            };
            if !self.seeded {
                // Duplicate the initial frame so tap `i - 1` exists at `pos = 1.0`.
                self.buf.push_back(frame);
                self.seeded = true;
            }
            self.buf.push_back(frame);
        }
    }

    /// How many source frames should be buffered to produce `out_frames` cleanly.
    fn needed_source_frames(&self, out_frames: usize) -> usize {
        ((out_frames as f64) * self.step).ceil() as usize + 4
    }

    fn buffered_frames(&self) -> usize {
        self.buf.len()
    }

    fn is_drained(&self) -> bool {
        self.buf.is_empty() || (self.pos as usize) >= self.buf.len()
    }

    /// Produces one resampled stereo frame, or `None` if no source frames are
    /// ready (or the buffer has been drained after exhaustion).
    #[inline]
    fn next_frame(&mut self, exhausted: bool) -> Option<[f64; 2]> {
        if self.buf.is_empty() {
            return None;
        }
        let idx = self.pos as usize;
        if idx >= self.buf.len() {
            return None;
        }
        if !exhausted && idx + 2 >= self.buf.len() {
            return None;
        }
        let frac = self.pos - (idx as f64);
        let last = self.buf.len() - 1;
        let s0 = self.buf[idx.saturating_sub(1)];
        let s1 = self.buf[idx];
        let s2 = self.buf[(idx + 1).min(last)];
        let s3 = self.buf[(idx + 2).min(last)];

        let out = [
            catmull_rom(s0[0], s1[0], s2[0], s3[0], frac),
            catmull_rom(s0[1], s1[1], s2[1], s3[1], frac),
        ];

        self.pos += self.step;
        let drop = (self.pos as usize).saturating_sub(1);
        if drop > 0 {
            let remove = drop.min(self.buf.len());
            self.buf.drain(..remove);
            self.pos -= remove as f64;
        }
        Some(out)
    }

    fn clear(&mut self) {
        self.buf.clear();
        self.pos = 1.0;
        self.seeded = false;
    }
}

#[inline]
fn catmull_rom(y0: f64, y1: f64, y2: f64, y3: f64, t: f64) -> f64 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * y1)
        + (-y0 + y2) * t
        + (2.0 * y0 - 5.0 * y1 + 4.0 * y2 - y3) * t2
        + (-y0 + 3.0 * y1 - 3.0 * y2 + y3) * t3)
}

/// Zero-allocation rolling RMS energy monitor that watches the currently
/// playing track's outro so a crossfade can start early when a song fades to
/// near-silence instead of waiting through dead air.
#[derive(Clone, Copy, Debug, Default)]
pub struct TailEnergy {
    quiet_ms: f64,
}

impl TailEnergy {
    pub fn reset(&mut self) {
        self.quiet_ms = 0.0;
    }

    /// Feeds one loudness-normalized interleaved stereo packet.
    pub fn observe(&mut self, rate: u32, samples: &[f64]) {
        if rate == 0 || samples.len() < 2 {
            return;
        }
        let sum_sq: f64 = samples.iter().map(|s| s * s).sum();
        let rms = (sum_sq / samples.len() as f64).sqrt();
        if rms < TAIL_SILENCE_RMS_THRESHOLD {
            let frames = (samples.len() / 2) as f64;
            self.quiet_ms += frames * 1000.0 / f64::from(rate);
        } else {
            self.quiet_ms = 0.0;
        }
    }

    /// True once the track has stayed below the quiet-tail threshold for at
    /// least [`TAIL_SILENCE_HOLD_MS`].
    pub fn quiet_tail_ready(&self) -> bool {
        self.quiet_ms >= f64::from(TAIL_SILENCE_HOLD_MS)
    }
}

/// The outgoing track of a crossfade.
pub struct Crossfade {
    stream: TrackStream,
    /// The outgoing track's loudness factor, which it keeps to the end.
    factor: f64,
    /// Sample rate of the outgoing stream (may differ from `target_rate`).
    outgoing_rate: u32,
    /// Sample rate of the incoming stream being mixed into.
    target_rate: u32,
    /// Decoded samples of the outgoing track when running on the same-rate fast path.
    pending: VecDeque<f64>,
    /// Active only when `outgoing_rate != target_rate`.
    resampler: Option<StereoResampler>,
    /// Frames the overlap lasts (at `target_rate`), and frames of it mixed so far.
    frames: usize,
    done: usize,
    /// The outgoing track has nothing more to give.
    exhausted: bool,
    /// Smooth ramp to unity once `outgoing` runs out before `frames`.
    recovery: Option<RecoveryRamp>,
    /// Whether we are still skipping dead digital leading silence on `incoming`.
    trim_incoming: bool,
    /// Leading silent frames already skipped on `incoming` (at `target_rate`).
    trimmed_frames: usize,
    /// Remaining frames of the micro de-click ramp after trimming leading silence.
    declick_remaining: usize,
    declick_total: usize,
}

impl Crossfade {
    /// Fades `stream` out over `frames` at a matching `rate`.
    pub fn new(stream: TrackStream, factor: f64, rate: u32, frames: usize) -> Self {
        Self::with_rates(stream, factor, rate, rate, frames)
    }

    /// Fades `stream` (at `outgoing_rate`) out over `frames` (at `target_rate`),
    /// resampling on the fly whenever the rates differ.
    pub fn with_rates(
        stream: TrackStream,
        factor: f64,
        outgoing_rate: u32,
        target_rate: u32,
        frames: usize,
    ) -> Self {
        let outgoing_rate = outgoing_rate.max(1);
        let target_rate = target_rate.max(1);
        let resampler = (outgoing_rate != target_rate)
            .then(|| StereoResampler::new(outgoing_rate, target_rate));
        Self {
            stream,
            factor,
            outgoing_rate,
            target_rate,
            pending: VecDeque::new(),
            resampler,
            frames: frames.max(1),
            done: 0,
            exhausted: false,
            recovery: None,
            trim_incoming: false,
            trimmed_frames: 0,
            declick_remaining: 0,
            declick_total: 0,
        }
    }

    /// Enables trimming up to `MAX_LEADING_SILENCE_TRIM_MS` of pure digital
    /// leading silence from the incoming track so both songs overlap musically.
    pub fn with_leading_silence_trim(mut self, enabled: bool) -> Self {
        self.trim_incoming = enabled;
        self
    }

    /// True while leading-silence inspection is still active on the incoming track.
    pub fn is_trimming_incoming(&self) -> bool {
        self.trim_incoming
    }

    /// Ends leading-silence trimming early (e.g. if no next packet is buffered
    /// yet, so the outgoing track never stalls waiting on incoming decode).
    pub fn stop_trimming_incoming(&mut self) {
        if self.trim_incoming {
            self.trim_incoming = false;
            if self.trimmed_frames > 0 {
                self.arm_declick();
            }
        }
    }

    /// Inspects an incoming packet for dead leading digital silence (`< -55 dBFS`).
    ///
    /// Returns `true` if the entire packet was silent and discarded within the
    /// `MAX_LEADING_SILENCE_TRIM_MS` budget (so the caller should pull the
    /// next already-buffered incoming packet without advancing `outgoing`).
    /// Otherwise trims any leading silent prefix in place and returns `false`
    /// so the caller proceeds to [`Self::mix`].
    pub fn trim_incoming_silence(&mut self, incoming: &mut Vec<f64>) -> bool {
        if !self.trim_incoming {
            return false;
        }
        let max_trim = ((u64::from(self.target_rate) * u64::from(MAX_LEADING_SILENCE_TRIM_MS))
            / 1000) as usize;
        let budget = max_trim.saturating_sub(self.trimmed_frames);
        if budget == 0 {
            self.trim_incoming = false;
            if self.trimmed_frames > 0 {
                self.arm_declick();
            }
            return false;
        }
        let (pairs, _) = incoming.as_chunks::<2>();
        let mut silent_frames = 0usize;
        for &[l, r] in pairs.iter().take(budget) {
            if l.abs().max(r.abs()) >= LEADING_SILENCE_PEAK_THRESHOLD {
                break;
            }
            silent_frames += 1;
        }
        if silent_frames == pairs.len() && silent_frames < budget {
            self.trimmed_frames += silent_frames;
            incoming.clear();
            return true;
        }
        if silent_frames > 0 {
            self.trimmed_frames += silent_frames;
            incoming.drain(..silent_frames * 2);
        }
        self.trim_incoming = false;
        if self.trimmed_frames > 0 {
            self.arm_declick();
        }
        false
    }

    fn arm_declick(&mut self) {
        let total = ((self.target_rate as usize) * TRIM_DECLICK_MS / 1000).max(1);
        self.declick_total = total;
        self.declick_remaining = total;
    }

    /// Whether the overlap (including any early-exhaustion recovery ramp) is over.
    pub fn finished(&self) -> bool {
        if let Some(ramp) = &self.recovery {
            ramp.step >= ramp.total
        } else {
            self.done >= self.frames
        }
    }

    /// Switches from the same-rate fast path to the cubic resampler if a rate
    /// mismatch is discovered after construction.
    fn promote_to_resampler(&mut self, new_outgoing_rate: u32, new_target_rate: u32) {
        let new_outgoing_rate = new_outgoing_rate.max(1);
        let new_target_rate = new_target_rate.max(1);
        if let Some(rs) = &mut self.resampler {
            rs.reconfigure(new_outgoing_rate, new_target_rate);
        } else {
            let mut rs = StereoResampler::new(self.outgoing_rate, new_target_rate);
            if !self.pending.is_empty() {
                let drained: Vec<f64> = self.pending.drain(..).collect();
                // Already scaled by `self.factor` when placed into `pending`.
                rs.push_interleaved(&drained, 1.0);
            }
            rs.reconfigure(new_outgoing_rate, new_target_rate);
            self.resampler = Some(rs);
        }
        self.outgoing_rate = new_outgoing_rate;
        self.target_rate = new_target_rate;
    }

    /// Takes what the outgoing track has decoded, without waiting, until
    /// `wanted_out_frames` output frames can be mixed.
    fn fill(&mut self, wanted_out_frames: usize) {
        while !self.exhausted {
            let ready = match &self.resampler {
                Some(rs) => rs.buffered_frames() >= rs.needed_source_frames(wanted_out_frames),
                None => self.pending.len() >= wanted_out_frames * 2,
            };
            if ready {
                break;
            }
            match self.stream.poll() {
                Poll::Pcm { rate, samples, .. } => {
                    if rate == 0 {
                        self.exhausted = true;
                        break;
                    }
                    if rate != self.outgoing_rate {
                        self.promote_to_resampler(rate, self.target_rate);
                    }
                    if let Some(rs) = &mut self.resampler {
                        rs.push_interleaved(&samples, self.factor);
                    } else {
                        let factor = self.factor;
                        self.pending
                            .extend(samples.into_iter().map(|sample| sample * factor));
                    }
                }
                Poll::Pending => break,
                Poll::Ended | Poll::Failed(_) => self.exhausted = true,
            }
        }
    }

    fn outgoing_is_empty(&self) -> bool {
        match &self.resampler {
            Some(rs) => rs.is_drained(),
            None => self.pending.len() < 2,
        }
    }

    #[inline]
    fn pop_outgoing_frame(&mut self) -> [f64; 2] {
        match &mut self.resampler {
            Some(rs) => rs.next_frame(self.exhausted).unwrap_or([0.0, 0.0]),
            None => [
                self.pending.pop_front().unwrap_or(0.0),
                self.pending.pop_front().unwrap_or(0.0),
            ],
        }
    }

    /// Mixes the outgoing track into `incoming`, interleaved stereo at
    /// `incoming_rate` (updating target rate cleanly if it differs from the
    /// rate predicted at start).
    pub fn mix_at(&mut self, incoming_rate: u32, incoming: &mut [f64]) {
        if incoming_rate > 0 && incoming_rate != self.target_rate {
            self.promote_to_resampler(self.outgoing_rate, incoming_rate);
        }
        self.mix(incoming);
    }

    /// Mixes the outgoing track into `incoming`, interleaved stereo at
    /// `target_rate`, fading `incoming` in and the outgoing track out. An
    /// outgoing track that falls behind is silent where it has nothing; one
    /// that finishes before the overlap ends hands `incoming` to a short
    /// smooth ramp up to 1.0 instead of jumping instantaneously.
    pub fn mix(&mut self, incoming: &mut [f64]) {
        let (pairs, _) = incoming.as_chunks_mut::<2>();
        if self.declick_remaining > 0 {
            for frame in pairs.iter_mut() {
                if self.declick_remaining == 0 {
                    break;
                }
                let done = self.declick_total.saturating_sub(self.declick_remaining);
                let t = (done + 1) as f64 / self.declick_total.max(1) as f64;
                // Raised-cosine micro-ramp: zero slope at endpoints, click-free.
                let ramp = 0.5 - 0.5 * (std::f64::consts::PI * t).cos();
                frame[0] *= ramp;
                frame[1] *= ramp;
                self.declick_remaining -= 1;
            }
        }
        if self.recovery.is_none() {
            let left = self.frames.saturating_sub(self.done).min(pairs.len());
            self.fill(left);
        }
        for frame in pairs.iter_mut() {
            if let Some(ramp) = &mut self.recovery {
                if ramp.step < ramp.total {
                    ramp.step += 1;
                    let t = ramp.step as f64 / ramp.total as f64;
                    let rise = ramp.start + (1.0 - ramp.start) * t;
                    frame[0] *= rise;
                    frame[1] *= rise;
                }
                continue;
            }
            if self.done >= self.frames {
                break;
            }
            if self.exhausted && self.outgoing_is_empty() {
                self.pending.clear();
                if let Some(rs) = &mut self.resampler {
                    rs.clear();
                }
                let start = gains(self.done, self.frames).0;
                let remaining = self.frames.saturating_sub(self.done);
                let max_ramp = ((self.target_rate as usize) * RECOVERY_FADE_MS / 1000).max(1);
                let total = remaining.min(max_ramp).max(1);
                let ramp = RecoveryRamp {
                    start,
                    total,
                    step: 1,
                };
                let t = ramp.step as f64 / ramp.total as f64;
                let rise = ramp.start + (1.0 - ramp.start) * t;
                frame[0] *= rise;
                frame[1] *= rise;
                self.recovery = Some(ramp);
                continue;
            }
            let (rise, fall) = gains(self.done, self.frames);
            let [out_left, out_right] = self.pop_outgoing_frame();
            frame[0] = frame[0] * rise + out_left * fall;
            frame[1] = frame[1] * rise + out_right * fall;
            self.done += 1;
        }
    }
}

/// The gains, in and out, `frame` frames into an overlap of `frames`:
/// equal power, so their squares always sum to one.
pub fn gains(frame: usize, frames: usize) -> (f64, f64) {
    let progress = (frame as f64 / frames.max(1) as f64).clamp(0.0, 1.0);
    let angle = progress * std::f64::consts::FRAC_PI_2;
    (angle.sin(), angle.cos())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::tidal_engine::decode::tests::{stream, wav};
    use crate::tidal_engine::decode::{RATE, Status};

    #[test]
    fn the_curves_hold_the_power_and_end_where_they_should() {
        assert_eq!(gains(0, 100), (0.0, 1.0));
        let (rise, fall) = gains(100, 100);
        assert!((rise - 1.0).abs() < 1e-12 && fall.abs() < 1e-12);
        for frame in 0..=100 {
            let (rise, fall) = gains(frame, 100);
            assert!((rise * rise + fall * fall - 1.0).abs() < 1e-12);
        }
        let (rise, fall) = gains(50, 100);
        assert!((rise - fall).abs() < 1e-12, "level at the middle");
    }

    /// The outgoing track comes in under the incoming one, falling as the
    /// incoming one rises, and once the overlap is over the incoming track
    /// plays alone.
    #[test]
    fn an_overlap_mixes_the_outgoing_track_under_the_incoming_one() {
        let mut outgoing = stream(wav(RATE, 1.0), 0);
        // Let the outgoing track get ahead, as a playing track would be.
        assert!(matches!(
            outgoing.wait(Duration::from_secs(10)),
            Poll::Pcm { .. }
        ));
        // Mixing never waits for the decoder, so the next packet must be in
        // hand before the overlap starts.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while outgoing.status() == Status::Pending {
            assert!(
                std::time::Instant::now() < deadline,
                "the outgoing track decoded nothing more"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        let frames = RATE as usize / 10;
        let mut fade = Crossfade::new(outgoing, 1.0, RATE, frames);
        let mut mixed = Vec::new();
        let mut spent = 0;
        while !fade.finished() && spent < 100 {
            // Silence incoming: what comes out is the outgoing track alone.
            let mut packet = vec![0.0; 2 * 441];
            fade.mix(&mut packet);
            mixed.extend(packet);
            spent += 1;
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(fade.finished());
        assert_eq!(mixed.len() / 2, frames);
        let early: f64 = mixed[..882].iter().map(|s| s.abs()).sum();
        let late: f64 = mixed[mixed.len() - 882..].iter().map(|s| s.abs()).sum();
        assert!(early > 0.0, "the outgoing track is heard at the start");
        assert!(late < early / 4.0, "and fades: {early} then {late}");

        // Full-scale incoming: past the overlap it is untouched.
        let mut after = vec![0.5; 2 * 441];
        fade.mix(&mut after);
        assert!(after.iter().all(|sample| *sample == 0.5));
    }

    /// Cross-rate upsampling (44.1 kHz outgoing into 96 kHz incoming) resamples
    /// and fades smoothly across the full overlap instead of aborting.
    #[test]
    fn cross_rate_upsampling_mixes_and_fades_smoothly() {
        let mut outgoing = stream(wav(44_100, 1.0), 0);
        assert!(matches!(
            outgoing.wait(Duration::from_secs(10)),
            Poll::Pcm { .. }
        ));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while outgoing.status() == Status::Pending {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        let target_rate = 96_000u32;
        let frames = target_rate as usize / 10; // 100 ms at 96 kHz
        let mut fade = Crossfade::with_rates(outgoing, 1.0, 44_100, target_rate, frames);
        let mut mixed = Vec::new();
        let mut spent = 0;
        while !fade.finished() && spent < 100 {
            let mut packet = vec![0.0; 2 * 960];
            fade.mix(&mut packet);
            mixed.extend(packet);
            spent += 1;
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(fade.finished());
        assert_eq!(mixed.len() / 2, frames);
        let early: f64 = mixed[..1920].iter().map(|s| s.abs()).sum();
        let late: f64 = mixed[mixed.len() - 1920..].iter().map(|s| s.abs()).sum();
        assert!(early > 1.0, "resampled outgoing audio is present: {early}");
        assert!(late < early / 4.0, "and fades cleanly: {early} -> {late}");
        assert!(
            mixed.iter().all(|s| s.is_finite() && s.abs() <= 1.2),
            "resampled output stays bounded and finite"
        );
    }

    /// Cross-rate downsampling (96 kHz outgoing into 44.1 kHz incoming) applies
    /// anti-aliasing and mixes smoothly across the overlap.
    #[test]
    fn cross_rate_downsampling_mixes_and_fades_smoothly() {
        let mut outgoing = stream(wav(96_000, 1.0), 0);
        assert!(matches!(
            outgoing.wait(Duration::from_secs(10)),
            Poll::Pcm { .. }
        ));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while outgoing.status() == Status::Pending {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        let target_rate = 44_100u32;
        let frames = target_rate as usize / 10; // 100 ms at 44.1 kHz
        let mut fade = Crossfade::with_rates(outgoing, 1.0, 96_000, target_rate, frames);
        let mut mixed = Vec::new();
        let mut spent = 0;
        while !fade.finished() && spent < 100 {
            let mut packet = vec![0.0; 2 * 441];
            fade.mix(&mut packet);
            mixed.extend(packet);
            spent += 1;
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(fade.finished());
        assert_eq!(mixed.len() / 2, frames);
        let early: f64 = mixed[..882].iter().map(|s| s.abs()).sum();
        let late: f64 = mixed[mixed.len() - 882..].iter().map(|s| s.abs()).sum();
        assert!(
            early > 1.0,
            "downsampled outgoing audio is present: {early}"
        );
        assert!(late < early / 4.0, "and fades cleanly: {early} -> {late}");
        assert!(mixed.iter().all(|s| s.is_finite() && s.abs() <= 1.2));
    }

    /// The anti-aliasing biquad attenuates ultrasonic energy above the target
    /// Nyquist while passing audible midband audio cleanly.
    #[test]
    fn downsampling_lowpass_attenuates_ultrasonics_and_passes_midband() {
        let mut lp_low = BiquadLowpass::new(96_000, 0.45 * 44_100.0);
        let mut lp_high = BiquadLowpass::new(96_000, 0.45 * 44_100.0);
        let mut low_energy = 0.0;
        let mut high_energy = 0.0;
        for i in 0..4000 {
            let t = i as f64 / 96_000.0;
            let s_low = (2.0 * std::f64::consts::PI * 1_000.0 * t).sin();
            let s_high = (2.0 * std::f64::consts::PI * 35_000.0 * t).sin();
            let o_low = lp_low.process_stereo(s_low, s_low)[0];
            let o_high = lp_high.process_stereo(s_high, s_high)[0];
            if i >= 500 {
                low_energy += o_low * o_low;
                high_energy += o_high * o_high;
            }
        }
        assert!(
            low_energy > high_energy * 20.0,
            "1 kHz passband ({low_energy}) must strongly beat 35 kHz stopband ({high_energy})"
        );
    }

    /// TailEnergy triggers after 400 ms of quiet tail and immediately resets on
    /// any audible musical transient.
    #[test]
    fn tail_energy_tracks_quiet_outro_and_resets_on_transients() {
        let mut tail = TailEnergy::default();
        let quiet = vec![0.0005; 2 * 4_410]; // 100 ms at 44.1 kHz
        let loud = vec![0.25; 2 * 4_410];
        for _ in 0..3 {
            tail.observe(44_100, &quiet);
            assert!(!tail.quiet_tail_ready(), "needs full 400 ms hold");
        }
        tail.observe(44_100, &loud);
        assert!(!tail.quiet_tail_ready(), "loud packet resets quiet timer");
        for _ in 0..4 {
            tail.observe(44_100, &quiet);
        }
        assert!(tail.quiet_tail_ready(), "400 ms quiet tail triggers");
        tail.reset();
        assert!(!tail.quiet_tail_ready());
    }

    /// Leading digital silence on the incoming track is trimmed cleanly within
    /// the budget and arms a click-free micro-ramp on the first audible frame.
    #[test]
    fn leading_silence_trim_skips_dead_air_and_declicks_entry() {
        let outgoing = stream(wav(RATE, 0.5), 0);
        let mut fade =
            Crossfade::new(outgoing, 1.0, RATE, RATE as usize / 2).with_leading_silence_trim(true);

        // Full silent packet (100 ms) is completely discarded.
        let mut silent_pkt = vec![0.0; 2 * 4_410];
        assert!(fade.trim_incoming_silence(&mut silent_pkt));
        assert!(silent_pkt.is_empty());
        assert!(fade.is_trimming_incoming());

        // Partial packet: 10 silent frames followed by full-scale audio.
        let mut mixed_pkt = vec![0.0; 2 * 10];
        mixed_pkt.extend(vec![1.0; 2 * 300]);
        assert!(!fade.trim_incoming_silence(&mut mixed_pkt));
        assert!(!fade.is_trimming_incoming());
        assert_eq!(mixed_pkt.len(), 2 * 300, "10 silent frames trimmed");
        assert!(fade.declick_remaining > 0, "de-click ramp armed");
    }

    /// When the outgoing track exhausts well before the scheduled crossfade
    /// completes, the incoming track ramps smoothly from its current gain to
    /// 1.0 over ~30ms instead of jumping instantaneously to 1.0.
    #[test]
    fn early_outgoing_exhaustion_ramps_incoming_smoothly_to_unity() {
        let mut outgoing = stream(wav(RATE, 0.05), 0);
        // Drain the outgoing track so it finishes almost immediately.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            match outgoing.wait(Duration::from_secs(10)) {
                Poll::Ended => break,
                Poll::Pcm { .. } => {
                    assert!(std::time::Instant::now() < deadline);
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        let mut fade = Crossfade::new(outgoing, 1.0, RATE, RATE as usize);
        let mut left_channel = Vec::new();
        let mut packets = 0;
        while !fade.finished() && packets < 20 {
            let mut packet = vec![1.0; 2 * 441];
            fade.mix(&mut packet);
            left_channel.extend(packet.iter().step_by(2).copied());
            packets += 1;
        }
        assert!(fade.finished(), "recovery ramp finishes quickly");
        assert!(
            packets >= 3,
            "recovery ramp spans ~30ms (~3 packets of 10ms), got {packets}"
        );
        // First sample must start near 0 (not jump immediately to 1.0), and
        // gains must be monotonically non-decreasing without large jumps.
        assert!(
            left_channel[0] < 0.05,
            "first sample must not jump to 1.0, got {}",
            left_channel[0]
        );
        let last = *left_channel.last().unwrap();
        assert!((last - 1.0).abs() < 1e-6, "ramp reaches 1.0, got {last}");
        for pair in left_channel.windows(2) {
            assert!(
                pair[1] + 1e-9 >= pair[0],
                "ramp must not dip: {} -> {}",
                pair[0],
                pair[1]
            );
            assert!(
                pair[1] - pair[0] < 0.05,
                "no step jump > 0.05 between adjacent samples: {} -> {}",
                pair[0],
                pair[1]
            );
        }
    }
}
