//! UI state with no rendering (web: `state/ui.ts`) and the route table
//! (web: `pageRegistry.tsx`), with back/forward history.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SidePanel {
    UpNext,
    Lyrics,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FullScreenPanel {
    Lyrics,
    Queue,
    /// No column: the cover and controls alone, centred.
    Artwork,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LibrarySection {
    Recent,
    Artists,
    Albums,
    Songs,
    MadeForYou,
    Playlists,
    History,
    Local,
    Downloads,
}

impl LibrarySection {
    pub const SIDEBAR: [LibrarySection; 5] = [Self::Recent, Self::Artists, Self::Albums, Self::Songs, Self::MadeForYou];

    pub fn title(self) -> &'static str {
        match self {
            Self::Recent => "Recently Added",
            Self::Artists => "Artists",
            Self::Albums => "Albums",
            Self::Songs => "Songs",
            Self::MadeForYou => "Made for You",
            Self::Playlists => "All Playlists",
            Self::History => "History",
            Self::Local => "On This Computer",
            Self::Downloads => "Downloaded",
        }
    }

    /// The InnerTube browse id for the account's library sections.
    pub fn browse_id(self) -> Option<&'static str> {
        Some(match self {
            Self::Recent => "FEmusic_library_corpus_track_artists",
            Self::Artists => "FEmusic_library_corpus_track_artists",
            Self::Albums => "FEmusic_liked_albums",
            Self::Songs => "FEmusic_liked_videos",
            Self::MadeForYou => "FEmusic_mixed_for_you",
            Self::Playlists => "FEmusic_liked_playlists",
            Self::History => "FEmusic_history",
            Self::Local | Self::Downloads => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SettingsSection {
    Account,
    Playback,
    Equalizer,
    Downloads,
    Content,
    Appearance,
    Desktop,
    Extensions,
    Discord,
    Scrobbling,
    Library,
    ListenTogether,
    Wrapped,
    EditedSongs,
}

impl SettingsSection {
    pub const ALL: [SettingsSection; 14] = [
        Self::Account,
        Self::Playback,
        Self::Equalizer,
        Self::Content,
        Self::Appearance,
        Self::Library,
        Self::Downloads,
        Self::Extensions,
        Self::Scrobbling,
        Self::Wrapped,
        Self::EditedSongs,
        Self::Discord,
        Self::ListenTogether,
        Self::Desktop,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Account => "Account",
            Self::Playback => "Playback",
            Self::Equalizer => "Equalizer",
            Self::Downloads => "Downloads",
            Self::Content => "Content",
            Self::Appearance => "Appearance",
            Self::Desktop => "Desktop",
            Self::Extensions => "Extensions",
            Self::Discord => "Discord",
            Self::Scrobbling => "Scrobbling",
            Self::Library => "Local Library",
            Self::ListenTogether => "Listen Together",
            Self::Wrapped => "Wrapped",
            Self::EditedSongs => "Edited Songs",
        }
    }
}

/// Every page (web: `pageRegistry.tsx`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Route {
    Home,
    New,
    Search { query: String },
    Album { id: String },
    Artist { id: String },
    Playlist { id: String },
    Browse { id: String, params: Option<String> },
    Library { section: LibrarySection },
    Spotify,
    SpotifyPlaylist { id: String },
    /// A playlist kept on this computer (`storage` `anora_playlists`).
    AnoraPlaylist { id: i64 },
    /// A year in music (`storage::wrapped`).
    Wrapped { year: i32 },
    /// External extension page.
    Extension { id: String },
    /// All of YouTube, not just YouTube Music (`YouTube::youtube_search`).
    YouTube { query: String },
    Settings,
    SettingsPage { section: SettingsSection },
    Debug,
}

impl Route {
    pub fn is_settings(&self) -> bool {
        matches!(self, Route::Settings | Route::SettingsPage { .. })
    }

    /// The sidebar item this route lights up.
    pub fn same_section(&self, other: &Route) -> bool {
        match (self, other) {
            (Route::Search { .. }, Route::Search { .. }) => true,
            (Route::YouTube { .. }, Route::YouTube { .. }) => true,
            (Route::Library { section: a }, Route::Library { section: b }) => a == b,
            (a, b) => a == b,
        }
    }
}

/// Back and forward through visited pages, with each page's scroll offset.
#[derive(Clone, Debug)]
pub struct History {
    entries: Vec<(Route, f32)>,
    at: usize,
}

impl Default for History {
    fn default() -> Self {
        Self { entries: vec![(Route::Home, 0.0)], at: 0 }
    }
}

impl History {
    pub fn current(&self) -> &Route {
        &self.entries[self.at].0
    }

    pub fn scroll(&self) -> f32 {
        self.entries[self.at].1
    }

    pub fn remember_scroll(&mut self, offset: f32) {
        self.entries[self.at].1 = offset;
    }

    pub fn push(&mut self, route: Route) {
        if *self.current() == route {
            return;
        }
        self.entries.truncate(self.at + 1);
        self.entries.push((route, 0.0));
        self.at += 1;
        // Keep it bounded, as the web's navigation memory does.
        if self.entries.len() > 100 {
            self.entries.remove(0);
            self.at -= 1;
        }
    }

    /// Replaces the current page without a new history step (typing in Search).
    pub fn replace(&mut self, route: Route) {
        self.entries[self.at] = (route, 0.0);
    }

    /// The latest visited route, at or before the current one, that `keep` accepts.
    pub fn last_matching(&self, keep: impl Fn(&Route) -> bool) -> Option<Route> {
        self.entries[..=self.at].iter().rev().map(|(r, _)| r).find(|r| keep(r)).cloned()
    }

    pub fn can_go_back(&self) -> bool {
        self.at > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.at + 1 < self.entries.len()
    }

    pub fn back(&mut self) -> bool {
        if self.can_go_back() {
            self.at -= 1;
            return true;
        }
        false
    }

    pub fn forward(&mut self) -> bool {
        if self.can_go_forward() {
            self.at += 1;
            return true;
        }
        false
    }

    /// The last Search route visited, so the sidebar's Search keeps the query.
    pub fn last_search(&self) -> Option<&Route> {
        self.entries.iter().rev().map(|(r, _)| r).find(|r| matches!(r, Route::Search { .. }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_back_forward() {
        let mut h = History::default();
        h.push(Route::New);
        h.push(Route::Settings);
        assert!(h.back());
        assert_eq!(*h.current(), Route::New);
        h.push(Route::Spotify);
        assert!(!h.can_go_forward());
        assert!(h.back() && h.back());
        assert_eq!(*h.current(), Route::Home);
        assert!(!h.back());
    }

    #[test]
    fn scroll_is_remembered_per_entry() {
        let mut h = History::default();
        h.remember_scroll(120.0);
        h.push(Route::New);
        assert_eq!(h.scroll(), 0.0);
        h.back();
        assert_eq!(h.scroll(), 120.0);
    }
}
