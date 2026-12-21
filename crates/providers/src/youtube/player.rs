//! Resolving a videoId to an audio URL (web: `playback/youtube/resolver.ts`).
//!
//! The web player had to speak SABR through Shaka because the browser can't
//! fetch googlevideo directly. Natively it can, so this asks the clients that
//! answer with **direct URLs** (VISIONOS first, as the web resolver measured
//! on 2026-10-15) and plays the file over HTTP range requests.
//!
//! The engine decodes AAC (and FLAC/MP3/Vorbis for other sources), so the
//! `audio/mp4` renditions are preferred: itag 141 (256 kbps, Premium) when
//! offered, else 140 (128 kbps).

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use super::{YouTube, parse::at};
use crate::http;

/// Stream URLs stay valid for hours; reuse them for 30 min (evicted on 401/403).
const STREAM_CACHE_TTL: Duration = Duration::from_secs(30 * 60);
const STREAM_CACHE_MAX: usize = 128;

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedStream {
    pub video_id: String,
    pub url: String,
    pub mime: String,
    pub codec: String,
    pub itag: u32,
    pub bitrate_kbps: u32,
    pub sample_rate_hz: Option<u32>,
    pub channels: Option<u32>,
    pub content_length: Option<u64>,
    pub duration_sec: Option<f64>,
    pub loudness_db: Option<f32>,
    pub client: &'static str,
}

#[derive(Debug)]
pub struct Unplayable {
    pub reason: String,
    pub age_gated: bool,
}

impl std::fmt::Display for Unplayable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for Unplayable {}

struct PlayerClient {
    name: &'static str,
    id: &'static str,
    version: &'static str,
    user_agent: &'static str,
    extra: fn() -> Value,
}

const CLIENTS: [PlayerClient; 2] = [
    PlayerClient {
        name: "VISIONOS",
        id: "101",
        version: "1.02",
        user_agent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15",
        extra: || json!({ "deviceMake": "Apple", "deviceModel": "RealityDevice17,1", "osName": "visionOS", "osVersion": "26.5.23O471" }),
    },
    PlayerClient {
        name: "ANDROID_VR",
        id: "28",
        version: "1.65.10",
        user_agent: "com.google.android.apps.youtube.vr.oculus/1.65.10 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip",
        extra: || json!({ "deviceMake": "Oculus", "deviceModel": "Quest 3", "osName": "Android", "osVersion": "12L", "androidSdkVersion": 32 }),
    },
];

const AGE_GATE: [&str; 4] = ["confirm your age", "age-restricted", "inappropriate for some users", "sign in to confirm"];

/// Why a refusal is about the track, not the client (resolver.ts permanentReason).
fn permanent_reason(status: &str, reason: &str) -> Option<(String, bool)> {
    let text = reason.to_lowercase();
    if AGE_GATE.iter().any(|p| text.contains(p)) {
        return Some(("This track is age-restricted. Sign in to YouTube Music to play it.".into(), true));
    }
    let msg = if text.contains("country") || text.contains("region") {
        "This track isn't available in your country"
    } else if text.contains("private") {
        "This track is private"
    } else if text.contains("terminated") {
        "The channel behind this track was terminated"
    } else if text.contains("premium") {
        "This track needs YouTube Music Premium"
    } else if status == "ERROR" && (text.contains("removed") || text.contains("no longer available") || text.contains("does not exist")) {
        "This track was removed from YouTube"
    } else {
        return None;
    };
    Some((msg.into(), false))
}

/// The best decodable audio format in a player response.
pub fn pick_audio(response: &Value) -> Option<(Value, String)> {
    let formats = at(response, "/streamingData/adaptiveFormats").as_array()?;
    let mut best: Option<&Value> = None;
    for f in formats {
        let mime = f["mimeType"].as_str().unwrap_or("");
        if !mime.starts_with("audio/mp4") || f["url"].as_str().is_none() {
            continue;
        }
        // Skip dubbed/auto-translated tracks: the original language is the music.
        if f.pointer("/audioTrack/audioIsDefault").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        let rate = f["bitrate"].as_u64().unwrap_or(0);
        if best.map(|b| b["bitrate"].as_u64().unwrap_or(0) < rate).unwrap_or(true) {
            best = Some(f);
        }
    }
    let f = best?.clone();
    let mime = f["mimeType"].as_str().unwrap_or("").to_string();
    Some((f, mime))
}

fn codec_of(mime: &str) -> String {
    mime.split("codecs=\"").nth(1).and_then(|c| c.split('"').next()).map(|c| {
        if c.starts_with("mp4a") { "aac".to_string() } else { c.split('.').next().unwrap_or(c).to_string() }
    })
    .unwrap_or_else(|| "aac".into())
}

impl YouTube {
    fn player_request(&self, client: &PlayerClient, video_id: &str, visitor: &str) -> Result<Value> {
        let mut c = json!({
            "clientName": client.name,
            "clientVersion": client.version,
            "hl": *self.hl.read(),
            "gl": *self.gl.read(),
            "visitorData": visitor,
            "userAgent": client.user_agent,
        });
        if let (Some(obj), Value::Object(extra)) = (c.as_object_mut(), (client.extra)()) {
            obj.extend(extra);
        }
        let body = json!({
            "context": { "client": c, "user": { "lockedSafetyMode": false } },
            "videoId": video_id,
            "contentCheckOk": true,
            "racyCheckOk": true,
            "playbackContext": { "contentPlaybackContext": { "html5Preference": "HTML5_PREF_WANTS" } },
        });
        let headers = [
            ("User-Agent", client.user_agent),
            ("X-YouTube-Client-Name", client.id),
            ("X-YouTube-Client-Version", client.version),
            ("X-Goog-Visitor-Id", visitor),
            ("Origin", "https://www.youtube.com"),
        ];
        http::post_json("https://www.youtube.com/youtubei/v1/player?prettyPrint=false", &headers, &body)
    }

    /// A fresh anonymous visitor id, from no account (`visitor_id` answers in
    /// a few hundred bytes).
    fn new_player_visitor(&self) -> Result<String> {
        let body = json!({ "context": { "client": { "clientName": "WEB_REMIX", "clientVersion": "1.20250219.01.00", "hl": "en", "gl": "US" } } });
        let resp = http::post_json("https://music.youtube.com/youtubei/v1/visitor_id?prettyPrint=false", &[("Origin", "https://music.youtube.com")], &body)?;
        let v = at(&resp, "/responseContext/visitorData").as_str().context("YouTube gave no visitor id")?.to_string();
        *self.player_visitor.write() = Some(v.clone());
        Ok(v)
    }

    /// Drops the stream visitor id, so the next stream asks with a new one.
    pub fn renew_player_visitor(&self) {
        *self.player_visitor.write() = None;
    }

    /// Warms up the anonymous visitor id and TLS connection in the background
    /// so the first song doesn't stall waiting for `/visitor_id`.
    pub fn prewarm_player_visitor(&self) -> Result<()> {
        let _ = self.player_visitor()?;
        Ok(())
    }

    fn player_visitor(&self) -> Result<String> {
        if let Some(v) = self.player_visitor.read().clone() {
            return Ok(v);
        }
        self.new_player_visitor()
    }

    /// Drops a cached stream URL (e.g. after googlevideo returned 401/403).
    pub fn invalidate_stream(&self, video_id: &str) {
        self.stream_cache.write().remove(video_id);
    }

    fn cached_stream(&self, video_id: &str) -> Option<ResolvedStream> {
        let now = Instant::now();
        let cache = self.stream_cache.read();
        cache.get(video_id).and_then(|(at, s)| (now.duration_since(*at) < STREAM_CACHE_TTL).then(|| s.clone()))
    }

    fn store_stream(&self, video_id: &str, stream: &ResolvedStream) {
        let now = Instant::now();
        let mut cache = self.stream_cache.write();
        if cache.len() >= STREAM_CACHE_MAX {
            cache.retain(|_, (at, _)| now.duration_since(*at) < STREAM_CACHE_TTL);
            if cache.len() >= STREAM_CACHE_MAX {
                if let Some(oldest) = cache.iter().min_by_key(|(_, (at, _))| *at).map(|(k, _)| k.clone()) {
                    cache.remove(&oldest);
                }
            }
        }
        cache.insert(video_id.to_string(), (now, stream.clone()));
    }

    /// A playable audio URL, served from the short-lived cache when available.
    /// Avoids a serial pre-flight `served()` probe; the audio source's actual
    /// first range request detects any 401/403 and triggers `resolve_stream_fresh`.
    pub fn resolve_stream(&self, video_id: &str) -> Result<ResolvedStream> {
        if let Some(s) = self.cached_stream(video_id) {
            return Ok(s);
        }
        let s = self.resolve_with(video_id, &CLIENTS)?;
        self.store_stream(video_id, &s);
        Ok(s)
    }

    /// Bypasses the stream cache and tries clients starting at `skip_clients`
    /// (used after googlevideo refused a URL with 401/403).
    pub fn resolve_stream_fresh(&self, video_id: &str, skip_clients: usize) -> Result<ResolvedStream> {
        self.invalidate_stream(video_id);
        let skip = skip_clients.min(CLIENTS.len() - 1);
        let s = self.resolve_with(video_id, &CLIENTS[skip..])?;
        self.store_stream(video_id, &s);
        Ok(s)
    }

    /// Walks the clients until one answers with a playable audio URL.
    fn resolve_with(&self, video_id: &str, clients: &[PlayerClient]) -> Result<ResolvedStream> {
        let visitor = self.player_visitor()?;
        let mut last = String::from("No YouTube client would play this track");
        let mut permanent: Option<(String, bool)> = None;
        for client in clients {
            let resp = match self.player_request(client, video_id, &visitor) {
                Ok(r) => r,
                Err(e) => {
                    last = format!("{}: {e:#}", client.name);
                    log::debug!("{last}");
                    continue;
                }
            };
            let status = at(&resp, "/playabilityStatus/status").as_str().unwrap_or("");
            let reason = at(&resp, "/playabilityStatus/reason").as_str().unwrap_or(status);
            if status == "OK" {
                if let Some((f, mime)) = pick_audio(&resp) {
                    return Ok(ResolvedStream {
                        video_id: video_id.into(),
                        url: f["url"].as_str().unwrap_or("").into(),
                        codec: codec_of(&mime),
                        mime,
                        itag: f["itag"].as_u64().unwrap_or(0) as u32,
                        bitrate_kbps: (f["averageBitrate"].as_u64().or(f["bitrate"].as_u64()).unwrap_or(0) / 1000) as u32,
                        sample_rate_hz: f["audioSampleRate"].as_str().and_then(|s| s.parse().ok()),
                        channels: f["audioChannels"].as_u64().map(|c| c as u32),
                        content_length: f["contentLength"].as_str().and_then(|s| s.parse().ok()),
                        duration_sec: f["approxDurationMs"].as_str().and_then(|s| s.parse::<f64>().ok()).map(|ms| ms / 1000.0),
                        loudness_db: at(&resp, "/playerConfig/audioConfig/loudnessDb").as_f64().map(|d| d as f32),
                        client: client.name,
                    });
                }
                last = format!("{}: no AAC stream in the response", client.name);
                continue;
            }
            if let Some(p) = permanent_reason(status, reason) {
                permanent = Some(p);
            }
            last = format!("{}: {status}: {reason}", client.name);
            log::debug!("{last}");
        }
        if let Some((reason, age_gated)) = permanent {
            bail!(Unplayable { reason, age_gated });
        }
        bail!(last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verdicts() {
        assert!(permanent_reason("LOGIN_REQUIRED", "Sign in to confirm your age").unwrap().1);
        assert_eq!(permanent_reason("UNPLAYABLE", "The page needs to be reloaded."), None);
        assert!(permanent_reason("UNPLAYABLE", "Not available in your country").is_some());
    }

    #[test]
    fn picks_the_best_aac() {
        let resp = json!({"streamingData": {"adaptiveFormats": [
            {"itag": 251, "mimeType": "audio/webm; codecs=\"opus\"", "bitrate": 160000, "url": "u251"},
            {"itag": 140, "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "bitrate": 130000, "url": "u140"},
            {"itag": 139, "mimeType": "audio/mp4; codecs=\"mp4a.40.5\"", "bitrate": 50000, "url": "u139"},
            {"itag": 137, "mimeType": "video/mp4; codecs=\"avc1\"", "bitrate": 4000000, "url": "v"}
        ]}});
        let (f, mime) = pick_audio(&resp).unwrap();
        assert_eq!(f["itag"], 140);
        assert_eq!(codec_of(&mime), "aac");
    }
}
