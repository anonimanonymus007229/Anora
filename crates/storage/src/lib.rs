//! Everything the app keeps between launches, replacing the web app's
//! localStorage, IndexedDB and the extension's `storage.local`:
//!
//! - **Settings**: one JSON file (`settings.json`), written atomically.
//! - **Secrets** (OAuth tokens, Last.fm session keys, module URLs that carry
//!   a token): the OS credential store (Keychain, Credential Manager, Secret
//!   Service) through `keyring`. Never written to disk in the clear.
//! - **Library, downloads, history, the scrobble outbox and the response
//!   cache**: SQLite (`library.db`).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use parking_lot::Mutex;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use state::Settings;

pub mod wrapped;

pub const APP_DIR: &str = "Anora";
const KEYRING_SERVICE: &str = "app.anora.desktop";
/// What the app was called before Anora: its folders move over the first
/// time they're needed. (Not "BitChord": that's the web app's own desktop app now.)
const LEGACY_APP_DIRS: [&str; 1] = ["Sonora"];
/// Keychain entries saved under the older names, newest first.
const LEGACY_KEYRING_SERVICES: [&str; 2] = ["app.sonora.desktop", "in.bitchord.desktop"];

/// `base/Anora`, after moving an older name's folder into it: renamed whole
/// when there's no Anora folder yet, else merged in. Files Anora already has
/// win; the older copies end up in `Anora/Sonora leftovers`, so no old
/// folder is left behind. Anything in use stays put until the next start.
fn app_dir_in(base: PathBuf) -> PathBuf {
    let dir = base.join(APP_DIR);
    for (name, legacy) in LEGACY_APP_DIRS.iter().map(|n| (n, base.join(n))).filter(|(_, p)| p.is_dir()) {
        if !dir.exists() {
            match std::fs::rename(&legacy, &dir) {
                Ok(()) => continue,
                Err(e) => {
                    log::warn!("couldn't move {} to {}: {e}", legacy.display(), dir.display());
                    return legacy;
                }
            }
        }
        merge_dir(&legacy, &dir);
        if legacy.exists() {
            let aside = dir.join(format!("{name} leftovers"));
            if !aside.exists() {
                let _ = std::fs::rename(&legacy, &aside);
            }
        }
    }
    dir
}

/// Moves what `from` holds into `to`, folder by folder, then removes `from` if empty.
fn merge_dir(from: &Path, to: &Path) {
    let _ = std::fs::create_dir_all(to);
    for entry in std::fs::read_dir(from).into_iter().flatten().flatten() {
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        if !dst.exists() {
            if let Err(e) = std::fs::rename(&src, &dst) {
                log::warn!("couldn't move {} to {}: {e}", src.display(), dst.display());
            }
        } else if src.is_dir() && dst.is_dir() {
            merge_dir(&src, &dst);
        }
    }
    let _ = std::fs::remove_dir(from);
}

/// Older names' folders that are gone now, with the Anora folder their files
/// went to: paths saved while they existed are pointed there (`Database::move_paths`).
pub fn moved_folders() -> Vec<(PathBuf, PathBuf)> {
    [dirs::data_dir(), dirs::cache_dir(), dirs::audio_dir().or_else(dirs::home_dir)]
        .into_iter()
        .flatten()
        .flat_map(|base| LEGACY_APP_DIRS.iter().map(move |n| (base.join(n), base.join(APP_DIR))))
        .filter(|(old, new)| !old.exists() && new.exists())
        .collect()
}

/// `path` under `new` instead of `old`, when it was under `old`.
pub fn moved_path(path: &str, old: &Path, new: &Path) -> Option<String> {
    Path::new(path).strip_prefix(old).ok().map(|rest| new.join(rest).to_string_lossy().into_owned())
}

/// Where the app's files live: `%APPDATA%\Anora`, `~/Library/Application Support/Anora`, `~/.local/share/Anora`.
pub fn data_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| app_dir_in(dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")))).clone()
}

/// Local files' covers, small and one per album (`providers::local`).
pub fn covers_dir() -> PathBuf {
    cache_dir().join("covers")
}

pub fn cache_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| match dirs::cache_dir() {
        Some(base) => app_dir_in(base),
        None => data_dir(),
    })
    .clone()
}

/// `<Music>/Anora`, the default download folder (`<Music>/Sonora` moves into it).
pub fn default_download_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| app_dir_in(dirs::audio_dir().or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from(".")))).clone()
}

// ---- Settings --------------------------------------------------------------------------

pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    pub fn new(dir: &Path) -> Self {
        Self { path: dir.join("settings.json") }
    }

    /// A missing or unreadable file gives the defaults; a corrupt one is kept aside.
    pub fn load(&self) -> Settings {
        let mut settings: Settings = match std::fs::read_to_string(&self.path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|_| {
                let _ = std::fs::rename(&self.path, self.path.with_extension("json.bad"));
                Settings::default()
            }),
            Err(_) => Settings::default(),
        };
        // The Discord button saved under the old name points at a repository that's gone.
        for b in &mut settings.discord.buttons {
            if b.url == "https://github.com/skidium/Sonora" {
                b.url = "https://github.com/skidium/Anora".into();
                if b.label == "Get Sonora" {
                    b.label = "Get Anora".into();
                }
            }
        }
        settings
    }

    pub fn save(&self, settings: &Settings) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(settings)?)?;
        std::fs::rename(&tmp, &self.path).context("replacing settings.json")?;
        Ok(())
    }
}

// ---- Secrets ---------------------------------------------------------------------------

const CHUNK_CHARS: usize = 1_000;
/// One keychain conversation at a time within the app.
static SECRETS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// (Named before the rename; kept so values saved then still read.)
const CHUNKED_PREFIX: &str = "bitchord-chunked:";

/// The OS credential store. Keys are short names ("google", "spotify", "lastfm").
#[derive(Clone, Copy, Debug, Default)]
pub struct Secrets;

impl Secrets {
    fn entry(key: &str) -> Result<keyring::Entry> {
        keyring::Entry::new(KEYRING_SERVICE, key).map_err(|e| anyhow::anyhow!("keychain: {e}"))
    }

    fn get_one(key: &str) -> Option<String> {
        if let Some(value) = Self::entry(key).ok()?.get_password().ok() {
            return Some(value);
        }
        // Saved before the rename: move it to Anora's service.
        let (legacy, value) = LEGACY_KEYRING_SERVICES
            .iter()
            .filter_map(|s| keyring::Entry::new(s, key).ok())
            .find_map(|e| e.get_password().ok().map(|v| (e, v)))?;
        if Self::set_one(key, &value).is_ok() {
            let _ = legacy.delete_credential();
        }
        Some(value)
    }

    fn set_one(key: &str, value: &str) -> Result<()> {
        Self::entry(key)?.set_password(value).map_err(|e| anyhow::anyhow!("keychain: {e}"))
    }

    fn delete_one(key: &str) {
        if let Ok(entry) = Self::entry(key) {
            let _ = entry.delete_credential();
        }
    }

    /// Where a long value's parts are, from its head entry: `bitchord-chunked:<n>`
    /// (parts `key#i`, the first format) or `bitchord-chunked:<gen>:<n>`
    /// (parts `key#gen.i`).
    fn parts_of(key: &str, head: &str) -> Option<Vec<String>> {
        let rest = head.strip_prefix(CHUNKED_PREFIX)?;
        match rest.split_once(':') {
            Some((generation, n)) => Some((0..n.parse::<usize>().ok()?).map(|i| format!("{key}#{generation}.{i}")).collect()),
            None => Some((0..rest.parse::<usize>().ok()?).map(|i| format!("{key}#{i}")).collect()),
        }
    }

    pub fn get(&self, key: &str) -> Option<String> {
        let _held = SECRETS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let head = Self::get_one(key)?;
        let Some(parts) = Self::parts_of(key, &head) else { return Some(head) };
        parts.iter().map(|p| Self::get_one(p)).collect()
    }

    /// Windows Credential Manager holds at most 2,560 bytes (1,280 UTF-16
    /// characters) per entry, less than a browser's cookie header, so longer
    /// values are split into parts with `key` naming them.
    ///
    /// A value is never seen half-written: the new parts are written under a
    /// fresh name first, then `key` is switched to them in one write, then
    /// the old parts go. Within the app a lock keeps readers and writers apart
    /// (the extension bridge writes from its own thread while the UI reads).
    pub fn set(&self, key: &str, value: &str) -> Result<()> {
        let _held = SECRETS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let old = Self::get_one(key).and_then(|h| Self::parts_of(key, &h)).unwrap_or_default();
        let chars: Vec<char> = value.chars().collect();
        if chars.len() <= CHUNK_CHARS {
            Self::set_one(key, value)?;
        } else {
            let generation = format!("{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0) & 0xffff_ffff);
            let parts: Vec<String> = chars.chunks(CHUNK_CHARS).map(|c| c.iter().collect()).collect();
            for (i, part) in parts.iter().enumerate() {
                Self::set_one(&format!("{key}#{generation}.{i}"), part)?;
            }
            Self::set_one(key, &format!("{CHUNKED_PREFIX}{generation}:{}", parts.len()))?;
        }
        for part in old {
            Self::delete_one(&part);
        }
        Ok(())
    }

    pub fn delete(&self, key: &str) {
        let _held = SECRETS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(parts) = Self::get_one(key).and_then(|h| Self::parts_of(key, &h)) {
            for part in parts {
                Self::delete_one(&part);
            }
        }
        Self::delete_one(key);
    }

    pub fn get_json<T: for<'de> Deserialize<'de>>(&self, key: &str) -> Option<T> {
        serde_json::from_str(&self.get(key)?).ok()
    }

    pub fn set_json<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        self.set(key, &serde_json::to_string(value)?)
    }
}

// ---- Database --------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LocalTrack {
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub track_no: Option<u32>,
    pub disc_no: Option<u32>,
    pub year: Option<u32>,
    pub genre: Option<String>,
    pub duration_sec: u32,
    pub codec: Option<String>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u32>,
    pub bitrate_kbps: Option<u32>,
    pub channels: Option<u32>,
    /// Path of the cover cached beside the database, when the file embeds one.
    pub artwork: Option<String>,
    pub modified: i64,
    /// The YouTube videoId this file was downloaded from, if any.
    pub source_id: Option<String>,
}

/// Puts On This Computer in the order picked above the list.
pub fn sort_local(files: &mut [LocalTrack], order: state::LocalSort) {
    use state::LocalSort::*;
    let key = |s: &str| s.to_lowercase();
    let album = |t: &LocalTrack| key(t.album.as_deref().unwrap_or(""));
    let number = |t: &LocalTrack| (t.disc_no.unwrap_or(0), t.track_no.unwrap_or(0));
    match order {
        Artist => files.sort_by_cached_key(|t| (key(&t.artist), album(t), number(t), key(&t.title))),
        Title => files.sort_by_cached_key(|t| (key(&t.title), key(&t.artist))),
        Album => files.sort_by_cached_key(|t| (album(t), number(t), key(&t.title))),
        Newest => files.sort_by_key(|t| std::cmp::Reverse(t.modified)),
        Oldest => files.sort_by_key(|t| t.modified),
    }
}

impl LocalTrack {
    pub fn to_track(&self) -> model::Track {
        model::Track {
            video_id: self.source_id.clone().unwrap_or_else(|| format!("local:{}", self.path)),
            title: self.title.clone(),
            artists: vec![model::ArtistRef { name: self.artist.clone(), id: None }],
            album: self.album.as_ref().map(|a| model::AlbumRef { name: a.clone(), id: None }),
            duration_sec: Some(self.duration_sec),
            explicit: false,
            thumbnail: self.artwork.as_ref().map(|p| format!("file://{p}")),
            index: self.track_no,
            plays: None,
            unavailable: None,
            local_path: Some(self.path.clone()),
            video: Some(false),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HistoryRow {
    pub track: model::Track,
    pub played_at: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AnoraPlaylist {
    pub id: i64,
    pub name: String,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PendingScrobble {
    pub id: i64,
    pub service: String,
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub duration_sec: u32,
    pub started_at: i64,
    pub attempts: u32,
}

pub struct Database {
    conn: Mutex<Connection>,
}

const SCHEMA: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;
CREATE TABLE IF NOT EXISTS local_tracks (
  path TEXT PRIMARY KEY,
  data TEXT NOT NULL,
  title TEXT NOT NULL,
  artist TEXT NOT NULL,
  album TEXT,
  modified INTEGER NOT NULL,
  source_id TEXT
);
CREATE INDEX IF NOT EXISTS local_tracks_album ON local_tracks(album, artist);
CREATE INDEX IF NOT EXISTS local_tracks_source ON local_tracks(source_id);
CREATE TABLE IF NOT EXISTS history (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  video_id TEXT NOT NULL,
  track TEXT NOT NULL,
  played_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS history_played ON history(played_at DESC);
CREATE TABLE IF NOT EXISTS scrobble_outbox (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  service TEXT NOT NULL,
  artist TEXT NOT NULL,
  title TEXT NOT NULL,
  album TEXT,
  duration_sec INTEGER NOT NULL,
  started_at INTEGER NOT NULL,
  attempts INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS cache (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL,
  expires_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS session (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS anora_playlists (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL,
  created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS anora_playlist_tracks (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  playlist_id INTEGER NOT NULL REFERENCES anora_playlists(id) ON DELETE CASCADE,
  video_id TEXT NOT NULL,
  track TEXT NOT NULL,
  added_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS anora_playlist_tracks_list ON anora_playlist_tracks(playlist_id, id);
"#;

pub fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

impl Database {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    pub fn in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    // -- local library

    pub fn upsert_local(&self, track: &LocalTrack) -> Result<()> {
        self.conn.lock().execute(
            "INSERT INTO local_tracks (path, data, title, artist, album, modified, source_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(path) DO UPDATE SET data = ?2, title = ?3, artist = ?4, album = ?5, modified = ?6, source_id = ?7",
            params![track.path, serde_json::to_string(track)?, track.title, track.artist, track.album, track.modified, track.source_id],
        )?;
        Ok(())
    }

    /// Paths saved under `old` (a folder that moved) pointed under `new`: local
    /// files, and the songs history and playlists keep with their paths.
    pub fn move_paths(&self, old: &Path, new: &Path) -> Result<()> {
        let sep = std::path::MAIN_SEPARATOR;
        let (old, new) = (format!("{}{sep}", old.display()), format!("{}{sep}", new.display()));
        // As they appear inside the JSON columns.
        let json = |s: &str| serde_json::to_string(s).map(|q| q[1..q.len() - 1].to_string());
        let (old_json, new_json) = (json(&old)?, json(&new)?);
        let conn = self.conn.lock();
        conn.execute("UPDATE OR IGNORE local_tracks SET path = ?2 || substr(path, length(?1) + 1) WHERE substr(path, 1, length(?1)) = ?1", [&old, &new])?;
        for (table, column) in [("local_tracks", "data"), ("history", "track"), ("anora_playlist_tracks", "track")] {
            conn.execute(&format!("UPDATE {table} SET {column} = replace({column}, ?1, ?2) WHERE instr({column}, ?1) > 0"), [&old_json, &new_json])?;
        }
        Ok(())
    }

    /// The file's modification time as last scanned, to skip unchanged files.
    /// None (read it again) when the cover it was given is no longer on disk,
    /// as after the artwork cache moved or was cleared.
    pub fn local_modified(&self, path: &str) -> Option<i64> {
        let (modified, data): (i64, String) = self
            .conn
            .lock()
            .query_row("SELECT modified, data FROM local_tracks WHERE path = ?1", [path], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .ok()
            .flatten()?;
        let art_gone = serde_json::from_str::<LocalTrack>(&data)
            .ok()
            .and_then(|t| t.artwork)
            .is_some_and(|a| !std::path::Path::new(&a).exists());
        (!art_gone).then_some(modified)
    }

    pub fn local_tracks(&self) -> Result<Vec<LocalTrack>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT data FROM local_tracks ORDER BY artist COLLATE NOCASE, album COLLATE NOCASE, path")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.filter_map(|r| r.ok()).filter_map(|s| serde_json::from_str(&s).ok()).collect())
    }

    /// Drops rows whose files are gone, or that lie outside the library's folders.
    pub fn prune_local(&self, keep: impl Fn(&str) -> bool) -> Result<usize> {
        let paths: Vec<String> = {
            let conn = self.conn.lock();
            let mut stmt = conn.prepare("SELECT path FROM local_tracks")?;
            stmt.query_map([], |r| r.get(0))?.filter_map(|r| r.ok()).collect()
        };
        let mut removed = 0;
        for path in paths.into_iter().filter(|p| !keep(p)) {
            removed += self.conn.lock().execute("DELETE FROM local_tracks WHERE path = ?1", [path])?;
        }
        Ok(removed)
    }

    pub fn downloaded_path(&self, video_id: &str) -> Option<String> {
        self.conn
            .lock()
            .query_row("SELECT path FROM local_tracks WHERE source_id = ?1", [video_id], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
            .filter(|p: &String| Path::new(p).exists())
    }

    pub fn downloads(&self) -> Result<Vec<LocalTrack>> {
        Ok(self.local_tracks()?.into_iter().filter(|t| t.source_id.is_some()).collect())
    }

    pub fn remove_local(&self, path: &str) -> Result<()> {
        self.conn.lock().execute("DELETE FROM local_tracks WHERE path = ?1", [path])?;
        Ok(())
    }

    // -- history

    pub fn add_history(&self, track: &model::Track) -> Result<()> {
        self.conn.lock().execute(
            "INSERT INTO history (video_id, track, played_at) VALUES (?1, ?2, ?3)",
            params![track.video_id, serde_json::to_string(track)?, now_secs()],
        )?;
        Ok(())
    }

    /// Rewrites the latest play of `video_id` as `track` (a music video that
    /// played as its song).
    pub fn replace_last_history(&self, video_id: &str, track: &model::Track) -> Result<()> {
        self.conn.lock().execute(
            "UPDATE history SET video_id = ?2, track = ?3 WHERE id = (SELECT MAX(id) FROM history WHERE video_id = ?1)",
            params![video_id, track.video_id, serde_json::to_string(track)?],
        )?;
        Ok(())
    }

    pub fn history(&self, limit: usize) -> Result<Vec<HistoryRow>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT track, played_at FROM history ORDER BY played_at DESC, id DESC LIMIT ?1")?;
        let rows = stmt.query_map([limit as i64], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        Ok(rows
            .filter_map(|r| r.ok())
            .filter_map(|(t, at)| Some(HistoryRow { track: serde_json::from_str(&t).ok()?, played_at: at }))
            .collect())
    }

    /// Every play from `from` (inclusive) to `to` (exclusive), oldest first.
    pub fn history_between(&self, from: i64, to: i64) -> Result<Vec<HistoryRow>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT track, played_at FROM history WHERE played_at >= ?1 AND played_at < ?2 ORDER BY played_at, id")?;
        let rows = stmt.query_map([from, to], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        Ok(rows
            .filter_map(|r| r.ok())
            .filter_map(|(t, at)| Some(HistoryRow { track: serde_json::from_str(&t).ok()?, played_at: at }))
            .collect())
    }

    pub fn clear_history(&self) -> Result<()> {
        self.conn.lock().execute("DELETE FROM history", [])?;
        Ok(())
    }

    // -- scrobble outbox (ScrobbleOutbox.kt): failed scrobbles wait here and are retried

    pub fn queue_scrobble(&self, s: &PendingScrobble) -> Result<()> {
        self.conn.lock().execute(
            "INSERT INTO scrobble_outbox (service, artist, title, album, duration_sec, started_at, attempts) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![s.service, s.artist, s.title, s.album, s.duration_sec, s.started_at, s.attempts],
        )?;
        Ok(())
    }

    pub fn pending_scrobbles(&self, service: &str) -> Result<Vec<PendingScrobble>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT id, service, artist, title, album, duration_sec, started_at, attempts FROM scrobble_outbox WHERE service = ?1 ORDER BY started_at LIMIT 50",
        )?;
        let rows = stmt.query_map([service], |r| {
            Ok(PendingScrobble {
                id: r.get(0)?,
                service: r.get(1)?,
                artist: r.get(2)?,
                title: r.get(3)?,
                album: r.get(4)?,
                duration_sec: r.get(5)?,
                started_at: r.get(6)?,
                attempts: r.get(7)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn scrobble_done(&self, id: i64) -> Result<()> {
        self.conn.lock().execute("DELETE FROM scrobble_outbox WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn scrobble_failed(&self, id: i64) -> Result<()> {
        // Two weeks of retries is Last.fm's own limit on a scrobble's age.
        let conn = self.conn.lock();
        conn.execute("UPDATE scrobble_outbox SET attempts = attempts + 1 WHERE id = ?1", [id])?;
        conn.execute("DELETE FROM scrobble_outbox WHERE started_at < ?1", [now_secs() - 14 * 86_400])?;
        Ok(())
    }

    // -- response cache

    pub fn cache_get(&self, key: &str) -> Option<String> {
        self.conn
            .lock()
            .query_row("SELECT value FROM cache WHERE key = ?1 AND expires_at > ?2", params![key, now_secs()], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    pub fn cache_put(&self, key: &str, value: &str, ttl_secs: i64) -> Result<()> {
        self.conn.lock().execute(
            "INSERT INTO cache (key, value, expires_at) VALUES (?1, ?2, ?3) ON CONFLICT(key) DO UPDATE SET value = ?2, expires_at = ?3",
            params![key, value, now_secs() + ttl_secs],
        )?;
        Ok(())
    }

    pub fn cache_purge(&self) -> Result<()> {
        self.conn.lock().execute("DELETE FROM cache WHERE expires_at <= ?1", [now_secs()])?;
        Ok(())
    }

    // -- session: the queue and position, restored on the next launch

    // -- Anora playlists: kept on this computer, any song from any source

    /// (id, name, song count), oldest first.
    pub fn anora_playlists(&self) -> Result<Vec<AnoraPlaylist>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT p.id, p.name, COUNT(t.id) FROM anora_playlists p LEFT JOIN anora_playlist_tracks t ON t.playlist_id = p.id GROUP BY p.id ORDER BY p.id",
        )?;
        let rows = stmt.query_map([], |r| Ok(AnoraPlaylist { id: r.get(0)?, name: r.get(1)?, count: r.get::<_, i64>(2)? as usize }))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn create_anora_playlist(&self, name: &str) -> Result<i64> {
        let conn = self.conn.lock();
        conn.execute("INSERT INTO anora_playlists (name, created_at) VALUES (?1, ?2)", params![name, now_secs()])?;
        Ok(conn.last_insert_rowid())
    }

    pub fn rename_anora_playlist(&self, id: i64, name: &str) -> Result<()> {
        self.conn.lock().execute("UPDATE anora_playlists SET name = ?2 WHERE id = ?1", params![id, name])?;
        Ok(())
    }

    pub fn delete_anora_playlist(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM anora_playlist_tracks WHERE playlist_id = ?1", [id])?;
        conn.execute("DELETE FROM anora_playlists WHERE id = ?1", [id])?;
        Ok(())
    }

    /// The playlist's name and songs, in the order they were added.
    pub fn anora_playlist(&self, id: i64) -> Result<Option<(String, Vec<model::Track>)>> {
        let conn = self.conn.lock();
        let Some(name) = conn.query_row("SELECT name FROM anora_playlists WHERE id = ?1", [id], |r| r.get::<_, String>(0)).optional()? else {
            return Ok(None);
        };
        let mut stmt = conn.prepare("SELECT track FROM anora_playlist_tracks WHERE playlist_id = ?1 ORDER BY id")?;
        let tracks = stmt.query_map([id], |r| r.get::<_, String>(0))?.filter_map(|r| r.ok()).filter_map(|t| serde_json::from_str(&t).ok()).collect();
        Ok(Some((name, tracks)))
    }

    /// Adds the song unless the playlist has it already; true when added.
    pub fn add_to_anora_playlist(&self, id: i64, track: &model::Track) -> Result<bool> {
        let conn = self.conn.lock();
        let has: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM anora_playlist_tracks WHERE playlist_id = ?1 AND video_id = ?2)", params![id, track.video_id], |r| r.get(0))?;
        if has {
            return Ok(false);
        }
        conn.execute(
            "INSERT INTO anora_playlist_tracks (playlist_id, video_id, track, added_at) VALUES (?1, ?2, ?3, ?4)",
            params![id, track.video_id, serde_json::to_string(track)?, now_secs()],
        )?;
        Ok(true)
    }

    pub fn remove_from_anora_playlist(&self, id: i64, video_id: &str) -> Result<()> {
        self.conn.lock().execute("DELETE FROM anora_playlist_tracks WHERE playlist_id = ?1 AND video_id = ?2", params![id, video_id])?;
        Ok(())
    }

    pub fn session_get<T: for<'de> Deserialize<'de>>(&self, key: &str) -> Option<T> {
        let text: String = self.conn.lock().query_row("SELECT value FROM session WHERE key = ?1", [key], |r| r.get(0)).optional().ok().flatten()?;
        serde_json::from_str(&text).ok()
    }

    pub fn session_put<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        self.conn.lock().execute(
            "INSERT INTO session (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2",
            params![key, serde_json::to_string(value)?],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn long_secrets_round_trip_and_replace_cleanly() {
        let key = "test.chunked-round-trip";
        let long: String = (0..2600).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
        Secrets.set(key, &long).unwrap();
        assert_eq!(Secrets.get(key).as_deref(), Some(long.as_str()));
        let longer = format!("{long}{long}");
        Secrets.set(key, &longer).unwrap();
        assert_eq!(Secrets.get(key).as_deref(), Some(longer.as_str()));
        Secrets.set(key, "short").unwrap();
        assert_eq!(Secrets.get(key).as_deref(), Some("short"));
        Secrets.delete(key);
        assert_eq!(Secrets.get(key), None);
    }

    use super::*;

    fn local(path: &str, source: Option<&str>) -> LocalTrack {
        LocalTrack {
            path: path.into(),
            title: "T".into(),
            artist: "A".into(),
            album: Some("Al".into()),
            album_artist: None,
            track_no: Some(1),
            disc_no: None,
            year: None,
            genre: None,
            duration_sec: 200,
            codec: Some("flac".into()),
            sample_rate_hz: Some(44_100),
            bit_depth: Some(16),
            bitrate_kbps: None,
            channels: Some(2),
            artwork: None,
            modified: 1,
            source_id: source.map(Into::into),
        }
    }

    #[test]
    fn local_files_sort() {
        let file = |path: &str, title: &str, artist: &str, track: u32, modified: i64| LocalTrack {
            title: title.into(),
            artist: artist.into(),
            track_no: Some(track),
            modified,
            ..local(path, None)
        };
        let mut files = vec![file("/1", "b", "Zed", 1, 30), file("/2", "C", "abba", 2, 10), file("/3", "a", "abba", 1, 20)];
        let order = |files: &mut Vec<LocalTrack>, by| {
            sort_local(files, by);
            files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>().concat()
        };
        assert_eq!(order(&mut files, state::LocalSort::Artist), "/3/2/1");
        assert_eq!(order(&mut files, state::LocalSort::Title), "/3/1/2");
        assert_eq!(order(&mut files, state::LocalSort::Newest), "/1/3/2");
        assert_eq!(order(&mut files, state::LocalSort::Oldest), "/2/3/1");
    }

    #[test]
    fn local_library_round_trip() {
        let db = Database::in_memory().unwrap();
        db.upsert_local(&local("/a.flac", None)).unwrap();
        db.upsert_local(&local("/b.m4a", Some("vid"))).unwrap();
        assert_eq!(db.local_tracks().unwrap().len(), 2);
        assert_eq!(db.local_modified("/a.flac"), Some(1));
        assert_eq!(db.downloads().unwrap().len(), 1);
        assert_eq!(db.prune_local(|p| p == "/a.flac").unwrap(), 1);
        assert_eq!(db.local_tracks().unwrap()[0].to_track().video_id, "local:/a.flac");
    }

    #[test]
    fn moved_folders_take_their_saved_paths_along() {
        let db = Database::in_memory().unwrap();
        let (old, new) = (std::path::PathBuf::from("/m/Sonora"), std::path::PathBuf::from("/m/Anora"));
        let path = old.join("song.m4a").to_string_lossy().into_owned();
        let mut song = local(&path, Some("vid"));
        song.artwork = Some(old.join("cover.jpg").to_string_lossy().into_owned());
        db.upsert_local(&song).unwrap();
        db.upsert_local(&local(&std::path::PathBuf::from("/m/Sonora Extra/x.flac").to_string_lossy(), None)).unwrap();
        db.move_paths(&old, &new).unwrap();
        // (Not `downloaded_path`: that only answers for files that exist.)
        let row = db.local_tracks().unwrap().into_iter().find(|t| t.source_id.as_deref() == Some("vid")).unwrap();
        assert_eq!(row.path, new.join("song.m4a").to_string_lossy(), "the stored copy of the path moved too");
        assert_eq!(row.artwork.as_deref(), Some(&*new.join("cover.jpg").to_string_lossy()));
        assert!(db.local_tracks().unwrap().iter().any(|t| t.path.contains("Sonora Extra")), "a different folder that only starts the same stays");
    }

    #[test]
    fn cache_expires() {
        let db = Database::in_memory().unwrap();
        db.cache_put("k", "v", 60).unwrap();
        assert_eq!(db.cache_get("k").as_deref(), Some("v"));
        db.cache_put("k", "v", -1).unwrap();
        assert_eq!(db.cache_get("k"), None);
    }

    #[test]
    fn outbox() {
        let db = Database::in_memory().unwrap();
        let s = PendingScrobble {
            id: 0,
            service: "lastfm".into(),
            artist: "A".into(),
            title: "T".into(),
            album: None,
            duration_sec: 100,
            started_at: now_secs(),
            attempts: 0,
        };
        db.queue_scrobble(&s).unwrap();
        let pending = db.pending_scrobbles("lastfm").unwrap();
        assert_eq!(pending.len(), 1);
        db.scrobble_done(pending[0].id).unwrap();
        assert!(db.pending_scrobbles("lastfm").unwrap().is_empty());
    }

    #[test]
    fn anora_playlists_keep_songs_from_anywhere() {
        let db = super::Database::in_memory().unwrap();
        let song = |id: &str| -> model::Track { serde_json::from_value(serde_json::json!({ "video_id": id, "title": id, "artists": [], "explicit": false })).unwrap() };
        let id = db.create_anora_playlist("Mix").unwrap();
        assert!(db.add_to_anora_playlist(id, &song("yt1")).unwrap());
        assert!(db.add_to_anora_playlist(id, &song("local:C:/a.flac")).unwrap());
        assert!(!db.add_to_anora_playlist(id, &song("yt1")).unwrap(), "no duplicates");
        assert_eq!(db.anora_playlists().unwrap()[0].count, 2);
        db.remove_from_anora_playlist(id, "yt1").unwrap();
        db.rename_anora_playlist(id, "Road").unwrap();
        let (name, tracks) = db.anora_playlist(id).unwrap().unwrap();
        assert_eq!((name.as_str(), tracks[0].video_id.as_str()), ("Road", "local:C:/a.flac"));
        db.delete_anora_playlist(id).unwrap();
        assert!(db.anora_playlists().unwrap().is_empty() && db.anora_playlist(id).unwrap().is_none());
    }

    #[test]
    fn settings_file_round_trip() {
        let dir = std::env::temp_dir().join(format!("anora-test-{}", std::process::id()));
        let store = SettingsStore::new(&dir);
        let mut s = Settings::default();
        s.playback.volume = 0.3;
        store.save(&s).unwrap();
        assert_eq!(store.load().playback.volume, 0.3);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_older_names_folder_moves_to_anora() {
        let base = std::env::temp_dir().join(format!("anora-rename-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("Sonora")).unwrap();
        std::fs::write(base.join("Sonora/settings.json"), "{}").unwrap();
        std::fs::create_dir_all(base.join("BitChord")).unwrap();
        let dir = super::app_dir_in(base.clone());
        assert_eq!(dir, base.join("Anora"));
        assert!(dir.join("settings.json").exists());
        assert!(!base.join("Sonora").exists() && base.join("BitChord").exists(), "BitChord's own app keeps its folder");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn sonora_merges_into_an_existing_anora_folder() {
        let base = std::env::temp_dir().join(format!("anora-merge-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for (file, text) in [("Sonora/plugins/installed/a.anp", "old a"), ("Sonora/library.db", "old db"), ("Anora/library.db", "new db"), ("Anora/plugins/cache/x", "x")] {
            std::fs::create_dir_all(base.join(file).parent().unwrap()).unwrap();
            std::fs::write(base.join(file), text).unwrap();
        }
        let dir = super::app_dir_in(base.clone());
        assert!(!base.join("Sonora").exists(), "no Sonora folder left");
        assert_eq!(std::fs::read_to_string(dir.join("plugins/installed/a.anp")).unwrap(), "old a");
        assert!(dir.join("plugins/cache/x").exists());
        assert_eq!(std::fs::read_to_string(dir.join("library.db")).unwrap(), "new db", "Anora's own copy wins");
        assert_eq!(std::fs::read_to_string(dir.join("Sonora leftovers/library.db")).unwrap(), "old db", "the old one is kept aside");
        let moved = super::moved_path(&base.join("Sonora/plugins/installed/a.anp").to_string_lossy(), &base.join("Sonora"), &dir);
        assert_eq!(moved.as_deref(), Some(&*dir.join("plugins/installed/a.anp").to_string_lossy()));
        let _ = std::fs::remove_dir_all(base);
    }
}
