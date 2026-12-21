//! The three-tier queue's rules, as plain list edits: a port of
//! `web/app/src/playback/queue/timeline.ts` (itself a port of
//! `QueueTimeline.kt` / `QueueSections.kt`), so the desktop orders a queue
//! exactly as the phone and the web player do.
//!
//! - **context**: the album, playlist or one-off song the user started.
//! - **user**: tracks queued by hand ("Play Next", "Add to Queue").
//! - **autoplay**: the radio that plays on once the rest runs out.

use model::Track;
use serde::{Deserialize, Serialize};

use crate::rng::Rng;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    Context,
    User,
    Autoplay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceType {
    Album,
    Playlist,
    Artist,
    Library,
    Search,
    Home,
    Radio,
    Queue,
    Local,
    Other,
}

/// Where a queue (or a track in it) was started from in the UI.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueSource {
    pub title: String,
    pub kind: SourceType,
    pub id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QueueEntry {
    /// Assigned once when the track enters the queue and never changed.
    pub entry_id: String,
    pub track: Track,
    pub tier: Tier,
    pub source: Option<QueueSource>,
}

/// Past this point in a track, Back restarts it instead of going to the previous one.
pub const BACK_RESTARTS_AFTER_SEC: f64 = 10.0;

static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn as_entry(track: Track, tier: Tier, source: Option<QueueSource>) -> QueueEntry {
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    QueueEntry { entry_id: format!("{now:x}-{n:x}"), track, tier, source }
}

fn upcoming_user_queue(timeline: &[QueueEntry], current: isize) -> Vec<QueueEntry> {
    if current < 0 || current as usize >= timeline.len() {
        return Vec::new();
    }
    timeline[current as usize + 1..].iter().filter(|e| e.tier == Tier::User).cloned().collect()
}

/// Starting an album, playlist or artist: [preceding context] + [selected] +
/// [the user's upcoming queue, kept] + [following context].
pub fn build_context_queue(
    current: &[QueueEntry],
    current_index: isize,
    tracks: &[Track],
    selected: usize,
    source: &QueueSource,
) -> (Vec<QueueEntry>, usize) {
    if tracks.is_empty() {
        return (Vec::new(), 0);
    }
    let kept = upcoming_user_queue(current, current_index);
    let entries: Vec<QueueEntry> =
        tracks.iter().map(|t| as_entry(t.clone(), Tier::Context, Some(source.clone()))).collect();
    let at = selected.min(entries.len() - 1);
    let mut timeline = Vec::with_capacity(entries.len() + kept.len());
    timeline.extend_from_slice(&entries[..=at]);
    timeline.extend(kept);
    timeline.extend_from_slice(&entries[at + 1..]);
    (timeline, at)
}

/// A one-off song (Search, Home): [the song] + [the user's upcoming queue, kept].
pub fn build_one_off_queue(current: &[QueueEntry], current_index: isize, track: Track, source: &QueueSource) -> Vec<QueueEntry> {
    let mut out = vec![as_entry(track, Tier::Context, Some(source.clone()))];
    out.extend(upcoming_user_queue(current, current_index));
    out
}

/// "Play Next" goes to the head of the user queue, "Add to Queue" to its tail,
/// ahead of the context and AutoPlay.
pub fn user_queue_insertion_index(timeline: &[QueueEntry], current_index: isize, is_next: bool) -> usize {
    if timeline.is_empty() {
        return 0;
    }
    let start = (current_index + 1).clamp(0, timeline.len() as isize) as usize;
    if is_next {
        return start;
    }
    (start..timeline.len()).find(|&i| timeline[i].tier != Tier::User).unwrap_or(timeline.len())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpPlan {
    pub is_pure_seek: bool,
    /// The new timeline, as indices into the old one; indices left out are dropped.
    pub order: Vec<usize>,
    pub new_index: usize,
    /// An AutoPlay track tapped becomes the new context: a station pivot.
    pub promote_target: bool,
}

/// Tapping a row in Up Next (QueueTimeline.computeJumpOrder).
pub fn compute_jump_order(tiers: &[Tier], current: isize, target: isize) -> Option<JumpPlan> {
    let n = tiers.len() as isize;
    if current < 0 || current >= n || target < 0 || target >= n {
        return None;
    }
    let (current, target, n) = (current as usize, target as usize, n as usize);
    let identity: Vec<usize> = (0..n).collect();
    if target <= current {
        return Some(JumpPlan { is_pure_seek: true, order: identity, new_index: target, promote_target: false });
    }
    let from_where = |from: usize, tier: Tier| (from..n).filter(|&i| tiers[i] == tier).collect::<Vec<_>>();
    let between = |tier: Tier| (current + 1..target).filter(|&i| tiers[i] == tier).collect::<Vec<_>>();
    let history: Vec<usize> = (0..=current).collect();

    Some(match tiers[target] {
        Tier::Context => {
            let crossed_user = between(Tier::User);
            if crossed_user.is_empty() {
                return Some(JumpPlan { is_pure_seek: true, order: identity, new_index: target, promote_target: false });
            }
            let bypassed_context = between(Tier::Context);
            let after = target + 1;
            let new_index = history.len() + bypassed_context.len();
            let mut order = history;
            order.extend(bypassed_context);
            order.push(target);
            order.extend(crossed_user);
            order.extend(from_where(after, Tier::User));
            order.extend(from_where(after, Tier::Context));
            order.extend(from_where(after, Tier::Autoplay));
            JumpPlan { is_pure_seek: false, order, new_index, promote_target: false }
        }
        Tier::User => {
            let new_index = history.len();
            let mut order = history;
            order.push(target);
            order.extend(from_where(target + 1, Tier::User));
            order.extend(from_where(current + 1, Tier::Context));
            order.extend(from_where(current + 1, Tier::Autoplay));
            JumpPlan { is_pure_seek: false, order, new_index, promote_target: false }
        }
        Tier::Autoplay => {
            let new_index = history.len();
            let mut order = history;
            order.push(target);
            order.extend(from_where(current + 1, Tier::User));
            order.extend(from_where(target + 1, Tier::Autoplay));
            JumpPlan { is_pure_seek: false, order, new_index, promote_target: true }
        }
    })
}

/// Applies a jump plan; returns the new timeline and the index to play.
pub fn apply_jump(timeline: &[QueueEntry], current: isize, target: usize) -> Option<(Vec<QueueEntry>, usize)> {
    let tiers: Vec<Tier> = timeline.iter().map(|e| e.tier).collect();
    let plan = compute_jump_order(&tiers, current, target as isize)?;
    if plan.is_pure_seek {
        return Some((timeline.to_vec(), plan.new_index));
    }
    let out = plan
        .order
        .iter()
        .map(|&i| {
            let mut entry = timeline[i].clone();
            if i == target && plan.promote_target {
                let source = entry.source.clone();
                entry.tier = Tier::Context;
                entry.source = Some(QueueSource {
                    title: source.as_ref().map(|s| s.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| entry.track.title.clone()),
                    kind: source.as_ref().map(|s| s.kind).unwrap_or(SourceType::Queue),
                    id: source.and_then(|s| s.id),
                });
            }
            entry
        })
        .collect();
    Some((out, plan.new_index))
}

/// The upcoming hand-queued rows: what "Clear" removes.
pub fn upcoming_user_queue_indices(tiers: &[Tier], current: isize) -> Vec<usize> {
    ((current + 1).max(0) as usize..tiers.len()).filter(|&i| tiers[i] == Tier::User).collect()
}

/// Played hand-queued rows, pruned once playback is back in the context.
pub fn played_user_queue_indices(tiers: &[Tier], current: isize) -> Vec<usize> {
    if current <= 0 || current as usize >= tiers.len() || tiers[current as usize] != Tier::Context {
        return Vec::new();
    }
    (0..current as usize).filter(|&i| tiers[i] == Tier::User).collect()
}

pub fn shuffled<T: Clone>(items: &[T], rng: &mut Rng) -> Vec<T> {
    let mut out = items.to_vec();
    for i in (1..out.len()).rev() {
        let j = rng.below(i + 1);
        out.swap(i, j);
    }
    out
}

/// Never an unchanged order when two or more can move.
pub fn avoid_identity_shuffle(original: &[usize], mut order: Vec<usize>) -> Vec<usize> {
    if original.len() <= 1 || order.iter().zip(original).any(|(a, b)| a != b) {
        return order;
    }
    order.rotate_left(1);
    order
}

/// A queue started with shuffle on: the picked track leads, the user's queue
/// stays in order behind it, the context and AutoPlay are each shuffled.
pub fn shuffled_starting_order(entries: &[QueueEntry], start: usize, rng: &mut Rng) -> Vec<QueueEntry> {
    if entries.is_empty() {
        return Vec::new();
    }
    let at = start.min(entries.len() - 1);
    let rest: Vec<QueueEntry> = entries.iter().enumerate().filter(|(i, _)| *i != at).map(|(_, e)| e.clone()).collect();
    let of = |tier: Tier| rest.iter().filter(|e| e.tier == tier).cloned().collect::<Vec<_>>();
    let mut out = vec![entries[at].clone()];
    out.extend(of(Tier::User));
    out.extend(shuffled(&of(Tier::Context), rng));
    out.extend(shuffled(&of(Tier::Autoplay), rng));
    out
}

/// Shuffle applied to what's still to come, as a permutation of `upcoming`.
pub fn shuffled_upcoming_order(upcoming: &[Tier], rng: &mut Rng) -> Vec<usize> {
    let of = |tier: Tier| (0..upcoming.len()).filter(|&i| upcoming[i] == tier).collect::<Vec<_>>();
    let context = of(Tier::Context);
    let autoplay = of(Tier::Autoplay);
    let mut out = of(Tier::User);
    out.extend(avoid_identity_shuffle(&context, shuffled(&context, rng)));
    out.extend(avoid_identity_shuffle(&autoplay, shuffled(&autoplay, rng)));
    out
}

/// Puts restored upcoming rows back in their sections, keeping their order within each.
pub fn sectioned_order(restored: &[usize], upcoming: &[Tier]) -> Vec<usize> {
    [Tier::User, Tier::Context, Tier::Autoplay]
        .into_iter()
        .flat_map(|tier| restored.iter().copied().filter(move |&i| upcoming[i] == tier))
        .collect()
}

/// Where AutoPlay's section begins: the Up Next panel draws its heading here.
pub fn autoplay_section_start(tiers: &[Tier], current: isize) -> usize {
    let after = (current + 1).clamp(0, tiers.len() as isize) as usize;
    (after..tiers.len()).find(|&i| tiers[i] == Tier::Autoplay).unwrap_or(tiers.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use Tier::*;

    fn track(id: &str) -> Track {
        Track {
            video_id: id.into(),
            title: id.into(),
            artists: vec![],
            album: None,
            duration_sec: Some(180),
            explicit: false,
            thumbnail: None,
            index: None,
            plays: None,
            unavailable: None,
            local_path: None,
            video: None,
        }
    }

    fn src() -> QueueSource {
        QueueSource { title: "Album".into(), kind: SourceType::Album, id: None }
    }

    fn timeline(tiers: &[(&str, Tier)]) -> Vec<QueueEntry> {
        tiers.iter().map(|(id, t)| as_entry(track(id), *t, Some(src()))).collect()
    }

    fn ids(t: &[QueueEntry]) -> Vec<&str> {
        t.iter().map(|e| e.track.video_id.as_str()).collect()
    }

    #[test]
    fn context_queue_keeps_user_queue_after_selected() {
        let current = timeline(&[("x", Context), ("u1", User), ("u2", User)]);
        let tracks = vec![track("a"), track("b"), track("c")];
        let (t, at) = build_context_queue(&current, 0, &tracks, 1, &src());
        assert_eq!(ids(&t), ["a", "b", "u1", "u2", "c"]);
        assert_eq!(at, 1);
    }

    #[test]
    fn insertion_points() {
        let t = timeline(&[("a", Context), ("u1", User), ("b", Context)]);
        assert_eq!(user_queue_insertion_index(&t, 0, true), 1);
        assert_eq!(user_queue_insertion_index(&t, 0, false), 2);
    }

    #[test]
    fn jumping_back_is_a_seek() {
        let plan = compute_jump_order(&[Context, Context, Context], 2, 0).unwrap();
        assert!(plan.is_pure_seek);
        assert_eq!(plan.new_index, 0);
    }

    #[test]
    fn jumping_over_user_tracks_pins_them() {
        let t = timeline(&[("a", Context), ("u1", User), ("b", Context), ("c", Context)]);
        let (out, index) = apply_jump(&t, 0, 3).unwrap();
        assert_eq!(ids(&out), ["a", "b", "c", "u1"]);
        assert_eq!(index, 2);
    }

    #[test]
    fn jumping_to_user_track_drops_bypassed_user_tracks() {
        let t = timeline(&[("a", Context), ("u1", User), ("u2", User), ("b", Context)]);
        let (out, index) = apply_jump(&t, 0, 2).unwrap();
        assert_eq!(ids(&out), ["a", "u2", "b"]);
        assert_eq!(index, 1);
    }

    #[test]
    fn jumping_to_autoplay_pivots_the_station() {
        let t = timeline(&[("a", Context), ("b", Context), ("u1", User), ("r1", Autoplay), ("r2", Autoplay)]);
        let (out, index) = apply_jump(&t, 0, 4).unwrap();
        assert_eq!(ids(&out), ["a", "r2", "u1"]);
        assert_eq!(out[index].tier, Context);
    }

    #[test]
    fn played_user_rows_prune_only_from_context() {
        assert_eq!(played_user_queue_indices(&[Context, User, Context], 2), vec![1]);
        assert!(played_user_queue_indices(&[Context, User, User], 2).is_empty());
    }

    #[test]
    fn shuffle_never_identity_and_keeps_user_first() {
        let mut rng = Rng::seeded(7);
        let upcoming = [Context, User, Context, Autoplay, Context];
        for _ in 0..50 {
            let order = shuffled_upcoming_order(&upcoming, &mut rng);
            assert_eq!(order[0], 1);
            let context: Vec<usize> = order[1..4].to_vec();
            assert_ne!(context, vec![0, 2, 4]);
            let mut sorted = order.clone();
            sorted.sort();
            assert_eq!(sorted, vec![0, 1, 2, 3, 4]);
        }
    }

    #[test]
    fn autoplay_heading_position() {
        assert_eq!(autoplay_section_start(&[Context, User, Autoplay, Autoplay], 0), 2);
        assert_eq!(autoplay_section_start(&[Context, Context], 0), 2);
    }
}
