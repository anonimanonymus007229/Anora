//! Synchronised lyrics, a port of the web's `lyrics/*` (itself LyricsRepository.kt
//! and friends): the model, every provider's wire format, eleven providers,
//! the lookup that races them, and the clock the view draws from.
//!
//! - Every enabled source is asked at the same time, but their answers are
//!   taken in priority order: a lower source finishing first never preempts a
//!   higher one still pending.
//! - A word-timed answer wins outright. Otherwise the highest-priority timed
//!   answer is taken, unless "prefer syllable timing" is on, in which case the
//!   search carries on for a word-timed one, keeping the line-timed answer.
//! - Before anyone is asked, BiniLyrics names the recording (an ISRC, in at
//!   most 2.5 s), so lrc.red and LyricsPlus can ask by recording, not name.
//! - Genius (a scraper) is only asked once every source above it has missed.

pub mod clock;
pub mod model;
pub mod parse;
pub mod providers;

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use regex::Regex;

pub use clock::LyricClock;
pub use model::{Alignment, LyricLine, LyricSyllable, LyricWord};
pub use parse::Parsed;
pub use providers::LyricsQuery;

use crate::youtube::YouTube;

/// What the player knows about the track.
#[derive(Clone, Debug, Default)]
pub struct LyricsTrack {
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub duration_ms: u64,
    pub album: Option<String>,
}

/// The lyrics a lookup settled on.
#[derive(Clone, Debug)]
pub struct LyricsResult {
    pub source: String,
    pub label: String,
    pub lines: Vec<LyricLine>,
    pub word_synced: bool,
    pub synced: bool,
}

impl LyricsResult {
    fn of(source: &str, label: &str, parsed: Parsed) -> Self {
        let lines = model::with_background_vocals(parsed.lines);
        Self {
            source: source.to_string(),
            label: label.to_string(),
            word_synced: lines.iter().any(|l| !l.words.is_empty()),
            synced: lines.iter().any(|l| l.time_ms > 0 || !l.words.is_empty()),
            lines,
        }
    }

    /// As (enhanced, where words are timed) LRC, for embedding in downloads.
    pub fn to_lrc(&self) -> String {
        let stamp = |ms: u64| format!("{:02}:{:02}.{:02}", ms / 60_000, (ms / 1000) % 60, (ms % 1000) / 10);
        self.lines
            .iter()
            .map(|l| {
                if !self.synced {
                    return l.text.clone();
                }
                let side = if l.alignment == Alignment::End { "<R>" } else { "" };
                if l.words.is_empty() {
                    format!("[{}]{side}{}", stamp(l.time_ms), l.text)
                } else {
                    let words: Vec<String> = l.words.iter().map(|w| format!("<{}>{}", stamp(w.start_ms), w.text)).collect();
                    let tail = l.words.last().map(|w| format!("<{}>", stamp(w.end_ms))).unwrap_or_default();
                    format!("[{}]{side}{}{tail}", stamp(l.time_ms), words.join(" "))
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

// ---- LyricsQuery.kt: what to search with ----------------------------------------------------

static CREDITS: LazyLock<[Regex; 4]> = LazyLock::new(|| {
    [
        Regex::new(r"(?i)\s*[(\[]\s*(feat|ft|featuring|with)\b[^)\]]*[)\]]").unwrap(),
        Regex::new(r"(?i)\s+(feat|ft|featuring)\.?\s+.*$").unwrap(),
        Regex::new(r"(?i)\s*[(\[]\s*(official\s*)?(music\s*)?(video|audio|visuali[sz]er|lyrics?\s*video|lyrics?|m/?v|hd|hq|4k|full\s*song)\s*[)\]]").unwrap(),
        Regex::new(r"(?i)\s*[(\[]\s*official\s*[)\]]").unwrap(),
    ]
});

/// A YouTube title as a lyrics database indexed it: credits and packaging off, version words kept.
pub fn for_lyrics_search(title: &str) -> String {
    let mut name = title.to_string();
    for p in CREDITS.iter() {
        name = p.replace_all(&name, " ").into_owned();
    }
    let cleaned = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let cleaned = cleaned.trim_end_matches([',', '-', '–', '—']).trim().to_string();
    if cleaned.is_empty() { title.trim().to_string() } else { cleaned }
}

/// " - Topic" off an auto-generated channel name.
pub fn artist_for_lyrics_search(artist: &str) -> String {
    let a = artist.strip_suffix(" - Topic").unwrap_or(artist).trim();
    if a.is_empty() { artist.trim().to_string() } else { a.to_string() }
}

// ---- the repository -------------------------------------------------------------------------

const IDENTIFY_TIMEOUT: Duration = Duration::from_millis(2500);
const CACHE_TTL: Duration = Duration::from_secs(12 * 60 * 60);

/// The recording behind a video id, once something worked it out (bounded, memory only).
static ISRCS: LazyLock<Mutex<VecDeque<(String, String)>>> = LazyLock::new(Default::default);
static CACHE: LazyLock<Mutex<HashMap<String, (Instant, Option<LyricsResult>)>>> = LazyLock::new(Default::default);

fn remember(video_id: &str, isrc: Option<&str>) {
    let Some(isrc) = isrc.filter(|i| !i.is_empty()) else { return };
    if video_id.is_empty() {
        return;
    }
    let mut map = ISRCS.lock().unwrap();
    map.retain(|(v, _)| v != video_id);
    map.push_back((video_id.to_string(), isrc.to_string()));
    while map.len() > 100 {
        map.pop_front();
    }
}

fn known_isrc(video_id: &str) -> Option<String> {
    ISRCS.lock().unwrap().iter().find(|(v, _)| v == video_id).map(|(_, i)| i.clone())
}

/// Drops every remembered answer.
pub fn forget() {
    CACHE.lock().unwrap().clear();
}

/// One GET per URL per lookup, however many providers (lrc.red, Bini) want it.
#[derive(Default)]
struct Documents(Mutex<HashMap<String, Arc<OnceLock<Option<String>>>>>);

impl providers::SharedGet for Documents {
    fn get(&self, url: &str) -> Option<String> {
        let slot = self.0.lock().unwrap().entry(url.to_string()).or_default().clone();
        slot.get_or_init(|| providers::lyrics_get(url)).clone()
    }
}

/// Where a source stands in a lookup, for the provider picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceState {
    Pending,
    Found,
    Missing,
}

fn fetch_from(source: &str, q: &LyricsQuery, docs: &Documents, bini_hit: Option<providers::BiniHit>, yt: &YouTube) -> Option<Parsed> {
    match source {
        "lrc-red" => providers::lrc_red(q, docs),
        "bini" => providers::bini(q, docs, bini_hit).map(|(parsed, isrc)| {
            remember(&q.video_id, isrc.as_deref());
            parsed
        }),
        "zarz" => providers::zarz(q),
        "better-lyrics" => providers::better_lyrics(q),
        "better-lyrics-portato" => providers::better_lyrics_portato(q),
        "lyrics-plus" => providers::lyrics_plus(q),
        "unison" => providers::unison(q),
        "youtube-captions" => providers::youtube_captions(q, yt),
        "youtube-music" => providers::youtube_music(q, yt),
        "kugou" => providers::kugou(q),
        "lrclib" => providers::lrclib(q),
        "genius" => providers::genius(q),
        "netease" => providers::netease(q, docs),
        "amll" => providers::amll(q, docs),
        "petit-lyrics" => providers::petit_lyrics(q),
        "spicy-lyrics" => providers::spicy_lyrics(q),
        _ => None,
    }
}

/// Looks the track's lyrics up in `sequence` (provider ids, highest priority
/// first). `on_source` hears each source start and finish.
pub fn lookup(
    yt: Arc<YouTube>,
    track: &LyricsTrack,
    sequence: &[String],
    prefer_syllables: bool,
    on_source: impl Fn(&str, SourceState) + Send + Sync + 'static,
) -> Option<LyricsResult> {
    if sequence.is_empty() {
        return None;
    }
    let key = format!("{}|{}|{}|{}|{}|{prefer_syllables}", track.video_id, track.duration_ms, track.title, track.artist, sequence.join(","));
    if let Some((at, result)) = CACHE.lock().unwrap().get(&key) {
        if at.elapsed() < CACHE_TTL {
            return result.clone();
        }
    }
    let local = track.video_id.contains(':');
    let mut query = LyricsQuery {
        video_id: if local { String::new() } else { track.video_id.clone() },
        title: for_lyrics_search(&track.title),
        artist: artist_for_lyrics_search(&track.artist),
        duration_ms: track.duration_ms,
        album: track.album.clone().filter(|a| !a.is_empty()),
        isrc: known_isrc(&track.video_id),
        spotify_id: track.video_id.strip_prefix("spotify:").filter(|id| !id.contains(':')).map(String::from),
    };
    let mut bini_hit = None;
    if query.isrc.is_none() && sequence.iter().any(|s| s == "bini") {
        let (tx, rx) = mpsc::channel();
        let q = query.clone();
        std::thread::spawn(move || {
            let _ = tx.send(providers::bini_identify(&q));
        });
        if let Ok(Some(hit)) = rx.recv_timeout(IDENTIFY_TIMEOUT) {
            if let Some(isrc) = hit.isrc.clone() {
                remember(&track.video_id, Some(&isrc));
                query.isrc = Some(isrc);
            }
            bini_hit = Some(hit);
        }
    }

    let docs = Arc::new(Documents::default());
    let on_source = Arc::new(on_source);
    let start = |source: &str| -> mpsc::Receiver<Option<LyricsResult>> {
        let (tx, rx) = mpsc::channel();
        let (source, q, docs, hit, yt, on_source) = (source.to_string(), query.clone(), docs.clone(), bini_hit.clone(), yt.clone(), on_source.clone());
        on_source(&source, SourceState::Pending);
        std::thread::spawn(move || {
            let parsed = fetch_from(&source, &q, &docs, hit, &yt);
            // An instrumental's notice is no lyrics, from whichever source relays it.
            let result = parsed
                .filter(|p| p.lines.iter().any(|l| !l.text.trim().is_empty()) && !model::is_instrumental_notice(&p.lines))
                .map(|p| LyricsResult::of(&source, state_label(&source), p));
            on_source(&source, if result.is_some() { SourceState::Found } else { SourceState::Missing });
            let _ = tx.send(result);
        });
        rx
    };
    // Genius starts lazily: only if it's reached.
    let racing: Vec<(String, Option<mpsc::Receiver<Option<LyricsResult>>>)> =
        sequence.iter().map(|s| (s.clone(), if s == "genius" { None } else { Some(start(s)) })).collect();
    let (mut line_synced, mut plain, mut winner): (Option<LyricsResult>, Option<LyricsResult>, Option<LyricsResult>) = (None, None, None);
    for (source, job) in racing {
        if source == "genius" && (line_synced.is_some() || plain.is_some()) {
            continue;
        }
        let rx = job.unwrap_or_else(|| start(&source));
        let Ok(Some(found)) = rx.recv() else { continue };
        if found.word_synced || (found.synced && !prefer_syllables) {
            winner = Some(found);
            break;
        }
        if found.synced {
            line_synced.get_or_insert(found);
        } else {
            plain.get_or_insert(found);
        }
    }
    let winner = winner.or(line_synced).or(plain);
    CACHE.lock().unwrap().insert(key, (Instant::now(), winner.clone()));
    winner
}

fn state_label(id: &str) -> &'static str {
    match id {
        "lrc-red" => "lrc.red",
        "bini" => "BiniLyrics",
        "zarz" => "Zarz Apple Music",
        "better-lyrics" => "BetterLyrics",
        "better-lyrics-portato" => "BetterLyrics Portato",
        "lyrics-plus" => "LyricsPlus",
        "unison" => "Unison",
        "youtube-captions" => "YouTube captions",
        "youtube-music" => "YouTube Music",
        "kugou" => "KuGou",
        "lrclib" => "LRCLIB",
        "genius" => "Genius",
        "netease" => "NetEase Cloud Music",
        "amll" => "AMLL TTML DB",
        "petit-lyrics" => "PetitLyrics",
        "spicy-lyrics" => "Spicy Lyrics",
        _ => "Lyrics",
    }
}

// ---- reading the lines at a time -------------------------------------------------------------

/// The line being sung at `position_ms`, if any yet.
pub fn active_line(lines: &[LyricLine], position_ms: u64) -> Option<usize> {
    let after = lines.partition_point(|l| l.time_ms <= position_ms);
    after.checked_sub(1)
}

/// When a word-synced line (or its background vocal) stops being sung, if
/// it says: a line can run on under the next one when two singers overlap.
pub fn line_end_ms(line: &LyricLine) -> Option<u64> {
    let own = line.words.iter().map(|w| w.end_ms).max().or(line.sung_until_ms);
    let bg = line.background.as_ref().and_then(|b| line_end_ms(b));
    match (own, bg) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

/// Lines still being sung at `position_ms`: the current one and any earlier
/// line whose words run on past the next line's start (an overlap between
/// singers), as am-lyrics keeps every line active until its highlight ends.
pub fn singing(lines: &[LyricLine], i: usize, position_ms: u64, current: Option<usize>) -> bool {
    if Some(i) == current {
        return true;
    }
    let Some(line) = lines.get(i) else { return false };
    if line.time_ms > position_ms || line.is_gap() {
        return false;
    }
    line_end_ms(line).is_some_and(|end| position_ms < end)
}

/// How far through a span (0..1) the singer is.
pub fn progress(start_ms: u64, end_ms: u64, position_ms: f64) -> f32 {
    if position_ms <= start_ms as f64 {
        return 0.0;
    }
    if position_ms >= end_ms as f64 || end_ms <= start_ms {
        return 1.0;
    }
    ((position_ms - start_ms as f64) / (end_ms - start_ms) as f64) as f32
}

/// How far through a word (0..1) the singer is, for word-synced highlighting.
pub fn word_progress(word: &LyricWord, position_ms: u64) -> f32 {
    progress(word.start_ms, word.end_ms, position_ms as f64)
}

/// The legacy LRC parser, kept for local files' embedded lyrics.
pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    let enhanced = parse::parse_enhanced_lrc(lrc);
    if enhanced.is_empty() { parse::parse_lrc(lrc) } else { enhanced }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_lines_both_sing() {
        let w = |s: u64, e: u64| LyricWord::new(s, e, "x");
        let lines = vec![
            LyricLine::new(0, "a").with_words(vec![w(0, 500), w(500, 3000)]),
            LyricLine::new(2000, "b").with_words(vec![w(2000, 2500), w(2500, 4000)]),
            LyricLine::new(5000, "c").with_words(vec![w(5000, 6000)]),
        ];
        let cur = active_line(&lines, 2500);
        assert_eq!(cur, Some(1));
        assert!(singing(&lines, 0, 2500, cur), "the first singer is still going");
        assert!(singing(&lines, 1, 2500, cur));
        let cur = active_line(&lines, 3200);
        assert!(!singing(&lines, 0, 3200, cur), "done after its last word");
        assert!(!singing(&lines, 2, 2500, active_line(&lines, 2500)));
    }

    #[test]
    fn search_cleanups() {
        assert_eq!(for_lyrics_search("Song (feat. Someone) [Official Video]"), "Song");
        assert_eq!(for_lyrics_search("Song (Live) - Remastered"), "Song (Live) - Remastered");
        assert_eq!(artist_for_lyrics_search("Band - Topic"), "Band");
    }

    #[test]
    fn clock_lines() {
        let lines = parse_lrc("[00:01.00]a\n[00:02.00]b\n[00:03.00]c");
        assert_eq!(active_line(&lines, 500), None);
        assert_eq!(active_line(&lines, 2000), Some(1));
        assert_eq!(active_line(&lines, 99_000), Some(2));
    }

    #[test]
    fn writes_enhanced_lrc() {
        let r = LyricsResult::of("x", "X", Parsed { lines: parse_lrc("[00:01.00]<00:01.00>Let <00:01.50>down<00:02.00>"), ttml: None });
        assert_eq!(r.to_lrc(), "[00:01.00]<00:01.00>Let <00:01.50>down<00:02.00>");
    }
}
