//! Local music: walking the library folders and reading each file's tags and
//! audio properties with `lofty`. Unchanged files (same mtime) are skipped,
//! so a rescan of a big library is quick. Embedded covers go to the artwork
//! cache as one small JPEG per album, so the UI can show them like any other image.

use std::path::{Path, PathBuf};

use anyhow::Result;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::tag::{Accessor, ItemKey};

pub const AUDIO_EXTENSIONS: [&str; 12] = ["mp3", "flac", "m4a", "mp4", "aac", "ogg", "oga", "opus", "wav", "aiff", "aif", "alac"];

/// What the scanner found in one file; `storage::LocalTrack` mirrors it.
#[derive(Clone, Debug, PartialEq)]
pub struct ScannedFile {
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
    pub artwork: Option<String>,
    pub modified: i64,
    /// The `ANORA_SOURCE` comment our own downloads carry (`BITCHORD_SOURCE`
    /// before the rename): the videoId.
    pub source_id: Option<String>,
}

pub fn is_audio(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).map(|e| AUDIO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str())).unwrap_or(false)
}

fn modified(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn codec_name(path: &Path, file_type: lofty::file::FileType) -> String {
    use lofty::file::FileType;
    match file_type {
        FileType::Flac => "flac".into(),
        FileType::Mpeg => "mp3".into(),
        FileType::Opus => "opus".into(),
        FileType::Vorbis => "vorbis".into(),
        FileType::Wav => "wav".into(),
        FileType::Aiff => "aiff".into(),
        FileType::Mp4 => {
            if path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("alac")) { "alac".into() } else { "aac".into() }
        }
        other => format!("{other:?}").to_lowercase(),
    }
}

/// Reads one file. A file lofty can't read is skipped, not an error for the scan.
pub fn read_file(path: &Path, artwork_dir: &Path) -> Option<ScannedFile> {
    let tagged = lofty::read_from_path(path).ok()?;
    let props = tagged.properties();
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag());
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Unknown").to_string();
    let get = |f: &dyn Fn(&lofty::tag::Tag) -> Option<String>| tag.and_then(f).filter(|s| !s.trim().is_empty());
    let title = get(&|t| t.title().map(|s| s.to_string())).unwrap_or(stem);
    let artist = get(&|t| t.artist().map(|s| s.to_string())).unwrap_or_else(|| "Unknown Artist".into());
    let album = get(&|t| t.album().map(|s| s.to_string()));
    let album_artist = get(&|t| t.get_string(ItemKey::AlbumArtist).map(String::from));
    let genre = get(&|t| t.genre().map(|s| s.to_string()));
    let source_id = get(&|t| t.comment().map(|s| s.to_string())).and_then(|c| c.strip_prefix("ANORA_SOURCE=").or_else(|| c.strip_prefix("SONORA_SOURCE=")).or_else(|| c.strip_prefix("BITCHORD_SOURCE=")).map(String::from));

    let album_key = album.as_deref().map(|a| (album_artist.as_deref().unwrap_or(&artist), a));
    let artwork = tag.and_then(|t| t.pictures().first()).and_then(|pic| cover_file(pic.data(), album_key, artwork_dir));

    Some(ScannedFile {
        path: path.to_string_lossy().into_owned(),
        title,
        artist,
        album,
        album_artist,
        track_no: tag.and_then(|t| t.track()),
        disc_no: tag.and_then(|t| t.disk()),
        year: tag.and_then(|t| t.get_string(ItemKey::Year).or(t.get_string(ItemKey::RecordingDate))).and_then(|y| y.get(..4)?.parse().ok()),
        genre,
        duration_sec: props.duration().as_secs() as u32,
        codec: Some(codec_name(path, tagged.file_type())),
        sample_rate_hz: props.sample_rate(),
        bit_depth: props.bit_depth().map(u32::from),
        bitrate_kbps: props.audio_bitrate(),
        channels: props.channels().map(u32::from),
        artwork,
        modified: modified(path),
        source_id,
    })
}

/// Largest side of a cached cover, in pixels: enough for the full-screen player.
const COVER_SIZE: u32 = 600;

/// The cover as a small JPEG in `dir`, one per album (by album artist and
/// title), else one per picture. Embedded art is often several megabytes and
/// differs byte for byte between an album's files, so keeping it as it came
/// grew the cache to gigabytes.
fn cover_file(data: &[u8], album: Option<(&str, &str)>, dir: &Path) -> Option<String> {
    let key = match album {
        Some((artist, album)) => md5::compute(format!("{}\0{}", artist.to_lowercase(), album.to_lowercase())),
        None => md5::compute(data),
    };
    let out = dir.join(format!("{key:x}.jpg"));
    if !out.exists() {
        let img = image::load_from_memory(data).ok()?;
        let img = if img.width() > COVER_SIZE || img.height() > COVER_SIZE { img.thumbnail(COVER_SIZE, COVER_SIZE) } else { img };
        std::fs::create_dir_all(dir).ok()?;
        // Written aside and renamed, so a cover cut short isn't kept.
        let tmp = out.with_extension("part");
        let mut file = std::io::BufWriter::new(std::fs::File::create(&tmp).ok()?);
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 85).encode_image(&img.to_rgb8()).ok()?;
        drop(file);
        std::fs::rename(&tmp, &out).ok()?;
    }
    Some(out.to_string_lossy().into_owned())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanReport {
    pub seen: usize,
    pub updated: usize,
    pub skipped: usize,
}

/// Walks `folders`. `known` gives the mtime last stored for a path (None = new);
/// `found` receives each new or changed file. Returns every audio path seen,
/// so the caller can prune rows whose files are gone.
pub fn scan(
    folders: &[PathBuf],
    artwork_dir: &Path,
    known: impl Fn(&str) -> Option<i64>,
    mut found: impl FnMut(ScannedFile),
    cancelled: impl Fn() -> bool,
) -> Result<(ScanReport, Vec<String>)> {
    let mut report = ScanReport::default();
    let mut seen = Vec::new();
    for folder in folders {
        for entry in walkdir::WalkDir::new(folder).follow_links(true).into_iter().filter_map(|e| e.ok()) {
            if cancelled() {
                return Ok((report, seen));
            }
            let path = entry.path();
            if !entry.file_type().is_file() || !is_audio(path) {
                continue;
            }
            report.seen += 1;
            let key = path.to_string_lossy().into_owned();
            seen.push(key.clone());
            if known(&key) == Some(modified(path)) {
                continue;
            }
            match read_file(path, artwork_dir) {
                Some(file) => {
                    report.updated += 1;
                    found(file);
                }
                None => report.skipped += 1,
            }
        }
    }
    Ok((report, seen))
}
