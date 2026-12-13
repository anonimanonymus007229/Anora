//! Spotify with the browser's own open.spotify.com session, the way the web
//! build's extension does it (web: `extension/lib/spotify.ts`): the `sp_dc`
//! cookie, handed over by the Sonora browser extension, mints the web
//! player's bearer token at `/api/token`, signed with a TOTP whose secret is
//! read out of the web player's current bundle (with a known one as the
//! fallback). No Spotify developer app or client ID is involved.
//!
//! The cookie lives in the OS keychain; the minted token only in memory.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use hmac::{Hmac, Mac};
use regex::Regex;
use storage::Secrets;

const WEB_PLAYER: &str = "https://open.spotify.com";
const KEY_COOKIE: &str = "spotify.sp_dc";
/// A desktop browser's agent: `/api/token` refuses obvious non-browsers.
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36";
const SECRET_TTL: Duration = Duration::from_secs(12 * 60 * 60);
const RETRY_AFTER: Duration = Duration::from_secs(60);

/// `DesktopSpotifyToken.TOTP_SECRETS`, the fallback when the bundle can't be read.
const KNOWN_SECRET: (u32, &[u32]) = (12, &[107, 81, 49, 57, 67, 93, 87, 81, 69, 67, 40, 93, 48, 50, 46, 91, 94, 113, 41, 47]);

#[derive(Clone, Debug)]
struct Secret {
    version: u32,
    codes: Vec<u32>,
}

struct Token {
    value: String,
    expires_at_ms: i64,
    cookie: String,
    client_id: Option<String>,
}

/// What the web player's current build says: its version, its newest TOTP
/// secret and the hashes of the GraphQL queries the library needs.
#[derive(Clone, Debug)]
struct WebPlayer {
    client_version: String,
    secret: Secret,
    hashes: HashMap<&'static str, String>,
}

/// The last hashes known to work (the extension's `KNOWN_HASHES`).
const KNOWN_HASHES: [(&str, &str); 4] = [
    ("libraryV3", "390c78e5b951029bad359785e69b07b536a509c581cbcd0aded5e5067f187455"),
    ("fetchPlaylist", "21ea11a6ac75a5f3e01fd365d29c18e0a4a8b7dc09f89bbb5d73910190c6acaf"),
    ("fetchLibraryTracks", "087278b20b743578a6262c2b0b4bcd20d879c503cc359a2285baf083ef944240"),
    ("profileAttributes", "08ffb4730af3746e04a8301396f20875dbbce10c75243803091a9274eacc8ac0"),
];
const PATHFINDER: &str = "https://api-partner.spotify.com/pathfinder/v2/query";
const CLIENT_TOKEN: &str = "https://clienttoken.spotify.com/v1/clienttoken";

static PLAYER: Mutex<Option<(WebPlayer, Instant)>> = Mutex::new(None);
static CLIENT: Mutex<Option<(String, Instant)>> = Mutex::new(None);
static TOKEN: Mutex<Option<Token>> = Mutex::new(None);
static FAILED_AT: Mutex<Option<Instant>> = Mutex::new(None);

// ---- The cookie --------------------------------------------------------------------

/// Stores the `sp_dc` cookie. Returns whether it differs from the one kept before.
pub fn use_cookie(sp_dc: &str) -> Result<bool> {
    let sp_dc = sp_dc.trim();
    if sp_dc.len() < 20 || !sp_dc.bytes().all(|b| b.is_ascii_graphic() && b != b';') {
        bail!("that isn't an sp_dc cookie");
    }
    if declined() {
        Secrets.set(KEY_OFFERED, sp_dc)?;
        return Ok(false);
    }
    if cookie().as_deref() == Some(sp_dc) {
        return Ok(false);
    }
    Secrets.set(KEY_COOKIE, sp_dc)?;
    *TOKEN.lock().unwrap() = None;
    *FAILED_AT.lock().unwrap() = None;
    Ok(true)
}

const KEY_OFFERED: &str = "spotify.sp_dc.offered";
const KEY_DECLINED: &str = "spotify.browser_declined";

/// The user signed out in the app: hand-offs are kept aside, not used.
pub fn declined() -> bool {
    Secrets.get(KEY_DECLINED).is_some()
}

pub fn decline() {
    let _ = Secrets.set(KEY_DECLINED, "1");
    sign_out();
}

/// Follows the browser again with the last cookie it offered. Returns whether one was there.
pub fn accept() -> Result<bool> {
    Secrets.delete(KEY_DECLINED);
    match Secrets.get(KEY_OFFERED) {
        Some(sp_dc) => {
            Secrets.delete(KEY_OFFERED);
            use_cookie(&sp_dc)?;
            Ok(true)
        }
        None => Ok(false),
    }
}

pub fn cookie() -> Option<String> {
    Secrets.get(KEY_COOKIE)
}

pub fn signed_in() -> bool {
    cookie().is_some()
}

pub fn sign_out() {
    Secrets.delete(KEY_COOKIE);
    *TOKEN.lock().unwrap() = None;
    *CLIENT.lock().unwrap() = None;
}

// ---- The web player's secret ----------------------------------------------------------

fn get_text(url: &str) -> Option<String> {
    crate::agent().get(url).set("User-Agent", USER_AGENT).call().ok()?.into_string().ok()
}

/// A JavaScript string literal's body, unescaped (`unescapeJs`).
pub fn unescape_js(body: &str) -> String {
    let mut out = String::new();
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let Some(e) = chars.next() else { break };
        match e {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'b' => out.push('\u{8}'),
            'f' => out.push('\u{c}'),
            'v' => out.push('\u{b}'),
            '0' => out.push('\0'),
            'x' => {
                let hex: String = chars.by_ref().take(2).collect();
                out.extend(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32));
            }
            'u' => {
                let hex: String = if chars.peek() == Some(&'{') {
                    chars.next();
                    chars.by_ref().take_while(|c| *c != '}').collect()
                } else {
                    chars.by_ref().take(4).collect()
                };
                out.extend(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32));
            }
            other => out.push(other),
        }
    }
    out
}

/// `{secret:'…',version:61}` as the bundle declares them, newest first.
fn secrets_in(script: &str) -> Vec<Secret> {
    let mut found = Vec::new();
    for pattern in [r#"\{secret:'((?:\\.|[^'\\])*)',version:(\d+)\}"#, r#"\{secret:"((?:\\.|[^"\\])*)",version:(\d+)\}"#] {
        let re = Regex::new(pattern).expect("static regex");
        for m in re.captures_iter(script) {
            let codes = unescape_js(&m[1]).chars().map(|c| c as u32).collect();
            if let Ok(version) = m[2].parse() {
                found.push(Secret { version, codes });
            }
        }
    }
    found.sort_by(|a, b| b.version.cmp(&a.version));
    found
}

/// `"libraryV3","query","<64 hex>"` as the bundle declares a query.
fn query_hash_in(script: &str, op: &str) -> Option<String> {
    let re = Regex::new(&format!(r#"["']{op}["']\s*,\s*["']query["']\s*,\s*["']([0-9a-f]{{64}})["']"#)).ok()?;
    re.captures(script).map(|c| c[1].to_string())
}

fn read_web_player() -> WebPlayer {
    let html = get_text(&format!("{WEB_PLAYER}/")).unwrap_or_default();
    let client_version = Regex::new(r#"<script id="appServerConfig" type="text/plain">([^<]+)</script>"#)
        .ok()
        .and_then(|re| re.captures(&html).map(|c| c[1].to_string()))
        .and_then(|b64| base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64.trim()).ok())
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|v| v["clientVersion"].as_str().map(String::from))
        .unwrap_or_else(|| "1.2.77.0".into());
    let bundle_re = Regex::new(r"https://open\.spotifycdn\.com/cdn/build/web-player/web-player\.[0-9a-f]+\.js").expect("static regex");
    let bundle = bundle_re.find(&html).and_then(|m| get_text(m.as_str())).unwrap_or_default();
    let secret = secrets_in(&bundle).into_iter().next().unwrap_or_else(|| {
        log::warn!("Spotify: couldn't read the web player's secret; using the known one");
        Secret { version: KNOWN_SECRET.0, codes: KNOWN_SECRET.1.to_vec() }
    });
    let hashes = KNOWN_HASHES.iter().map(|(op, known)| (*op, query_hash_in(&bundle, op).unwrap_or_else(|| known.to_string()))).collect();
    WebPlayer { client_version, secret, hashes }
}

fn web_player(force: bool) -> WebPlayer {
    let mut cached = PLAYER.lock().unwrap();
    if !force {
        if let Some((p, at)) = cached.as_ref() {
            if at.elapsed() < SECRET_TTL {
                return p.clone();
            }
        }
    }
    let p = read_web_player();
    *cached = Some((p.clone(), Instant::now()));
    p
}

fn secret(force: bool) -> Secret {
    web_player(force).secret
}

// ---- TOTP ----------------------------------------------------------------------------

/// Six digits over HMAC-SHA-1 in thirty-second steps; the key is the secret's
/// codes XORed with their index, written out as decimal numbers.
pub fn totp(codes: &[u32], epoch_ms: i64) -> String {
    let key: String = codes.iter().enumerate().map(|(i, c)| (c ^ ((i as u32 % 33) + 9)).to_string()).collect();
    let counter = (epoch_ms / 1000 / 30) as u64;
    let mut mac = Hmac::<sha1::Sha1>::new_from_slice(key.as_bytes()).expect("HMAC takes any key");
    mac.update(&counter.to_be_bytes());
    let hash = mac.finalize().into_bytes();
    let offset = (hash[hash.len() - 1] & 0x0f) as usize;
    let binary = (u32::from(hash[offset] & 0x7f) << 24)
        | (u32::from(hash[offset + 1]) << 16)
        | (u32::from(hash[offset + 2]) << 8)
        | u32::from(hash[offset + 3]);
    format!("{:06}", binary % 1_000_000)
}

// ---- The token ------------------------------------------------------------------------

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// The web player's bearer for the signed-in user, or `None` without a cookie.
/// Whether Spotify still accepts the kept `sp_dc`, asked fresh: `Some(false)`
/// only when Spotify says the session is over, `None` when it couldn't be asked.
pub fn session_alive() -> Option<bool> {
    let cookie = cookie()?;
    let s = secret(false);
    let code = totp(&s.codes, now_ms());
    let url = format!("{WEB_PLAYER}/api/token?reason=init&productType=web-player&totp={code}&totpServer={code}&totpVer={}", s.version);
    let (status, v): (u16, serde_json::Value) = match crate::agent()
        .get(&url)
        .set("User-Agent", USER_AGENT)
        .set("Cookie", &format!("sp_dc={cookie}"))
        .set("Accept", "application/json")
        .call()
    {
        Ok(r) => (r.status(), r.into_json().unwrap_or_default()),
        Err(ureq::Error::Status(code, r)) => (code, r.into_json().unwrap_or_default()),
        Err(_) => return None,
    };
    if status == 401 || v["isAnonymous"].as_bool() == Some(true) {
        return Some(false);
    }
    v["accessToken"].is_string().then_some(true)
}

pub fn access_token() -> Result<Option<String>> {
    let Some(cookie) = cookie() else { return Ok(None) };
    if let Some(t) = TOKEN.lock().unwrap().as_ref() {
        if t.cookie == cookie && now_ms() < t.expires_at_ms - 30_000 {
            return Ok(Some(t.value.clone()));
        }
    }
    if FAILED_AT.lock().unwrap().is_some_and(|at| at.elapsed() < RETRY_AFTER) {
        bail!("Spotify wouldn't hand out a token; trying again shortly");
    }
    for force in [false, true] {
        let s = secret(force);
        let code = totp(&s.codes, now_ms());
        let url = format!(
            "{WEB_PLAYER}/api/token?reason=init&productType=web-player&totp={code}&totpServer={code}&totpVer={}",
            s.version
        );
        let (status, v): (u16, serde_json::Value) = match crate::agent()
            .get(&url)
            .set("User-Agent", USER_AGENT)
            .set("Cookie", &format!("sp_dc={cookie}"))
            .set("Accept", "application/json")
            .call()
        {
            Ok(r) => (r.status(), r.into_json().unwrap_or_default()),
            Err(ureq::Error::Status(code, r)) => (code, r.into_json().unwrap_or_default()),
            Err(e) => return Err(e.into()),
        };
        if v["totpVerExpired"].is_string() && !force {
            continue;
        }
        if status == 401 {
            bail!("Your Spotify session has expired. Sign in again at open.spotify.com.");
        }
        if v["isAnonymous"].as_bool() == Some(true) {
            bail!("Spotify treated the browser session as signed out. Sign in at open.spotify.com.");
        }
        if let Some(token) = v["accessToken"].as_str() {
            let expires_at_ms = v["accessTokenExpirationTimestampMs"].as_i64().unwrap_or_else(|| now_ms() + 3_600_000);
            let client_id = v["clientId"].as_str().map(String::from);
            *TOKEN.lock().unwrap() = Some(Token { value: token.into(), expires_at_ms, cookie: cookie.clone(), client_id });
            return Ok(Some(token.into()));
        }
    }
    *FAILED_AT.lock().unwrap() = Some(Instant::now());
    bail!("Spotify wouldn't hand out a token for this session")
}

// ---- The web player's GraphQL ---------------------------------------------------------

/// The client token the web player sends beside its bearer; best effort.
fn client_token() -> Option<String> {
    if let Some((t, at)) = CLIENT.lock().unwrap().as_ref() {
        if at.elapsed() < Duration::from_secs(50 * 60) {
            return Some(t.clone());
        }
    }
    let client_id = TOKEN.lock().unwrap().as_ref().and_then(|t| t.client_id.clone())?;
    let player = web_player(false);
    let device: String = {
        let mut b = [0u8; 16];
        getrandom::fill(&mut b).ok()?;
        hex::encode(b)
    };
    let os = if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "macos" } else { "linux" };
    let body = serde_json::json!({
        "client_data": {
            "client_version": player.client_version,
            "client_id": client_id,
            "js_sdk_data": { "device_brand": "unknown", "device_model": "unknown", "os": os, "os_version": "unknown", "device_id": device, "device_type": "computer" }
        }
    });
    let v: serde_json::Value = crate::agent()
        .post(CLIENT_TOKEN)
        .set("User-Agent", USER_AGENT)
        .set("Accept", "application/json")
        .set("Content-Type", "application/json")
        .send_string(&body.to_string())
        .ok()?
        .into_json()
        .ok()?;
    let token = v.pointer("/granted_token/token")?.as_str()?.to_string();
    *CLIENT.lock().unwrap() = Some((token.clone(), Instant::now()));
    Some(token)
}

/// Runs one of the web player's persisted queries with the browser session.
/// A retired hash is looked up again once; an expired bearer is minted again once.
pub fn gql(operation: &str, variables: serde_json::Value) -> Result<serde_json::Value> {
    for attempt in 0..2 {
        let Some(bearer) = access_token()? else { bail!("Sign in to Spotify in your browser, then click Sync Now in the Sonora extension") };
        let player = web_player(false);
        let Some(hash) = player.hashes.get(operation) else { bail!("unknown Spotify query {operation}") };
        let body = serde_json::json!({
            "variables": variables,
            "operationName": operation,
            "extensions": { "persistedQuery": { "version": 1, "sha256Hash": hash } }
        });
        let mut req = crate::agent()
            .post(PATHFINDER)
            .set("User-Agent", USER_AGENT)
            .set("Authorization", &format!("Bearer {bearer}"))
            .set("Accept", "application/json")
            .set("Content-Type", "application/json;charset=UTF-8")
            .set("App-Platform", "WebPlayer")
            .set("Origin", WEB_PLAYER)
            .set("Referer", &format!("{WEB_PLAYER}/"));
        if let Some(ct) = client_token() {
            req = req.set("Client-Token", &ct);
        }
        let (status, v): (u16, serde_json::Value) = match req.send_string(&body.to_string()) {
            Ok(r) => (r.status(), r.into_json().unwrap_or_default()),
            Err(ureq::Error::Status(code, r)) => (code, r.into_json().unwrap_or_default()),
            Err(e) => return Err(e.into()),
        };
        if status == 401 && attempt == 0 {
            *TOKEN.lock().unwrap() = None;
            *CLIENT.lock().unwrap() = None;
            continue;
        }
        let errors: Vec<String> = v["errors"].as_array().map(|e| e.iter().map(|e| e["message"].as_str().unwrap_or("").to_string()).collect()).unwrap_or_default();
        if errors.iter().any(|m| m.contains("PersistedQueryNotFound")) && attempt == 0 {
            web_player(true);
            continue;
        }
        if status == 429 {
            bail!("Spotify is busy right now (rate limited); try again in a minute");
        }
        if !(200..300).contains(&status) {
            bail!("Spotify {operation} failed ({status})");
        }
        if !errors.is_empty() && v["data"].is_null() {
            bail!("{}", errors.join("; "));
        }
        return Ok(v);
    }
    bail!("Spotify {operation} failed")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_secrets_newest_first() {
        let js = r#"x=[{secret:'a\x41\u0042',version:12},{secret:"q\"r",version:61}]"#;
        let s = secrets_in(js);
        assert_eq!(s[0].version, 61);
        assert_eq!(s[0].codes, vec!['q' as u32, '"' as u32, 'r' as u32]);
        assert_eq!(s[1].codes, vec!['a' as u32, 'A' as u32, 'B' as u32]);
    }

    #[test]
    fn totp_is_six_digits_and_steps_every_thirty_seconds() {
        let a = totp(KNOWN_SECRET.1, 1_700_000_000_000);
        assert_eq!(a.len(), 6);
        assert_eq!(a, totp(KNOWN_SECRET.1, 1_700_000_000_000 + 9_000));
        // RFC 4226 shape: the same as the extension's for one fixed input.
        let rfc = {
            let mut mac = Hmac::<sha1::Sha1>::new_from_slice(b"12345678901234567890").unwrap();
            mac.update(&0u64.to_be_bytes());
            let h = mac.finalize().into_bytes();
            let o = (h[19] & 0x0f) as usize;
            ((u32::from(h[o] & 0x7f) << 24) | (u32::from(h[o + 1]) << 16) | (u32::from(h[o + 2]) << 8) | u32::from(h[o + 3])) % 1_000_000
        };
        assert_eq!(rfc, 755_224);
    }

    #[test]
    fn finds_query_hashes() {
        let js = r#"new x.l("libraryV3","query","390c78e5b951029bad359785e69b07b536a509c581cbcd0aded5e5067f187455",null)"#;
        assert_eq!(query_hash_in(js, "libraryV3").as_deref(), Some("390c78e5b951029bad359785e69b07b536a509c581cbcd0aded5e5067f187455"));
        assert_eq!(query_hash_in(js, "fetchPlaylist"), None);
    }

    #[test]
    fn rejects_non_cookies() {
        assert!(use_cookie("short").is_err());
        assert!(use_cookie("has;semicolons;in;it;which;is;wrong").is_err());
    }
}
