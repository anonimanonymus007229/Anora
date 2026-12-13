//! The signal chain's pieces, all on interleaved stereo f32:
//!
//! - `Equalizer`: ten RBJ peaking biquads plus a pre-amp.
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

#[derive(Clone, Copy, Debug, Default)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z: [[f32; 2]; CHANNELS],
}

impl Biquad {
    fn peaking(rate: f32, freq: f32, gain_db: f32, q: f32) -> Self {
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = 2.0 * std::f32::consts::PI * (freq / rate).min(0.49);
        let alpha = w0.sin() / (2.0 * q);
        let cos = w0.cos();
        let a0 = 1.0 + alpha / a;
        Self {
            b0: (1.0 + alpha * a) / a0,
            b1: (-2.0 * cos) / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: (-2.0 * cos) / a0,
            a2: (1.0 - alpha / a) / a0,
            z: [[0.0; 2]; CHANNELS],
        }
    }

    #[inline]
    fn run(&mut self, ch: usize, x: f32) -> f32 {
        // Transposed direct form II.
        let z = &mut self.z[ch];
        let y = self.b0 * x + z[0];
        z[0] = self.b1 * x - self.a1 * y + z[1];
        z[1] = self.b2 * x - self.a2 * y;
        y
    }
}

pub struct Equalizer {
    rate: f32,
    bands: Vec<Biquad>,
    preamp: f32,
    enabled: bool,
}

impl Equalizer {
    pub fn new(rate: u32) -> Self {
        Self { rate: rate as f32, bands: Vec::new(), preamp: 1.0, enabled: false }
    }

    /// `gains_db` pairs with `freqs`; a flat band is skipped entirely.
    pub fn configure(&mut self, enabled: bool, freqs: &[f32], gains_db: &[f32], preamp_db: f32) {
        self.enabled = enabled;
        self.preamp = db_to_gain(preamp_db);
        // Q of ~1.4 gives octave-wide bands that sum smoothly.
        self.bands = freqs
            .iter()
            .zip(gains_db)
            .filter(|(_, g)| g.abs() > 0.05)
            .map(|(&f, &g)| Biquad::peaking(self.rate, f, g, 1.41))
            .collect();
    }

    pub fn process(&mut self, frames: &mut [f32]) {
        if !self.enabled {
            return;
        }
        for frame in frames.chunks_exact_mut(CHANNELS) {
            for (ch, s) in frame.iter_mut().enumerate() {
                let mut x = *s * self.preamp;
                for b in &mut self.bands {
                    x = b.run(ch, x);
                }
                *s = x;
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

    #[test]
    fn eq_boosts_its_band_only() {
        let mut eq = Equalizer::new(48_000);
        eq.configure(true, &[1000.0], &[12.0], 0.0);
        let mut at_band = sine(48_000, 1000.0, 0.5);
        let mut far = sine(48_000, 60.0, 0.5);
        let (before_band, before_far) = (rms(&at_band), rms(&far));
        eq.process(&mut at_band);
        let mut eq2 = Equalizer::new(48_000);
        eq2.configure(true, &[1000.0], &[12.0], 0.0);
        eq2.process(&mut far);
        assert!(rms(&at_band) / before_band > 3.0);
        assert!((rms(&far) / before_far - 1.0).abs() < 0.1);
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
