//! Accounts (YouTube Music, Spotify, Last.fm, ListenBrainz), modules, the
//! local library scan and downloads.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow};
use gpui_kit::*;

use model::Track;
use providers::modules::{Module, ModuleEntry};
use providers::youtube::Credentials;
use state::ui::Route;
use storage::{Database, LocalTrack, Secrets};

use crate::app::{Anora, DownloadState, Page};

const KEY_GOOGLE_CLIENT: &str = "google.client";
const KEY_SPOTIFY_CLIENT: &str = "spotify.client";
const KEY_LASTFM_SESSION: &str = "lastfm.session";
const KEY_LISTENBRAINZ: &str = "listenbrainz.token";

pub fn google_client() -> Option<auth::google::ClientConfig> {
    if let Some(v) = Secrets.get_json::<serde_json::Value>(KEY_GOOGLE_CLIENT) {
        if let (Some(id), Some(secret)) = (v["id"].as_str(), v["secret"].as_str()) {
            return Some(auth::google::ClientConfig { client_id: id.into(), client_secret: secret.into() });
        }
    }
    auth::google::ClientConfig::from_env()
}

pub fn spotify_client() -> Option<String> {
    Secrets.get(KEY_SPOTIFY_CLIENT).or_else(auth::spotify::client_id_from_env)
}

const KEY_LASTFM_API: &str = "lastfm.api";
pub const KEY_SPICY_LYRICS: &str = "spicy_lyrics.key";

/// Last.fm's API key and secret: the build's (from its environment), or the
/// user's own (free at last.fm/api/account/create), kept in the keychain.
/// The session key belongs to the user.
pub fn lastfm_client() -> Option<providers::scrobble::LastFm> {
    let built = std::env::var("ANORA_LASTFM_API_KEY")
        .ok()
        .or(option_env!("ANORA_LASTFM_API_KEY").map(String::from))
        .zip(std::env::var("ANORA_LASTFM_SECRET").ok().or(option_env!("ANORA_LASTFM_SECRET").map(String::from)));
    let own = || {
        let v = Secrets.get_json::<serde_json::Value>(KEY_LASTFM_API)?;
        Some((v["key"].as_str()?.to_string(), v["secret"].as_str()?.to_string()))
    };
    let (api_key, secret) = built.or_else(own)?;
    let session_key = Secrets.get_json::<serde_json::Value>(KEY_LASTFM_SESSION).and_then(|v| v["key"].as_str().map(String::from));
    Some(providers::scrobble::LastFm { api_key, secret, session_key })
}

/// Retries scrobbles that failed earlier (offline, service down).
pub fn flush_outbox(db: &Database, service: &str, send: impl Fn(&providers::scrobble::Scrobble) -> Result<()>) {
    for p in db.pending_scrobbles(service).unwrap_or_default() {
        let s = providers::scrobble::Scrobble { artist: p.artist, title: p.title, album: p.album, duration_sec: p.duration_sec, started_at: p.started_at };
        match send(&s) {
            Ok(()) => {
                let _ = db.scrobble_done(p.id);
            }
            Err(_) => {
                let _ = db.scrobble_failed(p.id);
                break;
            }
        }
    }
}

impl Anora {
    /// Signs requests in with whatever the keychain holds, at start and after a sign-in.
    pub fn connect_accounts(&mut self, cx: &mut Context<Self>) {
        let yt = self.yt.clone();
        // Several of these can be in flight (start-up, then the extension's
        // hand-offs); only the newest may set the account.
        self.accounts.generation += 1;
        let generation = self.accounts.generation;
        self.bg(
            cx,
            move || -> Result<Option<providers::youtube::Account>> {
                let creds = match auth::google::session() {
                    auth::google::Session::Guest => None,
                    auth::google::Session::Cookies { cookie, auth_user } => Some(Credentials::Cookies { cookie, auth_user, page_id: None }),
                    auth::google::Session::OAuth(_) => {
                        let config = google_client().ok_or_else(|| anyhow!("The Google client ID is missing"))?;
                        auth::google::access_token(&config)?.map(Credentials::Bearer)
                    }
                };
                let signed_in = creds.is_some();
                yt.set_credentials(creds);
                if signed_in { yt.account().map(|a| Some(crate::showcase::account(a))) } else { Ok(None) }
            },
            move |this, res, cx| {
                if generation != this.accounts.generation {
                    return;
                }
                match res {
                    Ok(account) => {
                        let changed = this.accounts.youtube != account;
                        this.accounts.youtube = account;
                        if changed {
                            this.pages.clear();
                            this.ensure_page(cx);
                            this.liked.clear();
                            this.load_favourites(cx);
                        }
                    }
                    Err(e) if this.accounts.retries < 3 => {
                        // Usually a dropped request, or a login the browser has
                        // since refreshed: ask it for the current one, and try
                        // again shortly before saying anything.
                        if this.follows_browser() {
                            auth::bridge::request_session();
                        }
                        this.accounts.retries += 1;
                        log::warn!("YouTube Music account check failed (try {}): {e:#}", this.accounts.retries);
                        cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(Duration::from_secs(4)).await;
                            let _ = this.update(cx, |this, cx| this.connect_accounts(cx));
                        })
                        .detach();
                        return;
                    }
                    // The paired browser sends its current login within half a
                    // minute, and that signs Anora back in (`SessionRefreshed`).
                    Err(e) if this.follows_browser() => log::info!("YouTube Music sign-in: {e:#}; waiting for the browser's current login"),
                    Err(e) => this.toast_error(format!("YouTube Music sign-in: {e:#}")),
                }
                this.accounts.retries = 0;
            },
        );
        self.accounts.lastfm_user = Secrets.get_json::<serde_json::Value>(KEY_LASTFM_SESSION).and_then(|v| v["name"].as_str().map(String::from));
        if let Some(token) = Secrets.get(KEY_LISTENBRAINZ) {
            self.bg(cx, move || providers::scrobble::ListenBrainz::new(token).validate(), |this, res, _| {
                this.accounts.listenbrainz_user = res.ok();
            });
        }
        if auth::spotify::any_signed_in() {
            let client = spotify_client();
            self.bg(
                cx,
                move || -> Result<String> { Ok(spotify_library(client.as_deref())?.profile()?.name) },
                |this, res, _| match res {
                    Ok(name) => this.accounts.spotify_name = Some(name),
                    Err(e) => {
                        log::warn!("Spotify profile: {e:#}");
                        // Signed in, but the profile wouldn't load: still show the account as connected.
                        this.accounts.spotify_name = Some("Spotify".into());
                    }
                },
            );
        } else {
            self.accounts.spotify_name = None;
        }
        if std::mem::replace(&mut self.accounts.refresh_loop, true) {
            return;
        }
        // OAuth access tokens last an hour: refresh them in the background.
        // (A browser session's cookies are never refreshed here: see
        // `auth::google`. The kept copy works with the browser closed.)
        cx.spawn(async move |this, cx| {
            let mut tick: u32 = 0;
            loop {
                let wait = if tick == 0 { 15 } else { 20 * 60 };
                cx.background_executor().timer(Duration::from_secs(wait)).await;
                tick += 1;
                let Ok(()) = this.update(cx, |this, cx| this.keep_sessions_fresh(tick, cx)) else { break };
            }
        })
        .detach();
    }

    fn keep_sessions_fresh(&mut self, tick: u32, cx: &mut Context<Self>) {
        let yt = self.yt.clone();
        match auth::google::session() {
            auth::google::Session::OAuth(_) if tick % 2 == 0 => self.bg(
                cx,
                move || {
                    if let Some(config) = google_client() {
                        if let Ok(Some(token)) = auth::google::access_token(&config) {
                            yt.set_credentials(Some(Credentials::Bearer(token)));
                        }
                    }
                },
                |_, _, _| {},
            ),
            _ => {}
        }
    }

    // ---- Browser extension ---------------------------------------------------------------

    /// Starts the extension bridge, once. A busy port (another Anora open) only disables it.
    pub fn start_bridge(&mut self) {
        match auth::bridge::Bridge::start() {
            Ok(b) => {
                self.bridge = Some(b);
                // The browser may have refreshed its login since Anora last
                // ran: ask for the current one rather than find out it's stale.
                if auth::bridge::paired() && auth::google::from_browser() {
                    auth::bridge::request_session();
                }
            }
            Err(e) => {
                log::warn!("extension bridge: {e:#}");
                self.bridge_error = Some(format!("{e:#}"));
            }
        }
    }

    pub fn begin_pairing(&mut self, cx: &mut Context<Self>) {
        if let Some(b) = &self.bridge {
            b.begin_pairing();
        }
        cx.notify();
    }

    pub fn cancel_pairing(&mut self, cx: &mut Context<Self>) {
        if let Some(b) = &self.bridge {
            b.cancel_pairing();
        }
        cx.notify();
    }

    /// Allows the extension that asked to pair (it collects its key on its next look).
    pub fn allow_pairing(&mut self, cx: &mut Context<Self>) {
        if let Some(b) = &self.bridge {
            match b.allow_request() {
                Ok(()) => self.toast("Allowed: the extension finishes pairing in a moment"),
                Err(e) => self.toast_error(format!("{e:#}")),
            }
        }
        cx.notify();
    }

    pub fn refuse_pairing(&mut self, cx: &mut Context<Self>) {
        if let Some(b) = &self.bridge {
            b.refuse_request();
        }
        cx.notify();
    }

    pub fn copy_pairing_code(&mut self, code: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(code));
        self.toast("Pairing code copied");
        cx.notify();
    }

    pub fn unpair_extension(&mut self, cx: &mut Context<Self>) {
        auth::bridge::unpair();
        cx.notify();
    }

    /// Follows the browser's YouTube / Spotify session again after an in-app sign-out.
    pub fn use_browser_session(&mut self, spotify: bool, cx: &mut Context<Self>) {
        let res = if spotify { auth::spotify_web::accept() } else { auth::google::accept_browser() };
        match res {
            Ok(true) => self.connect_accounts(cx),
            Ok(false) => self.toast("Waiting for your browser: click Sync Now in the Anora extension"),
            Err(e) => self.toast_error(format!("{e:#}")),
        }
        cx.notify();
    }

    /// Signed in with the browser's login, and a browser is paired to refresh it.
    fn follows_browser(&self) -> bool {
        self.bridge.is_some() && auth::bridge::paired() && auth::google::from_browser()
    }

    /// Called from the ticker: acts on what the extension handed over.
    pub fn poll_bridge(&mut self, cx: &mut Context<Self>) {
        let mut events = Vec::new();
        if let Some(b) = &self.bridge {
            while let Some(e) = b.try_recv() {
                events.push(e);
            }
        }
        if events.is_empty() {
            return;
        }
        let mut reconnect = false;
        for e in events {
            match e {
                auth::bridge::Event::Paired => self.toast("Browser extension paired"),
                auth::bridge::Event::PairRequested(browser) => {
                    self.dialog = Some(crate::views::dialogs::DialogRequest::PairExtension(browser));
                }
                auth::bridge::Event::YouTubeSignedIn => {
                    self.toast("Signed in to YouTube Music from your browser");
                    reconnect = true;
                }
                auth::bridge::Event::YouTubeSignedOut => {
                    self.toast("Your browser signed out of YouTube; Anora did too");
                    reconnect = true;
                }
                auth::bridge::Event::SpotifySignedIn => {
                    self.toast("Signed in to Spotify from your browser");
                    self.pages.retain(|k, _| !k.starts_with("Spotify"));
                    reconnect = true;
                }
                auth::bridge::Event::SpotifySignedOut => {
                    self.pages.retain(|k, _| !k.starts_with("Spotify"));
                    reconnect = true;
                }
                auth::bridge::Event::SessionRefreshed => {
                    log::info!("the browser sent its current login");
                    reconnect = true;
                }
                auth::bridge::Event::Problem(msg) => self.toast_error(msg),
            }
        }
        if reconnect {
            self.connect_accounts(cx);
        }
        cx.notify();
    }

    // ---- YouTube Music ---------------------------------------------------------------

    pub fn save_google_client(&mut self, cx: &mut Context<Self>) {
        let id = self.field_value("google_client_id", cx);
        let secret = self.field_value("google_client_secret", cx);
        if id.is_empty() || secret.is_empty() {
            self.toast_error("Enter both the client ID and the client secret");
            return;
        }
        match Secrets.set_json(KEY_GOOGLE_CLIENT, &serde_json::json!({ "id": id, "secret": secret })) {
            Ok(()) => self.toast("Saved to the system keychain"),
            Err(e) => self.toast_error(format!("Couldn't save: {e:#}")),
        }
        cx.notify();
    }

    /// Google's device flow: shows a code, opens google.com/device, waits for approval.
    pub fn begin_google_sign_in(&mut self, cx: &mut Context<Self>) {
        let Some(config) = google_client() else {
            self.toast_error("Add a Google OAuth client ID and secret first (Settings › Account)");
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.accounts.google_cancel = Some(cancel.clone());
        let c2 = config.clone();
        self.bg(cx, move || auth::google::begin(&c2), move |this, res, cx| match res {
            Ok(code) => {
                let _ = open_url(&code.verification_url);
                this.accounts.google_code = Some(code.clone());
                this.bg(
                    cx,
                    move || auth::google::poll(&config, &code, || cancel.load(Ordering::Relaxed)),
                    |this, res, cx| {
                        this.accounts.google_code = None;
                        match res {
                            Ok(_) => {
                                this.toast("Signed in to YouTube Music");
                                this.connect_accounts(cx);
                            }
                            Err(e) if e.to_string() == "cancelled" => {}
                            Err(e) => this.toast_error(format!("{e:#}")),
                        }
                    },
                );
            }
            Err(e) => this.toast_error(format!("{e:#}")),
        });
    }

    pub fn cancel_google_sign_in(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.accounts.google_cancel.take() {
            c.store(true, Ordering::Relaxed);
        }
        self.accounts.google_code = None;
        cx.notify();
    }

    pub fn use_cookie_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cookie = self.field_value("cookie", cx);
        match auth::google::use_cookies(&cookie, 0) {
            Ok(()) => {
                self.clear_field("cookie", window, cx);
                self.connect_accounts(cx);
                self.toast("Using your browser session");
            }
            Err(e) => self.toast_error(format!("{e:#}")),
        }
    }

    pub fn sign_out_youtube(&mut self, cx: &mut Context<Self>) {
        // With the extension paired, signing out also stops following the browser.
        if auth::bridge::paired() {
            auth::google::decline_browser();
        } else {
            auth::google::sign_out();
        }
        self.yt.set_credentials(None);
        self.accounts.youtube = None;
        self.pages.clear();
        self.ensure_page(cx);
        cx.notify();
    }

    // ---- Spotify ---------------------------------------------------------------------

    pub fn save_spotify_client(&mut self, cx: &mut Context<Self>) {
        let id = self.field_value("spotify_client", cx);
        if id.is_empty() {
            return;
        }
        match Secrets.set(KEY_SPOTIFY_CLIENT, &id) {
            Ok(()) => self.toast("Saved to the system keychain"),
            Err(e) => self.toast_error(format!("{e:#}")),
        }
    }

    pub fn sign_in_spotify(&mut self, cx: &mut Context<Self>) {
        let Some(client) = spotify_client() else {
            self.toast_error("Add your Spotify app's client ID first (Settings › Account)");
            return;
        };
        self.accounts.spotify_busy = true;
        self.bg(
            cx,
            move || -> Result<String> {
                let tokens = auth::spotify::sign_in(&client, auth::spotify::DEFAULT_PORT)?;
                Ok(providers::spotify::Spotify::new(tokens.access_token).profile()?.name)
            },
            |this, res, cx| {
                this.accounts.spotify_busy = false;
                match res {
                    Ok(name) => {
                        this.accounts.spotify_name = Some(name);
                        this.pages.retain(|k, _| !k.starts_with("Spotify"));
                        this.ensure_page(cx);
                    }
                    Err(e) => this.toast_error(format!("Spotify: {e:#}")),
                }
            },
        );
        cx.notify();
    }

    pub fn sign_out_spotify(&mut self, cx: &mut Context<Self>) {
        auth::spotify::sign_out();
        if auth::bridge::paired() {
            auth::spotify_web::decline();
        }
        self.accounts.spotify_name = None;
        self.pages.retain(|k, _| !k.starts_with("Spotify"));
        cx.notify();
    }

    pub fn load_spotify_home(&mut self, cx: &mut Context<Self>) {
        let key = crate::app::page_key(&Route::Spotify, &self.scope);
        let client = spotify_client();
        self.bg(
            cx,
            move || -> Result<Page> {
                Ok(Page::SpotifyHome(spotify_library(client.as_deref())?.playlists()?))
            },
            move |this, res, _| {
                this.pages.insert(key, res.unwrap_or_else(|e| Page::Failed(format!("{e:#}"))));
            },
        );
    }

    /// Loads a Spotify playlist, then finds its songs on YouTube Music, several
    /// at once. Matches are remembered, so a playlist opened before fills in
    /// at once and only new songs are looked up.
    /// Turns local files in Spotify playlists on or off; open playlists load
    /// again so the change shows at once.
    pub fn set_spotify_local_first(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_settings(cx, |s| s.library.spotify_local_first = on);
        self.pages.retain(|_, page| !matches!(page, Page::SpotifyPlaylist { .. }));
        self.ensure_page(cx);
        cx.notify();
    }

    pub fn load_spotify_playlist(&mut self, id: String, cx: &mut Context<Self>) {
        let key = crate::app::page_key(&Route::SpotifyPlaylist { id: id.clone() }, &self.scope);
        let client = spotify_client();
        let yt = self.yt.clone();
        let db = self.db.clone();
        let local_first = self.settings.library.spotify_local_first;
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn({
                    let db = db.clone();
                    async move {
                        let (playlist, tracks) = spotify_library(client.as_deref())?.playlist(&id)?;
                        // Each row with the user's own file of it first, else
                        // its remembered YouTube Music match, if any.
                        let locals = if local_first { LocalIndex::new(&db) } else { LocalIndex(Vec::new()) };
                        let rows: Vec<(Track, bool)> = tracks
                            .iter()
                            .map(|t| match locals.find(t) {
                                Some(local) => (local, true),
                                None => match remembered_match(&db, &t.id) {
                                Some(Some(mut found)) => {
                                    found.thumbnail = found.thumbnail.or(t.image.clone());
                                    (found, true)
                                }
                                    Some(None) => (Track { unavailable: Some(model::Unavailable::Missing), ..t.as_pending_track() }, true),
                                    None => (t.as_pending_track(), false),
                                },
                            })
                            .collect();
                        anyhow::Ok((playlist, tracks, rows))
                    }
                })
                .await;
            let (playlist, tracks, rows) = match loaded {
                Ok(v) => v,
                Err(e) => {
                    let _ = this.update(cx, |this, cx| {
                        this.pages.insert(key.clone(), Page::Failed(format!("{e:#}")));
                        cx.notify();
                    });
                    return;
                }
            };
            let todo: Vec<(usize, providers::spotify::SpotifyTrack)> =
                tracks.into_iter().zip(&rows).enumerate().filter(|(_, (_, (_, known)))| !known).map(|(i, (t, _))| (i, t)).collect();
            let shown: Vec<Track> = rows.into_iter().map(|(t, _)| t).collect();
            let _ = this.update(cx, |this, cx| {
                this.pages.insert(key.clone(), Page::SpotifyPlaylist { playlist, tracks: shown, matching: !todo.is_empty() });
                cx.notify();
            });
            // A sliding window: MATCHES_AT_ONCE lookups run at a time, each
            // finished one is shown and the next one starts.
            let mut queue = todo.into_iter();
            let mut running = std::collections::VecDeque::new();
            loop {
                while running.len() < MATCHES_AT_ONCE {
                    let Some((i, st)) = queue.next() else { break };
                    let yt = yt.clone();
                    let db = db.clone();
                    running.push_back(cx.background_executor().spawn(async move {
                        let found = providers::spotify::match_on_youtube(&yt, &st);
                        if let Ok(found) = &found {
                            remember_match(&db, &st.id, found.as_ref());
                        }
                        (i, found)
                    }));
                }
                let Some(next) = running.pop_front() else { break };
                let (i, found) = next.await;
                let alive = this.update(cx, |this, cx| {
                    if let Some(Page::SpotifyPlaylist { tracks, .. }) = this.pages.get_mut(&key) {
                        if let Some(row) = tracks.get_mut(i) {
                            match found {
                                Ok(Some(mut t)) => {
                                    t.thumbnail = t.thumbnail.or(row.thumbnail.clone());
                                    *row = t;
                                }
                                _ => row.unavailable = Some(model::Unavailable::Missing),
                            }
                        }
                        cx.notify();
                        true
                    } else {
                        false
                    }
                });
                if !matches!(alive, Ok(true)) {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                if let Some(Page::SpotifyPlaylist { matching, .. }) = this.pages.get_mut(&key) {
                    *matching = false;
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- scrobbling services ---------------------------------------------------------

    /// Keeps the user's own Last.fm API key and secret, then connects.
    pub fn save_lastfm_api(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.field_value("lastfm_key", cx).trim().to_string();
        let secret = self.field_value("lastfm_secret", cx).trim().to_string();
        let hex32 = |v: &str| v.len() == 32 && v.chars().all(|c| c.is_ascii_hexdigit());
        if !hex32(&key) || !hex32(&secret) {
            self.toast_error("A Last.fm API key and shared secret are each 32 letters and digits");
            return;
        }
        if let Err(e) = Secrets.set_json(KEY_LASTFM_API, &serde_json::json!({ "key": key, "secret": secret })) {
            self.toast_error(format!("{e:#}"));
            return;
        }
        self.clear_field("lastfm_key", window, cx);
        self.clear_field("lastfm_secret", window, cx);
        self.connect_lastfm(cx);
    }

    /// The Spicy Lyrics developer key (invite-only, from developers.spicylyrics.org).
    pub fn save_spicy_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.field_value("spicy_key", cx).trim().to_string();
        if key.len() < 8 || key.chars().any(char::is_whitespace) {
            self.toast_error("That doesn't look like a Spicy Lyrics key");
            return;
        }
        if let Err(e) = Secrets.set(KEY_SPICY_LYRICS, &key) {
            self.toast_error(format!("{e:#}"));
            return;
        }
        providers::lyrics::providers::set_spicy_lyrics_key(Some(key));
        providers::lyrics::forget();
        self.lyrics.clear();
        self.clear_field("spicy_key", window, cx);
        self.toast("Spicy Lyrics key saved");
        cx.notify();
    }

    pub fn forget_spicy_key(&mut self, cx: &mut Context<Self>) {
        Secrets.delete(KEY_SPICY_LYRICS);
        providers::lyrics::providers::set_spicy_lyrics_key(None);
        providers::lyrics::forget();
        cx.notify();
    }

    pub fn forget_lastfm_api(&mut self, cx: &mut Context<Self>) {
        Secrets.delete(KEY_LASTFM_API);
        self.disconnect_lastfm(cx);
    }

    pub fn lastfm_api_is_own(&self) -> bool {
        Secrets.get(KEY_LASTFM_API).is_some()
    }

    pub fn connect_lastfm(&mut self, cx: &mut Context<Self>) {
        let Some(fm) = lastfm_client() else {
            self.toast_error("Add a Last.fm API key first");
            return;
        };
        self.toast("Approve Anora on last.fm in your browser");
        self.bg(
            cx,
            move || -> Result<(String, String)> {
                let token = fm.get_token()?;
                open_url(&fm.auth_url(&token))?;
                // Poll until the user approves in the browser (up to 3 minutes).
                for _ in 0..60 {
                    std::thread::sleep(Duration::from_secs(3));
                    if let Ok(s) = fm.get_session(&token) {
                        return Ok(s);
                    }
                }
                Err(anyhow!("Last.fm approval timed out"))
            },
            |this, res, cx| match res {
                Ok((key, name)) => {
                    let _ = Secrets.set_json(KEY_LASTFM_SESSION, &serde_json::json!({ "key": key, "name": name }));
                    this.toast(format!("Scrobbling to Last.fm as {name}"));
                    this.accounts.lastfm_user = Some(name);
                    this.update_settings(cx, |s| s.scrobble.lastfm_enabled = true);
                }
                Err(e) => this.toast_error(format!("{e:#}")),
            },
        );
    }

    pub fn disconnect_lastfm(&mut self, cx: &mut Context<Self>) {
        Secrets.delete(KEY_LASTFM_SESSION);
        self.accounts.lastfm_user = None;
        self.update_settings(cx, |s| s.scrobble.lastfm_enabled = false);
    }

    pub fn connect_listenbrainz(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let token = self.field_value("listenbrainz", cx);
        if token.is_empty() {
            return;
        }
        self.clear_field("listenbrainz", window, cx);
        self.bg(cx, {
            let token = token.clone();
            move || providers::scrobble::ListenBrainz::new(token).validate()
        }, move |this, res, cx| match res {
            Ok(user) => {
                let _ = Secrets.set(KEY_LISTENBRAINZ, &token);
                this.accounts.listenbrainz_user = Some(user);
                this.update_settings(cx, |s| s.scrobble.listenbrainz_enabled = true);
            }
            Err(e) => this.toast_error(format!("ListenBrainz: {e:#}")),
        });
    }

    pub fn disconnect_listenbrainz(&mut self, cx: &mut Context<Self>) {
        Secrets.delete(KEY_LISTENBRAINZ);
        self.accounts.listenbrainz_user = None;
        self.update_settings(cx, |s| s.scrobble.listenbrainz_enabled = false);
    }

    // ---- modules ---------------------------------------------------------------------

    pub fn connect_modules(&mut self, cx: &mut Context<Self>) {
        for entry in self.modules.clone() {
            self.fetch_manifest(entry, cx);
        }
    }

    fn fetch_manifest(&mut self, entry: ModuleEntry, cx: &mut Context<Self>) {
        let url = entry.url.clone();
        self.bg(cx, move || Module::connect(entry).map(|m| m.manifest), move |this, res, _| match res {
            Ok(m) => {
                this.manifests.insert(url, m);
            }
            Err(e) => this.toast_error(format!("Module {}: {e:#}", providers::http::redact(&url))),
        });
    }

    pub fn add_module(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.field_value("module_url", cx);
        if url.is_empty() {
            return;
        }
        if let Err(e) = providers::modules::base_url(&url) {
            self.toast_error(format!("That isn't a module URL: {e:#}"));
            return;
        }
        if self.modules.iter().any(|m| m.url == url) {
            return;
        }
        self.clear_field("module_url", window, cx);
        let entry = ModuleEntry { url, enabled: true, quality: None };
        self.modules.push(entry.clone());
        self.save_modules();
        self.fetch_manifest(entry, cx);
        cx.notify();
    }

    pub fn remove_module(&mut self, url: &str, cx: &mut Context<Self>) {
        self.modules.retain(|m| m.url != url);
        self.manifests.remove(url);
        self.save_modules();
        if self.scope == crate::app::Scope::Module(url.to_string()) {
            self.scope = crate::app::Scope::All;
        }
        cx.notify();
    }

    pub fn set_module(&mut self, url: &str, cx: &mut Context<Self>, edit: impl FnOnce(&mut ModuleEntry)) {
        if let Some(m) = self.modules.iter_mut().find(|m| m.url == url) {
            edit(m);
        }
        self.save_modules();
        self.pages.retain(|k, _| !k.contains("Module("));
        cx.notify();
    }

    /// Module URLs can carry private tokens, so they live in the keychain.
    fn save_modules(&mut self) {
        if let Err(e) = Secrets.set_json("modules", &self.modules) {
            self.toast_error(format!("Couldn't save modules: {e:#}"));
        }
    }

    /// Wraps a module search hit as a queue track.
    pub fn module_track(&mut self, entry_url: &str, t: &providers::modules::ModuleTrack) -> Option<Track> {
        let entry = self.modules.iter().find(|m| m.url == entry_url)?.clone();
        let id = format!("module:{}:{}", self.modules.iter().position(|m| m.url == entry_url).unwrap_or(0), t.id);
        self.module_tracks.insert(id.clone(), (entry, t.clone()));
        Some(Track {
            video_id: id,
            title: t.title.clone(),
            artists: vec![model::ArtistRef { name: t.artist.clone(), id: None }],
            album: (!t.album.is_empty()).then(|| model::AlbumRef { name: t.album.clone(), id: None }),
            duration_sec: t.duration_sec,
            explicit: false,
            thumbnail: t.artwork.clone(),
            index: None,
            plays: None,
            unavailable: None,
            local_path: None,
            video: None,
        })
    }

    // ---- local library ---------------------------------------------------------------

    pub fn add_library_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.field_value("library_folder", cx);
        if path.is_empty() {
            return;
        }
        if !std::path::Path::new(&path).is_dir() {
            self.toast_error("That folder doesn't exist");
            return;
        }
        self.clear_field("library_folder", window, cx);
        self.add_library_folders(vec![path], cx);
    }

    fn add_library_folders(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        let added = paths.iter().filter(|p| !self.settings.library.folders.contains(p)).count();
        self.update_settings(cx, |s| {
            for path in paths {
                if !s.library.folders.contains(&path) {
                    s.library.folders.push(path);
                }
            }
        });
        if added > 0 {
            self.scan_library(cx);
        }
    }

    /// The system folder picker; the folders chosen join the library.
    pub fn choose_library_folder(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: true, prompt: Some("Add to Library".into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let paths: Vec<String> = paths.into_iter().filter(|p| p.is_dir()).map(|p| p.to_string_lossy().into_owned()).collect();
            if paths.is_empty() {
                return;
            }
            let _ = this.update(cx, |this, cx| this.add_library_folders(paths, cx));
        })
        .detach();
    }

    pub fn scan_library(&mut self, cx: &mut Context<Self>) {
        if self.scan_status.as_deref() == Some("Scanning…") {
            return;
        }
        self.scan_status = Some("Scanning…".into());
        let mut folders: Vec<std::path::PathBuf> = self.settings.library.folders.iter().map(Into::into).collect();
        let downloads = self.settings.downloads.folder.clone().map(std::path::PathBuf::from).unwrap_or_else(storage::default_download_dir);
        if downloads.is_dir() && !folders.iter().any(|f| downloads.starts_with(f)) {
            folders.push(downloads);
        }
        let db = self.db.clone();
        self.bg(
            cx,
            move || -> Result<providers::local::ScanReport> {
                let art = storage::covers_dir();
                let (report, seen) = providers::local::scan(
                    &folders,
                    &art,
                    |p| db.local_modified(p),
                    |f| {
                        let _ = db.upsert_local(&local_row(f));
                    },
                    || false,
                )?;
                let seen: std::collections::HashSet<String> = seen.into_iter().collect();
                let download_dir = storage::default_download_dir();
                db.prune_local(|p| seen.contains(p) || std::path::Path::new(p).starts_with(&download_dir))?;
                Ok(report)
            },
            |this, res, cx| {
                this.scan_status = Some(match res {
                    Ok(r) => format!("{} files, {} updated", r.seen, r.updated),
                    Err(e) => format!("Scan failed: {e:#}"),
                });
                // Local files show on many pages (albums, artists, songs, playlists), each
                // holding the old paths: drop them all and reload the one on screen.
                this.pages.clear();
                this.ensure_page(cx);
            },
        );
        cx.notify();
    }

    // ---- downloads -------------------------------------------------------------------

    pub fn download(&mut self, track: Track, cx: &mut Context<Self>) {
        if track.local_path.is_some() || track.video_id.contains(':') {
            self.toast("That song is already on this computer");
            return;
        }
        if self.db.downloaded_path(&track.video_id).is_some() {
            self.toast("Already downloaded");
            return;
        }
        let id = track.video_id.clone();
        self.downloads.insert(id.clone(), DownloadState::Running(0.0));
        let yt = self.yt.clone();
        let db = self.db.clone();
        let folder = self.settings.downloads.folder.clone().map(std::path::PathBuf::from).unwrap_or_else(storage::default_download_dir);
        let embed_art = self.settings.downloads.embed_artwork;
        let embed_lyrics = self.settings.downloads.embed_lyrics;
        let lyric_sources = self.settings.lyrics.enabled_sources();
        let prefer_syllables = self.settings.lyrics.prefer_syllables;
        let progress = Arc::new(parking_lot::Mutex::new(0.0f32));
        let p2 = progress.clone();
        let id2 = id.clone();
        // Progress mirror, so the row's ring moves while the file downloads.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                let v = *p2.lock();
                let keep = this
                    .update(cx, |this, cx| match this.downloads.get_mut(&id2) {
                        Some(DownloadState::Running(p)) => {
                            *p = v;
                            cx.notify();
                            true
                        }
                        _ => false,
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
        self.bg(
            cx,
            move || -> Result<()> {
                let s = yt.resolve_stream(&track.video_id)?;
                let lyrics = if embed_lyrics {
                    let q = providers::lyrics::LyricsTrack {
                        video_id: track.video_id.clone(),
                        title: track.title.clone(),
                        artist: track.artist_line(),
                        duration_ms: track.duration_sec.unwrap_or(0) as u64 * 1000,
                        album: track.album.as_ref().map(|a| a.name.clone()),
                    };
                    providers::lyrics::lookup(yt.clone(), &q, &lyric_sources, prefer_syllables, |_, _| {}).map(|r| r.to_lrc())
                } else {
                    None
                };
                // A music video has no album of its own: tag it as the album song it's a cut of.
                let song = if track.album.is_none() { yt.song_for_video(&track).ok().flatten() } else { None };
                let album_ref = track.album.clone().or_else(|| song.as_ref().and_then(|s| s.album.clone()));
                // The album page gives the year, track number, album artist and the square cover.
                let album = album_ref.as_ref().and_then(|a| a.id.as_deref()).and_then(|id| yt.album(id).ok());
                let on_album = |t: &Track| t.video_id == track.video_id || song.as_ref().is_some_and(|s| s.video_id == t.video_id) || providers::youtube::fold_title(&t.title) == providers::youtube::fold_title(&track.title);
                let track_no = track.index.or_else(|| album.as_ref()?.tracks.iter().position(|t| on_album(t)).map(|i| i as u32 + 1));
                let cover = album.as_ref().and_then(|a| a.header.thumbnail.clone()).or_else(|| track.thumbnail.clone());
                let meta = providers::download::DownloadMeta {
                    video_id: track.video_id.clone(),
                    title: track.title.clone(),
                    artist: track.artist_line(),
                    album: album_ref.as_ref().map(|a| a.name.clone()),
                    album_artist: album.as_ref().map(|a| a.header.artists.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join(", ")).filter(|s| !s.is_empty()),
                    track_no,
                    year: album.as_ref().and_then(|a| year_in(&format!("{} {}", a.header.subtitle, a.header.meta))),
                    artwork_url: if embed_art { cover.as_deref().map(providers::youtube::artwork::highest) } else { None },
                    lyrics,
                };
                let path = providers::download::target_path(&folder, &meta, "m4a");
                let resp = providers::http::agent().get(&s.url).call().map_err(providers::http::describe)?;
                let total = s.content_length.or_else(|| resp.header("Content-Length").and_then(|v| v.parse().ok()));
                providers::download::save_stream(
                    resp.into_reader(),
                    total,
                    &path,
                    |got, total| {
                        if let Some(t) = total.filter(|t| *t > 0) {
                            *progress.lock() = got as f32 / t as f32;
                        }
                    },
                    || false,
                )?;
                providers::download::tag_file(&path, &meta).context("tagging")?;
                // Read the finished file back like the library scan does, so the app shows
                // exactly what's in it, cover included (cached on disk, not a web address).
                let file = providers::local::read_file(&path, &storage::covers_dir()).context("reading the finished file")?;
                db.upsert_local(&local_row(providers::local::ScannedFile { source_id: Some(track.video_id.clone()), ..file }))?;
                Ok(())
            },
            move |this, res, _| {
                match res {
                    Ok(()) => {
                        this.downloads.insert(id, DownloadState::Done);
                        this.pages.retain(|k, _| !k.contains("Downloads"));
                    }
                    Err(e) => {
                        this.toast_error(format!("Download failed: {e:#}"));
                        this.downloads.insert(id, DownloadState::Failed);
                    }
                }
            },
        );
        cx.notify();
    }

    pub fn remove_download(&mut self, track: &Track, cx: &mut Context<Self>) {
        let path = track.local_path.clone().or_else(|| self.db.downloaded_path(&track.video_id));
        if let Some(p) = path {
            let _ = std::fs::remove_file(&p);
            let _ = self.db.remove_local(&p);
            self.downloads.remove(&track.video_id);
            self.pages.retain(|k, _| !k.contains("Downloads") && !k.contains("Local"));
            self.ensure_page(cx);
            cx.notify();
        }
    }

    // ---- External Plugins ------------------------------------------------------------

    pub fn load_plugins(&mut self, cx: &mut Context<Self>) {
        self.plugins.clear();
        self.plugin_errors.clear();
        self.refresh_plugin_downloaded(cx);

        let disabled = self.settings.plugins.disabled.clone();
        let paths: Vec<String> = self.settings.plugins.plugin_paths.iter().filter(|p| !disabled.contains(p)).cloned().collect();
        if paths.is_empty() {
            cx.notify();
            return;
        }
        let config_dirs = self.settings.plugins.config_dirs.clone();
        let data_dir = storage::data_dir();
        self.bg(
            cx,
            move || -> (Vec<crate::app::LoadedPlugin>, Vec<(String, String)>) {
                let mut loaded = Vec::new();
                let mut errors = Vec::new();
                for p_str in paths {
                    let p = std::path::PathBuf::from(p_str.trim());
                    // Try matching an existing config dir by any stored key, or default on the plugin side.
                    match providers::plugins::PluginRuntime::spawn(&p, &data_dir, None) {
                        Ok((rt, providers)) => {
                            let manifest = rt.manifest.clone();
                            let custom_cfg = config_dirs.get(&manifest.id).cloned();
                            if let Some(cfg) = custom_cfg.filter(|s| !s.trim().is_empty()) {
                                drop(rt);
                                match providers::plugins::PluginRuntime::spawn(&p, &data_dir, Some(&cfg)) {
                                    Ok((rt2, providers2)) => {
                                        let m2 = rt2.manifest.clone();
                                        loaded.push(crate::app::LoadedPlugin {
                                            runtime: rt2,
                                            manifest: m2,
                                            providers: providers2,
                                        });
                                    }
                                    Err(e) => errors.push((p_str, format!("{e:#}"))),
                                }
                            } else {
                                loaded.push(crate::app::LoadedPlugin {
                                    runtime: rt,
                                    manifest,
                                    providers,
                                });
                            }
                        }
                        Err(e) => errors.push((p_str, format!("{e:#}"))),
                    }
                }
                (loaded, errors)
            },
            |this, (loaded, errors), cx| {
                let names: Vec<(String, String)> = loaded.iter().map(|pl| (pl.runtime.path.to_string_lossy().into_owned(), pl.manifest.name.clone())).collect();
                if names.iter().any(|(path, name)| this.settings.plugins.names.get(path) != Some(name)) {
                    this.update_settings(cx, |s| s.plugins.names.extend(names));
                }
                this.plugins = loaded;
                this.plugin_errors = errors;
                if this.plugin_search_provider.is_none() {
                    this.plugin_search_provider = this
                        .plugins
                        .iter()
                        .find_map(|pl| {
                            pl.providers
                                .iter()
                                .find(|pr| pr.enabled && pr.has_search)
                                .map(|pr| (pl.manifest.id.clone(), pr.id.clone()))
                        });
                }
                cx.notify();
            },
        );
    }

    pub fn choose_plugin_file(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose an Anora Extension (.anp)".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(path) = paths.into_iter().find(|p| p.is_file()) else { return };
            let _ = this.update(cx, |this, cx| this.install_plugin_file(path, cx));
        })
        .detach();
    }

    pub fn install_plugin_file(&mut self, src: std::path::PathBuf, cx: &mut Context<Self>) {
        if !src.is_file() {
            self.toast_error("Extension file does not exist");
            return;
        }
        let installed_dir = storage::data_dir().join("plugins").join("installed");
        if let Err(e) = std::fs::create_dir_all(&installed_dir) {
            self.toast_error(format!("Could not create plugins folder: {e}"));
            return;
        }
        let file_name = src
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "extension.anp".into());
        let dest = installed_dir.join(&file_name);
        if src != dest {
            if let Err(e) = std::fs::copy(&src, &dest) {
                self.toast_error(format!("Could not copy extension: {e}"));
                return;
            }
        }
        let dest_str = dest.to_string_lossy().into_owned();
        if !self.settings.plugins.plugin_paths.contains(&dest_str) {
            self.update_settings(cx, |s| s.plugins.plugin_paths.push(dest_str));
        }
        self.load_plugins(cx);
        self.toast("Loading extension…");
    }

    pub fn add_plugin_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.field_value("plugin_file", cx);
        if path.is_empty() {
            self.toast_error("Enter a path to a plugin file (.anp)");
            return;
        }
        self.clear_field("plugin_file", window, cx);
        self.install_plugin_file(std::path::PathBuf::from(path), cx);
    }

    pub fn remove_plugin_file(&mut self, path: String, cx: &mut Context<Self>) {
        let installed_dir = storage::data_dir().join("plugins").join("installed");
        let p = std::path::PathBuf::from(&path);
        if p.starts_with(&installed_dir) {
            let _ = std::fs::remove_file(&p);
        }
        self.update_settings(cx, |s| {
            s.plugins.plugin_paths.retain(|x| x != &path);
            s.plugins.disabled.retain(|x| x != &path);
            s.plugins.names.remove(&path);
        });
        self.load_plugins(cx);
        self.toast("Extension removed");
    }

    /// Turns an extension on or off without removing it.
    pub fn set_plugin_enabled(&mut self, path: String, on: bool, cx: &mut Context<Self>) {
        self.update_settings(cx, |s| {
            s.plugins.disabled.retain(|x| x != &path);
            if !on {
                s.plugins.disabled.push(path);
            }
        });
        self.load_plugins(cx);
    }

    /// Picks the folder an extension reads its own files from, then reloads it.
    pub fn choose_plugin_config_dir(&mut self, plugin_id: String, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Choose Folder".into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(dir) = paths.into_iter().find(|p| p.is_dir()) else { return };
            let _ = this.update(cx, |this, cx| {
                this.update_settings(cx, |s| {
                    s.plugins.config_dirs.insert(plugin_id, dir.to_string_lossy().into_owned());
                });
                this.load_plugins(cx);
                this.toast("Reloading extension…");
            });
        })
        .detach();
    }

    pub fn set_plugin_provider_enabled(&mut self, plugin_id: String, provider_id: String, enabled: bool, cx: &mut Context<Self>) {
        let Some(rt) = self.plugins.iter().find(|p| p.manifest.id == plugin_id).map(|p| p.runtime.clone()) else {
            return;
        };
        self.bg(
            cx,
            move || rt.set_provider_enabled(&provider_id, enabled),
            move |this, res, cx| match res {
                Ok(providers) => {
                    if let Some(pl) = this.plugins.iter_mut().find(|p| p.manifest.id == plugin_id) {
                        pl.providers = providers;
                    }
                    cx.notify();
                }
                Err(e) => this.toast_error(format!("{e:#}")),
            },
        );
    }

    pub fn search_plugin(&mut self, cx: &mut Context<Self>) {
        let query = self.field_value("plugin_search", cx);
        if query.is_empty() {
            return;
        }
        let Some((plugin_id, provider_id)) = self.plugin_search_provider.clone() else {
            self.toast_error("No enabled plugin search provider selected");
            return;
        };
        let Some(rt) = self.plugins.iter().find(|p| p.manifest.id == plugin_id).map(|p| p.runtime.clone()) else {
            self.toast_error("Plugin is not loaded");
            return;
        };
        self.plugin_searching = true;
        cx.notify();
        self.bg(
            cx,
            move || rt.search(&provider_id, &query, 25),
            move |this, res, cx| {
                this.plugin_searching = false;
                match res {
                    Ok(tracks) => this.plugin_search_results = Some((plugin_id, tracks)),
                    Err(e) => {
                        if let Some(v) = e.downcast_ref::<providers::plugins::VerificationRequired>() {
                            if !v.auth_url.is_empty() {
                                let _ = open::that(&v.auth_url);
                            }
                            this.dialog = Some(crate::views::dialogs::DialogRequest::PluginVerify {
                                plugin_id: v.plugin_id.clone(),
                                provider_id: v.provider_id.clone(),
                                auth_url: v.auth_url.clone(),
                                tracks: Vec::new(),
                                quality: String::new(),
                            });
                        } else {
                            this.toast_error(format!("Plugin search failed: {e:#}"));
                        }
                    }
                }
                cx.notify();
            },
        );
    }

    /// The extension to play an extension song from directly, when its provider streams.
    pub fn plugin_stream_for(&self, track: &Track) -> Option<(Arc<providers::plugins::PluginRuntime>, providers::plugins::PluginTrack)> {
        // Songs from an earlier run (saved in an Anora playlist, the queue) are
        // rebuilt from their id: `plugin:<extension>:<provider>:<track id>`.
        let (plugin_id, pt) = match self.plugin_tracks.get(&track.video_id) {
            Some((id, pt)) => (id.clone(), pt.clone()),
            None => {
                let mut parts = track.video_id.strip_prefix("plugin:")?.splitn(3, ':');
                let (plugin_id, provider_id, id) = (parts.next()?, parts.next()?, parts.next()?);
                let pt = providers::plugins::PluginTrack {
                    id: id.into(),
                    name: track.title.clone(),
                    artists: track.artist_line(),
                    album_name: track.album.as_ref().map(|a| a.name.clone()).unwrap_or_default(),
                    duration_ms: track.duration_sec.map(|d| i64::from(d) * 1000).unwrap_or(0),
                    cover_url: track.thumbnail.clone().unwrap_or_default(),
                    provider_id: provider_id.into(),
                    explicit: track.explicit,
                    ..Default::default()
                };
                (plugin_id.to_string(), pt)
            }
        };
        let plugin = self.plugins.iter().find(|p| p.manifest.id == plugin_id)?;
        plugin.providers.iter().any(|pr| pr.id == pt.provider_id && pr.enabled && pr.has_stream).then(|| (plugin.runtime.clone(), pt))
    }

    /// Extension providers that find lyrics, as (extension, provider id).
    /// Every enabled provider that plays songs (`has_stream` with search), for
    /// songs YouTube won't play.
    pub fn plugin_streamers(&self) -> Vec<(Arc<providers::plugins::PluginRuntime>, String)> {
        self.plugins
            .iter()
            .flat_map(|p| p.providers.iter().filter(|pr| pr.enabled && pr.has_stream && pr.has_search).map(|pr| (p.runtime.clone(), pr.id.clone())))
            .collect()
    }

    /// Tells the extensions that asked for `kind` (manifest `events`), off the UI thread.
    pub fn notify_extensions(&self, kind: &'static str, track: &Track) {
        let targets: Vec<_> = self.plugins.iter().filter(|p| p.manifest.events.iter().any(|e| e == kind)).map(|p| p.runtime.clone()).collect();
        if targets.is_empty() {
            return;
        }
        let t = extension_track(track);
        std::thread::spawn(move || {
            for rt in targets {
                if let Err(e) = rt.event(kind, &t) {
                    log::info!("extension {} event {kind}: {e:#}", rt.manifest.id);
                }
            }
        });
    }

    /// Runs a provider's song-menu action and shows what it answers.
    pub fn run_plugin_action(&mut self, plugin_id: String, provider_id: String, action_id: String, track: Track, cx: &mut Context<Self>) {
        let Some(rt) = self.plugins.iter().find(|p| p.manifest.id == plugin_id).map(|p| p.runtime.clone()) else { return };
        let t = extension_track(&track);
        self.bg(cx, move || rt.action(&provider_id, &action_id, &t), |this, res, _| match res {
            Ok(r) => {
                if !r.open_url.is_empty() && (r.open_url.starts_with("https://") || r.open_url.starts_with("http://")) {
                    let _ = open::that(&r.open_url);
                }
                if !r.message.is_empty() {
                    this.toast(r.message);
                }
            }
            Err(e) => this.toast_error(format!("{e:#}")),
        });
    }

    /// Lists the playlists of every enabled provider of `plugin_id` that has them.
    pub fn load_plugin_playlists(&mut self, plugin_id: String, cx: &mut Context<Self>) {
        let Some(pl) = self.plugins.iter().find(|p| p.manifest.id == plugin_id) else { return };
        let rt = pl.runtime.clone();
        let provs: Vec<String> = pl.providers.iter().filter(|pr| pr.enabled && pr.has_playlists).map(|pr| pr.id.clone()).collect();
        self.plugin_playlists = None;
        self.plugin_playlist_open = None;
        self.plugin_playlists_loading = true;
        self.bg(
            cx,
            move || -> Result<Vec<(String, providers::plugins::PluginPlaylist)>> {
                let mut all = Vec::new();
                for prov in provs {
                    all.extend(rt.playlists(&prov)?.into_iter().map(|p| (prov.clone(), p)));
                }
                Ok(all)
            },
            move |this, res, _| {
                this.plugin_playlists_loading = false;
                match res {
                    Ok(list) => this.plugin_playlists = Some((plugin_id, list)),
                    Err(e) => this.toast_error(format!("Couldn't list playlists: {e:#}")),
                }
            },
        );
        cx.notify();
    }

    /// Opens one of an extension's playlists.
    pub fn open_plugin_playlist(&mut self, plugin_id: String, provider_id: String, playlist: providers::plugins::PluginPlaylist, cx: &mut Context<Self>) {
        let Some(rt) = self.plugins.iter().find(|p| p.manifest.id == plugin_id).map(|p| p.runtime.clone()) else { return };
        self.plugin_playlists_loading = true;
        let (prov, id) = (provider_id.clone(), playlist.id.clone());
        self.bg(cx, move || rt.playlist_tracks(&prov, &id), move |this, res, _| {
            this.plugin_playlists_loading = false;
            match res {
                Ok(tracks) => this.plugin_playlist_open = Some((plugin_id, playlist, tracks)),
                Err(e) => this.toast_error(format!("Couldn't open the playlist: {e:#}")),
            }
        });
        cx.notify();
    }

    /// Saves the open extension playlist as an Anora playlist of the same name.
    pub fn import_plugin_playlist(&mut self, cx: &mut Context<Self>) {
        let Some((plugin_id, pl, tracks)) = self.plugin_playlist_open.clone() else { return };
        let id = match self.db.create_anora_playlist(&pl.name) {
            Ok(id) => id,
            Err(e) => return self.toast_error(format!("{e:#}")),
        };
        for t in &tracks {
            let track = self.plugin_track_to_track(&plugin_id, t);
            if let Err(e) = self.db.add_to_anora_playlist(id, &track) {
                return self.toast_error(format!("{e:#}"));
            }
        }
        self.toast(format!("Saved “{}” with {} songs", pl.name, tracks.len()));
        self.refresh_anora_playlists(cx);
        self.navigate(Route::AnoraPlaylist { id }, cx);
    }

    pub fn plugin_lyrics_sources(&self) -> Vec<(Arc<providers::plugins::PluginRuntime>, String)> {
        self.plugins
            .iter()
            .flat_map(|p| p.providers.iter().filter(|pr| pr.enabled && pr.has_lyrics).map(|pr| (p.runtime.clone(), pr.id.clone())))
            .collect()
    }

    pub fn plugin_track_to_track(&mut self, plugin_id: &str, t: &providers::plugins::PluginTrack) -> Track {
        let video_id = format!("plugin:{}:{}:{}", plugin_id, t.provider_id, t.id);
        self.plugin_tracks.insert(video_id.clone(), (plugin_id.to_string(), t.clone()));
        let artists = if t.artists.is_empty() {
            Vec::new()
        } else {
            t.artists
                .split(',')
                .map(|a| model::ArtistRef {
                    name: a.trim().to_string(),
                    id: None,
                })
                .collect()
        };
        Track {
            video_id,
            title: t.name.clone(),
            artists,
            album: if t.album_name.is_empty() {
                None
            } else {
                Some(model::AlbumRef {
                    name: t.album_name.clone(),
                    id: None,
                })
            },
            duration_sec: (t.duration_ms > 0).then(|| (t.duration_ms / 1000) as u32),
            thumbnail: (!t.cover_url.is_empty()).then(|| t.cover_url.clone()),
            explicit: t.explicit,
            index: (t.track_number > 0).then(|| t.track_number as u32),
            plays: None,
            unavailable: None,
            local_path: None,
            video: None,
        }
    }

    pub fn open_plugin_download(&mut self, tracks: Vec<Track>, cx: &mut Context<Self>) {
        if tracks.is_empty() {
            self.toast("Nothing to download");
            return;
        }
        let download_exts: Vec<(String, providers::plugins::PluginProvider)> = self
            .plugins
            .iter()
            .flat_map(|pl| {
                pl.providers
                    .iter()
                    .filter(|pr| pr.enabled && pr.has_download)
                    .map(|pr| (pl.manifest.id.clone(), pr.clone()))
            })
            .collect();
        if download_exts.is_empty() && !(tracks.len() == 1 && !tracks[0].video_id.contains(':')) {
            self.toast_error("No enabled plugin download providers found");
            return;
        }
        let valid_provider = self.plugin_dl_provider.as_ref().is_some_and(|(pl, pr)| {
            pl == "__youtube__" || download_exts.iter().any(|(pl2, pr2)| pl2 == pl && &pr2.id == pr)
        });
        if !valid_provider {
            if let Some((pl, pr)) = download_exts.first() {
                self.plugin_dl_provider = Some((pl.clone(), pr.id.clone()));
                self.plugin_dl_quality = pr.quality_options.first().map(|q| q.id.clone());
            } else {
                self.plugin_dl_provider = Some(("__youtube__".into(), "__youtube__".into()));
                self.plugin_dl_quality = None;
            }
        }
        self.dialog = Some(crate::views::dialogs::DialogRequest::PluginDownload(tracks));
        cx.notify();
    }

    pub fn download_with_plugin(
        &mut self,
        tracks: Vec<Track>,
        plugin_id: String,
        provider_id: String,
        quality: String,
        cx: &mut Context<Self>,
    ) {
        if plugin_id == "__youtube__" {
            for t in tracks {
                if !t.video_id.contains(':') {
                    self.download(t, cx);
                }
            }
            return;
        }
        let Some(rt) = self.plugins.iter().find(|p| p.manifest.id == plugin_id).map(|p| p.runtime.clone()) else {
            self.toast_error("Plugin is not loaded");
            return;
        };
        let folder = self
            .settings
            .downloads
            .folder
            .clone()
            .map(std::path::PathBuf::from)
            .unwrap_or_else(storage::default_download_dir);
        let embed_metadata = self.settings.downloads.embed_artwork;
        let embed_lyrics = self.settings.downloads.embed_lyrics;
        let yt = self.yt.clone();
        let db = self.db.clone();
        let lyric_sources = self.settings.lyrics.enabled_sources();

        let tracks_retry = tracks.clone();
        let qual_retry = quality.clone();
        let mut jobs = Vec::new();
        for track in tracks {
            if track.local_path.is_some() {
                continue;
            }
            let id = track.video_id.clone();
            self.downloads.insert(id.clone(), DownloadState::Running(0.25));
            let meta = self.plugin_tracks.get(&id).map(|(_, m)| m.clone());
            let (source_provider, raw_track_id, isrc, album_artist, release_date, extra) =
                if let Some(m) = meta {
                    (m.provider_id, m.id, m.isrc, m.album_artist, m.release_date, m.extra)
                } else {
                    (
                        String::new(),
                        String::new(),
                        String::new(),
                        String::new(),
                        String::new(),
                        serde_json::json!({
                            "spotify_id": track.video_id.strip_prefix("spotify:").unwrap_or("")
                        }),
                    )
                };
            let req = providers::plugins::PluginDownloadRequest {
                provider_id: provider_id.clone(),
                quality: quality.clone(),
                output_dir: folder.clone(),
                embed_metadata,
                embed_lyrics,
                track_id: raw_track_id,
                title: track.title.clone(),
                artist: track.artist_line(),
                album: track.album.as_ref().map(|a| a.name.clone()).unwrap_or_default(),
                album_artist,
                cover_url: track.thumbnail.clone().unwrap_or_default(),
                duration_ms: track.duration_sec.unwrap_or(0) as i64 * 1000,
                track_number: track.index.unwrap_or(0) as i64,
                release_date,
                isrc,
                source_provider,
                item_id: id.clone(),
                extra,
            };
            jobs.push((id, req));
        }

        if jobs.is_empty() {
            self.toast("Nothing to download");
            return;
        }
        let count = jobs.len();
        self.toast(format!("Downloading {count} {} via {provider_id}…", if count == 1 { "track" } else { "tracks" }));
        cx.notify();

        self.bg(
            cx,
            move || -> Vec<(String, Result<()>)> {
                fn main_artist_only(raw: &str) -> String {
                    let s = raw.trim();
                    for sep in [",", " & ", " feat. ", " ft. ", " featuring ", " with ", " / ", ";"] {
                        if let Some((first, _)) = s.split_once(sep) {
                            let f = first.trim();
                            if !f.is_empty() {
                                return f.to_string();
                            }
                        }
                    }
                    s.to_string()
                }

                let mut results = Vec::with_capacity(jobs.len());
                for (id, req) in jobs {
                    let res = (|| -> Result<()> {
                        let outcome = rt.download(&req)?;
                        let main_artist = main_artist_only(&req.artist);
                        let lyrics = {
                            let q = providers::lyrics::LyricsTrack {
                                video_id: id.clone(),
                                title: req.title.clone(),
                                artist: main_artist.clone(),
                                duration_ms: req.duration_ms.max(0) as u64,
                                album: (!req.album.is_empty()).then(|| req.album.clone()),
                            };
                            providers::lyrics::lookup(yt.clone(), &q, &lyric_sources, true, |_, _| {})
                                .map(|r| r.to_lrc())
                        };
                        if let Some(lrc) = &lyrics {
                            let _ = std::fs::write(outcome.file_path.with_extension("lrc"), lrc);
                        }
                        let year = req.release_date.get(..4).and_then(|y| y.parse::<u32>().ok());
                        let meta = providers::download::DownloadMeta {
                            video_id: id.clone(),
                            title: req.title.clone(),
                            artist: main_artist.clone(),
                            album: (!req.album.is_empty()).then(|| req.album.clone()),
                            album_artist: Some(main_artist),
                            track_no: (req.track_number > 0).then(|| req.track_number as u32),
                            year,
                            artwork_url: (!req.cover_url.is_empty()).then(|| req.cover_url.clone()),
                            lyrics,
                        };
                        if let Err(e) = providers::download::tag_file(&outcome.file_path, &meta) {
                            log::warn!("Plugin tag_file failed: {e:#}");
                        }
                        let file = providers::local::read_file(
                            &outcome.file_path,
                            &storage::covers_dir(),
                        )
                        .context("reading downloaded file")?;
                        db.upsert_local(&local_row(providers::local::ScannedFile {
                            source_id: Some(id.clone()),
                            ..file
                        }))?;
                        Ok(())
                    })();
                    results.push((id, res));
                }
                results
            },
            move |this, results, cx| {
                let mut ok_count = 0usize;
                let mut last_err = None;
                let mut verify_req: Option<providers::plugins::VerificationRequired> = None;
                for (id, res) in results {
                    match res {
                        Ok(()) => {
                            this.downloads.insert(id, DownloadState::Done);
                            ok_count += 1;
                        }
                        Err(e) => {
                            this.downloads.insert(id, DownloadState::Failed);
                            if verify_req.is_none() {
                                if let Some(v) = e.downcast_ref::<providers::plugins::VerificationRequired>() {
                                    verify_req = Some(v.clone());
                                    continue;
                                }
                            }
                            last_err = Some(format!("{e:#}"));
                        }
                    }
                }
                this.pages.retain(|k, _| !k.contains("Downloads") && !k.contains("Local"));
                this.refresh_plugin_downloaded(cx);
                if let Some(v) = verify_req {
                    if !v.auth_url.is_empty() {
                        let _ = open::that(&v.auth_url);
                    }
                    this.dialog = Some(crate::views::dialogs::DialogRequest::PluginVerify {
                        plugin_id: v.plugin_id,
                        provider_id: v.provider_id,
                        auth_url: v.auth_url,
                        tracks: tracks_retry,
                        quality: qual_retry,
                    });
                } else if let Some(err) = last_err {
                    this.toast_error(format!("Plugin download failed: {err}"));
                } else if ok_count > 0 {
                    this.toast(format!("Downloaded {ok_count} {}", if ok_count == 1 { "track" } else { "tracks" }));
                }
                cx.notify();
            },
        );
    }

    pub fn refresh_plugin_downloaded(&mut self, cx: &mut Context<Self>) {
        let db = self.db.clone();
        self.bg(
            cx,
            move || -> Result<Vec<Track>> {
                let rows = db.downloads()?;
                Ok(rows
                    .into_iter()
                    .filter(|r| r.source_id.as_deref().is_some_and(|s| s.starts_with("plugin:")))
                    .map(|r| r.to_track())
                    .collect())
            },
            |this, res, cx| {
                if let Ok(tracks) = res {
                    this.plugin_downloaded = tracks;
                    cx.notify();
                }
            },
        );
    }
}

/// The browser extension's files, built into the app so it can always hand them out.
const EXTENSION_FILES: &[(&str, &[u8])] = &[
    ("manifest.json", include_bytes!("../../../extension/manifest.json")),
    ("background.js", include_bytes!("../../../extension/background.js")),
    ("popup.html", include_bytes!("../../../extension/popup.html")),
    ("popup.css", include_bytes!("../../../extension/popup.css")),
    ("popup.js", include_bytes!("../../../extension/popup.js")),
    ("icon/16.png", include_bytes!("../../../extension/icon/16.png")),
    ("icon/32.png", include_bytes!("../../../extension/icon/32.png")),
    ("icon/48.png", include_bytes!("../../../extension/icon/48.png")),
    ("icon/128.png", include_bytes!("../../../extension/icon/128.png")),
];

/// Opens `dir` in the system file manager.
///
/// On Linux, clears `LD_LIBRARY_PATH` (so AppImage-bundled libraries don't
/// interfere with host openers) and falls back through `xdg-open`, `gio open`,
/// and common file managers when `inode/directory` isn't configured (e.g.
/// minimal Hyprland/Sway setups).
pub fn open_folder(dir: &std::path::Path) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        let dir = dir.to_path_buf();
        std::thread::spawn(move || {
            let run = |bin: &str, args: &[&std::ffi::OsStr]| -> bool {
                std::process::Command::new(bin)
                    .args(args)
                    .env_remove("LD_LIBRARY_PATH")
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success())
            };
            let p = dir.as_os_str();
            if run("xdg-open", &[p]) || run("gio", &[std::ffi::OsStr::new("open"), p]) {
                return;
            }
            for fm in ["nautilus", "dolphin", "thunar", "nemo", "pcmanfm", "caja"] {
                if std::process::Command::new(fm)
                    .arg(p)
                    .env_remove("LD_LIBRARY_PATH")
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .is_ok()
                {
                    return;
                }
            }
        });
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    {
        open::that_detached(dir).with_context(|| format!("opening {}", dir.display()))
    }
}

/// Writes the extension to the data folder and opens it, for "Load unpacked".
pub fn export_extension() -> Result<std::path::PathBuf> {
    let dir = storage::data_dir().join("browser-extension");
    for (name, bytes) in EXTENSION_FILES {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, bytes)?;
    }
    let _ = open_folder(&dir);
    Ok(dir)
}

pub fn open_url(url: &str) -> Result<()> {
    open::that_detached(url).with_context(|| format!("opening {url}"))
}

/// The Spotify library, read the way the account is signed in: a developer
/// app's OAuth through the Web API, else the browser's session through the
/// web player's own queries (the Web API rate-limits that token at once).
/// How many Spotify songs are looked up on YouTube Music at once (the web
/// app's MATCH_PARALLELISM).
const MATCHES_AT_ONCE: usize = 6;
// The key's "2": matches made before artists had to agree are dropped.
const MATCH_FOUND_TTL: i64 = 30 * 24 * 3600;
const MATCH_MISSING_TTL: i64 = 24 * 3600;

/// The local library, keyed for finding a Spotify song among the user's files.
pub(crate) struct LocalIndex(Vec<(String, String, u32, Track)>);

impl LocalIndex {
    pub(crate) fn new(db: &storage::Database) -> Self {
        let files = db.local_tracks().unwrap_or_default();
        Self(
            files
                .iter()
                .map(|f| (match_title(&f.title), providers::youtube::fold_title(&f.artist), f.duration_sec, f.to_track()))
                .collect(),
        )
    }

    /// The user's file of `t`: the same title, an artist of the song named in
    /// the file's artist, and the same length within 3 s when both are known.
    fn find(&self, t: &providers::spotify::SpotifyTrack) -> Option<Track> {
        self.find_by(&t.title, &t.artists, t.duration_sec)
    }

    /// The user's file of a YouTube song.
    pub(crate) fn find_track(&self, t: &Track) -> Option<Track> {
        let artists: Vec<String> = t.artists.iter().map(|a| a.name.clone()).collect();
        self.find_by(&t.title, &artists, t.duration_sec.unwrap_or(0))
    }

    fn find_by(&self, title: &str, artists: &[String], duration_sec: u32) -> Option<Track> {
        if self.0.is_empty() {
            return None;
        }
        let title = match_title(title);
        let artists: Vec<String> = artists.iter().map(|a| providers::youtube::fold_title(a)).filter(|a| !a.is_empty()).collect();
        self.0
            .iter()
            .find(|(ft, fa, fd, _)| {
                *ft == title
                    && artists.iter().any(|a| fa.contains(a.as_str()))
                    && (*fd == 0 || duration_sec == 0 || fd.abs_diff(duration_sec) <= 3)
            })
            .map(|(_, _, _, track)| track.clone())
    }
}

/// A title for matching: Spotify's " - Remastered 2011" and labels like
/// "(feat. …)" taken off, look-alike letters folded.
fn match_title(title: &str) -> String {
    let lower = title.to_lowercase();
    let cut = lower.find(" - ").filter(|&i| lower[i..].contains("remaster")).unwrap_or(title.len());
    providers::youtube::song_title_key(&title[..cut])
}

/// A Spotify song's remembered YouTube Music match: `Some(None)` when it was
/// looked up and not found, `None` when it was never looked up.
fn remembered_match(db: &storage::Database, spotify_id: &str) -> Option<Option<Track>> {
    let v = db.cache_get(&format!("spotify-match2:{spotify_id}"))?;
    // "none" since 1.0.10. Older misses ("missing", "miss") are asked again:
    // many were empty answers to a burst of searches, or searches made as the
    // signed-in account, which YouTube Music answers with fewer songs.
    if v == "none" {
        return Some(None);
    }
    if v == "missing" || v == "miss" {
        return None;
    }
    serde_json::from_str::<Track>(&v).ok().map(Some)
}

fn remember_match(db: &storage::Database, spotify_id: &str, found: Option<&Track>) {
    let key = format!("spotify-match2:{spotify_id}");
    let stored = match found {
        Some(t) => serde_json::to_string(t).ok().map(|v| (v, MATCH_FOUND_TTL)),
        None => Some(("none".to_string(), MATCH_MISSING_TTL)),
    };
    if let Some((v, ttl)) = stored {
        let _ = db.cache_put(&key, &v, ttl);
    }
}

pub fn spotify_library(client: Option<&str>) -> Result<Box<dyn providers::spotify::Library>> {
    use providers::spotify::{Spotify, WebLibrary};
    if auth::spotify::signed_in() {
        if let Some(client) = client {
            if let Some(token) = auth::spotify::access_token(client)? {
                return Ok(Box::new(Spotify::new(token)));
            }
        }
    }
    if auth::spotify_web::signed_in() {
        return Ok(Box::new(WebLibrary::new(Box::new(|op, vars| auth::spotify_web::gql(op, vars)))));
    }
    Err(anyhow!("Sign in to Spotify to import your playlists: pair the Anora browser extension in Settings › Account, or sign in there with a client ID."))
}

#[cfg(test)]
mod local_match_tests {
    use super::{LocalIndex, match_title};
    use model::Track;

    fn file(title: &str, artist: &str, secs: u32) -> (String, String, u32, Track) {
        let t = Track {
            video_id: format!("local:{title}"),
            title: title.into(),
            artists: vec![model::ArtistRef { name: artist.into(), id: None }],
            album: None,
            duration_sec: Some(secs),
            explicit: false,
            thumbnail: None,
            index: None,
            plays: None,
            unavailable: None,
            local_path: Some(format!("C:/m/{title}.flac")),
            video: Some(false),
        };
        (match_title(title), providers::youtube::fold_title(artist), secs, t)
    }

    fn song(title: &str, artists: &[&str], secs: u32) -> providers::spotify::SpotifyTrack {
        providers::spotify::SpotifyTrack { id: "x".into(), title: title.into(), artists: artists.iter().map(|a| a.to_string()).collect(), album: None, duration_sec: secs, explicit: false, image: None }
    }

    #[test]
    fn finds_the_users_file() {
        let index = LocalIndex(vec![file("Бетховен", "Платина, Scally Milano", 156), file("Creep", "Radiohead", 238)]);
        assert!(index.find(&song("Бетховен", &["Платина", "Scally Milano"], 157)).is_some());
        assert!(index.find(&song("Creep - Remastered 2008", &["Radiohead"], 239)).is_some());
        // Another artist's song of that name, or another cut of it, is not the file.
        assert!(index.find(&song("Creep", &["Rain Paris"], 238)).is_none());
        assert!(index.find(&song("Creep", &["Radiohead"], 290)).is_none());
        assert!(index.find(&song("Creep (Acoustic)", &["Radiohead"], 238)).is_none());
    }
}

/// A library row for a file read from disk.
fn local_row(f: providers::local::ScannedFile) -> LocalTrack {
    LocalTrack {
        path: f.path,
        title: f.title,
        artist: f.artist,
        album: f.album,
        album_artist: f.album_artist,
        track_no: f.track_no,
        disc_no: f.disc_no,
        year: f.year,
        genre: f.genre,
        duration_sec: f.duration_sec,
        codec: f.codec,
        sample_rate_hz: f.sample_rate_hz,
        bit_depth: f.bit_depth,
        bitrate_kbps: f.bitrate_kbps,
        channels: f.channels,
        artwork: f.artwork,
        modified: f.modified,
        source_id: f.source_id,
    }
}

/// The first year (19xx or 20xx) in an album page's subtitle, e.g. "Album • 2016".
fn year_in(text: &str) -> Option<u32> {
    text.split(|c: char| !c.is_ascii_digit()).filter(|w| w.len() == 4).filter_map(|w| w.parse().ok()).find(|y| (1900..2100).contains(y))
}

#[cfg(test)]
mod download_tests {
    #[test]
    fn year_from_album_subtitle() {
        assert_eq!(super::year_in("Album • 2016"), Some(2016));
        assert_eq!(super::year_in("EP • Frank Ocean • 12 songs"), None);
    }
}

// ---- Anora playlists ------------------------------------------------------------------

impl crate::app::Anora {
    fn refresh_anora_playlists(&mut self, cx: &mut Context<Self>) {
        self.anora_playlists = self.db.anora_playlists().unwrap_or_default();
        self.pages.retain(|_, page| !matches!(page, Page::AnoraPlaylist { .. }));
        self.ensure_page(cx);
        cx.notify();
    }

    /// Creates a playlist (adding `add` to it) or renames one.
    pub fn save_anora_playlist_name(&mut self, rename: Option<i64>, name: String, add: Option<Track>, cx: &mut Context<Self>) {
        match rename {
            Some(id) => {
                if let Err(e) = self.db.rename_anora_playlist(id, &name) {
                    return self.toast_error(format!("{e:#}"));
                }
                self.refresh_anora_playlists(cx);
            }
            None => match self.db.create_anora_playlist(&name) {
                Ok(id) => match add {
                    Some(track) => self.add_to_anora_playlist(id, track, cx),
                    None => {
                        self.refresh_anora_playlists(cx);
                        self.navigate(Route::AnoraPlaylist { id }, cx);
                    }
                },
                Err(e) => self.toast_error(format!("{e:#}")),
            },
        }
    }

    pub fn add_to_anora_playlist(&mut self, id: i64, track: Track, cx: &mut Context<Self>) {
        let name = self.db.anora_playlist(id).ok().flatten().map(|(n, _)| n).unwrap_or_default();
        match self.db.add_to_anora_playlist(id, &track) {
            Ok(true) => self.toast(&format!("Added to {name}")),
            Ok(false) => self.toast(&format!("{name} already has that song")),
            Err(e) => return self.toast_error(format!("{e:#}")),
        }
        self.refresh_anora_playlists(cx);
    }

    pub fn remove_from_anora_playlist(&mut self, id: i64, video_id: &str, cx: &mut Context<Self>) {
        if let Err(e) = self.db.remove_from_anora_playlist(id, video_id) {
            return self.toast_error(format!("{e:#}"));
        }
        self.refresh_anora_playlists(cx);
    }

    pub fn delete_anora_playlist(&mut self, id: i64, cx: &mut Context<Self>) {
        if let Err(e) = self.db.delete_anora_playlist(id) {
            return self.toast_error(format!("{e:#}"));
        }
        if matches!(self.route(), Route::AnoraPlaylist { id: shown } if *shown == id) {
            self.navigate(Route::Home, cx);
        }
        self.toast("Playlist deleted");
        self.refresh_anora_playlists(cx);
    }
}

// ---- moving playlists to YouTube Music ----------------------------------------------------

impl crate::app::Anora {
    /// Creates a private YouTube Music playlist of `tracks`' YouTube songs, then opens it.
    /// Rows without one (unmatched Spotify songs, files that weren't downloaded) are left out.
    pub fn copy_to_youtube(&mut self, name: String, tracks: &[Track], cx: &mut Context<Self>) {
        if !self.yt.signed_in() {
            return self.toast("Sign in to YouTube Music in Settings › Account first");
        }
        let ids: Vec<String> = youtube_ids(tracks);
        if ids.is_empty() {
            return self.toast("None of these songs are on YouTube Music");
        }
        let (total, found) = (tracks.len(), ids.len());
        self.toast(format!("Copying {found} songs to YouTube Music…"));
        let yt = self.yt.clone();
        self.bg(cx, move || yt.create_playlist(&name, &ids), move |this, res, cx| match res {
            Ok(id) => {
                this.toast(if found == total { format!("Copied all {total} songs to YouTube Music") } else { format!("Copied {found} of {total} songs to YouTube Music") });
                this.pages.retain(|k, _| !k.contains("Library"));
                this.navigate(Route::Playlist { id }, cx);
            }
            Err(e) => this.toast_error(format!("Couldn't create the playlist: {e:#}")),
        });
    }
}

/// The YouTube videoIds among `tracks`, in order, once each: matched songs, and
/// downloads (whose rows carry the id they came from).
fn youtube_ids(tracks: &[Track]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    tracks
        .iter()
        .filter(|t| t.playable() && !t.video_id.contains(':') && !t.video_id.is_empty())
        .filter(|t| seen.insert(t.video_id.clone()))
        .map(|t| t.video_id.clone())
        .collect()
}

#[cfg(test)]
mod transfer_tests {
    #[test]
    fn only_youtube_songs_are_copied() {
        let song = |id: &str| -> model::Track { serde_json::from_value(serde_json::json!({ "video_id": id, "title": id, "artists": [], "explicit": false })).unwrap() };
        let mut missing = song("abc");
        missing.unavailable = Some(model::Unavailable::Missing);
        let tracks = vec![song("dQw4w9WgXcQ"), song("local:C:/a.flac"), song("spotify:1"), missing, song("dQw4w9WgXcQ"), song("x1")];
        assert_eq!(super::youtube_ids(&tracks), ["dQw4w9WgXcQ", "x1"]);
    }
}

/// Anora's song as extensions see it in `event` and `action`.
fn extension_track(t: &Track) -> serde_json::Value {
    serde_json::json!({
        "video_id": t.video_id,
        "title": t.title,
        "artist": t.artist_line(),
        "album": t.album.as_ref().map(|a| a.name.clone()),
        "duration_ms": t.duration_sec.map(|d| u64::from(d) * 1000),
        "file_path": t.local_path,
    })
}
