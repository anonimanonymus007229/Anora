//! PKCE (RFC 7636) and a one-shot loopback listener for the redirect.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

use crate::random_bytes;

pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
    pub state: String,
}

impl Pkce {
    pub fn new() -> Self {
        let verifier = URL_SAFE_NO_PAD.encode(random_bytes::<48>());
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let state = URL_SAFE_NO_PAD.encode(random_bytes::<16>());
        Self { verifier, challenge, state }
    }
}

impl Default for Pkce {
    fn default() -> Self {
        Self::new()
    }
}

const DONE_PAGE: &str = "<!doctype html><meta charset=utf-8><title>Sonora</title><body style=\"font:15px system-ui;background:#1f1f1f;color:#fff;display:grid;place-items:center;height:100vh;margin:0\"><div style=\"text-align:center\"><h2>You're signed in</h2><p>You can close this tab and return to Sonora.</p></div>";
const FAIL_PAGE: &str = "<!doctype html><meta charset=utf-8><title>Sonora</title><body style=\"font:15px system-ui;background:#1f1f1f;color:#fff;display:grid;place-items:center;height:100vh;margin:0\"><div style=\"text-align:center\"><h2>Sign-in didn't finish</h2><p>Return to Sonora and try again.</p></div>";

/// Listens on `127.0.0.1:port` for the provider's redirect to `/callback`
/// and returns the `code`, after checking `state`. Gives up after `timeout`.
pub fn await_code(listener: TcpListener, expected_state: &str, timeout: Duration) -> Result<String> {
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + timeout;
    loop {
        if Instant::now() > deadline {
            bail!("sign-in timed out");
        }
        let (mut stream, _) = match listener.accept() {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line)?;
        // GET /callback?code=…&state=… HTTP/1.1
        let target = line.split_whitespace().nth(1).unwrap_or("");
        if !target.starts_with("/callback") {
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            continue;
        }
        let url = url::Url::parse(&format!("http://127.0.0.1{target}")).context("bad redirect")?;
        let get = |k: &str| url.query_pairs().find(|(key, _)| key == k).map(|(_, v)| v.into_owned());
        let respond = |stream: &mut std::net::TcpStream, body: &str| {
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        };
        if get("state").as_deref() != Some(expected_state) {
            respond(&mut stream, FAIL_PAGE);
            bail!("the sign-in answer didn't match this request");
        }
        if let Some(err) = get("error") {
            respond(&mut stream, FAIL_PAGE);
            bail!("sign-in refused: {err}");
        }
        let code = get("code").ok_or_else(|| anyhow!("no code in the redirect"))?;
        respond(&mut stream, DONE_PAGE);
        return Ok(code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenge_is_s256_of_verifier() {
        let p = Pkce::new();
        assert!(p.verifier.len() >= 43);
        assert_eq!(p.challenge, URL_SAFE_NO_PAD.encode(Sha256::digest(p.verifier.as_bytes())));
        assert_ne!(Pkce::new().state, p.state);
    }

    #[test]
    fn loopback_returns_code_and_checks_state() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let client = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(b"GET /callback?code=abc&state=xyz HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
            let mut body = String::new();
            let _ = std::io::Read::read_to_string(&mut s, &mut body);
            body
        });
        assert_eq!(await_code(listener, "xyz", Duration::from_secs(5)).unwrap(), "abc");
        assert!(client.join().unwrap().contains("signed in"));
    }
}
