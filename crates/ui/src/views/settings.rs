//! Settings (web `routes/settings/*`), every page wired to `state::Settings`,
//! the keychain, or a service.

use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use state::ui::{Route, SettingsSection};
use state::{ActivityKind, DownloadQuality, EqPreset, FullScreenTheme, LyricsSize, ThemePreference};

use super::widgets::*;
use crate::app::{Anora, Knob};
use crate::theme::{TypeExt as _, size, ty};

// Settings search: while a query is set, `row` keeps only the rows whose
// title or description has it, and `group` drops groups left empty. Rows are
// built before their group, so a count since the last group says how many
// of its rows were kept.
thread_local! {
    static QUERY: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    static KEPT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SECTION_KEPT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn searching() -> bool {
    QUERY.with(|q| !q.borrow().is_empty())
}

fn fold(s: &str) -> String {
    providers::youtube::fold_title(s)
}

fn group(app: &Anora, title: &str, rows: Vec<AnyElement>) -> AnyElement {
    if searching() {
        let kept = KEPT.with(|k| k.replace(0));
        if kept == 0 {
            return div().into_any_element();
        }
        SECTION_KEPT.with(|s| s.set(s.get() + kept));
    }
    let p = app.palette;
    div()
        .flex()
        .flex_col()
        .pb(px(26.0))
        .child(div().pb(px(8.0)).ty(ty::TITLE_3_EMPHASIZED).text_color(p.primary).child(title.to_string()))
        .child(div().flex().flex_col().rounded(px(size::R_ART_LARGE)).bg(p.shelf_bg).px(px(16.0)).children(rows))
        .into_any_element()
}

fn row(app: &Anora, title: &str, detail: &str, control: AnyElement) -> AnyElement {
    if searching() {
        let hit = QUERY.with(|q| {
            let q = q.borrow();
            q.split_whitespace().all(|w| fold(title).contains(w) || fold(detail).contains(w))
        });
        if !hit {
            return div().into_any_element();
        }
        KEPT.with(|k| k.set(k.get() + 1));
    }
    let p = app.palette;
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.0))
        .min_h(px(48.0))
        .py(px(8.0))
        .border_b_1()
        .border_color(p.divider)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(div().ty(ty::BODY).text_color(p.primary).child(title.to_string()))
                .when(!detail.is_empty(), |d| d.child(div().ty(ty::FOOTNOTE).text_color(p.secondary).child(detail.to_string()))),
        )
        .child(control)
        .into_any_element()
}

fn text(app: &Anora, s: impl Into<SharedString>) -> AnyElement {
    div().ty(ty::BODY).text_color(app.palette.secondary).child(s.into()).into_any_element()
}

impl Anora {
    pub(crate) fn field(&self, key: &'static str, width: f32) -> AnyElement {
        match self.fields.get(key) {
            Some(f) => div().w(px(width)).child(Input::new(f).cleanable(true)).into_any_element(),
            None => div().into_any_element(),
        }
    }

    pub fn render_settings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let section = match self.route() {
            Route::SettingsPage { section } => Some(*section),
            _ => None,
        };
        let p = self.palette;
        let Some(section) = section else {
            let search = self.fields.get("settings_search").map(|f| {
                div()
                    .pb(px(14.0))
                    .w(px(320.0))
                    .child(
                        Input::new(f)
                            .prefix(svg_icon("search", 13.0, p.secondary))
                            .cleanable(true)
                            .h(px(32.0))
                            .rounded(px(1000.0))
                            .ty(ty::BODY)
                            .border_color(p.search_border)
                            .bg(p.page_bg),
                    )
            });
            let query = fold(self.field_value("settings_search", cx).trim());
            if !query.is_empty() {
                return div()
                    .flex()
                    .flex_col()
                    .max_w(px(760.0))
                    .child(page_title(self, "Settings"))
                    .children(search)
                    .children(self.settings_search_results(&query, cx))
                    .into_any_element();
            }
            // The index: one row per page, as the web settings home.
            let rows: Vec<AnyElement> = crate::app::settings_sections()
                .into_iter()
                .enumerate()
                .map(|(i, s)| {
                    let icon_name = match s {
                        SettingsSection::Account => "user-round",
                        SettingsSection::Playback => "play",
                        SettingsSection::Equalizer => "sliders-horizontal",
                        SettingsSection::Content => "music",
                        SettingsSection::Appearance => "sun",
                        SettingsSection::Library => "hard-drive",
                        SettingsSection::Downloads => "download",
                        SettingsSection::Extensions => "plug",
                        SettingsSection::Scrobbling => "audio-lines",
                        SettingsSection::Discord => "gamepad-2",
                        SettingsSection::ListenTogether => "headphones",
                        SettingsSection::Wrapped => "sparkles",
                        SettingsSection::EditedSongs => "pencil",
                        SettingsSection::Desktop => "monitor",
                    };
                    div()
                        .id(("settings", i))
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .h(px(44.0))
                        .px(px(12.0))
                        .rounded(px(size::R_NAV))
                        .cursor_pointer()
                        .hover(move |d| d.bg(p.hover))
                        .child(div().size(px(26.0)).rounded(px(6.0)).bg(p.key_bg).flex().items_center().justify_center().child(svg_icon(icon_name, 14.0, gpui_kit::white())))
                        .child(div().flex_1().ty(ty::TITLE_3).text_color(p.primary).child(s.title()))
                        .child(svg_icon("chevron-right", 14.0, p.tertiary))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.navigate(Route::SettingsPage { section: s }, cx)))
                        .into_any_element()
                })
                .collect();
            return div().flex().flex_col().max_w(px(720.0)).child(page_title(self, "Settings")).children(search).children(rows).into_any_element();
        };
        let body = self.settings_section_body(section, cx);
        div()
            .flex()
            .flex_col()
            .max_w(px(760.0))
            .child(
                div()
                    .id("settings-back")
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    // Below the window's drag strip, where the page titles' text starts.
                    .mt(px(super::title_bar::DRAG_HEIGHT + 8.0))
                    .w_full()
                    .max_w(px(120.0))
                    .ty(ty::BODY)
                    .text_color(p.key)
                    .cursor_pointer()
                    .child(svg_icon("chevron-left", 13.0, p.key))
                    .child("Settings")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.navigate(Route::Settings, cx))),
            )
            .child(page_title(self, section.title()).pt(px(6.0)))
            .children(body)
            .into_any_element()
    }

    /// Every page's rows that match, under each page's name (which opens it).
    fn settings_search_results(&mut self, query: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let mut out = Vec::new();
        for (i, section) in crate::app::settings_sections().into_iter().enumerate() {
            QUERY.with(|q| *q.borrow_mut() = query.to_string());
            KEPT.with(|k| k.set(0));
            SECTION_KEPT.with(|s| s.set(0));
            // A page whose name matches shows whole.
            let whole = fold(section.title()).contains(query);
            if whole {
                QUERY.with(|q| q.borrow_mut().clear());
            }
            let body = self.settings_section_body(section, cx);
            let kept = SECTION_KEPT.with(|s| s.get());
            QUERY.with(|q| q.borrow_mut().clear());
            if !whole && kept == 0 {
                continue;
            }
            out.push(
                div()
                    .id(("settings-hit", i))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .pt(px(8.0))
                    .pb(px(10.0))
                    .ty(ty::TITLE_2_EMPHASIZED)
                    .text_color(p.primary)
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.75))
                    .child(section.title())
                    .child(svg_icon("chevron-right", 14.0, p.tertiary))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.navigate(Route::SettingsPage { section }, cx)))
                    .into_any_element(),
            );
            out.extend(body);
        }
        if out.is_empty() {
            out.push(div().pt(px(24.0)).ty(ty::BODY).text_color(p.secondary).child("No settings match your search.").into_any_element());
        }
        out
    }

    fn settings_section_body(&mut self, section: SettingsSection, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match section {
            SettingsSection::Account => self.settings_account(cx),
            SettingsSection::Playback => self.settings_playback(cx),
            SettingsSection::Equalizer => self.settings_equalizer(cx),
            SettingsSection::Content => self.settings_content(cx),
            SettingsSection::Appearance => self.settings_appearance(cx),
            SettingsSection::Library => self.settings_library(cx),
            SettingsSection::Downloads => self.settings_downloads(cx),
            SettingsSection::Extensions => self.settings_extensions(cx),
            SettingsSection::Scrobbling => self.settings_scrobbling(cx),
            SettingsSection::Discord => self.settings_discord(cx),
            SettingsSection::ListenTogether => self.settings_listen_together(cx),
            SettingsSection::Wrapped => self.settings_wrapped(cx),
            SettingsSection::EditedSongs => self.settings_edited_songs(cx),
            SettingsSection::Desktop => self.settings_desktop(cx),
        }
    }

    fn settings_account(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let has_google_client = crate::services::google_client().is_some();
        let has_spotify_client = crate::services::spotify_client().is_some();

        // ---- Browser extension: the no-setup way in.
        let mut ext_rows = Vec::new();
        if let Some(browser) = self.bridge.as_ref().and_then(|b| b.pair_request()) {
            ext_rows.push(row(
                self,
                &format!("{browser} wants to pair"),
                "The Anora extension is asking to sign Anora in with that browser's sessions.",
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(pill_button("ext-refuse", None, "Don't Allow", false, self, |a, _, cx| a.refuse_pairing(cx), cx))
                    .child(pill_button("ext-allow", None, "Allow", true, self, |a, _, cx| a.allow_pairing(cx), cx))
                    .into_any_element(),
            ));
        }
        match (&self.bridge, self.bridge.as_ref().and_then(|b| b.pairing_code())) {
            (None, _) => ext_rows.push(row(
                self,
                "Browser extension unavailable",
                &format!("Anora couldn't listen on 127.0.0.1:{} ({}). Is another copy open?", auth::bridge::PORT, self.bridge_error.clone().unwrap_or_default()),
                div().into_any_element(),
            )),
            (Some(_), Some(code)) => {
                let copy = code.clone();
                ext_rows.push(row(
                    self,
                    &format!("Enter {code} in the extension"),
                    "Click the Anora extension in your browser's toolbar and paste or type this code. It works for five minutes.",
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(pill_button("ext-copy", Some("copy"), "Copy Code", true, self, move |a, _, cx| a.copy_pairing_code(copy.clone(), cx), cx))
                        .child(pill_button("ext-cancel", None, "Cancel", false, self, |a, _, cx| a.cancel_pairing(cx), cx))
                        .into_any_element(),
                ))
            }
            (Some(_), None) if auth::bridge::paired() => ext_rows.push(row(
                self,
                "Paired with your browser",
                "Anora signs in with your browser's YouTube Music and Spotify sessions, and follows when you sign in, out, or switch accounts there.",
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(pill_button("ext-repair", None, "Pair Again", false, self, |a, _, cx| a.begin_pairing(cx), cx))
                    .child(pill_button("ext-unpair", None, "Unpair", false, self, |a, _, cx| a.unpair_extension(cx), cx))
                    .into_any_element(),
            )),
            (Some(_), None) => ext_rows.push(row(
                self,
                "Sign in with your browser",
                "Install the Anora extension and open it while Anora runs: it asks to pair, and you allow it here. You're signed in to YouTube Music and Spotify with the accounts your browser uses. No client IDs or passwords.",
                pill_button("ext-pair", Some("link"), "Pair Extension", true, self, |a, _, cx| a.begin_pairing(cx), cx).into_any_element(),
            )),
        }
        ext_rows.push(row(
            self,
            "Get the extension",
            "Chrome, Edge or Brave: open chrome://extensions, turn on Developer mode, choose Load unpacked and pick this folder. Firefox: about:debugging › This Firefox › Load Temporary Add-on › manifest.json.",
            pill_button(
                "ext-folder",
                Some("folder-open"),
                "Show Folder",
                false,
                self,
                |a, _, cx| match crate::services::export_extension() {
                    Ok(dir) => {
                        let path = dir.to_string_lossy().into_owned();
                        cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                        a.toast(format!("Extension folder: {path} (copied to clipboard)"));
                    }
                    Err(e) => a.toast_error(format!("Couldn't write the extension: {e:#}")),
                },
                cx,
            )
            .into_any_element(),
        ));

        // ---- YouTube Music
        let mut yt_rows = Vec::new();
        match (self.accounts.youtube.clone(), self.accounts.google_code.clone()) {
            (Some(acc), _) => {
                let photo = artwork(self, acc.photo.as_deref(), 36.0, 18.0, true, cx);
                let detail = match (acc.handle.as_deref(), auth::google::from_browser()) {
                    (Some(h), true) => format!("{h} · from your browser"),
                    (None, true) => "Signed in from your browser".to_string(),
                    (Some(h), false) => h.to_string(),
                    (None, false) => "Signed in".to_string(),
                };
                yt_rows.push(row(
                    self,
                    &acc.name,
                    &detail,
                    div().flex().gap(px(10.0)).items_center().child(photo).child(pill_button("yt-out", None, "Sign Out", false, self, |a, _, cx| a.sign_out_youtube(cx), cx)).into_any_element(),
                ));
            }
            (None, Some(code)) => {
                yt_rows.push(row(
                    self,
                    &format!("Enter {} at {}", code.user_code, code.verification_url),
                    "Approve Anora in your browser. This page updates when you're done.",
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(pill_button("yt-copy", Some("copy"), "Copy Code", false, self, move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(code.user_code.clone())), cx))
                        .child(pill_button("yt-cancel", None, "Cancel", false, self, |a, _, cx| a.cancel_google_sign_in(cx), cx))
                        .into_any_element(),
                ));
            }
            (None, None) => {
                yt_rows.push(row(
                    self,
                    "Guest",
                    if has_google_client {
                        "Browse, search and play without an account. Sign in for your library, likes and personalised Home."
                    } else {
                        "Browse, search and play without an account. Pair the browser extension above to use your library, likes and personalised Home."
                    },
                    if auth::bridge::paired() && auth::google::browser_declined() {
                        pill_button("yt-browser", Some("link"), "Use Browser Session", true, self, |a, _, cx| a.use_browser_session(false, cx), cx).into_any_element()
                    } else if has_google_client {
                        pill_button("yt-in", Some("log-in"), "Sign In with Google", true, self, |a, _, cx| a.begin_google_sign_in(cx), cx).into_any_element()
                    } else {
                        div().into_any_element()
                    },
                ));
            }
        }

        // ---- Spotify
        let mut sp_rows = Vec::new();
        match self.accounts.spotify_name.clone() {
            Some(name) => sp_rows.push(row(
                self,
                &name,
                if auth::spotify::signed_in() {
                    "Your Spotify playlists appear under Spotify in the sidebar."
                } else {
                    "From your browser. Your Spotify playlists appear under Spotify in the sidebar."
                },
                pill_button("sp-out", None, "Sign Out", false, self, |a, _, cx| a.sign_out_spotify(cx), cx).into_any_element(),
            )),
            None => sp_rows.push(row(
                self,
                "Not signed in",
                if has_spotify_client {
                    "Signs in through your browser with your Spotify app's client ID."
                } else {
                    "Pair the browser extension above while signed in at open.spotify.com to import your playlists."
                },
                if auth::bridge::paired() && auth::spotify_web::declined() {
                    pill_button("sp-browser", Some("link"), "Use Browser Session", true, self, |a, _, cx| a.use_browser_session(true, cx), cx).into_any_element()
                } else if !has_spotify_client {
                    div().into_any_element()
                } else if self.accounts.spotify_busy {
                    text(self, "Waiting for the browser…")
                } else {
                    pill_button("sp-in", Some("log-in"), "Sign In with Spotify", true, self, |a, _, cx| a.sign_in_spotify(cx), cx).into_any_element()
                },
            )),
        }

        // ---- Advanced: the developer-credential routes, for people who prefer them.
        let mut adv_rows = Vec::new();
        adv_rows.push(row(
            self,
            "Google OAuth client",
            if has_google_client { "Saved in the system keychain." } else { "Sign in without the extension using your own OAuth client (type: TVs and Limited Input devices)." },
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(self.field("google_client_id", 260.0))
                .child(self.field("google_client_secret", 260.0))
                .child(pill_button("google-save", None, "Save", false, self, |a, _, cx| a.save_google_client(cx), cx))
                .into_any_element(),
        ));
        adv_rows.push(row(
            self,
            "Paste a YouTube cookie",
            "The Cookie header from a signed-in music.youtube.com tab. It is kept in the system keychain.",
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(self.field("cookie", 260.0))
                .child(pill_button("cookie-save", None, "Use Session", false, self, |a, w, cx| a.use_cookie_session(w, cx), cx))
                .into_any_element(),
        ));
        adv_rows.push(row(
            self,
            "Spotify client ID",
            &if has_spotify_client {
                "Saved.".to_string()
            } else {
                format!(
                    "From developer.spotify.com, with {} as a redirect URI. No secret is needed (PKCE).",
                    auth::spotify::redirect_uri(auth::spotify::DEFAULT_PORT)
                )
            },
            div().flex().gap(px(6.0)).child(self.field("spotify_client", 220.0)).child(pill_button("sp-save", None, "Save", false, self, |a, _, cx| a.save_spotify_client(cx), cx)).into_any_element(),
        ));

        vec![
            group(self, "Browser Extension", ext_rows),
            group(self, "YouTube Music", yt_rows),
            group(self, "Spotify", sp_rows),
            group(self, "Move Your Music to YouTube Music", vec![
                row(
                    self,
                    "From Spotify, or an Anora playlist",
                    "Open the playlist and choose Copy to YouTube Music. Anora finds each song on YouTube Music and makes a private playlist of them in your account.",
                    div().into_any_element(),
                ),
                row(
                    self,
                    "From Apple Music, Amazon Music, Deezer, Tidal and others",
                    "TuneMyMusic moves playlists between services in your browser: pick the source, then YouTube Music as the destination.",
                    pill_button("tunemymusic", Some("external-link"), "Open TuneMyMusic", false, self, |a, _, _| {
                        if let Err(e) = crate::services::open_url("https://www.tunemymusic.com/transfer") {
                            a.toast_error(format!("{e:#}"));
                        }
                    }, cx)
                    .into_any_element(),
                ),
            ]),
            group(self, "Advanced Sign-in", adv_rows),
        ]
    }

    fn settings_playback(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let pb = self.settings.playback.clone();
        let crossfade = self.knob(Knob::Crossfade, Some(180.0), p.key, p.divider, cx);
        let speed = self.knob(Knob::Speed, Some(180.0), p.key, p.divider, cx);
        let bars: Vec<(u32, SharedString)> = state::AUTOMIX_BAR_CHOICES.iter().map(|b| (*b, format!("{b} bars").into())).collect();
        let mut devices: Vec<(Option<String>, SharedString)> = vec![(None, "System Default".into())];
        devices.extend(self.devices.iter().map(|d| (Some(d.clone()), d.clone().into())));
        let transitions = vec![
            row(self, "Crossfade", &format!("{:.0} s — blend the end of one song into the next (0–12 s)", pb.crossfade_sec), div().flex().items_center().gap(px(8.0)).child(crossfade).into_any_element()),
            row(self, "Gapless Playback", "No silence between tracks of an album", switch("gapless", pb.gapless, self, |a, on, cx| a.update_settings(cx, |s| s.playback.gapless = on), cx)),
            row(self, "Preload Next Song", "Loads the next song while this one plays, so skipping to it starts instantly", switch("preload-next", pb.preload_next, self, |a, on, cx| {
                a.update_settings(cx, |s| s.playback.preload_next = on);
                if on {
                    a.prepare_next(cx);
                }
            }, cx)),
            row(self, "Automix", "Beat-matched transitions: tempo and bars are aligned between songs", switch("automix", pb.automix, self, |a, on, cx| a.update_settings(cx, |s| s.playback.automix = on), cx)),
            row(self, "Automix length", "Longest blend", segmented("bars", bars, &pb.automix_bars, self, |a, v, cx| a.update_settings(cx, |s| s.playback.automix_bars = v), cx).into_any_element()),
        ];
        let sound = vec![
            row(self, "Playback Speed", &format!("{:.2}×", pb.speed), div().flex().items_center().gap(px(8.0)).child(speed).child(pill_button("speed-reset", None, "1×", false, self, |a, _, cx| a.update_settings(cx, |s| s.playback.set_speed(1.0)), cx)).into_any_element()),
            row(self, "Keep Pitch", "Change speed without changing pitch", switch("keep-pitch", pb.keep_pitch, self, |a, on, cx| a.update_settings(cx, |s| s.playback.keep_pitch = on), cx)),
            row(self, "Skip Silence", "Skip quiet passages longer than a quarter second", switch("skip-silence", pb.skip_silence, self, |a, on, cx| a.update_settings(cx, |s| s.playback.skip_silence = on), cx)),
            row(self, "Normalise Volume", "Use YouTube's loudness figure to even out levels", switch("normalize", pb.normalize, self, |a, on, cx| a.update_settings(cx, |s| s.playback.normalize = on), cx)),
            row(self, "Equalizer", if pb.equalizer.enabled { pb.equalizer.preset.label() } else { "Off" }, pill_button("open-eq", None, "Open", false, self, |a, _, cx| a.navigate(Route::SettingsPage { section: SettingsSection::Equalizer }, cx), cx).into_any_element()),
        ];
        let other = vec![
            row(self, "Autoplay", "Keep playing similar music when the queue ends", switch("autoplay-s", pb.autoplay, self, |a, on, cx| {
                a.player.set_autoplay(on);
                a.update_settings(cx, |s| s.playback.autoplay = on)
            }, cx)),
            row(self, "Stats for Nerds", "Show codec, bit depth and sample rate in the player", switch("nerd", pb.show_nerd_stats, self, |a, on, cx| {
                a.nerd_stats_open = on;
                a.update_settings(cx, |s| s.playback.show_nerd_stats = on)
            }, cx)),
            row(self, "Sleep timer fade-out", "Fade over the last 30 seconds", switch("sleep-fade", self.settings.sleep.fade_out, self, |a, on, cx| a.update_settings(cx, |s| s.sleep.fade_out = on), cx)),
            row(self, "Output Device", "", segmented("device", devices, &pb.output_device, self, |a, v, cx| {
                if let Some(e) = &a.engine {
                    if let Err(err) = e.set_device(v.clone()) {
                        a.toast_error(format!("{err:#}"));
                        return;
                    }
                }
                a.update_settings(cx, |s| s.playback.output_device = v)
            }, cx).into_any_element()),
        ];
        vec![group(self, "Transitions", transitions), group(self, "Sound", sound), group(self, "Player", other)]
    }

    fn settings_equalizer(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let eq = self.settings.playback.equalizer.clone();
        let presets: Vec<(EqPreset, SharedString)> = EqPreset::ALL.iter().map(|pr| (*pr, pr.label().into())).collect();
        let mut bands: Vec<AnyElement> = Vec::new();
        let pre = self.knob(Knob::Preamp, Some(160.0), p.secondary, p.divider, cx);
        bands.push(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.0))
                .child(div().ty(ty::FOOTNOTE).text_color(p.secondary).child(format!("{:+.1}", eq.preamp_db)))
                .child(pre)
                .child(div().ty(ty::FOOTNOTE).text_color(p.primary).child("Pre"))
                .into_any_element(),
        );
        for (i, hz) in state::EQ_BANDS_HZ.iter().enumerate() {
            let k = self.knob(Knob::Eq(i), Some(160.0), p.key, p.divider, cx);
            let label = if *hz >= 1000.0 { format!("{}k", hz / 1000.0) } else { format!("{hz}") };
            bands.push(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.0))
                    .child(div().ty(ty::FOOTNOTE).text_color(p.secondary).child(format!("{:+.1}", eq.bands_db[i])))
                    .child(k)
                    .child(div().ty(ty::FOOTNOTE).text_color(p.primary).child(label))
                    .into_any_element(),
            );
        }
        vec![
            group(self, "Equalizer", vec![
                row(self, "Equalizer", "10 bands, ±12 dB", switch("eq-on", eq.enabled, self, |a, on, cx| a.update_settings(cx, |s| s.playback.equalizer.enabled = on), cx)),
                div().py(px(12.0)).child(segmented("eq-preset", presets, &eq.preset, self, |a, v, cx| a.update_settings(cx, |s| s.playback.equalizer.apply_preset(v)), cx)).into_any_element(),
                div().flex().justify_between().py(px(16.0)).when(!eq.enabled, |d| d.opacity(0.5)).children(bands).into_any_element(),
            ]),
        ]
    }

    fn settings_content(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let c = self.settings.content.clone();
        vec![group(self, "Content", vec![
            row(
                self,
                "Language and region",
                &format!("Now {} / {}", c.language, c.region),
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(self.field("language", 80.0))
                    .child(self.field("region", 80.0))
                    .child(pill_button("locale-save", None, "Apply", false, self, |a, _, cx| {
                        use providers::youtube::{language_code, region_code};
                        let (l, r) = (a.field_value("language", cx), a.field_value("region", cx));
                        if !l.trim().is_empty() && language_code(&l).is_none() {
                            return a.toast_error(format!("YouTube doesn't know the language \"{}\". Use a code such as en, de, pt-BR or zh-TW.", l.trim()));
                        }
                        if !r.trim().is_empty() && region_code(&r).is_none() {
                            return a.toast_error(format!("YouTube doesn't know the region \"{}\". Use a two-letter code such as US, GB, IN or DE.", r.trim()));
                        }
                        a.update_settings(cx, |s| {
                            if let Some(l) = language_code(&l) {
                                s.content.language = l.into();
                            }
                            if let Some(r) = region_code(&r) {
                                s.content.region = r.into();
                            }
                        });
                    }, cx))
                    .into_any_element(),
            ),
            row(
                self,
                "Favourites on YouTube Music",
                "On: the star adds songs to Liked Music on your YouTube Music account. Off, or signed out: to the Favourites playlist on this computer. Songs from your files and extensions always go to Favourites.",
                switch("fav-youtube", self.settings.library.favourites_on_youtube, self, |a, on, cx| {
                    a.update_settings(cx, |s| s.library.favourites_on_youtube = on);
                    a.liked.clear();
                    a.load_favourites(cx);
                }, cx),
            ),
            row(self, "Hide Explicit Content", "Leaves explicit songs out of lists and queues", switch("explicit", c.hide_explicit, self, |a, on, cx| a.update_settings(cx, |s| s.content.hide_explicit = on), cx)),
            row(self, "Listening History", "Keep a local history of what you play", switch("history", c.share_listening_history, self, |a, on, cx| a.update_settings(cx, |s| s.content.share_listening_history = on), cx)),
        ])]
    }

    fn settings_appearance(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let a = self.settings.appearance.clone();
        let l = self.settings.lyrics.clone();
        let sources = self.lyric_source_rows(&l, cx);
        vec![
            group(self, "Appearance", vec![
                row(self, "Theme", "", segmented("theme", vec![(ThemePreference::System, "System".into()), (ThemePreference::Light, "Light".into()), (ThemePreference::Dark, "Dark".into())], &a.theme, self, |a, v, cx| a.update_settings(cx, |s| s.appearance.theme = v), cx).into_any_element()),
                row(self, "Full Screen Player", "", segmented("fs-theme", vec![(FullScreenTheme::Simple, "Simple".into()), (FullScreenTheme::Glassy, "Glassy".into())], &a.full_screen_theme, self, |a, v, cx| a.update_settings(cx, |s| s.appearance.full_screen_theme = v), cx).into_any_element()),
                row(self, "Tint pages with artwork colour", "Album and playlist headers take their artwork's colour", switch("tint", a.page_tint, self, |a, on, cx| a.update_settings(cx, |s| s.appearance.page_tint = on), cx)),
                row(self, "Reduce Motion", "", switch("motion", a.reduce_motion, self, |a, on, cx| a.update_settings(cx, |s| s.appearance.reduce_motion = on), cx)),
            ]),
            group(self, "Lyrics", vec![
                row(self, "Lyrics", "Fetch synced lyrics for each song", switch("lyrics-on", l.enabled, self, |a, on, cx| a.update_settings(cx, |s| s.lyrics.enabled = on), cx)),
                row(self, "Text Size", "", segmented("lyrics-size", vec![(LyricsSize::Small, "Small".into()), (LyricsSize::Medium, "Medium".into()), (LyricsSize::Large, "Large".into())], &l.size, self, |a, v, cx| a.update_settings(cx, |s| s.lyrics.size = v), cx).into_any_element()),
                row(self, "Dim inactive lines", "", switch("lyrics-blur", l.blur_inactive, self, |a, on, cx| a.update_settings(cx, |s| s.lyrics.blur_inactive = on), cx)),
                row(self, "Letter-by-letter lyrics", "In word-by-word lyrics, each letter lifts as it's sung instead of the whole word at once", switch("lyrics-letters", l.letter_by_letter, self, |a, on, cx| a.update_settings(cx, |s| s.lyrics.letter_by_letter = on), cx)),
                row(self, "Prefer syllable timing", "Keep looking for word-by-word timing when a source only times whole lines", switch("lyrics-syllables", l.prefer_syllables, self, |a, on, cx| {
                    a.update_settings(cx, |s| s.lyrics.prefer_syllables = on);
                    a.lyrics.clear();
                    providers::lyrics::forget();
                }, cx)),
            ]),
            group(self, "Lyric Providers", sources),
            group(self, "Spicy Lyrics", vec![if providers::lyrics::providers::has_spicy_lyrics_key() {
                row(self, "Developer key", "Saved in your system keychain", pill_button("spicy-forget", None, "Forget Key", false, self, |a, _, cx| a.forget_spicy_key(cx), cx).into_any_element())
            } else {
                row(
                    self,
                    "Developer key",
                    "Spicy Lyrics answers apps through its developer API, by invitation: ask at developers.spicylyrics.org, then paste your key here",
                    div().flex().gap(px(6.0)).child(self.field("spicy_key", 240.0)).child(pill_button("spicy-save", None, "Save", false, self, |a, w, cx| a.save_spicy_key(w, cx), cx)).into_any_element(),
                )
            }]),
        ]
    }

    /// Every source in the order it's asked: on or off, and moved up or down.
    fn lyric_source_rows(&mut self, l: &state::LyricsSettings, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let order = state::ordered_sources(&l.providers);
        let count = order.len();
        order
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let source = state::lyrics_source(id).copied();
                let (label, detail) = source.map(|s| (s.label, s.detail)).unwrap_or((id.as_str(), ""));
                let detail = match source {
                    Some(s) if s.word_synced => format!("{detail} · word by word"),
                    _ => detail.to_string(),
                };
                let on = !l.disabled.contains(id);
                let mover = |dir: isize, glyph: &'static str, id: String, _: &mut Self, cx: &mut Context<Self>| {
                    let enabled = (dir < 0 && i > 0) || (dir > 0 && i + 1 < count);
                    div()
                        .id(SharedString::from(format!("lyric-move-{glyph}-{i}")))
                        .size(px(24.0))
                        .rounded(px(6.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(p.quinary)))
                        .opacity(if enabled { 1.0 } else { 0.3 })
                        .child(svg_icon(glyph, 14.0, p.secondary))
                        .when(enabled, |d| {
                            d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                let id = id.clone();
                                this.update_settings(cx, |s| {
                                    let mut order = state::ordered_sources(&s.lyrics.providers);
                                    if let Some(at) = order.iter().position(|x| *x == id) {
                                        let to = (at as isize + dir).clamp(0, order.len() as isize - 1) as usize;
                                        order.swap(at, to);
                                    }
                                    s.lyrics.providers = order;
                                });
                                this.lyrics.clear();
                            }))
                        })
                        .into_any_element()
                };
                let up = mover(-1, "chevron-up", id.clone(), self, cx);
                let down = mover(1, "chevron-down", id.clone(), self, cx);
                let toggle_id = id.clone();
                let toggle = switch(SharedString::from(format!("lyric-source-{id}")), on, self, move |a, on, cx| {
                    let id = toggle_id.clone();
                    a.update_settings(cx, |s| {
                        s.lyrics.disabled.retain(|x| *x != id);
                        if !on {
                            s.lyrics.disabled.push(id);
                        }
                    });
                    a.lyrics.clear();
                }, cx);
                row(self, label, &detail, div().flex().items_center().gap(px(4.0)).child(up).child(down).child(div().w(px(8.0))).child(toggle).into_any_element())
            })
            .collect()
    }

    fn settings_library(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let lib = self.settings.library.clone();
        let mut rows: Vec<AnyElement> = lib
            .folders
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let folder = f.clone();
                row(
                    self,
                    f,
                    "",
                    div()
                        .id(("folder-remove", i))
                        .cursor_pointer()
                        .child(svg_icon("x", 14.0, p.secondary))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            let f = folder.clone();
                            this.update_settings(cx, |s| s.library.folders.retain(|x| x != &f));
                            this.scan_library(cx);
                        }))
                        .into_any_element(),
                )
            })
            .collect();
        rows.push(row(
            self,
            "Add a folder",
            "Type or paste a folder's path, or choose one. Music files (MP3, FLAC, M4A, OGG, WAV, …) are read with their tags and covers",
            div()
                .flex()
                .gap(px(6.0))
                .child(self.field("library_folder", 240.0))
                .child(pill_button("folder-add", Some("plus"), "Add", false, self, |a, w, cx| a.add_library_folder(w, cx), cx))
                .child(pill_button("folder-choose", Some("folder"), "Choose…", false, self, |a, _, cx| a.choose_library_folder(cx), cx))
                .into_any_element(),
        ));
        rows.push(row(self, "Scan on start", "", switch("scan-start", lib.scan_on_start, self, |a, on, cx| a.update_settings(cx, |s| s.library.scan_on_start = on), cx)));
        rows.push(row(self, "Scan now", &self.scan_status.clone().unwrap_or_default(), pill_button("scan", Some("refresh-cw"), "Scan", false, self, |a, _, cx| a.scan_library(cx), cx).into_any_element()));
        let local_first = row(
            self,
            "In Spotify playlists",
            "Songs you have as files play from them; the rest are matched on YouTube Music. Off: every song comes from YouTube Music.",
            switch("spotify-local-first", lib.spotify_local_first, self, |a, on, cx| a.set_spotify_local_first(on, cx), cx),
        );
        let everywhere = row(
            self,
            "Everywhere else",
            "Songs played from Home, search, albums, playlists and radio play from your file of them when you have one: same title, artist and length. Age-restricted songs always look for your file, even with this off.",
            switch("local-everywhere", lib.local_everywhere, self, |a, on, cx| a.update_settings(cx, |s| s.library.local_everywhere = on), cx),
        );
        vec![group(self, "Folders", rows), group(self, "Play My Local Files", vec![local_first, everywhere])]
    }

    fn settings_downloads(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let d = self.settings.downloads.clone();
        let folder = d.folder.clone().unwrap_or_else(|| storage::default_download_dir().to_string_lossy().to_string());
        let open_folder = folder.clone();
        vec![group(self, "Downloads", vec![
            row(
                self,
                "Folder",
                &folder,
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(self.field("download_folder", 220.0))
                    .child(pill_button("dl-folder", None, "Change", false, self, |a, w, cx| {
                        let v = a.field_value("download_folder", cx);
                        if !v.is_empty() {
                            a.clear_field("download_folder", w, cx);
                            a.update_settings(cx, |s| s.downloads.folder = Some(v));
                        }
                    }, cx))
                    .child(pill_button("dl-open", Some("folder-open"), "Open", false, self, move |_, _, _| {
                        let _ = std::fs::create_dir_all(&open_folder);
                        let _ = crate::services::open_folder(std::path::Path::new(&open_folder));
                    }, cx))
                    .into_any_element(),
            ),
            row(self, "Quality", "", segmented("dl-quality", vec![(DownloadQuality::Standard, "Standard".into()), (DownloadQuality::High, "High".into())], &d.quality, self, |a, v, cx| a.update_settings(cx, |s| s.downloads.quality = v), cx).into_any_element()),
            row(self, "Embed Artwork", "", switch("dl-art", d.embed_artwork, self, |a, on, cx| a.update_settings(cx, |s| s.downloads.embed_artwork = on), cx)),
            row(self, "Embed Lyrics", "Synced lyrics are written as LRC", switch("dl-lyrics", d.embed_lyrics, self, |a, on, cx| a.update_settings(cx, |s| s.downloads.embed_lyrics = on), cx)),
        ])]
    }

    fn settings_extensions(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        // Shared settings first: each extension's folder, then adding one.
        let mut top: Vec<AnyElement> = Vec::new();
        for (i, pl) in self.plugins.clone().into_iter().enumerate().filter(|(_, pl)| !pl.manifest.config_label.is_empty()) {
            let m = &pl.manifest;
            let pid = m.id.clone();
            let current = self.settings.plugins.config_dirs.get(&pid).cloned().filter(|d| !d.trim().is_empty()).unwrap_or_else(|| m.default_config_dir.clone());
            let detail = match (m.config_hint.is_empty(), current.is_empty()) {
                (_, false) => current,
                (false, true) => m.config_hint.clone(),
                (true, true) => "No folder chosen".into(),
            };
            top.push(row(
                self,
                &m.config_label,
                &detail,
                pill_button(("ext-cfg", i), Some("folder-open"), "Choose Folder…", false, self, move |a, _, cx| a.choose_plugin_config_dir(pid.clone(), cx), cx).into_any_element(),
            ));
        }
        top.push(row(
            self,
            "Add an extension",
            "Extensions add places to search, play and download from, lyrics, playlists, song-menu commands and now-playing hooks. Choose one (.anp, a Rust program): Anora copies it into its data folder, so you can delete the original. To write your own: skidium.github.io/Anora/extensions.html",
            pill_button("ext-browse", Some("folder-open"), "Choose Extension…", true, self, |a, _, cx| a.choose_plugin_file(cx), cx).into_any_element(),
        ));

        // Then every extension: on, off (not loaded, kept), or failed to load.
        let mut installed: Vec<AnyElement> = Vec::new();
        for (i, path) in self.settings.plugins.plugin_paths.clone().into_iter().enumerate() {
            let loaded = self.plugins.iter().find(|pl| pl.runtime.path.to_string_lossy() == path.trim()).cloned();
            let on = !self.settings.plugins.disabled.contains(&path);
            let error = self.plugin_errors.iter().find(|(p, _)| *p == path).map(|(_, e)| e.clone());
            let (name, detail, cta) = match &loaded {
                Some(pl) => {
                    let m = &pl.manifest;
                    let name = if m.version.is_empty() { m.name.clone() } else { format!("{} {}", m.name, m.version) };
                    let detail = match (m.author.is_empty(), m.description.is_empty()) {
                        (true, _) => m.description.clone(),
                        (false, true) => format!("Created by {}", m.author),
                        (false, false) => format!("Created by {} · {}", m.author, m.description),
                    };
                    let cta = (!m.cta_label.is_empty() && !m.cta_url.is_empty()).then(|| (m.cta_label.clone(), m.cta_url.clone()));
                    (name, detail, cta)
                }
                None => {
                    let file = std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| path.clone());
                    let name = self.settings.plugins.names.get(&path).cloned().unwrap_or(file);
                    let detail = match (&error, on) {
                        (Some(e), _) => format!("Couldn't load: {e}"),
                        (None, false) => "Turned off".into(),
                        (None, true) => "Loading…".into(),
                    };
                    (name, detail, None)
                }
            };
            let (toggle_path, remove_path) = (path.clone(), path.clone());
            installed.push(row(
                self,
                &name,
                &detail,
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.0))
                    .when_some(cta, |d, (label, url)| {
                        d.child(pill_button(("ext-cta", i), Some("star"), label, false, self, move |_, _, _| {
                            let _ = open::that(&url);
                        }, cx))
                    })
                    .child(switch(("ext-on", i), on, self, move |a, on, cx| a.set_plugin_enabled(toggle_path.clone(), on, cx), cx))
                    .child(
                        div()
                            .id(("ext-remove", i))
                            .cursor_pointer()
                            .child(svg_icon("trash", 14.0, p.secondary))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.remove_plugin_file(remove_path.clone(), cx))),
                    )
                    .into_any_element(),
            ));
        }
        let mut groups = vec![group(self, "Extensions", top)];
        if !installed.is_empty() {
            groups.push(group(self, "Installed", installed));
        }
        groups
    }

    fn settings_scrobbling(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = self.settings.scrobble.clone();
        let lastfm = match self.accounts.lastfm_user.clone() {
            Some(u) => row(self, &format!("Last.fm — {u}"), "Scrobbling", div().flex().gap(px(10.0)).child(switch("lfm-on", s.lastfm_enabled, self, |a, on, cx| a.update_settings(cx, |s| s.scrobble.lastfm_enabled = on), cx)).child(pill_button("lfm-out", None, "Disconnect", false, self, |a, _, cx| a.disconnect_lastfm(cx), cx)).into_any_element()),
            None if crate::services::lastfm_client().is_some() => row(
                self,
                "Last.fm",
                "Approve Anora on last.fm in your browser",
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(pill_button("lfm-in", Some("log-in"), "Connect", true, self, |a, _, cx| a.connect_lastfm(cx), cx))
                    .when(self.lastfm_api_is_own(), |d| d.child(pill_button("lfm-forget", None, "Forget API Key", false, self, |a, _, cx| a.forget_lastfm_api(cx), cx)))
                    .into_any_element(),
            ),
            None => row(
                self,
                "Last.fm",
                "Last.fm signs scrobbles with an API key. Create one for free at last.fm/api/account/create (any name; leave the callback empty), then paste the key and shared secret. They stay in the system keychain.",
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(self.field("lastfm_key", 260.0))
                    .child(self.field("lastfm_secret", 260.0))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(pill_button("lfm-create", Some("external-link"), "Get a Key", false, self, |_, _, _| {
                                let _ = open::that("https://www.last.fm/api/account/create");
                            }, cx))
                            .child(pill_button("lfm-save", Some("log-in"), "Save & Connect", true, self, |a, w, cx| a.save_lastfm_api(w, cx), cx)),
                    )
                    .into_any_element(),
            ),
        };
        let lb = match self.accounts.listenbrainz_user.clone() {
            Some(u) => row(self, &format!("ListenBrainz — {u}"), "Submitting listens", div().flex().gap(px(10.0)).child(switch("lb-on", s.listenbrainz_enabled, self, |a, on, cx| a.update_settings(cx, |s| s.scrobble.listenbrainz_enabled = on), cx)).child(pill_button("lb-out", None, "Disconnect", false, self, |a, _, cx| a.disconnect_listenbrainz(cx), cx)).into_any_element()),
            None => row(self, "ListenBrainz", "Your user token from listenbrainz.org/settings", div().flex().gap(px(6.0)).child(self.field("listenbrainz", 240.0)).child(pill_button("lb-in", None, "Connect", true, self, |a, w, cx| a.connect_listenbrainz(w, cx), cx)).into_any_element()),
        };
        vec![
            group(self, "Services", vec![lastfm, lb]),
            group(self, "Privacy", vec![row(
                self,
                "Private session",
                "Stop scrobbling and hide your Discord status for now. Ends when you turn it off or restart Anora; also in the player's … menu.",
                switch("private", self.private_session, self, |a, on, cx| a.set_private_session(on, cx), cx),
            )]),
            group(self, "Rules", vec![
                row(self, "Send “Now Playing”", "", switch("np", s.send_now_playing, self, |a, on, cx| a.update_settings(cx, |s| s.scrobble.send_now_playing = on), cx)),
                row(self, "Main artist only", "Songs scrobble under their main artist: “A, B & C” and “A feat. B” scrobble as “A”", div().into_any_element()),
                row(self, "When to scrobble", &format!("After {:.0}% or {} minutes, for songs over {} seconds; paused time doesn't count", s.percent * 100.0, s.max_delay_sec / 60, s.min_track_sec), div().into_any_element()),
            ]),
        ]
    }

    fn settings_discord(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let d = self.settings.discord.clone();
        let status = self.presence_status();
        let buttons: Vec<AnyElement> = d
            .buttons
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let control = switch(("presence-button", i), b.shown && d.show_buttons, self, move |a, on, cx| {
                    a.update_settings(cx, |s| {
                        if let Some(b) = s.discord.buttons.get_mut(i) {
                            b.shown = on;
                        }
                        // Turning one on brings the buttons back if all were off.
                        if on {
                            s.discord.show_buttons = true;
                        }
                    })
                }, cx);
                row(self, &b.label, &b.url, control)
            })
            .collect();
        vec![
            group(self, "Rich Presence", vec![
                row(self, "Show what I'm listening to", "Through the Discord app on this computer. No Discord token is asked for or stored.", switch("discord-on", d.enabled, self, |a, on, cx| a.update_settings(cx, |s| s.discord.enabled = on), cx)),
                row(self, "Status", &status, div().into_any_element()),
                row(self, "Activity", "", segmented("activity", vec![(ActivityKind::Listening, "Listening".into()), (ActivityKind::Playing, "Playing".into()), (ActivityKind::Watching, "Watching".into())], &d.activity, self, |a, v, cx| a.update_settings(cx, |s| s.discord.activity = v), cx).into_any_element()),
                row(self, "Lead with the song", "Otherwise the artist comes first", switch("lead", d.lead_with_song, self, |a, on, cx| a.update_settings(cx, |s| s.discord.lead_with_song = on), cx)),
                row(self, "Buttons", "", switch("buttons", d.show_buttons, self, |a, on, cx| a.update_settings(cx, |s| s.discord.show_buttons = on), cx)),
            ]),
            group(self, "Buttons", buttons),
        ]
    }

    /// The year so far; the full Wrapped opens in the sidebar from December 1.
    fn settings_wrapped(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let year = storage::wrapped::date_of(storage::now_secs()).0;
        let route = state::ui::Route::Wrapped { year };
        self.load_route(route.clone(), cx);
        let summary = match self.pages.get(&crate::app::page_key(&route, &self.scope)) {
            Some(crate::app::Page::Wrapped(w)) => Some((**w).clone()),
            _ => None,
        };
        let p = self.palette;
        let value = |text: String| div().ty(ty::BODY_EMPHASIZED).text_color(p.primary).child(text).into_any_element();
        let mut rows = Vec::new();
        match summary {
            None => rows.push(row(self, "Working it out…", "Reading this year's plays.", div().into_any_element())),
            Some(w) if w.plays == 0 => rows.push(row(self, "Nothing yet", "Play some music and this year's Wrapped fills in as you listen.", div().into_any_element())),
            Some(w) => {
                rows.push(row(self, "Minutes listened", "Time actually played: a skip counts for as long as it played.", value(w.minutes.to_string())));
                rows.push(row(self, "Songs and artists", "Different songs and artists you played.", value(format!("{} songs · {} artists", w.songs, w.artists))));
                if let Some(a) = w.top_artists.first() {
                    rows.push(row(self, "Top artist so far", &format!("{} minutes", a.minutes), value(a.name.clone())));
                }
                if let Some(s) = w.top_songs.first() {
                    rows.push(row(self, "Top song so far", &format!("{} plays", s.plays), value(s.track.title.clone())));
                }
            }
        }
        let open = pill_button("wrapped-open", Some("sparkles"), "Open", true, self, move |a, _, cx| a.navigate(route.clone(), cx), cx).into_any_element();
        rows.push(row(self, &format!("Your {year} Wrapped so far"), "The full Wrapped opens in the sidebar on December 1. Until then, here's how it's shaping up.", open));
        let shown = self.wrapped_hidden != Some(year);
        rows.push(row(
            self,
            "Wrapped in the sidebar",
            "From December 1 to the end of January, the year's Wrapped has its own entry in the sidebar.",
            switch("wrapped-sidebar", shown, self, move |a, on, cx| a.set_wrapped_hidden(year, !on, cx), cx),
        ));
        vec![group(self, &format!("{year} So Far"), rows)]
    }

    fn settings_edited_songs(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let edits = self.song_edits();
        let mut rows: Vec<AnyElement> = edits
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let o = &e.original;
                let was = format!("Was “{}” by {}{}", o.title, o.artist_line(), o.album.as_ref().map(|a| format!(" · {}", a.name)).unwrap_or_default());
                let (edit_track, id) = (o.clone(), o.video_id.clone());
                let controls = div()
                    .flex()
                    .gap(px(8.0))
                    .child(pill_button(("edit-song", i), Some("pencil"), "Edit", false, self, move |a, _, cx| a.open_edit_song(edit_track.clone(), cx), cx))
                    .child(pill_button(("revert-song", i), Some("rotate-ccw"), "Revert", false, self, move |a, _, cx| a.revert_song_edit(&id, cx), cx))
                    .into_any_element();
                let title = format!("{} — {}{}", e.title, e.artist, e.album.as_ref().map(|a| format!(" · {a}")).unwrap_or_default());
                row(self, &title, &was, controls)
            })
            .collect();
        if rows.is_empty() {
            rows.push(row(self, "No edited songs", "Fix a song's title, artist or album from the player's … menu → Edit Song Info. Edits show in Anora and are what Last.fm and ListenBrainz get.", div().into_any_element()));
        }
        vec![group(self, "Edited Songs", rows)]
    }

    fn settings_listen_together(&mut self, _cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![group(self, "Listen Together", vec![row(
            self,
            "Not available in the desktop build",
            "Listen Together needs a relay server, which Anora doesn't have yet.",
            div().into_any_element(),
        )])]
    }

    fn settings_desktop(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let dir = storage::data_dir();
        let open_dir = dir.clone();
        let d = &self.settings.desktop;
        let tray = cfg!(windows);
        let mut window_rows = Vec::new();
        if tray {
            window_rows.push(row(
                self,
                "Start with Windows",
                "Anora opens when you sign in to Windows. Pair it with Start in the tray to have it wait in the notification area.",
                switch("autostart", crate::autostart::enabled(), self, |a, on, cx| {
                    if !crate::autostart::set(on) {
                        a.toast("Couldn't change Start with Windows");
                    }
                    cx.notify();
                }, cx),
            ));
            window_rows.push(row(
                self,
                "Minimize to tray on close",
                "Closing the window keeps Anora playing in the notification area. Right-click its icon and choose Exit Anora to quit.",
                switch("close-to-tray", d.close_to_tray, self, |a, on, cx| a.update_settings(cx, |s| s.desktop.close_to_tray = on), cx),
            ));
            window_rows.push(row(
                self,
                "Start in the tray",
                "Anora opens hidden in the notification area. Needs Minimize to tray on close.",
                switch("start-minimized", d.start_minimized, self, |a, on, cx| a.update_settings(cx, |s| s.desktop.start_minimized = on), cx),
            ));
        }
        let window_group = (!window_rows.is_empty()).then(|| group(self, "Window", window_rows));
        let auto_update = !d.manual_updates;
        window_group.into_iter().chain([group(self, "Desktop", vec![
            row(
                self,
                "Update automatically",
                "Anora installs a new version when it starts. While it's open, it only tells you one is ready. Turn this off to always choose when.",
                switch("auto-update", auto_update, self, |a, on, cx| a.update_settings(cx, |s| s.desktop.manual_updates = !on), cx),
            ),
            row(self, "Data folder", &dir.to_string_lossy(), pill_button("data-open", Some("folder-open"), "Open", false, self, move |_, _, _| {
                let _ = crate::services::open_url(&open_dir.to_string_lossy());
            }, cx).into_any_element()),
            row(self, "Setup guide", "Walk through the extension, sign-in and Last.fm again", pill_button("onb-again", None, "Show", false, self, |a, _, cx| a.onboarding_settings_row_action(cx), cx).into_any_element()),
            row(self, "Debug", "Engine and connection details", pill_button("debug", None, "Open", false, self, |a, _, cx| a.navigate(Route::Debug, cx), cx).into_any_element()),
        ])])
        .collect()
    }
}

fn leak(i: usize) -> &'static str {
    leak_id(1000 + i)
}
