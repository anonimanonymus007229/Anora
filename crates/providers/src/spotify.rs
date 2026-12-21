//! Spotify (web: `data/spotify/*`, extension `lib/spotify.ts`).
//!
//! Two ways in. With the browser's session (the extension hands over `sp_dc`)
//! the library is read through the web player's own GraphQL queries, as the
//! web build does ([`WebLibrary`]). With a developer app's OAuth sign-in it is
//! read through the official Web API ([`Spotify`]). Each row is then matched
//! to YouTube Music to play, as `SpotifyImporter.matchTrack` does.

use anyhow::{Context, Result};
use model::{AlbumRef, ArtistRef, Track, Unavailable};
use serde_json::Value;

use crate::http;
use crate::matcher::{self, Candidate};
use crate::youtube::{SearchFilter, YouTube};

const API: &str = "https://api.spotify.com/v1";
/// Liked Songs has no playlist id; this stands in for it in routes.
pub const LIKED_SONGS_ID: &str = "liked";

#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub image: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpotifyPlaylist {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub image: Option<String>,
    pub track_count: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpotifyTrack {
    pub id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub duration_sec: u32,
    pub explicit: bool,
    pub image: Option<String>,
}

impl SpotifyTrack {
    /// The row as the page shows it before a YouTube match is known.
    pub fn as_pending_track(&self) -> Track {
        Track {
            video_id: format!("spotify:{}", self.id),
            title: self.title.clone(),
            artists: self.artists.iter().map(|a| ArtistRef { name: a.clone(), id: None }).collect(),
            album: self.album.as_ref().map(|a| AlbumRef { name: a.clone(), id: None }),
            duration_sec: Some(self.duration_sec),
            explicit: self.explicit,
            thumbnail: self.image.clone(),
            index: None,
            plays: None,
            unavailable: Some(Unavailable::Matching),
            local_path: None,
            video: Some(false),
        }
    }
}

pub struct Spotify {
    token: String,
}

fn image(v: &Value) -> Option<String> {
    v["images"].as_array().and_then(|a| a.first()).and_then(|i| i["url"].as_str()).map(String::from)
}

impl Spotify {
    pub fn new(access_token: impl Into<String>) -> Self {
        Self { token: access_token.into() }
    }

    fn get(&self, url: &str) -> Result<Value> {
        let auth = format!("Bearer {}", self.token);
        http::get_json(url, &[("Authorization", &auth)])
    }

    /// Follows `next` links, up to `cap` items.
    fn paged(&self, first: &str, cap: usize) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        let mut url = Some(first.to_string());
        while let Some(u) = url.take() {
            let page = self.get(&u)?;
            out.extend(page["items"].as_array().cloned().unwrap_or_default());
            if out.len() >= cap {
                break;
            }
            url = page["next"].as_str().map(String::from);
        }
        Ok(out)
    }

    pub fn profile(&self) -> Result<Profile> {
        let v = self.get(&format!("{API}/me"))?;
        Ok(Profile {
            id: v["id"].as_str().context("no profile id")?.into(),
            name: v["display_name"].as_str().or(v["id"].as_str()).unwrap_or("").into(),
            image: image(&v),
        })
    }

    /// The library's playlists, Liked Songs first as on the phone.
    pub fn playlists(&self) -> Result<Vec<SpotifyPlaylist>> {
        let liked_total = self.get(&format!("{API}/me/tracks?limit=1")).ok().and_then(|v| v["total"].as_u64()).unwrap_or(0);
        let mut out = vec![SpotifyPlaylist {
            id: LIKED_SONGS_ID.into(),
            name: "Liked Songs".into(),
            owner: String::new(),
            image: None,
            track_count: liked_total as u32,
        }];
        for p in self.paged(&format!("{API}/me/playlists?limit=50"), 1000)? {
            let Some(id) = p["id"].as_str() else { continue };
            out.push(SpotifyPlaylist {
                id: id.into(),
                name: p["name"].as_str().unwrap_or("").into(),
                owner: p.pointer("/owner/display_name").and_then(Value::as_str).unwrap_or("").into(),
                image: image(&p),
                track_count: p.pointer("/tracks/total").or(p.pointer("/items/total")).and_then(Value::as_u64).unwrap_or(0) as u32,
            });
        }
        Ok(out)
    }

    fn parse_track(item: &Value) -> Option<SpotifyTrack> {
        let t = item.get("track").or(item.get("item")).unwrap_or(item);
        if t["type"].as_str().is_some_and(|k| k != "track") || t["is_local"].as_bool() == Some(true) {
            return None;
        }
        Some(SpotifyTrack {
            id: t["id"].as_str()?.into(),
            title: t["name"].as_str()?.into(),
            artists: t["artists"].as_array().map(|a| a.iter().filter_map(|x| x["name"].as_str().map(String::from)).collect()).unwrap_or_default(),
            album: t.pointer("/album/name").and_then(Value::as_str).map(String::from),
            duration_sec: (t["duration_ms"].as_u64().unwrap_or(0) / 1000) as u32,
            explicit: t["explicit"].as_bool().unwrap_or(false),
            image: image(&t["album"]),
        })
    }

    /// A playlist's tracks (or Liked Songs for [LIKED_SONGS_ID]) with its name and cover.
    pub fn playlist(&self, id: &str) -> Result<(SpotifyPlaylist, Vec<SpotifyTrack>)> {
        if id == LIKED_SONGS_ID {
            let tracks: Vec<SpotifyTrack> = self.paged(&format!("{API}/me/tracks?limit=50"), 5000)?.iter().filter_map(Self::parse_track).collect();
            let info = SpotifyPlaylist { id: id.into(), name: "Liked Songs".into(), owner: String::new(), image: None, track_count: tracks.len() as u32 };
            return Ok((info, tracks));
        }
        let meta = self.get(&format!("{API}/playlists/{id}?fields=id,name,images,owner(display_name)"))?;
        let tracks: Vec<SpotifyTrack> = self.paged(&format!("{API}/playlists/{id}/tracks?limit=100"), 5000)?.iter().filter_map(Self::parse_track).collect();
        let info = SpotifyPlaylist {
            id: id.into(),
            name: meta["name"].as_str().unwrap_or("").into(),
            owner: meta.pointer("/owner/display_name").and_then(Value::as_str).unwrap_or("").into(),
            image: image(&meta),
            track_count: tracks.len() as u32,
        };
        Ok((info, tracks))
    }
}

// ---- The web player's own queries (web: extension `lib/spotify.ts`) ---------------------
//
// `api.spotify.com/v1` answers the web player's token with 429 almost at once;
// the web player itself reads the library through GraphQL at
// `api-partner.spotify.com/pathfinder`, and so does Anora's extension. The
// request side (token, client token, query hashes) lives in `auth::spotify_web`;
// this side shapes the answers.

/// The library as the app reads it, whichever way it is signed in.
pub trait Library: Send {
    fn profile(&self) -> Result<Profile>;
    fn playlists(&self) -> Result<Vec<SpotifyPlaylist>>;
    fn playlist(&self, id: &str) -> Result<(SpotifyPlaylist, Vec<SpotifyTrack>)>;
}

impl Library for Spotify {
    fn profile(&self) -> Result<Profile> {
        Spotify::profile(self)
    }
    fn playlists(&self) -> Result<Vec<SpotifyPlaylist>> {
        Spotify::playlists(self)
    }
    fn playlist(&self, id: &str) -> Result<(SpotifyPlaylist, Vec<SpotifyTrack>)> {
        Spotify::playlist(self, id)
    }
}

/// Runs one persisted query: (operation name, variables) to the response.
pub type Query = Box<dyn Fn(&str, Value) -> Result<Value> + Send + Sync>;

/// The library through the web player's queries.
pub struct WebLibrary {
    query: Query,
}

pub const LIKED_COVER: &str = "https://misc.scdn.co/liked-songs/liked-songs-640.png";

fn ptr<'a>(v: &'a Value, path: &str) -> &'a Value {
    v.pointer(path).unwrap_or(&Value::Null)
}

/// The widest source (Spotify lists sizes in no fixed order).
fn largest(sources: &Value) -> Option<String> {
    sources.as_array()?.iter().filter_map(|s| Some((s["url"].as_str()?, s["width"].as_u64().unwrap_or(0)))).max_by_key(|(_, w)| *w).map(|(u, _)| u.to_string())
}

/// The smallest source at least `min` wide, else the widest.
fn sized(sources: &Value, min: u64) -> Option<String> {
    let mut list: Vec<(&str, u64)> = sources.as_array()?.iter().filter_map(|s| Some((s["url"].as_str()?, s["width"].as_u64().unwrap_or(0)))).collect();
    list.sort_by_key(|(_, w)| *w);
    list.iter().find(|(_, w)| *w >= min).or(list.last()).map(|(u, _)| u.to_string())
}

fn web_track(data: &Value, uri: Option<&str>) -> Option<SpotifyTrack> {
    let title = data["name"].as_str()?.trim();
    let uri = uri?;
    if title.is_empty() {
        return None;
    }
    let album = &data["albumOfTrack"];
    let ms = ptr(data, "/trackDuration/totalMilliseconds").as_u64().or(ptr(data, "/duration/totalMilliseconds").as_u64()).unwrap_or(0);
    Some(SpotifyTrack {
        id: uri.rsplit(':').next().unwrap_or(uri).to_string(),
        title: title.to_string(),
        artists: ptr(data, "/artists/items").as_array().map(|a| a.iter().filter_map(|x| ptr(x, "/profile/name").as_str()).filter(|n| !n.trim().is_empty()).map(String::from).collect()).unwrap_or_default(),
        album: album["name"].as_str().map(String::from),
        duration_sec: (ms / 1000) as u32,
        explicit: ptr(data, "/contentRating/label").as_str() == Some("EXPLICIT"),
        image: sized(ptr(album, "/coverArt/sources"), 300),
    })
}

/// One page of the library's playlists, and the library's total.
pub fn parse_playlist_page(root: &Value) -> Result<(Vec<SpotifyPlaylist>, usize, usize)> {
    let library = root.pointer("/data/me/libraryV3").filter(|v| v.is_object()).context("Spotify library response was empty")?;
    let raw = library["items"].as_array().cloned().unwrap_or_default();
    let items = raw
        .iter()
        .filter_map(|entry| {
            let wrapper = &entry["item"];
            if !wrapper["__typename"].as_str()?.to_lowercase().contains("playlist") {
                return None;
            }
            let data = &wrapper["data"];
            if data["__typename"].as_str() != Some("Playlist") {
                return None;
            }
            let uri = wrapper["_uri"].as_str()?;
            let name = data["name"].as_str().filter(|n| !n.trim().is_empty())?;
            Some(SpotifyPlaylist {
                id: uri.rsplit(':').next().unwrap_or(uri).to_string(),
                name: name.to_string(),
                owner: ptr(data, "/ownerV2/data/name").as_str().unwrap_or("").to_string(),
                image: largest(ptr(data, "/images/items/0/sources")),
                track_count: 0,
            })
        })
        .collect();
    let total = library["totalCount"].as_u64().map(|n| n as usize).unwrap_or(raw.len());
    Ok((items, total, raw.len()))
}

/// One page of a playlist's tracks, and its total.
pub fn parse_track_page(root: &Value) -> Result<(Vec<SpotifyTrack>, usize, usize)> {
    let content = root.pointer("/data/playlistV2/content").filter(|v| v.is_object()).context("Spotify playlist response was empty")?;
    let raw = content["items"].as_array().cloned().unwrap_or_default();
    let items = raw
        .iter()
        .filter_map(|e| {
            let data = ptr(e, "/itemV2/data");
            web_track(data, data["uri"].as_str().or(data["_uri"].as_str()))
        })
        .collect();
    let total = content["totalCount"].as_u64().map(|n| n as usize).unwrap_or(raw.len());
    Ok((items, total, raw.len()))
}

/// One page of Liked Songs, and its total.
pub fn parse_liked_page(root: &Value) -> Result<(Vec<SpotifyTrack>, usize, usize)> {
    let tracks = root.pointer("/data/me/library/tracks").filter(|v| v.is_object()).context("Spotify liked songs response was empty")?;
    let raw = tracks["items"].as_array().cloned().unwrap_or_default();
    let items = raw
        .iter()
        .filter_map(|e| {
            let wrapper = &e["track"];
            let data = &wrapper["data"];
            web_track(data, wrapper["_uri"].as_str().or(data["uri"].as_str()))
        })
        .collect();
    let total = tracks["totalCount"].as_u64().map(|n| n as usize).unwrap_or(raw.len());
    Ok((items, total, raw.len()))
}

/// Pages stop at this many tracks, as `paged` does for the Web API.
const TRACK_CAP: usize = 5000;
/// Tracks per page, and how many pages are fetched at once.
const PAGE: usize = 100;
const PAGES_AT_ONCE: usize = 8;

impl WebLibrary {
    pub fn new(query: Query) -> Self {
        Self { query }
    }

    fn q(&self, op: &str, vars: Value) -> Result<Value> {
        (self.query)(op, vars)
    }

    /// One page of a playlist (or Liked Songs) as Spotify answers it.
    fn page(&self, id: &str, offset: usize) -> Result<Value> {
        if id == LIKED_SONGS_ID {
            self.q("fetchLibraryTracks", serde_json::json!({ "offset": offset, "limit": PAGE }))
        } else {
            self.q("fetchPlaylist", serde_json::json!({ "uri": format!("spotify:playlist:{id}"), "offset": offset, "limit": PAGE, "enableWatchFeedEntrypoint": false }))
        }
    }

    fn parse_page(id: &str, root: &Value) -> Result<(Vec<SpotifyTrack>, usize, usize)> {
        if id == LIKED_SONGS_ID {
            parse_liked_page(root)
        } else {
            parse_track_page(root)
        }
    }

    /// The first page (which also carries the playlist's name and cover) and
    /// every track. Once the first page gives the total, the other pages are
    /// fetched at the same time, a few at once, instead of one after another.
    fn tracks(&self, id: &str) -> Result<(Value, Vec<SpotifyTrack>)> {
        let first = self.page(id, 0)?;
        let (mut out, total, raw) = Self::parse_page(id, &first)?;
        if raw == 0 || raw >= total {
            return Ok((first, out));
        }
        let offsets: Vec<usize> = (raw..total.min(TRACK_CAP)).step_by(PAGE).collect();
        let mut pages: Vec<Option<Result<Vec<SpotifyTrack>>>> = (0..offsets.len()).map(|_| None).collect();
        for (chunk, slots) in offsets.chunks(PAGES_AT_ONCE).zip(pages.chunks_mut(PAGES_AT_ONCE)) {
            std::thread::scope(|s| {
                let running: Vec<_> = chunk.iter().map(|&offset| s.spawn(move || self.page(id, offset).and_then(|v| Self::parse_page(id, &v)).map(|p| p.0))).collect();
                for (slot, handle) in slots.iter_mut().zip(running) {
                    *slot = Some(handle.join().unwrap_or_else(|_| Err(anyhow::anyhow!("Spotify page request failed"))));
                }
            });
        }
        for page in pages.into_iter().flatten() {
            out.extend(page?);
        }
        out.truncate(TRACK_CAP);
        Ok((first, out))
    }
}

impl Library for WebLibrary {
    fn profile(&self) -> Result<Profile> {
        let v = self.q("profileAttributes", serde_json::json!({}))?;
        let p = ptr(&v, "/data/me/profile");
        Ok(Profile {
            id: p["username"].as_str().unwrap_or("").into(),
            name: p["name"].as_str().or(p["username"].as_str()).unwrap_or("Spotify").into(),
            image: sized(ptr(p, "/avatar/sources"), 64),
        })
    }

    fn playlists(&self) -> Result<Vec<SpotifyPlaylist>> {
        // Liked Songs isn't a playlist to the library query; it always comes first.
        let mut out = vec![SpotifyPlaylist { id: LIKED_SONGS_ID.into(), name: "Liked Songs".into(), owner: String::new(), image: Some(LIKED_COVER.into()), track_count: 0 }];
        let mut offset = 0;
        loop {
            let page = self.q(
                "libraryV3",
                serde_json::json!({
                    "filters": ["Playlists"], "order": null, "textFilter": "",
                    "features": ["LIKED_SONGS", "YOUR_EPISODES_V2", "PRERELEASES", "EVENTS"],
                    "limit": 50, "offset": offset, "flatten": true, "expandedFolders": [],
                    "folderUri": null, "includeFoldersWhenFlattening": false
                }),
            )?;
            let (items, total, raw) = parse_playlist_page(&page)?;
            out.extend(items);
            offset += raw;
            if raw == 0 || offset >= total || offset >= 1000 {
                break;
            }
        }
        Ok(out)
    }

    fn playlist(&self, id: &str) -> Result<(SpotifyPlaylist, Vec<SpotifyTrack>)> {
        let (root, tracks) = self.tracks(id)?;
        let info = if id == LIKED_SONGS_ID {
            SpotifyPlaylist { id: id.into(), name: "Liked Songs".into(), owner: String::new(), image: Some(LIKED_COVER.into()), track_count: 0 }
        } else {
            let pl = ptr(&root, "/data/playlistV2");
            SpotifyPlaylist {
                id: id.into(),
                name: pl["name"].as_str().unwrap_or("Playlist").into(),
                owner: ptr(pl, "/ownerV2/data/name").as_str().unwrap_or("").into(),
                image: largest(ptr(pl, "/images/items/0/sources")),
                track_count: ptr(pl, "/content/totalCount").as_u64().unwrap_or(0) as u32,
            }
        };
        Ok((SpotifyPlaylist { track_count: tracks.len() as u32, ..info }, tracks))
    }
}

/// A Spotify row's YouTube Music counterpart: the same song by the same
/// artist, never a cover or a namesake. The Songs search for "title artist"
/// is tried first, then one that adds every artist and the album; a song
/// whose artists share none with the Spotify row's is never taken, so a row
/// with no true match stays "Not on YouTube Music" rather than playing a
/// cover.
pub fn match_on_youtube(yt: &YouTube, t: &SpotifyTrack) -> Result<Option<Track>> {
    let target = Candidate {
        title: t.title.clone(),
        artist: t.artists.join(", "),
        album: t.album.clone(),
        duration_sec: Some(t.duration_sec).filter(|d| *d > 0),
        explicit: Some(t.explicit),
    };
    let first_artist = t.artists.first().map(String::as_str).unwrap_or("");
    let mut queries = vec![format!("{} {}", t.title, first_artist)];
    let wider = format!("{} {} {}", t.title, t.artists.join(" "), t.album.as_deref().unwrap_or(""));
    if wider.trim() != queries[0].trim() {
        queries.push(wider);
    }
    // Last, the bare title ("Starboy", not "Starboy (feat. Daft Punk)") with
    // the main artist: YouTube Music's search does best with few words.
    let bare = matcher::parse_title(&t.title, first_artist).core;
    let plain = format!("{bare} {first_artist}");
    if !bare.is_empty() && queries.iter().all(|q| q.trim().to_lowercase() != plain.trim()) {
        queries.push(plain);
    }
    let mut last_err = None;
    let mut answered = false;
    for query in queries {
        // YouTube sometimes answers a burst of searches with no songs at all;
        // that's not "not on YouTube Music", so it's asked once more.
        let mut results = None;
        for attempt in 0..2 {
            match yt.search(query.trim(), Some(SearchFilter::Songs)) {
                Ok(r) if !r.songs.is_empty() => {
                    results = Some(r);
                    break;
                }
                Ok(_) => {}
                Err(e) => last_err = Some(e),
            }
            if attempt == 0 {
                std::thread::sleep(std::time::Duration::from_millis(700));
            }
        }
        let Some(results) = results else { continue };
        answered = true;
        let candidates: Vec<Candidate> = results
            .songs
            .iter()
            .map(|s| Candidate {
                title: s.title.clone(),
                artist: model::join_artists(&s.artists),
                album: s.album.as_ref().map(|a| a.name.clone()),
                duration_sec: s.duration_sec,
                explicit: Some(s.explicit),
            })
            .collect();
        // The artist must agree, unless the album and length do: "Vintage" on
        // Spotify is "Винтаж" on YouTube Music.
        let same_release = |c: &Candidate| {
            matches!((&target.album, &c.album), (Some(a), Some(b)) if matcher::normalize(a) == matcher::normalize(b))
                && matches!((target.duration_sec, c.duration_sec), (Some(a), Some(b)) if a.abs_diff(b) <= 3)
        };
        let pick = matcher::ranked(&candidates, &target)
            .into_iter()
            .map(|(i, _)| i)
            .find(|&i| target.artist.trim().is_empty() || matcher::shares_artist(&target.artist, &candidates[i].artist) || same_release(&candidates[i]));
        if let Some(i) = pick {
            return Ok(results.songs[i].as_track());
        }
    }
    // Only searches that returned songs, none of them this one, make a miss.
    match (answered, last_err) {
        (true, _) => Ok(None),
        (false, Some(e)) => Err(e),
        (false, None) => anyhow::bail!("YouTube Music returned no songs for this search"),
    }
}

#[cfg(test)]
mod web_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_a_library_page() {
        let root = json!({"data": {"me": {"libraryV3": {"totalCount": 2, "items": [
            {"item": {"__typename": "PlaylistResponseWrapper", "_uri": "spotify:playlist:abc", "data": {"__typename": "Playlist", "name": "Mix", "ownerV2": {"data": {"name": "me"}}, "images": {"items": [{"sources": [{"url": "s", "width": 60}, {"url": "b", "width": 640}]}]}}}},
            {"item": {"__typename": "FolderResponseWrapper", "_uri": "spotify:folder:x", "data": {"__typename": "Folder", "name": "F"}}}
        ]}}}});
        let (items, total, raw) = parse_playlist_page(&root).unwrap();
        assert_eq!((total, raw), (2, 2));
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "abc");
        assert_eq!(items[0].owner, "me");
        assert_eq!(items[0].image.as_deref(), Some("b"));
    }

    #[test]
    fn reads_playlist_and_liked_tracks() {
        let data = json!({"uri": "spotify:track:t1", "name": "Song", "artists": {"items": [{"profile": {"name": "A"}}, {"profile": {"name": "B"}}]},
            "albumOfTrack": {"name": "Alb", "coverArt": {"sources": [{"url": "small", "width": 64}, {"url": "mid", "width": 300}]}},
            "trackDuration": {"totalMilliseconds": 61000}, "contentRating": {"label": "EXPLICIT"}});
        let page = json!({"data": {"playlistV2": {"content": {"totalCount": 1, "items": [{"itemV2": {"data": data.clone()}}]}}}});
        let (tracks, total, _) = parse_track_page(&page).unwrap();
        assert_eq!(total, 1);
        let t = &tracks[0];
        assert_eq!((t.id.as_str(), t.title.as_str(), t.duration_sec, t.explicit), ("t1", "Song", 61, true));
        assert_eq!(t.artists, vec!["A", "B"]);
        assert_eq!(t.image.as_deref(), Some("mid"));
        let liked = json!({"data": {"me": {"library": {"tracks": {"totalCount": 1, "items": [{"track": {"_uri": "spotify:track:t1", "data": data}}]}}}}});
        assert_eq!(parse_liked_page(&liked).unwrap().0.len(), 1);
    }
}
