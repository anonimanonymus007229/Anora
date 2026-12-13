//! Discord Rich Presence over the desktop client's local IPC socket.
//!
//! This replaces the web build's gateway client (`extension/lib/discord.ts`),
//! which logged in with the user's own Discord token. Here there is no token
//! at all: the running Discord client accepts `SET_ACTIVITY` from any local
//! process that identifies with a registered application id, and shows the
//! card on the signed-in user's profile.
//!
//! Transport: `\\.\pipe\discord-ipc-N` on Windows, `discord-ipc-N` under
//! `$XDG_RUNTIME_DIR`/`$TMPDIR`/`/tmp` elsewhere (N = 0..9, plus the Flatpak and
//! Snap sub-directories). Each frame is `op: u32 LE`, `len: u32 LE`, then JSON.

use std::io::{Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use serde::Serialize;
use serde_json::{Value, json};

/// BitChord's own Discord application (shared/…/DiscordApplication.kt).
pub const DISCORD_CLIENT_ID: &str = "1543679166967193620";
/// The name the activity asks to be shown under.
pub const APP_NAME: &str = "Sonora";

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ActivityType {
    Playing = 0,
    Listening = 2,
    Watching = 3,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub label: String,
    pub url: String,
}

/// What the card shows; built from the playing track by [`Activity::for_track`].
#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    pub kind: ActivityType,
    /// Which field Discord shows after "Listening to" in the status line:
    /// 0 the app's name, 1 `state`, 2 `details`.
    pub status_display: u8,
    pub details: String,
    pub state: String,
    pub large_image: Option<String>,
    pub large_text: Option<String>,
    pub small_image: Option<String>,
    pub small_text: Option<String>,
    /// Epoch ms.
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub buttons: Vec<Button>,
}

/// The track the card is about.
#[derive(Clone, Debug, PartialEq)]
pub struct NowPlaying {
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub artwork_url: Option<String>,
    pub position_ms: i64,
    pub duration_ms: i64,
    pub playback_rate: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CardOptions {
    pub kind: ActivityType,
    pub lead_with_song: bool,
    pub buttons: Vec<Button>,
}

fn clip(text: &str, max: usize) -> String {
    // Discord refuses fields over 128 chars (32 for button labels) and under 2.
    let mut out: String = text.chars().take(max).collect();
    if out.chars().count() < 2 {
        out.push_str("  ");
        out = out.chars().take(2.max(out.trim_end().chars().count())).collect();
    }
    out
}

fn fill(template: &str, track: &NowPlaying) -> String {
    let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
    template
        .replace("{song_name}", &enc(&track.title))
        .replace("{artist_name}", &enc(&track.artist))
        .replace("{album_name}", &enc(track.album.as_deref().unwrap_or("")))
        .replace("{video_id}", &enc(&track.video_id))
}

impl Activity {
    /// The card for a track (DiscordRPC.updateSong): details are the title (with
    /// a `[1.25x]` rate tag), state is the artist, timestamps have the rate
    /// divided out so Discord's own countdown stays right.
    pub fn for_track(track: &NowPlaying, options: &CardOptions, now_ms: i64) -> Self {
        let rate = if track.playback_rate > 0.0 { track.playback_rate } else { 1.0 };
        let mut title = track.title.clone();
        if (rate - 1.0).abs() > 0.001 {
            title = format!("{title} [{}x]", trim_float(rate));
        }
        let (details, state) = if options.lead_with_song { (title, track.artist.clone()) } else { (track.artist.clone(), title) };
        let start = now_ms - (track.position_ms as f64 / rate as f64) as i64;
        let end = (track.duration_ms > 0).then(|| start + (track.duration_ms as f64 / rate as f64) as i64);
        let buttons = options
            .buttons
            .iter()
            .take(2)
            .map(|b| Button { label: clip(&b.label, 32), url: fill(&b.url, track) })
            .filter(|b| b.url.starts_with("https://") || b.url.starts_with("http://"))
            .collect();
        Self {
            kind: options.kind,
            // "Listening to {artist}" rather than "Listening to Sonora".
            status_display: if options.lead_with_song { 1 } else { 2 },
            details: clip(&details, 128),
            state: clip(&state, 128),
            large_image: track.artwork_url.clone().filter(|u| u.starts_with("https://")),
            large_text: track.album.as_deref().map(|a| clip(a, 128)),
            small_image: None,
            small_text: None,
            start_ms: Some(start),
            end_ms: end,
            buttons,
        }
    }

    pub fn to_json(&self) -> Value {
        let mut assets = serde_json::Map::new();
        if let Some(v) = &self.large_image {
            assets.insert("large_image".into(), json!(v));
        }
        if let Some(v) = &self.large_text {
            assets.insert("large_text".into(), json!(v));
        }
        if let Some(v) = &self.small_image {
            assets.insert("small_image".into(), json!(v));
        }
        if let Some(v) = &self.small_text {
            assets.insert("small_text".into(), json!(v));
        }
        let mut timestamps = serde_json::Map::new();
        if let Some(v) = self.start_ms {
            timestamps.insert("start".into(), json!(v));
        }
        if let Some(v) = self.end_ms {
            timestamps.insert("end".into(), json!(v));
        }
        let mut out = json!({
            // "Listening to Sonora": Discord names the activity after the
            // application unless the client asks for another name.
            "name": APP_NAME,
            "type": self.kind as u8,
            "status_display_type": self.status_display,
            "details": self.details,
            "state": self.state,
            "instance": false,
        });
        if !assets.is_empty() {
            out["assets"] = Value::Object(assets);
        }
        if !timestamps.is_empty() {
            out["timestamps"] = Value::Object(timestamps);
        }
        if !self.buttons.is_empty() {
            out["buttons"] = json!(self.buttons.iter().map(|b| json!({"label": b.label, "url": b.url})).collect::<Vec<_>>());
        }
        out
    }
}

fn trim_float(v: f32) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

// ---- Transport -------------------------------------------------------------------------

trait Pipe: Read + Write + Send {}
impl<T: Read + Write + Send> Pipe for T {}

#[cfg(windows)]
fn connect_pipe(n: u8) -> Result<Box<dyn Pipe>> {
    let path = format!(r"\\.\pipe\discord-ipc-{n}");
    let file = std::fs::OpenOptions::new().read(true).write(true).open(&path).with_context(|| path.clone())?;
    Ok(Box::new(file))
}

#[cfg(unix)]
fn connect_pipe(n: u8) -> Result<Box<dyn Pipe>> {
    use std::os::unix::net::UnixStream;
    let mut bases: Vec<std::path::PathBuf> = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"]
        .iter()
        .filter_map(|k| std::env::var_os(k).map(Into::into))
        .collect();
    bases.push("/tmp".into());
    for base in bases {
        for sub in ["", "app/com.discordapp.Discord", "snap.discord", ".flatpak/dev.vencord.Vesktop/xdg-run"] {
            let path = base.join(sub).join(format!("discord-ipc-{n}"));
            if let Ok(stream) = UnixStream::connect(&path) {
                stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
                return Ok(Box::new(stream));
            }
        }
    }
    bail!("no discord-ipc-{n} socket")
}

/// One open connection to the Discord client, handshake done.
pub struct Connection {
    pipe: Box<dyn Pipe>,
    nonce: u64,
}

impl Connection {
    pub fn open(client_id: &str) -> Result<Self> {
        let mut last = anyhow!("Discord isn't running");
        for n in 0..10 {
            match connect_pipe(n) {
                Ok(pipe) => {
                    let mut conn = Self { pipe, nonce: 0 };
                    conn.send(OP_HANDSHAKE, &json!({"v": 1, "client_id": client_id}))?;
                    let (op, reply) = conn.recv()?;
                    if op == OP_CLOSE {
                        bail!("Discord closed the handshake: {reply}");
                    }
                    if reply.get("evt").and_then(Value::as_str) != Some("READY") {
                        bail!("unexpected handshake reply: {reply}");
                    }
                    return Ok(conn);
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn send(&mut self, op: u32, payload: &Value) -> Result<()> {
        let body = serde_json::to_vec(payload)?;
        let mut frame = Vec::with_capacity(8 + body.len());
        frame.extend_from_slice(&op.to_le_bytes());
        frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
        frame.extend_from_slice(&body);
        self.pipe.write_all(&frame)?;
        self.pipe.flush()?;
        Ok(())
    }

    fn recv(&mut self) -> Result<(u32, Value)> {
        let mut header = [0u8; 8];
        self.pipe.read_exact(&mut header)?;
        let op = u32::from_le_bytes(header[0..4].try_into().unwrap());
        let len = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
        if len > 1 << 20 {
            bail!("oversized frame ({len} bytes)");
        }
        let mut body = vec![0u8; len];
        self.pipe.read_exact(&mut body)?;
        Ok((op, serde_json::from_slice(&body).unwrap_or(Value::Null)))
    }

    /// Sends a command and reads frames until its reply, answering pings.
    fn command(&mut self, cmd: &str, args: Value) -> Result<Value> {
        self.nonce += 1;
        let nonce = self.nonce.to_string();
        self.send(OP_FRAME, &json!({"cmd": cmd, "args": args, "nonce": nonce}))?;
        loop {
            let (op, reply) = self.recv()?;
            match op {
                OP_PING => self.send(OP_PONG, &reply)?,
                OP_CLOSE => bail!("Discord closed the connection: {reply}"),
                _ if reply.get("nonce").and_then(Value::as_str) == Some(nonce.as_str()) => {
                    if reply.get("evt").and_then(Value::as_str) == Some("ERROR") {
                        bail!("Discord refused {cmd}: {}", reply["data"]);
                    }
                    return Ok(reply);
                }
                _ => {}
            }
        }
    }

    pub fn set_activity(&mut self, activity: Option<&Activity>) -> Result<()> {
        let args = json!({
            "pid": std::process::id(),
            "activity": activity.map(Activity::to_json).unwrap_or(Value::Null),
        });
        self.command("SET_ACTIVITY", args).map(|_| ())
    }
}

// ---- Worker ----------------------------------------------------------------------------

enum Command {
    Set(Activity),
    Clear,
    Stop,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Disconnected(String),
    Connected,
}

/// Keeps a connection alive on its own thread, reconnects with back-off (1 s
/// doubling to 60 s, as the web gateway did), and replays the last card after
/// a reconnect. Discord being closed is normal, not an error.
pub struct Presence {
    tx: Sender<Command>,
    status: std::sync::Arc<parking_lot_like::Mutex<Status>>,
    handle: Option<JoinHandle<()>>,
}

/// std's Mutex wrapped so a poisoned lock never takes the app down.
mod parking_lot_like {
    pub struct Mutex<T>(std::sync::Mutex<T>);
    impl<T> Mutex<T> {
        pub fn new(v: T) -> Self {
            Self(std::sync::Mutex::new(v))
        }
        pub fn lock(&self) -> std::sync::MutexGuard<'_, T> {
            self.0.lock().unwrap_or_else(|e| e.into_inner())
        }
    }
}

impl Presence {
    pub fn start(client_id: impl Into<String>) -> Self {
        let client_id = client_id.into();
        let (tx, rx) = mpsc::channel();
        let status = std::sync::Arc::new(parking_lot_like::Mutex::new(Status::Disconnected("Not started".into())));
        let worker_status = status.clone();
        let handle = std::thread::Builder::new()
            .name("discord-rpc".into())
            .spawn(move || run(client_id, rx, worker_status))
            .expect("spawning the Discord thread");
        Self { tx, status, handle: Some(handle) }
    }

    pub fn set(&self, activity: Activity) {
        let _ = self.tx.send(Command::Set(activity));
    }

    pub fn clear(&self) {
        let _ = self.tx.send(Command::Clear);
    }

    pub fn status(&self) -> Status {
        self.status.lock().clone()
    }
}

impl Drop for Presence {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Stop);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run(client_id: String, rx: Receiver<Command>, status: std::sync::Arc<parking_lot_like::Mutex<Status>>) {
    let mut conn: Option<Connection> = None;
    let mut wanted: Option<Activity> = None;
    let mut sent: Option<Option<Activity>> = None;
    let mut backoff = Duration::from_secs(1);
    let mut next_try = Instant::now();

    loop {
        let wait = if conn.is_none() && wanted.is_some() { next_try.saturating_duration_since(Instant::now()) } else { Duration::from_secs(30) };
        match rx.recv_timeout(wait) {
            Ok(Command::Set(a)) => wanted = Some(a),
            Ok(Command::Clear) => wanted = None,
            Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => {
                if let Some(c) = conn.as_mut() {
                    let _ = c.set_activity(None);
                }
                return;
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        // Drain bursts: only the latest card matters.
        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                Command::Set(a) => wanted = Some(a),
                Command::Clear => wanted = None,
                Command::Stop => return,
            }
        }

        if conn.is_none() {
            // A cleared card needs no connection.
            if wanted.is_none() || Instant::now() < next_try {
                continue;
            }
            match Connection::open(&client_id) {
                Ok(c) => {
                    conn = Some(c);
                    sent = None;
                    backoff = Duration::from_secs(1);
                    *status.lock() = Status::Connected;
                }
                Err(e) => {
                    *status.lock() = Status::Disconnected(e.to_string());
                    next_try = Instant::now() + backoff;
                    backoff = (backoff * 2).min(Duration::from_secs(60));
                    continue;
                }
            }
        }

        if sent.as_ref() == Some(&wanted) {
            continue;
        }
        if let Some(c) = conn.as_mut() {
            match c.set_activity(wanted.as_ref()) {
                Ok(()) => sent = Some(wanted.clone()),
                Err(e) => {
                    log::warn!("discord: {e:#}");
                    conn = None;
                    sent = None;
                    *status.lock() = Status::Disconnected(e.to_string());
                    next_try = Instant::now() + backoff;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> NowPlaying {
        NowPlaying {
            video_id: "abc".into(),
            title: "Espresso".into(),
            artist: "Sabrina Carpenter".into(),
            album: Some("Short n' Sweet".into()),
            artwork_url: Some("https://lh3.googleusercontent.com/x=w544-h544".into()),
            position_ms: 30_000,
            duration_ms: 175_000,
            playback_rate: 1.25,
        }
    }

    fn options() -> CardOptions {
        CardOptions {
            kind: ActivityType::Listening,
            lead_with_song: true,
            buttons: vec![
                Button { label: "Listen".into(), url: "https://music.youtube.com/watch?v={video_id}".into() },
                Button { label: "Search".into(), url: "https://example.com/?q={song_name}+{artist_name}".into() },
                Button { label: "Third".into(), url: "https://example.com".into() },
            ],
        }
    }

    #[test]
    fn card_divides_out_the_rate() {
        let a = Activity::for_track(&track(), &options(), 1_000_000);
        assert_eq!(a.details, "Espresso [1.25x]");
        assert_eq!(a.state, "Sabrina Carpenter");
        assert_eq!(a.start_ms, Some(1_000_000 - 24_000));
        assert_eq!(a.end_ms, Some(1_000_000 - 24_000 + 140_000));
        assert_eq!(a.buttons.len(), 2);
        assert_eq!(a.buttons[0].url, "https://music.youtube.com/watch?v=abc");
        assert_eq!(a.buttons[1].url, "https://example.com/?q=Espresso+Sabrina+Carpenter");
    }

    #[test]
    fn json_shape() {
        let v = Activity::for_track(&track(), &options(), 0).to_json();
        assert_eq!(v["type"], 2);
        // The status line names the artist: `state` when the song leads.
        assert_eq!(v["status_display_type"], 1);
        assert_eq!(v["state"], "Sabrina Carpenter");
        assert!(v["assets"]["large_image"].as_str().unwrap().starts_with("https://"));
        assert!(v["timestamps"]["end"].is_i64());
    }

    #[test]
    fn short_fields_are_padded() {
        assert_eq!(clip("A", 128).chars().count(), 2);
    }

    /// Talks to a local stand-in for Discord over a real socket/pipe-shaped stream.
    #[test]
    fn frames_round_trip() {
        struct Loop(std::io::Cursor<Vec<u8>>, Vec<u8>);
        impl Read for Loop {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.0.read(buf)
            }
        }
        impl Write for Loop {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.1.extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let reply = serde_json::to_vec(&json!({"cmd": "SET_ACTIVITY", "nonce": "1", "evt": null})).unwrap();
        let mut input = Vec::new();
        input.extend_from_slice(&OP_FRAME.to_le_bytes());
        input.extend_from_slice(&(reply.len() as u32).to_le_bytes());
        input.extend_from_slice(&reply);
        let mut conn = Connection { pipe: Box::new(Loop(std::io::Cursor::new(input), Vec::new())), nonce: 0 };
        conn.set_activity(None).unwrap();
    }
}
