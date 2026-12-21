//! What every layer shares: the browse model the pages render, independent of
//! any provider's wire format. A port of `web/app/src/data/music/types.ts`.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ItemKind {
    Song,
    Video,
    Album,
    Playlist,
    SpotifyPlaylist,
    Artist,
    Episode,
    Podcast,
    Local,
    #[default]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ArtistRef {
    pub name: String,
    /// Channel id (UC…), when YouTube links the name.
    pub id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AlbumRef {
    pub name: String,
    /// Album browse id (MPREb_…).
    pub id: Option<String>,
}

/// Anything a shelf, grid or search result can hold.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MusicItem {
    pub kind: ItemKind,
    /// videoId for songs and videos; browse id for albums, playlists and artists.
    pub id: String,
    pub title: String,
    /// The second line exactly as YouTube words it ("Album • Radiohead").
    pub subtitle: String,
    pub artists: Vec<ArtistRef>,
    pub album: Option<AlbumRef>,
    pub thumbnail: Option<String>,
    /// 16:9 artwork (videos), as opposed to square.
    pub wide: bool,
    pub duration_sec: Option<u32>,
    pub explicit: bool,
}

impl MusicItem {
    /// A playable song or video as a track row.
    pub fn as_track(&self) -> Option<Track> {
        matches!(self.kind, ItemKind::Song | ItemKind::Video | ItemKind::Local).then(|| Track {
            video_id: self.id.clone(),
            title: self.title.clone(),
            artists: self.artists.clone(),
            album: self.album.clone(),
            duration_sec: self.duration_sec,
            explicit: self.explicit,
            thumbnail: self.thumbnail.clone(),
            index: None,
            plays: None,
            unavailable: None,
            local_path: None,
            video: matches!(self.kind, ItemKind::Song | ItemKind::Video).then_some(self.kind == ItemKind::Video),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShelfLayout {
    Tracks,
    Square,
    Video,
    Circle,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowseLink {
    pub browse_id: String,
    pub params: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shelf {
    pub title: String,
    pub strapline: Option<String>,
    pub layout: ShelfLayout,
    pub items: Vec<MusicItem>,
    pub see_all: Option<BrowseLink>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unavailable {
    /// Still being looked for on YouTube Music.
    Matching,
    /// Looked for and not found.
    Missing,
    /// YouTube Music greys it out for this account (often every song, for
    /// accounts where YouTube restricts the catalogue). It is still tried:
    /// Anora fetches streams apart from the account, and says so if it can't.
    Greyed,
}

/// A song in a track list (album, playlist, artist top songs, queue).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    /// videoId, or a `local:` / `module:` key for tracks from other sources.
    pub video_id: String,
    pub title: String,
    pub artists: Vec<ArtistRef>,
    pub album: Option<AlbumRef>,
    pub duration_sec: Option<u32>,
    pub explicit: bool,
    pub thumbnail: Option<String>,
    pub index: Option<u32>,
    pub plays: Option<String>,
    #[serde(default)]
    pub unavailable: Option<Unavailable>,
    /// Set for files from the local library and finished downloads.
    #[serde(default)]
    pub local_path: Option<String>,
    /// Whether YouTube Music labelled this entry as a music video (`Some(true)`)
    /// or a song (`Some(false)`); `None` when unknown (older caches, local files).
    #[serde(default)]
    pub video: Option<bool>,
}

impl Track {
    pub fn artist_line(&self) -> String {
        join_artists(&self.artists)
    }

    pub fn playable(&self) -> bool {
        matches!(self.unavailable, None | Some(Unavailable::Greyed))
    }
}

pub fn join_artists(artists: &[ArtistRef]) -> String {
    let names: Vec<&str> = artists.iter().map(|a| a.name.as_str()).collect();
    match names.len() {
        0 => String::new(),
        1 => names[0].to_string(),
        2 => format!("{} & {}", names[0], names[1]),
        n => format!("{} & {}", names[..n - 1].join(", "), names[n - 1]),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LibraryToggle {
    pub playlist_id: String,
    pub saved: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HeaderInfo {
    pub title: String,
    pub subtitle: String,
    pub meta: String,
    pub description: Option<String>,
    pub thumbnail: Option<String>,
    pub artists: Vec<ArtistRef>,
    pub explicit: bool,
    pub library: Option<LibraryToggle>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AlbumPage {
    pub id: String,
    pub header: HeaderInfo,
    pub tracks: Vec<Track>,
    pub playlist_id: Option<String>,
    pub more: Vec<Shelf>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlaylistPage {
    pub id: String,
    pub header: HeaderInfo,
    pub tracks: Vec<Track>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArtistPage {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub hero_image: Option<String>,
    pub audience: Option<String>,
    pub top_songs: Vec<Track>,
    pub top_songs_see_all: Option<BrowseLink>,
    pub shelves: Vec<Shelf>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HomePage {
    pub shelves: Vec<Shelf>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Category {
    pub title: String,
    /// 0xRRGGBB from YouTube's stripe colour.
    pub color: u32,
    pub link: BrowseLink,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CategoryGroup {
    pub title: String,
    pub categories: Vec<Category>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SearchResults {
    pub top: Vec<MusicItem>,
    pub songs: Vec<MusicItem>,
    pub artists: Vec<MusicItem>,
    pub albums: Vec<MusicItem>,
    pub playlists: Vec<MusicItem>,
    pub videos: Vec<MusicItem>,
}

impl SearchResults {
    pub fn is_empty(&self) -> bool {
        self.top.is_empty()
            && self.songs.is_empty()
            && self.artists.is_empty()
            && self.albums.is_empty()
            && self.playlists.is_empty()
            && self.videos.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuerySuggestion {
    pub text: String,
    pub typed: String,
    pub rest: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Suggestions {
    pub queries: Vec<QuerySuggestion>,
    pub items: Vec<MusicItem>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BrowsePage {
    pub title: String,
    pub shelves: Vec<Shelf>,
    pub grid: Vec<MusicItem>,
    pub tracks: Vec<Track>,
}

/// The audio stream field by field, for "Stats for nerds".
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StreamStats {
    pub codec: Option<String>,
    pub itag: Option<String>,
    pub bitrate_kbps: Option<u32>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u32>,
    pub channels: Option<u32>,
    /// "YouTube (VISIONOS)", "Local file", a module's name.
    pub source: String,
    pub loudness_db: Option<f32>,
}

impl StreamStats {
    /// "FLAC 24-bit / 96 kHz", "AAC 128 kbps / 44.1 kHz".
    pub fn summary(&self) -> String {
        let mut out = self.codec.clone().unwrap_or_else(|| "Unknown".into()).to_uppercase();
        if let Some(bits) = self.bit_depth {
            out.push_str(&format!(" {bits}-bit"));
        } else if let Some(kbps) = self.bitrate_kbps {
            out.push_str(&format!(" {kbps} kbps"));
        }
        if let Some(rate) = self.sample_rate_hz {
            let khz = rate as f32 / 1000.0;
            if khz.fract() == 0.0 {
                out.push_str(&format!(" / {} kHz", khz as u32));
            } else {
                out.push_str(&format!(" / {khz:.1} kHz"));
            }
        }
        out
    }

    /// Lossless and above CD quality, as the quality badge words it.
    pub fn is_hi_res(&self) -> bool {
        self.bit_depth.unwrap_or(16) > 16 || self.sample_rate_hz.unwrap_or(44_100) > 48_000
    }

    pub fn is_lossless(&self) -> bool {
        matches!(
            self.codec.as_deref().map(str::to_ascii_lowercase).as_deref(),
            Some("flac" | "alac" | "wav" | "pcm" | "aiff")
        )
    }
}

/// Formats seconds as the track lists do: 3:07, 1:02:09.
pub fn format_duration(seconds: u32) -> String {
    let (h, m, s) = (seconds / 3600, (seconds / 60) % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// Parses "3:07" or "1:02:09" back into seconds.
pub fn parse_duration(text: &str) -> Option<u32> {
    let mut total = 0u32;
    let parts: Vec<&str> = text.trim().split(':').collect();
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    for part in parts {
        total = total * 60 + part.trim().parse::<u32>().ok()?;
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_round_trip() {
        assert_eq!(format_duration(187), "3:07");
        assert_eq!(format_duration(3729), "1:02:09");
        assert_eq!(parse_duration("3:07"), Some(187));
        assert_eq!(parse_duration("1:02:09"), Some(3729));
        assert_eq!(parse_duration("x"), None);
    }

    #[test]
    fn artists_join_like_the_web() {
        let a = |n: &str| ArtistRef { name: n.into(), id: None };
        assert_eq!(join_artists(&[a("A")]), "A");
        assert_eq!(join_artists(&[a("A"), a("B")]), "A & B");
        assert_eq!(join_artists(&[a("A"), a("B"), a("C")]), "A, B & C");
    }

    #[test]
    fn stats_summary() {
        let s = StreamStats { codec: Some("flac".into()), bit_depth: Some(24), sample_rate_hz: Some(96_000), ..Default::default() };
        assert_eq!(s.summary(), "FLAC 24-bit / 96 kHz");
        assert!(s.is_hi_res() && s.is_lossless());
        let s = StreamStats { codec: Some("aac".into()), bitrate_kbps: Some(128), sample_rate_hz: Some(44_100), ..Default::default() };
        assert_eq!(s.summary(), "AAC 128 kbps / 44.1 kHz");
    }
}
