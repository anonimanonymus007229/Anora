//! The lyric model (web `lyrics/model.ts`, from LyricLine.kt): the data every
//! provider's answer becomes, and the clean-ups shared between them.

use std::sync::LazyLock;

use regex::Regex;

/// One separately timed piece of a word: characters `[start_char, end_char)`
/// sung from `start_ms` to `end_ms` (characters, not bytes).
#[derive(Clone, Debug, PartialEq)]
pub struct LyricSyllable {
    pub start_ms: u64,
    pub end_ms: u64,
    pub start_char: usize,
    pub end_char: usize,
}

/// One word of a line; long ones may be split into syllables with their own timing.
#[derive(Clone, Debug, PartialEq)]
pub struct LyricWord {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    /// Empty for a word nobody split, which is most of them.
    pub syllables: Vec<LyricSyllable>,
}

impl LyricWord {
    pub fn new(start_ms: u64, end_ms: u64, text: impl Into<String>) -> Self {
        Self { start_ms, end_ms, text: text.into(), syllables: Vec::new() }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Alignment {
    #[default]
    Start,
    End,
}

/// One line. A blank text is an instrumental stretch; words only where the provider timed them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LyricLine {
    pub time_ms: u64,
    pub text: String,
    pub words: Vec<LyricWord>,
    /// The line's own end, where a line-synced provider states one.
    pub sung_until_ms: Option<u64>,
    /// The answering vocal, drawn under the lead; never nested.
    pub background: Option<Box<LyricLine>>,
    pub alignment: Alignment,
}

impl LyricLine {
    pub fn new(time_ms: u64, text: impl Into<String>) -> Self {
        Self { time_ms, text: text.into(), ..Default::default() }
    }

    pub fn with_words(mut self, words: Vec<LyricWord>) -> Self {
        self.words = words;
        self
    }

    pub fn is_gap(&self) -> bool {
        self.text.is_empty()
    }

    pub fn is_word_synced(&self) -> bool {
        !self.words.is_empty()
    }

    /// Whether anything says when the singing stops.
    pub fn has_known_end(&self) -> bool {
        !self.words.is_empty() || self.sung_until_ms.is_some()
    }

    /// When the last word finishes, or the stated end, or the start; the answering vocal counts.
    pub fn end_ms(&self) -> u64 {
        let lead = self.words.last().map(|w| w.end_ms).or(self.sung_until_ms).unwrap_or(self.time_ms);
        lead.max(self.background.as_ref().map(|b| b.end_ms()).unwrap_or(lead))
    }
}

/// KuGou's and QQ's "纯音乐，请欣赏" ("pure music, please enjoy"), and its longer variants.
pub static INSTRUMENTAL_NOTICE: LazyLock<Regex> = LazyLock::new(|| Regex::new("纯音乐.*欣赏").unwrap());

/// Lyrics made of nothing but that notice: an instrumental, which has no lyrics to show.
pub fn is_instrumental_notice(lines: &[LyricLine]) -> bool {
    let sung: Vec<&str> = lines.iter().map(|l| l.text.trim()).filter(|t| !t.is_empty()).collect();
    !sung.is_empty() && sung.iter().all(|t| INSTRUMENTAL_NOTICE.is_match(t))
}

/// In order, end to end, covering the word; empty when there's nothing to split.
pub fn normalized_syllables(parts: &[LyricSyllable], length: usize) -> Vec<LyricSyllable> {
    let mut usable: Vec<&LyricSyllable> = parts.iter().filter(|p| p.end_char > p.start_char && p.start_char < length).collect();
    usable.sort_by_key(|p| p.start_char);
    if usable.len() < 2 {
        return Vec::new();
    }
    usable
        .iter()
        .enumerate()
        .map(|(i, part)| LyricSyllable {
            start_ms: part.start_ms,
            end_ms: part.start_ms.max(part.end_ms),
            start_char: if i == 0 { 0 } else { part.start_char },
            end_char: usable.get(i + 1).map(|n| n.start_char).unwrap_or(length),
        })
        .collect()
}

/// One stamped run as a provider wrote it, spacing untouched: a word, or one syllable of one.
#[derive(Clone, Debug, PartialEq)]
pub struct TimedRun {
    pub start_ms: u64,
    pub end_ms: u64,
    pub raw: String,
}

/// Han, kana, CJK punctuation, fullwidth forms and Thai: scripts that don't space words.
fn unspaced(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x9FFF | 0x3040..=0x30FF | 0x3000..=0x303F | 0xFF00..=0xFFEF | 0x0E00..=0x0E7F)
}

/// Glues runs into words (SyllableRuns.kt). A run that neither ends in
/// whitespace nor is followed by one starting with it is the front of a word
/// that carries on. Han, kana and Thai never glue, and a line with no
/// whitespace anywhere isn't stating word boundaries (unless `spacing_is_explicit`).
pub fn words_from_runs(runs: &[TimedRun], spacing_is_explicit: bool) -> Vec<LyricWord> {
    let glue = spacing_is_explicit || runs.iter().any(|r| r.raw.chars().any(char::is_whitespace));
    let mut words = Vec::new();
    let mut current = String::new();
    let mut parts: Vec<LyricSyllable> = Vec::new();
    let (mut start, mut end) = (0u64, 0u64);
    let flush = |words: &mut Vec<LyricWord>, current: &mut String, parts: &mut Vec<LyricSyllable>, start: u64, end: u64| {
        if !current.is_empty() {
            let len = current.chars().count();
            words.push(LyricWord { start_ms: start, end_ms: start.max(end), text: std::mem::take(current), syllables: normalized_syllables(parts, len) });
        }
        current.clear();
        parts.clear();
    };
    for run in runs {
        let content = run.raw.trim();
        if content.is_empty() {
            flush(&mut words, &mut current, &mut parts, start, end);
            continue;
        }
        let joins = glue
            && !current.is_empty()
            && !run.raw.chars().next().is_some_and(char::is_whitespace)
            && !current.chars().last().is_some_and(unspaced)
            && !content.chars().next().is_some_and(unspaced);
        if !joins {
            flush(&mut words, &mut current, &mut parts, start, end);
        }
        if current.is_empty() {
            start = run.start_ms;
            end = run.start_ms;
        }
        let from = current.chars().count();
        current.push_str(content);
        let run_end = run.start_ms.max(run.end_ms);
        parts.push(LyricSyllable { start_ms: run.start_ms, end_ms: run_end, start_char: from, end_char: current.chars().count() });
        end = end.max(run_end);
        if !glue || run.raw.chars().last().is_some_and(char::is_whitespace) {
            flush(&mut words, &mut current, &mut parts, start, end);
        }
    }
    flush(&mut words, &mut current, &mut parts, start, end);
    words
}

/// Shorter instrumental breaks aren't worth interrupting the line for.
pub const MIN_GAP_MS: u64 = 4000;

/// Blank lines for the instrumental stretches, only where a line says when its singing stopped.
pub fn with_instrumental_gaps(lines: Vec<LyricLine>) -> Vec<LyricLine> {
    if lines.is_empty() {
        return lines;
    }
    let mut out = Vec::with_capacity(lines.len() + 4);
    if lines[0].time_ms >= MIN_GAP_MS {
        out.push(LyricLine::new(0, ""));
    }
    let n = lines.len();
    for i in 0..n {
        let l = &lines[i];
        out.push(l.clone());
        let Some(next) = lines.get(i + 1) else { continue };
        if !l.has_known_end() {
            continue;
        }
        let end = l.end_ms();
        if next.time_ms.saturating_sub(end) >= MIN_GAP_MS && next.time_ms > end && end > l.time_ms {
            out.push(LyricLine::new(end, ""));
        }
    }
    out
}

/// Where a trailing "(…)" opens, by character, if the line ends in one.
fn bracket_start(chars: &[char]) -> Option<usize> {
    if chars.last() != Some(&')') {
        return None;
    }
    let mut depth = 0i32;
    for i in (0..chars.len()).rev() {
        match chars[i] {
            ')' => depth += 1,
            '(' => {
                depth -= 1;
                if depth == 0 {
                    return (i > 0).then_some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn word_starting_at(words: &[LyricWord], offset: usize) -> Option<usize> {
    let mut at = 0;
    for (i, w) in words.iter().enumerate() {
        if at == offset {
            return Some(i);
        }
        if at > offset {
            return None;
        }
        at += w.text.chars().count() + 1;
    }
    None
}

/// A trailing "(answer)" bracket becomes the line's background vocal, with its own timing.
pub fn with_background_vocals(lines: Vec<LyricLine>) -> Vec<LyricLine> {
    lines
        .into_iter()
        .map(|l| {
            if l.background.is_some() || l.is_gap() {
                return l;
            }
            let chars: Vec<char> = l.text.chars().collect();
            let Some(open) = bracket_start(&chars) else { return l };
            let lead: String = chars[..open].iter().collect::<String>().trim_end().to_string();
            let backing: String = chars[open..].iter().collect::<String>().trim().to_string();
            if lead.is_empty() || !backing.chars().any(char::is_alphanumeric) {
                return l;
            }
            if l.words.is_empty() {
                let bg = LyricLine { sung_until_ms: l.sung_until_ms, ..LyricLine::new(l.time_ms, backing) };
                return LyricLine { text: lead, background: Some(Box::new(bg)), ..l };
            }
            match word_starting_at(&l.words, open) {
                Some(split) if split > 0 => {
                    let mut words = l.words.clone();
                    let backing_words = words.split_off(split);
                    let bg = LyricLine::new(backing_words[0].start_ms, backing).with_words(backing_words);
                    LyricLine { text: lead, words, background: Some(Box::new(bg)), ..l }
                }
                _ => l,
            }
        })
        .collect()
}

const MOSTLY_RIGHT: f32 = 0.85;

/// Which side each line is sung from, alternating as the voice changes; group lines stay left.
pub fn line_alignments(singers: &[Option<String>], types: &std::collections::HashMap<String, String>) -> Vec<Alignment> {
    let mut left = true;
    let mut last_voice: Option<&str> = None;
    let (mut rightward, mut placed) = (0usize, 0usize);
    let sides: Vec<Alignment> = singers
        .iter()
        .map(|singer| {
            let Some(singer) = singer.as_deref().filter(|s| !s.is_empty()) else { return Alignment::Start };
            let kind = types.get(singer).map(String::as_str).unwrap_or(match singer {
                "v1000" => "group",
                "v2000" => "other",
                _ => "person",
            });
            placed += 1;
            if kind == "group" {
                return Alignment::Start;
            }
            match last_voice {
                None => left = kind != "other",
                Some(v) if v != singer => left = !left,
                _ => {}
            }
            last_voice = Some(singer);
            if !left {
                rightward += 1;
            }
            if left { Alignment::Start } else { Alignment::End }
        })
        .collect();
    if placed == 0 || (rightward as f32 / placed as f32) < MOSTLY_RIGHT {
        return sides;
    }
    sides.into_iter().map(|s| if s == Alignment::Start { Alignment::End } else { Alignment::Start }).collect()
}

/// Genius's "[Chorus]" markers, rather than words to sing.
pub fn is_section_header(text: &str) -> bool {
    let t = text.trim();
    let n = t.chars().count();
    t.starts_with('[') && t.ends_with(']') && (3..=60).contains(&n)
}

/// The slice of `text` from character `from` to character `to`.
pub fn char_slice(text: &str, from: usize, to: usize) -> &str {
    let mut idx = text.char_indices().map(|(i, _)| i).chain(std::iter::once(text.len()));
    let start = idx.by_ref().nth(from).unwrap_or(text.len());
    let end = if to > from { text.char_indices().map(|(i, _)| i).chain(std::iter::once(text.len())).nth(to).unwrap_or(text.len()) } else { start };
    &text[start..end.max(start)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: u64, e: u64, raw: &str) -> TimedRun {
        TimedRun { start_ms: s, end_ms: e, raw: raw.into() }
    }

    #[test]
    fn runs_glue_into_words_with_syllables() {
        let words = words_from_runs(&[run(0, 100, "Hel"), run(100, 300, "lo "), run(300, 500, "world")], false);
        assert_eq!(words.len(), 2);
        assert_eq!(words[0].text, "Hello");
        assert_eq!(words[0].end_ms, 300);
        assert_eq!(words[0].syllables.len(), 2);
        assert_eq!(words[0].syllables[1].start_char, 3);
        assert_eq!(words[1].text, "world");
    }

    #[test]
    fn cjk_never_glues() {
        let words = words_from_runs(&[run(0, 100, "你 "), run(100, 200, "好")], false);
        assert_eq!(words.len(), 2);
    }

    #[test]
    fn background_bracket_splits() {
        let l = LyricLine::new(0, "Go now (go now)").with_words(vec![
            LyricWord::new(0, 100, "Go"),
            LyricWord::new(100, 200, "now"),
            LyricWord::new(300, 400, "(go"),
            LyricWord::new(400, 500, "now)"),
        ]);
        let out = with_background_vocals(vec![l]);
        assert_eq!(out[0].text, "Go now");
        assert_eq!(out[0].words.len(), 2);
        let bg = out[0].background.as_ref().unwrap();
        assert_eq!(bg.text, "(go now)");
        assert_eq!(bg.time_ms, 300);
    }

    #[test]
    fn gaps_and_notices() {
        let a = LyricLine { sung_until_ms: Some(2000), ..LyricLine::new(1000, "a") };
        let b = LyricLine::new(9000, "b");
        let out = with_instrumental_gaps(vec![a, b]);
        assert_eq!(out.iter().map(|l| l.time_ms).collect::<Vec<_>>(), [1000, 2000, 9000]);
        assert!(is_instrumental_notice(&[LyricLine::new(0, "纯音乐，请欣赏")]));
        assert!(!is_instrumental_notice(&[LyricLine::new(0, "hello")]));
    }

    #[test]
    fn duet_sides_alternate() {
        let types = std::collections::HashMap::from([("v1".to_string(), "person".to_string()), ("v2".to_string(), "person".to_string())]);
        let singers = [Some("v1".into()), Some("v2".into()), Some("v1".into()), None];
        assert_eq!(line_alignments(&singers, &types), [Alignment::Start, Alignment::End, Alignment::Start, Alignment::Start]);
    }

    #[test]
    fn char_slices() {
        assert_eq!(char_slice("héllo", 1, 3), "él");
        assert_eq!(char_slice("abc", 3, 3), "");
    }
}
