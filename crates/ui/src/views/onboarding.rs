//! First-run guide: a card over the window that walks through what Anora
//! needs (the browser extension, pairing, Last.fm) and what it does on its
//! own. Every button calls the same action as its twin in Settings, and each
//! step shows the live state, so a finished step says so. Shown until it is
//! finished or skipped once; Settings › Desktop opens it again.

use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use state::ui::Route;

use crate::app::Anora;
use crate::theme::{TypeExt as _, ty};
use super::widgets::*;

const STEPS: usize = 6;
const LASTFM_CREATE: &str = "https://www.last.fm/api/account/create";

impl Anora {
    pub fn open_onboarding(&mut self, cx: &mut Context<Self>) {
        self.onboarding = Some(0);
        cx.notify();
    }

    /// Closes the guide for good (until Settings opens it again).
    fn finish_onboarding(&mut self, cx: &mut Context<Self>) {
        self.onboarding = None;
        self.update_settings(cx, |s| s.onboarded = true);
        cx.notify();
    }

    fn onboarding_go(&mut self, step: usize, cx: &mut Context<Self>) {
        self.onboarding = Some(step.min(STEPS - 1));
        cx.notify();
    }

    pub fn render_onboarding(&mut self, step: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let (title, body) = match step {
            0 => self.onboarding_welcome(),
            1 => self.onboarding_extension(cx),
            2 => self.onboarding_pair(cx),
            3 => self.onboarding_lastfm(cx),
            4 => self.onboarding_more(),
            _ => self.onboarding_done(),
        };
        let last = step + 1 == STEPS;
        let dots = (0..STEPS).map(|i| div().size(px(6.0)).rounded_full().bg(if i == step { p.key } else { p.quaternary }));
        let footer = div()
            .flex()
            .items_center()
            .justify_between()
            .pt(px(22.0))
            .child(div().flex().gap(px(6.0)).children(dots))
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .when(!last, |d| d.child(pill_button("onb-skip", None, "Skip Setup", false, self, |a, _, cx| a.finish_onboarding(cx), cx)))
                    .when(step > 0, |d| d.child(pill_button("onb-back", None, "Back", false, self, move |a, _, cx| a.onboarding_go(step - 1, cx), cx)))
                    .child(if last {
                        pill_button("onb-done", None, "Start Listening", true, self, |a, _, cx| a.finish_onboarding(cx), cx)
                    } else {
                        pill_button("onb-next", None, if step == 0 { "Get Started" } else { "Next" }, true, self, move |a, _, cx| a.onboarding_go(step + 1, cx), cx)
                    }),
            );
        // A scrim over the whole window, the card in its middle.
        div()
            .id("onboarding")
            .absolute()
            .inset_0()
            .occlude()
            .bg(p.scrim)
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("onboarding-card")
                    .w(px(560.0))
                    .max_h(relative(0.9))
                    .overflow_y_scroll()
                    .p(px(28.0))
                    .rounded(px(18.0))
                    .bg(p.menu_bg)
                    .border_1()
                    .border_color(p.divider)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(div().ty(ty::FOOTNOTE).text_color(p.tertiary).child(format!("Step {} of {STEPS}", step + 1)))
                    .child(div().ty(ty::TITLE_1_EMPHASIZED).text_color(p.primary).child(title))
                    .children(body)
                    .child(footer),
            )
            .into_any_element()
    }

    fn para(&self, text: impl Into<SharedString>) -> AnyElement {
        div().w_full().whitespace_normal().ty(ty::BODY_TALL).text_color(self.palette.secondary).child(text.into()).into_any_element()
    }

    /// A numbered instruction.
    fn step_line(&self, n: usize, text: impl Into<SharedString>) -> AnyElement {
        let p = self.palette;
        div()
            .flex()
            .gap(px(10.0))
            .child(div().flex_none().size(px(20.0)).rounded_full().bg(p.shelf_bg).flex().items_center().justify_center().ty(ty::CALLOUT_EMPHASIZED).text_color(p.key).child(n.to_string()))
            .child(div().flex_1().min_w_0().whitespace_normal().ty(ty::BODY_TALL).text_color(p.primary).child(text.into()))
            .into_any_element()
    }

    /// A finished step: a green check and what is now true.
    fn done_line(&self, text: impl Into<SharedString>) -> AnyElement {
        let p = self.palette;
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .p(px(10.0))
            .rounded(px(10.0))
            .bg(p.shelf_bg)
            .child(svg_icon("check", 16.0, p.green))
            .child(div().flex_1().min_w_0().ty(ty::BODY_EMPHASIZED).text_color(p.primary).child(text.into()))
            .into_any_element()
    }

    fn buttons(&self, items: Vec<Stateful<Div>>) -> AnyElement {
        div().flex().flex_wrap().gap(px(8.0)).children(items).into_any_element()
    }

    fn onboarding_welcome(&mut self) -> (String, Vec<AnyElement>) {
        let logo = img(crate::assets::logo()).size(px(52.0)).into_any_element();
        (
            "Welcome to Anora".into(),
            vec![
                logo,
                self.para("Anora plays YouTube Music, your Spotify playlists and your own files, with lyrics that keep time word by word."),
                self.para("A few minutes of setup gets you signed in with the accounts your browser already uses, and scrobbling to Last.fm if you want it. You can change all of it later in Settings."),
            ],
        )
    }

    fn onboarding_extension(&mut self, cx: &mut Context<Self>) -> (String, Vec<AnyElement>) {
        let paired = auth::bridge::paired();
        let mut body = vec![self.para(
            "Anora signs in through a small browser extension that hands it your browser's YouTube Music and Spotify sessions. No passwords, keys or client IDs.",
        )];
        if paired {
            body.push(self.done_line("The extension is installed and paired"));
        }
        body.extend([
            self.step_line(1, "Click Show Folder. Anora puts the extension in a folder and opens it."),
            self.step_line(2, "Chrome, Edge or Brave: open chrome://extensions (edge://extensions, brave://extensions), turn on Developer mode, click Load unpacked and pick that folder."),
            self.step_line(3, "Firefox: open about:debugging, choose This Firefox, click Load Temporary Add-on and pick manifest.json in that folder."),
            self.step_line(4, "Pin the Anora extension to the toolbar so it's easy to reach."),
        ]);
        let folder = pill_button(
            "onb-folder",
            Some("folder-open"),
            "Show Folder",
            true,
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
        );
        body.push(self.buttons(vec![folder]));
        ("Add the browser extension".into(), body)
    }

    fn onboarding_pair(&mut self, cx: &mut Context<Self>) -> (String, Vec<AnyElement>) {
        let mut body = Vec::new();
        let request = self.bridge.as_ref().and_then(|b| b.pair_request());
        let code = self.bridge.as_ref().and_then(|b| b.pairing_code());
        if self.bridge.is_none() {
            body.push(self.para(format!(
                "Anora can't talk to the extension: it couldn't listen on 127.0.0.1:{}. Is another copy of Anora open? Close it and start Anora again.",
                auth::bridge::PORT
            )));
        } else if let Some(browser) = request {
            body.push(self.para(format!("{browser} wants to pair with Anora. Allow it to sign in with that browser's sessions.")));
            let allow = pill_button("onb-allow", None, "Allow", true, self, |a, _, cx| a.allow_pairing(cx), cx);
            let refuse = pill_button("onb-refuse", None, "Don't Allow", false, self, |a, _, cx| a.refuse_pairing(cx), cx);
            body.push(self.buttons(vec![allow, refuse]));
        } else if let Some(code) = code {
            body.push(self.step_line(1, "Click the Anora extension in your browser's toolbar."));
            body.push(self.step_line(2, format!("Enter {code}. The code works for five minutes.")));
            let copy = code.clone();
            let copy_btn = pill_button("onb-copy", Some("copy"), "Copy Code", true, self, move |a, _, cx| a.copy_pairing_code(copy.clone(), cx), cx);
            let cancel = pill_button("onb-cancel", None, "Cancel", false, self, |a, _, cx| a.cancel_pairing(cx), cx);
            body.push(self.buttons(vec![copy_btn, cancel]));
        } else if auth::bridge::paired() {
            body.push(self.done_line("Paired with your browser"));
        } else {
            body.push(self.step_line(1, "In that browser, sign in to music.youtube.com, and to open.spotify.com if you want your Spotify playlists."));
            body.push(self.step_line(2, "Click Pair Extension, then click the Anora extension in the toolbar and enter the code it shows here."));
            body.push(self.para("Opening the extension while Anora runs also works: it asks to pair, and you allow it here."));
            let pair = pill_button("onb-pair", Some("link"), "Pair Extension", true, self, |a, _, cx| a.begin_pairing(cx), cx);
            body.push(self.buttons(vec![pair]));
        }
        match &self.accounts.youtube {
            Some(acc) => body.push(self.done_line(format!("Signed in to YouTube Music as {}", acc.name))),
            None if auth::bridge::paired() => body.push(self.para("Not signed in to YouTube Music yet. Sign in at music.youtube.com in your browser, then click Sync Now in the extension.")),
            None => {}
        }
        if let Some(name) = self.accounts.spotify_name.clone() {
            body.push(self.done_line(format!("Spotify playlists from {name}")));
        }
        ("Pair it with Anora".into(), body)
    }

    fn onboarding_lastfm(&mut self, cx: &mut Context<Self>) -> (String, Vec<AnyElement>) {
        let mut body = vec![self.para("Optional. Anora scrobbles each song you play past halfway (or four minutes) to your Last.fm profile, and shows it as now playing there.")];
        if let Some(user) = self.accounts.lastfm_user.clone() {
            body.push(self.done_line(format!("Scrobbling to Last.fm as {user}")));
        } else if crate::services::lastfm_client().is_some() {
            body.push(self.step_line(1, "Click Connect. Last.fm opens in your browser."));
            body.push(self.step_line(2, "Click Yes, allow access there, then come back. Anora connects on its own."));
            let connect = pill_button("onb-lfm", Some("log-in"), "Connect", true, self, |a, _, cx| a.connect_lastfm(cx), cx);
            body.push(self.buttons(vec![connect]));
        } else {
            body.push(self.step_line(1, "Last.fm needs a free API account. Click Create API Account and sign in to Last.fm."));
            body.push(self.step_line(2, "Give it any name (\"Anora\" is fine) and leave the callback URL empty."));
            body.push(self.step_line(3, "Paste the API key and the shared secret below, then click Save and Connect. They're kept in the system keychain."));
            let p = self.palette;
            for (key, label) in [("lastfm_key", "API key"), ("lastfm_secret", "Shared secret")] {
                if let Some(f) = self.fields.get(key) {
                    body.push(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(div().w(px(100.0)).flex_none().ty(ty::BODY).text_color(p.secondary).child(label))
                            .child(div().flex_1().child(Input::new(f).cleanable(true)))
                            .into_any_element(),
                    );
                }
            }
            let create = pill_button("onb-lfm-create", Some("external-link"), "Create API Account", false, self, |a, _, _| {
                if let Err(e) = crate::services::open_url(LASTFM_CREATE) {
                    a.toast_error(format!("{e:#}"));
                }
            }, cx);
            let save = pill_button("onb-lfm-save", None, "Save and Connect", true, self, |a, w, cx| a.save_lastfm_api(w, cx), cx);
            body.push(self.buttons(vec![create, save]));
        }
        body.push(self.para("ListenBrainz works too: paste your user token in Settings › Scrobbling."));
        ("Scrobble to Last.fm".into(), body)
    }

    fn onboarding_more(&mut self) -> (String, Vec<AnyElement>) {
        let p = self.palette;
        let item = |icon: &str, title: &str, text: &str| {
            div()
                .flex()
                .gap(px(12.0))
                .child(div().flex_none().pt(px(2.0)).child(svg_icon(icon, 18.0, p.key)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(div().ty(ty::BODY_EMPHASIZED).text_color(p.primary).child(title.to_string()))
                        .child(div().whitespace_normal().ty(ty::BODY_TALL).text_color(p.secondary).child(text.to_string())),
                )
                .into_any_element()
        };
        (
            "Good to know".into(),
            vec![
                item("mic-vocal", "Lyrics", "Anora tries 15 lyrics sources in turn and keeps time word by word. Open the full-screen player to see them; reorder the sources in Settings › Appearance."),
                item("gamepad-2", "Discord", "With the Discord app open, your status shows what you're listening to. Choose how it reads in Settings › Discord."),
                item("hard-drive", "Your own files", "Add music folders in Settings › Library; they appear under On This Computer. Downloads go to your Music folder."),
                item("audio-lines", "Sound", "Crossfade, automix, an equalizer and loudness levelling are in Settings › Playback and Equalizer."),
            ],
        )
    }

    fn onboarding_done(&mut self) -> (String, Vec<AnyElement>) {
        let mut body = vec![self.para("That's everything. Search for a song, open a playlist from the sidebar, or start one of your mixes on Home.")];
        let mut missing = Vec::new();
        if self.accounts.youtube.is_none() {
            missing.push("YouTube Music");
        }
        if self.accounts.lastfm_user.is_none() {
            missing.push("Last.fm");
        }
        if !missing.is_empty() {
            body.push(self.para(format!("Not connected yet: {}. You can finish that any time in Settings › Account and Settings › Scrobbling, or open this guide again from Settings › Desktop.", missing.join(" and "))));
        }
        ("You're all set".into(), body)
    }

    /// Settings › Desktop: open the guide again.
    pub fn onboarding_settings_row_action(&mut self, cx: &mut Context<Self>) {
        self.navigate(Route::Home, cx);
        self.open_onboarding(cx);
    }
}
