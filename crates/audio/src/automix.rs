//! Automix: beat-matched, phrase-aligned blends between tracks (web:
//! `playback/automix/*`). The web build analysed with Essentia (WASM) and
//! ONNX beat models in a worker. Natively the analysis runs on the decoded
//! PCM as it streams: an onset-strength envelope, its autocorrelation for the
//! tempo, and the envelope's phase for where the beats fall.
//!
//! The plan follows the web engine's rules: a blend of up to `bars` bars,
//! shortened when the beat grid is weak; the incoming track is sped or slowed
//! (at most ±8%) to the outgoing tempo for the blend, then eased back.

/// The envelope's resolution: one value per 512 frames (~10.7 ms at 48 kHz).
pub const HOP: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeatGrid {
    pub bpm: f64,
    /// The time of a beat near the start, in seconds of the analysed audio.
    pub first_beat: f64,
    /// 0..1: how clearly the tempo stood out.
    pub confidence: f64,
}

impl BeatGrid {
    pub fn beat_len(&self) -> f64 {
        60.0 / self.bpm
    }

    /// The next beat at or after `t`.
    pub fn next_beat(&self, t: f64) -> f64 {
        let k = ((t - self.first_beat) / self.beat_len()).ceil();
        self.first_beat + k.max(0.0) * self.beat_len()
    }
}

/// Collects an onset envelope from stereo frames as they're decoded.
#[derive(Clone, Debug)]
pub struct Analyzer {
    rate: u32,
    acc: f32,
    count: usize,
    prev: f32,
    pub envelope: Vec<f32>,
    /// Seconds of audio before the first envelope value.
    pub offset_sec: f64,
}

impl Analyzer {
    pub fn new(rate: u32, offset_sec: f64) -> Self {
        Self { rate, acc: 0.0, count: 0, prev: 0.0, envelope: Vec::new(), offset_sec }
    }

    pub fn push(&mut self, stereo: &[f32]) {
        for f in stereo.chunks_exact(2) {
            let m = (f[0] + f[1]) * 0.5;
            self.acc += m * m;
            self.count += 1;
            if self.count == HOP {
                let energy = (self.acc / HOP as f32).sqrt();
                let log = (1.0 + 100.0 * energy).ln();
                // Half-wave rectified difference: only rises count as onsets.
                self.envelope.push((log - self.prev).max(0.0));
                self.prev = log;
                self.acc = 0.0;
                self.count = 0;
            }
        }
    }

    pub fn seconds(&self) -> f64 {
        self.envelope.len() as f64 * HOP as f64 / self.rate as f64
    }

    pub fn grid(&self) -> Option<BeatGrid> {
        estimate(&self.envelope, self.rate as f64 / HOP as f64).map(|mut g| {
            g.first_beat += self.offset_sec;
            g
        })
    }
}

/// Tempo from an onset envelope sampled at `env_rate` Hz, between 70 and 180 BPM.
pub fn estimate(env: &[f32], env_rate: f64) -> Option<BeatGrid> {
    if env.len() < (env_rate * 6.0) as usize {
        return None;
    }
    let mean = env.iter().sum::<f32>() / env.len() as f32;
    let x: Vec<f32> = env.iter().map(|v| v - mean).collect();
    let lag_min = (env_rate * 60.0 / 180.0).floor() as usize;
    let lag_max = (env_rate * 60.0 / 70.0).ceil() as usize;
    let ac = |lag: usize| -> f32 { x.iter().zip(&x[lag..]).map(|(a, b)| a * b).sum::<f32>() / (x.len() - lag) as f32 };
    let energy = ac(0).max(1e-9);
    let mut best = (0usize, f32::MIN);
    let mut scores = Vec::new();
    for lag in lag_min..=lag_max.min(x.len() / 2) {
        // A tempo whose double also correlates is more likely the beat.
        let s = ac(lag) + 0.5 * if lag * 2 < x.len() { ac(lag * 2) } else { 0.0 };
        scores.push(s);
        if s > best.1 {
            best = (lag, s);
        }
    }
    if best.0 == 0 {
        return None;
    }
    // Parabolic refinement of the peak.
    let i = best.0 - lag_min;
    let refined = if i > 0 && i + 1 < scores.len() {
        let (a, b, c) = (scores[i - 1], scores[i], scores[i + 1]);
        let d = a - 2.0 * b + c;
        if d.abs() > 1e-12 { best.0 as f64 + 0.5 * (a - c) as f64 / d as f64 } else { best.0 as f64 }
    } else {
        best.0 as f64
    };
    let bpm = 60.0 * env_rate / refined;
    let mean_score = scores.iter().sum::<f32>() / scores.len() as f32;
    let confidence = (((best.1 - mean_score) / energy) as f64).clamp(0.0, 1.0);
    // Phase: the offset within one beat where the envelope sums highest.
    // Only the first 8 s: over longer spans a tiny period error drifts the phase.
    let period = refined;
    let horizon = ((env_rate * 8.0) as usize).min(env.len());
    let mut best_phase = (0usize, f32::MIN);
    for phase in 0..(period.ceil() as usize) {
        let mut sum = 0.0;
        let mut k = 0.0;
        while let Some(&v) = env[..horizon].get((phase as f64 + k * period).round() as usize) {
            sum += v;
            k += 1.0;
        }
        if sum > best_phase.1 {
            best_phase = (phase, sum);
        }
    }
    Some(BeatGrid { bpm, first_beat: best_phase.0 as f64 / env_rate, confidence })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlendPlan {
    /// When the blend starts, in the outgoing track's seconds.
    pub start_out: f64,
    /// Where the incoming track starts playing from.
    pub start_in: f64,
    pub length: f64,
    /// Playback rate for the incoming track during the blend.
    pub in_rate: f64,
}

/// Plans a blend. With no usable grids it falls back to a plain crossfade of
/// `fallback_sec` ending at the outgoing track's end.
pub fn plan(out_grid: Option<BeatGrid>, out_duration: f64, in_grid: Option<BeatGrid>, bars: u32, fallback_sec: f64) -> BlendPlan {
    let plain = BlendPlan { start_out: (out_duration - fallback_sec).max(0.0), start_in: 0.0, length: fallback_sec, in_rate: 1.0 };
    let (Some(a), Some(b)) = (out_grid, in_grid) else { return plain };
    if a.confidence < 0.05 || b.confidence < 0.05 {
        return plain;
    }
    // Tempos within ±8% (allowing half/double time) are matched; others crossfade.
    let mut ratio = a.bpm / b.bpm;
    if ratio > 1.5 {
        ratio /= 2.0;
    } else if ratio < 0.67 {
        ratio *= 2.0;
    }
    if !(0.92..=1.08).contains(&ratio) {
        return plain;
    }
    // Weak grids get shorter blends, as the web engine's maximum-not-target rule.
    let strength = a.confidence.min(b.confidence);
    let bars = if strength > 0.3 { bars } else if strength > 0.15 { (bars / 2).max(4) } else { 4 };
    let length = (bars as f64 * 4.0 * a.beat_len()).min(out_duration * 0.4).max(a.beat_len() * 4.0);
    // Start on a bar line of the outgoing track; enter on the incoming track's first beat.
    let mut start_out = a.next_beat(out_duration - length - 0.5);
    let bar = 4.0 * a.beat_len();
    let k = ((start_out - a.first_beat) / bar).floor();
    start_out = (a.first_beat + k * bar).max(0.0);
    BlendPlan { start_out, start_in: b.first_beat.max(0.0), length: length.min(out_duration - start_out), in_rate: ratio }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clicks(bpm: f64, secs: f64, rate: u32, offset: f64) -> Vec<f32> {
        let n = (secs * rate as f64) as usize;
        let mut out = vec![0.0f32; n * 2];
        let period = 60.0 / bpm;
        let mut t = offset;
        while t < secs {
            let i = (t * rate as f64) as usize;
            for j in 0..(rate as usize / 50) {
                if i + j < n {
                    let s = 0.8 * (-(j as f32) / 300.0).exp() * ((j as f32) * 0.3).sin();
                    out[(i + j) * 2] = s;
                    out[(i + j) * 2 + 1] = s;
                }
            }
            t += period;
        }
        out
    }

    #[test]
    fn finds_the_tempo_of_a_click_track() {
        for bpm in [92.0, 120.0, 128.0, 174.0] {
            let mut a = Analyzer::new(48_000, 0.0);
            a.push(&clicks(bpm, 20.0, 48_000, 0.25));
            let g = a.grid().unwrap();
            assert!((g.bpm - bpm).abs() < 1.5, "wanted {bpm}, got {}", g.bpm);
            let phase_err = ((g.first_beat - 0.25) / g.beat_len()).fract().abs();
            assert!(phase_err < 0.1 || phase_err > 0.9, "phase {}", g.first_beat);
        }
    }

    #[test]
    fn plans_matched_blends() {
        let a = BeatGrid { bpm: 120.0, first_beat: 0.1, confidence: 0.5 };
        let b = BeatGrid { bpm: 124.0, first_beat: 0.3, confidence: 0.5 };
        let p = plan(Some(a), 200.0, Some(b), 16, 6.0);
        assert!((p.length - 32.0).abs() < 1e-6);
        assert!((p.in_rate - 120.0 / 124.0).abs() < 1e-9);
        assert!(p.start_out <= 200.0 - 32.0);
        assert!(((p.start_out - 0.1) / 2.0).fract().abs() < 1e-6);
        let far = BeatGrid { bpm: 90.0, ..b };
        assert_eq!(plan(Some(a), 200.0, Some(far), 16, 6.0).in_rate, 1.0);
    }
}
