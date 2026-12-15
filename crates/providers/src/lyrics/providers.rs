//! Every provider (web `lyrics/providers.ts`, from shared/…/data/lyrics/<Name>.kt).
//! Each takes the cleaned query and answers with parsed lines, or `None` for
//! a miss. None of them fails loudly: a network error is a miss.

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use base64::Engine as _;
use regex::Regex;
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization as _;

use super::model::*;
use super::parse::*;

/// What every provider is asked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LyricsQuery {
    pub video_id: String,
    /// Already cleaned for search (`for_lyrics_search`).
    pub title: String,
    pub artist: String,
    pub duration_ms: u64,
    pub album: Option<String>,
    /// The recording, when known (BiniLyrics found it, or a previous lookup did).
    pub isrc: Option<String>,
    /// The Spotify track id, for a track played from Spotify.
    pub spotify_id: Option<String>,
}

impl LyricsQuery {
    fn seconds(&self) -> Option<u64> {
        (self.duration_ms > 0).then_some(self.duration_ms / 1000)
    }
}

// ---- HTTP ---------------------------------------------------------------------------------

fn agent() -> &'static ureq::Agent {
    static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
        ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(5)).timeout(Duration::from_secs(10)).user_agent(crate::http::CHROME_UA).build()
    });
    &AGENT
}

/// A GET that answers `None` for anything but a 2xx body.
pub fn lyrics_get(url: &str) -> Option<String> {
    match agent().get(url).set("Accept", "application/json, text/plain, */*").call() {
        Ok(resp) => resp.into_string().ok(),
        Err(e) => {
            let why = match e {
                ureq::Error::Status(code, _) => format!("HTTP {code}"),
                other => other.to_string(),
            };
            log::debug!("lyrics GET {}: {why}", crate::http::redact(url));
            None
        }
    }
}

/// `base` with its query parameters; `None`s and empty strings are left out.
pub fn url_with(base: &str, params: &[(&str, Option<String>)]) -> String {
    let mut url = url::Url::parse(base).expect("valid base url");
    {
        let mut q = url.query_pairs_mut();
        for (k, v) in params {
            if let Some(v) = v.as_deref().filter(|v| !v.is_empty()) {
                q.append_pair(k, v);
            }
        }
    }
    url.to_string().trim_end_matches('?').to_string()
}

fn s(v: impl ToString) -> Option<String> {
    Some(v.to_string())
}

fn json(body: Option<String>) -> Option<Value> {
    serde_json::from_str(&body?).ok()
}

/// Shared document fetches: one GET per URL per lookup, however many providers want it.
pub trait SharedGet: Sync {
    fn get(&self, url: &str) -> Option<String>;
}

fn from_ttml(ttml: Option<String>) -> Option<Parsed> {
    let ttml = ttml?;
    let lines = parse_ttml(&ttml);
    (!lines.is_empty()).then_some(Parsed { lines, ttml: Some(ttml) })
}

// ---- lrc.red -------------------------------------------------------------------------------

const LRC_RED: &str = "https://lrc.red/";
static ISRC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z]{2}[A-Z0-9]{3}\d{7}$").unwrap());

pub fn lrc_red_document(isrc: Option<&str>) -> Option<String> {
    let code = isrc?.trim().to_uppercase();
    ISRC.is_match(&code).then(|| format!("{LRC_RED}s/{code}.ttml"))
}

#[derive(Clone, Debug, Default)]
pub struct LrcRedHit {
    pub isrc: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub duration: Option<f64>,
}

const VERSION_WORDS: [&str; 21] = [
    "live", "remix", "remixed", "mix", "acoustic", "unplugged", "instrumental", "karaoke", "cappella", "acapella", "demo", "edit", "version", "cover", "sped", "slowed", "reverb", "nightcore", "lofi", "orchestral", "extended",
];
static BRACKETED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[(\[][^)\]]*[)\]]").unwrap());
static ARTIST_SEPARATORS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\s*(?:,|&|;|/|\s+and\s+|\s+x\s+|\s+with\s+|\s+feat\.?\s+|\s+ft\.?\s+)\s*").unwrap());

/// Lower case, accents off ("ROSÉ" is "rose"), letters and digits only.
fn normalized(value: &str) -> String {
    let stripped: String = value.nfd().filter(|c| !unicode_normalization::char::is_combining_mark(*c)).collect();
    let lower = stripped.to_lowercase();
    let spaced: String = lower.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn core_of(title: &str) -> String {
    let without = BRACKETED.replace_all(title, " ");
    let head = without.split(" - ").next().unwrap_or("");
    let n = normalized(head);
    if n.is_empty() { normalized(title) } else { n }
}

fn version_of(title: &str) -> HashSet<String> {
    let brackets: Vec<&str> = BRACKETED.find_iter(title).map(|m| m.as_str()).collect();
    let tail = title.find(" - ").map(|i| &title[i + 3..]).unwrap_or("");
    normalized(&format!("{} {tail}", brackets.join(" "))).split(' ').filter(|w| VERSION_WORDS.contains(w)).map(String::from).collect()
}

fn artists_of(artist: &str) -> HashSet<String> {
    ARTIST_SEPARATORS.split(artist).map(normalized).filter(|a| !a.is_empty()).collect()
}

/// The hit that is this recording, or `None`: every test a requirement, the closest length wins.
pub fn best_lrc_red_hit(hits: &[LrcRedHit], title: &str, artist: &str, duration_ms: u64) -> Option<LrcRedHit> {
    let wanted_title = core_of(title);
    let wanted_version = version_of(title);
    let wanted_artists = artists_of(artist);
    let secs = duration_ms as f64 / 1000.0;
    let distance = |h: &LrcRedHit| match (duration_ms > 0, h.duration) {
        (true, Some(d)) => (d - secs).abs(),
        _ => 0.0,
    };
    let mut passing: Vec<&LrcRedHit> = hits
        .iter()
        .filter(|h| {
            let Some(t) = h.title.as_deref().filter(|t| !t.is_empty()) else { return false };
            lrc_red_document(h.isrc.as_deref()).is_some()
                && core_of(t) == wanted_title
                && version_of(t) == wanted_version
                && (wanted_artists.is_empty() || artists_of(h.artist.as_deref().unwrap_or("")).iter().any(|a| wanted_artists.contains(a)))
                && distance(h) <= 3.0
        })
        .collect();
    passing.sort_by(|a, b| distance(a).total_cmp(&distance(b)));
    passing.first().map(|h| (*h).clone())
}

pub fn lrc_red(q: &LyricsQuery, get: &dyn SharedGet) -> Option<Parsed> {
    let known = lrc_red_document(q.isrc.as_deref());
    if let Some(url) = &known {
        if let Some(found) = from_ttml(get.get(url)) {
            return Some(found);
        }
    }
    let body = json(lyrics_get(&url_with(&format!("{LRC_RED}search.json"), &[("q", s(format!("{} {}", q.title, q.artist).trim()))])))?;
    let hits: Vec<LrcRedHit> = body["hits"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|h| LrcRedHit {
                    isrc: h["isrc"].as_str().map(String::from),
                    title: h["title"].as_str().map(String::from),
                    artist: h["artist"].as_str().map(String::from),
                    duration: h["duration"].as_f64(),
                })
                .collect()
        })
        .unwrap_or_default();
    let hit = best_lrc_red_hit(&hits, &q.title, &q.artist, q.duration_ms)?;
    let url = lrc_red_document(hit.isrc.as_deref())?;
    if Some(&url) == known.as_ref() {
        return None;
    }
    from_ttml(get.get(&url))
}

// ---- BiniLyrics ----------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct BiniHit {
    pub isrc: Option<String>,
    pub lyrics_url: Option<String>,
}

/// Which recording this is, without fetching its words: the ISRC every other source can use.
pub fn bini_identify(q: &LyricsQuery) -> Option<BiniHit> {
    let base = "https://lyrics-api.binimum.org/";
    let url = match &q.isrc {
        Some(isrc) => url_with(base, &[("isrc", Some(isrc.clone()))]),
        None => url_with(base, &[("track", s(&q.title)), ("artist", s(&q.artist)), ("album", q.album.clone()), ("duration", q.seconds().map(|v| v.to_string()))]),
    };
    let body = json(lyrics_get(&url))?;
    let first = body["results"].get(0)?;
    Some(BiniHit {
        isrc: first["isrc"].as_str().filter(|s| !s.is_empty()).map(String::from),
        lyrics_url: first["lyricsUrl"].as_str().filter(|s| !s.is_empty()).map(String::from),
    })
}

pub fn bini(q: &LyricsQuery, get: &dyn SharedGet, hit: Option<BiniHit>) -> Option<(Parsed, Option<String>)> {
    let found = hit.or_else(|| bini_identify(q))?;
    let parsed = from_ttml(get.get(found.lyrics_url.as_deref()?))?;
    Some((parsed, found.isrc))
}

// ---- BetterLyrics, Portato ------------------------------------------------------------------

fn better_lyrics_at(endpoint: &str, q: &LyricsQuery) -> Option<Parsed> {
    let body = lyrics_get(&url_with(endpoint, &[("s", s(&q.title)), ("a", s(&q.artist)), ("d", q.seconds().map(|v| v.to_string())), ("al", q.album.clone())]))?;
    parse_provider(&body)
}

pub fn better_lyrics(q: &LyricsQuery) -> Option<Parsed> {
    better_lyrics_at("https://lyrics-api.boidu.dev/getLyrics", q)
}

pub fn better_lyrics_portato(q: &LyricsQuery) -> Option<Parsed> {
    better_lyrics_at("https://lyrics-api.boidu.dev/qq/getLyrics", q)
}

// ---- Unison --------------------------------------------------------------------------------

pub fn unison_answer(body: &Value) -> Option<Parsed> {
    if body["success"].as_bool() != Some(true) {
        return None;
    }
    let data = &body["data"];
    let text = data["lyrics"].as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    if data["format"].as_str().is_some_and(|f| f.eq_ignore_ascii_case("ttml")) {
        return from_ttml(Some(text.to_string()));
    }
    if data["syncType"].as_str().is_some_and(|f| f.eq_ignore_ascii_case("plain")) {
        return Parsed::of(plain_lines(text));
    }
    let enhanced = parse_enhanced_lrc(text);
    Parsed::of(if enhanced.is_empty() { parse_lrc(text) } else { enhanced })
}

pub fn unison(q: &LyricsQuery) -> Option<Parsed> {
    let url = url_with(
        "https://unison.boidu.dev/lyrics",
        &[("song", s(&q.title)), ("artist", s(&q.artist)), ("album", q.album.clone()), ("duration", q.seconds().map(|v| v.to_string()))],
    );
    unison_answer(&json(lyrics_get(&url))?)
}

// ---- LyricsPlus ----------------------------------------------------------------------------

const MIRRORS: [&str; 2] = ["https://lyricsplus.prjktla.my.id", "https://lyricsplus.binimum.org"];
static LAST_GOOD_MIRROR: Mutex<Option<&'static str>> = Mutex::new(None);

pub fn parse_lyrics_plus(response: &Value) -> Vec<LyricLine> {
    let mut sung: Vec<(LyricLine, Value)> = Vec::new();
    for l in response["lyrics"].as_array().into_iter().flatten() {
        let Some(time) = l["time"].as_f64() else { continue };
        let time = time.max(0.0) as u64;
        let runs: Vec<TimedRun> = l["syllabus"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| {
                let start = s["time"].as_f64()?.max(0.0) as u64;
                Some(TimedRun { start_ms: start, end_ms: start + s["duration"].as_f64().unwrap_or(0.0).max(0.0) as u64, raw: s["text"].as_str()?.to_string() })
            })
            .collect();
        let words = words_from_runs(&runs, true);
        let built = if !words.is_empty() {
            let text = words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
            Some(LyricLine::new(time.min(words[0].start_ms), text).with_words(words))
        } else if let Some(text) = l["text"].as_str().map(str::trim).filter(|t| !t.is_empty()) {
            let duration = l["duration"].as_f64().unwrap_or(0.0);
            Some(LyricLine { sung_until_ms: (duration > 0.0).then(|| time + duration as u64), ..LyricLine::new(time, text) })
        } else {
            None
        };
        if let Some(b) = built {
            sung.push((b, l["element"].clone()));
        }
    }
    sung.sort_by_key(|(l, _)| l.time_ms);
    let mut types = std::collections::HashMap::new();
    if let Some(agents) = response["metadata"]["agents"].as_object() {
        for (id, agent) in agents {
            if let Some(kind) = agent["type"].as_str() {
                types.insert(agent["alias"].as_str().unwrap_or(id).to_string(), kind.to_string());
            }
        }
    }
    let singers: Vec<Option<String>> = sung.iter().map(|(_, e)| e["singer"].as_str().map(String::from)).collect();
    let sides = line_alignments(&singers, &types);
    with_instrumental_gaps(
        sung.into_iter()
            .zip(sides)
            .map(|((l, element), side)| {
                let opposite = element.as_array().is_some_and(|tags| tags.iter().any(|t| t == "opposite" || t == "right"));
                LyricLine { alignment: if side == Alignment::End || opposite { Alignment::End } else { Alignment::Start }, ..l }
            })
            .collect(),
    )
}

pub fn lyrics_plus(q: &LyricsQuery) -> Option<Parsed> {
    let last = *LAST_GOOD_MIRROR.lock().unwrap();
    let mut hosts: Vec<&'static str> = MIRRORS.to_vec();
    if let Some(l) = last {
        hosts.retain(|h| *h != l);
        hosts.insert(0, l);
    }
    // All at once; the first mirror with something usable wins.
    let (tx, rx) = std::sync::mpsc::channel();
    for host in hosts.iter().copied() {
        let tx = tx.clone();
        let q = q.clone();
        std::thread::spawn(move || {
            let url = url_with(
                &format!("{host}/v2/lyrics/get"),
                &[("title", s(&q.title)), ("artist", s(&q.artist)), ("duration", q.seconds().map(|v| v.to_string())), ("album", q.album.clone()), ("isrc", q.isrc.clone())],
            );
            let lines = json(lyrics_get(&url)).map(|b| parse_lyrics_plus(&b)).unwrap_or_default();
            let _ = tx.send((host, lines));
        });
    }
    drop(tx);
    for (host, lines) in rx {
        if !lines.is_empty() {
            *LAST_GOOD_MIRROR.lock().unwrap() = Some(host);
            return Some(Parsed { lines, ttml: None });
        }
    }
    None
}

// ---- YouTube -------------------------------------------------------------------------------

fn objects_named<'a>(node: &'a Value, name: &str, out: &mut Vec<&'a Value>) {
    match node {
        Value::Array(a) => a.iter().for_each(|n| objects_named(n, name, out)),
        Value::Object(o) => {
            for (k, v) in o {
                if k == name && v.is_object() {
                    out.push(v);
                }
                objects_named(v, name, out);
            }
        }
        _ => {}
    }
}

fn youtube_text(node: &Value) -> String {
    match node {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(youtube_text).collect(),
        Value::Object(o) => {
            if let Some(t) = o.get("text").and_then(Value::as_str) {
                return t.to_string();
            }
            if let Some(t) = o.get("simpleText").and_then(Value::as_str) {
                return t.to_string();
            }
            o.values().map(youtube_text).collect()
        }
        _ => String::new(),
    }
}

/// The Lyrics tab's browse id on a `next` response, matched by page type.
pub fn find_lyrics_browse_id(node: &Value) -> Option<String> {
    match node {
        Value::Array(a) => a.iter().find_map(find_lyrics_browse_id),
        Value::Object(o) => {
            let page_type = &node["browseEndpointContextSupportedConfigs"]["browseEndpointContextMusicConfig"]["pageType"];
            if let (Some(id), Some("MUSIC_PAGE_TYPE_TRACK_LYRICS")) = (o.get("browseId").and_then(Value::as_str), page_type.as_str()) {
                return Some(id.to_string());
            }
            o.values().find_map(find_lyrics_browse_id)
        }
        _ => None,
    }
}

fn find_array<'a>(node: &'a Value, name: &str) -> Option<&'a Vec<Value>> {
    match node {
        Value::Array(a) => a.iter().find_map(|c| find_array(c, name)),
        Value::Object(o) => o.get(name).and_then(Value::as_array).or_else(|| o.values().find_map(|v| find_array(v, name))),
        _ => None,
    }
}

fn millis(v: &Value) -> Option<u64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).filter(|f| f.is_finite() && *f >= 0.0).map(|f| f as u64)
}

/// YouTube Music's line-synced lyrics (the Android client's `timedLyricsData`).
pub fn timed_youtube_lyrics(data: &Value) -> Option<Vec<LyricLine>> {
    let entries = find_array(data, "timedLyricsData")?;
    let mut lines: Vec<LyricLine> = entries
        .iter()
        .filter_map(|e| {
            let text = e["lyricLine"].as_str()?.trim();
            if text.is_empty() {
                return None;
            }
            let start = millis(&e["cueRange"]["startTimeMilliseconds"])?;
            Some(LyricLine { sung_until_ms: millis(&e["cueRange"]["endTimeMilliseconds"]), ..LyricLine::new(start, text) })
        })
        .collect();
    lines.sort_by_key(|l| l.time_ms);
    (!lines.is_empty()).then_some(lines)
}

static VIDEO_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]{11}$").unwrap());

/// Timed lyrics from the Lyrics tab of the exact playing video; the plain shelf otherwise.
pub fn youtube_music(q: &LyricsQuery, yt: &crate::youtube::YouTube) -> Option<Parsed> {
    if !VIDEO_ID.is_match(&q.video_id) {
        return None;
    }
    let next = yt.call("next", json!({ "videoId": q.video_id, "isAudioOnly": true })).ok()?;
    let browse_id = find_lyrics_browse_id(&next)?;
    match yt.browse_as_android_music(&browse_id) {
        Ok(resp) => {
            if let Some(timed) = timed_youtube_lyrics(&resp) {
                return Parsed::of(timed);
            }
        }
        Err(e) => log::debug!("YouTube Music timed lyrics: {e:#}"),
    }
    let (text, _) = crate::youtube::parse::lyrics(&yt.browse(&browse_id, None).ok()?)?;
    Parsed::of(plain_lines(&text))
}

/// Timed captions for the exact playing video (`get_transcript`).
pub fn youtube_captions(q: &LyricsQuery, yt: &crate::youtube::YouTube) -> Option<Parsed> {
    if !VIDEO_ID.is_match(&q.video_id) {
        return None;
    }
    // A tiny protobuf: field 1, length, the video id.
    let mut raw = vec![10u8, q.video_id.len() as u8];
    raw.extend_from_slice(q.video_id.as_bytes());
    let params = base64::engine::general_purpose::STANDARD.encode(raw);
    let resp = yt.call("get_transcript", json!({ "params": params })).ok()?;
    let mut cues = Vec::new();
    objects_named(&resp, "transcriptCueRenderer", &mut cues);
    let mut lines: Vec<LyricLine> = cues
        .into_iter()
        .filter_map(|cue| {
            let start = millis(&cue["startOffsetMs"])?;
            let text = youtube_text(&cue["cue"]);
            let text = text.trim_matches(|c: char| c.is_whitespace() || c == '♪');
            (!text.is_empty()).then(|| LyricLine::new(start, text))
        })
        .collect();
    lines.sort_by_key(|l| l.time_ms);
    Parsed::of(lines)
}

// ---- KuGou ---------------------------------------------------------------------------------

static PARENTHETICAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[(（].*?[)）]").unwrap());
static KUGOU_STAMPED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[\d{2}:\d{2}\.\d{2,3}\].*").unwrap());
static KUGOU_CREDIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r".+\][^\[]+[:：].+").unwrap());
static KUGOU_STAMP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\d{2}:\d{2}\.\d{2,3}\]").unwrap());

fn strip_parenthetical(s: &str) -> String {
    let t = PARENTHETICAL.replace_all(s, "").trim().to_string();
    if t.is_empty() { s.to_string() } else { t }
}

/// KuGou files open and close with credit lines ("作词: …") stamped like lyrics; cut them.
pub fn strip_kugou_credits(lrc: &str) -> String {
    let lines: Vec<&str> = lrc.lines().filter(|l| KUGOU_STAMPED.is_match(l)).collect();
    if lines.is_empty() {
        return String::new();
    }
    let mut head = 0;
    for i in (0..=30.min(lines.len() - 1)).rev() {
        if KUGOU_CREDIT.is_match(lines[i]) {
            head = i + 1;
            break;
        }
    }
    let body = &lines[head..];
    let mut tail = 0;
    if !body.is_empty() {
        for i in 0..=30.min(body.len() - 1) {
            if KUGOU_CREDIT.is_match(body[body.len() - 1 - i]) {
                tail = i + 1;
                break;
            }
        }
    }
    body[..body.len() - tail].join("\n")
}

pub fn is_kugou_instrumental_notice(lrc: &str) -> bool {
    let lines: Vec<String> = lrc.lines().map(|l| KUGOU_STAMP.replace_all(l, "").trim().to_string()).filter(|l| !l.is_empty()).collect();
    !lines.is_empty() && lines.iter().all(|l| INSTRUMENTAL_NOTICE.is_match(l))
}

fn kugou_candidate(body: Option<Value>) -> Option<(String, String)> {
    let c = body?["candidates"].get(0)?.clone();
    let id = c["id"].as_str().map(String::from).or_else(|| c["id"].as_i64().map(|v| v.to_string()))?;
    Some((id, c["accesskey"].as_str()?.to_string()))
}

pub fn kugou(q: &LyricsQuery) -> Option<Parsed> {
    let album = q.album.as_deref().map(|a| format!(" {a}")).unwrap_or_default();
    let keyword = format!("{} - {}{album}", strip_parenthetical(&q.title), strip_parenthetical(&q.artist));
    let secs = (q.duration_ms / 1000) as i64;
    let songs = json(lyrics_get(&url_with(
        "https://mobileservice.kugou.com/api/v3/search/song",
        &[("version", s(9108)), ("plat", s(0)), ("pagesize", s(8)), ("showtype", s(0)), ("keyword", s(&keyword))],
    )));
    let mut infos: Vec<(String, i64)> = songs
        .as_ref()
        .and_then(|b| b["data"]["info"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|s| Some((s["hash"].as_str()?.to_string(), s["duration"].as_i64().unwrap_or(-1))))
        .filter(|(_, d)| secs <= 0 || (d - secs).abs() <= 8)
        .collect();
    infos.sort_by_key(|(_, d)| (d - secs).abs());
    let mut candidate = None;
    for (hash, _) in &infos {
        let url = url_with("https://lyrics.kugou.com/search", &[("ver", s(1)), ("man", s("yes")), ("client", s("pc")), ("hash", s(hash))]);
        candidate = kugou_candidate(json(lyrics_get(&url)));
        if candidate.is_some() {
            break;
        }
    }
    let candidate = candidate.or_else(|| {
        let duration = (secs > 0).then(|| (secs * 1000).to_string());
        let url = url_with("https://lyrics.kugou.com/search", &[("ver", s(1)), ("man", s("yes")), ("client", s("pc")), ("keyword", s(&keyword)), ("duration", duration)]);
        kugou_candidate(json(lyrics_get(&url)))
    })?;
    let url = url_with(
        "https://lyrics.kugou.com/download",
        &[("fmt", s("lrc")), ("charset", s("utf8")), ("client", s("pc")), ("ver", s(1)), ("id", Some(candidate.0)), ("accesskey", Some(candidate.1))],
    );
    let download = json(lyrics_get(&url))?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(download["content"].as_str()?).ok()?;
    let stripped = strip_kugou_credits(&String::from_utf8_lossy(&bytes));
    if is_kugou_instrumental_notice(&stripped) {
        return None;
    }
    Parsed::of(parse_lrc(&stripped))
}

// ---- LRCLIB --------------------------------------------------------------------------------

static LRCLIB_NOISE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\((?:from|feat\.?|official|lyrical|video|audio|remix)[^)]*\)|\[[^\]]*\]|\b(?:official (?:video|audio|music video)|lyrical|full song|4k video)\b").unwrap()
});

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn lrclib_clean(s: &str) -> String {
    let t = LRCLIB_NOISE.replace_all(s, " ");
    let t = squash(t.split(" | ").next().unwrap_or(""));
    if t.is_empty() { s.to_string() } else { t }
}

pub fn lrclib(q: &LyricsQuery) -> Option<Parsed> {
    let (title, artist) = (lrclib_clean(&q.title), lrclib_clean(&q.artist));
    let secs = q.duration_ms / 1000;
    let exact_url = url_with("https://lrclib.net/api/get", &[("track_name", s(&title)), ("artist_name", s(&artist)), ("duration", s(secs))]);
    let exact = json(lyrics_get(&exact_url)).and_then(|v| v["syncedLyrics"].as_str().filter(|s| !s.trim().is_empty()).map(String::from));
    let synced = exact.or_else(|| {
        let hits = json(lyrics_get(&url_with("https://lrclib.net/api/search", &[("track_name", s(&title)), ("artist_name", s(&artist))])))?;
        let mut hits: Vec<(&str, f64)> = hits
            .as_array()?
            .iter()
            .filter_map(|h| Some((h["syncedLyrics"].as_str().filter(|s| !s.trim().is_empty())?, h["duration"].as_f64().unwrap_or(0.0))))
            .collect();
        hits.sort_by(|a, b| (a.1 - secs as f64).abs().total_cmp(&(b.1 - secs as f64).abs()));
        hits.first().map(|h| h.0.to_string())
    })?;
    Parsed::of(parse_lrc(&synced))
}

// ---- Genius --------------------------------------------------------------------------------

static GENIUS_NOISE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s*[(\[]\s*(?:from|feat\.?|ft\.?|featuring|with|prod\.?|produced by|official|lyrical|video|audio|remix|music video|visualizer|mv|hd|4k|hq|full song)[^)\]]*[)\]]|\s*\b(?:official\s+(?:music\s+)?(?:video|audio)|lyrical(?:\s+video)?|full\s+song|4k\s+video|hd\s+video|music\s+video)\b").unwrap()
});
static GENIUS_PROD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(?:prod(?:uced)?\.?(?:\s+by)?)\s+.*$").unwrap());
static GENIUS_SYMBOLS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[♪♫★☆【】《》「」~_]").unwrap());
static EMBED_TAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\d*Embed\s*$").unwrap());
static ALSO_LIKE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\d*You might also like").unwrap());
static HTML_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->|<(/?)([a-zA-Z][a-zA-Z0-9]*)([^>]*?)(/?)>").unwrap());

fn genius_clean(s: &str) -> String {
    let t = GENIUS_SYMBOLS.replace_all(s, " ");
    let t = GENIUS_NOISE.replace_all(&t, " ");
    let t = GENIUS_PROD.replace_all(&t, " ");
    let t = squash(t.split(" | ").next().unwrap_or(""));
    if t.is_empty() { s.trim().to_string() } else { t }
}

/// Genius's page HTML to text: the lyric containers' text with `<br>` as
/// line breaks, leaving out what Genius marks as not part of the lyrics.
fn genius_text(html: &str) -> String {
    let excluded = |attrs: &str| {
        attrs.contains(r#"data-exclude-from-selection="true""#) || ["LyricsHeader__Container", "SongBioPreview", "InreadAd"].iter().any(|c| attrs.contains(c))
    };
    let mut out = String::new();
    let mut inside = false;
    let mut depth = 0usize; // elements open inside the container
    let mut skip_at: Option<usize> = None;
    let mut raw_skip: Option<String> = None; // inside <script>, <style>, <button>
    let mut last = 0;
    for m in HTML_TAG.captures_iter(html) {
        let whole = m.get(0).unwrap();
        if inside && skip_at.is_none() && raw_skip.is_none() {
            out.push_str(&html[last..whole.start()]);
        }
        last = whole.end();
        let Some(name) = m.get(2).map(|n| n.as_str().to_ascii_lowercase()) else { continue };
        let closing = !m[1].is_empty();
        let attrs = m.get(3).map(|a| a.as_str()).unwrap_or("");
        let void = !m[4].is_empty() || matches!(name.as_str(), "br" | "img" | "hr" | "input" | "meta" | "link" | "wbr");
        if let Some(tag) = &raw_skip {
            if closing && &name == tag {
                raw_skip = None;
            }
            continue;
        }
        if !inside {
            if !closing && name == "div" && attrs.contains(r#"data-lyrics-container="true""#) {
                inside = true;
                depth = 0;
            }
            continue;
        }
        if name == "br" {
            if skip_at.is_none() {
                out.push('\n');
            }
            continue;
        }
        if void {
            continue;
        }
        if !closing && matches!(name.as_str(), "script" | "style" | "button") {
            raw_skip = Some(name);
            continue;
        }
        if closing {
            if depth == 0 {
                inside = false;
                out.push('\n');
                continue;
            }
            depth -= 1;
            if skip_at == Some(depth) {
                skip_at = None;
            }
        } else {
            if skip_at.is_none() && excluded(attrs) {
                skip_at = Some(depth);
            }
            depth += 1;
        }
    }
    out
}

pub fn parse_genius_html(html: &str) -> Vec<LyricLine> {
    let text = decode_entities(&genius_text(html)).replace(['\u{a0}', '\u{200b}', '\u{feff}'], " ");
    let cleaned = ALSO_LIKE.replace_all(&text, "");
    let cleaned = EMBED_TAIL.replace(cleaned.trim(), "").trim().to_string();
    let mut out: Vec<LyricLine> = Vec::new();
    for raw in cleaned.split('\n') {
        let t = EMBED_TAIL.replace(raw.trim(), "").trim().to_string();
        if t.is_empty() {
            if out.last().is_some_and(|l| !l.text.is_empty()) {
                out.push(LyricLine::new(0, ""));
            }
        } else {
            out.push(LyricLine::new(0, t));
        }
    }
    while out.first().is_some_and(|l| l.text.is_empty()) {
        out.remove(0);
    }
    while out.last().is_some_and(|l| l.text.is_empty()) {
        out.pop();
    }
    out
}

fn genius_score(hit: &Value, t: &str, a: &str) -> Option<i32> {
    let ht = hit["title"].as_str().unwrap_or("").to_lowercase();
    let ha = hit["artist_names"].as_str().unwrap_or("").to_lowercase();
    let title_match = !t.is_empty() && (ht == t || ht.contains(t) || t.contains(&ht));
    let artist_match = !a.is_empty() && (ha == a || ha.contains(a) || a.contains(&ha));
    if !title_match && !artist_match {
        return None;
    }
    let mut score = if ht == t { 50 } else if title_match { 25 } else { 0 };
    if artist_match {
        score += if ha == a { 40 } else { 20 };
    }
    let path = hit["path"].as_str().unwrap_or("").to_lowercase();
    if path.contains("translation") && !t.contains("translation") {
        score -= 30;
    }
    if path.contains("tracklist") || path.contains("album-art") {
        score -= 50;
    }
    (score > 0).then_some(score)
}

pub fn genius(q: &LyricsQuery) -> Option<Parsed> {
    static BARE_BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*[(\[].*?[)\]]").unwrap());
    let title = genius_clean(&q.title);
    let artist = genius_clean(&q.artist);
    let bare: String = BARE_BRACKETS.replace_all(&title, " ").chars().map(|c| if c.is_alphanumeric() || c.is_whitespace() { c } else { ' ' }).collect();
    let bare = squash(&bare);
    let mut attempts: Vec<String> = Vec::new();
    let third = if bare.is_empty() { title.clone() } else { bare.clone() };
    for a in [format!("{artist} {title}").trim().to_string(), format!("{artist} {bare}").trim().to_string(), third] {
        if !attempts.contains(&a) {
            attempts.push(a);
        }
    }
    let t = if bare.is_empty() { title.to_lowercase() } else { bare.to_lowercase() };
    let a = artist.to_lowercase();
    for query in attempts {
        let Some(body) = json(lyrics_get(&url_with("https://genius.com/api/search/multi", &[("q", Some(query))]))) else { continue };
        let hits: Vec<&Value> = body["response"]["sections"]
            .as_array()
            .and_then(|s| s.iter().find(|x| x["type"] == "song"))
            .and_then(|s| s["hits"].as_array())
            .map(|h| h.iter().map(|x| &x["result"]).filter(|r| r.is_object()).collect())
            .unwrap_or_default();
        let mut scored: Vec<(&Value, i32)> = hits.into_iter().filter_map(|hit| genius_score(hit, &t, &a).map(|s| (hit, s))).collect();
        scored.sort_by(|x, y| y.1.cmp(&x.1));
        let Some(url) = scored.first().and_then(|(h, _)| h["url"].as_str()) else { continue };
        let lines = lyrics_get(url).map(|html| parse_genius_html(&html)).unwrap_or_default();
        if !lines.is_empty() {
            return Some(Parsed { lines, ttml: None });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Live: `cargo test -p providers zarz_finds_word_timed_lyrics -- --ignored`.
    #[test]
    #[ignore]
    fn zarz_finds_word_timed_lyrics() {
        let q = LyricsQuery { title: "Thinkin Bout You".into(), artist: "Frank Ocean".into(), duration_ms: 200_700, ..Default::default() };
        let found = zarz(&q).expect("lyrics");
        assert!(found.lines.len() > 20 && found.lines.iter().any(|l| !l.words.is_empty()));
    }

    fn fixture(name: &str) -> String {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../web/fixtures/lyrics").join(name);
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn lrc_red_fixtures() {
        let lines = parse_ttml(&fixture("lrc-red-document.ttml"));
        assert!(lines.iter().filter(|l| l.is_word_synced()).count() > 10, "word-synced lines");
        assert_eq!(lrc_red_document(Some("usum71703861")).as_deref(), Some("https://lrc.red/s/USUM71703861.ttml"));
        assert!(lrc_red_document(Some("nope")).is_none());
    }

    #[test]
    fn lrc_red_matching_needs_the_same_recording() {
        let hit = |t: &str, d: f64| LrcRedHit { isrc: Some("USUM71703861".into()), title: Some(t.into()), artist: Some("ROSÉ & Bruno Mars".into()), duration: Some(d) };
        let hits = [hit("APT. (Live)", 170.0), hit("APT.", 175.0), hit("APT.", 169.5)];
        let best = best_lrc_red_hit(&hits, "APT.", "Rose", 170_000).unwrap();
        assert_eq!(best.duration, Some(169.5));
        assert!(best_lrc_red_hit(&hits, "APT.", "Rose", 200_000).is_none());
    }

    #[test]
    fn provider_fixtures_parse() {
        for name in ["betterlyrics.json", "betterlyrics-portato.json"] {
            let parsed = parse_provider(&fixture(name)).unwrap_or_else(|| panic!("{name} parses"));
            assert!(parsed.lines.iter().any(|l| l.is_word_synced()), "{name} is word-synced");
        }
        let unison: Value = serde_json::from_str(&fixture("unison.json")).unwrap();
        assert!(unison_answer(&unison).is_some(), "unison");
        let plus: Value = serde_json::from_str(&fixture("lyricsplus-lyricsplus.prjktla.my.id.json")).unwrap();
        assert!(parse_lyrics_plus(&plus).iter().any(|l| l.is_word_synced()), "lyricsplus");
    }

    #[test]
    fn kugou_credits_and_notice() {
        let body: Vec<String> = (0..40).map(|i| format!("[{:02}:{:02}.00]line {i}", 1 + i / 60, i % 60)).collect();
        let lrc = format!("[00:00.00]歌名 - 歌手\n[00:00.50]作词：某人\n{}\n[03:30.00]制作人：某人", body.join("\n"));
        assert_eq!(strip_kugou_credits(&lrc), body.join("\n"));
        assert!(is_kugou_instrumental_notice("[00:00.00]纯音乐，请欣赏"));
    }

    #[test]
    fn genius_html() {
        let html = r#"<div data-lyrics-container="true"><div data-exclude-from-selection="true">Header</div>[Verse 1]<br/>Line <i>one</i><br>Line two<br><br>Line three</div><div>other</div><div data-lyrics-container="true">Last<br>4Embed</div>"#;
        let lines = parse_genius_html(html);
        let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["[Verse 1]", "Line one", "Line two", "", "Line three", "Last"]);
    }

    #[test]
    fn urls_skip_missing() {
        assert_eq!(url_with("https://x.test/a", &[("q", s("a b")), ("n", None), ("e", s(""))]), "https://x.test/a?q=a+b");
    }
}

// ---- matching a catalogue's own search ---------------------------------------------------------

/// Which candidate (title, artists, length in ms) is this recording: the
/// title's core and version must match, an artist overlap (or the length be
/// within 1.5 s), the length be within 3 s (where both are known); the
/// closest length wins.
pub fn best_candidate(candidates: &[(String, String, Option<u64>)], q: &LyricsQuery) -> Option<usize> {
    let wanted_title = core_of(&q.title);
    let wanted_version = version_of(&q.title);
    let wanted_artists = artists_of(&q.artist);
    let distance = |d: Option<u64>| match (q.duration_ms > 0, d) {
        (true, Some(d)) => (d as f64 - q.duration_ms as f64).abs() / 1000.0,
        _ => 0.0,
    };
    let artist_hit = |artist: &str| wanted_artists.is_empty() || artists_of(artist).iter().any(|a| wanted_artists.contains(a));
    candidates
        .iter()
        .enumerate()
        .filter(|(_, (title, artist, d))| {
            core_of(title) == wanted_title
                && version_of(title) == wanted_version
                // An artist credited in another script ("米津玄師" for "Kenshi
                // Yonezu") still matches on a near-exact length.
                && (artist_hit(artist) || (q.duration_ms > 0 && d.is_some() && distance(*d) <= 1.5))
                && distance(*d) <= 3.0
        })
        // A named artist beats a length-only match; then the closest length.
        .min_by(|a, b| (!artist_hit(&a.1.1), distance(a.1.2)).partial_cmp(&(!artist_hit(&b.1.1), distance(b.1.2))).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(i, _)| i)
}

// ---- Zarz-LRC (api.zarz.moe): Apple Music lyrics by Apple song id ----------------------------

/// Finds the song in Apple's public catalogue search, then asks Zarz for its TTML.
pub fn zarz(q: &LyricsQuery) -> Option<Parsed> {
    let term = format!("{} {}", core_of(&q.title), q.artist);
    let found = json(lyrics_get(&url_with("https://itunes.apple.com/search", &[("term", s(term)), ("entity", s("song")), ("limit", s(15))])))?;
    let hits = found["results"].as_array()?;
    let candidates: Vec<(String, String, Option<u64>)> = hits
        .iter()
        .map(|h| (h["trackName"].as_str().unwrap_or_default().to_string(), h["artistName"].as_str().unwrap_or_default().to_string(), h["trackTimeMillis"].as_u64()))
        .collect();
    let id = hits[best_candidate(&candidates, q)?]["trackId"].as_u64()?;
    from_ttml(lyrics_get(&url_with("https://api.zarz.moe/apple-music/lyrics", &[("id", s(id)), ("ttml", s("true"))])))
}

// ---- NetEase Cloud Music -----------------------------------------------------------------------

const NETEASE: &str = "https://music.163.com/api";

/// The NetEase song id for the query (shared: AMLL's database is keyed by it).
pub fn netease_id(q: &LyricsQuery, get: &dyn SharedGet) -> Option<u64> {
    let url = url_with(&format!("{NETEASE}/search/get"), &[("s", s(format!("{} {}", q.title, q.artist))), ("type", s(1)), ("limit", s(20))]);
    let body = json(get.get(&url))?;
    let songs = body.pointer("/result/songs")?.as_array()?;
    let candidates: Vec<(String, String, Option<u64>)> = songs
        .iter()
        .map(|song| {
            let artists = song["artists"].as_array().map(|a| a.iter().filter_map(|x| x["name"].as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
            (song["name"].as_str().unwrap_or("").to_string(), artists, song["duration"].as_u64())
        })
        .collect();
    songs.get(best_candidate(&candidates, q)?)?["id"].as_u64()
}

/// Strips NetEase's credit lines (`{"t":0,"c":[…]}`), which share the lyric text.
fn without_credits(lyric: &str) -> String {
    lyric.lines().filter(|l| !l.trim_start().starts_with('{')).collect::<Vec<_>>().join("\n")
}

/// Word-synced YRC (`[start,dur](start,dur,0)word …`) where there is one, else LRC.
pub fn netease(q: &LyricsQuery, get: &dyn SharedGet) -> Option<Parsed> {
    let id = netease_id(q, get)?;
    let url = url_with(&format!("{NETEASE}/song/lyric/v1"), &[("id", s(id)), ("lv", s(-1)), ("kv", s(-1)), ("tv", s(-1)), ("rv", s(-1)), ("yv", s(1)), ("ytv", s(1)), ("yrv", s(1))]);
    let body = json(lyrics_get(&url))?;
    let yrc = without_credits(body.pointer("/yrc/lyric").and_then(Value::as_str).unwrap_or(""));
    if !yrc.trim().is_empty() {
        let lines = parse_karaoke(&yrc);
        if lines.iter().any(|l| l.is_word_synced()) {
            return Parsed::of(lines);
        }
    }
    let lrc = without_credits(body.pointer("/lrc/lyric").and_then(Value::as_str).unwrap_or(""));
    Parsed::of(parse_lrc(&lrc))
}

// ---- AMLL TTML DB ------------------------------------------------------------------------------

/// The community's syllable-timed TTML (Apple Music-like Lyrics), keyed by
/// the NetEase song id, or by the Spotify id for a Spotify track.
pub fn amll(q: &LyricsQuery, get: &dyn SharedGet) -> Option<Parsed> {
    // (folder on GitHub, route on the database's own mirror, id)
    let mut keys: Vec<(&str, &str, String)> = Vec::new();
    if let Some(id) = &q.spotify_id {
        keys.push(("spotify-lyrics", "spotify", id.clone()));
    }
    if let Some(id) = netease_id(q, get) {
        keys.push(("ncm-lyrics", "ncm", id.to_string()));
    }
    keys.iter().find_map(|(folder, route, id)| {
        [format!("https://raw.githubusercontent.com/amll-dev/amll-ttml-db/main/{folder}/{id}.ttml"), format!("https://amll-ttml-db.stevexmh.net/{route}/{id}")]
            .iter()
            .find_map(|url| lyrics_get(url).filter(|t| t.contains("<tt")))
            .and_then(|ttml| from_ttml(Some(ttml)))
    })
}

// ---- PetitLyrics -------------------------------------------------------------------------------

/// Official Japanese lyrics, timed character by character (`WSY`) where the
/// uploader did, else by line, else plain.
pub fn petit_lyrics(q: &LyricsQuery) -> Option<Parsed> {
    let form = [
        ("key_title", q.title.as_str()),
        ("key_artist", q.artist.as_str()),
        ("maxCount", "10"),
        ("terminalType", "10"),
        ("clientAppId", "p1110417"),
        ("lyricsType", "3"),
    ];
    let body = agent().post("https://p0.petitlyrics.com/api/GetPetitLyricsData.php").send_form(&form).ok()?.into_string().ok()?;
    let tag = |block: &str, name: &str| -> Option<String> {
        let open = format!("<{name}>");
        let from = block.find(&open)? + open.len();
        let to = block[from..].find(&format!("</{name}>"))? + from;
        Some(block[from..to].to_string())
    };
    let songs: Vec<&str> = body.split("<song>").skip(1).collect();
    let candidates: Vec<(String, String, Option<u64>)> = songs
        .iter()
        .map(|b| (decode_entities(&tag(b, "title").unwrap_or_default()), decode_entities(&tag(b, "artist").unwrap_or_default()), tag(b, "duration").and_then(|d| d.parse().ok())))
        .collect();
    let song = songs.get(best_candidate(&candidates, q)?)?;
    let data = base64::engine::general_purpose::STANDARD.decode(tag(song, "lyricsData")?.trim()).ok()?;
    let text = String::from_utf8(data).ok()?;
    if text.trim_start().starts_with("<wsy>") {
        return Parsed::of(parse_wsy(&text));
    }
    let mut lines = parse_lrc(&text);
    if lines.is_empty() {
        lines = plain_lines(&text);
    }
    Parsed::of(lines)
}

/// PetitLyrics' WSY: `<line><linestring>…</linestring><word><starttime>ms</starttime>
/// <endtime>ms</endtime><wordstring>…</wordstring></word>…</line>`.
pub fn parse_wsy(doc: &str) -> Vec<LyricLine> {
    static LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<line>(.*?)</line>").unwrap());
    static WORD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<word>.*?<starttime>(-?\d+)</starttime>.*?<endtime>(-?\d+)</endtime>.*?<wordstring>(.*?)</wordstring>.*?</word>").unwrap());
    static TEXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<linestring>(.*?)</linestring>").unwrap());
    let mut rows = Vec::new();
    for line in LINE.captures_iter(doc) {
        let body = &line[1];
        let text = TEXT.captures(body).map(|c| decode_entities(c[1].trim())).unwrap_or_default();
        let runs: Vec<TimedRun> = WORD
            .captures_iter(body)
            .filter_map(|w| {
                let start: i64 = w[1].parse().ok()?;
                let end: i64 = w[2].parse().ok()?;
                (start >= 0).then(|| TimedRun { start_ms: start as u64, end_ms: end.max(start) as u64, raw: decode_entities(&w[3]) })
            })
            .collect();
        if text.is_empty() || runs.is_empty() {
            continue;
        }
        let words = words_from_runs(&runs, false);
        let first = runs[0].start_ms;
        let last = runs.iter().map(|r| r.end_ms).max().unwrap_or(first);
        rows.push(LyricLine { sung_until_ms: Some(last), ..LyricLine::new(first, text).with_words(words) });
    }
    rows.sort_by_key(|l| l.time_ms);
    with_instrumental_gaps(rows)
}

// ---- Spicy Lyrics ------------------------------------------------------------------------------

/// The developer API key (invite-only, the user's own), set from the keychain.
static SPICY_KEY: Mutex<Option<String>> = Mutex::new(None);

pub fn set_spicy_lyrics_key(key: Option<String>) {
    *SPICY_KEY.lock().unwrap() = key.filter(|k| !k.trim().is_empty());
}

pub fn has_spicy_lyrics_key() -> bool {
    SPICY_KEY.lock().unwrap().is_some()
}

fn spicy_get(path: &str, key: &str) -> Option<Value> {
    let resp = agent().get(&format!("https://api.spicylyrics.org{path}")).set("Authorization", &format!("Bearer {key}")).call();
    match resp {
        Ok(r) => r.into_json().ok(),
        Err(e) => {
            log::debug!("Spicy Lyrics {path}: {e}");
            None
        }
    }
}

/// Spicy Lyrics' developer API: community syllable syncs, else Apple Music's.
pub fn spicy_lyrics(q: &LyricsQuery) -> Option<Parsed> {
    let key = SPICY_KEY.lock().unwrap().clone()?;
    let id = match (&q.spotify_id, &q.isrc) {
        (Some(id), _) => id.clone(),
        (None, Some(isrc)) => isrc.clone(),
        _ => {
            let path = url_with("https://x.invalid/v1/tracks/search", &[("title", s(&q.title)), ("artist", s(&q.artist)), ("duration", q.seconds().map(|v| v.to_string()))]);
            let found = spicy_get(&path["https://x.invalid".len()..], &key)?;
            let items = found.pointer("/Body/results").or_else(|| found.pointer("/Body/tracks")).or_else(|| found.get("Body")).and_then(Value::as_array)?.clone();
            let candidates: Vec<(String, String, Option<u64>)> = items
                .iter()
                .map(|t| {
                    let artist = t["artists"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().or(x["name"].as_str())).collect::<Vec<_>>().join(", ")).or_else(|| t["artist"].as_str().map(String::from)).unwrap_or_default();
                    let d = t["duration"].as_f64().map(|s| (s * 1000.0) as u64).or(t["duration_ms"].as_u64());
                    (t["title"].as_str().or(t["name"].as_str()).unwrap_or("").to_string(), artist, d)
                })
                .collect();
            items.get(best_candidate(&candidates, q)?)?["id"].as_str()?.to_string()
        }
    };
    let body = spicy_get(&format!("/v1/lyrics/{id}"), &key)?;
    parse_spicy(body.get("Body")?)
}

/// `Syllable` (lead and background groups), `Line` or `Static` bodies.
pub fn parse_spicy(body: &Value) -> Option<Parsed> {
    let ms = |v: &Value| (v.as_f64().unwrap_or(0.0) * 1000.0).round().max(0.0) as u64;
    let content = body["Content"].as_array();
    let lines: Vec<LyricLine> = match body["Type"].as_str()? {
        "Syllable" => {
            let group = |g: &Value| -> Option<LyricLine> {
                let syllables = g["Syllables"].as_array()?;
                let runs: Vec<TimedRun> = syllables
                    .iter()
                    .map(|sy| {
                        let mut raw = sy["Text"].as_str().unwrap_or("").to_string();
                        if !sy["IsPartOfWord"].as_bool().unwrap_or(false) {
                            raw.push(' ');
                        }
                        TimedRun { start_ms: ms(&sy["StartTime"]), end_ms: ms(&sy["EndTime"]), raw }
                    })
                    .collect();
                let words = words_from_runs(&runs, true);
                let text = words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
                let start = runs.first().map(|r| r.start_ms).unwrap_or_else(|| ms(&g["StartTime"]));
                (!text.trim().is_empty()).then(|| LyricLine { sung_until_ms: Some(ms(&g["EndTime"])), ..LyricLine::new(start, text).with_words(words) })
            };
            content?
                .iter()
                .filter_map(|l| {
                    let mut line = group(&l["Lead"])?;
                    line.background = l["Background"].as_array().and_then(|b| b.first()).and_then(group).map(Box::new);
                    if l["OppositeAligned"].as_bool().unwrap_or(false) {
                        line.alignment = Alignment::End;
                    }
                    Some(line)
                })
                .collect()
        }
        "Line" => content?
            .iter()
            .filter_map(|l| {
                let text = l["Text"].as_str()?.trim().to_string();
                (!text.is_empty()).then(|| LyricLine { sung_until_ms: Some(ms(&l["EndTime"])), ..LyricLine::new(ms(&l["StartTime"]), text) })
            })
            .collect(),
        _ => body["Lines"].as_array()?.iter().filter_map(|l| l["Text"].as_str().or(l.as_str())).map(|t| LyricLine::new(0, t.trim())).collect(),
    };
    Parsed::of(with_instrumental_gaps(lines))
}

#[cfg(test)]
mod new_source_tests {
    use super::*;

    #[test]
    fn netease_yrc_after_credits() {
        let raw = "{\"t\":0,\"c\":[{\"tx\":\"作词: \"}]}\n[27360,1290](27360,240,0)I've (27600,90,0)been (27690,360,0)tryna (28050,600,0)call\n[30150,2610](30150,240,0)I've (30390,210,0)been";
        let lines = parse_karaoke(&without_credits(raw));
        let sung: Vec<&LyricLine> = lines.iter().filter(|l| !l.is_gap()).collect();
        assert_eq!(sung[0].text, "I've been tryna call");
        assert_eq!(sung[0].words.len(), 4);
        assert_eq!(sung[0].words[3].start_ms, 28050);
        assert_eq!(sung[0].sung_until_ms, Some(28650));
    }

    #[test]
    fn petit_wsy_characters() {
        let doc = "<wsy><linenum>1</linenum><line><linestring>夢なら</linestring><wordnum>3</wordnum><word><starttime>1184</starttime><chanum>1</chanum><endtime>1489</endtime><wordstring>夢</wordstring></word><word><starttime>1489</starttime><chanum>1</chanum><endtime>1638</endtime><wordstring>な</wordstring></word><word><starttime>1638</starttime><chanum>1</chanum><endtime>1752</endtime><wordstring>ら</wordstring></word></line></wsy>";
        let lines = parse_wsy(doc);
        let sung: Vec<&LyricLine> = lines.iter().filter(|l| !l.is_gap()).collect();
        assert_eq!(sung[0].text, "夢なら");
        assert_eq!(sung[0].time_ms, 1184);
        assert_eq!(sung[0].words.len(), 3, "kana and kanji don't glue");
        assert_eq!(sung[0].end_ms(), 1752);
    }

    #[test]
    fn spicy_syllables_words_and_background() {
        let body = serde_json::json!({
            "Type": "Syllable",
            "Content": [{
                "Type": "Vocal", "OppositeAligned": true,
                "Lead": { "StartTime": 1.0, "EndTime": 2.2, "Syllables": [
                    { "Text": "Hel", "StartTime": 1.0, "EndTime": 1.3, "IsPartOfWord": true },
                    { "Text": "lo", "StartTime": 1.3, "EndTime": 1.6, "IsPartOfWord": false },
                    { "Text": "there", "StartTime": 1.7, "EndTime": 2.2, "IsPartOfWord": false }
                ]},
                "Background": [{ "StartTime": 2.2, "EndTime": 2.6, "Syllables": [{ "Text": "(oh)", "StartTime": 2.2, "EndTime": 2.6, "IsPartOfWord": false }] }]
            }]
        });
        let parsed = parse_spicy(&body).unwrap();
        let line = parsed.lines.iter().find(|l| !l.is_gap()).unwrap();
        assert_eq!(line.text, "Hello there");
        assert_eq!(line.words[0].syllables.len(), 2);
        assert_eq!(line.alignment, Alignment::End);
        assert_eq!(line.background.as_ref().unwrap().text, "(oh)");
    }

    #[test]
    fn candidates_match_title_artist_and_length() {
        let q = LyricsQuery { video_id: String::new(), title: "Blinding Lights".into(), artist: "The Weeknd".into(), duration_ms: 200_040, album: None, isrc: None, spotify_id: None };
        let c = vec![
            ("Blinding Lights (Instrumental)".to_string(), "The Weeknd".to_string(), Some(202_104)),
            ("Blinding Lights".to_string(), "Someone Else".to_string(), Some(200_045)),
            ("Blinding Lights".to_string(), "The Weeknd".to_string(), Some(200_045)),
        ];
        assert_eq!(best_candidate(&c, &q), Some(2));
    }
}
