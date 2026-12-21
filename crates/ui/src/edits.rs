//! Song info the listener corrected (title, artist, album): shown in Anora and
//! sent to Last.fm / ListenBrainz in place of what YouTube Music says.

use gpui_kit::*;
use model::{AlbumRef, ArtistRef, Track};
use serde::{Deserialize, Serialize};

use crate::app::Anora;

const KEY: &str = "song_edits";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditedSong {
    /// The song as it was before any edit (what "Revert" brings back).
    pub original: Track,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
}

impl EditedSong {
    /// `t` (any copy of the song) with the edit applied. Unchanged fields keep
    /// their links (artist and album pages).
    pub fn apply(&self, t: &Track) -> Track {
        let mut t = t.clone();
        t.title = self.title.clone();
        if self.artist != self.original.artist_line() {
            let id = t.artists.first().and_then(|a| a.id.clone());
            t.artists = vec![ArtistRef { name: self.artist.clone(), id }];
        }
        if self.album != self.original.album.as_ref().map(|a| a.name.clone()) {
            let id = t.album.as_ref().and_then(|a| a.id.clone());
            t.album = self.album.clone().map(|name| AlbumRef { name, id });
        }
        t
    }

    /// `t` with the original title, artists and album back.
    pub fn revert(&self, t: &Track) -> Track {
        let mut t = t.clone();
        t.title = self.original.title.clone();
        t.artists = self.original.artists.clone();
        t.album = self.original.album.clone();
        t
    }
}

impl Anora {
    pub fn song_edits(&self) -> Vec<EditedSong> {
        self.db.session_get(KEY).unwrap_or_default()
    }

    pub fn song_edit(&self, video_id: &str) -> Option<EditedSong> {
        self.song_edits().into_iter().find(|e| e.original.video_id == video_id)
    }

    /// `t` as the listener edited it (unchanged when they haven't).
    pub fn edited(&self, t: Track) -> Track {
        match self.song_edit(&t.video_id) {
            Some(e) => e.apply(&t),
            None => t,
        }
    }

    /// Saves an edit of `original` (an edit back to the original removes it)
    /// and shows it wherever the song is in the queue, playing included.
    pub fn save_song_edit(&mut self, original: Track, title: String, artist: String, album: Option<String>, cx: &mut Context<Self>) {
        let edit = EditedSong { title: if title.is_empty() { original.title.clone() } else { title }, artist: if artist.is_empty() { original.artist_line() } else { artist }, album, original };
        let unchanged = edit.title == edit.original.title && edit.artist == edit.original.artist_line() && edit.album == edit.original.album.as_ref().map(|a| a.name.clone());
        let mut all = self.song_edits();
        all.retain(|e| e.original.video_id != edit.original.video_id);
        if !unchanged {
            all.insert(0, edit.clone());
        }
        if let Err(e) = self.db.session_put(KEY, &all) {
            return self.toast_error(format!("Couldn't save the edit: {e:#}"));
        }
        self.retag_queue(&edit.original.video_id, |t| edit.apply(t), cx);
        self.toast(if unchanged { "Song info reverted" } else { "Song info saved" });
    }

    pub fn revert_song_edit(&mut self, video_id: &str, cx: &mut Context<Self>) {
        let Some(edit) = self.song_edit(video_id) else { return };
        let mut all = self.song_edits();
        all.retain(|e| e.original.video_id != video_id);
        if let Err(e) = self.db.session_put(KEY, &all) {
            return self.toast_error(format!("{e:#}"));
        }
        self.retag_queue(video_id, |t| edit.revert(t), cx);
        self.toast("Song info reverted");
    }

    /// Rewrites every queue copy of `video_id`; the playing one goes through
    /// `swap_in_song`, so now playing, history, scrobble, lyrics and Discord follow.
    fn retag_queue(&mut self, video_id: &str, f: impl Fn(&Track) -> Track, cx: &mut Context<Self>) {
        let current = self.player.current().map(|e| e.entry_id.clone());
        let mut playing = None;
        for e in self.player.queue.iter_mut().filter(|e| e.track.video_id == video_id) {
            if current.as_deref() == Some(e.entry_id.as_str()) {
                playing = Some((e.entry_id.clone(), f(&e.track)));
            } else {
                e.track = f(&e.track);
            }
        }
        match playing {
            Some((id, t)) => self.swap_in_song(&id, t, cx),
            None => {
                self.save_session();
                cx.notify();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::EditedSong;
    use model::{AlbumRef, ArtistRef, Track};

    fn song() -> Track {
        Track {
            video_id: "abc".into(),
            title: "Old".into(),
            artists: vec![ArtistRef { name: "A".into(), id: Some("UC1".into()) }, ArtistRef { name: "B".into(), id: None }],
            album: Some(AlbumRef { name: "Alb".into(), id: Some("MPRE1".into()) }),
            duration_sec: Some(200),
            explicit: false,
            thumbnail: None,
            index: None,
            plays: None,
            unavailable: None,
            local_path: None,
            video: None,
        }
    }

    #[test]
    fn edits_apply_and_revert() {
        let o = song();
        // Title only: artists and album keep their links.
        let e = EditedSong { original: o.clone(), title: "New".into(), artist: o.artist_line(), album: Some("Alb".into()) };
        let t = e.apply(&o);
        assert_eq!((t.title.as_str(), t.artists.len(), t.album.clone()), ("New", 2, o.album.clone()));
        // Artist and album: one artist keeping the first link; album cleared.
        let e = EditedSong { original: o.clone(), title: "Old".into(), artist: "C feat. D".into(), album: None };
        let t = e.apply(&o);
        assert_eq!(t.artists, vec![ArtistRef { name: "C feat. D".into(), id: Some("UC1".into()) }]);
        assert_eq!(t.album, None);
        assert_eq!(e.revert(&t), o);
    }
}
