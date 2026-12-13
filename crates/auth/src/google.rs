//! YouTube Music sign-in.
//!
//! **Device flow** (default): `begin` returns a short code and a URL; the user
//! approves it in their browser; `poll` waits for Google's answer. Tokens are
//! refreshed by `access_token`.
//!
//! **Browser session**: the `Cookie` header from a signed-in
//! music.youtube.com tab, as the extension used it, kept in the keychain and
//! signed per request by `providers::youtube::Credentials`.

use std::time::Duration;

use anyhow::{Result, bail};
use storage::Secrets;

use crate::{Tokens, post_form};

pub const SCOPE: &str = "https://www.googleapis.com/auth/youtube";
const DEVICE_URL: &str = "https://oauth2.googleapis.com/device/code";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const KEY_TOKENS: &str = "google.tokens";
const KEY_COOKIES: &str = "google.cookies";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientConfig {
    pub client_id: String,
    pub client_secret: String,
}

impl ClientConfig {
    /// From `SONORA_GOOGLE_CLIENT_ID` / `SONORA_GOOGLE_CLIENT_SECRET`, at
    /// run time or baked in at build time.
    pub fn from_env() -> Option<Self> {
        let id = std::env::var("SONORA_GOOGLE_CLIENT_ID").ok().or(option_env!("SONORA_GOOGLE_CLIENT_ID").map(String::from))?;
        let secret = std::env::var("SONORA_GOOGLE_CLIENT_SECRET").ok().or(option_env!("SONORA_GOOGLE_CLIENT_SECRET").map(String::from))?;
        Some(Self { client_id: id, client_secret: secret })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_url: String,
    pub interval: Duration,
    pub expires_in: Duration,
}

/// What signs requests now: tokens, cookies, or nothing (guest).
#[derive(Clone, Debug, PartialEq)]
pub enum Session {
    Guest,
    OAuth(Tokens),
    Cookies { cookie: String, auth_user: u32 },
}

pub fn begin(config: &ClientConfig) -> Result<DeviceCode> {
    let v = post_form(DEVICE_URL, &[("client_id", &config.client_id), ("scope", SCOPE)])?;
    if let Some(e) = v["error"].as_str() {
        bail!("Google refused the sign-in: {e}");
    }
    Ok(DeviceCode {
        device_code: v["device_code"].as_str().unwrap_or("").into(),
        user_code: v["user_code"].as_str().unwrap_or("").into(),
        verification_url: v["verification_url"].as_str().or(v["verification_uri"].as_str()).unwrap_or("https://www.google.com/device").into(),
        interval: Duration::from_secs(v["interval"].as_u64().unwrap_or(5)),
        expires_in: Duration::from_secs(v["expires_in"].as_u64().unwrap_or(1800)),
    })
}

/// Polls until the user approves (or declines, or the code expires); stores the tokens.
pub fn poll(config: &ClientConfig, code: &DeviceCode, cancelled: impl Fn() -> bool) -> Result<Tokens> {
    let deadline = std::time::Instant::now() + code.expires_in;
    let mut interval = code.interval;
    while std::time::Instant::now() < deadline {
        if cancelled() {
            bail!("cancelled");
        }
        std::thread::sleep(interval);
        let v = post_form(
            TOKEN_URL,
            &[
                ("client_id", &config.client_id),
                ("client_secret", &config.client_secret),
                ("device_code", &code.device_code),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ],
        )?;
        match v["error"].as_str() {
            None => {
                let tokens = Tokens::from_response(&v, None)?;
                Secrets.set_json(KEY_TOKENS, &tokens)?;
                Secrets.delete(KEY_COOKIES);
                return Ok(tokens);
            }
            Some("authorization_pending") => {}
            Some("slow_down") => interval += Duration::from_secs(5),
            Some("access_denied") => bail!("The sign-in was declined"),
            Some("expired_token") => bail!("The code expired; try again"),
            Some(other) => bail!("Google: {other}"),
        }
    }
    bail!("The code expired; try again")
}

/// A fresh access token, refreshing (and re-storing) when needed.
pub fn access_token(config: &ClientConfig) -> Result<Option<String>> {
    let Some(mut tokens) = Secrets.get_json::<Tokens>(KEY_TOKENS) else { return Ok(None) };
    if tokens.needs_refresh() {
        let Some(refresh) = tokens.refresh_token.clone() else { return Ok(None) };
        let v = post_form(
            TOKEN_URL,
            &[("client_id", &config.client_id), ("client_secret", &config.client_secret), ("refresh_token", &refresh), ("grant_type", "refresh_token")],
        )?;
        if v["error"].as_str() == Some("invalid_grant") {
            // Revoked or expired: back to guest.
            sign_out();
            bail!("Your YouTube sign-in expired. Sign in again.");
        }
        tokens = Tokens::from_response(&v, Some(&refresh))?;
        Secrets.set_json(KEY_TOKENS, &tokens)?;
    }
    Ok(Some(tokens.access_token))
}

/// Keeps a browser session's cookies (the web build's way in).
pub fn use_cookies(cookie: &str, auth_user: u32) -> Result<()> {
    let cookie = cookie.trim().trim_start_matches("Cookie:").trim();
    if !cookie.contains("SAPISID=") && !cookie.contains("__Secure-3PAPISID=") {
        bail!("That cookie has no SAPISID: copy it from a signed-in music.youtube.com tab");
    }
    Secrets.set_json(KEY_COOKIES, &serde_json::json!({ "cookie": cookie, "authUser": auth_user }))?;
    Secrets.delete(KEY_TOKENS);
    Ok(())
}

/// A desktop browser's agent, so music.youtube.com answers with its normal page.
const BROWSER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36";

/// The login YouTube Music itself uses with these cookies (its page's
/// `SESSION_INDEX`), rather than index 0, which may be an expired login.
pub fn session_index(cookie: &str) -> Option<u32> {
    let html = crate::agent()
        .get("https://music.youtube.com/")
        .set("Cookie", cookie)
        .set("User-Agent", BROWSER_AGENT)
        .set("Accept-Language", "en")
        .call()
        .ok()?
        .into_string()
        .ok()?;
    let re = regex::Regex::new(r#""SESSION_INDEX":"?(\d+)"#).expect("static regex");
    re.captures(&html)?[1].parse().ok()
}

/// The value of one cookie in a `Cookie` header.
pub fn cookie_value<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    header.split(';').map(str::trim).find_map(|kv| kv.strip_prefix(name)?.strip_prefix('='))
}

/// Stores a session handed over by the browser extension. Returns whether the
/// signed-in identity changed (cookies such as SIDCC rotate constantly; only
/// SAPISID marks another sign-in). An OAuth sign-in is left alone.
pub fn use_browser_cookies(cookie: &str) -> Result<bool> {
    if Secrets.get(KEY_TOKENS).is_some() {
        return Ok(false);
    }
    if browser_declined() {
        // Signed out in the app: keep the offer for "Use Browser Session", don't sign in.
        Secrets.set(KEY_OFFERED, cookie)?;
        return Ok(false);
    }
    let sapisid = |c: &str| cookie_value(c, "SAPISID").or_else(|| cookie_value(c, "__Secure-3PAPISID")).map(String::from);
    let Some(new_id) = sapisid(cookie) else { bail!("the browser isn't signed in to YouTube") };
    let previous = Secrets.get_json::<serde_json::Value>(KEY_COOKIES);
    let old_id = previous.as_ref().and_then(|v| v["cookie"].as_str()).and_then(sapisid);
    let changed = old_id.as_deref() != Some(new_id.as_str());
    let kept = previous.as_ref().and_then(|v| v["authUser"].as_u64()).map(|n| n as u32);
    let auth_user = if changed {
        // One retry: a dropped request here would pin the wrong Google login.
        session_index(cookie).or_else(|| session_index(cookie)).or(kept).unwrap_or(0)
    } else {
        kept.unwrap_or(0)
    };
    let cookie = cookie.to_string();
    if !complete_login(&cookie) {
        // What's kept stays: leftovers of a browser clearing its jar don't sign in.
        bail!("the browser's YouTube login is incomplete (it may be clearing its cookies)");
    }
    Secrets.set_json(KEY_COOKIES, &serde_json::json!({ "cookie": cookie, "authUser": auth_user, "source": "browser" }))?;
    Ok(changed)
}

const KEY_OFFERED: &str = "google.cookies.offered";
const KEY_DECLINED: &str = "google.browser_declined";

/// The user signed out in the app: the extension's hand-offs are kept aside, not used.
pub fn browser_declined() -> bool {
    Secrets.get(KEY_DECLINED).is_some()
}

/// Signs out and stops following the browser until [`accept_browser`].
pub fn decline_browser() {
    let _ = Secrets.set(KEY_DECLINED, "1");
    sign_out();
}

/// Follows the browser again, using the last session it offered. Returns whether one was there.
pub fn accept_browser() -> Result<bool> {
    Secrets.delete(KEY_DECLINED);
    match Secrets.get(KEY_OFFERED) {
        Some(cookie) => {
            Secrets.delete(KEY_OFFERED);
            use_browser_cookies(&cookie)?;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// Whether the session in use came from the browser extension.
pub fn from_browser() -> bool {
    Secrets.get(KEY_TOKENS).is_none()
        && Secrets.get_json::<serde_json::Value>(KEY_COOKIES).is_some_and(|v| v["source"].as_str() == Some("browser"))
}

pub fn session() -> Session {
    if let Some(t) = Secrets.get_json::<Tokens>(KEY_TOKENS) {
        return Session::OAuth(t);
    }
    if let Some(v) = Secrets.get_json::<serde_json::Value>(KEY_COOKIES) {
        if let Some(cookie) = v["cookie"].as_str() {
            return Session::Cookies { cookie: cookie.into(), auth_user: v["authUser"].as_u64().unwrap_or(0) as u32 };
        }
    }
    Session::Guest
}

// ---- Checking a browser session -------------------------------------------------------
//
// The app keeps an exact copy of the browser's Google cookies and never
// rotates or rewrites them: rotating one session from two places (the app and
// the browser) looks to Google like a stolen cookie, and it ends the session
// everywhere. With the browser closed nothing changes the copy, so it keeps
// working; when the browser runs, the extension hands over its newer cookies.

/// Whether a Cookie header holds a whole Google login: `SAPISID` (to sign
/// requests) and `__Secure-1PSID` or `SID` (the session itself). The
/// third-party copies (`__Secure-3P…`) alone leave YouTube signed out.
pub fn complete_login(cookie: &str) -> bool {
    let has = |name: &str| cookie_value(cookie, name).is_some_and(|v| !v.is_empty());
    has("SAPISID") && (has("__Secure-1PSID") || has("SID"))
}

/// Whether YouTube still accepts the kept browser session, by loading
/// music.youtube.com with it (read-only: nothing it answers is kept).
/// `Some(false)` only when YouTube answers signed out, `None` when it couldn't
/// be reached.
pub fn session_alive() -> Option<bool> {
    let stored = Secrets.get_json::<serde_json::Value>(KEY_COOKIES)?;
    let cookie = stored["cookie"].as_str()?;
    let html = crate::agent()
        .get("https://music.youtube.com/")
        .set("Cookie", cookie)
        .set("User-Agent", BROWSER_AGENT)
        .set("Accept-Language", "en")
        .call()
        .ok()?
        .into_string()
        .ok()?;
    if html.contains("\"LOGGED_IN\":true") {
        Some(true)
    } else if html.contains("\"LOGGED_IN\":false") {
        Some(false)
    } else {
        None
    }
}

/// Stops using the account. The user stays signed in to Google itself.
pub fn sign_out() {
    Secrets.delete(KEY_TOKENS);
    Secrets.delete(KEY_COOKIES);
}

#[cfg(test)]
mod cookie_tests {
    use super::complete_login;

    #[test]
    fn a_login_needs_its_first_party_cookies() {
        assert!(complete_login("SAPISID=a; __Secure-1PSID=b; __Secure-3PSID=c"));
        assert!(!complete_login("__Secure-3PAPISID=a; __Secure-3PSID=c; __Secure-1PSIDTS=d"));
    }
}
