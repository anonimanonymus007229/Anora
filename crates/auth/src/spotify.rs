//! Spotify sign-in: Authorization Code with PKCE through the system browser,
//! redirecting to a loopback listener (`http://127.0.0.1:<port>/callback`,
//! which must be registered on the app in Spotify's dashboard). No client
//! secret is involved, as PKCE intends for desktop apps.

use std::net::TcpListener;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use storage::Secrets;

use crate::pkce::{self, Pkce};
use crate::{Tokens, post_form};

pub const SCOPES: &str = "user-read-private playlist-read-private playlist-read-collaborative user-library-read";
pub const DEFAULT_PORT: u16 = 43_117;
const AUTHORIZE_URL: &str = "https://accounts.spotify.com/authorize";
const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
const KEY_TOKENS: &str = "spotify.tokens";

pub fn client_id_from_env() -> Option<String> {
    std::env::var("SONORA_SPOTIFY_CLIENT_ID").ok().or(option_env!("SONORA_SPOTIFY_CLIENT_ID").map(String::from))
}

pub fn redirect_uri(port: u16) -> String {
    format!("http://127.0.0.1:{port}/callback")
}

pub fn authorize_url(client_id: &str, port: u16, pkce: &Pkce) -> String {
    let mut u = url::Url::parse(AUTHORIZE_URL).expect("static URL");
    u.query_pairs_mut()
        .append_pair("client_id", client_id)
        .append_pair("response_type", "code")
        .append_pair("redirect_uri", &redirect_uri(port))
        .append_pair("code_challenge_method", "S256")
        .append_pair("code_challenge", &pkce.challenge)
        .append_pair("state", &pkce.state)
        .append_pair("scope", SCOPES);
    u.to_string()
}

/// The whole flow: opens the browser, waits for the redirect, swaps the code for tokens, stores them.
pub fn sign_in(client_id: &str, port: u16) -> Result<Tokens> {
    let listener = TcpListener::bind(("127.0.0.1", port)).with_context(|| format!("port {port} is busy"))?;
    let pkce = Pkce::new();
    open::that_detached(authorize_url(client_id, port, &pkce)).context("opening the browser")?;
    let code = pkce::await_code(listener, &pkce.state, Duration::from_secs(300))?;
    let v = post_form(
        TOKEN_URL,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &redirect_uri(port)),
            ("client_id", client_id),
            ("code_verifier", &pkce.verifier),
        ],
    )?;
    if let Some(e) = v["error"].as_str() {
        bail!("Spotify refused the sign-in: {e} {}", v["error_description"].as_str().unwrap_or(""));
    }
    let tokens = Tokens::from_response(&v, None)?;
    Secrets.set_json(KEY_TOKENS, &tokens)?;
    Ok(tokens)
}

/// A fresh access token, or `None` when not signed in.
pub fn access_token(client_id: &str) -> Result<Option<String>> {
    let Some(mut tokens) = Secrets.get_json::<Tokens>(KEY_TOKENS) else { return Ok(None) };
    if tokens.needs_refresh() {
        let Some(refresh) = tokens.refresh_token.clone() else { return Ok(None) };
        let v = post_form(TOKEN_URL, &[("grant_type", "refresh_token"), ("refresh_token", &refresh), ("client_id", client_id)])?;
        if v["error"].as_str() == Some("invalid_grant") {
            sign_out();
            bail!("Your Spotify sign-in expired. Sign in again.");
        }
        tokens = Tokens::from_response(&v, Some(&refresh))?;
        Secrets.set_json(KEY_TOKENS, &tokens)?;
    }
    Ok(Some(tokens.access_token))
}

/// Signed in through Spotify's own OAuth (a developer app's client ID).
pub fn signed_in() -> bool {
    Secrets.get(KEY_TOKENS).is_some()
}

/// Signed in either way: OAuth, or the browser session the extension handed over.
pub fn any_signed_in() -> bool {
    signed_in() || crate::spotify_web::signed_in()
}

/// A bearer for the Web API: OAuth's when signed in that way, else the browser session's.
pub fn token(client_id: Option<&str>) -> Result<Option<String>> {
    if signed_in() {
        if let Some(client) = client_id {
            return access_token(client);
        }
    }
    crate::spotify_web::access_token()
}

/// Forgets both kinds of sign-in.
pub fn sign_out() {
    Secrets.delete(KEY_TOKENS);
    crate::spotify_web::sign_out();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorize_url_carries_pkce() {
        let p = Pkce::new();
        let u = authorize_url("cid", 43117, &p);
        assert!(u.starts_with("https://accounts.spotify.com/authorize?client_id=cid&response_type=code"));
        assert!(u.contains("code_challenge_method=S256"));
        assert!(u.contains(&format!("state={}", p.state)));
        assert!(u.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A43117%2Fcallback"));
    }
}
