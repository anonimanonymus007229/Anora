//! Native sign-in, replacing the extension's use of the browser's own
//! sessions (web: `extension/useYtAuth.ts`, `useSpotifyAuth.ts`).
//!
//! - **YouTube Music**: Google's OAuth device flow (the TV / limited-input
//!   flow ytmusicapi uses): the app shows a code, the user approves it at
//!   google.com/device in their own browser. Or, as the web build did, the
//!   account's browser cookies, signed per request with SAPISIDHASH.
//! - **Spotify**: Authorization Code with PKCE through the system browser and
//!   a loopback redirect on 127.0.0.1.
//! - **Browser extension** (`bridge`): the Sonora extension hands the
//!   browser's own YouTube and Spotify sessions to the app over 127.0.0.1, so
//!   neither needs a developer client ID. Paired once with a code.
//! - **Guest**: no account; everything anonymous still works.
//!
//! Tokens go to the OS credential store (`storage::Secrets`), never to disk.
//! OAuth client ids are the app's own, supplied at build or run time
//! (`SONORA_GOOGLE_CLIENT_ID` / `_SECRET`, `SONORA_SPOTIFY_CLIENT_ID`), as
//! the web build took its own configuration from the environment.

pub mod bridge;
pub mod google;
pub mod pkce;
pub mod spotify;
pub mod spotify_web;

use serde::{Deserialize, Serialize};

/// An OAuth token set as stored in the keychain.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    /// Epoch seconds.
    pub expires_at: i64,
    pub scope: Option<String>,
}

impl Tokens {
    pub fn from_response(v: &serde_json::Value, previous_refresh: Option<&str>) -> anyhow::Result<Self> {
        let access = v["access_token"].as_str().ok_or_else(|| anyhow::anyhow!("no access token in the answer: {v}"))?;
        Ok(Self {
            access_token: access.into(),
            refresh_token: v["refresh_token"].as_str().map(String::from).or(previous_refresh.map(String::from)),
            expires_at: storage::now_secs() + v["expires_in"].as_i64().unwrap_or(3600),
            scope: v["scope"].as_str().map(String::from),
        })
    }

    /// Refresh a minute early so a request never carries a token that lapses mid-flight.
    pub fn needs_refresh(&self) -> bool {
        storage::now_secs() >= self.expires_at - 60
    }
}

pub(crate) fn random_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).expect("the OS random source");
    out
}

pub(crate) fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(std::time::Duration::from_secs(10)).timeout_read(std::time::Duration::from_secs(30)).build()
}

pub(crate) fn post_form(url: &str, form: &[(&str, &str)]) -> anyhow::Result<serde_json::Value> {
    match agent().post(url).send_form(form) {
        Ok(r) => Ok(r.into_json()?),
        // OAuth errors come back as 4xx with a JSON body the caller needs to read.
        Err(ureq::Error::Status(_, r)) => Ok(r.into_json().unwrap_or_else(|_| serde_json::json!({"error": "http_error"}))),
        Err(e) => Err(e.into()),
    }
}
