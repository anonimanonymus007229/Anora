//! The player's state machine (web: `state/player.ts`) minus the audio: the
//! queue, the playing index, status, shuffle bookkeeping, and the decisions
//! (what plays next, what Back does, when AutoPlay needs topping up). The UI
//! layer carries out the decisions on the audio engine and the network.

use std::collections::{HashMap, HashSet};

use model::{StreamStats, Track};
use serde::{Deserialize, Serialize};

use crate::queue::{self, QueueEntry, QueueSource, SourceType, Tier};
use crate::rng::Rng;
use crate::settings::RepeatMode;

/// How many AutoPlay tracks wait after the playing one (Autoplay.MAX_QUEUED_AUTOPLAY).
pub const MAX_QUEUED_AUTOPLAY: usize = 10;
/// How many songs "Start radio" queues.
pub const RADIO_LENGTH: usize = 25;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayerStatus {
    #[default]
    Idle,
    Loading,
    Playing,
    Paused,
    Buffering,
    Error,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NowPlaying {
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub artwork_url: Option<String>,
    pub duration_sec: f64,
    pub stats: Option<StreamStats>,
}

impl NowPlaying {
    pub fn from_track(track: &Track) -> Self {
        Self {
            video_id: track.video_id.clone(),
            title: track.title.clone(),
            artist: track.artist_line(),
            album: track.album.as_ref().map(|a| a.name.clone()),
            artwork_url: track.thumbnail.clone(),
            duration_sec: track.duration_sec.unwrap_or(0) as f64,
            stats: None,
        }
    }
}

/// What happens after the playing track, decided without doing it.
#[derive(Clone, Debug, PartialEq)]
pub enum NextPlan {
    RepeatOne,
    /// Start this index (the queue may have been rebuilt, e.g. repeat-all wrapping).
    Index(usize),
    /// Nothing left; AutoPlay may still find more.
    End,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BackPlan {
    /// Past 10 s, or nothing before: restart the song.
    Restart,
    Index(usize),
}

#[derive(Debug)]
pub struct PlayerState {
    pub queue: Vec<QueueEntry>,
    /// -1 when nothing is loaded.
    pub index: isize,
    pub status: PlayerStatus,
    pub error: Option<String>,
    pub now_playing: Option<NowPlaying>,
    pub position_sec: f64,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub autoplay: bool,
    /// The upcoming order before shuffle, by entry id, so un-shuffling restores it.
    canonical: Option<HashMap<String, usize>>,
    /// Seeds whose radio gave nothing new.
    exhausted_seeds: HashSet<String>,
    /// The last seed asked, so one track isn't asked twice.
    autoplay_seed: Option<String>,
    rng: Rng,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self {
            queue: Vec::new(),
            index: -1,
            status: PlayerStatus::Idle,
            error: None,
            now_playing: None,
            position_sec: 0.0,
            shuffle: false,
            repeat: RepeatMode::Off,
            autoplay: true,
            canonical: None,
            exhausted_seeds: HashSet::new(),
            autoplay_seed: None,
            rng: Rng::from_time(),
        }
    }
}

impl PlayerState {
    pub fn current(&self) -> Option<&QueueEntry> {
        usize::try_from(self.index).ok().and_then(|i| self.queue.get(i))
    }

    pub fn upcoming(&self) -> &[QueueEntry] {
        let from = (self.index + 1).max(0) as usize;
        self.queue.get(from..).unwrap_or(&[])
    }

    pub fn next_track(&self) -> Option<&Track> {
        match self.plan_next(true) {
            NextPlan::Index(i) if self.repeat == RepeatMode::Off || (i as isize) > self.index => self.queue.get(i).map(|e| &e.track),
            _ => None,
        }
    }

    fn tiers(&self) -> Vec<Tier> {
        self.queue.iter().map(|e| e.tier).collect()
    }

    /// Plays `tracks` as the context (an album, a playlist), from `start`.
    /// Returns the index to start.
    pub fn play_tracks(&mut self, tracks: &[Track], start: usize, source: QueueSource) -> Option<usize> {
        let playable: Vec<Track> = tracks.to_vec();
        if playable.is_empty() {
            return None;
        }
        let (mut timeline, mut at) = queue::build_context_queue(&self.queue, self.index, &playable, start, &source);
        self.canonical = None;
        if self.shuffle {
            self.canonical = Some(positions(&timeline));
            timeline = queue::shuffled_starting_order(&timeline, at, &mut self.rng);
            at = 0;
        }
        self.queue = timeline;
        self.autoplay_seed = None;
        Some(at)
    }

    /// One song on its own (search, home); AutoPlay carries on after it.
    pub fn play_track(&mut self, track: Track, source: QueueSource) -> usize {
        self.canonical = None;
        self.queue = queue::build_one_off_queue(&self.queue, self.index, track, &source);
        self.autoplay_seed = None;
        0
    }

    /// "Start radio": returns true when the song is already playing and only the
    /// rest of the queue is replaced; false when it must be started at index 0.
    pub fn start_radio(&mut self, track: &Track) -> bool {
        let playing = self.current().map(|e| e.track.video_id == track.video_id).unwrap_or(false);
        if playing {
            self.queue.truncate(self.index as usize + 1);
        } else {
            let source = radio_source(track);
            self.canonical = None;
            self.queue = vec![queue::as_entry(track.clone(), Tier::Context, Some(source))];
        }
        self.exhausted_seeds.remove(&track.video_id);
        playing
    }

    /// Appends the station once it arrives, if the seed is still the playing song.
    pub fn append_radio(&mut self, seed: &Track, candidates: Vec<Track>, tier: Tier) -> usize {
        if self.current().map(|e| e.track.video_id != seed.video_id).unwrap_or(true) {
            return 0;
        }
        let wanted = match tier {
            Tier::Autoplay => MAX_QUEUED_AUTOPLAY.saturating_sub(self.upcoming().iter().filter(|e| e.tier == Tier::Autoplay).count()),
            _ => RADIO_LENGTH,
        };
        let existing: Vec<Track> = self.queue.iter().map(|e| e.track.clone()).collect();
        let extra = extend_station(&existing, candidates, wanted);
        if extra.is_empty() {
            self.exhausted_seeds.insert(seed.video_id.clone());
            return 0;
        }
        let source = radio_source(seed);
        let n = extra.len();
        self.queue.extend(extra.into_iter().map(|t| queue::as_entry(t, tier, Some(source.clone()))));
        n
    }

    /// The seed AutoPlay should ask for, or `None` when no top-up is needed.
    pub fn autoplay_seed_needed(&mut self, force: bool) -> Option<Track> {
        if !self.autoplay || self.repeat != RepeatMode::Off || self.index < 0 {
            return None;
        }
        let queued = self.upcoming().iter().filter(|e| e.tier == Tier::Autoplay).count();
        if queued >= MAX_QUEUED_AUTOPLAY {
            return None;
        }
        let seedable = |id: &str, exhausted: &HashSet<String>| !exhausted.contains(id) && !id.starts_with("local:") && !id.starts_with("src:");
        let mut seed = self.current().map(|e| e.track.clone())?;
        if !seedable(&seed.video_id, &self.exhausted_seeds) {
            seed = self.queue[..self.index as usize]
                .iter()
                .rev()
                .find(|e| seedable(&e.track.video_id, &self.exhausted_seeds))?
                .track
                .clone();
        }
        if !force && self.autoplay_seed.as_deref() == Some(seed.video_id.as_str()) {
            return None;
        }
        self.autoplay_seed = Some(seed.video_id.clone());
        Some(seed)
    }

    pub fn insert_user(&mut self, tracks: &[Track], source: Option<QueueSource>, is_next: bool) {
        let at = queue::user_queue_insertion_index(&self.queue, self.index, is_next);
        let entries: Vec<QueueEntry> = tracks.iter().map(|t| queue::as_entry(t.clone(), Tier::User, source.clone())).collect();
        self.queue.splice(at..at, entries);
    }

    /// A song dropped into Up Next before queue index `at` (clamped to after
    /// the current song). It joins the section it lands in: next to a hand-
    /// queued song it is hand-queued too, otherwise it takes the following
    /// row's section (or the one before, at the end). Returns its entry id.
    pub fn insert_at(&mut self, at: usize, track: Track) -> String {
        let first = (self.index + 1).max(0) as usize;
        let at = at.clamp(first, self.queue.len());
        let prev = (at > first).then(|| &self.queue[at - 1]);
        let next = self.queue.get(at);
        let user = prev.is_some_and(|e| e.tier == Tier::User) || next.is_some_and(|e| e.tier == Tier::User);
        let (tier, source) = match next.or(prev) {
            Some(n) if !user => (n.tier, n.source.clone()),
            _ => (Tier::User, None),
        };
        let entry = queue::as_entry(track, tier, source);
        let id = entry.entry_id.clone();
        self.queue.insert(at, entry);
        id
    }

    /// Tapping a row in Up Next; returns the index to start.
    pub fn jump_to(&mut self, target: usize) -> Option<usize> {
        if target as isize == self.index {
            return None;
        }
        let (timeline, index) = queue::apply_jump(&self.queue, self.index, target)?;
        self.queue = timeline;
        Some(index)
    }

    pub fn remove_at(&mut self, at: usize) {
        if at as isize == self.index || at >= self.queue.len() {
            return;
        }
        self.queue.remove(at);
        if (at as isize) < self.index {
            self.index -= 1;
        }
    }

    /// Moves an upcoming row; both indices are after the playing one.
    pub fn move_entry(&mut self, from: usize, to: usize) {
        let i = self.index;
        if from as isize <= i || to as isize <= i || from >= self.queue.len() || to >= self.queue.len() || from == to {
            return;
        }
        let entry = self.queue.remove(from);
        self.queue.insert(to, entry);
    }

    /// "Clear": the upcoming hand-queued tracks; the context and AutoPlay stay.
    pub fn clear_up_next(&mut self) {
        let drop: HashSet<usize> = queue::upcoming_user_queue_indices(&self.tiers(), self.index).into_iter().collect();
        self.queue = std::mem::take(&mut self.queue).into_iter().enumerate().filter(|(i, _)| !drop.contains(i)).map(|(_, e)| e).collect();
    }

    pub fn plan_next(&self, auto: bool) -> NextPlan {
        if auto && self.repeat == RepeatMode::One {
            return NextPlan::RepeatOne;
        }
        let next = (self.index + 1) as usize;
        if next < self.queue.len() {
            return NextPlan::Index(next);
        }
        if self.repeat != RepeatMode::Off && !self.queue.is_empty() {
            return NextPlan::Index(0);
        }
        NextPlan::End
    }

    /// Carries out a wrap-around for repeat-all: the hand-queued tracks have had their turn.
    pub fn apply_next(&mut self, plan: &NextPlan) -> Option<usize> {
        match plan {
            NextPlan::Index(0) if self.index >= 0 && self.queue.len() > 1 && (self.index as usize) + 1 >= self.queue.len() => {
                let idx = self.index;
                let played: HashSet<usize> = queue::played_user_queue_indices(&self.tiers(), idx).into_iter().collect();
                let kept: Vec<QueueEntry> = std::mem::take(&mut self.queue)
                    .into_iter()
                    .enumerate()
                    .filter(|(i, e)| !played.contains(i) && (e.tier != Tier::User || (*i as isize) > idx))
                    .map(|(_, e)| e)
                    .collect();
                self.queue = kept;
                (!self.queue.is_empty()).then_some(0)
            }
            NextPlan::Index(i) => Some(*i),
            _ => None,
        }
    }

    pub fn plan_back(&self, position_sec: f64) -> BackPlan {
        if position_sec > queue::BACK_RESTARTS_AFTER_SEC {
            return BackPlan::Restart;
        }
        if self.index > 0 {
            return BackPlan::Index(self.index as usize - 1);
        }
        if self.repeat == RepeatMode::All && self.queue.len() > 1 {
            return BackPlan::Index(self.queue.len() - 1);
        }
        BackPlan::Restart
    }

    /// Marks `index` as the playing entry and prunes played hand-queued tracks.
    pub fn started(&mut self, index: usize) {
        self.index = index as isize;
        if let Some(entry) = self.queue.get(index) {
            let previous_stats = self.now_playing.as_ref().filter(|n| n.video_id == entry.track.video_id).and_then(|n| n.stats.clone());
            let mut np = NowPlaying::from_track(&entry.track);
            np.stats = previous_stats;
            self.now_playing = Some(np);
        }
        self.position_sec = 0.0;
        self.error = None;
        let played: Vec<usize> = queue::played_user_queue_indices(&self.tiers(), self.index);
        if !played.is_empty() {
            let set: HashSet<usize> = played.iter().copied().collect();
            let before = played.iter().filter(|&&i| (i as isize) < self.index).count() as isize;
            self.queue = std::mem::take(&mut self.queue).into_iter().enumerate().filter(|(i, _)| !set.contains(i)).map(|(_, e)| e).collect();
            self.index -= before;
        }
    }

    pub fn toggle_shuffle(&mut self) {
        let head_len = (self.index + 1).max(0) as usize;
        let upcoming: Vec<QueueEntry> = self.queue.split_off(head_len.min(self.queue.len()));
        let tiers: Vec<Tier> = upcoming.iter().map(|e| e.tier).collect();
        if !self.shuffle {
            let mut whole = self.queue.clone();
            whole.extend(upcoming.iter().cloned());
            self.canonical = Some(positions(&whole));
            let order = queue::shuffled_upcoming_order(&tiers, &mut self.rng);
            self.queue.extend(order.into_iter().map(|i| upcoming[i].clone()));
            self.shuffle = true;
        } else {
            let known = self.canonical.take().unwrap_or_default();
            let n = upcoming.len();
            let mut restored: Vec<(usize, usize)> = upcoming
                .iter()
                .enumerate()
                .map(|(i, e)| (i, known.get(&e.entry_id).copied().unwrap_or(usize::MAX - n + i)))
                .collect();
            restored.sort_by_key(|&(_, at)| at);
            let restored: Vec<usize> = restored.into_iter().map(|(i, _)| i).collect();
            let order = queue::sectioned_order(&restored, &tiers);
            self.queue.extend(order.into_iter().map(|i| upcoming[i].clone()));
            self.shuffle = false;
        }
    }

    pub fn cycle_repeat(&mut self) {
        self.repeat = self.repeat.cycled();
    }

    /// Turning AutoPlay off takes the radio out of what's to come.
    pub fn set_autoplay(&mut self, on: bool) {
        self.autoplay = on;
        if !on {
            let idx = self.index;
            self.queue = std::mem::take(&mut self.queue)
                .into_iter()
                .enumerate()
                .filter(|(i, e)| (*i as isize) <= idx || e.tier != Tier::Autoplay)
                .map(|(_, e)| e)
                .collect();
        } else {
            self.autoplay_seed = None;
        }
    }

    pub fn autoplay_section_start(&self) -> usize {
        queue::autoplay_section_start(&self.tiers(), self.index)
    }
}

fn positions(queue: &[QueueEntry]) -> HashMap<String, usize> {
    queue.iter().enumerate().map(|(i, e)| (e.entry_id.clone(), i)).collect()
}

pub fn radio_source(track: &Track) -> QueueSource {
    QueueSource { title: format!("{} Radio", track.title), kind: SourceType::Radio, id: Some(format!("RDAMVM{}", track.video_id)) }
}

fn identity(track: &Track) -> String {
    format!("{}|{}", track.title.to_lowercase().trim(), track.artist_line().to_lowercase())
}

/// The new tracks a station adds (web: `queue/builder.ts` extendStation): no
/// song already queued, by id or by title and artist, and nothing unplayable.
pub fn extend_station(existing: &[Track], candidates: Vec<Track>, wanted: usize) -> Vec<Track> {
    let mut ids: HashSet<String> = existing.iter().map(|t| t.video_id.clone()).collect();
    let mut names: HashSet<String> = existing.iter().map(identity).collect();
    let mut out = Vec::new();
    for track in candidates {
        if out.len() >= wanted {
            break;
        }
        if !track.playable() || !ids.insert(track.video_id.clone()) || !names.insert(identity(&track)) {
            continue;
        }
        out.push(track);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::ArtistRef;

    fn track(id: &str) -> Track {
        Track {
            video_id: id.into(),
            title: format!("Song {id}"),
            artists: vec![ArtistRef { name: "Artist".into(), id: None }],
            album: None,
            duration_sec: Some(200),
            explicit: false,
            thumbnail: None,
            index: None,
            plays: None,
            unavailable: None,
            local_path: None,
            video: None,
        }
    }

    fn album() -> QueueSource {
        QueueSource { title: "Album".into(), kind: SourceType::Album, id: None }
    }

    #[test]
    fn dropping_a_song_into_up_next() {
        let mut p = PlayerState::default();
        p.queue = ["a", "b", "c"].iter().map(|id| queue::as_entry(track(id), Tier::Context, Some(album()))).collect();
        p.index = 0;
        // Between two album songs: part of the album run.
        p.insert_at(2, track("x"));
        assert_eq!(p.queue[2].track.video_id, "x");
        assert_eq!(p.queue[2].tier, Tier::Context);
        // Never before or onto the playing song.
        p.insert_at(0, track("y"));
        assert_eq!(p.queue[1].track.video_id, "y");
        assert_eq!(p.queue[0].track.video_id, "a");
        // At the very end.
        let n = p.queue.len();
        p.insert_at(99, track("z"));
        assert_eq!(p.queue[n].track.video_id, "z");
        // Next to a hand-queued song: hand-queued.
        p.queue[1].tier = Tier::User;
        p.insert_at(2, track("u"));
        assert_eq!(p.queue[2].tier, Tier::User);
    }

    #[test]
    fn next_back_and_repeat() {
        let mut p = PlayerState::default();
        let at = p.play_tracks(&[track("a"), track("b")], 0, album()).unwrap();
        p.started(at);
        assert_eq!(p.plan_next(true), NextPlan::Index(1));
        p.started(1);
        assert_eq!(p.plan_next(true), NextPlan::End);
        p.repeat = RepeatMode::All;
        let plan = p.plan_next(true);
        assert_eq!(p.apply_next(&plan), Some(0));
        p.started(0);
        p.repeat = RepeatMode::One;
        assert_eq!(p.plan_next(true), NextPlan::RepeatOne);
        assert_eq!(p.plan_next(false), NextPlan::Index(1));
        assert_eq!(p.plan_back(12.0), BackPlan::Restart);
    }

    #[test]
    fn shuffle_round_trip_restores_order() {
        let mut p = PlayerState::default();
        let tracks: Vec<Track> = (0..8).map(|i| track(&i.to_string())).collect();
        p.play_tracks(&tracks, 0, album());
        p.started(0);
        let before: Vec<String> = p.queue.iter().map(|e| e.track.video_id.clone()).collect();
        p.toggle_shuffle();
        let shuffled: Vec<String> = p.queue.iter().map(|e| e.track.video_id.clone()).collect();
        assert_ne!(before, shuffled);
        assert_eq!(shuffled[0], "0");
        p.toggle_shuffle();
        let after: Vec<String> = p.queue.iter().map(|e| e.track.video_id.clone()).collect();
        assert_eq!(before, after);
    }

    #[test]
    fn autoplay_tops_up_and_dedupes() {
        let mut p = PlayerState::default();
        p.play_track(track("a"), album());
        p.started(0);
        let seed = p.autoplay_seed_needed(false).unwrap();
        assert!(p.autoplay_seed_needed(false).is_none());
        let added = p.append_radio(&seed, vec![track("a"), track("b"), track("b"), track("c")], Tier::Autoplay);
        assert_eq!(added, 2);
        p.set_autoplay(false);
        assert_eq!(p.queue.len(), 1);
    }

    #[test]
    fn play_next_and_clear() {
        let mut p = PlayerState::default();
        p.play_tracks(&[track("a"), track("b")], 0, album());
        p.started(0);
        p.insert_user(&[track("u1")], None, false);
        p.insert_user(&[track("u0")], None, true);
        let ids: Vec<&str> = p.queue.iter().map(|e| e.track.video_id.as_str()).collect();
        assert_eq!(ids, ["a", "u0", "u1", "b"]);
        p.clear_up_next();
        assert_eq!(p.queue.len(), 2);
    }
}
