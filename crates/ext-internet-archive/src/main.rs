//! Anora extension: free music from the Internet Archive (archive.org).
//!
//! Live concerts, old 78s and LPs, netlabel and Creative Commons releases,
//! all shared by their uploaders for anyone to stream and download. Songs
//! play straight away (the Archive's MP3 copy); downloads take the original
//! upload, which is lossless (FLAC, WAV) when the uploader shared it so.
//!
//! Speaks Anora's extension protocol: one JSON request per line on stdin,
//! one JSON answer per line on stdout (`--stdio`).

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

const PROVIDER: &str = "archive";
/// Items read per search: each costs one metadata request.
const ITEMS_PER_SEARCH: usize = 8;

fn main() {
    let mut enabled = true;
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(req) = serde_json::from_str::<Value>(&line) else { continue };
        let answer = match handle(&req["method"].as_str().unwrap_or_default(), &req["params"], &mut enabled) {
            Ok(result) => json!({ "id": req["id"], "result": result }),
            Err(e) => json!({ "id": req["id"], "error": { "message": format!("{e:#}") } }),
        };
        if writeln!(out, "{answer}").and_then(|_| out.flush()).is_err() {
            break;
        }
    }
}

fn handle(method: &str, params: &Value, enabled: &mut bool) -> Result<Value> {
    Ok(match method {
        "manifest" => json!({
            "id": "internet-archive",
            "name": "Internet Archive",
            "version": env!("CARGO_PKG_VERSION"),
            "author": "Anora",
            "description": "Free music from archive.org: live concerts, old records, netlabel and Creative Commons releases. Plays straight away, and downloads the original upload, lossless when the uploader shared it that way.",
            "badge": "Free & legal",
            "cta_label": "Browse archive.org",
            "cta_url": "https://archive.org/details/audio",
        }),
        "init" | "list_providers" => providers(*enabled),
        "set_provider_enabled" => {
            *enabled = params["enabled"].as_bool().unwrap_or(true);
            providers(*enabled)
        }
        "search" => {
            let limit = params["limit"].as_i64().filter(|n| *n > 0).unwrap_or(25) as usize;
            json!(search(params["query"].as_str().unwrap_or_default(), limit)?)
        }
        "stream" => json!({ "url": file_url(&params["track"]["extra"]["identifier"], &params["track"]["extra"]["mp3"])? }),
        "download" => json!({ "file_path": download(params)?.to_string_lossy() }),
        other => bail!("this extension doesn't do \"{other}\""),
    })
}

fn providers(enabled: bool) -> Value {
    json!([{
        "id": PROVIDER,
        "name": "Internet Archive",
        "display_name": "Internet Archive",
        "version": env!("CARGO_PKG_VERSION"),
        "description": "Free music shared on archive.org",
        "enabled": enabled,
        "has_search": true,
        "has_download": true,
        "has_stream": true,
        "has_lyrics": false,
        "quality_options": [
            { "id": "lossless", "label": "Original", "description": "The uploader's own file: FLAC or WAV when they shared one, otherwise MP3", "kind": "lossless" },
            { "id": "mp3", "label": "MP3", "description": "The Archive's MP3 copy: smaller", "kind": "lossy" },
        ],
    }])
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(10))
        .timeout_read(std::time::Duration::from_secs(30))
        .user_agent(concat!("Anora-InternetArchive/", env!("CARGO_PKG_VERSION")))
        .build()
}

fn get_json(url: &str) -> Result<Value> {
    Ok(agent().get(url).call().with_context(|| format!("archive.org: {url}"))?.into_json()?)
}

// ---- search ----------------------------------------------------------------------------

fn search(query: &str, limit: usize) -> Result<Vec<Value>> {
    if query.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut url = url::Url::parse("https://archive.org/advancedsearch.php")?;
    url.query_pairs_mut()
        .append_pair("q", &format!("({query}) AND mediatype:(audio)"))
        .append_pair("fl[]", "identifier")
        .append_pair("rows", &ITEMS_PER_SEARCH.to_string())
        .append_pair("output", "json");
    let found = get_json(url.as_str())?;
    let ids: Vec<&str> = found["response"]["docs"].as_array().into_iter().flatten().filter_map(|d| d["identifier"].as_str()).collect();
    // The items are read at once, then kept in the search's order; one
    // unreadable item costs that item, not the search.
    let per_item: Vec<Vec<Value>> = std::thread::scope(|s| {
        let jobs: Vec<_> = ids.iter().map(|id| s.spawn(move || get_json(&format!("https://archive.org/metadata/{id}")).map(|m| tracks_of(id, &m)).unwrap_or_default())).collect();
        jobs.into_iter().map(|j| j.join().unwrap_or_default()).collect()
    });
    let mut tracks: Vec<Value> = per_item.into_iter().flatten().collect();
    tracks.truncate(limit);
    Ok(tracks)
}

/// The playable songs of one Archive item, in track order: one per MP3 copy,
/// with the original upload it was made from.
fn tracks_of(id: &str, meta: &Value) -> Vec<Value> {
    let m = &meta["metadata"];
    let text = |v: &Value| match v {
        Value::String(s) => s.trim().to_string(),
        Value::Array(a) => a.first().and_then(|s| s.as_str()).unwrap_or_default().trim().to_string(),
        _ => String::new(),
    };
    let files = meta["files"].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut mp3s: Vec<&Value> = files.iter().filter(|f| f["format"].as_str().is_some_and(|fmt| fmt.contains("MP3"))).collect();
    // A file has several MP3 copies at times (64 kbps and VBR): keep the VBR one.
    mp3s.sort_by_key(|f| f["format"].as_str() != Some("VBR MP3"));
    let mut seen = std::collections::HashSet::new();
    mp3s.retain(|f| seen.insert(source_of(f)));
    let mut tracks: Vec<(u32, Value)> = mp3s
        .into_iter()
        .map(|f| {
            let name = f["name"].as_str().unwrap_or_default();
            let title = Some(text(&f["title"])).filter(|t| !t.is_empty()).unwrap_or_else(|| stem(name));
            let artist = [&f["artist"], &f["creator"], &m["creator"]].into_iter().map(text).find(|s| !s.is_empty()).unwrap_or_default();
            let album = Some(text(&f["album"])).filter(|a| !a.is_empty()).unwrap_or_else(|| text(&m["title"]));
            let number = track_number(&text(&f["track"]));
            let track = json!({
                "id": format!("{id}/{name}"),
                "name": title,
                "artists": artist,
                "album_name": album,
                "album_artist": text(&m["creator"]),
                "duration_ms": seconds(&text(&f["length"])).map(|s| (s * 1000.0) as i64).unwrap_or(0),
                "cover_url": format!("https://archive.org/services/img/{id}"),
                "release_date": text(&m["date"]),
                "track_number": number.unwrap_or(0),
                "provider_id": PROVIDER,
                "extra": { "identifier": id, "mp3": name, "original": source_of(f) },
            });
            (number.unwrap_or(u32::MAX), track)
        })
        .collect();
    tracks.sort_by_key(|(n, _)| *n);
    tracks.into_iter().map(|(_, t)| t).collect()
}

/// The upload an MP3 copy was made from (itself, when the MP3 is the upload).
fn source_of(f: &Value) -> String {
    f["original"].as_str().or(f["name"].as_str()).unwrap_or_default().to_string()
}

fn stem(name: &str) -> String {
    Path::new(name).file_stem().map(|s| s.to_string_lossy().replace('_', " ")).unwrap_or_default()
}

/// "3", "03" or "3/12" → 3.
fn track_number(s: &str) -> Option<u32> {
    s.split('/').next()?.trim().parse().ok()
}

/// "215.43" or "3:35" (or "1:02:03") → seconds.
fn seconds(s: &str) -> Option<f64> {
    if s.contains(':') {
        s.split(':').try_fold(0.0, |acc, part| part.trim().parse::<f64>().ok().map(|v| acc * 60.0 + v))
    } else {
        s.trim().parse().ok()
    }
}

/// A file's download link, each part of its name escaped.
fn file_url(identifier: &Value, name: &Value) -> Result<String> {
    let (Some(id), Some(name)) = (identifier.as_str(), name.as_str()) else { bail!("this song is missing its archive.org file") };
    let mut url = url::Url::parse("https://archive.org/download/")?;
    url.path_segments_mut().map_err(|_| anyhow::anyhow!("bad url"))?.pop_if_empty().push(id).extend(name.split('/'));
    Ok(url.into())
}

// ---- download --------------------------------------------------------------------------

fn download(params: &Value) -> Result<PathBuf> {
    let t = &params["track"];
    let extra = &t["extra"];
    let original = extra["original"].as_str().unwrap_or_default();
    let lossless_original = ["flac", "wav", "aif", "aiff"].iter().any(|e| original.to_lowercase().ends_with(&format!(".{e}")));
    let file = if params["quality"].as_str() == Some("lossless") && lossless_original { &extra["original"] } else { &extra["mp3"] };
    let url = file_url(&extra["identifier"], file)?;
    let ext = Path::new(file.as_str().unwrap_or_default()).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_else(|| "mp3".into());
    let artist = t["artist"].as_str().unwrap_or_default();
    let title = t["title"].as_str().unwrap_or("Untitled");
    let dir = PathBuf::from(params["output_dir"].as_str().context("no download folder")?);
    std::fs::create_dir_all(&dir)?;
    let name = if artist.is_empty() { title.to_string() } else { format!("{artist} - {title}") };
    let path = dir.join(format!("{}.{ext}", providers::download::safe_name(&name)));
    // Written aside and renamed, so a cut-off download never looks finished.
    let part = path.with_extension(format!("{ext}.part"));
    let mut reader = agent().get(&url).call().with_context(|| format!("downloading {url}"))?.into_reader();
    std::io::copy(&mut reader, &mut std::fs::File::create(&part)?)?;
    std::fs::rename(&part, &path)?;
    if params["embed_metadata"].as_bool().unwrap_or(true) {
        let year = t["release_date"].as_str().and_then(|d| d.get(..4)).and_then(|y| y.parse().ok());
        let meta = providers::download::DownloadMeta {
            video_id: String::new(),
            title: title.to_string(),
            artist: artist.to_string(),
            album: t["album"].as_str().filter(|s| !s.is_empty()).map(String::from),
            album_artist: t["album_artist"].as_str().filter(|s| !s.is_empty()).map(String::from),
            track_no: t["track_number"].as_u64().filter(|n| *n > 0).map(|n| n as u32),
            year,
            artwork_url: t["cover_url"].as_str().filter(|s| !s.is_empty()).map(String::from),
            lyrics: None,
        };
        // A file that won't take tags still plays: keep it.
        let _ = providers::download::tag_file(&path, &meta);
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_and_numbers() {
        assert_eq!(seconds("215.5"), Some(215.5));
        assert_eq!(seconds("3:35"), Some(215.0));
        assert_eq!(seconds("1:02:03"), Some(3723.0));
        assert_eq!(seconds(""), None);
        assert_eq!(track_number("03/12"), Some(3));
        assert_eq!(track_number("x"), None);
    }

    #[test]
    fn songs_come_from_mp3_copies_in_track_order() {
        let meta = json!({
            "metadata": { "title": "Live at the Fillmore", "creator": "Some Band", "date": "1971-03-12" },
            "files": [
                { "name": "d1t02.flac", "source": "original", "format": "Flac", "title": "Second", "track": "2" },
                { "name": "d1t02.mp3", "source": "derivative", "format": "VBR MP3", "original": "d1t02.flac", "title": "Second", "track": "2", "length": "4:10" },
                { "name": "d1t02_64kb.mp3", "source": "derivative", "format": "64Kbps MP3", "original": "d1t02.flac" },
                { "name": "d1t01.flac", "source": "original", "format": "Flac" },
                { "name": "d1t01.mp3", "source": "derivative", "format": "VBR MP3", "original": "d1t01.flac", "track": "1", "length": "61.5" },
                { "name": "cover.jpg", "source": "original", "format": "JPEG" },
            ]
        });
        let tracks = tracks_of("gd71", &meta);
        assert_eq!(tracks.len(), 2, "one song per original, the 64 kbps copy dropped");
        assert_eq!(tracks[0]["name"], "d1t01", "no title: the file name");
        assert_eq!(tracks[0]["duration_ms"], 61500);
        assert_eq!(tracks[1]["name"], "Second");
        assert_eq!(tracks[1]["artists"], "Some Band");
        assert_eq!(tracks[1]["album_name"], "Live at the Fillmore");
        assert_eq!(tracks[1]["extra"]["original"], "d1t02.flac");
        assert_eq!(tracks[1]["extra"]["mp3"], "d1t02.mp3");
    }

    #[test]
    fn links_escape_file_names() {
        let url = file_url(&json!("gd71"), &json!("disc 1/01 Song #1.mp3")).unwrap();
        assert_eq!(url, "https://archive.org/download/gd71/disc%201/01%20Song%20%231.mp3");
    }

    #[test]
    fn answers_the_protocol() {
        let mut enabled = true;
        let manifest = handle("manifest", &json!({}), &mut enabled).unwrap();
        assert_eq!(manifest["id"], "internet-archive");
        let off = handle("set_provider_enabled", &json!({ "provider_id": PROVIDER, "enabled": false }), &mut enabled).unwrap();
        assert_eq!(off[0]["enabled"], false);
        assert!(handle("nonsense", &json!({}), &mut enabled).is_err());
    }

    #[test]
    #[ignore = "live: searches archive.org"]
    fn finds_songs_live() {
        let found = search("grateful dead 1977", 10).unwrap();
        assert!(!found.is_empty());
        let url = file_url(&found[0]["extra"]["identifier"], &found[0]["extra"]["mp3"]).unwrap();
        assert_eq!(agent().head(&url).call().map(|r| r.status()).unwrap_or(0), 200, "{url}");
    }
}
