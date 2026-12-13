//! When a play counts as a scrobble (phone: `ScrobbleManager.kt`): tracks
//! under 30 s never do; otherwise once the listener has heard half the song or
//! four minutes, whichever comes first. Paused time doesn't count.

use crate::settings::ScrobbleSettings;

#[derive(Clone, Debug, Default)]
pub struct ScrobbleClock {
    track_key: Option<String>,
    /// How long must be heard, in ms: `None` until the length is known,
    /// `Some(None)` when the track is too short to count.
    threshold_ms: Option<Option<u64>>,
    /// Heard so far, in ms, not counting the stretch running now.
    heard_ms: u64,
    /// When the current listening stretch began (ms), while playing.
    running_since: Option<u64>,
    /// When the play began (ms since the epoch): the scrobble's timestamp.
    started_at_ms: u64,
    done: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrobbleEvent {
    /// A new track started: send "now playing".
    NowPlaying,
    /// The threshold was reached: scrobble, with the moment the track started (epoch s).
    Scrobble,
}

impl ScrobbleClock {
    pub fn threshold_ms(settings: &ScrobbleSettings, duration_sec: u32) -> Option<u64> {
        if duration_sec < settings.min_track_sec {
            return None;
        }
        let by_percent = (duration_sec as f64 * 1000.0 * settings.percent as f64).round() as u64;
        Some(by_percent.min(settings.max_delay_sec as u64 * 1000))
    }

    /// A track began playing at `now_ms`. `duration_sec` 0 means not known yet:
    /// give it with `set_duration` once the stream knows.
    pub fn start(&mut self, settings: &ScrobbleSettings, key: &str, duration_sec: u32, now_ms: u64) -> Option<ScrobbleEvent> {
        if self.track_key.as_deref() == Some(key) {
            self.resume(now_ms);
            return None;
        }
        *self = Self {
            track_key: Some(key.to_string()),
            threshold_ms: (duration_sec > 0).then(|| Self::threshold_ms(settings, duration_sec)),
            heard_ms: 0,
            running_since: Some(now_ms),
            started_at_ms: now_ms,
            done: false,
        };
        Some(ScrobbleEvent::NowPlaying)
    }

    /// The track's length, once known (a no-op if it already was).
    pub fn set_duration(&mut self, settings: &ScrobbleSettings, duration_sec: u32) {
        if self.track_key.is_some() && self.threshold_ms.is_none() && duration_sec > 0 {
            self.threshold_ms = Some(Self::threshold_ms(settings, duration_sec));
        }
    }

    /// The queue entry being timed.
    pub fn key(&self) -> Option<&str> {
        self.track_key.as_deref()
    }

    pub fn needs_duration(&self) -> bool {
        self.track_key.is_some() && self.threshold_ms.is_none()
    }

    pub fn pause(&mut self, now_ms: u64) {
        if let Some(since) = self.running_since.take() {
            self.heard_ms += now_ms.saturating_sub(since);
        }
    }

    pub fn resume(&mut self, now_ms: u64) {
        if self.running_since.is_none() {
            self.running_since = Some(now_ms);
        }
    }

    fn heard(&self, now_ms: u64) -> u64 {
        self.heard_ms + self.running_since.map_or(0, |since| now_ms.saturating_sub(since))
    }

    /// Call often while playing; returns Scrobble exactly once per play.
    pub fn poll(&mut self, now_ms: u64) -> Option<ScrobbleEvent> {
        let threshold = self.threshold_ms??;
        if !self.done && self.heard(now_ms) >= threshold {
            self.done = true;
            return Some(ScrobbleEvent::Scrobble);
        }
        None
    }

    /// The play is over (the next track started, or the queue ended): whether
    /// it earned a scrobble that hasn't gone out yet. Clears the clock.
    pub fn finish(&mut self, now_ms: u64) -> Option<ScrobbleEvent> {
        let due = self.poll(now_ms);
        *self = Self::default();
        due
    }

    pub fn stop(&mut self) {
        *self = Self::default();
    }

    /// When the play began, in seconds since the epoch.
    pub fn started_at_secs(&self) -> i64 {
        (self.started_at_ms / 1000) as i64
    }
}

/// "Artist A, Artist B & C" → "Artist A" (ScrobbleManager.primaryArtist).
pub fn primary_artist(artist: &str) -> &str {
    let cut = [" & ", ", ", " feat. ", " ft. ", " x ", " × "]
        .iter()
        .filter_map(|sep| artist.find(sep))
        .min()
        .unwrap_or(artist.len());
    artist[..cut].trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_or_four_minutes() {
        let s = ScrobbleSettings::default();
        assert_eq!(ScrobbleClock::threshold_ms(&s, 20), None);
        assert_eq!(ScrobbleClock::threshold_ms(&s, 200), Some(100_000));
        assert_eq!(ScrobbleClock::threshold_ms(&s, 900), Some(240_000));
    }

    #[test]
    fn paused_time_does_not_count() {
        let s = ScrobbleSettings::default();
        let mut c = ScrobbleClock::default();
        assert_eq!(c.start(&s, "a", 100, 0), Some(ScrobbleEvent::NowPlaying));
        c.pause(30_000);
        assert_eq!(c.poll(90_000), None);
        c.resume(90_000);
        assert_eq!(c.poll(100_000), None);
        assert_eq!(c.poll(110_000), Some(ScrobbleEvent::Scrobble));
        assert_eq!(c.poll(120_000), None);
    }

    #[test]
    fn a_length_learnt_late_still_counts() {
        let s = ScrobbleSettings::default();
        let mut c = ScrobbleClock::default();
        c.start(&s, "a", 0, 0);
        assert!(c.needs_duration());
        assert_eq!(c.poll(200_000), None);
        c.set_duration(&s, 200);
        assert_eq!(c.poll(200_000), Some(ScrobbleEvent::Scrobble));
    }

    #[test]
    fn a_skip_after_the_threshold_still_scrobbles() {
        let s = ScrobbleSettings::default();
        let mut c = ScrobbleClock::default();
        c.start(&s, "a", 200, 0);
        // The tick never polled (window asleep): the switch catches it.
        assert_eq!(c.finish(150_000), Some(ScrobbleEvent::Scrobble));
        c.start(&s, "b", 200, 150_000);
        assert_eq!(c.finish(160_000), None);
    }

    #[test]
    fn primary() {
        assert_eq!(primary_artist("Daft Punk & Pharrell"), "Daft Punk");
        assert_eq!(primary_artist("A, B & C"), "A");
        assert_eq!(primary_artist("Solo"), "Solo");
    }
}
