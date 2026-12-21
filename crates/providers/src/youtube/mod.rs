//! YouTube Music over InnerTube. Browsing uses WEB_REMIX (the client
//! music.youtube.com itself is); playback resolves direct stream URLs with
//! the clients that return them (see `player.rs`). The web app did all of this
//! through YouTube.js inside the page; natively there is no CORS, so requests
//! go straight to youtubei.
//!
//! Signed in, requests carry either an OAuth bearer token or the account's
//! cookies with a `SAPISIDHASH` signature, exactly as the extension signed
//! them (`extension/lib/ytAuth.ts`, `DesktopYouTubeAuth.kt`).

pub mod artwork;
pub mod parse;
pub mod player;

use std::collections::HashMap;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use model::*;
use parking_lot::RwLock;
use serde_json::{Value, json};
use sha1::{Digest, Sha1};

use crate::http;

pub const MUSIC_ORIGIN: &str = "https://music.youtube.com";
const WEB_REMIX_VERSION: &str = "1.20250219.01.00";

/// The `hl` values YouTube accepts; anything else gets every request refused
/// with HTTP 400 "Request contains an invalid argument". Probed 2026-12-20.
pub const LANGUAGES: &[&str] = &[
    "af", "am", "ar", "as", "az", "be", "bg", "bn", "bs", "ca", "cs", "da", "de", "el", "en", "en-GB",
    "en-IN", "en-US", "es", "es-419", "es-US", "et", "eu", "fa", "fi", "fil", "fr", "fr-CA", "gl", "gu",
    "he", "hi", "hr", "hu", "hy", "id", "in", "is", "it", "iw", "ja", "ka", "kk", "km", "kn", "ko", "ky",
    "lo", "lt", "lv", "mk", "ml", "mn", "mo", "mr", "ms", "my", "nb", "ne", "nl", "no", "or", "pa", "pl",
    "pt", "pt-BR", "pt-PT", "ro", "ru", "sh", "si", "sk", "sl", "sq", "sr", "sr-Latn", "sv", "sw", "ta",
    "te", "th", "tl", "tr", "uk", "ur", "uz", "vi", "zh", "zh-CN", "zh-HK", "zh-TW", "zu",
];

/// The `gl` values YouTube accepts (probed with the languages).
pub const REGIONS: &[&str] = &[
    "AE", "AM", "AR", "AT", "AU", "AZ", "BA", "BD", "BE", "BG", "BH", "BO", "BR", "BY", "CA", "CH", "CL",
    "CO", "CR", "CY", "CZ", "DE", "DK", "DO", "DZ", "EC", "EE", "EG", "ES", "FI", "FR", "GB", "GE", "GH",
    "GR", "GT", "HK", "HN", "HR", "HU", "ID", "IE", "IL", "IN", "IQ", "IS", "IT", "JM", "JO", "JP", "KE",
    "KH", "KR", "KW", "KZ", "LA", "LB", "LI", "LK", "LT", "LU", "LV", "LY", "MA", "MD", "ME", "MK", "MT",
    "MX", "MY", "NG", "NI", "NL", "NO", "NP", "NZ", "OM", "PA", "PE", "PG", "PH", "PK", "PL", "PR", "PT",
    "PY", "QA", "RO", "RS", "RU", "SA", "SE", "SG", "SI", "SK", "SN", "SV", "TH", "TN", "TR", "TW", "TZ",
    "UA", "UG", "US", "UY", "VE", "VN", "YE", "ZA", "ZW",
];

/// True for a YouTube video id (11 letters, digits, `-` or `_`), as opposed
/// to `local:…`, `spotify:…` and extension ids, which YouTube refuses.
pub fn is_video_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// `input` as YouTube spells it ("en-gb" → "en-GB"), if it's a language it accepts.
pub fn language_code(input: &str) -> Option<&'static str> {
    LANGUAGES.iter().copied().find(|l| l.eq_ignore_ascii_case(input.trim()))
}

/// `input` as YouTube spells it ("us" → "US"), if it's a region it accepts.
pub fn region_code(input: &str) -> Option<&'static str> {
    REGIONS.iter().copied().find(|r| r.eq_ignore_ascii_case(input.trim()))
}

/// The account a signed-in request speaks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Credentials {
    /// Google OAuth access token (device sign-in).
    Bearer(String),
    /// The browser session's cookies, for SAPISIDHASH signing.
    Cookies { cookie: String, auth_user: u32, page_id: Option<String> },
}

impl Credentials {
    fn sapisid(cookie: &str) -> Option<&str> {
        cookie.split(';').map(str::trim).find_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            matches!(k, "SAPISID" | "__Secure-3PAPISID").then_some(v)
        })
    }

    /// `SAPISIDHASH <ts>_<sha1(ts SAPISID origin)>`.
    pub fn sapisid_hash(sapisid: &str, origin: &str, ts: u64) -> String {
        let digest = Sha1::digest(format!("{ts} {sapisid} {origin}").as_bytes());
        format!("SAPISIDHASH {ts}_{}", hex::encode(digest))
    }

    fn headers(&self) -> Vec<(String, String)> {
        match self {
            Credentials::Bearer(token) => vec![("Authorization".into(), format!("Bearer {token}"))],
            Credentials::Cookies { cookie, auth_user, page_id } => {
                let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                let mut out = vec![("Cookie".into(), cookie.clone()), ("X-Goog-AuthUser".into(), auth_user.to_string())];
                if let Some(sapisid) = Self::sapisid(cookie) {
                    out.push(("Authorization".into(), Self::sapisid_hash(sapisid, MUSIC_ORIGIN, ts)));
                }
                if let Some(page) = page_id {
                    out.push(("X-Goog-PageId".into(), page.clone()));
                }
                out
            }
        }
    }
}

/// The signed-in account, as the sidebar shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub name: String,
    pub handle: Option<String>,
    pub photo: Option<String>,
}

pub struct YouTube {
    hl: RwLock<String>,
    gl: RwLock<String>,
    visitor_data: RwLock<Option<String>>,
    /// The anonymous visitor id stream requests use. Kept apart from
    /// `visitor_data`, which a signed-in session takes from the account:
    /// pairing that with anonymous stream requests can get every stream of
    /// the session refused (403) until Anora restarts.
    pub(crate) player_visitor: RwLock<Option<String>>,
    /// Short-lived cache of resolved stream URLs so replaying or jumping back
    /// skips the `player` round-trip. Evicted immediately on 401/403.
    pub(crate) stream_cache: RwLock<HashMap<String, (Instant, player::ResolvedStream)>>,
    credentials: RwLock<Option<Credentials>>,
}

impl Default for YouTube {
    fn default() -> Self {
        Self::new("en", "US")
    }
}

impl YouTube {
    pub fn new(hl: &str, gl: &str) -> Self {
        let yt = Self {
            hl: RwLock::new(String::new()),
            gl: RwLock::new(String::new()),
            visitor_data: RwLock::new(None),
            player_visitor: RwLock::new(None),
            stream_cache: RwLock::new(HashMap::new()),
            credentials: RwLock::new(None),
        };
        yt.set_locale(hl, gl);
        yt
    }

    /// A language or region YouTube doesn't know (a typo in settings) falls
    /// back to English / US rather than failing every request.
    pub fn set_locale(&self, hl: &str, gl: &str) {
        *self.hl.write() = language_code(hl).unwrap_or("en").into();
        *self.gl.write() = region_code(gl).unwrap_or("US").into();
    }

    pub fn set_credentials(&self, credentials: Option<Credentials>) {
        *self.credentials.write() = credentials;
    }

    pub fn signed_in(&self) -> bool {
        self.credentials.read().is_some()
    }

    pub fn visitor_data(&self) -> Option<String> {
        self.visitor_data.read().clone()
    }

    fn context(&self) -> Value {
        let mut client = json!({
            "clientName": "WEB_REMIX",
            "clientVersion": WEB_REMIX_VERSION,
            "hl": *self.hl.read(),
            "gl": *self.gl.read(),
        });
        if let Some(v) = self.visitor_data.read().as_ref() {
            client["visitorData"] = json!(v);
        }
        json!({ "client": client, "user": { "lockedSafetyMode": false } })
    }

    /// POSTs to `youtubei/v1/<endpoint>` as WEB_REMIX.
    pub fn call(&self, endpoint: &str, body: Value) -> Result<Value> {
        self.call_as(endpoint, body, true)
    }

    /// As [`Self::call`], but never as the signed-in account (no cookies, no
    /// visitor id tied to it). Searches go this way: signed in, YouTube
    /// Music leaves songs out of the results for some accounts (SZA's
    /// "Snooze", "Starboy"…) that it lists to everyone else.
    pub fn call_anonymous(&self, endpoint: &str, body: Value) -> Result<Value> {
        self.call_as(endpoint, body, false)
    }

    fn call_as(&self, endpoint: &str, mut body: Value, signed_in: bool) -> Result<Value> {
        let signed_in = signed_in && self.credentials.read().is_some();
        let anonymous = !signed_in && self.credentials.read().is_some();
        body["context"] = self.context();
        if anonymous {
            if let Some(c) = body["context"]["client"].as_object_mut() {
                c.remove("visitorData");
            }
        }
        let url = format!("{MUSIC_ORIGIN}/youtubei/v1/{endpoint}?prettyPrint=false");
        let mut headers: Vec<(String, String)> = vec![
            ("Origin".into(), MUSIC_ORIGIN.into()),
            ("Referer".into(), format!("{MUSIC_ORIGIN}/")),
            ("X-YouTube-Client-Name".into(), "67".into()),
            ("X-YouTube-Client-Version".into(), WEB_REMIX_VERSION.into()),
        ];
        if !anonymous {
            if let Some(v) = self.visitor_data.read().as_ref() {
                headers.push(("X-Goog-Visitor-Id".into(), v.clone()));
            }
        }
        if signed_in {
            if let Some(c) = self.credentials.read().as_ref() {
                headers.extend(c.headers());
            }
        }
        let refs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let resp = http::post_json(&url, &refs, &body).with_context(|| format!("youtubei {endpoint}"))?;
        if let Some(v) = parse::at(&resp, "/responseContext/visitorData").as_str().filter(|_| !anonymous) {
            let mut slot = self.visitor_data.write();
            if slot.is_none() {
                *slot = Some(v.to_string());
            }
        }
        if let Some(err) = resp.get("error") {
            bail!("YouTube: {}", err["message"].as_str().unwrap_or("request refused"));
        }
        Ok(resp)
    }

    /// Browses as the Android Music app: YouTube serves its timed lyrics only
    /// to the phone (web `browseAsAndroidMusic`).
    pub fn browse_as_android_music(&self, browse_id: &str) -> Result<Value> {
        const VERSION: &str = "7.21.50";
        let mut client = json!({
            "clientName": "ANDROID_MUSIC",
            "clientVersion": VERSION,
            "clientFormFactor": "SMALL_FORM_FACTOR",
            "androidSdkVersion": 33,
            "osName": "Android",
            "osVersion": "13",
            "platform": "MOBILE",
            "userAgent": format!("com.google.android.apps.youtube.music/{VERSION} (Linux; U; Android 13) gzip"),
            "hl": *self.hl.read(),
            "gl": *self.gl.read(),
        });
        if let Some(v) = self.visitor_data.read().as_ref() {
            client["visitorData"] = json!(v);
        }
        let body = json!({ "context": { "client": client }, "browseId": browse_id });
        let url = format!("{MUSIC_ORIGIN}/youtubei/v1/browse?alt=json&prettyPrint=false");
        let ua = format!("com.google.android.apps.youtube.music/{VERSION} (Linux; U; Android 13) gzip");
        let resp = http::post_json(&url, &[("User-Agent", ua.as_str()), ("X-YouTube-Client-Name", "21"), ("X-YouTube-Client-Version", VERSION)], &body)
            .context("youtubei browse (Android Music)")?;
        if let Some(err) = resp.get("error") {
            bail!("YouTube: {}", err["message"].as_str().unwrap_or("request refused"));
        }
        Ok(resp)
    }

    /// Makes sure there's a visitor id, which the player clients need.
    pub fn ensure_visitor(&self) -> Result<String> {
        if let Some(v) = self.visitor_data() {
            return Ok(v);
        }
        self.call("browse", json!({ "browseId": "FEmusic_home" }))?;
        self.visitor_data().context("YouTube gave no visitor id")
    }

    pub fn browse(&self, browse_id: &str, params: Option<&str>) -> Result<Value> {
        let mut body = json!({ "browseId": browse_id });
        if let Some(p) = params {
            body["params"] = json!(p);
        }
        self.call("browse", body)
    }

    pub fn home(&self) -> Result<HomePage> {
        let first = self.browse("FEmusic_home", None)?;
        let mut page = parse::home(&first);
        // Two more pages of shelves, as the web home loads on scroll.
        let mut token = parse::home_continuation(&first);
        for _ in 0..2 {
            let Some(t) = token.take() else { break };
            // The extra shelves are a bonus: a refused page keeps what is loaded.
            let Ok(more) = self.call("browse", json!({ "continuation": t })) else { break };
            page.shelves.extend(parse::home(&more).shelves);
            token = parse::home_continuation(&more);
        }
        self.songs_for_videos(&mut page);
        Ok(page)
    }

    /// Home lists some songs by their music video (a wide still, "463K
    /// views"). Each such video is swapped for the song itself, with its album
    /// cover, when YouTube Music has a song of the same title by the same
    /// artist; a video with no such song stays a video. The lookups run at once.
    fn songs_for_videos(&self, page: &mut HomePage) {
        let videos: Vec<(usize, usize, MusicItem)> = page
            .shelves
            .iter()
            .enumerate()
            // A shelf of music videos stays one; a video among songs is swapped.
            .filter(|(_, shelf)| shelf.items.iter().filter(|i| i.kind == ItemKind::Video).count() * 2 <= shelf.items.len())
            .flat_map(|(s, shelf)| shelf.items.iter().enumerate().filter(|(_, i)| i.kind == ItemKind::Video).map(move |(i, item)| (s, i, item.clone())))
            .take(24)
            .collect();
        let found: Vec<Option<MusicItem>> = std::thread::scope(|scope| {
            let running: Vec<_> = videos.iter().map(|(_, _, v)| scope.spawn(move || self.song_version(v))).collect();
            running.into_iter().map(|h| h.join().ok().flatten()).collect()
        });
        for ((s, i, _), song) in videos.into_iter().zip(found) {
            if let Some(song) = song {
                page.shelves[s].items[i] = song;
            }
        }
    }

    /// The catalogue song a music video is a cut of, if YouTube Music has one.
    /// Titles are compared with look-alike Cyrillic letters read as Latin:
    /// a video may be "XTT" and its song "ХТТ".
    fn song_version(&self, video: &MusicItem) -> Option<MusicItem> {
        let artist = video.artists.first()?.name.clone();
        let results = self.search(&format!("{} {}", video.title, artist), Some(SearchFilter::Songs)).ok()?;
        let same_artist = |song: &MusicItem| song.artists.iter().any(|a| fold_title(&a.name) == fold_title(&artist));
        // Only the same title by the same artist: a near miss stays a video.
        let mut song = results.songs.iter().find(|s| s.kind == ItemKind::Song && same_artist(s) && fold_title(&s.title) == fold_title(&video.title))?.clone();
        song.wide = false;
        // Worded like home's own song cards.
        song.subtitle = format!("Song • {}", model::join_artists(&song.artists));
        Some(song)
    }

    pub fn new_releases(&self) -> Result<BrowsePage> {
        Ok(parse::browse_page(&self.browse("FEmusic_new_releases", None)?))
    }

    pub fn explore(&self) -> Result<BrowsePage> {
        Ok(parse::browse_page(&self.browse("FEmusic_explore", None)?))
    }

    pub fn moods_and_genres(&self) -> Result<Vec<CategoryGroup>> {
        Ok(parse::categories(&self.browse("FEmusic_moods_and_genres", None)?))
    }

    pub fn browse_page(&self, id: &str, params: Option<&str>) -> Result<BrowsePage> {
        Ok(parse::browse_page(&self.browse(id, params)?))
    }

    pub fn album(&self, id: &str) -> Result<AlbumPage> {
        Ok(parse::album(id, &self.browse(id, None)?))
    }

    /// The whole playlist, following continuations (capped at 5,000 rows).
    pub fn playlist(&self, id: &str) -> Result<PlaylistPage> {
        let id = if id.starts_with("VL") || id.starts_with("FE") { id.to_string() } else { format!("VL{id}") };
        let (mut page, mut token) = parse::playlist(&id, &self.browse(&id, None)?);
        while let Some(t) = token.take() {
            if page.tracks.len() >= 5000 {
                break;
            }
            let more = self.call("browse", json!({ "continuation": t }))?;
            let (rows, next) = parse::playlist_continuation(&more);
            if rows.is_empty() {
                break;
            }
            page.tracks.extend(rows);
            token = next;
        }
        Ok(page)
    }

    /// An artist. The landing page lists only five songs, so its linked "Top
    /// songs" playlist fills the list out to 20, as the web and phone do; if
    /// that fails, the five stand.
    pub fn artist(&self, id: &str) -> Result<ArtistPage> {
        const TOP_SONGS: usize = 20;
        let mut page = parse::artist(id, &self.browse(id, None)?);
        let list = page.top_songs_see_all.as_ref().map(|l| l.browse_id.clone()).filter(|b| b.starts_with("VL"));
        if let Some(list) = list.filter(|_| page.top_songs.len() < TOP_SONGS) {
            // The playlist's first page is enough (it holds 100).
            match self.browse(&list, None).map(|v| parse::playlist(&list, &v).0) {
                Ok(pl) if pl.tracks.len() > page.top_songs.len() => page.top_songs = pl.tracks.into_iter().take(TOP_SONGS).collect(),
                Ok(_) => {}
                Err(e) => log::info!("artist {id}: top songs list not loaded: {e:#}"),
            }
        }
        Ok(page)
    }

    pub fn search(&self, query: &str, filter: Option<SearchFilter>) -> Result<SearchResults> {
        let mut body = json!({ "query": query });
        if let Some(f) = filter {
            body["params"] = json!(f.params());
        }
        Ok(parse::search(&self.call_anonymous("search", body)?))
    }

    /// Searches all of YouTube, not just YouTube Music: as the WEB client on
    /// www.youtube.com, videos only, anonymous.
    pub fn youtube_search(&self, query: &str) -> Result<Vec<MusicItem>> {
        const WEB_VERSION: &str = "2.20250219.01.00";
        const ORIGIN: &str = "https://www.youtube.com";
        let mut context = self.context();
        context["client"]["clientName"] = json!("WEB");
        context["client"]["clientVersion"] = json!(WEB_VERSION);
        // "EgIQAQ==": the Videos filter, so channels and playlists stay out.
        let body = json!({ "context": context, "query": query, "params": "EgIQAQ==" });
        let headers = [("Origin", ORIGIN), ("Referer", "https://www.youtube.com/"), ("X-YouTube-Client-Name", "1"), ("X-YouTube-Client-Version", WEB_VERSION)];
        let resp = http::post_json(&format!("{ORIGIN}/youtubei/v1/search?prettyPrint=false"), &headers, &body).context("youtube search")?;
        if let Some(err) = resp.get("error") {
            bail!("YouTube: {}", err["message"].as_str().unwrap_or("request refused"));
        }
        Ok(parse::youtube_videos(&resp))
    }

    pub fn suggestions(&self, input: &str) -> Result<Suggestions> {
        Ok(parse::suggestions(&self.call_anonymous("music/get_search_suggestions", json!({ "input": input }))?))
    }

    /// A song's radio (YouTube Music's RDAMVM mix).
    pub fn radio(&self, video_id: &str) -> Result<Vec<Track>> {
        let resp = self.call(
            "next",
            json!({ "videoId": video_id, "playlistId": format!("RDAMVM{video_id}"), "isAudioOnly": true, "params": "wAEB" }),
        )?;
        Ok(parse::radio(&resp))
    }

    /// YouTube Music's kind for `video_id`: `MUSIC_VIDEO_TYPE_ATV` for a song,
    /// `_OMV` for an official music video, `_UGC` for an upload.
    pub fn music_video_type(&self, video_id: &str) -> Result<Option<String>> {
        let next = self.call("next", json!({ "videoId": video_id, "isAudioOnly": true }))?;
        Ok(watch_type(&next, video_id))
    }

    /// The album song a music video is a cut of. Lyrics are timed to the song,
    /// and a video's intro, skits and edits throw them off. `None` when the
    /// track is a song already, or no song has its title and artist.
    pub fn song_for_video(&self, track: &Track) -> Result<Option<Track>> {
        let kind = self.music_video_type(&track.video_id)?;
        if !matches!(kind.as_deref(), Some("MUSIC_VIDEO_TYPE_OMV" | "MUSIC_VIDEO_TYPE_UGC")) {
            return Ok(None);
        }
        let Some(artist) = track.artists.first().map(|a| a.name.clone()) else { return Ok(None) };
        let title = song_title_key(&track.title);
        let results = self.search(&format!("{} {artist}", track.title), Some(SearchFilter::Songs))?;
        let same_artist = |song: &MusicItem| song.artists.iter().any(|a| fold_title(&a.name) == fold_title(&artist));
        // Only the same title by the same artist: a remix, live or slowed cut
        // keeps its words in the title and so never matches.
        Ok(results
            .songs
            .iter()
            .find(|s| s.kind == ItemKind::Song && s.id != track.video_id && same_artist(s) && song_title_key(&s.title) == title)
            .and_then(MusicItem::as_track))
    }

    /// The lyrics tab's plain text and source, if the song has one.
    pub fn lyrics(&self, video_id: &str) -> Result<Option<(String, Option<String>)>> {
        let next = self.call("next", json!({ "videoId": video_id, "isAudioOnly": true }))?;
        let Some(id) = parse::lyrics_browse_id(&next) else { return Ok(None) };
        Ok(parse::lyrics(&self.browse(&id, None)?))
    }

    /// Library pages (signed in).
    pub fn library(&self, browse_id: &str) -> Result<BrowsePage> {
        if !self.signed_in() {
            bail!("Sign in to YouTube Music to see your library");
        }
        self.browse_page(browse_id, None)
    }

    pub fn account(&self) -> Result<Account> {
        let resp = self.call("account/account_menu", json!({}))?;
        let h = parse::at(&resp, "/actions/0/openPopupAction/popup/multiPageMenuRenderer/header/activeAccountHeaderRenderer");
        let name = parse::text(&h["accountName"]);
        if name.is_empty() {
            bail!("YouTube didn't recognise the session");
        }
        let handle = parse::text(&h["channelHandle"]);
        Ok(Account { name, handle: (!handle.is_empty()).then_some(handle), photo: parse::thumbnail(&h["accountPhoto"]) })
    }

    /// Favorite / unfavorite a song (the like endpoints).
    pub fn set_liked(&self, video_id: &str, liked: bool) -> Result<()> {
        let endpoint = if liked { "like/like" } else { "like/removelike" };
        self.call(endpoint, json!({ "target": { "videoId": video_id } })).map(|_| ())
    }

    /// Add an album or playlist to the library (the header's toggle target).
    pub fn set_saved(&self, playlist_id: &str, saved: bool) -> Result<()> {
        let endpoint = if saved { "like/like" } else { "like/removelike" };
        self.call(endpoint, json!({ "target": { "playlistId": playlist_id } })).map(|_| ())
    }

    /// The account's playlists that can take a song (Add to Playlist).
    pub fn editable_playlists(&self, video_id: &str) -> Result<Vec<(String, String)>> {
        let resp = self.call("playlist/get_add_to_playlist", json!({ "videoIds": [video_id] }))?;
        let list = parse::at(&resp, "/contents/0/addToPlaylistRenderer/playlists");
        Ok(list
            .as_array()
            .map(|a| a.as_slice())
            .unwrap_or(&[])
            .iter()
            .filter_map(|p| {
                let r = p.get("playlistAddToOptionRenderer")?;
                let id = r["playlistId"].as_str()?;
                (id != "LM").then(|| (id.to_string(), parse::text(&r["title"])))
            })
            .collect())
    }

    pub fn add_to_playlist(&self, playlist_id: &str, video_id: &str) -> Result<()> {
        self.call(
            "browse/edit_playlist",
            json!({ "playlistId": playlist_id.trim_start_matches("VL"), "actions": [{ "action": "ACTION_ADD_VIDEO", "addedVideoId": video_id }] }),
        )
        .map(|_| ())
    }

    pub fn remove_from_playlist(&self, playlist_id: &str, video_id: &str, set_video_id: &str) -> Result<()> {
        self.call(
            "browse/edit_playlist",
            json!({ "playlistId": playlist_id.trim_start_matches("VL"), "actions": [{ "action": "ACTION_REMOVE_VIDEO", "removedVideoId": video_id, "setVideoId": set_video_id }] }),
        )
        .map(|_| ())
    }

    /// A private playlist of these songs (Spotify import).
    pub fn create_playlist(&self, title: &str, video_ids: &[String]) -> Result<String> {
        let resp = self.call("playlist/create", json!({ "title": title, "privacyStatus": "PRIVATE", "videoIds": video_ids }))?;
        resp["playlistId"].as_str().map(String::from).context("YouTube didn't return the new playlist")
    }
}

/// The search scopes (shared/…/model/Models.kt SearchFilter).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchFilter {
    Songs,
    Videos,
    Albums,
    Artists,
    CommunityPlaylists,
    FeaturedPlaylists,
}

impl SearchFilter {
    pub fn params(self) -> &'static str {
        match self {
            Self::Songs => "EgWKAQIIAWoKEAkQBRAKEAMQBA%3D%3D",
            Self::Videos => "EgWKAQIQAWoKEAkQChAFEAMQBA%3D%3D",
            Self::Albums => "EgWKAQIYAWoKEAkQChAFEAMQBA%3D%3D",
            Self::Artists => "EgWKAQIgAWoKEAkQChAFEAMQBA%3D%3D",
            Self::CommunityPlaylists => "EgeKAQQoAEABagoQAxAEEAoQCRAF",
            Self::FeaturedPlaylists => "EgeKAQQoADgBagwQDhAKEAMQBRAJEAQ%3D",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn youtube_search_reads_videos() {
        let v = json!({"contents": {"twoColumnSearchResultsRenderer": {"primaryContents": {"sectionListRenderer": {"contents": [{"itemSectionRenderer": {"contents": [
            {"videoRenderer": {"videoId": "abc123", "title": {"runs": [{"text": "Stupid (unreleased)"}]}, "ownerText": {"runs": [{"text": "Kai Angel", "navigationEndpoint": {"browseEndpoint": {"browseId": "UCx"}}}]}, "lengthText": {"simpleText": "2:41"}, "thumbnail": {"thumbnails": [{"url": "https://i.ytimg.com/vi/abc123/hq720.jpg", "width": 720, "height": 404}]}}},
            {"shelfRenderer": {}}
        ]}}]}}}}});
        let items = parse::youtube_videos(&v);
        assert_eq!(items.len(), 1);
        let t = items[0].as_track().unwrap();
        assert_eq!((t.video_id.as_str(), t.title.as_str(), t.artists[0].name.as_str(), t.duration_sec), ("abc123", "Stupid (unreleased)", "Kai Angel", Some(161)));
    }

    #[test]
    #[ignore = "live: searches youtube.com"]
    fn youtube_search_live() {
        let found = YouTube::new("en", "US").youtube_search("kai angel stupid").unwrap();
        assert!(found.len() >= 5, "{} results", found.len());
        assert!(found.iter().all(|i| !i.id.is_empty() && i.duration_sec.is_some()));
    }

    #[test]
    fn video_ids() {
        assert!(is_video_id("dQw4w9WgXcQ") && is_video_id("a-b_c123456"));
        assert!(!is_video_id("local:C:/a.flac") && !is_video_id("spotify:1") && !is_video_id("plugin:x:1"));
    }

    #[test]
    fn unknown_locales_fall_back() {
        let yt = YouTube::new("english", "india");
        assert_eq!((yt.hl.read().as_str(), yt.gl.read().as_str()), ("en", "US"));
        yt.set_locale("PT-br", "in");
        assert_eq!((yt.hl.read().as_str(), yt.gl.read().as_str()), ("pt-BR", "IN"));
    }

    #[test]
    fn song_titles() {
        assert_eq!(song_title_key("90210 (Official Video)"), song_title_key("90210"));
        assert_eq!(song_title_key("90210 (feat. Kacy Hill)"), song_title_key("90210"));
        assert_eq!(song_title_key("Creep [Official Music Video]"), song_title_key("Creep"));
        assert_eq!(song_title_key("Song ft. Someone"), song_title_key("Song"));
        assert_ne!(song_title_key("Creep (Acoustic)"), song_title_key("Creep"));
        assert_ne!(song_title_key("Creep (Remix)"), song_title_key("Creep"));
        assert_ne!(song_title_key("Creep (Live Video)"), song_title_key("Creep"));
        // Punctuation is not part of the name.
        assert_eq!(song_title_key("No Flockin"), song_title_key("No Flockin'"));
        assert_eq!(song_title_key("Don’t Stop Me Now"), song_title_key("Dont Stop Me Now"));
        assert_eq!(song_title_key("Mr. Brightside"), song_title_key("Mr Brightside"));
        assert_ne!(song_title_key("No Flockin (Remix)"), song_title_key("No Flockin'"));
    }

    #[test]
    fn sapisid_hash_matches_the_known_shape() {
        // sha1("1700000000 abc https://music.youtube.com")
        let h = Credentials::sapisid_hash("abc", MUSIC_ORIGIN, 1_700_000_000);
        assert!(h.starts_with("SAPISIDHASH 1700000000_"));
        assert_eq!(h.len(), "SAPISIDHASH 1700000000_".len() + 40);
    }

    #[test]
    fn finds_sapisid_in_a_cookie_header() {
        let c = "SID=1; SAPISID=xyz/abc; HSID=2";
        assert_eq!(Credentials::sapisid(c), Some("xyz/abc"));
    }
}

/// A title for comparing: trimmed, lower case, and Cyrillic letters that look
/// like Latin ones read as those.
/// The `musicVideoType` YouTube Music gives `video_id` in a `next` response.
fn watch_type(v: &Value, video_id: &str) -> Option<String> {
    match v {
        Value::Object(m) => {
            if m.get("videoId").and_then(Value::as_str) == Some(video_id) {
                if let Some(t) = v.pointer("/watchEndpointMusicSupportedConfigs/watchEndpointMusicConfig/musicVideoType").and_then(Value::as_str) {
                    return Some(t.to_string());
                }
            }
            m.values().find_map(|x| watch_type(x, video_id))
        }
        Value::Array(a) => a.iter().find_map(|x| watch_type(x, video_id)),
        _ => None,
    }
}

/// A title with what only labels the upload taken off — "(Official Video)",
/// "[Lyric Video]", "(feat. …)", "ft. …" — then folded, so a video's title and
/// its song's compare equal.
pub fn song_title_key(title: &str) -> String {
    let labels = ["official", "video", "audio", "visualizer", "visualiser", "lyric", "clip"];
    let mut out = String::new();
    let mut rest = title;
    while let Some(open) = rest.find(['(', '[']) {
        let close = if rest[open..].starts_with('(') { ')' } else { ']' };
        let Some(len) = rest[open..].find(close) else { break };
        let inner = rest[open + 1..open + len].to_lowercase();
        out.push_str(&rest[..open]);
        // "(Live Video)" or "(Slowed Audio)" names a different cut: kept.
        let other_cut = ["live", "acoustic", "remix", "slowed", "sped", "reverb", "cover", "version", "edit", "mix", "instrumental", "karaoke"].iter().any(|w| inner.contains(w));
        let label = inner.starts_with("feat") || inner.starts_with("ft.") || inner.starts_with("with ") || inner.split_whitespace().any(|w| w == "mv") || labels.iter().any(|l| inner.contains(l));
        if other_cut || !label {
            out.push_str(&rest[open..open + len + 1]);
        }
        rest = &rest[open + len + 1..];
    }
    out.push_str(rest);
    let lower = out.to_lowercase();
    let cut = [" feat. ", " feat ", " ft. ", " ft "].iter().filter_map(|m| lower.find(m)).min().unwrap_or(out.len());
    // Punctuation doesn't tell songs apart: "No Flockin" is "No Flockin'",
    // "Mr. Brightside" is "Mr Brightside". Apostrophes go; the rest are spaces.
    fold_title(out[..cut].trim())
        .chars()
        .filter(|c| !matches!(c, '\'' | '’' | '‘' | '`' | 'ʼ'))
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn fold_title(s: &str) -> String {
    s.trim()
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'а' => 'a',
            'в' => 'b',
            'е' => 'e',
            'к' => 'k',
            'м' => 'm',
            'н' => 'h',
            'о' => 'o',
            'р' => 'p',
            'с' => 'c',
            'т' => 't',
            'у' => 'y',
            'х' => 'x',
            other => other,
        })
        .collect()
}

#[cfg(test)]
mod fold_tests {
    #[test]
    fn cyrillic_look_alikes_match_latin() {
        assert_eq!(super::fold_title("ХТТ"), super::fold_title("XTT"));
        assert_ne!(super::fold_title("Хенни"), super::fold_title("XTT"));
    }
}
