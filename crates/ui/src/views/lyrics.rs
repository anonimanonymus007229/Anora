//! The lyrics (web `LyricsPanel` hosting am-lyrics 1.8.2): the side panel's
//! column and the full-screen player's right-hand column.
//!
//! am-lyrics is a DOM component; this redraws what it draws, from its
//! stylesheet's numbers:
//!
//! - Lines are SF Pro Display Bold at 28 px in the side panel (its compact
//!   tier, under 520 px wide), 26/30/36/42 px full screen by window width;
//!   line height 1.2; 20 px (compact) or `size × 0.7` between lines.
//! - The current line sits 18% (compact) or 30% (full) down and the lines
//!   glide there on `cubic-bezier(.41,0,.12,.99)` over 0.4 s, each line a
//!   little after the one above.
//! - Opacity steps away from the current line: 1, 0.8, 0.7, 0.58, then 0.46
//!   (the web's FAR_LINES rule), easing over 0.7 s.
//! - Words wipe left to right with a 30 px feathered edge; a started word
//!   lifts 3 px over 1 s; syllables move the wipe through the word.
//! - Answering vocals sit under the lead at 0.857em (compact) or 0.65em,
//!   their colours mixed half with #888; duet lines align right.
//! - Instrumental breaks show three breathing dots (0.4em) that fill in turn.
//!
//! The playhead is `LyricClock`: the engine reports every 100 ms and the clock
//! steers a smooth per-frame time from those readings.
//!
//! Not drawn: am-lyrics' blur (gpui has no element blur; the opacity steps
//! carry the depth) and its per-character glow.

use std::collections::HashMap;
use std::rc::Rc;
use std::cell::RefCell;
use std::time::Instant;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use providers::lyrics::{Alignment, LyricClock, LyricLine, LyricWord, LyricsResult, SourceState};

use crate::app::{Sonora, LyricsState};
use crate::assets::icon;
use crate::theme::{FONT_LYRICS, TypeExt as _, ty};
use crate::views::transport::pill_loader;

/// The view's memory between frames.
pub struct LyricView {
    pub clock: LyricClock,
    epoch: Instant,
    key: String,
    active: Option<usize>,
    previous: Option<usize>,
    changed_at: f64,
    /// How far the lines still had to travel when the current line changed (px).
    travel: f32,
    /// Each line's top within the column, and the viewport's height, from the last frame.
    tops: Rc<RefCell<(Vec<f32>, f32)>>,
    user_offset: f32,
    user_released: Option<(f64, f32)>,
    /// Wheel distance still to travel, eased out frame by frame, and when it last moved.
    user_pending: (f32, f64),
    wheel_at: f64,
    widths: HashMap<(String, u32), f32>,
    /// Each line's background vocal: shown or not, and when that last changed.
    backgrounds: HashMap<usize, (bool, f64)>,
    /// The background vocals' measured heights, for opening them smoothly.
    bg_heights: Rc<RefCell<HashMap<usize, f32>>>,
}

impl Default for LyricView {
    fn default() -> Self {
        Self {
            clock: LyricClock::new(0.0),
            epoch: Instant::now(),
            key: String::new(),
            active: None,
            previous: None,
            changed_at: f64::NEG_INFINITY,
            travel: 0.0,
            tops: Rc::new(RefCell::new((Vec::new(), 0.0))),
            user_offset: 0.0,
            user_released: None,
            user_pending: (0.0, 0.0),
            wheel_at: f64::NEG_INFINITY,
            widths: HashMap::new(),
            backgrounds: HashMap::new(),
            bg_heights: Rc::new(RefCell::new(HashMap::new())),
        }
    }
}

impl LyricView {
    pub fn now(&self) -> f64 {
        self.epoch.elapsed().as_secs_f64() * 1000.0
    }

    /// Whether anything is still moving, so frames must keep coming.
    pub fn animating(&self) -> bool {
        let now = self.now();
        now - self.changed_at < 1200.0
            || self.user_offset != 0.0
            || self.user_pending.0 != 0.0
            || self.backgrounds.values().any(|(_, at)| now - at < BG_OPEN_MS + 50.0)
    }

    fn width(&mut self, window: &Window, text: &str, size: f32) -> f32 {
        let key = (text.to_string(), (size * 10.0) as u32);
        if let Some(w) = self.widths.get(&key) {
            return *w;
        }
        let run = TextRun { len: text.len(), font: font(FONT_LYRICS).bold(), color: black(), background_color: None, underline: None, strikethrough: None };
        let w = f32::from(window.text_system().shape_line(SharedString::from(text.to_string()), px(size), &[run], None).width);
        if self.widths.len() > 4000 {
            self.widths.clear();
        }
        self.widths.insert(key, w);
        w
    }
}

/// Sizes for one place the lyrics are drawn.
#[derive(Clone, Copy)]
struct Metrics {
    size: f32,
    spacing: f32,
    inline: f32,
    anchor: f32,
    background: f32,
    full: bool,
}

impl Metrics {
    fn panel() -> Self {
        Self { size: 28.0, spacing: 20.0, inline: 14.0, anchor: 0.18, background: 0.857, full: false }
    }

    fn full(window_width: f32) -> Self {
        let size = if window_width >= 1680.0 {
            42.0
        } else if window_width >= 1320.0 {
            36.0
        } else if window_width >= 980.0 {
            30.0
        } else {
            26.0
        };
        Self { size, spacing: size * 0.7, inline: 0.0, anchor: 0.30, background: 0.65, full: true }
    }
}

/// The colours: am-lyrics' palette, or the web's light-panel theme.
#[derive(Clone, Copy)]
struct Inks {
    /// The sung colour.
    primary: Hsla,
    /// An inactive line.
    line: Hsla,
    /// The unsung part of the current line.
    unsung: Hsla,
    /// Every line at full opacity (the light theme).
    flat: bool,
}

/// am-lyrics' opacity for a line `distance` lines from the current one.
/// am-lyrics' background-vocal enter and exit durations.
const BG_OPEN_MS: f64 = 650.0;
const BG_CLOSE_MS: f64 = 450.0;

fn step_opacity(distance: usize) -> f32 {
    match distance {
        0 => 1.0,
        1 => 0.8,
        2 => 0.7,
        3 => 0.58,
        _ => 0.46,
    }
}

fn blend(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (x, y) = (a.to_rgb(), b.to_rgb());
    Rgba { r: x.r + (y.r - x.r) * t, g: x.g + (y.g - x.g) * t, b: x.b + (y.b - x.b) * t, a: x.a + (y.a - x.a) * t }.into()
}

fn rgb_hex(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// How far through `[start, end)` the playhead is, 0..1.
fn through(start: u64, end: u64, at: f64) -> f32 {
    providers::lyrics::progress(start, end, at)
}

impl Sonora {
    pub fn render_lyrics(&mut self, big: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let dark_surface = big || self.palette.dark;
        let p = if big { self.palette.full_screen() } else { self.palette };
        let Some(track) = self.player.current().map(|e| e.track.clone()) else {
            return self.lyrics_frame(big, None, empty(big, p.primary, p.secondary, "No lyrics available", "Play a song to see its lyrics here."), cx);
        };
        let key = self.lyrics_key(&track.video_id);
        let state = self.lyrics.get(&key);
        if state.is_none() {
            self.fetch_lyrics(&track, cx);
        }
        let loading = matches!(self.lyrics.get(&key), None | Some(LyricsState::Loading)) || self.player.status == state::PlayerStatus::Loading;
        let found = match self.lyrics.get(&key) {
            Some(LyricsState::Ready(r)) => r.clone(),
            _ => None,
        };
        let source = found.as_ref().map(|r| r.source.clone());
        let body = if loading && found.is_none() {
            div().flex_1().flex().items_center().justify_center().child(pill_loader("lyrics-loading", 24.0, p.secondary)).into_any_element()
        } else if let Some(r) = found {
            let inks = if dark_surface {
                Inks { primary: p.primary, line: crate::theme::mix(p.primary, 0.55), unsung: crate::theme::mix(p.primary, 0.55), flat: false }
            } else {
                Inks { primary: rgb_hex(0x222225), line: rgb_hex(0xB8B8BC), unsung: rgb_hex(0x8E8E93), flat: true }
            };
            let metrics = if big { Metrics::full(f32::from(window.viewport_size().width)) } else { Metrics::panel() };
            if r.synced {
                self.render_synced(&key, &r, metrics, inks, window, cx)
            } else {
                render_unsynced(&r, metrics, inks)
            }
        } else if let Some(picked) = self.lyric_picked.get(&track.video_id) {
            let label = state::lyrics_source(picked).map(|s| s.label).unwrap_or("this provider");
            empty(big, p.primary, p.secondary, &format!("Not on {label}"), "This provider hasn’t got this song. Pick another, or Best available, in the list above.")
        } else {
            empty(big, p.primary, p.secondary, "No lyrics available", "None of the lyric providers has this song. Try another in the list above.")
        };
        self.lyrics_frame(big, source, body, cx)
    }

    /// The cache key for a track's lyrics: the provider picked by hand, if any, is part of it.
    pub fn lyrics_key(&self, video_id: &str) -> String {
        match self.lyric_picked.get(video_id) {
            Some(p) => format!("{video_id}|{p}"),
            None => video_id.to_string(),
        }
    }

    /// The panel around the lines: the provider picker on hover.
    fn lyrics_frame(&mut self, big: bool, source: Option<String>, body: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let p = if big { self.palette.full_screen() } else { self.palette };
        let label = source.as_deref().and_then(state::lyrics_source).map(|s| s.label).unwrap_or("Lyrics");
        let weak = cx.entity().downgrade();
        let picker = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .p(px(4.0))
            .rounded_full()
            .when(!big, |d| d.bg(p.liquid_glass).shadow(vec![BoxShadow { color: p.glass_shadow, offset: point(px(0.0), px(4.0)), blur_radius: px(16.0), spread_radius: px(0.0), inset: false }]))
            .child(
                Button::new("lyrics-provider")
                    .ghost()
                    .xsmall()
                    .child(div().flex().items_center().gap(px(4.0)).ty(ty::CALLOUT_EMPHASIZED).text_color(p.secondary).child(label).child(svg().path(icon("chevron-down")).size(px(14.0)).text_color(p.secondary)))
                    .dropdown_menu(move |menu, _, cx| provider_menu(menu, weak.clone(), cx)),
            )
            .child(
                div()
                    .id("lyrics-settings")
                    .size(px(28.0))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_color(p.secondary)
                    .hover(|s| s.bg(p.quinary).text_color(p.primary))
                    .child(svg().path(icon("settings-2")).size(px(16.0)).text_color(p.secondary))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.navigate(state::ui::Route::SettingsPage { section: state::ui::SettingsSection::Appearance }, cx))),
            );
        let frame = div()
            .id(if big { "lyrics-full" } else { "lyrics-panel" })
            .group("lyrics-panel")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden();
        let body = div().flex_1().min_h_0().flex().flex_col().child(body);
        if big {
            frame
                .child(div().flex().items_center().justify_between().pb(px(4.0)).opacity(0.0).group_hover("lyrics-panel", |s| s.opacity(1.0)).child(picker))
                .child(body)
        } else {
            frame.child(body).child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .px(px(16.0))
                    .pt(px(6.0))
                    .child(div().opacity(0.0).group_hover("lyrics-panel", |s| s.opacity(1.0)).child(picker)),
            )
        }
            .into_any_element()
    }

    fn render_synced(&mut self, key: &str, r: &LyricsResult, m: Metrics, inks: Inks, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let lines = &r.lines;
        // ---- the playhead
        let playing = self.is_playing();
        let reported = self.position() * 1000.0;
        let view = &mut self.lyric_view;
        let now = view.now();
        if view.key != key {
            view.key = key.to_string();
            view.clock = LyricClock::new(reported);
            view.active = None;
            view.previous = None;
            view.changed_at = f64::NEG_INFINITY;
            // Nothing of the last song's glide or hand scrolling carries over.
            view.travel = 0.0;
            view.user_released = None;
            view.wheel_at = f64::NEG_INFINITY;
            view.user_offset = 0.0;
            view.user_pending = (0.0, 0.0);
            view.tops.borrow_mut().0.clear();
            view.backgrounds.clear();
            view.bg_heights.borrow_mut().clear();
        }
        let sampled_at = view.epoch_ms(self.position_at);
        let at = if playing && self.drag.is_none() {
            view.clock.frame(now, reported, Some(sampled_at), self.seek_epoch)
        } else {
            view.clock.hold(reported, now);
            reported
        };
        let active = providers::lyrics::active_line(lines, at as u64);
        // ---- the glide to the current line
        let (tops, viewport) = view.tops.borrow().clone();
        let top_of = |i: Option<usize>| i.and_then(|i| tops.get(i).copied()).unwrap_or(0.0);
        if active != view.active {
            let moved = top_of(active) - top_of(view.active);
            // What's left of the last glide carries into this one.
            let left = view.travel * (1.0 - lyric_glide(((now - view.changed_at) / 400.0).clamp(0.0, 1.0) as f32));
            view.travel = moved + left;
            view.previous = view.active;
            view.active = active;
            view.changed_at = now;
        }
        // A wheel notch glides over ~180 ms (as the page lists do) instead of jumping.
        if view.user_pending.0 != 0.0 {
            let dt = (now - view.user_pending.1).clamp(0.0, 50.0) as f32;
            let left = view.user_pending.0;
            let step = if left.abs() < 0.5 { left } else { left * (1.0 - (-dt / 60.0).exp()) };
            view.user_offset += step;
            view.user_pending = (left - step, now);
        }
        // Scrolling by hand: the lines follow the wheel, and settle back 2.5 s after it stops.
        if view.user_offset != 0.0 && now - view.wheel_at > 2500.0 {
            let (from_t, from) = *view.user_released.get_or_insert((now, view.user_offset));
            let t = ((now - from_t) / 500.0).clamp(0.0, 1.0) as f32;
            view.user_offset = from * (1.0 - lyric_glide(t));
            if t >= 1.0 {
                view.user_offset = 0.0;
                view.user_released = None;
            }
        }
        let scrolling = now - view.wheel_at < 2500.0;
        let column_top = viewport * m.anchor - top_of(active) + view.user_offset;
        let since = now - view.changed_at;
        let fade = ease(((since) / 700.0).clamp(0.0, 1.0) as f32);
        let previous = view.previous;

        // ---- the lines
        let mut rows: Vec<AnyElement> = Vec::with_capacity(lines.len() + 1);
        // Each row's glide offset this frame, taken back off its measured position.
        let mut travels: Vec<f32> = Vec::with_capacity(lines.len() + 1);
        for (i, line) in lines.iter().enumerate() {
            let distance = |a: Option<usize>| a.map(|a| a.abs_diff(i)).unwrap_or(i + 1);
            // A line whose singer runs on under the next one stays lit until it ends.
            let singing = providers::lyrics::singing(lines, i, at as u64, active);
            let target = if singing { step_opacity(0) } else { step_opacity(distance(active)) };
            let before = step_opacity(distance(previous));
            let mut opacity = if inks.flat { 1.0 } else { before + (target - before) * fade };
            if scrolling && Some(i) != active && !inks.flat {
                opacity = 0.8;
            }
            // Each line sets off a little after the one above it.
            let delay = if i as isize >= active.map(|a| a as isize).unwrap_or(0) { (distance(active) as f64 * 35.0).min(210.0) } else { 0.0 };
            let travel = self.lyric_view.travel * (1.0 - lyric_glide((((since - delay) / 400.0).clamp(0.0, 1.0)) as f32));
            // Full screen fades the lines out towards the bottom (the web's mask).
            if m.full && viewport > 0.0 {
                if let Some(top) = tops.get(i) {
                    let y = (column_top + top + travel) / viewport;
                    if y > 0.5 {
                        opacity *= (1.0 - (y - 0.5) / 0.5).clamp(0.0, 1.0);
                    }
                }
            }
            let is_active = singing;
            // Fading back: the line just handed over, or one that ran on under
            // the next and has now finished.
            let ended_ago = providers::lyrics::line_end_ms(line).map(|e| at - e as f64).filter(|d| *d >= 0.0 && *d < 1000.0);
            let ran_on = active.is_some_and(|a| a > i) && lines.get(i + 1).zip(providers::lyrics::line_end_ms(line)).is_some_and(|(n, e)| e > n.time_ms);
            let leaving = if singing {
                None
            } else if ran_on {
                ended_ago
            } else if Some(i) == previous && since < 1000.0 {
                Some(since)
            } else {
                None
            };
            let row = if line.is_gap() {
                gap_row(i, line, lines.get(i + 1).map(|n| n.time_ms), is_active, at, m, inks)
            } else {
                let lead = self.line_words(line, is_active, leaving, at, m.size, 1.0, inks, window);
                // Background vocals open when their line comes up and close once
                // sung (am-lyrics' `bg-expanded`): the current line's always, and a
                // line still being sung's until its adlib ends.
                let bg_open = line.background.as_ref().is_some_and(|b| {
                    Some(i) == active || (singing && providers::lyrics::line_end_ms(b).is_some_and(|e| at < e as f64))
                });
                let bg_t = {
                    let view = &mut self.lyric_view;
                    let entry = view.backgrounds.entry(i).or_insert((false, f64::NEG_INFINITY));
                    if entry.0 != bg_open {
                        // Turning round mid-way starts from where it had got to.
                        let dur = if bg_open { BG_OPEN_MS } else { BG_CLOSE_MS };
                        let done = if entry.1.is_finite() { ((now - entry.1) / if entry.0 { BG_OPEN_MS } else { BG_CLOSE_MS }).clamp(0.0, 1.0) } else { 1.0 };
                        *entry = (bg_open, now - (1.0 - done) * dur);
                    }
                    let dur = if entry.0 { BG_OPEN_MS } else { BG_CLOSE_MS };
                    let f = if entry.1.is_finite() { ((now - entry.1) / dur).clamp(0.0, 1.0) as f32 } else { 1.0 };
                    let eased = 1.0 - (1.0 - f).powi(4);
                    if entry.0 { eased } else { 1.0 - eased }
                };
                let bg_height = self.lyric_view.bg_heights.borrow().get(&i).copied().unwrap_or(m.size * m.background * 1.4);
                let bg_sink = self.lyric_view.bg_heights.clone();
                let background = line.background.as_ref().filter(|_| bg_t > 0.0).map(|b| {
                    let bg_inks = Inks { primary: blend(inks.primary, rgb_hex(0x888888), 0.5), unsung: blend(inks.unsung, rgb_hex(0x888888), 0.5), line: blend(inks.line, rgb_hex(0x888888), 0.5), ..inks };
                    // Adlibs sit on their singer's side: a duet partner's line on
                    // the right takes its background vocals with it.
                    let aligned;
                    let b: &LyricLine = if b.alignment == line.alignment {
                        b
                    } else {
                        aligned = LyricLine { alignment: line.alignment, ..(**b).clone() };
                        &aligned
                    };
                    let words = self.line_words(b, is_active, leaving, at, m.size * m.background, 1.1, bg_inks, window);
                    // The height opens with it, so the lines below make room smoothly.
                    div()
                        .h(px(bg_height * bg_t))
                        .overflow_hidden()
                        .child(
                            div()
                                .opacity(bg_t)
                                .mt(px(6.0 * (1.0 - bg_t)))
                                .child(words)
                                .on_children_prepainted(move |bounds, _, _| {
                                    if let Some(b) = bounds.first() {
                                        bg_sink.borrow_mut().insert(i, f32::from(b.size.height));
                                    }
                                }),
                        )
                });
                let t = line.time_ms as f64 / 1000.0;
                div()
                    .id(("lyric", i))
                    .px(px(10.0))
                    .py(px(2.0))
                    .rounded(px(16.0))
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .cursor_pointer()
                    .child(lead)
                    .children(background)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.seek(t, cx);
                        this.lyric_view.user_offset = 0.0;
                        this.lyric_view.user_pending = (0.0, 0.0);
                    }))
                    .into_any_element()
            };
            travels.push(travel);
            // The glide is drawn at fractions of a pixel (see `glide.rs`).
            rows.push(
                super::glide::glide(div().opacity(opacity).when(!line.is_gap(), |d| d.mb(px(m.spacing))).child(row), travel).into_any_element(),
            );
        }
        // The credit under the last line glides with it, instead of jumping to
        // its new place as the lines slide.
        let footer_travel = travels.last().copied().unwrap_or(0.0);
        travels.push(footer_travel);
        let footer = div().px(px(10.0)).pt(px(20.0)).pb(px(viewport * 0.5)).text_size(px(m.size * 0.5)).font_weight(FontWeight::NORMAL).text_color(inks.line).opacity(0.8).child(format!("Lyrics from {}", r.label));
        let tops_sink = self.lyric_view.tops.clone();
        let viewport_sink = self.lyric_view.tops.clone();
        let inline = m.inline;
        let column = div()
            .absolute()
            .left(px(inline))
            .right(px(inline))
            .top_0()
            .flex()
            .flex_col()
            .font_family(FONT_LYRICS)
            .font_weight(FontWeight::BOLD)
            .text_size(px(m.size))
            .line_height(relative(1.2))
            .children(rows)
            // am-lyrics' footer: half size, secondary, then half a screen of room.
            .child(super::glide::glide(footer, footer_travel))
            .on_children_prepainted(move |bounds, _, _| {
                let Some(first) = bounds.first() else { return };
                let shift = |i: usize| travels.get(i).copied().unwrap_or(0.0);
                let origin = f32::from(first.origin.y) - shift(0);
                // Where each line sits at rest (the glide offset taken off); the last child is the footer.
                tops_sink.borrow_mut().0 = bounds.iter().enumerate().map(|(i, b)| f32::from(b.origin.y) - shift(i) - origin).collect();
            });
        div()
            .on_children_prepainted(move |bounds, _, _| {
                if let Some(b) = bounds.first() {
                    viewport_sink.borrow_mut().1 = f32::from(b.size.height);
                }
            })
            .id("lyrics-lines")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _window, cx| {
                let dy = f32::from(ev.delta.pixel_delta(px(40.0)).y);
                let view = &mut this.lyric_view;
                // A mouse wheel's notch glides; a touchpad's precise deltas apply at once.
                if ev.delta.precise() {
                    view.user_offset += dy;
                } else {
                    if view.user_pending.0 == 0.0 {
                        view.user_pending.1 = view.now();
                    }
                    view.user_pending.0 += dy;
                }
                view.user_released = None;
                view.wheel_at = view.now();
                // The redraw asks for the frames the settle-back needs.
                this.notify_playhead(cx);
            }))
            .child(div().absolute().inset_0())
            .child(super::glide::glide(column, column_top))
            .into_any_element()
    }

    /// One line's words: word-synced lines wipe word by word, line-synced ones light up whole.
    #[allow(clippy::too_many_arguments)]
    fn line_words(&mut self, line: &LyricLine, active: bool, leaving: Option<f64>, at: f64, size: f32, line_height: f32, inks: Inks, window: &mut Window) -> AnyElement {
        let row = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .text_size(px(size))
            .line_height(relative(line_height))
            .when(line.alignment == Alignment::End, |d| d.justify_end());
        if line.words.is_empty() {
            // Line-synced: `.line-synced` is the palette at 0.55, and fades in over 0.2 s once current.
            let (color, opacity) = if active {
                // From where an upcoming line sits (the palette at 0.55) up to full, with no jump.
                let t = ease(((at - line.time_ms as f64) / 200.0).clamp(0.0, 1.0) as f32);
                (inks.primary, 0.55 + 0.45 * t)
            } else if inks.flat {
                (inks.line, 1.0)
            } else {
                (inks.primary, 0.55)
            };
            // A plain block, so the text wraps at the column's edge.
            return div()
                .w_full()
                .min_w_0()
                .text_size(px(size))
                .line_height(relative(line_height))
                .when(line.alignment == Alignment::End, |d| d.text_right())
                .text_color(color)
                .opacity(opacity)
                .child(line.text.clone())
                .into_any_element();
        }
        let gap = self.lyric_view.width(window, " ", size);
        let words: Vec<AnyElement> = line
            .words
            .iter()
            .enumerate()
            .map(|(wi, w)| {
                let pre = wi.checked_sub(1).and_then(|pi| pre_wipe_start(&line.words[pi], w));
                self.word(wi, w, pre, active, leaving, at, size, inks, window)
            })
            .collect();
        row.gap_x(px(gap)).children(words).into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn word(&mut self, index: usize, w: &LyricWord, pre: Option<f64>, active: bool, leaving: Option<f64>, at: f64, size: f32, inks: Inks, window: &mut Window) -> AnyElement {
        let text = w.text.trim().to_string();
        let text_el = |color: Hsla| div().whitespace_nowrap().text_color(color).child(text.clone());
        // Letter by letter, only a word that is moving is split into letters:
        // the one being sung, or one whose letters are still rising. Every
        // other word is drawn whole, as here (it looks the same, the letters
        // sit at their kerned places), which keeps the frame cheap.
        if self.settings.lyrics.letter_by_letter && active {
            let started = at >= w.start_ms as f64 || pre.is_some_and(|from| at >= from);
            if at >= w.end_ms as f64 + LETTER_LIFT_MS {
                // Every letter has finished rising.
                return super::glide::glide(div().id(("word", index)).child(text_el(inks.primary)), -3.0).into_any_element();
            }
            if started {
                return self.word_letters(index, w, pre, at, size, inks, window);
            }
        }
        // Inactive lines are one colour; a line that just stopped being current eases back to it.
        if !active {
            let base = if inks.flat { inks.line } else { inks.line };
            let color = match leaving {
                Some(since) if at >= w.end_ms as f64 => blend(inks.primary, base, ease((since / 700.0).clamp(0.0, 1.0) as f32)),
                _ => base,
            };
            let rise = match leaving {
                Some(since) if at >= w.start_ms as f64 => -3.0 * (1.0 - ease((since / 1000.0).clamp(0.0, 1.0) as f32)),
                _ => 0.0,
            };
            return super::glide::glide(div().id(("word", index)).child(text_el(color)), rise).into_any_element();
        }
        // A started word lifts 3 px over 1 s.
        let rise = if at >= w.start_ms as f64 { -3.0 * ease(((at - w.start_ms as f64) / 1000.0).clamp(0.0, 1.0) as f32) } else { 0.0 };
        // Before its start a word is unsung, unless its pre-wipe has begun.
        let pre_wiping = pre.filter(|&from| at >= from && at < w.start_ms as f64);
        if at < w.start_ms as f64 && pre_wiping.is_none() {
            return super::glide::glide(div().id(("word", index)).child(text_el(inks.unsung)), rise).into_any_element();
        }
        if at >= w.end_ms as f64 {
            return super::glide::glide(div().id(("word", index)).child(text_el(inks.primary)), rise).into_any_element();
        }
        // Mid-word: the wipe's edge, through syllables where they're timed.
        let width = self.lyric_view.width(window, &text, size);
        // am-lyrics' shared wipe: the solid edge runs 0 → W over the word with
        // the feather (`--am-lyrics-progression-feather`, 30px) leading it; a
        // pre-wiped word first brings that feather in, solid edge −F → 0.
        let feather = 30.0;
        let sung = if let Some(from) = pre_wiping {
            let t = ((at - from) / (w.start_ms as f64 - from).max(1.0)).clamp(0.0, 1.0) as f32;
            -feather * (1.0 - t)
        } else if w.syllables.is_empty() {
            width * through(w.start_ms, w.end_ms, at)
        } else {
            let chars: Vec<char> = text.chars().collect();
            let lead_trim = w.text.chars().take_while(|c| c.is_whitespace()).count();
            let s = w.syllables.iter().rev().find(|s| at >= s.start_ms as f64).unwrap_or(&w.syllables[0]);
            let from = s.start_char.saturating_sub(lead_trim).min(chars.len());
            let to = s.end_char.saturating_sub(lead_trim).min(chars.len()).max(from);
            let mut prefix = |n: usize| -> f32 {
                let t: String = chars[..n].iter().collect();
                if t.is_empty() { 0.0 } else { self.lyric_view.width(window, &t, size) }
            };
            let (a, b) = (prefix(from), prefix(to));
            a + (b - a) * through(s.start_ms, s.end_ms, at)
        };
        // The lit part, then the feather sampled per device-pixel column (as a
        // browser rasterises a gradient), so the edge glides by fractions of a
        // pixel instead of stepping with pixel-snapped clips.
        let col = 1.0 / window.scale_factor();
        let first = (sung.max(0.0) / col).floor() as i32;
        let last = ((sung + feather).min(width) / col).ceil() as i32;
        let mut layers: Vec<AnyElement> = Vec::with_capacity((last - first).max(0) as usize + 1);
        if first > 0 {
            layers.push(clip(first as f32 * col, text_el(inks.primary)));
        }
        for i in first..last {
            let centre = (i as f32 + 0.5) * col;
            let alpha = (1.0 - (centre - sung) / feather).clamp(0.0, 1.0);
            if alpha > 0.004 {
                layers.push(column(i as f32 * col, col, text_el(inks.primary).opacity(alpha)));
            }
        }
        super::glide::glide(div().id(("word", index)).relative().child(text_el(inks.unsung)).children(layers), rise).into_any_element()
    }
}

impl Sonora {
    /// "Letter-by-letter lyrics": the word laid out letter by letter, the same
    /// wipe running across it, and each letter lifting 3 px as the wipe
    /// reaches it, instead of the whole word at its start.
    ///
    /// Only for a word of the current line that has started and is still moving.
    #[allow(clippy::too_many_arguments)]
    fn word_letters(&mut self, index: usize, w: &LyricWord, pre: Option<f64>, at: f64, size: f32, inks: Inks, window: &mut Window) -> AnyElement {
        const LIFT_MS: f64 = LETTER_LIFT_MS;
        let feather = 30.0;
        let text = w.text.trim();
        let lead_trim = w.text.chars().take_while(|c| c.is_whitespace()).count();
        // Letters, a combining mark kept with the letter before it.
        let mut letters: Vec<(String, usize)> = Vec::new(); // (text, first char index)
        for (ci, ch) in text.chars().enumerate() {
            let combining = matches!(ch as u32, 0x0300..=0x036F | 0x0483..=0x0489 | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F | 0x200D | 0xFE0F);
            match letters.last_mut() {
                Some((l, _)) if combining => l.push(ch),
                _ => letters.push((ch.to_string(), ci)),
            }
        }
        // Each letter where it sits in the whole word (kerning included), so
        // switching between the whole word and its letters moves nothing.
        let chars: Vec<char> = text.chars().collect();
        let mut xs: Vec<f32> = Vec::with_capacity(letters.len());
        for (_, ci) in &letters {
            let prefix: String = chars[..*ci].iter().collect();
            xs.push(if prefix.is_empty() { 0.0 } else { self.lyric_view.width(window, &prefix, size) });
        }
        let total = self.lyric_view.width(window, text, size);
        let widths: Vec<f32> = (0..xs.len()).map(|i| xs.get(i + 1).copied().unwrap_or(total) - xs[i]).collect();
        let char_count = text.chars().count();
        // Where char `n` starts, across the letters (`char_count` → the end).
        let mut char_x = vec![total; char_count + 1];
        for (li, (_, ci)) in letters.iter().enumerate() {
            let next = letters.get(li + 1).map_or(char_count, |(_, c)| *c);
            for x in &mut char_x[*ci..next] {
                *x = xs[li];
            }
        }
        let x_of_char = |n: usize| char_x[n.min(char_count)];
        let syllable_span = |s: &providers::lyrics::LyricSyllable| {
            let from = s.start_char.saturating_sub(lead_trim).min(char_count);
            let to = s.end_char.saturating_sub(lead_trim).min(char_count).max(from);
            (x_of_char(from), x_of_char(to))
        };

        // The wipe's solid edge, as `word` works it out.
        let pre_wiping = pre.filter(|&from| at >= from && at < w.start_ms as f64);
        let sung = if at >= w.end_ms as f64 {
            f32::INFINITY
        } else if let Some(from) = pre_wiping {
            let t = ((at - from) / (w.start_ms as f64 - from).max(1.0)).clamp(0.0, 1.0) as f32;
            -feather * (1.0 - t)
        } else if at < w.start_ms as f64 {
            f32::NEG_INFINITY
        } else if w.syllables.is_empty() {
            total * through(w.start_ms, w.end_ms, at)
        } else {
            let s = w.syllables.iter().rev().find(|s| at >= s.start_ms as f64).unwrap_or(&w.syllables[0]);
            let (a, b) = syllable_span(s);
            a + (b - a) * through(s.start_ms, s.end_ms, at)
        };
        // When the wipe reaches x: through the syllable there, else the word.
        let reached_at = |x: f32| -> f64 {
            for s in &w.syllables {
                let (a, b) = syllable_span(s);
                if x >= a && x < b {
                    return s.start_ms as f64 + ((x - a) / (b - a).max(0.001)) as f64 * (s.end_ms as f64 - s.start_ms as f64);
                }
            }
            w.start_ms as f64 + (x / total.max(0.001)) as f64 * (w.end_ms as f64 - w.start_ms as f64)
        };

        let col = 1.0 / window.scale_factor();
        let children: Vec<AnyElement> = letters
            .iter()
            .zip(xs.iter().zip(&widths))
            .enumerate()
            .map(|(li, ((letter, _), (&x, &lw)))| {
                let text_el = |color: Hsla| div().whitespace_nowrap().text_color(color).child(letter.clone());
                let (body, rise) = {
                    let reached = reached_at(x);
                    let rise = if at >= reached { -3.0 * ease(((at - reached) / LIFT_MS).clamp(0.0, 1.0) as f32) } else { 0.0 };
                    let local = sung - x;
                    let body = if local >= lw + feather {
                        div().child(text_el(inks.primary))
                    } else if local <= -feather {
                        div().child(text_el(inks.unsung))
                    } else {
                        // The wipe inside this letter, per device-pixel column.
                        let first = (local.max(0.0) / col).floor() as i32;
                        let last = ((local + feather).min(lw) / col).ceil() as i32;
                        let mut layers: Vec<AnyElement> = Vec::new();
                        if first > 0 {
                            layers.push(clip(first as f32 * col, text_el(inks.primary)));
                        }
                        for i in first..last {
                            let centre = (i as f32 + 0.5) * col;
                            let alpha = (1.0 - (centre - local) / feather).clamp(0.0, 1.0);
                            if alpha > 0.004 {
                                layers.push(column(i as f32 * col, col, text_el(inks.primary).opacity(alpha)));
                            }
                        }
                        div().relative().child(text_el(inks.unsung)).children(layers)
                    };
                    (body, rise)
                };
                // Pinned to the word's own origin, then moved to its kerned
                // place by a fraction of a pixel: layout would round each
                // letter's box, and the letters would no longer sit where
                // the whole word's glyphs do.
                let letter = div().absolute().top_0().left_0().child(body.id(("letter", li)).flex_none());
                super::glide::glide_xy(letter, x, rise).into_any_element()
            })
            .collect();
        // The whole word, unseen, holds exactly the room the whole word takes
        // when it's drawn in one piece, so nothing beside it moves when a word
        // switches between the two; the letters are drawn over it.
        let room = div().whitespace_nowrap().text_color(transparent_black()).child(text.to_string());
        div().id(("word", index)).relative().flex_none().child(room).children(children).into_any_element()
    }
}

/// How long a letter takes to rise once the wipe reaches it.
const LETTER_LIFT_MS: f64 = 800.0;

/// When `next` starts wiping early (am-lyrics' pre-wipe): it must follow
/// `current` within 180 ms; the feather then comes in over 64 ms + 9 ms per
/// character (80–240 ms), but not before `current` is 100 ms from its end.
fn pre_wipe_start(current: &LyricWord, next: &LyricWord) -> Option<f64> {
    let gap = next.start_ms as f64 - current.end_ms as f64;
    if !(0.0..=180.0).contains(&gap) {
        return None;
    }
    let chars = next.text.chars().filter(|c| !c.is_whitespace()).count();
    if chars == 0 {
        return None;
    }
    let duration = (64.0 + chars as f64 * 9.0).clamp(80.0, 240.0);
    Some((next.start_ms as f64 - duration).max(current.end_ms as f64 - 100.0))
}

/// CSS `ease`, as a value.
fn ease(t: f32) -> f32 {
    crate::motion::ease()(t)
}

/// am-lyrics' line glide, `cubic-bezier(.41,0,.12,.99)`.
fn lyric_glide(t: f32) -> f32 {
    crate::motion::lyric_glide()(t)
}

/// One column `[x, x + w)` of a word, the word kept where it is.
fn column(x: f32, w: f32, child: impl IntoElement) -> AnyElement {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(x))
        .w(px(w))
        .overflow_hidden()
        .child(div().absolute().top_0().left(px(-x)).child(child))
        .into_any_element()
}

fn clip(width: f32, child: impl IntoElement) -> AnyElement {
    div().absolute().top_0().left_0().bottom_0().w(px(width.max(0.0))).overflow_hidden().child(child).into_any_element()
}

impl LyricView {
    fn epoch_ms(&self, at: Instant) -> f64 {
        at.saturating_duration_since(self.epoch).as_secs_f64() * 1000.0
    }
}

/// An instrumental break: three dots that grow in, breathe, fill in turn, and shrink away.
fn gap_row(i: usize, line: &LyricLine, next_ms: Option<u64>, active: bool, at: f64, m: Metrics, inks: Inks) -> AnyElement {
    if !active {
        return div().id(("gap", i)).h(px(0.0)).into_any_element();
    }
    // am-lyrics' `updateInstrumentalGap`, frame by frame.
    const PULSE: f64 = 4000.0;
    const ENTRY_FADE: f64 = 160.0;
    const ENTRY_SCALE: f64 = 400.0;
    const COLLAPSE_LEAD: f64 = 500.0;
    const EXIT_LEAD: f64 = 350.0;
    const BREATH_MIN: f64 = 0.85;
    const BREATH_MAX: f64 = 1.12;
    const POP: f64 = 1.2;
    const POP_AT: f64 = 0.35;
    let start = line.time_ms as f64;
    let duration = (next_ms.map(|n| n as f64).unwrap_or(start + 4000.0) - start).max(1.0);
    let t = at - start;
    let exit_start = ENTRY_SCALE.max(duration - COLLAPSE_LEAD - EXIT_LEAD);
    let end = duration.min(exit_start + EXIT_LEAD);
    let tt = t.clamp(0.0, end);
    let (scale, opacity) = if tt >= exit_start {
        let progress = (tt - exit_start) / (end - exit_start).max(1.0);
        let popping = progress <= POP_AT;
        let phase = if popping { progress / POP_AT } else { (progress - POP_AT) / (1.0 - POP_AT) };
        let ease = phase * phase * (3.0 - 2.0 * phase);
        if popping { (BREATH_MIN + (POP - BREATH_MIN) * ease, 1.0) } else { (POP * (1.0 - ease), 1.0 - ease) }
    } else {
        let cycle = PULSE * 2.0;
        let phase = (tt + PULSE - exit_start % cycle + cycle) % cycle;
        let mix = (1.0 - (std::f64::consts::PI * phase / PULSE).cos()) / 2.0;
        let grow = (tt / ENTRY_SCALE).clamp(0.0, 1.0);
        let expo = if grow >= 1.0 { 1.0 } else { 1.0 - 2f64.powf(-10.0 * grow) };
        ((BREATH_MAX + (BREATH_MIN - BREATH_MAX) * mix) * expo, (tt / ENTRY_FADE).clamp(0.0, 1.0))
    };
    let (scale, opacity) = (scale as f32, opacity as f32);
    // Each dot lights 0.25 → 1 in turn over the time before the exit.
    let third = exit_start / 3.0;
    let lit: [f32; 3] = std::array::from_fn(|d| (0.25 + 0.75 * ((t - d as f64 * third) / third.max(1.0)).clamp(0.0, 1.0)) as f32);
    // `.lyrics-syllable`: 0.4em dots, 0.08em margin on each side.
    let dot = m.size * 0.4;
    let margin = m.size * 0.08;
    let group = 3.0 * (dot + 2.0 * margin);
    let color = inks.primary;
    // Painted at their exact fractional size, scaled about the group's centre
    // (`transform-origin: 50%`), so they breathe as smooth circles.
    let dots = canvas(|_, _, _| {}, move |b, _, window, _| {
        let cx = f32::from(b.origin.x) + group / 2.0;
        let cy = f32::from(b.origin.y) + f32::from(b.size.height) / 2.0;
        for (d, lit) in lit.iter().enumerate() {
            let x = f32::from(b.origin.x) + d as f32 * (dot + 2.0 * margin) + margin + dot / 2.0;
            let x = cx + (x - cx) * scale;
            let r = dot * scale / 2.0;
            let alpha = opacity * lit;
            if r <= 0.01 || alpha <= 0.0 {
                continue;
            }
            let bounds = Bounds { origin: point(px(x - r), px(cy - r)), size: size(px(r * 2.0), px(r * 2.0)) };
            window.paint_quad_unsnapped(fill_quad(bounds, color.opacity(alpha)).corner_radii(px(r)));
        }
    })
    .w(px(group))
    .h(px(dot * POP as f32));
    div()
        .id(("gap", i))
        .h(px(40.0 + 16.0 + m.spacing))
        .px(px(10.0))
        .flex()
        .items_center()
        .child(dots)
        .into_any_element()
}

fn fill_quad(bounds: Bounds<Pixels>, color: Hsla) -> PaintQuad {
    gpui_kit::fill(bounds, color)
}

/// Lyrics with no timing: every line at once, scrolled by hand.
fn render_unsynced(r: &LyricsResult, m: Metrics, inks: Inks) -> AnyElement {
    div()
        .id("lyrics-unsynced")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(m.inline))
        .pt(px(if m.full { 0.0 } else { 48.0 }))
        .font_family(FONT_LYRICS)
        .font_weight(FontWeight::BOLD)
        .text_size(px(m.size))
        .line_height(relative(1.2))
        .text_color(inks.primary)
        .children(r.lines.iter().map(|l| div().px(px(10.0)).mb(px(m.spacing)).opacity(if inks.flat { 1.0 } else { 0.8 }).child(if l.text.is_empty() { " ".to_string() } else { l.text.clone() })))
        .child(div().px(px(10.0)).pt(px(20.0)).pb(px(200.0)).text_size(px(m.size * 0.5)).font_weight(FontWeight::NORMAL).text_color(inks.line).child(format!("Lyrics from {}", r.label)))
        .into_any_element()
}

fn empty(big: bool, primary: Hsla, secondary: Hsla, title: &str, body: &str) -> AnyElement {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .px(px(24.0))
        .when(!big, |d| d.pb(px(80.0)))
        .text_center()
        .text_color(secondary)
        .map(|d| if big { d.ty(ty::TITLE_3) } else { d.text_size(px(12.0)).line_height(px(16.0)) })
        .child(div().text_color(primary).map(|d| if big { d.ty(ty::TITLE_1_EMPHASIZED) } else { d.font_weight(FontWeight::SEMIBOLD) }).child(title.to_string()))
        .child(body.to_string())
        .into_any_element()
}

/// The provider picker: Best available, each enabled source with how it answered, and the settings.
fn provider_menu(menu: gpui_kit::component::menu::PopupMenu, weak: WeakEntity<Sonora>, cx: &App) -> gpui_kit::component::menu::PopupMenu {
    let Some(app) = weak.upgrade() else { return menu };
    let a = app.read(cx);
    let Some(video) = a.player.current().map(|e| e.track.video_id.clone()) else { return menu };
    let picked = a.lyric_picked.get(&video).cloned();
    let states = a.lyric_source_states.lock().get(&video).cloned().unwrap_or_default();
    let secondary = a.palette.secondary;
    let pick = |id: Option<String>| {
        let w = weak.clone();
        let video = video.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            let _ = w.update(cx, |this, cx| {
                match &id {
                    Some(id) => this.lyric_picked.insert(video.clone(), id.clone()),
                    None => this.lyric_picked.remove(&video),
                };
                if let Some(t) = this.player.current().map(|e| e.track.clone()) {
                    this.fetch_lyrics(&t, cx);
                }
                cx.notify();
            });
        }
    };
    let mut m = menu.item(PopupMenuItem::new("Best available").checked(picked.is_none()).on_click(pick(None))).separator().label("Providers");
    for id in a.settings.lyrics.enabled_sources() {
        let label = state::lyrics_source(&id).map(|s| s.label).unwrap_or("?");
        let state = states.get(&id).copied();
        let item = PopupMenuItem::element(move |_, _| {
            div()
                .flex()
                .w_full()
                .min_w(px(180.0))
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(label)
                .child(match state {
                    Some(SourceState::Pending) => pill_loader("source-pending", 13.0, secondary),
                    Some(SourceState::Found) => svg().path(icon("check")).size(px(13.0)).text_color(secondary).into_any_element(),
                    Some(SourceState::Missing) => svg().path(icon("minus")).size(px(13.0)).text_color(secondary).into_any_element(),
                    None => div().into_any_element(),
                })
        })
        .checked(picked.as_deref() == Some(id.as_str()))
        .on_click(pick(Some(id.clone())));
        m = m.item(item);
    }
    let w = weak.clone();
    m.separator().item(PopupMenuItem::new("Lyric Settings…").on_click(move |_, _, cx| {
        let _ = w.update(cx, |this, cx| this.navigate(state::ui::Route::SettingsPage { section: state::ui::SettingsSection::Appearance }, cx));
    }))
}
