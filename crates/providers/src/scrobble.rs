//! Scrobbling (phone: `data/scrobbling/LastFM.kt`, `ListenBrainzManager.kt`).
//! When to scrobble is `state::scrobble`; this is the wire side.

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::http;

pub const LASTFM_API: &str = "https://ws.audioscrobbler.com/2.0/";

#[derive(Clone, Debug, PartialEq)]
pub struct Scrobble {
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub duration_sec: u32,
    /// Epoch seconds when the track started.
    pub started_at: i64,
}

/// Last.fm's API keys belong to the app (not the user), and the session key
/// to the user; both live in the keychain.
#[derive(Clone, Debug)]
pub struct LastFm {
    pub api_key: String,
    pub secret: String,
    pub session_key: Option<String>,
}

impl LastFm {
    /// `api_sig`: md5 of the sorted `keyvalue` pairs plus the secret.
    pub fn sign(params: &[(&str, String)], secret: &str) -> String {
        let mut sorted: Vec<&(&str, String)> = params.iter().filter(|(k, _)| *k != "format" && *k != "callback").collect();
        sorted.sort_by(|a, b| a.0.cmp(b.0));
        let mut base = String::new();
        for (k, v) in sorted {
            base.push_str(k);
            base.push_str(v);
        }
        base.push_str(secret);
        format!("{:x}", md5::compute(base.as_bytes()))
    }

    fn call(&self, method: &str, mut params: Vec<(&str, String)>, signed: bool) -> Result<Value> {
        params.push(("method", method.into()));
        params.push(("api_key", self.api_key.clone()));
        if signed {
            let sig = Self::sign(&params, &self.secret);
            params.push(("api_sig", sig));
        }
        params.push(("format", "json".into()));
        let form: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let v = http::post_form(LASTFM_API, &[], &form)?;
        if let Some(code) = v["error"].as_i64() {
            bail!("Last.fm error {code}: {}", v["message"].as_str().unwrap_or(""));
        }
        Ok(v)
    }

    /// Step one of desktop auth: a token the user approves in the browser.
    pub fn get_token(&self) -> Result<String> {
        let v = self.call("auth.getToken", vec![], true)?;
        v["token"].as_str().map(String::from).ok_or_else(|| anyhow::anyhow!("no token"))
    }

    pub fn auth_url(&self, token: &str) -> String {
        format!("https://www.last.fm/api/auth/?api_key={}&token={token}", self.api_key)
    }

    /// Step two, once approved: the session key and the user name.
    pub fn get_session(&self, token: &str) -> Result<(String, String)> {
        let v = self.call("auth.getSession", vec![("token", token.into())], true)?;
        let key = v.pointer("/session/key").and_then(Value::as_str).ok_or_else(|| anyhow::anyhow!("not approved yet"))?;
        let name = v.pointer("/session/name").and_then(Value::as_str).unwrap_or("").to_string();
        Ok((key.into(), name))
    }

    fn sk(&self) -> Result<String> {
        self.session_key.clone().ok_or_else(|| anyhow::anyhow!("Last.fm isn't connected"))
    }

    pub fn now_playing(&self, s: &Scrobble) -> Result<()> {
        let mut p = vec![("artist", s.artist.clone()), ("track", s.title.clone()), ("sk", self.sk()?)];
        // An unknown length is left out, never sent as 0.
        if s.duration_sec > 0 {
            p.push(("duration", s.duration_sec.to_string()));
        }
        if let Some(a) = s.album.as_ref().filter(|a| !a.trim().is_empty()) {
            p.push(("album", a.clone()));
        }
        self.call("track.updateNowPlaying", p, true).map(|_| ())
    }

    pub fn scrobble(&self, s: &Scrobble) -> Result<()> {
        let mut p = vec![
            ("artist", s.artist.clone()),
            ("track", s.title.clone()),
            ("timestamp", s.started_at.to_string()),
            ("sk", self.sk()?),
        ];
        // An unknown length is left out, never sent as 0.
        if s.duration_sec > 0 {
            p.push(("duration", s.duration_sec.to_string()));
        }
        if let Some(a) = s.album.as_ref().filter(|a| !a.trim().is_empty()) {
            p.push(("album", a.clone()));
        }
        let v = self.call("track.scrobble", p, true)?;
        // A 200 can still turn the scrobble away ("ignored"): say why.
        if v.pointer("/scrobbles/@attr/ignored").and_then(|n| n.as_i64().or_else(|| n.as_str().and_then(|s| s.parse().ok()))).unwrap_or(0) > 0 {
            let why = v.pointer("/scrobbles/scrobble/ignoredMessage/code").and_then(|c| c.as_str().map(String::from).or_else(|| c.as_i64().map(|n| n.to_string()))).unwrap_or_default();
            let reason = match why.as_str() {
                "1" => "artist ignored",
                "2" => "track ignored",
                "3" => "timestamp too old",
                "4" => "timestamp too new",
                "5" => "daily scrobble limit reached",
                _ => "ignored",
            };
            bail!("Last.fm ignored the scrobble ({reason}, code {why})");
        }
        Ok(())
    }
}

/// ListenBrainz takes the user's own token; no app key.
#[derive(Clone, Debug)]
pub struct ListenBrainz {
    pub token: String,
    pub api: String,
}

impl ListenBrainz {
    pub fn new(token: impl Into<String>) -> Self {
        Self { token: token.into(), api: "https://api.listenbrainz.org".into() }
    }

    fn submit(&self, kind: &str, s: &Scrobble) -> Result<()> {
        let mut listen = json!({
            "track_metadata": {
                "artist_name": s.artist,
                "track_name": s.title,
                "additional_info": { "media_player": "Sonora", "submission_client": "Sonora Desktop" }
            }
        });
        if s.duration_sec > 0 {
            listen["track_metadata"]["additional_info"]["duration_ms"] = json!(s.duration_sec as u64 * 1000);
        }
        if let Some(a) = &s.album {
            listen["track_metadata"]["release_name"] = json!(a);
        }
        if kind == "single" {
            listen["listened_at"] = json!(s.started_at);
        }
        let auth = format!("Token {}", self.token);
        http::post_json(&format!("{}/1/submit-listens", self.api), &[("Authorization", &auth)], &json!({ "listen_type": kind, "payload": [listen] }))?;
        Ok(())
    }

    pub fn now_playing(&self, s: &Scrobble) -> Result<()> {
        self.submit("playing_now", s)
    }

    pub fn scrobble(&self, s: &Scrobble) -> Result<()> {
        self.submit("single", s)
    }

    /// The token's user name, to confirm it in Settings.
    pub fn validate(&self) -> Result<String> {
        let auth = format!("Token {}", self.token);
        let v = http::get_json(&format!("{}/1/validate-token", self.api), &[("Authorization", &auth)])?;
        if v["valid"].as_bool() != Some(true) {
            bail!("ListenBrainz didn't accept the token");
        }
        Ok(v["user_name"].as_str().unwrap_or("").into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_is_sorted_md5() {
        // md5("api_keyAmethodBsecret")
        let sig = LastFm::sign(&[("method", "B".into()), ("api_key", "A".into()), ("format", "json".into())], "secret");
        assert_eq!(sig, format!("{:x}", md5::compute(b"api_keyAmethodBsecret")));
    }
}
