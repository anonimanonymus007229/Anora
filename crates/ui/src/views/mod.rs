//! The window (web `shell/AppShell.tsx`): glass sidebar on the left, the page,
//! the floating player pill, the side panel, the full-screen player, and the
//! overlays (suggestions, dialogs, toasts).

pub mod dialogs;
pub mod onboarding;
pub mod pages;
pub mod player;
pub mod settings;
pub mod sidebar;
pub mod artist;
pub mod full_screen;
pub mod glide;
pub mod title_bar;
pub mod hosts;
pub mod shelf;
pub mod lyrics;
pub mod plugins;
pub mod transport;
pub mod widgets;
pub mod scrollbar;
pub mod update;
pub mod wrapped;
pub mod cover;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use state::ui::{FullScreenPanel, Route, SidePanel};

use crate::app::{Anora, Knob, now_ms};
use crate::theme::{TypeExt as _, size, ty};
use widgets::*;

impl Render for Anora {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Keys (Space, F11, Esc…) reach the app only while something in it has
        // focus: when the focused field goes away (a search folding, the
        // player closing), the app takes focus back.
        if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        self.refresh_theme(window, cx);
        self.display_scale = window.scale_factor();
        self.flush_toasts(window, cx);
        self.open_pending_dialog(window, cx);
        let p = self.palette;
        let font = gpui_kit::component::Theme::global(cx).font_family.clone();
        let panel_open = self.side_panel.is_some() && self.full_screen.is_none();
        if !panel_open {
            self.side_panel_shown = None;
        }
        if self.hosts.is_none() {
            self.hosts = Some(hosts::Hosts::new(cx));
        }
        let hosts = self.hosts.as_ref().map(|h| (h.page.clone(), h.sidebar.clone(), h.pill.clone(), h.side_panel.clone(), h.full_screen.clone())).unwrap();
        let (page_host, sidebar_host, pill_host, side_host, full_host) = hosts;
        // Under a settled full-screen player the page and sidebar are hidden: skip them.
        let covered = self.full_screen.is_some() && self.fs.closing.is_none() && !self.full_screen_moving() && !self.full_screen_pulled();
        let page_right = if panel_open { size::SIDE_PANEL } else { 0.0 };
        let page_style = {
            let mut s = StyleRefinement::default();
            s = s.absolute().top_0().bottom_0().left(px(size::NAV_WIDTH)).right(px(page_right));
            s
        };
        let sidebar_style = StyleRefinement::default().absolute().top_0().bottom_0().left_0().w(px(size::NAV_WIDTH));

        div()
            .id("anora")
            .key_context("Anora")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .overflow_hidden()
            .font_family(font)
            .bg(p.page_bg)
            .text_color(p.primary)
            .ty(ty::BODY)
            .on_key_down(cx.listener(Self::on_key))
            // While a slider is held, follow the pointer anywhere in the window: the
            // pill and the full-screen player block mouse moves from reaching this div.
            .when(self.drag.is_some(), |d| {
                let app = cx.entity().downgrade();
                d.child(
                    canvas(|_, _, _| {}, move |_, _, window, _| {
                        let on_move = app.clone();
                        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                let _ = on_move.update(cx, |this, cx| this.drag_to(ev.position, cx));
                            }
                        });
                        let on_up = app.clone();
                        window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                                let _ = on_up.update(cx, |this, cx| this.end_drag(cx));
                            }
                        });
                    })
                    .absolute()
                    .size_0(),
                )
            })
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| {
                this.queue_drag = None;
                this.queue_drop = None;
                this.end_drag(cx)
            }))
            // The mouse's own back and forward buttons walk the history, as a browser's do.
            .on_mouse_down(MouseButton::Navigate(NavigationDirection::Back), cx.listener(|this, _: &MouseDownEvent, _, cx| this.go_back(cx)))
            .on_mouse_down(MouseButton::Navigate(NavigationDirection::Forward), cx.listener(|this, _: &MouseDownEvent, _, cx| this.go_forward(cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_drag(cx)))
            .when(!covered, |d| d.child(page_host.cached(page_style)).child(sidebar_host.cached(sidebar_style)))
            .when(self.full_screen.is_none(), |d| d.child(pill_host))
            .when(panel_open, |d| d.child(side_host))
            .when(self.full_screen.is_some(), |d| d.child(full_host))
            .when(self.nerd_stats_open, |d| d.child(self.render_nerd_stats(cx)))
            // Only under the search page's field: never left over another page.
            .when(self.suggestions.is_some() && self.full_screen.is_none() && matches!(self.route(), Route::Search { .. }), |d| d.child(self.render_suggestions(window, cx)))
            .when_some(self.onboarding, |d, step| d.child(self.render_onboarding(step, cx)))
            .children(self.render_cover(window, cx))
            .children(self.render_update(cx))
            // The frameless window's drag strip and controls, over everything (web `--z-web-chrome`).
            .child(self.render_title_bar(window))
            .children(self.render_song_drag(window, cx))
            .child(self.render_autoscroll(cx))
    }
}

impl Anora {
    /// One part of the window, drawn for its host view (see `hosts`).
    pub fn render_part(&mut self, part: hosts::Part, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let panel_open = self.side_panel.is_some() && self.full_screen.is_none();
        match part {
            hosts::Part::Page => {
                self.page_layout = shelf::page_layout(window, panel_open);
                let gutter = self.page_layout.1;
                self.page_frames = false;
                self.page_tint = None;
                let started = std::time::Instant::now();
                let page = self.render_page(cx);
                hosts::meter::slow("building the page", started.elapsed());
                if self.page_frames {
                    window.request_animation_frame();
                }
                let tint = self.page_tint.map(|t| t.0);
                let bar = self.page_scrollbar(window, cx);
                div()
                    .relative()
                    .size_full()
                    .child(
                        div()
                            .id("page")
                            .size_full()
                            .when_some(tint, |d, t| d.bg(t))
                            .overflow_y_scroll()
                            .track_scroll(&self.page_scroll)
                            .child(div().px(px(gutter)).pb(px(size::PILL_HEIGHT + size::PLAYER_BOTTOM + 40.0)).child(page)),
                    )
                    .children(bar)
                    .into_any_element()
            }
            hosts::Part::Sidebar => self.render_sidebar(window, cx),
            hosts::Part::Pill => {
                // While a knob is held it follows the pointer every frame. Playing,
                // the tick redraws it whenever the seek line or the time would
                // change (`playback::tick`): a seek line moves well under a pixel
                // a frame, so 60 frames a second only kept the GPU busy.
                if self.drag.is_some() {
                    window.request_animation_frame();
                }
                self.render_player_pill(panel_open, window, cx)
            }
            hosts::Part::SidePanel => {
                if self.side_panel == Some(state::ui::SidePanel::Lyrics) && (self.is_playing() || self.lyric_view.animating()) {
                    window.request_animation_frame();
                }
                self.render_side_panel(window, cx)
            }
            hosts::Part::FullScreen => {
                if self.full_screen == Some(state::ui::FullScreenPanel::Lyrics) && (self.is_playing() || self.lyric_view.animating()) {
                    window.request_animation_frame();
                }
                if self.full_screen_moving() {
                    window.request_animation_frame();
                }
                self.render_full_screen(window, cx)
            }
        }
    }

    // ---- knobs: seek bars and sliders ------------------------------------------------

    pub fn knob_value(&self, knob: Knob) -> f32 {
        if let Some((k, v)) = self.drag {
            if k == knob {
                return v;
            }
        }
        let pb = &self.settings.playback;
        match knob {
            Knob::Seek | Knob::FullSeek => {
                let d = self.duration();
                if d > 0.0 { (self.playhead() / d).clamp(0.0, 1.0) as f32 } else { 0.0 }
            }
            Knob::Volume | Knob::FullVolume => if pb.muted { 0.0 } else { pb.volume },
            Knob::Speed => (pb.speed - state::SPEED_MIN) / (state::SPEED_MAX - state::SPEED_MIN),
            Knob::Crossfade => pb.crossfade_sec / state::CROSSFADE_MAX_SEC,
            Knob::Preamp => (pb.equalizer.preamp_db / state::EQ_GAIN_DB + 1.0) / 2.0,
            Knob::Eq(i) => (pb.equalizer.bands_db[i] / state::EQ_GAIN_DB + 1.0) / 2.0,
        }
    }

    /// A slider track with fill; drag anywhere on it.
    pub fn knob(&mut self, knob: Knob, length: Option<f32>, fill: Hsla, track: Hsla, cx: &mut Context<Self>) -> AnyElement {
        let v = self.knob_value(knob);
        let bounds = self.knob_bounds.clone();
        let active = matches!(self.drag, Some((k, _)) if k == knob);
        let catcher = canvas(move |b, _, _| {
            bounds.borrow_mut().insert(knob, b);
        }, |_, _, _, _| {})
        .absolute()
        .size_full();
        let thickness = if active { 6.0 } else { 4.0 };
        let base = div()
            .id(SharedString::from(format!("knob-{knob:?}")))
            .relative()
            .flex()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                this.drag = Some((knob, this.knob_value(knob)));
                this.drag_to(ev.position, cx);
                cx.stop_propagation();
            }));
        if knob.vertical() {
            base.w(px(18.0))
                .h(px(length.unwrap_or(140.0)))
                .justify_center()
                .child(catcher)
                .child(
                    div()
                        .w(px(thickness))
                        .h_full()
                        .rounded(px(3.0))
                        .bg(track)
                        .flex()
                        .flex_col()
                        .justify_end()
                        .overflow_hidden()
                        .child(div().w_full().h(relative(v)).bg(fill)),
                )
                .into_any_element()
        } else {
            base.h(px(16.0))
                .when_some(length, |d, l| d.w(px(l)))
                .when(length.is_none(), |d| d.w_full())
                .items_center()
                .child(catcher)
                .child(div().w_full().h(px(thickness)).rounded(px(3.0)).bg(track).overflow_hidden().child(div().h_full().w(relative(v)).bg(fill)))
                .into_any_element()
        }
    }

    pub fn drag_to(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some((knob, _)) = self.drag else { return };
        let Some(b) = self.knob_bounds.borrow().get(&knob).copied() else { return };
        let v = if knob.vertical() {
            (b.bottom() - pos.y) / b.size.height
        } else {
            (pos.x - b.left()) / b.size.width
        }
        .clamp(0.0, 1.0);
        self.drag = Some((knob, v));
        let pb = &mut self.settings.playback;
        match knob {
            Knob::Seek | Knob::FullSeek => {}
            Knob::Volume | Knob::FullVolume => {
                pb.set_volume(v);
                pb.muted = false;
            }
            Knob::Speed => pb.set_speed(((state::SPEED_MIN + v * (state::SPEED_MAX - state::SPEED_MIN)) * 20.0).round() / 20.0),
            Knob::Crossfade => pb.set_crossfade((v * state::CROSSFADE_MAX_SEC).round()),
            Knob::Preamp => pb.equalizer.preamp_db = ((v * 2.0 - 1.0) * state::EQ_GAIN_DB * 2.0).round() / 2.0,
            Knob::Eq(i) => pb.equalizer.set_band(i, ((v * 2.0 - 1.0) * state::EQ_GAIN_DB * 2.0).round() / 2.0),
        }
        self.apply_engine_settings();
        // The player's own sliders redraw only the player; the settings page's need the page.
        match knob {
            Knob::Seek | Knob::FullSeek | Knob::Volume | Knob::FullVolume => self.notify_playhead(cx),
            _ => cx.notify(),
        }
    }

    pub fn end_drag(&mut self, cx: &mut Context<Self>) {
        let Some((knob, v)) = self.drag.take() else { return };
        match knob {
            Knob::Seek | Knob::FullSeek => {
                let d = self.duration();
                if d > 0.0 {
                    self.seek(v as f64 * d, cx);
                }
            }
            _ => self.update_settings(cx, |_| {}),
        }
        cx.notify();
    }

    // ---- keyboard (web `useKeyboardShortcuts.ts`) ------------------------------------

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::WindowExt as _;
        let k = &ev.keystroke;
        let typing = window.has_focused_input(cx);
        let primary = k.modifiers.control || k.modifiers.platform;
        match (k.key.as_str(), primary, k.modifiers.shift, k.modifiers.alt) {
            ("space", false, false, false) if !typing => self.play_pause(cx),
            ("right", true, false, false) => self.next(cx),
            ("left", true, false, false) => self.previous(cx),
            ("right", false, false, false) if !typing => {
                let to = self.position() + 10.0;
                self.seek(to, cx)
            }
            ("left", false, false, false) if !typing => {
                let to = (self.position() - 10.0).max(0.0);
                self.seek(to, cx)
            }
            ("up", true, false, false) => {
                let v = self.settings.playback.volume + 0.05;
                self.set_volume(v, cx)
            }
            ("down", true, false, false) => {
                let v = self.settings.playback.volume - 0.05;
                self.set_volume(v, cx)
            }
            ("m", false, false, false) if !typing => self.toggle_mute(cx),
            ("s", false, false, false) if !typing => self.toggle_shuffle(cx),
            ("r", false, false, false) if !typing => self.cycle_repeat(cx),
            ("l", false, false, false) if !typing => self.toggle_side_panel(SidePanel::Lyrics, cx),
            ("q", false, false, false) if !typing => self.toggle_side_panel(SidePanel::UpNext, cx),
            ("f", true, false, false) | ("k", true, false, false) | ("/", false, false, false) if primary || !typing => {
                if !matches!(self.route(), Route::Search { .. }) {
                    let query = self.last_search();
                    self.navigate(Route::Search { query }, cx);
                }
                self.search_input.update(cx, |s, cx| s.focus(window, cx));
            }
            ("left", false, false, true) | ("[", true, false, false) => self.go_back(cx),
            ("right", false, false, true) | ("]", true, false, false) => self.go_forward(cx),
            (",", true, false, false) => self.navigate(Route::Settings, cx),
            // The whole window fullscreen and back, from any page or the player.
            ("f11", false, false, false) => {
                window.toggle_fullscreen();
                cx.notify();
            }
            // Ctrl + (with or without Shift, main row or keypad), Ctrl −, Ctrl 0.
            ("=" | "+", true, _, false) => self.zoom(1, window, cx),
            ("-" | "_", true, _, false) => self.zoom(-1, window, cx),
            ("0", true, false, false) => self.zoom(0, window, cx),
            ("escape", _, _, _) => {
                if self.autoscrolling() {
                    self.stop_autoscroll(cx);
                } else if self.close_cover(cx) {
                } else if self.suggestions.is_some() {
                    self.suggestions = None;
                } else if self.nerd_stats_open {
                    self.nerd_stats_open = false;
                } else if self.full_screen.is_some() {
                    self.close_full_screen(cx);
                }
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    pub fn toggle_side_panel(&mut self, panel: SidePanel, cx: &mut Context<Self>) {
        if self.full_screen.is_some() {
            let want = match panel {
                SidePanel::Lyrics => FullScreenPanel::Lyrics,
                SidePanel::UpNext => FullScreenPanel::Queue,
            };
            self.full_screen = Some(if self.full_screen == Some(want) { FullScreenPanel::Artwork } else { want });
        } else {
            self.side_panel = if self.side_panel == Some(panel) { None } else { Some(panel) };
        }
        if panel == SidePanel::Lyrics {
            if let Some(t) = self.player.current().map(|e| e.track.clone()) {
                self.fetch_lyrics(&t, cx);
            }
        }
        cx.notify();
    }

    fn render_suggestions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let Some(s) = self.suggestions.clone() else { return div().into_any_element() };
        let queries: Vec<AnyElement> = s
            .queries
            .iter()
            .enumerate()
            .map(|(i, q)| {
                let text = q.text.clone();
                div()
                    .id(("suggest-q", i))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .h(px(30.0))
                    .px(px(10.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .hover(|d| d.bg(p.hover))
                    .child(svg_icon("search", 13.0, p.secondary))
                    .child(div().flex().child(div().text_color(p.secondary).child(q.typed.clone())).child(div().font_weight(FontWeight::SEMIBOLD).child(q.rest.clone())))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.set_search_text(&text, window, cx);
                        this.submit_search(text.clone(), cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let items: Vec<AnyElement> = s
            .items
            .iter()
            .enumerate()
            .map(|(i, it)| {
                let art = artwork(self, it.thumbnail.as_deref(), 32.0, size::R_ART_SMALL, it.kind == model::ItemKind::Artist, cx);
                let item = it.clone();
                div()
                    .id(("suggest-i", i))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .h(px(44.0))
                    .px(px(10.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .hover(|d| d.bg(p.hover))
                    .child(art)
                    .child(div().flex().flex_col().min_w_0().child(div().truncate().child(it.title.clone())).child(div().truncate().ty(ty::CALLOUT).text_color(p.secondary).child(it.subtitle.clone())))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.suggestions = None;
                        this.play_item(&item, Anora::source("Search", state::queue::SourceType::Search, None), cx);
                    }))
                    .into_any_element()
            })
            .collect();
        div()
            .id("suggestions")
            .absolute()
            .top(px(12.0 + 38.0 + 3.0))
            .left(self.search_field_left(window))
            .w(px(302.0))
            .max_h(px(480.0))
            .overflow_y_scroll()
            .p(px(6.0))
            .rounded(px(12.0))
            .bg(p.menu_bg)
            .border_1()
            .border_color(p.divider)
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.close_suggestions();
                cx.notify();
            }))
            .children(queries)
            .when(!items.is_empty(), |d| d.child(div().my(px(4.0)).h(px(1.0)).bg(p.divider)))
            .children(items)
            .into_any_element()
    }
}

/// Seconds as `m:ss` for the scrubber.
pub fn clock(seconds: f64) -> String {
    model::format_duration(seconds.max(0.0) as u32)
}

pub fn remaining(seconds: f64) -> String {
    format!("-{}", clock(seconds))
}

#[allow(dead_code)]
fn _now() -> u64 {
    now_ms()
}
