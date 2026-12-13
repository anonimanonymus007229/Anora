//! Finding the same recording in another catalogue (web:
//! `data/match/trackMatcher.ts`, phone: `TrackMatcher.kt`). Used to match
//! Spotify rows to YouTube Music and to vet module (Hi-Res) substitutes.
//!
//! A candidate must have the same core title and the same version tags
//! ("Live", "Remix", "Acoustic"…); it's then ranked by artist, duration,
//! album and explicitness with the web matcher's weights.

use std::collections::BTreeSet;

pub const DURATION_LIMIT_SEC: u32 = 30;
const BASE: i32 = 100;
const ARTIST_EXACT: i32 = 25;
const ARTIST_SHARED: i32 = 10;
const CREDITS_DISAGREE: i32 = -30;
const DURATION_TIGHT: i32 = 40;
const DURATION_LOOSE: i32 = 15;
const DURATION_TIGHT_SEC: u32 = 3;
const ALBUM_EXACT: i32 = 35;
const EXPLICIT_EXACT: i32 = 20;

const VERSION_WORDS: [&str; 22] = [
    "live", "remix", "rmx", "acoustic", "instrumental", "karaoke", "acapella", "demo", "edit", "extended", "remaster",
    "remastered", "unplugged", "orchestral", "piano", "slowed", "reverb", "sped", "nightcore", "cover", "version", "mix",
];
const NOISE_WORDS: [&str; 10] = ["official", "audio", "video", "music", "lyric", "lyrics", "visualizer", "hd", "4k", "mv"];

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_sec: Option<u32>,
    pub explicit: Option<bool>,
}

pub type Target = Candidate;

pub fn normalize(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            '’' | '‘' | '`' => '\'',
            c => c,
        })
        .collect()
}

fn words(text: &str) -> Vec<String> {
    normalize(text)
        .split(|c: char| c.is_whitespace() || c == '.' || c == '·')
        .map(|w| w.chars().filter(|c| c.is_alphanumeric()).collect::<String>())
        .filter(|w| !w.is_empty())
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub struct TitleParts {
    pub core: String,
    pub versions: BTreeSet<String>,
}

/// "Song (Live) [Remastered 2011] - feat. X" → core "song", versions {live, remaster(ed)}.
pub fn parse_title(raw: &str, artist: &str) -> TitleParts {
    let mut core = normalize(raw);
    let mut versions = BTreeSet::new();
    let mut take_version = |segment: &str| {
        for w in words(segment) {
            if VERSION_WORDS.contains(&w.as_str()) {
                versions.insert(if w == "remastered" { "remaster".into() } else if w == "rmx" { "remix".into() } else { w });
            }
        }
    };
    // Bracketed segments, innermost first.
    for _ in 0..3 {
        let (Some(open), Some(close)) = (core.find(['(', '[']), core.find([')', ']'])) else { break };
        if close <= open {
            break;
        }
        let inner = core[open + 1..close].to_string();
        take_version(&inner);
        core.replace_range(open..=close, " ");
    }
    // " - Live at …", " - Remastered".
    for sep in [" - ", " – ", " — ", " | "] {
        if let Some(i) = core.find(sep) {
            let tail = core[i + sep.len()..].to_string();
            let tail_words = words(&tail);
            let artist_words = words(artist);
            let is_artist = !artist_words.is_empty() && tail_words == artist_words;
            if is_artist || tail_words.iter().any(|w| VERSION_WORDS.contains(&w.as_str()) || NOISE_WORDS.contains(&w.as_str())) {
                take_version(&tail);
                core.truncate(i);
            } else if words(&core[..i]) == artist_words {
                // "Artist - Title": the uploader's form.
                core = tail;
            }
        }
    }
    // Featuring credits belong to the artist, not the title.
    for feat in [" feat.", " feat ", " ft.", " ft ", " featuring ", " with "] {
        if let Some(i) = core.find(feat) {
            core.truncate(i);
        }
    }
    let core_words: Vec<String> = words(&core).into_iter().filter(|w| !NOISE_WORDS.contains(&w.as_str())).collect();
    TitleParts { core: core_words.join(" "), versions }
}

pub fn artist_names(value: &str) -> Vec<String> {
    let lowered = normalize(value);
    let mut s = lowered.as_str().to_string();
    for sep in [" feat. ", " feat ", " ft. ", " featuring ", " & ", " and ", " x ", " × ", ", ", " / ", "; "] {
        s = s.replace(sep, "\u{1}");
    }
    s.split('\u{1}').map(|n| words(n).join(" ")).filter(|n| !n.is_empty()).collect()
}

fn artist_score(wanted: &str, got: &str) -> Option<i32> {
    if wanted.trim().is_empty() || got.trim().is_empty() {
        return Some(0);
    }
    let a = artist_names(wanted);
    let b = artist_names(got);
    if a == b {
        return Some(ARTIST_EXACT);
    }
    let joined_a: String = a.join("");
    let joined_b: String = b.join("");
    if a.iter().any(|x| b.contains(x)) || joined_a.replace(' ', "") == joined_b.replace(' ', "") {
        return Some(ARTIST_SHARED);
    }
    None
}

pub fn shares_artist(wanted: &str, got: &str) -> bool {
    artist_score(wanted, got).map(|s| s > 0).unwrap_or(false)
}

/// The candidate's score, or `None` when it isn't the same song.
pub fn score(c: &Candidate, t: &Target) -> Option<i32> {
    let want = parse_title(&t.title, &t.artist);
    let mut got = parse_title(&c.title, &c.artist);
    if got.core != want.core {
        // "Artist - Title" uploads name the wanted artist, not the uploader.
        got = parse_title(&c.title, &t.artist);
    }
    if want.core.is_empty() || want.core != got.core || want.versions != got.versions {
        return None;
    }
    let mut value = BASE;
    value += artist_score(&t.artist, &c.artist).unwrap_or(CREDITS_DISAGREE);
    if let (Some(a), Some(b)) = (t.duration_sec, c.duration_sec) {
        let diff = a.abs_diff(b);
        if diff > DURATION_LIMIT_SEC {
            return None;
        }
        value += if diff <= DURATION_TIGHT_SEC { DURATION_TIGHT } else { DURATION_LOOSE * (DURATION_LIMIT_SEC - diff) as i32 / DURATION_LIMIT_SEC as i32 };
    }
    if let (Some(a), Some(b)) = (&t.album, &c.album) {
        if words(a) == words(b) {
            value += ALBUM_EXACT;
        }
    }
    if let (Some(a), Some(b)) = (t.explicit, c.explicit) {
        if a == b {
            value += EXPLICIT_EXACT;
        }
    }
    Some(value)
}

/// Candidates that match, best first; credited ones ahead when any are.
pub fn ranked<'a>(candidates: &'a [Candidate], t: &Target) -> Vec<(usize, i32)> {
    let mut scored: Vec<(usize, i32)> = candidates.iter().enumerate().filter_map(|(i, c)| score(c, t).map(|s| (i, s))).collect();
    let credited: Vec<(usize, i32)> = scored.iter().copied().filter(|(i, _)| artist_score(&t.artist, &candidates[*i].artist).is_some()).collect();
    if !credited.is_empty() {
        scored = credited;
    }
    scored.sort_by(|a, b| b.1.cmp(&a.1));
    scored
}

pub fn best(candidates: &[Candidate], t: &Target) -> Option<usize> {
    ranked(candidates, t).first().map(|(i, _)| *i)
}

/// A stream far shorter than the recording is a preview, not the song.
pub fn is_severe_mismatch(expected: Option<u32>, actual: Option<u32>) -> bool {
    matches!((expected, actual), (Some(e), Some(a)) if e > 60 && a + DURATION_LIMIT_SEC < e)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(title: &str, artist: &str, d: Option<u32>) -> Candidate {
        Candidate { title: title.into(), artist: artist.into(), album: None, duration_sec: d, explicit: None }
    }

    #[test]
    fn versions_must_agree() {
        let t = c("Let Down", "Radiohead", Some(299));
        assert!(score(&c("Let Down", "Radiohead", Some(300)), &t).is_some());
        assert!(score(&c("Let Down (Live)", "Radiohead", Some(300)), &t).is_none());
        assert!(score(&c("Let Down - Remastered", "Radiohead", Some(300)), &t).is_none());
        assert!(score(&c("Let Down (Official Audio)", "Radiohead", Some(300)), &t).is_some());
        assert!(score(&c("Radiohead - Let Down", "Radiohead TV", Some(300)), &t).is_some());
    }

    #[test]
    fn duration_limit_and_ranking() {
        let t = c("Espresso", "Sabrina Carpenter", Some(175));
        let list = vec![c("Espresso", "Someone Else", Some(175)), c("Espresso", "Sabrina Carpenter", Some(176)), c("Espresso", "Sabrina Carpenter", Some(260))];
        assert_eq!(best(&list, &t), Some(1));
    }

    #[test]
    fn featuring_moves_to_artist() {
        let p = parse_title("Señorita (feat. Camila Cabello)", "Shawn Mendes");
        assert_eq!(p.core, "senorita");
        assert!(shares_artist("Shawn Mendes & Camila Cabello", "Shawn Mendes"));
    }

    #[test]
    fn previews() {
        assert!(is_severe_mismatch(Some(200), Some(30)));
        assert!(!is_severe_mismatch(Some(200), Some(195)));
    }
}
