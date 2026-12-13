//! Hi-Res modules: the web app's "addons" (`addons/*`, phone
//! `AddonClient.kt`). A module is an ordinary HTTP server answering
//! `/manifest.json`, `/search?q=` and `/stream/{id}` with JSON. Nothing of it
//! runs here. Parsing is lenient: an odd field costs that field.
//!
//! A module URL can carry a private token in its path or query, so the list
//! is kept in the OS keychain (`storage::Secrets`), never in settings.json.

use anyhow::{Context, Result, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::LazyLock;

use crate::http;
use crate::matcher::{self, Candidate};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModuleEntry {
    /// The URL as the user pasted it (…/manifest.json?…).
    pub url: String,
    pub enabled: bool,
    /// The chosen value of the manifest's `quality` setting, if it has one.
    pub quality: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub resources: Vec<String>,
    /// (value, label) pairs of the `quality` select.
    pub qualities: Vec<(String, String)>,
    pub downloads_allowed: bool,
    pub requires_auth: bool,
}

impl Manifest {
    pub fn display_name(&self) -> &str {
        if self.name.trim().is_empty() { &self.id } else { self.name.trim() }
    }

    pub fn declares(&self, resource: &str) -> bool {
        self.resources.iter().any(|r| r.eq_ignore_ascii_case(resource))
    }

    pub fn is_playable(&self) -> bool {
        self.resources.is_empty() || self.declares("search")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModuleTrack {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_sec: Option<u32>,
    pub artwork: Option<String>,
    pub format: String,
    pub audio_quality: String,
    pub stream_url: Option<String>,
    pub is_hi_res: bool,
    pub is_atmos: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Transport {
    File,
    Dash,
    Hls,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModuleStream {
    pub url: String,
    pub transport: Transport,
    pub codec: Option<String>,
    pub quality_text: String,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u32>,
    pub kbps: Option<u32>,
    pub encrypted: bool,
    pub provider: Option<String>,
    pub error: Option<String>,
}

// ---- Lenient readers --------------------------------------------------------------------

fn s(v: &Value) -> String {
    match v {
        Value::String(x) => x.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn opt(v: &Value) -> Option<String> {
    Some(s(v)).filter(|x| !x.trim().is_empty())
}

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(x) => x.trim().parse().ok(),
        _ => None,
    }
}

pub fn as_flag(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => Some(n.as_f64() != Some(0.0)),
        Value::String(x) => match x.trim().to_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Some(true),
            "0" | "false" | "no" | "off" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn query_value(v: &Value) -> Option<String> {
    match v {
        Value::String(x) if !x.trim().is_empty() => Some(x.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

pub fn parse_manifest(v: &Value) -> Manifest {
    let qualities = v["settings"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|st| st["key"].as_str() == Some("quality"))
        .and_then(|st| st["options"].as_array())
        .map(|opts| {
            let mut seen = std::collections::HashSet::new();
            opts.iter()
                .filter_map(|o| {
                    let value = query_value(&o["value"])?;
                    let label = query_value(&o["label"]).unwrap_or_else(|| value.clone());
                    seen.insert(value.clone()).then_some((value, label))
                })
                .collect::<Vec<_>>()
        })
        .filter(|q| q.len() > 1)
        .unwrap_or_default();
    Manifest {
        id: s(&v["id"]),
        name: s(&v["name"]),
        version: s(&v["version"]),
        description: s(&v["description"]),
        resources: v["resources"].as_array().map(|a| a.iter().map(s).filter(|x| !x.is_empty()).collect()).unwrap_or_default(),
        qualities,
        downloads_allowed: as_flag(&v["allowDownloads"]).unwrap_or(true),
        requires_auth: as_flag(&v["bitchordAuth"]).unwrap_or(false),
    }
}

static HI_RES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)hi[-_ ]?res|24[-_ ]?bit").unwrap());
static ATMOS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)atmos|dolby|eac3[_-]?joc|ec-?3").unwrap());
static KBPS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(\d{2,4})\s*kbps").unwrap());
static KHZ: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)([\d.]+)\s*kHz").unwrap());
static BITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(\d{1,2})\s*-?\s*bit").unwrap());

pub fn parse_search(v: &Value) -> Vec<ModuleTrack> {
    v["tracks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t.is_object())
        .map(|t| {
            let quality = s(&t["audioQuality"]);
            let format = s(&t["format"]);
            let modes = format!("{} {}", s(&t["audioMode"]), t["audioModes"].as_array().map(|a| a.iter().map(s).collect::<Vec<_>>().join(" ")).unwrap_or_default());
            ModuleTrack {
                id: s(&t["id"]),
                title: s(&t["title"]),
                artist: s(&t["artist"]),
                album: s(&t["album"]),
                duration_sec: num(&t["duration"]).filter(|d| *d > 0.0).map(|d| d as u32),
                artwork: opt(&t["artworkURL"]).or_else(|| opt(&t["albumArtworkURL"])),
                stream_url: opt(&t["streamURL"]),
                is_atmos: t["atmos"].as_bool() == Some(true) || ATMOS.is_match(&format!("{quality} {modes} {format}")),
                is_hi_res: HI_RES.is_match(&format!("{quality} {format}")),
                format,
                audio_quality: quality,
            }
        })
        .collect()
}

fn capture_num(re: &Regex, text: &str) -> Option<f64> {
    re.captures(text).and_then(|c| c[1].parse().ok())
}

pub fn parse_stream(v: &Value) -> ModuleStream {
    let format = s(&v["format"]);
    let quality_text = format!("{} {} {} {}", s(&v["quality"]), s(&v["streamQuality"]), s(&v["audioQuality"]), format);
    let transport = match opt(&v["manifest"]).or_else(|| opt(&v["mediaType"])).or_else(|| opt(&v["format"])).map(|x| x.to_lowercase()).as_deref() {
        Some("hls" | "m3u8" | "application/x-mpegurl" | "application/vnd.apple.mpegurl") => Transport::Hls,
        Some("dash" | "mpd" | "application/dash+xml") => Transport::Dash,
        _ => Transport::File,
    };
    let encrypted = match &v["encrypted"] {
        Value::Bool(b) => *b,
        Value::String(x) => !x.trim().is_empty() && !matches!(x.trim().to_lowercase().as_str(), "false" | "none"),
        _ => false,
    };
    // Some publishers state kHz where the field is specified in Hz.
    let rate = num(&v["sampleRate"]).map(|r| if r < 1000.0 { r * 1000.0 } else { r }).or_else(|| capture_num(&KHZ, &quality_text).map(|k| k * 1000.0));
    ModuleStream {
        url: s(&v["url"]),
        transport,
        codec: opt(&v["codec"]).or_else(|| opt(&v["fileCodec"])).map(|c| c.to_lowercase()),
        sample_rate_hz: rate.map(|r| r as u32),
        bit_depth: num(&v["bitDepth"]).or_else(|| capture_num(&BITS, &quality_text)).map(|b| b as u32),
        kbps: num(&v["bitrate"]).or_else(|| capture_num(&KBPS, &quality_text)).map(|b| b as u32),
        encrypted,
        provider: opt(&v["provider"]),
        error: opt(&v["error"]),
        quality_text: quality_text.trim().to_string(),
    }
}

/// The module's base: its URL without `manifest.json`, query kept (it configures the module).
pub fn base_url(raw: &str) -> Result<String> {
    let mut u = url::Url::parse(raw.trim()).context("not a URL")?;
    if !matches!(u.scheme(), "http" | "https") {
        bail!("modules are served over http(s)");
    }
    let mut path = u.path().trim_end_matches('/').to_string();
    if path.rsplit('/').next().is_some_and(|last| last.to_lowercase().ends_with(".json")) {
        path.truncate(path.rfind('/').unwrap_or(0));
    }
    u.set_path(&path);
    u.set_fragment(None);
    // Url keeps a lone "/" for an empty path; the endpoints add their own.
    Ok(u.to_string().replacen("/?", "?", 1).trim_end_matches('/').to_string())
}

fn endpoint(base: &str, segments: &[&str], params: &[(&str, &str)]) -> Result<String> {
    let mut u = url::Url::parse(base)?;
    {
        let mut path = u.path_segments_mut().map_err(|_| anyhow::anyhow!("bad module URL"))?;
        path.pop_if_empty();
        for seg in segments {
            path.push(seg);
        }
    }
    {
        let mut q = u.query_pairs_mut();
        for (k, v) in params {
            q.append_pair(k, v);
        }
    }
    Ok(u.to_string())
}

pub struct Module {
    pub entry: ModuleEntry,
    base: String,
    pub manifest: Manifest,
}

impl Module {
    pub fn connect(entry: ModuleEntry) -> Result<Self> {
        let base = base_url(&entry.url)?;
        let manifest = parse_manifest(&http::get_json(&endpoint(&base, &["manifest.json"], &[])?, &[])?);
        if manifest.requires_auth {
            bail!("{} needs BitChord addon auth, which this build doesn't include", manifest.display_name());
        }
        Ok(Self { entry, base, manifest })
    }

    fn params(&self) -> Vec<(&str, &str)> {
        self.entry.quality.as_deref().map(|q| vec![("quality", q)]).unwrap_or_default()
    }

    pub fn search(&self, query: &str) -> Result<Vec<ModuleTrack>> {
        let mut params = self.params();
        params.push(("q", query));
        Ok(parse_search(&http::get_json(&endpoint(&self.base, &["search"], &params)?, &[])?))
    }

    pub fn stream(&self, track: &ModuleTrack) -> Result<ModuleStream> {
        let mut st = parse_stream(&http::get_json(&endpoint(&self.base, &["stream", &track.id], &self.params())?, &[])?);
        if st.url.is_empty() {
            if let Some(fallback) = &track.stream_url {
                st.url = fallback.clone();
            }
        }
        if st.url.is_empty() {
            bail!(st.error.clone().unwrap_or_else(|| "The module had no stream for this track".into()));
        }
        if st.encrypted {
            bail!("The module's stream is encrypted");
        }
        Ok(st)
    }

    /// The module's copy of a recording, held to the phone's bar: a runtime
    /// within `tolerance_sec`, a shared artist, not a preview.
    pub fn find(&self, title: &str, artist: &str, album: Option<&str>, duration_sec: Option<u32>, tolerance_sec: u32) -> Result<Option<ModuleTrack>> {
        let rows = self.search(&format!("{title} {artist}"))?;
        let candidates: Vec<Candidate> = rows
            .iter()
            .map(|r| Candidate { title: r.title.clone(), artist: r.artist.clone(), album: Some(r.album.clone()), duration_sec: r.duration_sec, explicit: None })
            .collect();
        let target = Candidate { title: title.into(), artist: artist.into(), album: album.map(String::from), duration_sec, explicit: None };
        for (i, _) in matcher::ranked(&candidates, &target) {
            let row = &rows[i];
            let close = match (duration_sec, row.duration_sec) {
                (Some(a), Some(b)) => a.abs_diff(b) <= tolerance_sec,
                _ => true,
            };
            if close && matcher::shares_artist(artist, &row.artist) && !matcher::is_severe_mismatch(duration_sec, row.duration_sec) {
                return Ok(Some(row.clone()));
            }
        }
        Ok(None)
    }
}

// ---- DASH and HLS: a stream as an ordered list of URLs -----------------------------------

static ATTR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(\w+)="([^"]*)""#).unwrap());

fn attrs(tag: &str) -> std::collections::HashMap<String, String> {
    ATTR.captures_iter(tag).map(|c| (c[1].to_string(), c[2].replace("&amp;", "&"))).collect()
}

fn resolve(base: &str, rel: &str) -> String {
    url::Url::parse(base).and_then(|b| b.join(rel)).map(|u| u.to_string()).unwrap_or_else(|_| rel.to_string())
}

/// A single-audio-representation MPD with a SegmentTemplate (what Tidal serves):
/// the init segment, then every media segment, plus each segment's seconds.
pub fn dash_segments(mpd_url: &str, mpd: &str) -> Result<(Vec<String>, Vec<f64>)> {
    let tpl_start = mpd.find("<SegmentTemplate").context("no SegmentTemplate in the MPD")?;
    let tpl_end = mpd[tpl_start..].find('>').map(|i| tpl_start + i).context("bad MPD")?;
    let tpl = attrs(&mpd[tpl_start..tpl_end]);
    let rep_id = mpd.find("<Representation").map(|i| attrs(&mpd[i..i + mpd[i..].find('>').unwrap_or(0)])).and_then(|a| a.get("id").cloned()).unwrap_or_default();
    let base_url = mpd
        .find("<BaseURL>")
        .and_then(|i| mpd[i + 9..].find("</BaseURL>").map(|j| mpd[i + 9..i + 9 + j].to_string()))
        .map(|b| resolve(mpd_url, &b))
        .unwrap_or_else(|| mpd_url.to_string());
    let fill = |t: &str, number: Option<u64>, time: Option<u64>| {
        let mut out = t.replace("$RepresentationID$", &rep_id);
        if let Some(n) = number {
            out = out.replace("$Number$", &n.to_string());
        }
        if let Some(tm) = time {
            out = out.replace("$Time$", &tm.to_string());
        }
        resolve(&base_url, &out)
    };
    let timescale: f64 = tpl.get("timescale").and_then(|t| t.parse().ok()).unwrap_or(1.0);
    let start: u64 = tpl.get("startNumber").and_then(|t| t.parse().ok()).unwrap_or(1);
    let media = tpl.get("media").context("SegmentTemplate has no media")?;
    let mut urls = Vec::new();
    let mut durations = Vec::new();
    if let Some(init) = tpl.get("initialization") {
        urls.push(fill(init, None, None));
        durations.push(0.0);
    }
    let mut number = start;
    let mut time: u64 = 0;
    let timeline = &mpd[tpl_end..];
    let timeline = &timeline[..timeline.find("</SegmentTemplate>").unwrap_or(timeline.len())];
    for s_tag in timeline.split("<S ").skip(1) {
        let a = attrs(&format!("<S {s_tag}"));
        if let Some(t) = a.get("t").and_then(|t| t.parse().ok()) {
            time = t;
        }
        let d: u64 = a.get("d").and_then(|d| d.parse().ok()).context("segment without a duration")?;
        let repeats: i64 = a.get("r").and_then(|r| r.parse().ok()).unwrap_or(0);
        for _ in 0..=repeats.max(0) {
            urls.push(fill(media, Some(number), Some(time)));
            durations.push(d as f64 / timescale);
            number += 1;
            time += d;
        }
    }
    if urls.len() <= 1 {
        bail!("the MPD lists no segments");
    }
    Ok((urls, durations))
}

/// An HLS media playlist (or the first variant of a master playlist).
pub fn hls_segments(m3u8_url: &str) -> Result<(Vec<String>, Vec<f64>)> {
    let text = http::get_text(m3u8_url, &[])?;
    if text.contains("#EXT-X-STREAM-INF") {
        let variant = text.lines().skip_while(|l| !l.starts_with("#EXT-X-STREAM-INF")).nth(1).context("empty master playlist")?;
        return hls_segments(&resolve(m3u8_url, variant.trim()));
    }
    let mut urls = Vec::new();
    let mut durations = Vec::new();
    let mut pending = 0.0;
    for line in text.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            if let Some(uri) = attrs(rest).get("URI") {
                urls.push(resolve(m3u8_url, uri));
                durations.push(0.0);
            }
        } else if let Some(rest) = line.strip_prefix("#EXTINF:") {
            pending = rest.split(',').next().and_then(|d| d.parse().ok()).unwrap_or(0.0);
        } else if line.starts_with("#EXT-X-KEY") && !line.contains("METHOD=NONE") {
            bail!("the HLS stream is encrypted");
        } else if !line.is_empty() && !line.starts_with('#') {
            urls.push(resolve(m3u8_url, line));
            durations.push(pending);
        }
    }
    Ok((urls, durations))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Value {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../web/fixtures/addon").join(name);
        let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        v.get("body").cloned().unwrap_or(v)
    }

    #[test]
    fn manifest_search_stream() {
        let m = parse_manifest(&fixture("manifest.json"));
        assert_eq!(m.name, "Unified (P user)");
        assert!(m.is_playable() && m.declares("stream"));
        let rows = parse_search(&fixture("search-let-down.json"));
        assert_eq!(rows[0].title, "Let Down");
        assert_eq!(rows[0].duration_sec, Some(299));
        let st = parse_stream(&fixture("stream-let-down.json"));
        assert_eq!(st.transport, Transport::Dash);
        assert_eq!(st.codec.as_deref(), Some("flac"));
        assert_eq!(st.bit_depth, Some(16));
        assert!(!st.encrypted);
    }

    #[test]
    fn base_urls_keep_the_query() {
        assert_eq!(base_url("https://x.example/abc/manifest.json?sources=tidal").unwrap(), "https://x.example/abc?sources=tidal");
        assert_eq!(endpoint("https://x.example/abc?sources=tidal", &["search"], &[("q", "a b")]).unwrap(), "https://x.example/abc/search?sources=tidal&q=a+b");
    }

    #[test]
    fn dash_template() {
        let mpd = r#"<MPD><Period><AdaptationSet><Representation id="FLAC" codecs="flac"><SegmentTemplate timescale="44100" initialization="https://cdn/0.mp4" media="https://cdn/$Number$.mp4" startNumber="1"><SegmentTimeline><S d="176128" r="2"/><S d="1000"/></SegmentTimeline></SegmentTemplate></Representation></AdaptationSet></Period></MPD>"#;
        let (urls, durs) = dash_segments("https://cdn/m.mpd", mpd).unwrap();
        assert_eq!(urls.len(), 5);
        assert_eq!(urls[1], "https://cdn/1.mp4");
        assert_eq!(urls[4], "https://cdn/4.mp4");
        assert!((durs[1] - 3.9938).abs() < 0.001);
    }
}
