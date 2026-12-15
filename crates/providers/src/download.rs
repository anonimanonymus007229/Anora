//! Offline downloads (web: `playback/download.ts`, desktop `downloads.ts`):
//! the stream is saved as a file in the download folder and tagged with the
//! title, artist, album, track number, cover art and lyrics, plus a
//! `ANORA_SOURCE=<videoId>` comment so the library knows where it came from.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use lofty::config::WriteOptions;
use lofty::file::TaggedFileExt;
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::tag::{Accessor, ItemKey, Tag, TagExt};

use crate::http;

#[derive(Clone, Debug, PartialEq)]
pub struct DownloadMeta {
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub track_no: Option<u32>,
    pub year: Option<u32>,
    pub artwork_url: Option<String>,
    pub lyrics: Option<String>,
}

/// A name every filesystem accepts.
pub fn safe_name(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() { '_' } else { c }).collect();
    let trimmed = cleaned.trim().trim_end_matches('.').trim();
    let short: String = trimmed.chars().take(120).collect();
    if short.is_empty() { "Untitled".into() } else { short }
}

/// `<folder>/<Artist>/<Album>/<NN Title>.<ext>`.
pub fn target_path(folder: &Path, meta: &DownloadMeta, ext: &str) -> PathBuf {
    let mut dir = folder.join(safe_name(&meta.artist));
    if let Some(album) = &meta.album {
        dir = dir.join(safe_name(album));
    }
    let file = match meta.track_no {
        Some(n) => format!("{n:02} {}.{ext}", safe_name(&meta.title)),
        None => format!("{}.{ext}", safe_name(&meta.title)),
    };
    dir.join(file)
}

/// Copies `reader` to `path` through a `.part` file, reporting progress (bytes, total).
pub fn save_stream(mut reader: impl Read, total: Option<u64>, path: &Path, mut progress: impl FnMut(u64, Option<u64>), cancelled: impl Fn() -> bool) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let part = path.with_extension("part");
    let mut out = std::fs::File::create(&part).with_context(|| part.display().to_string())?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    loop {
        if cancelled() {
            drop(out);
            let _ = std::fs::remove_file(&part);
            bail!("cancelled");
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        done += n as u64;
        progress(done, total);
    }
    out.flush()?;
    drop(out);
    if let Some(t) = total {
        if done < t {
            let _ = std::fs::remove_file(&part);
            bail!("the download stopped at {done} of {t} bytes");
        }
    }
    std::fs::rename(&part, path)?;
    Ok(())
}

/// Writes the tags; a failure here leaves a playable, untagged file.
pub fn tag_file(path: &Path, meta: &DownloadMeta) -> Result<()> {
    let mut tagged = lofty::read_from_path(path).context("reading the downloaded file")?;
    let tag_type = tagged.primary_tag_type();
    if tagged.primary_tag().is_none() {
        tagged.insert_tag(Tag::new(tag_type));
    }
    let tag = tagged.primary_tag_mut().context("no tag")?;
    tag.set_title(meta.title.clone());
    tag.set_artist(meta.artist.clone());
    if let Some(album) = &meta.album {
        tag.set_album(album.clone());
    }
    if let Some(a) = &meta.album_artist {
        tag.insert_text(ItemKey::AlbumArtist, a.clone());
    }
    if let Some(n) = meta.track_no {
        tag.set_track(n);
    }
    if let Some(y) = meta.year {
        tag.insert_text(ItemKey::Year, y.to_string());
    }
    tag.set_comment(format!("ANORA_SOURCE={}", meta.video_id));
    if let Some(lyrics) = &meta.lyrics {
        tag.insert_text(ItemKey::Lyrics, lyrics.clone());
    }
    if let Some(url) = &meta.artwork_url {
        if let Ok(bytes) = http::get_bytes(url, 8 * 1024 * 1024) {
            let mime = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) { MimeType::Png } else { MimeType::Jpeg };
            let picture = Picture::unchecked(bytes).pic_type(PictureType::CoverFront).mime_type(mime).build();
            tag.push_picture(picture);
        }
    }
    tag.save_to_path(path, WriteOptions::default()).context("writing tags")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe() {
        assert_eq!(safe_name("AC/DC: Live?"), "AC_DC_ Live_");
        assert_eq!(safe_name("..."), "Untitled");
        let meta = DownloadMeta {
            video_id: "x".into(),
            title: "Let Down".into(),
            artist: "Radiohead".into(),
            album: Some("OK Computer".into()),
            album_artist: None,
            track_no: Some(5),
            year: None,
            artwork_url: None,
            lyrics: None,
        };
        let p = target_path(Path::new("/m"), &meta, "m4a");
        assert!(p.ends_with("Radiohead/OK Computer/05 Let Down.m4a"));
    }

    #[test]
    fn save_stream_checks_length() {
        let dir = std::env::temp_dir().join(format!("bc-dl-{}", std::process::id()));
        let path = dir.join("a.bin");
        save_stream(&b"hello"[..], Some(5), &path, |_, _| {}, || false).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"hello");
        assert!(save_stream(&b"hi"[..], Some(5), &dir.join("b.bin"), |_, _| {}, || false).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
