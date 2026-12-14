//! The signal chain's pieces, all on interleaved stereo f32:
//!
//! - `Equalizer`: RBJ shelves and peaks in 64-bit, gliding gains, automatic headroom.
//! - `Resampler`: cubic (Catmull-Rom) interpolation from the source rate to
//!   the device rate, and varispeed when pitch needn't be kept.
//! - `TimeStretch`: WSOLA, for playback speed with the pitch kept.
//! - `SilenceSkipper`: drops long stretches below −50 dBFS.
//! - fades and a soft limiter.

use std::collections::VecDeque;

pub const CHANNELS: usize = 2;

/// An equal-power curve for crossfades (web: `playback/equalPowerFade.ts`).
pub fn equal_power(t: f32) -> (f32, f32) {
    let t = t.clamp(0.0, 1.0);
    let a = t * std::f32::consts::FRAC_PI_2;
    (a.cos(), a.sin())
}

pub fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Above the knee, a tanh curve: loud material never clips harshly.
#[inline]
pub fn soft_limit(x: f32) -> f32 {
    const KNEE: f32 = 0.9;
    if x.abs() <= KNEE {
        x
    } else {
        let over = (x.abs() - KNEE) / (1.0 - KNEE);
        x.signum() * (KNEE + (1.0 - KNEE) * over.tanh())
    }
}

// ---- Equalizer -------------------------------------------------------------------------
//
// A graphic EQ on the RBJ "Audio EQ Cookbook" filters (the same family as
// Equalizer APO and EasyEffects), built for clean sound rather than speed:
//
// - 64-bit coefficients and state: 32-bit biquads lose precision in the low
//   bands (31 Hz at 48 kHz) and add noise and error there.
// - The lowest and highest bands are shelves (all the bass / all the air,
//   as a graphic EQ's ends are expected to be), the rest are peaks whose
//   bandwidth matches the spacing to their neighbours.
// - Gains glide (about 20 ms) and filter state is kept across changes, so
//   moving a slider or switching presets never clicks.
// - Automatic headroom: when the boosts would take the signal over 0 dBFS,
//   the pre-amp comes down just enough, instead of the limiter distorting it.

#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    LowShelf,
    Peak,
    HighShelf,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Coeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl Coeffs {
    const IDENTITY: Self = Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };

    fn design(shape: Shape, rate: f64, freq: f64, gain_db: f64, q: f64) -> Self {
        if gain_db.abs() < 1e-4 {
            return Self::IDENTITY;
        }
        let a = 10f64.powf(gain_db / 40.0);
        // Kept below Nyquist, where the bilinear transform squeezes everything.
        let w0 = 2.0 * std::f64::consts::PI * (freq / rate).min(0.45);
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * q);
        let (b0, b1, b2, a0, a1, a2) = match shape {
            Shape::Peak => (1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a),
            Shape::LowShelf => {
                let k = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) - (a - 1.0) * cos + k),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                    a * ((a + 1.0) - (a - 1.0) * cos - k),
                    (a + 1.0) + (a - 1.0) * cos + k,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                    (a + 1.0) + (a - 1.0) * cos - k,
                )
            }
            Shape::HighShelf => {
                let k = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) + (a - 1.0) * cos + k),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                    a * ((a + 1.0) + (a - 1.0) * cos - k),
                    (a + 1.0) - (a - 1.0) * cos + k,
                    2.0 * ((a - 1.0) - (a + 1.0) * cos),
                    (a + 1.0) - (a - 1.0) * cos - k,
                )
            }
        };
        Self { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 }
    }

    /// The filter's gain at `freq`, in dB.
    fn response_db(&self, rate: f64, freq: f64) -> f64 {
        let w = 2.0 * std::f64::consts::PI * freq / rate;
        let (s1, c1) = w.sin_cos();
        let (s2, c2) = (2.0 * w).sin_cos();
        // H(e^jw) = (b0 + b1 e^-jw + b2 e^-2jw) / (1 + a1 e^-jw + a2 e^-2jw)
        let (nr, ni) = (self.b0 + self.b1 * c1 + self.b2 * c2, -(self.b1 * s1 + self.b2 * s2));
        let (dr, di) = (1.0 + self.a1 * c1 + self.a2 * c2, -(self.a1 * s1 + self.a2 * s2));
        10.0 * ((nr * nr + ni * ni) / (dr * dr + di * di)).log10()
    }
}

#[derive(Clone, Copy, Debug)]
struct Band {
    shape: Shape,
    freq: f64,
    q: f64,
    gain_db: f64,
    target_db: f64,
    c: Coeffs,
    z: [[f64; 2]; CHANNELS],
}

impl Band {
    #[inline]
    fn run(&mut self, ch: usize, x: f64) -> f64 {
        // Transposed direct form II.
        let c = self.c;
        let z = &mut self.z[ch];
        let y = c.b0 * x + z[0];
        z[0] = c.b1 * x - c.a1 * y + z[1];
        z[1] = c.b2 * x - c.a2 * y;
        // No denormals in the tail of a silence.
        if z[0].abs() < 1e-30 {
            z[0] = 0.0;
        }
        if z[1].abs() < 1e-30 {
            z[1] = 0.0;
        }
        y
    }

    fn flat(&self) -> bool {
        self.gain_db == 0.0 && self.target_db == 0.0
    }
}

/// Frames between steps of the gain glide.
const EQ_BLOCK: usize = 32;
/// The glide's time constant.
const EQ_GLIDE_SECS: f64 = 0.02;

pub struct Equalizer {
    rate: f64,
    bands: Vec<Band>,
    preamp: f64,
    preamp_target: f64,
    /// 0 (bypassed) to 1 (on), glided too, so switching it is click-free.
    mix: f64,
    enabled: bool,
    /// Frames into the current glide block.
    block: usize,
}

impl Equalizer {
    pub fn new(rate: u32) -> Self {
        Self { rate: rate as f64, bands: Vec::new(), preamp: 1.0, preamp_target: 1.0, mix: 0.0, enabled: false, block: 0 }
    }

    /// `gains_db` pairs with `freqs`.
    pub fn configure(&mut self, enabled: bool, freqs: &[f32], gains_db: &[f32], preamp_db: f32) {
        self.enabled = enabled;
        let same = self.bands.len() == freqs.len() && self.bands.iter().zip(freqs).all(|(b, &f)| (b.freq - f as f64).abs() < 1e-6);
        if !same {
            let n = freqs.len();
            self.bands = freqs
                .iter()
                .enumerate()
                .map(|(i, &f)| {
                    let f = f as f64;
                    let shape = if n >= 3 && i == 0 {
                        Shape::LowShelf
                    } else if n >= 3 && i == n - 1 {
                        Shape::HighShelf
                    } else {
                        Shape::Peak
                    };
                    // A peak's bandwidth is the spacing to its neighbours (an
                    // octave gives Q ≈ 1.41); shelves use the Butterworth slope.
                    let q = match shape {
                        Shape::Peak => {
                            let lo = if i > 0 { f / freqs[i - 1] as f64 } else { 2.0 };
                            let hi = if i + 1 < n { freqs[i + 1] as f64 / f } else { 2.0 };
                            let octaves = ((lo * hi).sqrt()).log2().clamp(0.1, 4.0);
                            let k = 2f64.powf(octaves);
                            k.sqrt() / (k - 1.0)
                        }
                        _ => std::f64::consts::FRAC_1_SQRT_2,
                    };
                    Band { shape, freq: f, q, gain_db: 0.0, target_db: 0.0, c: Coeffs::IDENTITY, z: [[0.0; 2]; CHANNELS] }
                })
                .collect();
        }
        for (b, &g) in self.bands.iter_mut().zip(gains_db) {
            b.target_db = g as f64;
        }
        // Headroom: the curve's highest point plus the pre-amp stays at 0 dB.
        let peak = self.peak_db();
        let preamp_db = preamp_db as f64;
        let preamp_db = if preamp_db + peak > 0.0 { -peak } else { preamp_db };
        self.preamp_target = 10f64.powf(preamp_db / 20.0);
    }

    /// The highest point of the target curve, in dB (0 when nothing boosts).
    fn peak_db(&self) -> f64 {
        let targets: Vec<Coeffs> = self.bands.iter().map(|b| Coeffs::design(b.shape, self.rate, b.freq, b.target_db, b.q)).collect();
        let top = (self.rate * 0.45).min(20_000.0);
        (0..=160)
            .map(|i| 20.0 * (top / 20.0).powf(i as f64 / 160.0))
            .map(|f| targets.iter().map(|c| c.response_db(self.rate, f)).sum::<f64>())
            .fold(0.0, f64::max)
    }

    /// One step of the glide towards the targets.
    fn glide(&mut self) {
        let k = 1.0 - (-(EQ_BLOCK as f64) / (self.rate * EQ_GLIDE_SECS)).exp();
        for b in &mut self.bands {
            if b.gain_db == b.target_db {
                continue;
            }
            b.gain_db += (b.target_db - b.gain_db) * k;
            if (b.target_db - b.gain_db).abs() < 0.005 {
                b.gain_db = b.target_db;
            }
            b.c = Coeffs::design(b.shape, self.rate, b.freq, b.gain_db, b.q);
            if b.flat() {
                b.c = Coeffs::IDENTITY;
                b.z = [[0.0; 2]; CHANNELS];
            }
        }
        self.preamp += (self.preamp_target - self.preamp) * k;
        if (self.preamp_target - self.preamp).abs() < 1e-5 {
            self.preamp = self.preamp_target;
        }
        let want = if self.enabled { 1.0 } else { 0.0 };
        self.mix += (want - self.mix) * k;
        if (want - self.mix).abs() < 1e-4 {
            self.mix = want;
        }
    }

    pub fn process(&mut self, frames: &mut [f32]) {
        if !self.enabled && self.mix == 0.0 {
            return;
        }
        for frame in frames.chunks_exact_mut(CHANNELS) {
            if self.block == 0 {
                self.glide();
            }
            self.block = (self.block + 1) % EQ_BLOCK;
            for (ch, s) in frame.iter_mut().enumerate() {
                let dry = *s as f64;
                let mut y = dry * self.preamp;
                for b in &mut self.bands {
                    if !b.flat() {
                        y = b.run(ch, y);
                    }
                }
                *s = (dry + (y - dry) * self.mix) as f32;
            }
        }
    }
}

// ---- Resampler -------------------------------------------------------------------------

/// Streaming cubic resampler. `ratio` = input frames per output frame; it can
/// change at any time (varispeed, Automix tempo matching).
pub struct Resampler {
    history: VecDeque<[f32; CHANNELS]>,
    frac: f64,
}

impl Default for Resampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Resampler {
    pub fn new() -> Self {
        let mut history = VecDeque::with_capacity(4096);
        // Three frames of silence so the first output has its neighbours.
        for _ in 0..3 {
            history.push_back([0.0; CHANNELS]);
        }
        Self { history, frac: 1.0 }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn process(&mut self, input: &[f32], ratio: f64, out: &mut Vec<f32>) {
        for f in input.chunks_exact(CHANNELS) {
            self.history.push_back([f[0], f[1]]);
        }
        if (ratio - 1.0).abs() < 1e-9 && self.frac == 1.0 {
            // Exactly 1:1: pass straight through, keeping the 3-frame lag.
            while self.history.len() > 3 {
                let f = self.history.pop_front().unwrap();
                out.extend_from_slice(&f);
            }
            return;
        }
        while self.frac + 2.0 < self.history.len() as f64 {
            let i = self.frac.floor() as usize;
            let t = (self.frac - i as f64) as f32;
            let (p0, p1, p2, p3) = (self.history[i - 1], self.history[i], self.history[i + 1], self.history[i + 2]);
            for ch in 0..CHANNELS {
                let a = -0.5 * p0[ch] + 1.5 * p1[ch] - 1.5 * p2[ch] + 0.5 * p3[ch];
                let b = p0[ch] - 2.5 * p1[ch] + 2.0 * p2[ch] - 0.5 * p3[ch];
                let c = -0.5 * p0[ch] + 0.5 * p2[ch];
                out.push(((a * t + b) * t + c) * t + p1[ch]);
            }
            self.frac += ratio;
        }
        // Drop what's behind the read head, keeping one frame before it.
        let consumed = (self.frac.floor() as usize).saturating_sub(1);
        for _ in 0..consumed {
            self.history.pop_front();
        }
        self.frac -= consumed as f64;
    }
}

// ---- Time stretch (WSOLA) --------------------------------------------------------------

/// Changes tempo without changing pitch: overlapping Hann windows, each placed
/// where it lines up best (by cross-correlation) with the previous output.
pub struct TimeStretch {
    window: usize,
    synthesis_hop: usize,
    tolerance: usize,
    input: Vec<f32>,
    /// Read head into `input`, in frames, as a float so non-integer hops accumulate.
    read: f64,
    overlap: Vec<f32>,
    hann: Vec<f32>,
}

impl TimeStretch {
    pub fn new(rate: u32) -> Self {
        // ~46 ms windows at 44.1 kHz, scaled for the device rate.
        let window = ((rate as f32 * 0.046) as usize).next_power_of_two().max(1024);
        let synthesis_hop = window / 2;
        let hann = (0..window).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / window as f32).cos()).collect();
        Self { window, synthesis_hop, tolerance: window / 4, input: Vec::new(), read: 0.0, overlap: vec![0.0; synthesis_hop * CHANNELS], hann }
    }

    pub fn reset(&mut self) {
        self.input.clear();
        self.read = 0.0;
        self.overlap.iter_mut().for_each(|s| *s = 0.0);
    }

    fn best_offset(&self, center: usize) -> usize {
        // Compare a decimated, mono version of the candidate's head with the tail we hold.
        let from = center.saturating_sub(self.tolerance);
        let to = center + self.tolerance;
        let mut best = center;
        let mut best_score = f32::MIN;
        let len = self.synthesis_hop;
        for start in (from..=to).step_by(4) {
            if (start + len) * CHANNELS > self.input.len() {
                break;
            }
            let mut score = 0.0;
            for i in (0..len).step_by(8) {
                let a = self.input[(start + i) * CHANNELS] + self.input[(start + i) * CHANNELS + 1];
                let b = self.overlap[i * CHANNELS] + self.overlap[i * CHANNELS + 1];
                score += a * b;
            }
            if score > best_score {
                best_score = score;
                best = start;
            }
        }
        best
    }

    /// `speed` > 1 is faster. Output is appended to `out`.
    pub fn process(&mut self, input: &[f32], speed: f64, out: &mut Vec<f32>) {
        self.input.extend_from_slice(input);
        let analysis_hop = self.synthesis_hop as f64 * speed;
        loop {
            let center = self.read.round() as usize;
            if (center + self.tolerance + self.window) * CHANNELS > self.input.len() {
                break;
            }
            let start = self.best_offset(center);
            let w = self.window;
            let h = self.synthesis_hop;
            for i in 0..w {
                for ch in 0..CHANNELS {
                    let x = self.input[(start + i) * CHANNELS + ch] * self.hann[i];
                    if i < h {
                        out.push(self.overlap[i * CHANNELS + ch] + x);
                    } else {
                        self.overlap[(i - h) * CHANNELS + ch] = x;
                    }
                }
            }
            self.read += analysis_hop;
        }
        // Discard input that no future window can reach.
        let keep_from = (self.read as usize).saturating_sub(self.tolerance);
        if keep_from > 0 {
            self.input.drain(..keep_from * CHANNELS);
            self.read -= keep_from as f64;
        }
    }
}

// ---- Silence skipping ------------------------------------------------------------------

/// Drops silence once it has lasted `min_ms`, keeping a short tail so the cut isn't abrupt.
pub struct SilenceSkipper {
    threshold: f32,
    min_frames: usize,
    run: usize,
    pub skipped_frames: u64,
}

impl SilenceSkipper {
    pub fn new(rate: u32) -> Self {
        Self { threshold: db_to_gain(-50.0), min_frames: rate as usize / 4, run: 0, skipped_frames: 0 }
    }

    pub fn reset(&mut self) {
        self.run = 0;
    }

    pub fn process(&mut self, frames: &[f32], out: &mut Vec<f32>) {
        for f in frames.chunks_exact(CHANNELS) {
            let loud = f.iter().any(|s| s.abs() > self.threshold);
            if loud {
                self.run = 0;
            } else {
                self.run += 1;
                if self.run > self.min_frames {
                    self.skipped_frames += 1;
                    continue;
                }
            }
            out.extend_from_slice(f);
        }
    }
}

/// Down/up-mixes to stereo.
pub fn to_stereo(samples: &[f32], channels: usize, out: &mut Vec<f32>) {
    match channels {
        0 => {}
        1 => samples.iter().for_each(|&s| out.extend_from_slice(&[s, s])),
        2 => out.extend_from_slice(samples),
        n => {
            // Front left/right plus the centre at −3 dB.
            for f in samples.chunks_exact(n) {
                let c = if n >= 3 { f[2] * 0.707 } else { 0.0 };
                out.extend_from_slice(&[f[0] + c, f[1] + c]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, hz: f32, secs: f32) -> Vec<f32> {
        let n = (rate as f32 * secs) as usize;
        (0..n).flat_map(|i| {
            let s = (2.0 * std::f32::consts::PI * hz * i as f32 / rate as f32).sin() * 0.5;
            [s, s]
        }).collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|s| s * s).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    #[test]
    fn fade_is_equal_power() {
        for t in [0.0, 0.25, 0.5, 1.0] {
            let (a, b) = equal_power(t);
            assert!((a * a + b * b - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn resampler_changes_length_by_ratio() {
        let input = sine(44_100, 440.0, 1.0);
        let mut r = Resampler::new();
        let mut out = Vec::new();
        r.process(&input, 44_100.0 / 48_000.0, &mut out);
        let frames = out.len() / 2;
        assert!((frames as i64 - 48_000).abs() < 10, "{frames}");
        assert!((rms(&out) - rms(&input)).abs() < 0.01);
    }

    #[test]
    fn stretch_keeps_level_and_scales_length() {
        let input = sine(48_000, 440.0, 2.0);
        let mut t = TimeStretch::new(48_000);
        let mut out = Vec::new();
        t.process(&input, 2.0, &mut out);
        let frames = out.len() as f64 / 2.0;
        assert!((frames / 48_000.0 - 1.0).abs() < 0.1, "{frames}");
        let mid = &out[out.len() / 4..out.len() * 3 / 4];
        assert!((rms(mid) - rms(&input)).abs() < 0.08, "{} vs {}", rms(mid), rms(&input));
    }

    /// RMS of the second half (after the gain glide has settled).
    fn settled(x: &[f32]) -> f32 {
        rms(&x[x.len() / 2..])
    }

    fn through_eq(freqs: &[f32], gains: &[f32], preamp: f32, hz: f32) -> f32 {
        let mut eq = Equalizer::new(48_000);
        eq.configure(true, freqs, gains, preamp);
        let mut s = sine(48_000, hz, 0.5);
        let before = settled(&s);
        eq.process(&mut s);
        settled(&s) / before
    }

    #[test]
    fn eq_boosts_its_band_only() {
        // +12 dB at 1 kHz: headroom takes 12 dB off everything, so the band
        // stays at its level and the rest comes down by 12 dB (a quarter).
        let at_band = through_eq(&[1000.0], &[12.0], 0.0, 1000.0);
        let far = through_eq(&[1000.0], &[12.0], 0.0, 60.0);
        assert!((at_band - 1.0).abs() < 0.05, "{at_band}");
        assert!((far - 0.25).abs() < 0.03, "{far}");
    }

    #[test]
    fn eq_cuts_without_headroom_change() {
        let at_band = through_eq(&[1000.0], &[-12.0], 0.0, 1000.0);
        let far = through_eq(&[1000.0], &[-12.0], 0.0, 60.0);
        assert!((at_band - 0.25).abs() < 0.03, "{at_band}");
        assert!((far - 1.0).abs() < 0.05, "{far}");
    }

    #[test]
    fn eq_shelves_take_the_ends() {
        let freqs = [31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
        let mut cut_lows = [0.0; 10];
        cut_lows[0] = -12.0;
        // The 31 Hz shelf takes all the deep bass, not just a bump at 31 Hz.
        assert!(through_eq(&freqs, &cut_lows, 0.0, 15.0) < 0.45);
        assert!((through_eq(&freqs, &cut_lows, 0.0, 1000.0) - 1.0).abs() < 0.05);
    }

    #[test]
    fn eq_flat_is_transparent() {
        let freqs = [31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
        for hz in [40.0, 440.0, 5000.0] {
            let g = through_eq(&freqs, &[0.0; 10], 0.0, hz);
            assert!((g - 1.0).abs() < 1e-3, "{hz}: {g}");
        }
    }

    #[test]
    fn eq_changes_glide_without_jumps() {
        let mut eq = Equalizer::new(48_000);
        eq.configure(true, &[1000.0], &[0.0], 0.0);
        let mut s = sine(48_000, 1000.0, 0.2);
        let (a, b) = s.split_at_mut(4_800);
        eq.process(a);
        eq.configure(true, &[1000.0], &[-12.0], 0.0);
        eq.process(b);
        // No sample-to-sample step bigger than the sine's own.
        let max_step = 2.0 * std::f32::consts::PI * 1000.0 / 48_000.0 * 1.05;
        assert!(s.windows(4).step_by(2).all(|w| (w[2] - w[0]).abs() <= max_step), "a click");
    }

    #[test]
    fn silence_is_skipped_after_a_quarter_second() {
        let mut s = SilenceSkipper::new(48_000);
        let mut out = Vec::new();
        s.process(&vec![0.0; 48_000 * 2], &mut out);
        assert_eq!(out.len() / 2, 12_000);
        assert_eq!(s.skipped_frames, 36_000);
    }

    #[test]
    fn limiter_bounds() {
        assert_eq!(soft_limit(0.5), 0.5);
        assert!(soft_limit(4.0) <= 1.0 && soft_limit(-4.0) >= -1.0);
    }
}
