//! Every wire format the providers use, read into the lyric model (web
//! `lyrics/parse.ts`: TtmlLyrics.kt, EnhancedLrc.kt, LrcLib.parseLrc,
//! KaraokeLrc and ProviderLyrics.kt).

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use super::model::*;

fn re(p: &str) -> Regex {
    Regex::new(p).unwrap()
}

// ---- entities ----------------------------------------------------------------------------

static HEX_ENTITY: LazyLock<Regex> = LazyLock::new(|| re(r"&#x([0-9a-fA-F]+);"));
static DEC_ENTITY: LazyLock<Regex> = LazyLock::new(|| re(r"&#(\d+);"));

/// HTML-escaped text ("&#x27;" would otherwise be sung literally).
pub fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let code = |whole: &str, v: Option<u32>| v.and_then(char::from_u32).map(String::from).unwrap_or_else(|| whole.to_string());
    let s = HEX_ENTITY.replace_all(text, |c: &regex::Captures| code(&c[0], u32::from_str_radix(&c[1], 16).ok()));
    let s = DEC_ENTITY.replace_all(&s, |c: &regex::Captures| code(&c[0], c[1].parse().ok()));
    s.replace("&apos;", "'").replace("&quot;", "\"").replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

// ---- TTML ---------------------------------------------------------------------------------

/// TTML clock values: 27.395, 1:05.20, 1:02:03.4, or a number with s/ms.
pub fn ttml_time(value: Option<&str>) -> Option<u64> {
    let raw = value?.trim();
    if raw.is_empty() {
        return None;
    }
    if let Some(ms) = raw.strip_suffix("ms") {
        return ms.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0).map(|v| v as u64);
    }
    let raw = raw.strip_suffix('s').unwrap_or(raw);
    let parts: Vec<f64> = raw.split(':').map(|p| p.parse::<f64>()).collect::<Result<_, _>>().ok()?;
    if parts.len() > 3 || parts.iter().any(|p| !p.is_finite()) {
        return None;
    }
    let seconds = parts.iter().fold(0.0, |t, p| t * 60.0 + p);
    (seconds >= 0.0).then(|| (seconds * 1000.0) as u64)
}

/// An attribute by its local name, whichever prefix the document gave it.
fn attr<'a>(node: roxmltree::Node<'a, '_>, local: &str) -> Option<&'a str> {
    node.attributes().find(|a| a.name() == local).map(|a| a.value())
}

enum Piece {
    Text(String),
    Timed { text: String, start: u64, end: u64 },
}

fn has_timed_child(node: roxmltree::Node) -> bool {
    node.children().filter(|c| c.is_element()).any(|c| attr(c, "begin").is_some() || has_timed_child(c))
}

fn text_content(node: roxmltree::Node) -> String {
    node.descendants().filter(|d| d.is_text()).filter_map(|d| d.text()).collect()
}

fn collect(node: roxmltree::Node, out: &mut Vec<Piece>, backing: &mut Vec<Piece>, into_backing: bool) {
    for child in node.children() {
        if child.is_element() {
            let role = attr(child, "role").unwrap_or("");
            if role == "x-translation" || role == "x-roman" {
                continue;
            }
            let to_backing = into_backing || role == "x-bg";
            let begin = ttml_time(attr(child, "begin"));
            let end = ttml_time(attr(child, "end"));
            if let (Some(start), Some(end)) = (begin, end) {
                if !has_timed_child(child) {
                    let piece = Piece::Timed { text: text_content(child), start, end };
                    if to_backing { backing.push(piece) } else { out.push(piece) }
                    continue;
                }
            }
            if to_backing {
                let mut sink = Vec::new();
                collect(child, &mut sink, backing, true);
                backing.extend(sink);
            } else {
                collect(child, out, backing, false);
            }
        } else if child.is_text() {
            let text = child.text().unwrap_or("");
            if !text.is_empty() {
                if into_backing { backing.push(Piece::Text(text.into())) } else { out.push(Piece::Text(text.into())) }
            }
        }
    }
}

/// Glues syllables into words: whitespace, not the span boundary, ends a word.
fn merge_into_words(pieces: &[Piece]) -> Vec<LyricWord> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut syllables: Vec<LyricSyllable> = Vec::new();
    let (mut start, mut end) = (0u64, 0u64);
    let mut timed = false;
    let flush = |words: &mut Vec<LyricWord>, current: &mut String, syllables: &mut Vec<LyricSyllable>, timed: &mut bool, start: u64, end: u64| {
        let text = current.trim().to_string();
        current.clear();
        if !text.is_empty() && *timed {
            let len = text.chars().count();
            words.push(LyricWord { start_ms: start, end_ms: end, syllables: normalized_syllables(syllables, len), text });
        }
        syllables.clear();
        *timed = false;
    };
    for piece in pieces {
        match piece {
            Piece::Text(t) => {
                if t.trim().is_empty() {
                    flush(&mut words, &mut current, &mut syllables, &mut timed, start, end);
                } else if timed {
                    current.push_str(t);
                }
            }
            Piece::Timed { text, start: s, end: e } => {
                if text.trim().is_empty() {
                    continue;
                }
                if text.starts_with(char::is_whitespace) {
                    flush(&mut words, &mut current, &mut syllables, &mut timed, start, end);
                }
                if current.is_empty() {
                    start = *s;
                }
                let from = current.chars().count();
                current.push_str(text.trim());
                syllables.push(LyricSyllable { start_ms: *s, end_ms: *e, start_char: from, end_char: current.chars().count() });
                end = *e;
                timed = true;
                if text.ends_with(char::is_whitespace) {
                    flush(&mut words, &mut current, &mut syllables, &mut timed, start, end);
                }
            }
        }
    }
    flush(&mut words, &mut current, &mut syllables, &mut timed, start, end);
    words
}

fn join_words(words: &[LyricWord]) -> String {
    words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
}

fn line_from(p: roxmltree::Node) -> Option<LyricLine> {
    let (mut pieces, mut backing) = (Vec::new(), Vec::new());
    collect(p, &mut pieces, &mut backing, false);
    let words = merge_into_words(&pieces);
    let backing_words = merge_into_words(&backing);
    let background = (!backing_words.is_empty()).then(|| Box::new(LyricLine::new(backing_words[0].start_ms, join_words(&backing_words)).with_words(backing_words.clone())));
    if words.is_empty() {
        let text = text_content(p).trim().to_string();
        let begin = ttml_time(attr(p, "begin"))?;
        if text.is_empty() {
            return None;
        }
        let end = ttml_time(attr(p, "end")).filter(|e| *e > begin);
        return Some(LyricLine { sung_until_ms: end, ..LyricLine::new(begin, text) });
    }
    let begin = ttml_time(attr(p, "begin")).unwrap_or(words[0].start_ms);
    Some(LyricLine { background, ..LyricLine::new(begin.min(words[0].start_ms), join_words(&words)).with_words(words) })
}

pub fn parse_ttml(ttml: &str) -> Vec<LyricLine> {
    let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let Ok(doc) = roxmltree::Document::parse_with_options(ttml, options) else { return Vec::new() };
    let mut types = HashMap::new();
    for agent in doc.descendants().filter(|n| n.is_element() && n.tag_name().name() == "agent") {
        if let (Some(id), Some(kind)) = (attr(agent, "id"), attr(agent, "type")) {
            types.insert(id.to_string(), kind.to_string());
        }
    }
    let mut sung: Vec<(LyricLine, Option<String>)> = doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "p")
        .filter_map(|p| line_from(p).map(|l| (l, attr(p, "agent").filter(|a| !a.is_empty()).map(String::from))))
        .collect();
    sung.sort_by_key(|(l, _)| l.time_ms);
    let sides = line_alignments(&sung.iter().map(|(_, a)| a.clone()).collect::<Vec<_>>(), &types);
    with_instrumental_gaps(sung.into_iter().zip(sides).map(|((l, _), side)| LyricLine { alignment: side, ..l }).collect())
}

// ---- Enhanced (A2) LRC ---------------------------------------------------------------------

static A2_LINE: LazyLock<Regex> = LazyLock::new(|| re(r"^\[(\d{1,3}):(\d{2})[.:](\d{2,3})\](.*)$"));
static A2_WORD: LazyLock<Regex> = LazyLock::new(|| re(r"<(\d{1,3}):(\d{2})[.:](\d{2,3})>([^<]*)"));
const TAIL_MS: u64 = 800;

fn stamp(m: &str, s: &str, f: &str) -> u64 {
    let frac: u64 = f.parse().unwrap_or(0);
    let frac_ms = if f.len() == 3 { frac } else { frac * 10 };
    m.parse::<u64>().unwrap_or(0) * 60_000 + s.parse::<u64>().unwrap_or(0) * 1000 + frac_ms
}

/// Empty when the LRC carries no word stamps, so the caller can fall back to plain LRC.
pub fn parse_enhanced_lrc(lrc: &str) -> Vec<LyricLine> {
    struct Row {
        time: u64,
        words: Vec<(u64, String)>,
        plain: String,
    }
    let mut rows: Vec<Row> = lrc
        .lines()
        .filter_map(|l| A2_LINE.captures(l.trim()))
        .map(|c| Row {
            time: stamp(&c[1], &c[2], &c[3]),
            words: A2_WORD.captures_iter(&c[4]).map(|w| (stamp(&w[1], &w[2], &w[3]), w[4].to_string())).collect(),
            plain: c[4].trim().to_string(),
        })
        .collect();
    rows.sort_by_key(|r| r.time);
    if !rows.iter().any(|r| !r.words.is_empty()) {
        return Vec::new();
    }
    let mut lines = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        if row.words.is_empty() {
            let text = decode_entities(&row.plain);
            if !text.is_empty() {
                lines.push(LyricLine::new(row.time, text));
            }
            continue;
        }
        let last = row.words.last().unwrap().0;
        let line_end = rows.get(i + 1).map(|r| r.time).unwrap_or(last + TAIL_MS);
        let runs: Vec<TimedRun> = row
            .words
            .iter()
            .enumerate()
            .map(|(j, (start, raw))| TimedRun { start_ms: *start, end_ms: row.words.get(j + 1).map(|n| n.0).unwrap_or(line_end), raw: decode_entities(raw) })
            .collect();
        let words = words_from_runs(&runs, false);
        if words.is_empty() {
            continue;
        }
        lines.push(LyricLine::new(row.time.min(words[0].start_ms), join_words(&words)).with_words(words));
    }
    with_instrumental_gaps(lines)
}

// ---- plain LRC -------------------------------------------------------------------------------

static LRC_STAMP: LazyLock<Regex> = LazyLock::new(|| re(r"\[(\d{1,2}):(\d{2})[.:](\d{2,3})\]"));
static WORD_STAMP: LazyLock<Regex> = LazyLock::new(|| re(r"<(\d{1,3}):(\d{2})[.:](\d{2,3})>"));

pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    let mut all = Vec::new();
    for raw in lrc.lines() {
        let Some(first) = LRC_STAMP.captures(raw) else { continue };
        // `[00:12.00][00:45.00]Chorus` is one line sung at each stamp.
        let mut stamps = vec![stamp(&first[1], &first[2], &first[3])];
        let mut end = first.get(0).unwrap().end();
        while let Some(next) = LRC_STAMP.captures(&raw[end..]) {
            let m = next.get(0).unwrap();
            if m.start() != 0 {
                break;
            }
            stamps.push(stamp(&next[1], &next[2], &next[3]));
            end += m.end();
        }
        let mut body = &raw[end..];
        let mut alignment = Alignment::Start;
        if let Some(rest) = body.strip_prefix("<R>") {
            body = rest;
            alignment = Alignment::End;
        }
        let marks: Vec<(usize, usize, u64)> = WORD_STAMP.captures_iter(body).map(|c| {
            let m = c.get(0).unwrap();
            (m.start(), m.end(), stamp(&c[1], &c[2], &c[3]))
        }).collect();
        let runs: Vec<TimedRun> = marks
            .iter()
            .enumerate()
            .map(|(i, (_, after, start))| {
                let until = marks.get(i + 1).map(|n| n.0).unwrap_or(body.len());
                TimedRun { start_ms: *start, end_ms: marks.get(i + 1).map(|n| n.2).unwrap_or(*start), raw: body[*after..until].to_string() }
            })
            .collect();
        let text = WORD_STAMP.replace_all(body, "").trim().to_string();
        let words = if marks.is_empty() { Vec::new() } else { words_from_runs(&runs, false) };
        for at in stamps {
            all.push(LyricLine { alignment, ..LyricLine::new(at, text.clone()).with_words(words.clone()) });
        }
    }
    all.sort_by_key(|l| l.time_ms);
    let kept: Vec<LyricLine> = all
        .iter()
        .enumerate()
        .filter(|(i, l)| !l.text.is_empty() || all.get(i + 1).is_none_or(|n| n.time_ms.saturating_sub(l.time_ms) >= MIN_GAP_MS))
        .map(|(_, l)| l.clone())
        .collect();
    match kept.first() {
        Some(f) if !f.text.is_empty() && f.time_ms >= MIN_GAP_MS => std::iter::once(LyricLine::new(0, "")).chain(kept).collect(),
        _ => kept,
    }
}

// ---- QQ/QRC and NetEase YRC karaoke ---------------------------------------------------------

static KARAOKE_LINE: LazyLock<Regex> = LazyLock::new(|| re(r"^\[(\d{1,8}),(\d{1,8})\](.*)$"));
static PREFIX_WORD: LazyLock<Regex> = LazyLock::new(|| re(r"\((\d{1,8}),(\d{1,8})(?:,\d{1,8})?\)([^()]*)"));
static SUFFIX_WORD: LazyLock<Regex> = LazyLock::new(|| re(r"([^()]*)\((\d{1,8}),(\d{1,8})(?:,\d{1,8})?\)"));
static KARAOKE_TIME: LazyLock<Regex> = LazyLock::new(|| re(r"\(\d{1,8},\d{1,8}(?:,\d{1,8})?\)"));
static LYRIC_CONTENT: LazyLock<Regex> = LazyLock::new(|| re(r#"(?i)LyricContent\s*=\s*"([^"]*)""#));

fn karaoke_content(raw: &str) -> String {
    match LYRIC_CONTENT.captures(raw) {
        Some(c) if !c[1].is_empty() => c[1].replace("&quot;", "\"").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"),
        _ => raw.to_string(),
    }
}

pub fn looks_like_karaoke(raw: &str) -> bool {
    karaoke_content(raw).lines().any(|l| {
        KARAOKE_LINE.captures(l.trim()).is_some_and(|c| {
            let body = &c[3];
            !body.is_empty() && (PREFIX_WORD.is_match(body) || SUFFIX_WORD.is_match(body))
        })
    })
}

pub fn parse_karaoke(raw: &str) -> Vec<LyricLine> {
    let mut rows = Vec::new();
    for source in karaoke_content(raw).lines() {
        let Some(c) = KARAOKE_LINE.captures(source.trim()) else { continue };
        let line_start: u64 = c[1].parse().unwrap_or(0);
        let line_duration: u64 = c[2].parse().unwrap_or(0);
        let body = &c[3];
        let run = |text: &str, start: &str, duration: &str| {
            let s: u64 = start.parse().unwrap_or(0);
            TimedRun { start_ms: s, end_ms: s + duration.parse::<u64>().unwrap_or(0), raw: decode_entities(text) }
        };
        let prefixed = words_from_runs(&PREFIX_WORD.captures_iter(body).map(|m| run(&m[3], &m[1], &m[2])).collect::<Vec<_>>(), false);
        let suffixed = words_from_runs(&SUFFIX_WORD.captures_iter(body).map(|m| run(&m[1], &m[2], &m[3])).collect::<Vec<_>>(), false);
        let len = |w: &[LyricWord]| w.iter().map(|x| x.text.chars().count()).sum::<usize>();
        let words = if len(&prefixed) >= len(&suffixed) { prefixed } else { suffixed };
        if words.is_empty() {
            continue;
        }
        let text = decode_entities(&KARAOKE_TIME.replace_all(body, "")).trim().to_string();
        if text.is_empty() {
            continue;
        }
        let first = words[0].start_ms;
        rows.push(LyricLine {
            sung_until_ms: (line_duration > 0).then_some(line_start + line_duration),
            ..LyricLine::new(line_start.min(first), text).with_words(words)
        });
    }
    rows.sort_by_key(|l| l.time_ms);
    with_instrumental_gaps(rows)
}

// ---- whatever a provider sent -----------------------------------------------------------------

const CONTENT_KEYS: [&str; 14] = ["ttml", "ttmlContent", "lyrics", "lrc", "content", "text", "plainLyrics", "syncedLyrics", "line", "lines", "lyric", "data", "result", "response"];

fn extract(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(s) => {
            let text = s.trim();
            if let Ok(nested @ (Value::Object(_) | Value::Array(_))) = serde_json::from_str::<Value>(text) {
                return extract(&nested);
            }
            Some(text.to_string())
        }
        Value::Array(items) => {
            let joined: Vec<String> = items.iter().filter_map(extract).filter(|s| !s.is_empty()).collect();
            (!joined.is_empty()).then(|| joined.join("\n"))
        }
        Value::Object(o) => {
            let errored = o.get("isError") == Some(&Value::Bool(true))
                || o.get("ok") == Some(&Value::Bool(false))
                || o.get("error").is_some_and(|e| !matches!(e, Value::Null | Value::Bool(false)) && e.as_str() != Some(""));
            if errored {
                return None;
            }
            for key in CONTENT_KEYS {
                if let Some(found) = o.get(key).and_then(extract).filter(|s| !s.is_empty()) {
                    return Some(found);
                }
            }
            o.get("metadata").and_then(extract).or_else(|| o.get("words").and_then(extract))
        }
        Value::Bool(_) | Value::Number(_) => None,
    }
}

/// Providers sometimes wrap the lyric string in one or two JSON envelopes.
pub fn unwrap(raw: &str) -> Option<String> {
    let mut value = raw.replace('\u{feff}', "").trim().to_string();
    if value.starts_with("```") {
        let mut lines: Vec<&str> = value.lines().skip(1).collect();
        if lines.last().map(|l| l.trim()) == Some("```") {
            lines.pop();
        }
        value = lines.join("\n").trim().to_string();
    }
    if value.is_empty() {
        return None;
    }
    match serde_json::from_str::<Value>(&value) {
        Ok(v) => extract(&v).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        Err(_) => Some(value),
    }
}

fn unescape_ttml(value: &str) -> String {
    if value.to_lowercase().contains("&lt;tt") {
        value.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&apos;", "'").replace("&amp;", "&")
    } else {
        value.to_string()
    }
}

static NOT_FOUND: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(?:lyrics? (?:not found|unavailable)|error)\b"));
static LRC_TAG: LazyLock<Regex> = LazyLock::new(|| re(r"^\[[A-Za-z]+:.*\]$"));

/// Untimed text, one line each; LRC header tags dropped.
pub fn plain_lines(content: &str) -> Vec<LyricLine> {
    if NOT_FOUND.is_match(content) {
        return Vec::new();
    }
    content.lines().map(str::trim).filter(|l| !l.is_empty() && !LRC_TAG.is_match(l)).map(|l| LyricLine::new(0, l)).collect()
}

/// Lines from a provider, plus the original TTML when it sent Apple's.
#[derive(Clone, Debug, Default)]
pub struct Parsed {
    pub lines: Vec<LyricLine>,
    pub ttml: Option<String>,
}

impl Parsed {
    pub fn of(lines: Vec<LyricLine>) -> Option<Self> {
        lines.iter().any(|l| !l.text.trim().is_empty()).then_some(Self { lines, ttml: None })
    }
}

static TTML_ROOT: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)<tt(?:\s|>)|http://www\.w3\.org/ns/ttml"));

/// Turns any provider's body into lines (and keeps a TTML original).
pub fn parse_provider(raw: &str) -> Option<Parsed> {
    let content = unescape_ttml(&unwrap(raw)?);
    let (lines, ttml) = if TTML_ROOT.is_match(&content) {
        (parse_ttml(&content), Some(content.clone()))
    } else if looks_like_karaoke(&content) {
        (parse_karaoke(&content), None)
    } else if content.trim_start().starts_with('<') {
        (Vec::new(), None)
    } else {
        let mut lines = parse_enhanced_lrc(&content);
        if lines.is_empty() {
            lines = parse_lrc(&content);
        }
        if lines.is_empty() {
            lines = plain_lines(&content);
        }
        (lines, None)
    };
    lines.iter().any(|l| !l.text.trim().is_empty()).then_some(Parsed { lines, ttml })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ttml_words_syllables_background_and_duets() {
        let doc = r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata"><head><metadata><ttm:agent type="person" xml:id="v1"/><ttm:agent type="person" xml:id="v2"/></metadata></head><body><div>
<p begin="1.0" end="3.0" ttm:agent="v1"><span begin="1.0" end="1.4">Hel</span><span begin="1.4" end="1.8">lo</span> <span begin="2.0" end="2.5">there</span><span ttm:role="x-bg"><span begin="2.5" end="2.9">(oh)</span></span><span ttm:role="x-translation">Hola</span></p>
<p begin="10.0" end="11.0" ttm:agent="v2"><span begin="10.0" end="11.0">Again</span></p>
</div></body></tt>"#;
        let lines = parse_ttml(doc);
        let sung: Vec<&LyricLine> = lines.iter().filter(|l| !l.is_gap()).collect();
        assert_eq!(sung[0].text, "Hello there");
        assert_eq!(sung[0].words[0].syllables.len(), 2);
        assert_eq!(sung[0].background.as_ref().unwrap().text, "(oh)");
        assert_eq!(sung[1].alignment, Alignment::End);
        // A 7s break after the first line becomes a gap.
        assert!(lines.iter().any(|l| l.is_gap() && l.time_ms == 2900));
    }

    #[test]
    fn times() {
        assert_eq!(ttml_time(Some("1:05.20")), Some(65_200));
        assert_eq!(ttml_time(Some("27.395")), Some(27_395));
        assert_eq!(ttml_time(Some("1500ms")), Some(1500));
        assert_eq!(ttml_time(Some("2.5s")), Some(2500));
        assert_eq!(ttml_time(Some("x")), None);
    }

    #[test]
    fn enhanced_and_plain_lrc() {
        let lines = parse_enhanced_lrc("[00:01.00]<00:01.00>Let <00:01.50>down<00:02.00>\n[00:03.00]<00:03.00>Up");
        assert_eq!(lines[0].text, "Let down");
        assert_eq!(lines[0].words[1].start_ms, 1500);
        let plain = parse_lrc("[00:05.00]Hello\n[00:07.50][00:20.00]Chorus\n[00:09.00]\n[00:10.00]Next");
        let texts: Vec<&str> = plain.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["", "Hello", "Chorus", "Next", "Chorus"]);
    }

    #[test]
    fn karaoke_and_envelopes() {
        let qrc = "[1000,2000]Hel(1000,300)lo (1300,200)world(1500,500)";
        assert!(looks_like_karaoke(qrc));
        let lines = parse_karaoke(qrc);
        assert_eq!(lines[0].text, "Hello world");
        assert_eq!(lines[0].sung_until_ms, Some(3000));
        let wrapped = r#"{"lyrics":"[00:01.00]Hi\n[00:02.00]There"}"#;
        let parsed = parse_provider(wrapped).unwrap();
        assert_eq!(parsed.lines.len(), 2);
        assert!(parse_provider(r#"{"error":"not found"}"#).is_none());
        assert_eq!(decode_entities("it&#x27;s &amp; &#8217;"), "it's & ’");
    }
}
