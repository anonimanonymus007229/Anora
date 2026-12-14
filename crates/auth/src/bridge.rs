//! The browser-extension bridge: a small HTTP server on 127.0.0.1 that the
//! Sonora extension hands the browser's YouTube Music and Spotify sessions
//! to, so signing in needs no developer client IDs.
//!
//! Who may talk to it:
//! - Never web pages: a request whose `Origin` is anything but an extension's
//!   (`chrome-extension://`, `moz-extension://`, `safari-web-extension://`) is
//!   refused. Browsers always send `Origin` on a page's POST and pages can't
//!   forge it, so a site can't sign the app in to someone else's account. The
//!   `Host` must be 127.0.0.1 or localhost, which defeats DNS rebinding.
//!   (Firefox may leave `Origin` off an extension's own requests, so a
//!   missing one is allowed; only local programs send those.)
//! - Only the paired extension. Pairing happens one of two ways, and either
//!   answers with a random 256-bit key, kept in the OS keychain on this side,
//!   that every session hand-off must carry as a bearer token:
//!   - the extension asks (`/pair/request`) and the user allows it in the app,
//!     which asks every time; a refusal holds further asks off for ten minutes;
//!   - or the user types the six-digit code the app shows for five minutes
//!     (five wrong tries end it).
//!
//!   Each browser keeps its own key, so pairing another doesn't unpair the
//!   first; only Unpair in the app forgets them.
//! - The app keeps its copy of the browser's login fresh: when it starts, or
//!   when YouTube stops accepting that copy, it asks for the current one
//!   (`request_session`), and the extension, which looks in every half
//!   minute, sends it straight away.
//!
//! The server only listens on the loopback interface and reads at most
//! 64 KiB per request.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use storage::Secrets;

pub const PORT: u16 = 43_118;
const KEY_PAIRING: &str = "bridge.key";
/// Paired browsers remembered at most.
const MAX_KEYS: usize = 8;
/// The app wants the browser's current login sent now.
static WANT_SESSION: AtomicBool = AtomicBool::new(false);
const PAIRING_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_TRIES: u32 = 5;
const MAX_BODY: usize = 64 * 1024;
const EXTENSION_ORIGINS: [&str; 3] = ["chrome-extension://", "moz-extension://", "safari-web-extension://"];

/// What the app hears from the bridge.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Paired,
    /// The extension in this browser asks to pair; the user allows or refuses it in the app.
    PairRequested(String),
    /// Another YouTube account (or a first sign-in) arrived.
    YouTubeSignedIn,
    /// The browser signed out of YouTube; the app dropped the browser session.
    YouTubeSignedOut,
    SpotifySignedIn,
    SpotifySignedOut,
    /// The login asked for with `request_session` arrived (perhaps unchanged).
    SessionRefreshed,
    Problem(String),
}

#[derive(Default)]
struct Pairing {
    code: Option<(String, Instant)>,
    tries: u32,
    request: Option<PairAsk>,
    refused_at: Option<Instant>,
}

/// An extension's ask to pair, waiting on the user.
#[derive(Clone, Debug)]
struct PairAsk {
    id: String,
    browser: String,
    at: Instant,
    state: RequestState,
}

#[derive(Clone, Debug, PartialEq)]
enum RequestState {
    Waiting,
    Allowed(String),
    Refused,
}

const REQUEST_TTL: Duration = Duration::from_secs(3 * 60);
const REFUSED_HOLD: Duration = Duration::from_secs(10 * 60);

/// A running bridge. Dropping it doesn't stop the listener thread, which
/// lives as long as the app.
pub struct Bridge {
    pairing: Arc<Mutex<Pairing>>,
    events: Receiver<Event>,
    port: u16,
}

impl Bridge {
    /// Starts listening on 127.0.0.1:[`PORT`].
    pub fn start() -> Result<Self> {
        Self::start_on(PORT)
    }

    /// Starts listening on 127.0.0.1:`port` (0 picks a free one).
    pub fn start_on(port: u16) -> Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port)).with_context(|| format!("port {port} is busy"))?;
        let port = listener.local_addr()?.port();
        let pairing = Arc::new(Mutex::new(Pairing::default()));
        let (tx, events) = channel();
        let shared = pairing.clone();
        std::thread::Builder::new().name("extension-bridge".into()).spawn(move || {
            for stream in listener.incoming().flatten() {
                let shared = shared.clone();
                let tx = tx.clone();
                std::thread::spawn(move || {
                    if let Err(e) = serve(stream, &shared, &tx) {
                        log::debug!("bridge: {e:#}");
                    }
                });
            }
        })?;
        Ok(Self { pairing, events, port })
    }

    /// A fresh six-digit code, valid for five minutes.
    pub fn begin_pairing(&self) -> String {
        let n = u32::from_le_bytes(crate::random_bytes::<4>()) % 1_000_000;
        let code = format!("{n:06}");
        let mut p = self.pairing.lock().unwrap();
        p.code = Some((code.clone(), Instant::now()));
        p.tries = 0;
        code
    }

    pub fn cancel_pairing(&self) {
        let mut p = self.pairing.lock().unwrap();
        p.code = None;
        p.tries = 0;
    }

    /// The browser asking to pair, while it waits on the user.
    pub fn pair_request(&self) -> Option<String> {
        let p = self.pairing.lock().unwrap();
        p.request.as_ref().filter(|r| r.state == RequestState::Waiting && r.at.elapsed() < REQUEST_TTL).map(|r| r.browser.clone())
    }

    /// Allows the waiting ask: the extension collects its key on its next look.
    pub fn allow_request(&self) -> Result<()> {
        let mut p = self.pairing.lock().unwrap();
        let Some(r) = p.request.as_mut().filter(|r| r.state == RequestState::Waiting) else { bail!("no browser is asking to pair") };
        let key = hex::encode(crate::random_bytes::<32>());
        add_key(&key)?;
        r.state = RequestState::Allowed(key);
        r.at = Instant::now();
        Ok(())
    }

    pub fn refuse_request(&self) {
        let mut p = self.pairing.lock().unwrap();
        if let Some(r) = p.request.as_mut() {
            r.state = RequestState::Refused;
        }
        p.refused_at = Some(Instant::now());
    }

    /// The code on offer, if it's still valid.
    pub fn pairing_code(&self) -> Option<String> {
        let p = self.pairing.lock().unwrap();
        p.code.as_ref().filter(|(_, at)| at.elapsed() < PAIRING_TTL).map(|(c, _)| c.clone())
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn try_recv(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }
}

pub fn paired() -> bool {
    !keys().is_empty()
}

/// Forgets every paired browser; each has to pair again.
pub fn unpair() {
    Secrets.delete(KEY_PAIRING);
}

/// Asks the paired browsers for their current login, as soon as they look in.
pub fn request_session() {
    WANT_SESSION.store(true, Ordering::Relaxed);
}

/// The paired browsers' keys: a JSON list, or one key as stored before
/// several browsers could pair.
fn keys() -> Vec<String> {
    let Some(stored) = Secrets.get(KEY_PAIRING) else { return Vec::new() };
    serde_json::from_str::<Vec<String>>(&stored).unwrap_or_else(|_| vec![stored])
}

/// Adds a browser's key; the oldest go past `MAX_KEYS`.
fn add_key(key: &str) -> Result<()> {
    let mut all = keys();
    all.push(key.to_string());
    let skip = all.len().saturating_sub(MAX_KEYS);
    Secrets.set(KEY_PAIRING, &serde_json::to_string(&all[skip..])?)
}

fn known_key(given: &str) -> bool {
    keys().iter().fold(false, |found, k| same(k, given) | found)
}

// ---- HTTP ------------------------------------------------------------------------------

struct Request {
    method: String,
    path: String,
    origin: Option<String>,
    host: Option<String>,
    bearer: Option<String>,
    body: Vec<u8>,
}

fn read_request(stream: &mut TcpStream) -> Result<Request> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or_default().to_string();
    let (mut origin, mut host, mut bearer, mut length) = (None, None, None, 0usize);
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header.trim().is_empty() {
            break;
        }
        let Some((name, value)) = header.split_once(':') else { continue };
        let value = value.trim().to_string();
        match name.trim().to_ascii_lowercase().as_str() {
            "origin" => origin = Some(value),
            "host" => host = Some(value),
            "authorization" => bearer = value.strip_prefix("Bearer ").map(String::from),
            "content-length" => length = value.parse().unwrap_or(0),
            _ => {}
        }
    }
    if length > MAX_BODY {
        bail!("body too large");
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(Request { method, path, origin, host, bearer, body })
}

fn respond(stream: &mut TcpStream, status: u16, body: &Value) -> Result<()> {
    let reason = match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        _ => "Error",
    };
    let body = body.to_string();
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    Ok(())
}

/// Compares without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn serve(mut stream: TcpStream, pairing: &Mutex<Pairing>, tx: &Sender<Event>) -> Result<()> {
    let req = read_request(&mut stream)?;
    let origin_ok = req.origin.as_deref().is_none_or(|o| EXTENSION_ORIGINS.iter().any(|p| o.starts_with(p)));
    let host_ok = req.host.as_deref().is_some_and(|h| {
        let name = h.rsplit_once(':').map_or(h, |(n, _)| n);
        name == "127.0.0.1" || name.eq_ignore_ascii_case("localhost")
    });
    if !origin_ok || !host_ok {
        return respond(&mut stream, 403, &json!({ "error": "only the Sonora browser extension may connect" }));
    }
    let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
    let authorised = || req.bearer.as_deref().is_some_and(known_key);
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/hello") => {
            let paired = authorised();
            respond(&mut stream, 200, &json!({ "app": "sonora", "paired": paired, "wants": paired && WANT_SESSION.load(Ordering::Relaxed) }))
        }
        ("POST", "/pair") => {
            let given = body["code"].as_str().unwrap_or_default().trim().to_string();
            let mut p = pairing.lock().unwrap();
            let Some((code, _)) = p.code.clone().filter(|(_, at)| at.elapsed() < PAIRING_TTL) else {
                return respond(&mut stream, 409, &json!({ "error": "Open Sonora › Settings › Account and choose Pair Extension first." }));
            };
            if !same(&code, &given) {
                p.tries += 1;
                if p.tries >= MAX_TRIES {
                    p.code = None;
                    p.tries = 0;
                }
                return respond(&mut stream, 401, &json!({ "error": "That code doesn't match the one Sonora shows." }));
            }
            p.code = None;
            p.tries = 0;
            p.request = None;
            drop(p);
            let key = hex::encode(crate::random_bytes::<32>());
            add_key(&key)?;
            let _ = tx.send(Event::Paired);
            respond(&mut stream, 200, &json!({ "key": key }))
        }
        ("POST", "/pair/request") => {
            if authorised() {
                return respond(&mut stream, 200, &json!({ "state": "paired" }));
            }
            let browser: String = body["browser"].as_str().unwrap_or("Your browser").chars().filter(|c| !c.is_control()).take(40).collect();
            let mut p = pairing.lock().unwrap();
            if p.refused_at.is_some_and(|at| at.elapsed() < REFUSED_HOLD) {
                return respond(&mut stream, 403, &json!({ "state": "refused", "error": "Pairing was turned down in Sonora. Try again in a few minutes, or use the code." }));
            }
            let live = p.request.as_ref().filter(|r| r.state == RequestState::Waiting && r.at.elapsed() < REQUEST_TTL).map(|r| r.id.clone());
            let id = match live {
                Some(id) => id,
                None => {
                    let id = hex::encode(crate::random_bytes::<16>());
                    p.request = Some(PairAsk { id: id.clone(), browser: browser.clone(), at: Instant::now(), state: RequestState::Waiting });
                    let _ = tx.send(Event::PairRequested(browser));
                    id
                }
            };
            respond(&mut stream, 202, &json!({ "state": "waiting", "request": id }))
        }
        ("GET", path) if path.starts_with("/pair/request/") => {
            let id = &path["/pair/request/".len()..];
            let mut p = pairing.lock().unwrap();
            let Some(r) = p.request.clone().filter(|r| same(&r.id, id)) else {
                return respond(&mut stream, 404, &json!({ "state": "gone" }));
            };
            match r.state {
                RequestState::Waiting if r.at.elapsed() < REQUEST_TTL => respond(&mut stream, 200, &json!({ "state": "waiting" })),
                RequestState::Waiting => {
                    p.request = None;
                    respond(&mut stream, 200, &json!({ "state": "expired" }))
                }
                RequestState::Refused => {
                    p.request = None;
                    respond(&mut stream, 200, &json!({ "state": "refused" }))
                }
                RequestState::Allowed(key) => {
                    // Handed over once.
                    p.request = None;
                    drop(p);
                    let _ = tx.send(Event::Paired);
                    respond(&mut stream, 200, &json!({ "state": "allowed", "key": key }))
                }
            }
        }
        ("POST", "/session") => {
            if !authorised() {
                return respond(&mut stream, 401, &json!({ "error": "not paired" }));
            }
            let mut result = json!({});
            let wanted = WANT_SESSION.swap(false, Ordering::Relaxed);
            if let Some(yt) = body.get("youtube") {
                result["youtube"] = apply_youtube(yt, tx);
                if wanted && result["youtube"] == "ok" {
                    let _ = tx.send(Event::SessionRefreshed);
                }
            }
            if let Some(sp) = body.get("spotify") {
                result["spotify"] = apply_spotify(sp, tx);
            }
            respond(&mut stream, 200, &result)
        }
        _ => respond(&mut stream, 404, &json!({ "error": "no such route" })),
    }
}

/// `{"cookie": "<Cookie header>"}`, or `null` when the browser is signed out.
fn apply_youtube(v: &Value, tx: &Sender<Event>) -> Value {
    match v["cookie"].as_str() {
        Some(cookie) => match crate::google::use_browser_cookies(cookie) {
            Ok(changed) => {
                if changed {
                    let _ = tx.send(Event::YouTubeSignedIn);
                }
                json!("ok")
            }
            Err(e) => {
                let _ = tx.send(Event::Problem(format!("YouTube Music: {e:#}")));
                json!(format!("{e:#}"))
            }
        },
        None => {
            // The browser no longer has a YouTube login. That's a sign-out, or
            // only the browser emptying its cookie jar (closing with "clear
            // site data on exit", a cleaner). YouTube knows which: only a
            // session it no longer accepts signs the app out.
            if crate::google::from_browser() {
                match crate::google::session_alive() {
                    Some(false) => {
                        crate::google::sign_out();
                        let _ = tx.send(Event::YouTubeSignedOut);
                    }
                    Some(true) => log::info!("the browser dropped its YouTube cookies; Sonora's session still works, so it stays"),
                    None => log::info!("the browser dropped its YouTube cookies; couldn't reach YouTube to check, so Sonora stays signed in"),
                }
            }
            json!("signed out")
        }
    }
}

/// `{"spDc": "<cookie>"}`, or `null` when the browser is signed out.
fn apply_spotify(v: &Value, tx: &Sender<Event>) -> Value {
    match v["spDc"].as_str() {
        Some(sp_dc) => match crate::spotify_web::use_cookie(sp_dc) {
            Ok(changed) => {
                if changed {
                    let _ = tx.send(Event::SpotifySignedIn);
                }
                json!("ok")
            }
            Err(e) => json!(format!("{e:#}")),
        },
        None => {
            // As for YouTube: only a session Spotify itself refuses signs the app out.
            if crate::spotify_web::signed_in() {
                match crate::spotify_web::session_alive() {
                    Some(false) => {
                        crate::spotify_web::sign_out();
                        let _ = tx.send(Event::SpotifySignedOut);
                    }
                    _ => log::info!("the browser dropped its Spotify cookie; Sonora's session stays"),
                }
            }
            json!("signed out")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(port: u16, raw: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(raw.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn refuses_pages_and_wrong_codes() {
        let bridge = Bridge::start_on(0).unwrap();
        let send = |raw: &str| send(bridge.port(), raw);
        // A web page is turned away, and so is a rebound host name.
        let r = send("GET /hello HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: https://evil.example\r\n\r\n");
        assert!(r.starts_with("HTTP/1.1 403"), "{r}");
        let r = send("GET /hello HTTP/1.1\r\nHost: evil.example\r\nOrigin: chrome-extension://abc\r\n\r\n");
        assert!(r.starts_with("HTTP/1.1 403"), "{r}");
        // An extension is answered.
        let r = send("GET /hello HTTP/1.1\r\nHost: 127.0.0.1:1\r\nOrigin: chrome-extension://abc\r\n\r\n");
        assert!(r.starts_with("HTTP/1.1 200") && r.contains("\"app\":\"sonora\""), "{r}");
        // Pairing without an offered code, then with a wrong one.
        let body = r#"{"code":"000000"}"#;
        let pair = format!("POST /pair HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: chrome-extension://abc\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        assert!(send(&pair).starts_with("HTTP/1.1 409"));
        let code = bridge.begin_pairing();
        if code != "000000" {
            assert!(send(&pair).starts_with("HTTP/1.1 401"));
        }
        // Sessions need the key.
        let r = send("POST /session HTTP/1.1\r\nHost: localhost\r\nOrigin: chrome-extension://abc\r\nAuthorization: Bearer nope\r\nContent-Length: 2\r\n\r\n{}");
        assert!(r.starts_with("HTTP/1.1 401"), "{r}");
        bridge.cancel_pairing();
        assert_eq!(bridge.pairing_code(), None);
    }

    #[test]
    fn an_ask_is_paired_only_once_allowed() {
        let bridge = Bridge::start_on(0).unwrap();
        let send = |raw: &str| send(bridge.port(), raw);
        let body = r#"{"browser":"Chrome"}"#;
        let ask = format!("POST /pair/request HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: chrome-extension://abc\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        let r = send(&ask);
        assert!(r.starts_with("HTTP/1.1 202"), "{r}");
        assert_eq!(bridge.try_recv(), Some(Event::PairRequested("Chrome".into())));
        assert_eq!(bridge.pair_request().as_deref(), Some("Chrome"));
        let id = r.split("\"request\":\"").nth(1).unwrap().split('"').next().unwrap().to_string();
        let look = format!("GET /pair/request/{id} HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: chrome-extension://abc\r\n\r\n");
        assert!(send(&look).contains("\"state\":\"waiting\""));
        // Asking again doesn't stack another prompt.
        assert!(send(&ask).contains(&id));
        assert_eq!(bridge.try_recv(), None);
        // Refused: the extension hears it, and asks are held off.
        bridge.refuse_request();
        assert!(send(&look).contains("\"state\":\"refused\""));
        assert!(send(&ask).starts_with("HTTP/1.1 403"));
    }

    #[test]
    fn keys_from_before_several_browsers_still_count() {
        // The parse only; the keychain itself isn't touched in tests.
        let legacy = "ab".repeat(32);
        let parsed = serde_json::from_str::<Vec<String>>(&legacy).unwrap_or_else(|_| vec![legacy.clone()]);
        assert_eq!(parsed, vec![legacy]);
        let list = serde_json::to_string(&["a", "b"]).unwrap();
        assert_eq!(serde_json::from_str::<Vec<String>>(&list).unwrap(), vec!["a", "b"]);
    }

    #[test]
    fn compares_whole_strings() {
        assert!(same("123456", "123456"));
        assert!(!same("123456", "123457"));
        assert!(!same("123456", "12345"));
    }
}
