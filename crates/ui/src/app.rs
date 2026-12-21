//! The application entity: everything the window shows, and the glue between
//! the pure state crate, the providers, the audio engine, storage and Discord.
//! Views live in `views/`; playback wiring in `playback.rs`; sign-ins,
//! downloads and the local library in `services.rs`.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::*;

use audio::{Engine, Snapshot};
use model::*;
use providers::modules::{Manifest, ModuleEntry, ModuleTrack};
use providers::spotify::SpotifyPlaylist;
use providers::youtube::{Account, SearchFilter, YouTube};
use state::queue::{QueueSource, SourceType};
use state::scrobble::ScrobbleClock;
use state::sleep::SleepTimer;
use state::ui::{FullScreenPanel, History, LibrarySection, Route, SettingsSection, SidePanel};
use state::{PlayerState, Settings, ThemePreference};
use storage::{Database, SettingsStore};

use crate::art::ArtCache;
use crate::theme::{self, Palette};

/// Search result scopes, as the web search page's segmented control.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    All,
    Songs,
    Albums,
    Artists,
    Playlists,
    Videos,
    /// A pluggable module, by its URL key.
    Module(String),
    /// An external plugin provider, by (plugin_id, provider_id).
    Plugin(String, String),
}

impl Scope {
    pub fn label(&self, app: &Anora) -> String {
        match self {
            Scope::All => "Top Results".into(),
            Scope::Songs => "Songs".into(),
            Scope::Albums => "Albums".into(),
            Scope::Artists => "Artists".into(),
            Scope::Playlists => "Playlists".into(),
            Scope::Videos => "Videos".into(),
            Scope::Module(url) => app.manifests.get(url).map(|m| m.display_name().to_string()).unwrap_or_else(|| "Module".into()),
            Scope::Plugin(plugin_id, provider_id) => app
                .plugins
                .iter()
                .find(|p| p.manifest.id == *plugin_id)
                .and_then(|p| p.providers.iter().find(|pr| pr.id == *provider_id))
                .map(|pr| pr.label().to_string())
                .unwrap_or_else(|| provider_id.clone()),
        }
    }

    pub fn filter(&self) -> Option<SearchFilter> {
        match self {
            Scope::Songs => Some(SearchFilter::Songs),
            Scope::Albums => Some(SearchFilter::Albums),
            Scope::Artists => Some(SearchFilter::Artists),
            Scope::Playlists => Some(SearchFilter::CommunityPlaylists),
            Scope::Videos => Some(SearchFilter::Videos),
            _ => None,
        }
    }
}

/// Sort order for the "Add to YouTube Music Playlist" dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PlaylistSort {
    /// Same order as the YouTube Music playlists shown in the left sidebar.
    #[default]
    Sidebar,
    /// Alphabetical (A–Z, case-insensitive).
    Alphabetical,
}

impl PlaylistSort {
    pub fn toggled(self) -> Self {
        match self {
            Self::Sidebar => Self::Alphabetical,
            Self::Alphabetical => Self::Sidebar,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Sidebar => "Library",
            Self::Alphabetical => "A–Z",
        }
    }
}

/// What a route shows once loaded.
pub enum Page {
    Loading,
    Failed(String),
    Home(HomePage),
    Browse(BrowsePage),
    Categories(Vec<CategoryGroup>),
    Album(AlbumPage),
    Artist(ArtistPage),
    Playlist(PlaylistPage),
    Search(SearchResults),
    ModuleSearch(Vec<ModuleTrack>),
    PluginSearch {
        plugin_id: String,
        tracks: Vec<providers::plugins::PluginTrack>,
    },
    /// Local files, downloads and history: a plain track list.
    Tracks { title: String, tracks: Vec<Track> },
    SpotifyHome(Vec<SpotifyPlaylist>),
    SpotifyPlaylist { playlist: SpotifyPlaylist, tracks: Vec<Track>, matching: bool },
    AnoraPlaylist { id: i64, name: String, tracks: Vec<Track> },
    /// Plain YouTube's search results (`Route::YouTube`).
    YouTube(Vec<Track>),
    Wrapped(Box<storage::wrapped::Wrapped>),
}

/// A draggable control: seek bars, volume, EQ bands, speed, crossfade.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Knob {
    Seek,
    FullSeek,
    Volume,
    FullVolume,
    Speed,
    Crossfade,
    Preamp,
    Eq(usize),
}

impl Knob {
    pub fn vertical(self) -> bool {
        matches!(self, Knob::Eq(_) | Knob::Preamp)
    }
}

pub enum LyricsState {
    /// Asking; with each source's progress for the picker.
    Loading,
    Ready(Option<providers::lyrics::LyricsResult>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PluginTab {
    #[default]
    Providers,
    Playlists,
    Downloaded,
}

#[derive(Clone)]
pub struct LoadedPlugin {
    pub runtime: Arc<providers::plugins::PluginRuntime>,
    pub manifest: providers::plugins::PluginManifest,
    pub providers: Vec<providers::plugins::PluginProvider>,
}

#[derive(Clone, Debug)]
pub enum DownloadState {
    Running(f32),
    Done,
    Failed,
}

/// Account state the sidebar and Settings › Account show.
#[derive(Default)]
pub struct Accounts {
    pub youtube: Option<Account>,
    pub google_code: Option<auth::google::DeviceCode>,
    pub google_cancel: Option<Arc<AtomicBool>>,
    pub spotify_name: Option<String>,
    pub spotify_busy: bool,
    pub lastfm_user: Option<String>,
    pub listenbrainz_user: Option<String>,
    /// The OAuth refresh loop runs once, however often accounts reconnect.
    pub refresh_loop: bool,
    /// Bumped per `connect_accounts`; an older answer is ignored.
    pub generation: u64,
    /// Failed account checks in a row (a dropped request is retried before it's shown).
    pub retries: u32,
}

pub struct Anora {
    pub focus: FocusHandle,
    pub settings: Settings,
    store: SettingsStore,
    pub db: Arc<Database>,
    pub yt: Arc<YouTube>,
    pub engine: Option<Arc<Engine>>,
    pub engine_error: Option<String>,
    pub player: PlayerState,
    pub snapshot: Snapshot,
    pub history: History,
    pub pages: HashMap<String, Page>,
    pub scope: Scope,
    pub art: ArtCache,
    pub palette: Palette,
    pub side_panel: Option<SidePanel>,
    pub full_screen: Option<FullScreenPanel>,
    pub nerd_stats_open: bool,
    /// The first-run guide's step, while it is open.
    pub onboarding: Option<usize>,
    /// The page whose list search is open; another page shows it closed.
    pub list_search_for: Option<Route>,
    /// Counts openings, so each one plays the widening again.
    pub list_search_opened: u64,
    /// Private session: nothing goes to Last.fm, ListenBrainz or Discord
    /// until it is turned off. Never saved, so a restart ends it.
    pub private_session: bool,
    pub search_input: Entity<InputState>,
    pub suggestions: Option<Suggestions>,
    suggest_seq: u64,
    pub fields: HashMap<&'static str, Entity<InputState>>,
    pub drag: Option<(Knob, f32)>,
    pub knob_bounds: Rc<RefCell<HashMap<Knob, Bounds<Pixels>>>>,
    pub page_scroll: ScrollHandle,
    /// Where each long track list starts inside the scrolling page, measured
    /// as it is drawn, so only the rows on screen are built.
    pub list_tops: HashMap<&'static str, Rc<std::cell::Cell<f32>>>,
    pub sleep: SleepTimer,
    pub scrobble: ScrobbleClock,
    /// The track the scrobble clock is timing (the queue may have moved on).
    pub scrobble_track: Option<(String, Track)>,
    /// What the playhead last drew as: (whole seconds, seek-line step).
    pub playhead_drawn: (u64, u32),
    /// When the timed play was paused, to say "now playing" again on resume.
    pub scrobble_paused_at: Option<Instant>,
    /// The window's device pixels per logical pixel (artwork is decoded to it).
    pub display_scale: f32,
    pub presence: Option<discord_rpc::Presence>,
    pub presence_sent: Option<String>,
    /// Covers for local files on Discord, which shows only web images: the
    /// album's cover found online from the file's tags, by "artist|album|title".
    pub local_covers: HashMap<String, Option<String>>,
    pub lyrics: HashMap<String, LyricsState>,
    pub stats: Option<StreamStats>,
    pub load_seq: u64,
    pub prepared_next: Option<String>,
    /// The song whose next one was got ready near its end (preloading off).
    pub late_prepared: Option<String>,
    /// The queue entry currently being retried after YouTube refused its
    /// stream: `(entry_id, attempts_used)`. Caps retries so a persistent
    /// refusal moves on instead of looping.
    pub stream_retry: Option<(String, u32)>,
    pub accounts: Accounts,
    /// The browser-extension bridge (None when its port was busy).
    pub bridge: Option<auth::bridge::Bridge>,
    pub bridge_error: Option<String>,
    pub liked: HashSet<String>,
    pub downloads: HashMap<String, DownloadState>,
    pub scan_status: Option<String>,
    pub modules: Vec<ModuleEntry>,
    pub manifests: HashMap<String, Manifest>,
    /// Module tracks by the queue id they play under (`module:<n>`).
    pub module_tracks: HashMap<String, (ModuleEntry, ModuleTrack)>,
    pub plugins: Vec<LoadedPlugin>,
    pub plugin_errors: Vec<(String, String)>,
    /// Plugin tracks by the queue id they play under (`plugin:<plugin_id>:<provider>:<id>`).
    pub plugin_tracks: HashMap<String, (String, providers::plugins::PluginTrack)>,
    pub plugin_search_provider: Option<(String, String)>,
    pub plugin_search_results: Option<(String, Vec<providers::plugins::PluginTrack>)>,
    pub plugin_searching: bool,
    pub plugin_dl_provider: Option<(String, String)>,
    pub plugin_dl_quality: Option<String>,
    pub plugin_tab: PluginTab,
    pub plugin_downloaded: Vec<Track>,
    /// An extension's playlists: (extension id, [(provider id, playlist)]).
    pub plugin_playlists: Option<(String, Vec<(String, providers::plugins::PluginPlaylist)>)>,
    /// The extension playlist open on its page: (extension id, playlist, songs).
    pub plugin_playlist_open: Option<(String, providers::plugins::PluginPlaylist, Vec<providers::plugins::PluginTrack>)>,
    pub plugin_playlists_loading: bool,
    pub devices: Vec<String>,
    pub toasts: Vec<(bool, String)>,
    /// A newer release, offered bottom left.
    pub update: Option<UpdateOffer>,
    /// The notification-area icon (Windows).
    pub tray: Option<crate::tray::Tray>,
    pub window_ref: crate::tray::WindowRef,
    /// Media keys, the system media card and the taskbar preview's buttons.
    pub media_controls: crate::media_controls::MediaControls,
    /// Exit Anora was chosen: the window really closes.
    pub quitting: bool,
    /// The version "Later" was chosen for, not offered again this run.
    pub update_dismissed: Option<String>,
    pub last_presence_publish: u64,
    pub dialog: Option<crate::views::dialogs::DialogRequest>,
    pub playlist_sort: PlaylistSort,
    /// The sidebar's Anora playlists, read again whenever one changes.
    pub anora_playlists: Vec<storage::AnoraPlaylist>,
    /// The last year whose Wrapped was opened (the sidebar marks a newer one).
    pub wrapped_seen: Option<i32>,
    /// The Wrapped story being clicked through: (year, slide).
    pub wrapped_story: Option<(i32, usize)>,
    /// Stories watched to the end ("2026", or "2026-so-far" before December 1).
    pub wrapped_story_done: Vec<String>,
    /// The year whose sidebar entry was hidden.
    pub wrapped_hidden: Option<i32>,
    pub lyric_view: crate::views::lyrics::LyricView,
    pub fs: crate::views::full_screen::FullScreenMotion,
    pub cover: crate::views::cover::CoverZoom,
    /// The window's separately drawn parts (see `views::hosts`).
    pub hosts: Option<crate::views::hosts::Hosts>,
    /// Each shelf's sideways position, by shelf key.
    pub shelf_scroll: HashMap<SharedString, crate::views::shelf::ShelfMotion>,
    /// Set while drawing the page when something on it still moves.
    pub page_frames: bool,
    /// The colour the page under the current view is tinted with, and whether it is dark.
    pub page_tint: Option<(Hsla, bool)>,
    /// The page's content width, side gutter, and the window's width and height.
    pub page_layout: (f32, f32, f32, f32),
    /// Apple Music's artist art, by normalised name (None: Apple has none).
    pub apple_art: HashMap<String, Option<providers::apple::AppleArtistArt>>,
    /// Which side panel is showing and since when, for its slide-in.
    pub side_panel_shown: Option<(state::ui::SidePanel, Instant)>,
    /// The pill moving aside for the side panel: towards open?, from where (0..1), since when.
    pub pill_aside: (bool, f32, Instant),
    /// An Up Next row being dragged, and the row it would land on.
    pub queue_drag: Option<usize>,
    pub queue_drop: Option<usize>,
    /// A provider picked by hand for a track (video id → source id).
    pub lyric_picked: HashMap<String, String>,
    /// How each source answered for a track, for the picker (video id → source → state).
    pub lyric_source_states: Arc<parking_lot::Mutex<HashMap<String, HashMap<String, providers::lyrics::SourceState>>>>,
    /// When the engine's position was last read, to date it for the lyric clock.
    pub position_at: Instant,
    /// Bumped on every seek and track load: the lyric clock jumps instead of gliding.
    pub seek_epoch: u64,
    /// A seek the engine hasn't reported landing yet: where to, and when.
    pub pending_seek: Option<(f64, Instant)>,
    pub pulses: crate::views::transport::Pulses,
    pub volume_open: bool,
    pub full_screen_opened: std::time::Instant,
    /// Bumped whenever the volume level opens or closes, to replay its slide.
    pub volume_version: u32,
    /// Hover state of the seek and volume lines, eased in and out.
    pub hovers: HashMap<&'static str, (bool, std::time::Instant)>,
    /// Middle-click scrolling in progress.
    pub autoscroll: Option<crate::autoscroll::AutoScroll>,
    /// A song being dragged towards Up Next, the gap it would land in, what
    /// the panel measured, and the song that just landed (for its slide-in).
    pub song_drag: Option<crate::song_drag::SongDrag>,
    pub queue_gap: crate::song_drag::QueueGap,
    pub queue_layout: crate::song_drag::QueueLayoutCell,
    /// Up Next's scroll position: only the rows in view are drawn.
    pub queue_scroll: ScrollHandle,
    pub queue_inserted: Option<(String, std::time::Instant)>,
    /// The click that ends a drag isn't a click on the row.
    pub drag_swallow_click: bool,
    /// The pages' scroll bar (see `views::scrollbar`).
    pub page_bar: crate::views::scrollbar::PageBar,
    volume_hovered: bool,
    _subs: Vec<Subscription>,
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn page_key(route: &Route, scope: &Scope) -> String {
    match route {
        Route::Search { query } if !query.is_empty() => format!("{route:?}{scope:?}"),
        _ => format!("{route:?}"),
    }
}

impl Anora {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Context menus and popovers a size up from gpui-component's default.
        window.set_deferred_rem_scale(1.15);
        let dir = storage::data_dir();
        let store = SettingsStore::new(&dir);
        let mut settings = store.load();
        // ANORA_DEV_CLOSE_TO_TRAY=1: the tray behaviour on for a test run (not saved).
        if std::env::var_os("ANORA_DEV_CLOSE_TO_TRAY").is_some() {
            settings.desktop.close_to_tray = true;
        }
        // ANORA_DEV_ZOOM=1.5: a zoom for screenshots, not saved.
        let dev_zoom = std::env::var("ANORA_DEV_ZOOM").ok().and_then(|z| z.parse::<f32>().ok());
        window.set_zoom(dev_zoom.unwrap_or(settings.appearance.zoom()));
        let db = Arc::new(Database::open(&dir.join("library.db")).unwrap_or_else(|e| {
            log::error!("library database: {e:#}; using a temporary one");
            Database::in_memory().expect("in-memory database")
        }));
        // Paths saved while the files were in a Sonora folder follow them to Anora's.
        storage::default_download_dir();
        for (old, new) in storage::moved_folders() {
            if let Err(e) = db.move_paths(&old, &new) {
                log::warn!("couldn't update paths under {}: {e:#}", old.display());
            }
            let before = settings.clone();
            let fix = |p: &mut String| {
                if let Some(moved) = storage::moved_path(p, &old, &new) {
                    *p = moved;
                }
            };
            settings.plugins.plugin_paths.iter_mut().for_each(fix);
            settings.plugins.config_dirs.values_mut().for_each(fix);
            settings.library.folders.iter_mut().for_each(fix);
            settings.downloads.folder.iter_mut().for_each(fix);
            if settings != before {
                let _ = store.save(&settings);
            }
        }
        let yt = Arc::new(YouTube::new(&settings.content.language, &settings.content.region));

        let (engine, engine_error) = match Engine::new(settings.playback.output_device.clone()) {
            Ok(e) => (Some(Arc::new(e)), None),
            Err(e) => (None, Some(format!("{e:#}"))),
        };

        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("Artists, Songs, Lyrics, and More"));
        let mut subs = vec![cx.subscribe_in(&search_input, window, Self::on_search_input)];

        let mut fields = HashMap::new();
        for (key, placeholder) in [
            ("library_folder", "Add a folder path, e.g. C:\\Users\\you\\Music"),
            ("download_folder", "Download folder"),
            ("plugin_file", "Path to an extension (.anp)"),
            ("plugin_search", "Search with selected plugin provider…"),
            ("plugin_grant", "Paste verification grant or callback URL"),
            ("module_url", "Module URL"),
            ("cookie", "Cookie header from a signed-in music.youtube.com tab"),
            ("listenbrainz", "ListenBrainz user token"),
            ("lastfm_key", "Last.fm API key"),
            ("lastfm_secret", "Last.fm shared secret"),
            ("spicy_key", "Spicy Lyrics developer key"),
            ("spotify_client", "Spotify app client ID"),
            ("google_client_id", "Google OAuth client ID (TV & limited input)"),
            ("google_client_secret", "Google OAuth client secret"),
            ("language", "Language, e.g. en"),
            ("region", "Region, e.g. US"),
            ("sleep_custom", "Minutes (5–240)"),
            ("anora_playlist_name", "Playlist name"),
            ("edit_title", "Title"),
            ("edit_artist", "Artist"),
            ("edit_album", "Album (blank for none)"),
            ("youtube_search", "Search all of YouTube"),
            ("list_search", "Search songs"),
            ("playlist_search", "Search playlists"),
            ("settings_search", "Search settings"),
        ] {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            if key == "plugin_search" {
                subs.push(cx.subscribe_in(&input, window, move |this: &mut Anora, _, ev: &InputEvent, _, cx| {
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        this.search_plugin(cx);
                    }
                }));
            }
            if key == "youtube_search" {
                subs.push(cx.subscribe_in(&input, window, |this: &mut Anora, input, ev: &InputEvent, _, cx| {
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        let query = input.read(cx).value().trim().to_string();
                        this.navigate(Route::YouTube { query }, cx);
                    }
                }));
            }
            if key == "list_search" || key == "settings_search" || key == "playlist_search" {
                // The list filters as you type.
                let list = key == "list_search";
                subs.push(cx.subscribe_in(&input, window, move |this: &mut Anora, input, ev: &InputEvent, window, cx| {
                    match ev {
                        InputEvent::Change => cx.notify(),
                        // A click elsewhere folds an empty list search away; one
                        // with words in it stays, so its filter isn't lost.
                        InputEvent::Blur if list && this.list_search_for.is_some() && input.read(cx).value().trim().is_empty() => {
                            this.close_list_search(window, cx);
                        }
                        _ => {}
                    }
                }));
            }
            fields.insert(key, input);
        }
        let _ = &mut subs;

        let palette = Palette::for_mode(resolve_dark(&settings.appearance.theme, window));
        let mut player = PlayerState::default();
        player.shuffle = settings.playback.shuffle;
        player.repeat = settings.playback.repeat;
        player.autoplay = settings.playback.autoplay;

        let modules: Vec<ModuleEntry> = storage::Secrets.get_json("modules").unwrap_or_default();

        let anora_playlists = db.anora_playlists().unwrap_or_default();
        let playlist_sort: PlaylistSort = db.session_get("playlist_sort").unwrap_or_default();
        let wrapped_seen: Option<i32> = db.session_get("wrapped_seen");
        let wrapped_story_done: Vec<String> = db.session_get("wrapped_story_done").unwrap_or_default();
        let wrapped_hidden: Option<i32> = db.session_get("wrapped_hidden");
        let mut app = Self {
            focus: cx.focus_handle(),
            settings,
            store,
            db,
            yt,
            engine,
            engine_error,
            player,
            snapshot: Snapshot::default(),
            history: History::default(),
            pages: HashMap::new(),
            scope: Scope::All,
            art: ArtCache::default(),
            palette,
            side_panel: None,
            full_screen: None,
            nerd_stats_open: false,
            onboarding: None,
            list_search_for: None,
            list_search_opened: 0,
            private_session: false,
            search_input,
            suggestions: None,
            suggest_seq: 0,
            fields,
            drag: None,
            knob_bounds: Rc::new(RefCell::new(HashMap::new())),
            page_scroll: ScrollHandle::new(),
            list_tops: HashMap::new(),
            sleep: SleepTimer::default(),
            scrobble: ScrobbleClock::default(),
            scrobble_track: None,
            playhead_drawn: (u64::MAX, 0),
            scrobble_paused_at: None,
            display_scale: 1.0,
            presence: None,
            presence_sent: None,
            local_covers: HashMap::new(),
            lyrics: HashMap::new(),
            stats: None,
            load_seq: 0,
            prepared_next: None,
            late_prepared: None,
            stream_retry: None,
            accounts: Accounts::default(),
            bridge: None,
            bridge_error: None,
            liked: HashSet::new(),
            downloads: HashMap::new(),
            scan_status: None,
            modules,
            manifests: HashMap::new(),
            module_tracks: HashMap::new(),
            plugins: Vec::new(),
            plugin_errors: Vec::new(),
            plugin_tracks: HashMap::new(),
            plugin_search_provider: None,
            plugin_search_results: None,
            plugin_searching: false,
            plugin_dl_provider: None,
            plugin_dl_quality: None,
            plugin_tab: PluginTab::Providers,
            plugin_downloaded: Vec::new(),
            plugin_playlists: None,
            plugin_playlist_open: None,
            plugin_playlists_loading: false,
            devices: audio::output_devices(),
            toasts: Vec::new(),
            update: None,
            update_dismissed: None,
            hovers: HashMap::new(),
            autoscroll: None,
            song_drag: None,
            queue_gap: Default::default(),
            queue_layout: Default::default(),
            queue_scroll: ScrollHandle::new(),
            queue_inserted: None,
            drag_swallow_click: false,
            page_bar: Default::default(),
            tray: None,
            window_ref: crate::tray::WindowRef::of(window),
            media_controls: crate::media_controls::MediaControls::install(crate::tray::WindowRef::of(window)),
            quitting: false,
            last_presence_publish: 0,
            dialog: None,
            playlist_sort,
            anora_playlists,
            wrapped_seen,
            wrapped_story: None,
            wrapped_story_done,
            wrapped_hidden,
            lyric_view: Default::default(),
            fs: Default::default(),
            cover: Default::default(),
            hosts: None,
            shelf_scroll: HashMap::new(),
            page_frames: false,
            page_tint: None,
            page_layout: (900.0, 40.0, 1280.0, 800.0),
            apple_art: HashMap::new(),
            side_panel_shown: None,
            pill_aside: (false, 0.0, Instant::now()),
            queue_drag: None,
            queue_drop: None,
            lyric_picked: HashMap::new(),
            lyric_source_states: Default::default(),
            position_at: Instant::now(),
            seek_epoch: 0,
            pending_seek: None,
            pulses: Default::default(),
            volume_open: false,
            full_screen_opened: std::time::Instant::now(),
            volume_version: 0,
            volume_hovered: false,
            _subs: subs,
        };
        theme::apply(&app.palette, Some(window), cx);
        app.apply_engine_settings();
        if !app.settings.onboarded && std::env::var_os("ANORA_SHOWCASE_NAME").is_none() {
            app.onboarding = Some(0);
        }
        // Development aid: `ANORA_DEV_ONBOARDING=<step>` opens the guide at that step.
        if let Some(step) = std::env::var("ANORA_DEV_ONBOARDING").ok().and_then(|v| v.parse().ok()) {
            app.onboarding = Some(step);
        }
        app.restore_session();
        if let Some(year) = storage::wrapped::season(storage::now_secs()).filter(|y| app.wrapped_seen < Some(*y) && app.wrapped_hidden != Some(*y)) {
            app.toast(format!("Your {year} Wrapped is ready: open it from the sidebar"));
        }
        app.start_bridge();
        app.load_favourites(cx);
        app.connect_accounts(cx);
        app.load_plugins(cx);
        // `ANORA_DEV_ROUTE=spotify:<playlist id>` opens that Spotify playlist.
        // Then, every 2 s, scrolls the page down by a screen, to watch long lists.
        if let Some(id) = std::env::var("ANORA_DEV_ROUTE").ok().and_then(|r| r.strip_prefix("spotify:").map(String::from)) {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
                let _ = this.update(cx, |this, cx| this.navigate(Route::SpotifyPlaylist { id }, cx));
                for _ in 0..20 {
                    cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
                    let alive = this.update(cx, |this, cx| {
                        let y = this.page_scroll.offset().y - this.page_scroll.bounds().size.height;
                        this.page_scroll.set_offset(point(px(0.0), y));
                        cx.notify();
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        // `ANORA_DEV_ROUTE=local` opens Local music; with
        // `ANORA_DEV_LIST_SEARCH=<words>` its search opens a second later and
        // the words are typed a second after that (for screenshots).
        if std::env::var("ANORA_DEV_ROUTE").as_deref() == Ok("library-settings") {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
                let _ = this.update(cx, |this, cx| this.navigate(Route::SettingsPage { section: SettingsSection::Library }, cx));
            })
            .detach();
        }
        // `ANORA_DEV_ROUTE=wrapped:<year>` opens that year's Wrapped.
        if let Some(year) = std::env::var("ANORA_DEV_ROUTE").ok().and_then(|r| r.strip_prefix("wrapped:")?.parse::<i32>().ok()) {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
                let _ = this.update(cx, |this, cx| this.navigate(Route::Wrapped { year }, cx));
            })
            .detach();
        }
        // `ANORA_DEV_ROUTE=settings-search` + `ANORA_DEV_SETTINGS_SEARCH=<words>`.
        if std::env::var("ANORA_DEV_ROUTE").as_deref() == Ok("settings-search") {
            let words = std::env::var("ANORA_DEV_SETTINGS_SEARCH").unwrap_or_default();
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.navigate(Route::Settings, cx);
                    if let Some(f) = this.fields.get("settings_search") {
                        f.update(cx, |s, cx| s.set_value(words, window, cx));
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        if std::env::var("ANORA_DEV_ROUTE").as_deref() == Ok("local") {
            let words = std::env::var("ANORA_DEV_LIST_SEARCH").ok();
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
                let _ = this.update(cx, |this, cx| this.navigate(Route::Library { section: LibrarySection::Local }, cx));
                let Some(words) = words else { return };
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                let _ = this.update_in(cx, |this, window, cx| this.open_list_search(window, cx));
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if let Some(f) = this.fields.get("list_search") {
                        f.update(cx, |s, cx| s.set_value(words, window, cx));
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        // Development aid: `ANORA_DEV_PLAYER=1` opens the player and starts
        // the restored track, to watch its motion without clicking;
        // `ANORA_DEV_PLAYER=pill` only starts it; `ANORA_DEV_PLAYER=silent`
        // opens the player and plays the track muted from its middle (for
        // screenshots).
        if let Some(dev) = std::env::var_os("ANORA_DEV_PLAYER") {
            let full = dev != "pill";
            let silent = dev == "silent";
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
                let _ = this.update(cx, |this, cx| {
                    this.play_pause(cx);
                    if full {
                        this.open_full_screen(cx);
                    }
                });
                if silent {
                    cx.background_executor().timer(std::time::Duration::from_secs(4)).await;
                    let _ = this.update(cx, |this, cx| {
                        let middle = this.duration() * 0.45;
                        this.seek(middle, cx);
                    });
                }
            })
            .detach();
        }
        providers::lyrics::providers::set_spicy_lyrics_key(storage::Secrets.get(crate::services::KEY_SPICY_LYRICS));
        app.connect_modules(cx);
        app.sync_presence_worker();
        // Covers whose cached image is gone (the cache moved, or was cleared)
        // are read from their files again, even with scanning on start off.
        let covers_gone = || {
            app.db.local_tracks().unwrap_or_default().iter().any(|t| t.artwork.as_ref().is_some_and(|a| !std::path::Path::new(a).exists()))
        };
        // The full-size covers kept before 1.5.1 go (moved aside at once, deleted
        // in the background: it can be gigabytes); the scan makes small ones.
        let old_covers = storage::cache_dir().join("artwork");
        let doomed = storage::cache_dir().join("artwork-old");
        if old_covers.is_dir() && std::fs::rename(&old_covers, &doomed).is_ok() || doomed.is_dir() {
            std::thread::spawn(move || std::fs::remove_dir_all(doomed));
        }
        if (!app.settings.library.folders.is_empty() && app.settings.library.scan_on_start) || covers_gone() {
            app.scan_library(cx);
        }
        app.ensure_page(cx);
        app.start_ticker(cx);
        // Warm up the anonymous player visitor id and TLS pool off the UI thread
        // so the first song played doesn't wait ~0.7–1.1 s on `/visitor_id`.
        let yt = app.yt.clone();
        app.bg(cx, move || {
            let _ = yt.prewarm_player_visitor();
        }, |_, _, _| {});
        app.start_update_checks(cx);
        app.start_tray(window, cx);
        window.focus(&app.focus, cx);
        app
    }

    // ---- settings ------------------------------------------------------------------

    pub fn update_settings(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Settings)) {
        let before_locale = (self.settings.content.language.clone(), self.settings.content.region.clone());
        edit(&mut self.settings);
        if let Err(e) = self.store.save(&self.settings) {
            self.toast_error(format!("Couldn't save settings: {e:#}"));
        }
        self.apply_engine_settings();
        self.sync_presence_worker();
        self.player.autoplay = self.settings.playback.autoplay;
        let locale = (self.settings.content.language.clone(), self.settings.content.region.clone());
        if before_locale != locale {
            self.yt.set_locale(&locale.0, &locale.1);
            self.pages.clear();
            self.ensure_page(cx);
        }
        self.presence_sent = None;
        cx.notify();
    }

    pub fn apply_engine_settings(&self) {
        let Some(engine) = &self.engine else { return };
        let p = &self.settings.playback;
        // `ANORA_DEV_PLAYER=silent` keeps the engine muted, without saving it.
        let muted = std::env::var_os("ANORA_DEV_PLAYER").is_some_and(|v| v == "silent");
        engine.set_volume(if muted { 0.0 } else { p.output_gain() });
        engine.set_dsp(audio::Dsp { speed: p.speed, keep_pitch: p.keep_pitch, skip_silence: p.skip_silence, normalize: p.normalize });
        engine.set_transition(if p.automix {
            audio::Transition::Automix { bars: p.automix_bars, fallback_sec: if p.crossfade_sec > 0.0 { p.crossfade_sec } else { 6.0 } }
        } else if p.crossfade_sec > 0.0 {
            audio::Transition::Crossfade(p.crossfade_sec)
        } else {
            audio::Transition::Gapless
        });
        let eq = &p.equalizer;
        engine.set_equalizer(eq.enabled, &state::EQ_BANDS_HZ, &eq.bands_db, eq.preamp_db);
    }

    // ---- toasts --------------------------------------------------------------------

    /// Ctrl +/−/0: `dir` 1 zooms in a step, -1 out, 0 back to 100 %.
    pub fn zoom(&mut self, dir: i32, window: &mut Window, cx: &mut Context<Self>) {
        let percent = if dir == 0 { 100 } else { self.settings.appearance.zoom_step(dir) };
        self.update_settings(cx, |s| s.appearance.zoom_percent = percent);
        window.set_zoom(percent as f32 / 100.0);
        self.toast(format!("Zoom {percent} %"));
        cx.notify();
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        self.toasts.push((false, text.into()));
    }

    pub fn toast_error(&mut self, text: impl Into<String>) {
        let text = text.into();
        log::warn!("{text}");
        self.toasts.push((true, text));
    }

    pub fn flush_toasts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (error, text) in self.toasts.drain(..) {
            let note = if error { Notification::error(text) } else { Notification::info(text) };
            window.push_notification(note, cx);
        }
    }

    // ---- eased hovers -----------------------------------------------------------------

    pub fn set_hover(&mut self, id: &'static str, on: bool, cx: &mut Context<Self>) {
        // Starting from where an unfinished change had got to.
        let t = self.hover_progress(id);
        let back = std::time::Duration::from_secs_f32(HOVER_SECS * if on { t } else { 1.0 - t });
        self.hovers.insert(id, (on, std::time::Instant::now() - back));
        cx.notify();
    }

    fn hover_progress(&self, id: &'static str) -> f32 {
        match self.hovers.get(id) {
            Some((on, at)) => {
                let f = (at.elapsed().as_secs_f32() / HOVER_SECS).min(1.0);
                if *on { f } else { 1.0 - f }
            }
            None => 0.0,
        }
    }

    /// 0 (resting) to 1 (hovered), eased like the web's `ease-in`
    /// transitions; asks for frames while it moves.
    pub fn hover_t(&self, id: &'static str, held: bool, window: &mut Window) -> f32 {
        if held {
            return 1.0;
        }
        let t = self.hover_progress(id);
        if t > 0.0 && t < 1.0 {
            window.request_animation_frame();
        }
        crate::motion::Curve::Ease.apply(t)
    }

    // ---- tray -------------------------------------------------------------------------

    fn start_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match crate::tray::Tray::new(&self.tray_state()) {
            Ok(t) => self.tray = Some(t),
            Err(e) => log::info!("tray icon: {e:#}"),
        }
        // Closing (the title bar's ×, Alt+F4) hides to the tray when that's on.
        let app = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            app.update(cx, |this, cx| {
                if this.quitting || this.tray.is_none() || !this.settings.desktop.close_to_tray {
                    return true;
                }
                this.window_ref.hide();
                cx.notify();
                false
            })
            .unwrap_or(true)
        });
        if self.tray.is_some() && self.settings.desktop.close_to_tray && self.settings.desktop.start_minimized {
            let w = self.window_ref;
            cx.spawn(async move |_, cx| {
                cx.background_executor().timer(Duration::from_millis(300)).await;
                w.hide();
            })
            .detach();
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(120)).await;
            if this.update(cx, |this, cx| this.poll_tray(cx)).is_err() {
                return;
            }
        })
        .detach();
    }

    fn tray_state(&self) -> crate::tray::TrayState {
        let current = self.player.current().map(|e| &e.track);
        crate::tray::TrayState {
            now_playing: current.map(|t| format!("{} — {}", t.title, t.artist_line())),
            playing: self.is_playing(),
            has_track: current.is_some(),
            private_session: self.private_session,
            discord: self.settings.discord.enabled,
            close_to_tray: self.settings.desktop.close_to_tray,
        }
    }

    fn poll_tray(&mut self, cx: &mut Context<Self>) {
        use crate::tray::TrayAction;
        let Some(tray) = self.tray.as_ref() else { return };
        for action in tray.actions() {
            match action {
                TrayAction::Show => self.window_ref.show(),
                TrayAction::PlayPause => self.play_pause(cx),
                TrayAction::Next => self.next(cx),
                TrayAction::Previous => self.previous(cx),
                TrayAction::PrivateSession => {
                    let on = !self.private_session;
                    self.set_private_session(on, cx);
                }
                TrayAction::Discord => self.update_settings(cx, |s| s.discord.enabled = !s.discord.enabled),
                TrayAction::CloseToTray => self.update_settings(cx, |s| s.desktop.close_to_tray = !s.desktop.close_to_tray),
                TrayAction::Settings => {
                    self.window_ref.show();
                    self.navigate(Route::SettingsPage { section: state::ui::SettingsSection::Desktop }, cx);
                }
                TrayAction::Exit => {
                    self.quitting = true;
                    cx.quit();
                    return;
                }
            }
            cx.notify();
        }
        let state = self.tray_state();
        if let Some(t) = self.tray.as_mut() {
            t.sync(&state);
        }
    }

    // ---- updates ----------------------------------------------------------------------

    /// Looks for a newer release a little after start and every six hours.
    fn start_update_checks(&self, cx: &mut Context<Self>) {
        // ANORA_DEV_UPDATE=1.2.3: shows the offer for screenshots (it can't install).
        if let Ok(v) = std::env::var("ANORA_DEV_UPDATE") {
            self.offer_update_later(v, cx);
            return;
        }
        if !crate::updater::installed() {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(8)).await;
            // The check at start may install (when automatic updates are on);
            // the ones while Anora is open only announce what they find.
            let mut at_start = true;
            loop {
                let found = cx.background_executor().spawn(async { crate::updater::check() }).await;
                let installed = this.update(cx, |this, cx| {
                    match found {
                        Ok(Some(r)) => {
                            let dismissed = this.update_dismissed.as_deref() == Some(r.version.as_str());
                            if this.update.is_none() && !dismissed {
                                log::info!("update {} available", r.version);
                                this.update = Some(UpdateOffer { release: r, state: UpdateState::Offered });
                                cx.notify();
                            }
                        }
                        Ok(None) => {}
                        Err(e) => log::info!("update check: {e:#}"),
                    }
                    let offered = this.update.as_ref().is_some_and(|u| matches!(u.state, UpdateState::Offered));
                    if at_start && offered && !this.settings.desktop.manual_updates && !this.is_playing() {
                        this.start_update(cx);
                        return true;
                    }
                    false
                });
                // Installing (Anora quits for it), or Anora closed.
                if !matches!(installed, Ok(false)) {
                    return;
                }
                at_start = false;
                cx.background_executor().timer(Duration::from_secs(30 * 60)).await;
            }
        })
        .detach();
    }

    fn offer_update_later(&self, version: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = this.update(cx, |this, cx| {
                let release = crate::updater::Release {
                    version,
                    installer_url: String::new(),
                    installer_name: String::new(),
                    size: 0,
                    sha256: None,
                    page_url: "https://github.com/skidium/Anora/releases".into(),
                };
                this.update = Some(UpdateOffer { release, state: UpdateState::Offered });
                cx.notify();
            });
        })
        .detach();
    }

    /// "Later": hidden until Anora starts again.
    pub fn dismiss_update(&mut self, cx: &mut Context<Self>) {
        if let Some(u) = self.update.take() {
            self.update_dismissed = Some(u.release.version);
        }
        cx.notify();
    }

    /// "Update": download, check, run the installer, quit.
    pub fn start_update(&mut self, cx: &mut Context<Self>) {
        let Some(u) = self.update.as_mut() else { return };
        if matches!(u.state, UpdateState::Downloading(_) | UpdateState::Installing) {
            return;
        }
        if u.release.installer_url.is_empty() {
            u.state = UpdateState::Failed("This is a preview of the update notice; there's nothing to install.".into());
            cx.notify();
            return;
        }
        u.state = UpdateState::Downloading(0.0);
        let release = u.release.clone();
        let progress = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let job = {
                let progress = progress.clone();
                cx.background_executor().spawn(async move { crate::updater::download(&release, &progress) })
            };
            let mut job = std::pin::pin!(job);
            let result = loop {
                let tick = cx.background_executor().timer(Duration::from_millis(120));
                match futures_lite_select(&mut job, tick).await {
                    Some(r) => break r,
                    None => {
                        let f = progress.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1000.0;
                        let _ = this.update(cx, |this, cx| {
                            if let Some(u) = this.update.as_mut() {
                                u.state = UpdateState::Downloading(f);
                                cx.notify();
                            }
                        });
                    }
                }
            };
            let _ = this.update(cx, |this, cx| {
                let outcome = result.and_then(|path| crate::updater::install(&path));
                let Some(u) = this.update.as_mut() else { return };
                match outcome {
                    Ok(()) => {
                        log::info!("installing update {}", u.release.version);
                        u.state = UpdateState::Installing;
                        cx.notify();
                        // The installer closes running copies too; leaving now spares it the wait.
                        cx.spawn(async move |_, cx| {
                            cx.background_executor().timer(Duration::from_millis(600)).await;
                            let _ = cx.update(|cx| cx.quit());
                        })
                        .detach();
                    }
                    Err(e) => {
                        log::warn!("update failed: {e:#}");
                        u.state = UpdateState::Failed(format!("Couldn't update: {e:#}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    // ---- background work -------------------------------------------------------------

    /// Runs blocking work (network, disk) off the UI thread, then `done` on it.
    pub fn bg<T: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            let out = cx.background_executor().spawn(async move { work() }).await;
            let _ = this.update(cx, |this, cx| {
                done(this, out, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn start_ticker(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    // ---- artwork ---------------------------------------------------------------------

    /// The decoded artwork for `url`, starting a fetch the first time it is asked for.
    /// Artwork for drawing at most `width` logical pixels across: decoded no
    /// larger than that at the display's scale, to keep memory down. `None`
    /// until it has loaded.
    pub fn artwork(&mut self, url: &str, width: f32, cx: &mut Context<Self>) -> Option<crate::art::Decoded> {
        if url.is_empty() {
            return None;
        }
        let max_px = crate::art::size_step((width * self.display_scale.max(1.0)).ceil() as u32);
        let key = crate::art::ArtCache::key(url, max_px);
        if let Some(d) = self.art.get(&key) {
            return Some(d);
        }
        if self.art.claim(&key) {
            let u = url.to_string();
            self.bg(cx, move || crate::art::load(&u, max_px), move |this, decoded, cx| {
                for image in this.art.finish(&key, decoded) {
                    cx.drop_image(image, None);
                }
            });
        }
        None
    }

    // ---- navigation ------------------------------------------------------------------

    pub fn route(&self) -> &Route {
        self.history.current()
    }

    pub fn navigate(&mut self, route: Route, cx: &mut Context<Self>) {
        self.close_suggestions();
        if &route == self.route() {
            self.page_scroll.set_offset(point(px(0.0), px(0.0)));
            return;
        }
        self.history.remember_scroll(f32::from(-self.page_scroll.offset().y));
        self.history.push(route);
        self.full_screen = None;
        self.fs.closing = None;
        self.page_scroll.set_offset(point(px(0.0), px(0.0)));
        self.ensure_page(cx);
        cx.notify();
    }

    /// The settings cog again: back to the last page that wasn't settings.
    pub fn leave_settings(&mut self, cx: &mut Context<Self>) {
        let target = self.history.last_matching(|r| !r.is_settings()).unwrap_or(Route::Home);
        self.navigate(target, cx);
    }

    /// Where the search page's field starts, for the suggestions under it.
    pub fn search_field_left(&self, window: &Window) -> Pixels {
        let width = window.viewport_size().width;
        let panel = if self.side_panel.is_some() && self.full_screen.is_none() { px(crate::theme::size::SIDE_PANEL) } else { px(0.0) };
        let gutter = if width > px(1000.0) { crate::theme::size::GUTTER } else { crate::theme::size::GUTTER_NARROW };
        let nav = px(crate::theme::size::NAV_WIDTH);
        let inner = (width - nav - panel - px(gutter * 2.0)).max(px(0.0));
        let field = inner.min(px(492.0));
        nav + px(gutter) + (inner - field) / 2.0
    }

    /// Reveals the volume level (hovering the speaker, scrolling, keys).
    pub fn open_volume(&mut self, cx: &mut Context<Self>) {
        if !self.volume_open {
            self.volume_open = true;
            self.volume_version += 1;
            cx.notify();
        }
    }

    /// A wheel over the speaker or its level: 5% a notch, revealing the level.
    pub fn scroll_volume(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let dy = f32::from(ev.delta.pixel_delta(px(16.0)).y);
        let v = self.settings.playback.volume + if dy > 0.0 { 0.05 } else { -0.05 };
        self.set_volume(v.clamp(0.0, 1.0), cx);
        self.open_volume(cx);
    }

    /// The pointer entering or leaving the pill's actions: leaving closes the
    /// level after a moment's grace (web `VOLUME_LEAVE_GRACE_MS`, 450ms).
    pub fn hover_volume_group(&mut self, hovered: bool, cx: &mut Context<Self>) {
        self.volume_hovered = hovered;
        if hovered || !self.volume_open {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(450)).await;
            let _ = this.update(cx, |this, cx| {
                if !this.volume_hovered && this.volume_open && !matches!(this.drag, Some((Knob::Volume | Knob::FullVolume, _))) {
                    this.volume_open = false;
                    this.volume_version += 1;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn open_full_screen(&mut self, cx: &mut Context<Self>) {
        if self.player.now_playing.is_some() {
            if self.full_screen.is_some() && self.fs.closing.is_none() {
                return;
            }
            self.fs.closing = None;
            self.fs.close_from = None;
            self.full_screen = Some(state::ui::FullScreenPanel::Lyrics);
            self.full_screen_opened = std::time::Instant::now();
            if let Some(t) = self.player.current().map(|e| e.track.clone()) {
                self.fetch_lyrics(&t, cx);
            }
            cx.notify();
        }
    }

    /// The query of the last search, so Search returns to it.
    pub fn last_search(&self) -> String {
        match self.history.last_matching(|r| matches!(r, Route::Search { .. })) {
            Some(Route::Search { query }) => query,
            _ => String::new(),
        }
    }

    /// The account's playlists for the sidebar, loading them once.
    pub fn sidebar_playlists(&mut self, cx: &mut Context<Self>) -> Vec<(String, String)> {
        let route = Route::Library { section: LibrarySection::Playlists };
        let key = page_key(&route, &self.scope);
        if !self.pages.contains_key(&key) {
            self.load_route(route, cx);
        }
        self.cached_sidebar_playlists()
    }

    /// Already-loaded sidebar playlists in their displayed order (read-only).
    pub fn cached_sidebar_playlists(&self) -> Vec<(String, String)> {
        let key = page_key(&Route::Library { section: LibrarySection::Playlists }, &self.scope);
        match self.pages.get(&key) {
            Some(Page::Browse(b)) => b
                .shelves
                .iter()
                .flat_map(|s| s.items.iter())
                .chain(b.grid.iter())
                .filter(|i| i.kind == model::ItemKind::Playlist && i.id != "LM" && !i.id.is_empty())
                .map(|i| (i.id.clone(), i.title.clone()))
                .collect(),
            _ => Vec::new(),
        }
    }

    pub fn toggle_playlist_sort(&mut self, cx: &mut Context<Self>) {
        self.playlist_sort = self.playlist_sort.toggled();
        let _ = self.db.session_put("playlist_sort", &self.playlist_sort);
        cx.notify();
    }

    /// The Spotify playlists for the sidebar, loading them once.
    pub fn sidebar_spotify_playlists(&mut self, cx: &mut Context<Self>) -> Vec<(String, String)> {
        let key = page_key(&Route::Spotify, &self.scope);
        if !self.pages.contains_key(&key) {
            self.pages.insert(key.clone(), Page::Loading);
            self.load_spotify_home(cx);
        }
        match self.pages.get(&key) {
            Some(Page::SpotifyHome(list)) => list.iter().map(|p| (p.id.clone(), p.name.clone())).collect(),
            _ => Vec::new(),
        }
    }

    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        self.close_suggestions();
        if self.history.back() {
            self.ensure_page(cx);
            self.page_scroll.set_offset(point(px(0.0), px(-self.history.scroll())));
            cx.notify();
        }
    }

    pub fn go_forward(&mut self, cx: &mut Context<Self>) {
        self.close_suggestions();
        if self.history.forward() {
            self.ensure_page(cx);
            self.page_scroll.set_offset(point(px(0.0), px(-self.history.scroll())));
            cx.notify();
        }
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let key = page_key(self.route(), &self.scope);
        self.pages.remove(&key);
        self.ensure_page(cx);
        cx.notify();
    }

    /// Loads what the current route shows, unless it is cached.
    pub fn ensure_page(&mut self, cx: &mut Context<Self>) {
        let route = self.route().clone();
        self.load_route(route, cx);
    }

    /// Loads what `route` shows into the page cache, unless it is cached.
    pub fn load_route(&mut self, route: Route, cx: &mut Context<Self>) {
        let key = page_key(&route, &self.scope);
        // A page that failed is asked for again when it's next opened, instead of staying broken.
        let cached = self.pages.get(&key).is_some_and(|p| !matches!(p, Page::Failed(_)));
        if matches!(route, Route::Settings | Route::SettingsPage { .. } | Route::Debug | Route::Extension { .. }) || cached {
            return;
        }
        self.pages.insert(key.clone(), Page::Loading);
        let yt = self.yt.clone();
        let db = self.db.clone();
        let finish = move |this: &mut Self, page: anyhow::Result<Page>, _: &mut Context<Self>| {
            this.pages.insert(key, page.unwrap_or_else(|e| Page::Failed(format!("{e:#}"))));
        };
        match route {
            Route::Home => self.bg(cx, move || yt.home().map(|home| Page::Home(crate::showcase::home(&yt, home))), finish),
            Route::New => self.bg(cx, move || yt.new_releases().map(Page::Browse), finish),
            Route::Search { query } if query.is_empty() => self.bg(cx, move || yt.moods_and_genres().map(Page::Categories), finish),
            Route::Search { query } => match self.scope.clone() {
                Scope::Module(url) => {
                    let entry = self.modules.iter().find(|m| m.url == url).cloned();
                    self.bg(
                        cx,
                        move || {
                            let entry = entry.ok_or_else(|| anyhow::anyhow!("That module was removed"))?;
                            let tracks = providers::modules::Module::connect(entry)?.search(&query)?;
                            Ok(Page::ModuleSearch(tracks))
                        },
                        finish,
                    )
                }
                Scope::Plugin(plugin_id, provider_id) => {
                    let rt = self
                        .plugins
                        .iter()
                        .find(|p| p.manifest.id == plugin_id)
                        .map(|p| p.runtime.clone());
                    self.bg(
                        cx,
                        move || {
                            let rt = rt.ok_or_else(|| anyhow::anyhow!("Plugin is not loaded"))?;
                            let tracks = rt.search(&provider_id, &query, 25)?;
                            Ok(Page::PluginSearch { plugin_id, tracks })
                        },
                        finish,
                    )
                }
                scope => {
                    let filter = scope.filter();
                    self.bg(cx, move || yt.search(&query, filter).map(Page::Search), finish)
                }
            },
            Route::Album { id } => self.bg(cx, move || yt.album(&id).map(Page::Album), finish),
            Route::Artist { id } => self.bg(cx, move || yt.artist(&id).map(Page::Artist), finish),
            Route::Playlist { id } => self.bg(cx, move || yt.playlist(&id).map(Page::Playlist), finish),
            Route::Browse { id, params } => self.bg(cx, move || yt.browse_page(&id, params.as_deref()).map(Page::Browse), finish),
            Route::Library { section } => match section {
                LibrarySection::Local => {
                    let order = self.settings.library.local_sort;
                    self.bg(
                        cx,
                        move || {
                            let mut files: Vec<_> = db.local_tracks()?.into_iter().filter(|t| t.source_id.is_none()).collect();
                            storage::sort_local(&mut files, order);
                            Ok(Page::Tracks { title: "Local Files".into(), tracks: files.iter().map(|t| t.to_track()).collect() })
                        },
                        finish,
                    )
                }
                LibrarySection::Downloads => self.bg(
                    cx,
                    move || Ok(Page::Tracks { title: "Downloads".into(), tracks: db.downloads()?.iter().map(|t| t.to_track()).collect() }),
                    finish,
                ),
                LibrarySection::History => self.bg(
                    cx,
                    move || Ok(Page::Tracks { title: "History".into(), tracks: db.history(500)?.into_iter().map(|h| h.track).collect() }),
                    finish,
                ),
                other => {
                    let id = other.browse_id().unwrap_or("FEmusic_liked_playlists").to_string();
                    let signed_in = yt.signed_in();
                    self.bg(
                        cx,
                        move || {
                            if !signed_in {
                                anyhow::bail!("Sign in to YouTube Music in Settings › Account to see your library.");
                            }
                            yt.library(&id).map(Page::Browse)
                        },
                        finish,
                    )
                }
            },
            Route::YouTube { query } if query.is_empty() => self.bg(cx, || Ok(Page::YouTube(Vec::new())), finish),
            Route::YouTube { query } => self.bg(cx, move || Ok(Page::YouTube(yt.youtube_search(&query)?.iter().filter_map(|i| i.as_track()).collect())), finish),
            Route::AnoraPlaylist { id } => self.bg(
                cx,
                move || {
                    let (name, tracks) = db.anora_playlist(id)?.ok_or_else(|| anyhow::anyhow!("That playlist was deleted"))?;
                    Ok(Page::AnoraPlaylist { id, name, tracks })
                },
                finish,
            ),
            Route::Wrapped { year } => {
                if *self.route() == (Route::Wrapped { year }) && self.wrapped_seen < Some(year) {
                    self.wrapped_seen = Some(year);
                    let _ = self.db.session_put("wrapped_seen", &year);
                }
                self.bg(
                    cx,
                    move || {
                        let (from, to) = storage::wrapped::year_bounds(year);
                        Ok(Page::Wrapped(Box::new(storage::wrapped::compute(year, &db.history_between(from, to)?))))
                    },
                    finish,
                )
            }
            Route::Spotify => self.load_spotify_home(cx),
            Route::SpotifyPlaylist { id } => self.load_spotify_playlist(id, cx),
            Route::Settings | Route::SettingsPage { .. } | Route::Debug | Route::Extension { .. } => {}
        }
    }

    // ---- search ----------------------------------------------------------------------

    fn on_search_input(&mut self, input: &Entity<InputState>, event: &InputEvent, _: &mut Window, cx: &mut Context<Self>) {
        match event {
            InputEvent::Change => {
                let text = input.read(cx).value().to_string();
                self.suggest_seq += 1;
                let seq = self.suggest_seq;
                if text.trim().is_empty() {
                    self.suggestions = None;
                    cx.notify();
                    return;
                }
                let yt = self.yt.clone();
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(180)).await;
                    let still = this.update(cx, |this, _| this.suggest_seq == seq).unwrap_or(false);
                    if !still {
                        return;
                    }
                    // YouTube sometimes fails or answers a quick burst with nothing: ask once more.
                    let s = cx
                        .background_executor()
                        .spawn(async move {
                            match yt.suggestions(&text) {
                                Ok(s) if !s.queries.is_empty() || !s.items.is_empty() => Ok(s),
                                _ => {
                                    std::thread::sleep(Duration::from_millis(400));
                                    yt.suggestions(&text)
                                }
                            }
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        if this.suggest_seq != seq {
                            return;
                        }
                        // On a failure the last suggestions stay up rather than vanishing.
                        match s {
                            Ok(s) if s.queries.is_empty() && s.items.is_empty() => this.suggestions = None,
                            Ok(s) => this.suggestions = Some(s),
                            Err(e) => log::info!("search suggestions: {e:#}"),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            InputEvent::PressEnter { .. } => {
                let q = input.read(cx).value().trim().to_string();
                self.submit_search(q, cx);
            }
            _ => {}
        }
    }

    /// Hides the suggestions and drops any still on their way.
    pub fn close_suggestions(&mut self) {
        self.suggestions = None;
        self.suggest_seq += 1;
    }

    pub fn submit_search(&mut self, query: String, cx: &mut Context<Self>) {
        self.close_suggestions();
        if let Route::Search { query: current } = self.route() {
            if current == &query {
                return;
            }
            if !current.is_empty() {
                self.history.replace(Route::Search { query });
                self.ensure_page(cx);
                cx.notify();
                return;
            }
        }
        self.navigate(Route::Search { query }, cx);
    }

    pub fn set_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        self.close_suggestions();
        self.scope = scope;
        self.ensure_page(cx);
        cx.notify();
    }

    pub fn set_search_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search_input.update(cx, |s, cx| s.set_value(text.to_string(), window, cx));
    }

    pub fn field_value(&self, key: &str, cx: &App) -> String {
        self.fields.get(key).map(|f| f.read(cx).value().trim().to_string()).unwrap_or_default()
    }

    /// The open list search's words, folded, for the page on screen.
    pub fn list_query(&self, cx: &App) -> Option<String> {
        if self.list_search_for.as_ref() != Some(self.route()) {
            return None;
        }
        let q = providers::youtube::fold_title(&self.field_value("list_search", cx));
        (!q.is_empty()).then_some(q)
    }

    /// `tracks` narrowed to those with every word of the list search in their
    /// title, artists or album.
    pub fn filter_by_query(&self, tracks: &Rc<Vec<Track>>, cx: &App) -> Rc<Vec<Track>> {
        let Some(q) = self.list_query(cx) else { return tracks.clone() };
        let words: Vec<&str> = q.split_whitespace().collect();
        Rc::new(
            tracks
                .iter()
                .filter(|t| {
                    let hay = providers::youtube::fold_title(&format!(
                        "{} {} {}",
                        t.title,
                        t.artist_line(),
                        t.album.as_ref().map(|a| a.name.as_str()).unwrap_or("")
                    ));
                    words.iter().all(|w| hay.contains(w))
                })
                .cloned()
                .collect(),
        )
    }

    pub fn open_list_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.list_search_for = Some(self.route().clone());
        self.list_search_opened += 1;
        self.clear_field("list_search", window, cx);
        if let Some(f) = self.fields.get("list_search") {
            f.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    pub fn close_list_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.list_search_for = None;
        self.clear_field("list_search", window, cx);
        cx.notify();
    }

    pub fn clear_field(&self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = self.fields.get(key) {
            f.update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
    }

    // ---- playing from pages ----------------------------------------------------------

    pub fn play_list(&mut self, tracks: &[Track], start: usize, source: QueueSource, cx: &mut Context<Self>) {
        let tracks = self.filter_explicit(tracks);
        if tracks.is_empty() {
            return;
        }
        let start = start.min(tracks.len() - 1);
        if let Some(at) = self.player.play_tracks(&tracks, start, source) {
            self.begin(at, true, cx);
        }
    }

    pub fn shuffle_list(&mut self, tracks: &[Track], source: QueueSource, cx: &mut Context<Self>) {
        if !self.player.shuffle {
            self.player.toggle_shuffle();
        }
        let n = tracks.len();
        if n == 0 {
            return;
        }
        let start = (now_ms() as usize) % n;
        self.play_list(tracks, start, source, cx);
    }

    pub fn play_item(&mut self, item: &MusicItem, source: QueueSource, cx: &mut Context<Self>) {
        match item.kind {
            ItemKind::Album => self.navigate(Route::Album { id: item.id.clone() }, cx),
            ItemKind::Playlist | ItemKind::Podcast => self.navigate(Route::Playlist { id: item.id.clone() }, cx),
            ItemKind::Artist => self.navigate(Route::Artist { id: item.id.clone() }, cx),
            ItemKind::SpotifyPlaylist => self.navigate(Route::SpotifyPlaylist { id: item.id.clone() }, cx),
            _ => {
                if let Some(t) = item.as_track() {
                    let at = self.player.play_track(t, source);
                    self.begin(at, true, cx);
                }
            }
        }
    }

    pub fn filter_explicit(&self, tracks: &[Track]) -> Vec<Track> {
        if self.settings.content.hide_explicit {
            tracks.iter().filter(|t| !t.explicit).cloned().collect()
        } else {
            tracks.to_vec()
        }
    }

    pub fn source(title: &str, kind: SourceType, id: Option<&str>) -> QueueSource {
        QueueSource { title: title.to_string(), kind, id: id.map(String::from) }
    }

    pub fn play_next(&mut self, track: Track, cx: &mut Context<Self>) {
        let first = self.player.current().is_none();
        self.player.insert_user(&[track], None, true);
        if first {
            self.begin(0, true, cx);
        } else {
            self.prepared_next = None;
            self.prepare_next(cx);
            self.toast("Playing next");
        }
        cx.notify();
    }

    pub fn add_to_queue(&mut self, track: Track, cx: &mut Context<Self>) {
        let first = self.player.current().is_none();
        self.player.insert_user(&[track], None, false);
        if first {
            self.begin(0, true, cx);
        } else {
            self.prepared_next = None;
            self.prepare_next(cx);
            self.toast("Added to queue");
        }
        cx.notify();
    }

    pub fn start_radio(&mut self, track: Track, cx: &mut Context<Self>) {
        if !self.player.start_radio(&track) {
            self.begin(0, true, cx);
        }
        let yt = self.yt.clone();
        let id = track.video_id.clone();
        self.bg(cx, move || yt.radio(&id), move |this, res, cx| match res {
            Ok(list) => {
                this.player.append_radio(&track, list, state::queue::Tier::Context);
                this.prepared_next = None;
                this.prepare_next(cx);
            }
            Err(e) => this.toast_error(format!("Couldn't start the station: {e:#}")),
        });
    }

    /// Favourites the song playing (the star in the player bar and full screen).
    pub fn toggle_like(&mut self, video_id: String, cx: &mut Context<Self>) {
        let Some(track) = self.player.queue.iter().find(|e| e.track.video_id == video_id).map(|e| e.track.clone()) else { return };
        self.toggle_favourite(track, cx);
    }

    /// Favourites `track`, or undoes it. YouTube songs go to the account's
    /// Liked Music when that's on and someone is signed in; everything else
    /// (files, extensions, or that setting off) goes to the Favourites
    /// playlist kept on this computer.
    pub fn toggle_favourite(&mut self, track: Track, cx: &mut Context<Self>) {
        let video_id = track.video_id.clone();
        let liked = !self.liked.contains(&video_id);
        if liked {
            self.notify_extensions("track_liked", &track);
            self.liked.insert(video_id.clone());
        } else {
            self.liked.remove(&video_id);
            // A song favourited here before the setting changed leaves here too.
            if let Some(id) = self.db.session_get::<i64>("favourites_playlist") {
                let _ = self.db.remove_from_anora_playlist(id, &video_id);
                self.refresh_favourites_playlist();
            }
        }
        cx.notify();
        if self.favourites_on_youtube(&video_id) {
            let yt = self.yt.clone();
            let id = video_id.clone();
            return self.bg(cx, move || yt.set_liked(&id, liked), move |this, res, cx| {
                if let Err(e) = res {
                    // Put the star back the way YouTube still has it.
                    if liked {
                        this.liked.remove(&video_id);
                    } else {
                        this.liked.insert(video_id);
                    }
                    this.toast_error(format!("Couldn't update Liked Music on YouTube Music: {e:#}"));
                    cx.notify();
                }
            });
        }
        if !liked {
            return;
        }
        match self.favourites_playlist().and_then(|id| self.db.add_to_anora_playlist(id, &track)) {
            Ok(_) => self.refresh_favourites_playlist(),
            Err(e) => {
                self.liked.remove(&video_id);
                self.toast_error(format!("Couldn't add to Favourites: {e:#}"));
            }
        }
    }

    /// True when favouriting `video_id` means liking it on YouTube Music.
    fn favourites_on_youtube(&self, video_id: &str) -> bool {
        self.settings.library.favourites_on_youtube && self.yt.signed_in() && providers::youtube::is_video_id(video_id)
    }

    /// The Anora playlist that holds favourites kept on this computer, made
    /// the first time it's needed (and again if it was deleted).
    fn favourites_playlist(&mut self) -> anyhow::Result<i64> {
        let saved: Option<i64> = self.db.session_get("favourites_playlist");
        if let Some(id) = saved.filter(|id| self.db.anora_playlist(*id).ok().flatten().is_some()) {
            return Ok(id);
        }
        let id = self.db.create_anora_playlist("Favourites")?;
        self.db.session_put("favourites_playlist", &id)?;
        Ok(id)
    }

    /// The sidebar's count and an open Favourites page follow the change.
    fn refresh_favourites_playlist(&mut self) {
        self.anora_playlists = self.db.anora_playlists().unwrap_or_default();
        self.pages.retain(|_, page| !matches!(page, Page::AnoraPlaylist { .. }));
    }

    /// Fills the stars: the Favourites playlist's songs, plus, signed in with
    /// favourites going to YouTube Music, the account's Liked Music.
    pub fn load_favourites(&mut self, cx: &mut Context<Self>) {
        let saved: Option<i64> = self.db.session_get("favourites_playlist");
        if let Some((_, tracks)) = saved.and_then(|id| self.db.anora_playlist(id).ok().flatten()) {
            self.liked.extend(tracks.into_iter().map(|t| t.video_id));
        }
        cx.notify();
        if !(self.settings.library.favourites_on_youtube && self.yt.signed_in()) {
            return;
        }
        let yt = self.yt.clone();
        self.bg(cx, move || yt.playlist("LM"), |this, res, cx| match res {
            Ok(page) => {
                this.liked.extend(page.tracks.into_iter().map(|t| t.video_id));
                cx.notify();
            }
            Err(e) => log::warn!("Liked Music: {e:#}"),
        });
    }

    pub fn add_to_playlist(&mut self, playlist_id: String, title: String, video_id: String, cx: &mut Context<Self>) {
        let yt = self.yt.clone();
        self.bg(cx, move || yt.add_to_playlist(&playlist_id, &video_id), move |this, res, _| match res {
            Ok(()) => this.toast(format!("Added to {title}")),
            Err(e) => this.toast_error(format!("Couldn't add to {title}: {e:#}")),
        });
    }

    // ---- theme -----------------------------------------------------------------------

    pub fn refresh_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dark = resolve_dark(&self.settings.appearance.theme, window);
        if dark != self.palette.dark {
            self.palette = Palette::for_mode(dark);
            theme::apply(&self.palette, Some(window), cx);
        }
    }

    // ---- session ---------------------------------------------------------------------

    fn restore_session(&mut self) {
        #[derive(serde::Deserialize)]
        struct Saved {
            queue: Vec<state::queue::QueueEntry>,
            index: isize,
            position: f64,
        }
        if let Some(saved) = self.db.session_get::<Saved>("player") {
            if saved.index >= 0 && (saved.index as usize) < saved.queue.len() {
                self.player.queue = saved.queue;
                self.player.index = saved.index;
                self.player.position_sec = saved.position;
                if let Some(e) = self.player.current() {
                    self.player.now_playing = Some(state::NowPlaying::from_track(&e.track));
                }
                self.player.status = state::PlayerStatus::Paused;
            }
        }
    }

    pub fn save_session(&self) {
        let _ = self.db.session_put(
            "player",
            &serde_json::json!({ "queue": self.player.queue, "index": self.player.index, "position": self.snapshot.position_sec.max(self.player.position_sec) }),
        );
    }
}

pub fn resolve_dark(pref: &ThemePreference, window: &Window) -> bool {
    match pref {
        ThemePreference::Dark => true,
        ThemePreference::Light => false,
        ThemePreference::System => matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark),
    }
}

impl Focusable for Anora {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub fn settings_sections() -> [SettingsSection; 14] {
    SettingsSection::ALL
}

pub struct UpdateOffer {
    pub release: crate::updater::Release,
    pub state: UpdateState,
}

#[derive(Clone, Debug, PartialEq)]
pub enum UpdateState {
    Offered,
    /// Downloaded fraction.
    Downloading(f32),
    Installing,
    Failed(String),
}

/// Whichever finishes first: the job (`Some`) or the timer (`None`).
async fn futures_lite_select<T>(job: &mut std::pin::Pin<&mut impl std::future::Future<Output = T>>, timer: impl std::future::Future) -> Option<T> {
    let mut timer = std::pin::pin!(timer);
    std::future::poll_fn(|cx| {
        if let std::task::Poll::Ready(v) = job.as_mut().poll(cx) {
            return std::task::Poll::Ready(Some(v));
        }
        if timer.as_mut().poll(cx).is_ready() {
            return std::task::Poll::Ready(None);
        }
        std::task::Poll::Pending
    })
    .await
}

/// How long the seek and volume lines take to thicken (web `duration-100`/`120`).
const HOVER_SECS: f32 = 0.11;

/// A filled bar's left part inside a rounded track: rounded on the left like
/// the track; on the right only at the very end, as the track's clip would.
pub fn fill_bar(fraction: f32, height: f32, color: gpui_kit::Hsla) -> gpui_kit::Div {
    use gpui_kit::*;
    let r = px(height / 2.0);
    let f = fraction.clamp(0.0, 1.0);
    let d = div().h_full().w(relative(f)).bg(color).rounded_l(r);
    if f > 0.995 { d.rounded_r(r) } else { d }
}
