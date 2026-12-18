//! Generic external plugin host (newline-delimited JSON-RPC over stdio).
//!
//! Any standalone plugin can be loaded by path: a program (`.anp`), or a
//! Python (`.py`) or Node.js (`.js`, `.mjs`) script run by that interpreter.
//! Anora knows nothing about the plugin's internals, APIs, or protocols — the
//! plugin advertises its own manifest, providers, qualities and what each
//! provider can do: search, download, stream, lyrics, playlists, song-menu
//! actions, and which player events it wants to hear about.
//! The protocol is documented in `docs/EXTENSIONS.md`.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

fn de_null_str<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

fn de_null_vec<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<T>, D::Error> {
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}

fn de_null_i64<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    Ok(Option::<i64>::deserialize(d)?.unwrap_or(0))
}

fn de_null_bool<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(Option::<bool>::deserialize(d)?.unwrap_or(false))
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginManifest {
    #[serde(default, deserialize_with = "de_null_str")]
    pub id: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub name: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub version: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub author: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub description: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub badge: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub cta_label: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub cta_url: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub config_label: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub config_hint: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub default_config_dir: String,
    /// Player events sent to `event` (see `EVENTS`); empty, none.
    #[serde(default, deserialize_with = "de_null_vec")]
    pub events: Vec<String>,
}

/// The player events an extension can ask for in its manifest's `events`.
pub const EVENTS: [&str; 5] = ["track_started", "track_paused", "track_resumed", "track_finished", "track_liked"];

/// A command a provider adds to every song's menu (`action`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginAction {
    #[serde(default, deserialize_with = "de_null_str")]
    pub id: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub label: String,
}

/// One of a provider's playlists (`playlists`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginPlaylist {
    #[serde(default, deserialize_with = "de_null_str")]
    pub id: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub name: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub description: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub cover_url: String,
    #[serde(default, deserialize_with = "de_null_i64")]
    pub track_count: i64,
}

/// What an action asks Anora to do afterwards: say something, open a page.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct PluginActionResult {
    #[serde(default, deserialize_with = "de_null_str")]
    pub message: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub open_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginQualityOption {
    #[serde(default, deserialize_with = "de_null_str")]
    pub id: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub label: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub description: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginProvider {
    #[serde(default, deserialize_with = "de_null_str")]
    pub id: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub name: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub display_name: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub version: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub description: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, deserialize_with = "de_null_str")]
    pub error_message: String,
    #[serde(default)]
    pub has_search: bool,
    #[serde(default)]
    pub has_download: bool,
    /// Plays its songs without downloading them first (`stream`).
    #[serde(default)]
    pub has_stream: bool,
    /// Finds timed lyrics (`lyrics`).
    #[serde(default)]
    pub has_lyrics: bool,
    /// Lists playlists (`playlists`, `playlist_tracks`) Anora can import.
    #[serde(default)]
    pub has_playlists: bool,
    /// Commands added to the song menu (`action`).
    #[serde(default, deserialize_with = "de_null_vec")]
    pub actions: Vec<PluginAction>,
    #[serde(default, deserialize_with = "de_null_vec")]
    pub quality_options: Vec<PluginQualityOption>,
}

impl PluginProvider {
    pub fn label(&self) -> &str {
        if self.display_name.is_empty() {
            if self.name.is_empty() { &self.id } else { &self.name }
        } else {
            &self.display_name
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PluginTrack {
    #[serde(default, deserialize_with = "de_null_str")]
    pub id: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub name: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub artists: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub album_name: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub album_artist: String,
    #[serde(default, deserialize_with = "de_null_i64")]
    pub duration_ms: i64,
    #[serde(default, deserialize_with = "de_null_str")]
    pub cover_url: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub release_date: String,
    #[serde(default, deserialize_with = "de_null_i64")]
    pub track_number: i64,
    #[serde(default, deserialize_with = "de_null_str")]
    pub isrc: String,
    #[serde(default, deserialize_with = "de_null_str")]
    pub provider_id: String,
    #[serde(default, deserialize_with = "de_null_bool")]
    pub explicit: bool,
    #[serde(default)]
    pub extra: Value,
}

#[derive(Clone, Debug)]
pub struct PluginDownloadRequest {
    pub provider_id: String,
    pub quality: String,
    pub output_dir: PathBuf,
    pub embed_metadata: bool,
    pub embed_lyrics: bool,
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub cover_url: String,
    pub duration_ms: i64,
    pub track_number: i64,
    pub release_date: String,
    pub isrc: String,
    pub source_provider: String,
    pub item_id: String,
    pub extra: Value,
}

/// Where an extension's song plays from (`PluginRuntime::stream`).
#[derive(Clone, Debug, PartialEq)]
pub enum PluginStream {
    Url(String),
    File(PathBuf),
}

#[derive(Clone, Debug)]
pub struct PluginDownloadOutcome {
    pub file_path: PathBuf,
}

#[derive(Clone, Debug)]
pub struct VerificationRequired {
    pub plugin_id: String,
    pub provider_id: String,
    pub auth_url: String,
}

impl std::fmt::Display for VerificationRequired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Verification required for {} ({})", self.provider_id, self.plugin_id)
    }
}

impl std::error::Error for VerificationRequired {}

struct RpcIo {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Drop for RpcIo {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct PluginRuntime {
    pub path: PathBuf,
    pub manifest: PluginManifest,
    io: Mutex<RpcIo>,
    next_id: AtomicU64,
}

fn prepare_plugin_binary(path: &Path, data_dir: &Path) -> Result<PathBuf> {
    let bytes = std::fs::read(path).with_context(|| format!("reading plugin {}", path.display()))?;
    let payload = bytes.strip_prefix(b"ANP1").unwrap_or(&bytes);
    let hash = format!("{:x}", md5::compute(payload));
    let cache_dir = data_dir.join("plugins").join("cache");
    std::fs::create_dir_all(&cache_dir)?;
    let bin_name = if cfg!(windows) {
        format!("{hash}.exe")
    } else {
        hash
    };
    let cached = cache_dir.join(bin_name);
    if !cached.exists() {
        std::fs::write(&cached, payload)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&cached, std::fs::Permissions::from_mode(0o700));
        }
    }
    Ok(cached)
}

/// The ways to start the extension at `path`, first choice first: a script
/// by its interpreter (each one this OS might have), a program as itself.
fn launchers(path: &Path, data_dir: &Path) -> Result<Vec<Vec<std::ffi::OsString>>> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    let script = path.as_os_str().to_owned();
    let with = |interp: &[&str]| -> Vec<std::ffi::OsString> { interp.iter().map(Into::into).chain([script.clone()]).collect() };
    Ok(match ext.as_str() {
        "py" if cfg!(windows) => vec![with(&["py", "-3"]), with(&["python"])],
        "py" => vec![with(&["python3"]), with(&["python"])],
        "js" | "mjs" | "cjs" => vec![with(&["node"])],
        _ => vec![vec![prepare_plugin_binary(path, data_dir)?.into_os_string()]],
    })
}

/// What to install for a script extension that wouldn't start.
fn missing_interpreter(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase().as_str() {
        "py" => "This extension is a Python script: install Python 3 from python.org",
        "js" | "mjs" | "cjs" => "This extension is a JavaScript file: install Node.js from nodejs.org",
        _ => "This extension couldn't be started",
    }
}

impl PluginRuntime {
    pub fn spawn(path: &Path, data_dir: &Path, config_dir: Option<&str>) -> Result<(Arc<Self>, Vec<PluginProvider>)> {
        if !path.is_file() {
            bail!("Plugin file not found: {}", path.display());
        }
        let mut child = None;
        for argv in launchers(path, data_dir)? {
            let mut cmd = Command::new(&argv[0]);
            cmd.args(&argv[1..])
                .arg("--stdio")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit());
            if let Some(dir) = path.parent() {
                cmd.current_dir(dir);
            }
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            match cmd.spawn() {
                Ok(c) => {
                    child = Some(c);
                    break;
                }
                // This interpreter isn't installed: try the next one.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e).with_context(|| format!("starting plugin {}", path.display())),
            }
        }
        let Some(mut child) = child else { bail!("{}", missing_interpreter(path)) };
        let stdin = child.stdin.take().context("plugin stdin missing")?;
        let stdout = BufReader::new(child.stdout.take().context("plugin stdout missing")?);
        let io = Mutex::new(RpcIo { child, stdin, stdout });

        let mut rt = Self {
            path: path.to_path_buf(),
            manifest: PluginManifest::default(),
            io,
            next_id: AtomicU64::new(1),
        };
        let manifest_val = rt.call("manifest", json!({}))?;
        let manifest: PluginManifest =
            serde_json::from_value(manifest_val).context("parsing plugin manifest")?;
        rt.manifest = manifest;

        let effective_config = config_dir
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&rt.manifest.default_config_dir);
        let plugin_data = data_dir.join("plugins").join(&rt.manifest.id);
        std::fs::create_dir_all(&plugin_data)?;
        let providers_val = rt.call(
            "init",
            json!({
                "data_dir": plugin_data.to_string_lossy(),
                "config_dir": effective_config,
            }),
        )?;
        let providers: Vec<PluginProvider> =
            serde_json::from_value(providers_val).context("parsing plugin providers")?;
        Ok((Arc::new(rt), providers))
    }

    fn call(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let req = json!({ "id": id, "method": method, "params": params });
        let mut line = serde_json::to_string(&req)?;
        line.push('\n');

        let mut io = self.io.lock();
        io.stdin
            .write_all(line.as_bytes())
            .context("writing to plugin")?;
        io.stdin.flush().context("flushing plugin stdin")?;

        let mut resp_line = String::new();
        let n = io
            .stdout
            .read_line(&mut resp_line)
            .context("reading plugin response")?;
        if n == 0 {
            bail!("Plugin {} exited unexpectedly", self.path.display());
        }
        let resp: Value = serde_json::from_str(resp_line.trim())
            .with_context(|| format!("invalid JSON from plugin: {}", resp_line.trim()))?;
        if let Some(err) = resp.get("error").filter(|e| !e.is_null()) {
            let code = err["code"].as_str().unwrap_or("");
            if code == "verification_required" {
                return Err(anyhow::Error::new(VerificationRequired {
                    plugin_id: self.manifest.id.clone(),
                    provider_id: err["provider_id"].as_str().unwrap_or("").to_string(),
                    auth_url: err["auth_url"].as_str().unwrap_or("").to_string(),
                }));
            }
            let msg = err["message"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("plugin call failed");
            bail!("{msg}");
        }
        Ok(resp.get("result").cloned().unwrap_or(Value::Null))
    }

    pub fn list_providers(&self) -> Result<Vec<PluginProvider>> {
        let val = self.call("list_providers", json!({}))?;
        Ok(serde_json::from_value(val)?)
    }

    pub fn set_provider_enabled(&self, provider_id: &str, enabled: bool) -> Result<Vec<PluginProvider>> {
        let val = self.call(
            "set_provider_enabled",
            json!({ "provider_id": provider_id, "enabled": enabled }),
        )?;
        Ok(serde_json::from_value(val)?)
    }

    pub fn search(&self, provider_id: &str, query: &str, limit: isize) -> Result<Vec<PluginTrack>> {
        let val = self.call(
            "search",
            json!({ "provider_id": provider_id, "query": query, "limit": limit }),
        )?;
        let mut tracks: Vec<PluginTrack> = serde_json::from_value(val)?;
        for t in &mut tracks {
            if t.provider_id.is_empty() {
                t.provider_id = provider_id.to_string();
            }
        }
        Ok(tracks)
    }

    pub fn download(&self, req: &PluginDownloadRequest) -> Result<PluginDownloadOutcome> {
        let val = self.call(
            "download",
            json!({
                "provider_id": req.provider_id,
                "quality": req.quality,
                "output_dir": req.output_dir.to_string_lossy(),
                "embed_metadata": req.embed_metadata,
                "embed_lyrics": req.embed_lyrics,
                "track": {
                    "id": req.track_id,
                    "title": req.title,
                    "artist": req.artist,
                    "album": req.album,
                    "album_artist": req.album_artist,
                    "cover_url": req.cover_url,
                    "duration_ms": req.duration_ms,
                    "track_number": req.track_number,
                    "release_date": req.release_date,
                    "isrc": req.isrc,
                    "source_provider": req.source_provider,
                    "item_id": req.item_id,
                    "extra": req.extra,
                }
            }),
        )?;
        let file_path = val["file_path"]
            .as_str()
            .filter(|s| !s.is_empty())
            .context("plugin download returned no file_path")?;
        Ok(PluginDownloadOutcome {
            file_path: PathBuf::from(file_path),
        })
    }

    /// Where to play `track` from without downloading it: a link, or a file
    /// the extension made. `{"url": …}` or `{"file_path": …}`.
    pub fn stream(&self, provider_id: &str, track: &PluginTrack) -> Result<PluginStream> {
        let val = self.call("stream", json!({ "provider_id": provider_id, "track": track }))?;
        if let Some(url) = val["url"].as_str().filter(|s| s.starts_with("https://") || s.starts_with("http://")) {
            return Ok(PluginStream::Url(url.to_string()));
        }
        match val["file_path"].as_str().filter(|s| !s.is_empty()) {
            Some(p) => Ok(PluginStream::File(PathBuf::from(p))),
            None => bail!("the extension gave nothing to play"),
        }
    }

    /// Timed lyrics as LRC text, or None when it has none for this song.
    pub fn lyrics(&self, provider_id: &str, title: &str, artist: &str, album: Option<&str>, duration_ms: u64) -> Result<Option<String>> {
        let val = self.call(
            "lyrics",
            json!({ "provider_id": provider_id, "title": title, "artist": artist, "album": album, "duration_ms": duration_ms }),
        )?;
        Ok(val["lrc"].as_str().filter(|s| !s.trim().is_empty()).map(String::from))
    }

    /// The provider's playlists, for importing into Anora.
    pub fn playlists(&self, provider_id: &str) -> Result<Vec<PluginPlaylist>> {
        Ok(serde_json::from_value(self.call("playlists", json!({ "provider_id": provider_id }))?)?)
    }

    /// The songs of one of `playlists`.
    pub fn playlist_tracks(&self, provider_id: &str, playlist_id: &str) -> Result<Vec<PluginTrack>> {
        let val = self.call("playlist_tracks", json!({ "provider_id": provider_id, "playlist_id": playlist_id }))?;
        let mut tracks: Vec<PluginTrack> = serde_json::from_value(val)?;
        for t in &mut tracks {
            if t.provider_id.is_empty() {
                t.provider_id = provider_id.to_string();
            }
        }
        Ok(tracks)
    }

    /// Runs one of the provider's song-menu `actions` on `track` (Anora's
    /// song: `video_id`, `title`, `artist`, `album`, `duration_ms`, `file_path`).
    pub fn action(&self, provider_id: &str, action_id: &str, track: &Value) -> Result<PluginActionResult> {
        let val = self.call("action", json!({ "provider_id": provider_id, "action_id": action_id, "track": track }))?;
        Ok(serde_json::from_value(val).unwrap_or_default())
    }

    /// Tells the extension about a player event it asked for (`manifest.events`).
    /// Its answer is ignored.
    pub fn event(&self, kind: &str, track: &Value) -> Result<()> {
        self.call("event", json!({ "type": kind, "track": track }))?;
        Ok(())
    }

    pub fn complete_verification(&self, provider_id: &str, grant: &str) -> Result<()> {
        self.call(
            "complete_verification",
            json!({ "provider_id": provider_id, "grant": grant }),
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_start_with_their_interpreter() {
        let dir = std::env::temp_dir();
        let py = launchers(Path::new("ext.py"), &dir).unwrap();
        assert_eq!(py[0].last().unwrap(), "ext.py");
        assert!(py.iter().all(|argv| argv[0] != "ext.py"), "a script is never run as a program");
        let js = launchers(Path::new("ext.MJS"), &dir).unwrap();
        assert_eq!(js, vec![vec![std::ffi::OsString::from("node"), "ext.MJS".into()]]);
    }

    #[test]
    fn new_abilities_parse_and_default_off() {
        let p: PluginProvider = serde_json::from_str(r#"{"id":"a","has_playlists":true,"actions":[{"id":"x","label":"Do X"}]}"#).unwrap();
        assert!(p.has_playlists && p.actions[0].label == "Do X");
        let old: PluginProvider = serde_json::from_str(r#"{"id":"b","actions":null}"#).unwrap();
        assert!(!old.has_playlists && old.actions.is_empty());
        let m: PluginManifest = serde_json::from_str(r#"{"id":"m","events":["track_started"]}"#).unwrap();
        assert_eq!(m.events, ["track_started"]);
    }
}
