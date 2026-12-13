//! The sleep timer (web: `playback/sleepTimer.ts`, phone: `SleepTimer.kt`):
//! pause after so many minutes, or at the end of the playing song, optionally
//! fading the last 30 seconds out on an equal-power curve.
//!
//! Time is passed in, so the rules are testable; the UI ticks it every 250 ms.

pub const SLEEP_FADE_MS: u64 = 30_000;
pub const SLEEP_PRESETS: [u32; 5] = [5, 15, 30, 45, 60];
pub const CUSTOM_MIN: u32 = 5;
pub const CUSTOM_MAX: u32 = 240;
pub const CUSTOM_STEP: u32 = 5;

pub fn clamp_custom(minutes: u32) -> u32 {
    let stepped = ((minutes as f32 / CUSTOM_STEP as f32).round() as u32) * CUSTOM_STEP;
    stepped.clamp(CUSTOM_MIN, CUSTOM_MAX)
}

/// An equal-power curve: the fade sounds even rather than dropping away at the end.
pub fn fade_gain(remaining_ms: i64) -> f32 {
    if remaining_ms >= SLEEP_FADE_MS as i64 {
        return 1.0;
    }
    ((remaining_ms.max(0) as f32 / SLEEP_FADE_MS as f32) * std::f32::consts::FRAC_PI_2).sin()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SleepTimer {
    /// When the timer pauses playback (epoch ms).
    pub ends_at_ms: Option<u64>,
    /// Pausing at the end of the playing song instead.
    pub after_track: bool,
    pub fade_out: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SleepTick {
    /// Nothing set.
    Idle,
    /// Keep playing at this gain (1.0 outside the fade).
    Gain(f32),
    /// Time's up: pause now and clear the timer.
    Pause,
}

impl SleepTimer {
    pub fn start_minutes(&mut self, now_ms: u64, minutes: u32) {
        self.ends_at_ms = Some(now_ms + minutes as u64 * 60_000);
        self.after_track = false;
    }

    pub fn start_after_track(&mut self) {
        self.ends_at_ms = None;
        self.after_track = true;
    }

    pub fn cancel(&mut self) {
        self.ends_at_ms = None;
        self.after_track = false;
    }

    pub fn is_active(&self) -> bool {
        self.ends_at_ms.is_some() || self.after_track
    }

    pub fn remaining_ms(&self, now_ms: u64) -> Option<u64> {
        self.ends_at_ms.map(|end| end.saturating_sub(now_ms))
    }

    /// `track_remaining_ms` is the playing song's time left, for the end-of-track mode.
    pub fn tick(&mut self, now_ms: u64, track_remaining_ms: Option<i64>) -> SleepTick {
        if let Some(end) = self.ends_at_ms {
            let remaining = end as i64 - now_ms as i64;
            if remaining <= 0 {
                self.cancel();
                return SleepTick::Pause;
            }
            return SleepTick::Gain(if self.fade_out { fade_gain(remaining) } else { 1.0 });
        }
        if self.after_track {
            return match track_remaining_ms {
                Some(left) if self.fade_out => SleepTick::Gain(fade_gain(left)),
                _ => SleepTick::Gain(1.0),
            };
        }
        SleepTick::Idle
    }

    /// The end-of-track mode fires when the song finishes rather than on a tick.
    pub fn on_track_ended(&mut self) -> bool {
        if self.after_track {
            self.cancel();
            return true;
        }
        false
    }

    /// "29:41" for the menu's countdown.
    pub fn label(&self, now_ms: u64) -> Option<String> {
        if self.after_track {
            return Some("End of Track".into());
        }
        self.remaining_ms(now_ms).map(|ms| {
            let s = ms.div_ceil(1000);
            if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_steps() {
        assert_eq!(clamp_custom(1), 5);
        assert_eq!(clamp_custom(92), 90);
        assert_eq!(clamp_custom(999), 240);
    }

    #[test]
    fn fades_then_pauses() {
        let mut t = SleepTimer { fade_out: true, ..Default::default() };
        t.start_minutes(0, 1);
        assert_eq!(t.tick(10_000, None), SleepTick::Gain(1.0));
        match t.tick(45_000, None) {
            SleepTick::Gain(g) => assert!(g > 0.0 && g < 1.0),
            other => panic!("{other:?}"),
        }
        assert_eq!(t.tick(60_000, None), SleepTick::Pause);
        assert!(!t.is_active());
        assert_eq!(t.tick(61_000, None), SleepTick::Idle);
    }

    #[test]
    fn end_of_track() {
        let mut t = SleepTimer { fade_out: false, ..Default::default() };
        t.start_after_track();
        assert_eq!(t.tick(0, Some(5_000)), SleepTick::Gain(1.0));
        assert!(t.on_track_ended());
        assert!(!t.is_active());
    }

    #[test]
    fn label() {
        let mut t = SleepTimer::default();
        t.start_minutes(0, 30);
        assert_eq!(t.label(1).as_deref(), Some("30:00"));
    }
}
