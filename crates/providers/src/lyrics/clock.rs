//! The lyric playhead (web `lyrics/clock.ts`, a port of LyricClock.kt): a
//! clock that runs on its own frames and is *steered* by the player's
//! readings rather than set by them.
//!
//! 1. A reading is dated by when it was taken, not when it was seen.
//! 2. Nothing but an announced jump moves the words backwards.
//! 3. Readings steer, they don't set: the words close the gap to the newest
//!    reading carried forward at the learned rate.
//!
//! All times are milliseconds on one monotonic clock.

use std::collections::VecDeque;

const OUTLIER_MS: f64 = 250.0;
const RATE_SLACK: f64 = 0.2;
const UNSETTLED_RATE_SLACK: f64 = 0.75;
const MAX_REJECTIONS: u32 = 2;
const MIN_RATE_SPAN_MS: f64 = 900.0;
const RATE_WINDOW_MS: f64 = 4000.0;
const HISTORY: usize = 16;
const MIN_PAIR_SPAN_MS: f64 = 300.0;
const PAIR_LEARNING: f64 = 0.5;
const MIN_RATE: f64 = 0.25;
const MAX_RATE: f64 = 4.0;
const CORRECTION_MS: f64 = 600.0;
const MAX_SLEW: f64 = 0.25;
const MAX_SLOW: f64 = 0.5;
const GLIDE_FROM_MS: f64 = 300.0;
const GLIDE_MS: f64 = 260.0;
const GLIDE_MAX_MS: f64 = 2000.0;
const LOST_MS: f64 = 3000.0;

fn smoothstep(f: f64) -> f64 {
    let t = f.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Clone, Debug)]
pub struct LyricClock {
    /// Where the lyrics are drawn, in song milliseconds.
    pub displayed_ms: f64,
    last_now_ms: Option<f64>,
    last_report_ms: f64,
    last_sampled_at_ms: Option<f64>,
    held_at_ms: f64,
    last_discontinuity: Option<u64>,
    jump_pending: bool,
    anchor_at_ms: f64,
    anchor_ms: f64,
    rate: f64,
    history: VecDeque<(f64, f64)>,
    rate_settled: bool,
    suspect: Option<(f64, f64)>,
    rejections: u32,
    glide: Option<(f64, f64)>,
}

impl LyricClock {
    pub fn new(start_ms: f64) -> Self {
        Self {
            displayed_ms: start_ms,
            last_now_ms: None,
            last_report_ms: f64::MIN,
            last_sampled_at_ms: None,
            held_at_ms: f64::NEG_INFINITY,
            last_discontinuity: None,
            jump_pending: false,
            anchor_at_ms: f64::NAN,
            anchor_ms: 0.0,
            rate: 1.0,
            history: VecDeque::new(),
            rate_settled: false,
            suspect: None,
            rejections: 0,
            glide: None,
        }
    }

    /// Forget the run so far: frames stopped arriving, and the next frame starts a new one.
    pub fn restart(&mut self) {
        self.last_now_ms = None;
        self.jump_pending = false;
        self.glide = None;
        self.clear_suspect();
    }

    /// Playback is not moving: settle on `position_ms` outright, as of `now_ms`.
    pub fn hold(&mut self, position_ms: f64, now_ms: f64) {
        self.restart();
        self.displayed_ms = position_ms;
        self.held_at_ms = now_ms;
    }

    /// Advance to the frame at `now_ms` and return where the lyrics should be
    /// drawn. `sampled_at_ms` is when `reported_ms` was taken; `discontinuity`
    /// changes whenever the playhead jumps on purpose (a seek, a new track).
    pub fn frame(&mut self, now_ms: f64, reported_ms: f64, sampled_at_ms: Option<f64>, discontinuity: u64) -> f64 {
        let first_of_run = self.last_now_ms.is_none();
        if Some(discontinuity) != self.last_discontinuity {
            if self.last_discontinuity.is_some() && !first_of_run {
                self.jump_pending = true;
            }
            self.last_discontinuity = Some(discontinuity);
        }
        let is_new = reported_ms != self.last_report_ms || (sampled_at_ms.is_some() && sampled_at_ms != self.last_sampled_at_ms);
        self.last_report_ms = reported_ms;
        self.last_sampled_at_ms = sampled_at_ms;
        if first_of_run {
            self.last_now_ms = Some(now_ms);
            let taken_at = match sampled_at_ms {
                Some(s) if s > self.held_at_ms => s.min(now_ms),
                _ => now_ms,
            };
            self.anchor(taken_at, reported_ms, false);
            self.displayed_ms = self.target_at(now_ms);
            return self.displayed_ms.trunc();
        }
        let dt = (now_ms - self.last_now_ms.unwrap_or(now_ms)).max(0.0);
        self.last_now_ms = Some(now_ms);
        self.advance(now_ms, dt);
        if is_new {
            let taken_at = sampled_at_ms.map(|s| s.min(now_ms)).unwrap_or(now_ms);
            if taken_at >= self.anchor_at_ms || self.jump_pending {
                self.take(now_ms, taken_at, reported_ms);
            }
        }
        self.displayed_ms.trunc()
    }

    fn take(&mut self, now_ms: f64, taken_at: f64, reported_ms: f64) {
        if self.jump_pending {
            self.jump_pending = false;
            self.clear_suspect();
            self.anchor(taken_at, reported_ms, false);
            self.jump_to(now_ms);
            return;
        }
        let elapsed = taken_at - self.anchor_at_ms;
        if (reported_ms - (self.anchor_ms + elapsed * self.rate)).abs() <= self.tolerance(elapsed) {
            self.clear_suspect();
            self.anchor(taken_at, reported_ms, true);
            return;
        }
        let agrees = self.suspect.is_some_and(|(at, ms)| {
            let since = taken_at - at;
            since >= 0.0 && (reported_ms - (ms + since * self.rate)).abs() <= self.tolerance(since)
        });
        self.rejections += 1;
        if agrees {
            let (first_at, first) = self.suspect.unwrap();
            self.clear_suspect();
            self.anchor(first_at, first, false);
            self.anchor(taken_at, reported_ms, true);
        } else if self.rejections > MAX_REJECTIONS {
            self.clear_suspect();
            self.anchor(taken_at, reported_ms, false);
        } else {
            self.suspect = Some((taken_at, reported_ms));
        }
    }

    fn tolerance(&self, elapsed: f64) -> f64 {
        OUTLIER_MS + elapsed.abs() * if self.rate_settled { RATE_SLACK } else { UNSETTLED_RATE_SLACK }
    }

    fn anchor(&mut self, at_ms: f64, position_ms: f64, continues: bool) {
        self.anchor_at_ms = at_ms;
        self.anchor_ms = position_ms;
        if !continues {
            self.history.clear();
        }
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back((at_ms, position_ms));
        self.learn_rate();
    }

    fn learn_rate(&mut self) {
        let newest = self.history.len().saturating_sub(1);
        if newest < 1 {
            return;
        }
        let at = |i: usize| self.history[i].0;
        let ms = |i: usize| self.history[i].1;
        let mut oldest = 0;
        while oldest < newest && at(newest) - at(oldest) > RATE_WINDOW_MS {
            oldest += 1;
        }
        let span = at(newest) - at(oldest);
        if span >= MIN_RATE_SPAN_MS {
            self.rate = ((ms(newest) - ms(oldest)) / span).clamp(MIN_RATE, MAX_RATE);
            self.rate_settled = true;
            return;
        }
        let pair_span = at(newest) - at(newest - 1);
        if !self.rate_settled && pair_span >= MIN_PAIR_SPAN_MS {
            let measured = ((ms(newest) - ms(newest - 1)) / pair_span).clamp(MIN_RATE, MAX_RATE);
            self.rate += (measured - self.rate) * PAIR_LEARNING;
        }
    }

    fn clear_suspect(&mut self) {
        self.suspect = None;
        self.rejections = 0;
    }

    fn advance(&mut self, now_ms: f64, dt: f64) {
        let target = self.target_at(now_ms);
        let step = dt * self.rate;
        let error = target - (self.displayed_ms + step);
        if let Some((start, offset)) = self.glide {
            let progress = (now_ms - start) / GLIDE_MS;
            if progress >= 1.0 {
                self.displayed_ms = target;
                self.glide = None;
            } else {
                self.displayed_ms = target + offset * (1.0 - smoothstep(progress));
            }
        } else if error <= -LOST_MS || error >= LOST_MS {
            self.displayed_ms = target;
        } else if error >= GLIDE_FROM_MS {
            let offset = self.displayed_ms - (target - step);
            self.glide = Some((now_ms - dt, offset));
            self.displayed_ms = target + offset * (1.0 - smoothstep(dt / GLIDE_MS));
        } else {
            let closing = error * (dt / (dt + CORRECTION_MS));
            self.displayed_ms += step + closing.clamp(-MAX_SLOW * step, MAX_SLEW * step);
        }
    }

    fn jump_to(&mut self, now_ms: f64) {
        let offset = self.displayed_ms - self.target_at(now_ms);
        if offset.abs() > GLIDE_MAX_MS {
            self.displayed_ms = self.target_at(now_ms);
            self.glide = None;
        } else {
            self.glide = Some((now_ms, offset));
        }
    }

    fn target_at(&self, at_ms: f64) -> f64 {
        self.anchor_ms + (at_ms - self.anchor_at_ms) * self.rate
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_smoothly_between_coarse_readings() {
        let mut c = LyricClock::new(0.0);
        // Readings every 250 ms, frames every 16 ms.
        let mut last = c.frame(0.0, 10_000.0, Some(0.0), 1);
        let mut now: f64 = 0.0;
        while now < 3000.0 {
            now += 16.0;
            let reported = 10_000.0 + (now / 250.0).floor() * 250.0;
            let at = (now / 250.0).floor() * 250.0;
            let shown = c.frame(now, reported, Some(at), 1);
            assert!(shown >= last, "never backwards: {shown} < {last}");
            last = shown;
        }
        assert!((last - 13_000.0).abs() < 300.0, "{last}");
    }

    #[test]
    fn seeks_jump() {
        let mut c = LyricClock::new(0.0);
        c.frame(0.0, 1000.0, Some(0.0), 1);
        c.frame(16.0, 1016.0, Some(16.0), 1);
        let shown = c.frame(32.0, 60_000.0, Some(32.0), 2);
        let shown = (0..30).fold(shown, |_, i| c.frame(48.0 + i as f64 * 16.0, 60_000.0 + 16.0 * (i + 1) as f64, Some(48.0 + i as f64 * 16.0), 2));
        assert!(shown > 59_000.0, "{shown}");
    }
}
