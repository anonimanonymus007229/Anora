//! The player (web `PlayerBar`, `Lcd`, `VolumeControl`, `UpNext`,
//! `LyricsPanel`, `FullScreenPlayer`, `MeshBackdrop`, `NerdStats`).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use state::RepeatMode;
use state::queue::Tier;
use state::ui::SidePanel;

use super::widgets::*;
use super::{clock, remaining};
use crate::app::{Anora, Knob, now_ms};
use crate::assets::icon;
use crate::theme::{TypeExt as _, size, ty};

impl Anora {
    // ---- the pill --------------------------------------------------------------------

    pub fn render_player_pill(&mut self, panel_open: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let np = self.player.now_playing.clone();
        let playing = self.is_playing();
        if playing != self.pulses.was_playing {
            self.pulses.was_playing = playing;
            self.pulses.play += 1;
        }
        let pulses = self.pulses;
        let has_track = np.is_some();
        let loading = matches!(self.player.status, state::PlayerStatus::Loading | state::PlayerStatus::Buffering);
        let has_next = has_track && (self.player.index + 1 < self.player.queue.len() as isize || self.player.repeat != RepeatMode::Off || self.player.autoplay);
        let shuffle = self.player.shuffle;
        let repeat = self.player.repeat;

        // `control`: grid, rounded 6px; disabled at 40%.
        let control = |id: &'static str, glyph: AnyElement, enabled: bool, pressed: Option<bool>, on: fn(&mut Anora, &mut Context<Anora>), cx: &mut Context<Anora>| {
            div()
                .id(id)
                .size(px(28.0))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .when(!enabled, |d| d.opacity(0.4))
                .when(pressed == Some(true), |d| d.bg(p.quinary))
                .when(enabled, |d| d.cursor_pointer())
                .child(glyph)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if enabled {
                        on(this, cx);
                    }
                    cx.stop_propagation();
                }))
                .into_any_element()
        };
        // Shuffle and repeat: secondary, primary when on (never the key colour).
        let toggle_color = |on: bool| if on { p.primary } else { p.secondary };
        let transport = div()
            .w(px(184.0 - 8.0))
            .mr(px(8.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .child(control("shuffle", super::transport::shuffle("pill", pulses.shuffle, 28.0, toggle_color(shuffle)), true, Some(shuffle), |a, cx| a.toggle_shuffle(cx), cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(control("prev", super::transport::skip("pill-prev", true, pulses.prev, 26.0, p.primary), has_track, None, |a, cx| a.previous(cx), cx))
                    .child(control(
                        "play",
                        if loading { super::transport::pill_loader("pill", 22.0, p.primary) } else { super::transport::play_pause("pill", playing, pulses.play, 28.0, p.primary) },
                        has_track,
                        None,
                        |a, cx| a.play_pause(cx),
                        cx,
                    ))
                    .child(control("next", super::transport::skip("pill-next", false, pulses.next, 26.0, p.primary), has_next, None, |a, cx| a.next(cx), cx)),
            )
            .child(control(
                "repeat",
                super::transport::repeat("pill", repeat == RepeatMode::One, pulses.repeat, 28.0, toggle_color(repeat != RepeatMode::Off)),
                true,
                Some(repeat != RepeatMode::Off),
                |a, cx| a.cycle_repeat(cx),
                cx,
            ));

        let lcd = self.render_lcd(window, cx);

        // The actions: 28 high, 24 wide, secondary; primary on hover or when on.
        let action = |id: &'static str, glyph: AnyElement, pressed: bool, fades: bool, volume_open: bool| {
            div()
                .id(id)
                .h(px(28.0))
                .w(px(24.0))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .cursor_pointer()
                .text_color(if pressed { p.primary } else { p.secondary })
                .hover(move |d| d.text_color(p.primary))
                .when(pressed, |d| d.bg(p.quinary))
                .when(fades && volume_open, |d| d.opacity(0.0))
                .child(glyph)
        };
        let volume_open = self.volume_open;
        let lyrics_on = self.side_panel == Some(SidePanel::Lyrics);
        let queue_on = self.side_panel == Some(SidePanel::UpNext);
        let liked = np.as_ref().map(|n| self.liked.contains(&n.video_id)).unwrap_or(false);
        let level = if self.settings.playback.muted { 0.0 } else { self.settings.playback.volume };
        let muted = self.settings.playback.muted;
        let weak = cx.weak_entity();
        let mut actions = div()
            .id("pill-actions")
            .relative()
            .flex_none()
            .min_w(px(57.0))
            .flex()
            .items_center()
            .justify_end()
            .gap(px(9.0))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| this.hover_volume_group(*hovered, cx)));
        if let Some(n) = np.clone() {
            let id = n.video_id.clone();
            actions = actions
                .child(
                    action("fav", svg_icon(if liked { "t-star-filled" } else { "t-star" }, 18.0, if liked { p.key } else { p.secondary }).into_any_element(), false, true, volume_open)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.toggle_like(id.clone(), cx);
                            cx.stop_propagation();
                        })),
                )
                .child(
                    div().when(volume_open, |d| d.opacity(0.0)).child(
                        Button::new("player-more")
                            .ghost()
                            .xsmall()
                            .icon(Icon::empty().path(icon("more-horizontal")))
                            .dropdown_menu(move |menu, _, cx| player_menu(menu, weak.clone(), cx)),
                    ),
                );
        }
        actions = actions
            .child(
                action("lyrics", svg_icon(if lyrics_on { "t-lyrics-active" } else { "t-lyrics" }, 18.0, if lyrics_on { p.primary } else { p.secondary }).into_any_element(), lyrics_on, true, volume_open)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.toggle_side_panel(SidePanel::Lyrics, cx);
                        cx.stop_propagation();
                    })),
            )
            .child(
                action("upnext", svg_icon("t-up-next", 18.0, if queue_on { p.primary } else { p.secondary }).into_any_element(), queue_on, true, volume_open)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.toggle_side_panel(SidePanel::UpNext, cx);
                        cx.stop_propagation();
                    })),
            )
            .child(self.render_volume_slider(Knob::Volume, level, 33.0, -2.0, window, cx))
            .child(
                action("mute", super::transport::volume_icon(level, 20.0, if muted { p.primary } else { p.secondary }).into_any_element(), muted, false, volume_open)
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.open_volume(cx);
                        }
                    }))
                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| this.scroll_volume(ev, cx)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.toggle_mute(cx);
                        cx.stop_propagation();
                    })),
            );

        // The web moves the pill aside with the panel, on the panel's own curve:
        // from 1280px wide it slides left by half the panel, narrower it's squeezed.
        let (was_open, from, since) = self.pill_aside;
        if was_open != panel_open {
            let el = (since.elapsed().as_secs_f32() / 0.3).clamp(0.0, 1.0);
            let now = from + (if was_open { 1.0 } else { 0.0 } - from) * crate::motion::ease_out_panel()(el);
            self.pill_aside = (panel_open, now, std::time::Instant::now());
        }
        let (target, from, since) = self.pill_aside;
        let el = (since.elapsed().as_secs_f32() / 0.3).clamp(0.0, 1.0);
        let aside = from + (if target { 1.0 } else { 0.0 } - from) * crate::motion::ease_out_panel()(el);
        if el < 1.0 {
            window.request_animation_frame();
        }
        let wide = window.viewport_size().width >= px(1280.0);
        let (shift, squeeze) = if wide { (aside * size::SIDE_PANEL / 2.0, 0.0) } else { (0.0, aside * size::SIDE_PANEL) };

        div()
            .absolute()
            .bottom(px(size::PLAYER_BOTTOM))
            .left(px(size::NAV_WIDTH - shift))
            .right(px(shift + squeeze))
            .flex()
            .justify_center()
            .px(px(20.0))
            .on_children_prepainted({
                let sink = self.fs.pill.clone();
                move |b, _, _| sink.set(b.first().copied())
            })
            .child(
                div()
                    .id("pill")
                    .group("pill")
                    .relative()
                    .w_full()
                    .max_w(px(size::PILL_MAX_WIDTH))
                    .h(px(size::PILL_HEIGHT))
                    .rounded(px(1000.0))
                    .bg(p.glass)
                    // glass-pill: 0 10px 40px glassMaterialShadowColor, and a 0.5px inner stroke.
                    .shadow(vec![BoxShadow { color: p.glass_shadow, offset: point(px(0.0), px(10.0)), blur_radius: px(40.0), spread_radius: px(0.0), inset: false }])
                    .border_1()
                    .border_color(p.glass_stroke)
                    .occlude()
                    .when(has_track, |d| d.cursor_pointer())
                    .px(px(16.0))
                    .flex()
                    .items_center()
                    .child(transport)
                    .child(lcd)
                    .child(actions)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if has_track {
                            this.open_full_screen(cx);
                        }
                    })),
            )
            .into_any_element()
    }

    /// The pill's middle (web `Lcd`): 34px artwork, the title and credits,
    /// and the seek line along the bottom with its times on hover.
    fn render_lcd(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let shell = || div().flex_1().min_w(px(180.0)).max_w(px(427.0)).h_full().px(px(16.0));
        let Some(np) = self.player.now_playing.clone() else {
            return shell()
                .flex()
                .items_center()
                .justify_center()
                .child(svg().path(crate::assets::web_icon("logo-mark")).w(px(26.0)).h(px(26.0 * 484.0 / 730.0)).text_color(p.tertiary))
                .into_any_element();
        };
        let art_el = artwork(self, np.artwork_url.as_deref(), 34.0, 6.0, false, cx);
        let explicit = self.player.current().map(|e| e.track.explicit).unwrap_or(false);
        let quality = self.stats.as_ref().and_then(|s| {
            if s.is_hi_res() || s.is_lossless() {
                Some(("q-lossless", if s.is_hi_res() { "Hi-Res Lossless" } else { "Lossless" }))
            } else {
                None
            }
        });
        let loading = self.player.status == state::PlayerStatus::Loading;
        let error = (self.player.status == state::PlayerStatus::Error).then(|| self.player.error.clone().unwrap_or_default());
        let fraction = self.knob_value(Knob::Seek);
        let dragging = matches!(self.drag, Some((Knob::Seek, _)));
        let dur = self.duration();
        let pos = if dragging { fraction as f64 * dur } else { self.playhead() };
        let bounds = self.knob_bounds.clone();

        let title_line = if np.title.is_empty() && loading {
            div().my(px(3.0)).h(px(10.0)).w(px(112.0)).rounded(px(1000.0)).bg(p.quaternary).into_any_element()
        } else {
            div()
                .flex()
                .min_w_0()
                .items_center()
                .child(div().min_w_0().truncate().ty(ty::BODY_EMPHASIZED).text_color(p.primary).child(np.title.clone()))
                .when(explicit, |d| d.child(div().ml(px(4.0)).child(explicit_badge(self))))
                .when_some(quality, |d, (glyph, _label)| d.child(svg().path(crate::assets::web_icon(glyph)).w(px(15.0)).h(px(8.0)).ml(px(6.0)).flex_none().text_color(p.primary.opacity(0.75))))
                .into_any_element()
        };
        let artists = self.player.current().map(|e| e.track.artists.clone()).unwrap_or_default();
        let second_line = match error {
            Some(e) => div().truncate().ty(ty::CALLOUT_MEDIUM).text_color(p.key).child(e).into_any_element(),
            None if np.artist.is_empty() && loading => div().mt(px(3.0)).h(px(8.0)).w(px(72.0)).rounded(px(1000.0)).bg(p.quinary).into_any_element(),
            None if !artists.is_empty() => artist_links_styled("lcd", &artists, true, ty::CALLOUT_MEDIUM, p.secondary, cx),
            None => div().truncate().ty(ty::CALLOUT_MEDIUM).text_color(p.secondary).child(np.artist.clone()).into_any_element(),
        };

        let seek_t = self.hover_t("seek", dragging, window);
        let time = |text: String| div().absolute().bottom(px(11.0)).ty(ty::TIME).text_color(p.primary).opacity(0.0).group_hover("scrub", |s| s.opacity(1.0)).when(dragging, |d| d.opacity(1.0)).child(text);
        let catcher = canvas(move |b, _, _| {
            bounds.borrow_mut().insert(Knob::Seek, b);
        }, |_, _, _, _| {})
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(5.0))
        .h(px(4.0));
        let scrubber = div()
            .id("scrub")
            .group("scrub")
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(14.0))
            .cursor_pointer()
            .child(catcher)
            .child(time(clock(pos)).left_0())
            .child(time(remaining((dur - pos).max(0.0))).right_0())
            .child({
                // 2 px, 4 px under the pointer (web `Lcd` Progress), rounded ends.
                let h = crate::motion::lerp(2.0, 4.0, seek_t);
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(6.0 - (h - 2.0) / 2.0))
                    .h(px(h))
                    .rounded(px(h / 2.0))
                    .bg(p.quaternary)
                    .child(crate::app::fill_bar(fraction, h, p.secondary))
            })
            .on_hover(cx.listener(|this, on: &bool, _, cx| this.set_hover("seek", *on, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                this.drag = Some((Knob::Seek, this.knob_value(Knob::Seek)));
                this.drag_to(ev.position, cx);
                cx.stop_propagation();
            }))
            .on_click(|_, _, cx| cx.stop_propagation());

        shell()
            .relative()
            .child(
                div()
                    .size_full()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .pb(px(6.0))
                    .child(
                        div()
                            .id("lcd-art")
                            .child(canvas({
                                let sink = self.fs.pill_art.clone();
                                move |b, _, _| sink.set(Some(b))
                            }, |_, _, _, _| {}).absolute().inset_0())
                            .relative()
                            .size(px(34.0))
                            .flex_none()
                            .rounded(px(6.0))
                            .overflow_hidden()
                            .bg(p.joe)
                            .child(art_el)
                            // Hovering the pill dims the artwork and shows the expand glyph.
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(hsla(0.0, 0.0, 0.0, 0.5))
                                    .opacity(0.0)
                                    .group_hover("pill", |s| s.opacity(1.0))
                                    .child(svg_icon("maximize2", 14.0, gpui_kit::white())),
                            )
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.open_full_screen(cx);
                                cx.stop_propagation();
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .flex_1()
                            .when(dragging, |d| d.opacity(0.3))
                            .group_hover("scrub", |s| s.opacity(0.3))
                            .child(title_line)
                            .child(second_line),
                    )
                    .child(scrubber),
            )
            .into_any_element()
    }

    /// The volume level that slides out beside the speaker (web
    /// `VolumeControl`): 96px wide, 33px in from the group's right edge, over
    /// the buttons it fades out; 8px to the right and clear while closed.
    /// `right`/`top` place it in its group; full screen shares it as `FullVolume`.
    pub fn render_volume_slider(&mut self, knob: Knob, level: f32, right: f32, top: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let open = self.volume_open;
        let version = self.volume_version;
        if !open && version == 0 {
            return div().into_any_element();
        }
        let bounds = self.knob_bounds.clone();
        let hover = if knob == Knob::FullVolume { "fs-volume" } else { "volume" };
        let dragging = matches!(self.drag, Some((k, _)) if k == knob);
        let level = if dragging { self.knob_value(knob) } else { level };
        let catcher = canvas(move |b, _, _| {
            bounds.borrow_mut().insert(knob, b);
        }, |_, _, _, _| {})
        .absolute()
        .size_full();
        let mut el = div()
            .id(hover)
            .absolute()
            .top(px(top))
            .h(px(32.0))
            .w(px(96.0))
            .flex()
            .items_center()
            .child(catcher)
            .child({
                let t = self.hover_t(hover, dragging, window);
                let h = crate::motion::lerp(4.0, 8.0, t);
                div()
                    .w_full()
                    .h(px(h))
                    .rounded(px(h / 2.0))
                    .bg(p.quaternary)
                    .child(crate::app::fill_bar(level, h, if t > 0.5 { p.primary } else { p.secondary }))
            })
            .on_hover(cx.listener(move |this, on: &bool, _, cx| this.set_hover(hover, *on, cx)));
        if open {
            el = el
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.drag = Some((knob, this.knob_value(knob)));
                    this.drag_to(ev.position, cx);
                    cx.stop_propagation();
                }))
                .on_click(|_, _, cx| cx.stop_propagation())
                .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| this.scroll_volume(ev, cx)));
        }
        let (from, to) = if open { (0.0, 1.0) } else { (1.0, 0.0) };
        el.with_animation(SharedString::from(format!("vol-{version}")), Animation::new(crate::motion::ms(150)), move |el, t| {
            let v = crate::motion::lerp(from, to, crate::motion::Curve::Ease.apply(t));
            el.opacity(v).right(px(right - 8.0 * (1.0 - v)))
        })
        .into_any_element()
    }

    // ---- side panel ------------------------------------------------------------------

    /// The glass panel on the right (web `SidePanel`): Up Next or the
    /// lyrics, sliding in over 0.3 s on the panel curve.
    pub fn render_side_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let panel = self.side_panel.unwrap_or(SidePanel::UpNext);
        if self.side_panel_shown.map(|(sp, _)| sp) != Some(panel) {
            let at = if self.side_panel_shown.is_some() { std::time::Instant::now() - std::time::Duration::from_secs(1) } else { std::time::Instant::now() };
            self.side_panel_shown = Some((panel, at));
        }
        let opened = self.side_panel_shown.map(|(_, at)| at.elapsed().as_secs_f32()).unwrap_or(1.0);
        let slide = crate::motion::ease_out_panel()((opened / 0.3).clamp(0.0, 1.0));
        if slide < 1.0 {
            window.request_animation_frame();
        }
        let body = match panel {
            SidePanel::UpNext => self.render_up_next(window, cx),
            SidePanel::Lyrics => self.render_lyrics(false, window, cx),
        };
        div()
            .id("side-panel")
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(-(1.0 - slide) * size::SIDE_PANEL))
            .w(px(size::SIDE_PANEL))
            .flex()
            .flex_col()
            .bg(p.glass)
            .shadow(vec![BoxShadow { color: p.glass_shadow, offset: point(px(0.0), px(10.0)), blur_radius: px(40.0), spread_radius: px(0.0), inset: false }])
            .border_l_1()
            .border_color(p.glass_stroke)
            .occlude()
            .child(body)
            .into_any_element()
    }

    /// Apple's Up Next (web `UpNext`) over the three-tier queue: what's
    /// next, then AutoPlay's section.
    pub fn render_up_next(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.queue_gap.moving() || self.queue_inserted.as_ref().is_some_and(|(_, at)| at.elapsed().as_secs_f32() < 0.5) {
            window.request_animation_frame();
        }
        self.queue_layout.borrow_mut().rows.clear();
        let p = self.palette;
        let index = self.player.index;
        let autoplay = self.player.autoplay;
        let repeat = self.player.repeat;
        let tiers: Vec<Tier> = self.player.queue.iter().map(|e| e.tier).collect();
        let autoplay_at = state::queue::autoplay_section_start(&tiers, index);
        let can_clear = !state::queue::upcoming_user_queue_indices(&tiers, index).is_empty();
        let upcoming: Vec<usize> = (0..self.player.queue.len()).filter(|i| (*i as isize) > index).collect();
        let playing_from = self.player.current().and_then(|e| e.source.as_ref().map(|s| s.title.clone()));
        let crossfade = self.settings.playback.crossfade_sec;
        let automix = self.settings.playback.automix;

        let circle = |id: &'static str| {
            div()
                .id(id)
                .size(px(32.0))
                .flex_none()
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(p.quinary)
                .hover(move |s| s.bg(p.quaternary))
        };
        let weak = cx.entity().downgrade();
        let header = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(20.0))
            .pb(px(12.0))
            // Below the window controls when the app draws them (web `UpNext`: 52px).
            .pt(px(if super::title_bar::draws_controls() { 52.0 } else { 23.0 }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .flex_1()
                    .gap(px(2.0))
                    .child(div().ty(ty::TITLE_2_EMPHASIZED).text_color(p.primary).child("Up Next"))
                    .when_some(playing_from, |d, from| d.child(div().truncate().ty(ty::CALLOUT).text_color(p.secondary).child(format!("Playing from {from}")))),
            )
            .when(can_clear, |d| {
                d.child(
                    div()
                        .id("upnext-clear")
                        .mr(px(4.0))
                        .ty(ty::TITLE_3)
                        .text_color(p.key)
                        .cursor_pointer()
                        .child("Clear")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.player.clear_up_next();
                            this.prepared_next = None;
                            this.prepare_next(cx);
                            cx.notify();
                        })),
                )
            })
            .child(
                circle("upnext-autoplay")
                    .child(svg_icon("infinity", 18.0, if autoplay { p.key } else { p.primary }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let on = !this.player.autoplay;
                        this.player.set_autoplay(on);
                        this.update_settings(cx, |s| s.playback.autoplay = on);
                        if on {
                            this.top_up_autoplay(true, cx);
                        }
                    })),
            )
            .child(
                Button::new("upnext-options")
                    .ghost()
                    .xsmall()
                    .rounded_full()
                    .icon(Icon::empty().path(icon("more-horizontal")))
                    .dropdown_menu(move |menu, _, _| {
                        let mut m = menu.label("Crossfade");
                        for seconds in state::CROSSFADE_CHOICES {
                            let w = weak.clone();
                            m = m.item(
                                PopupMenuItem::new(if seconds == 0 { "Off".to_string() } else { format!("{seconds} seconds") })
                                    .checked(!automix && (crossfade - seconds as f32).abs() < 0.01)
                                    .on_click(move |_, _, cx| {
                                        let _ = w.update(cx, |this, cx| {
                                            this.update_settings(cx, |s| {
                                                s.playback.crossfade_sec = seconds as f32;
                                                s.playback.automix = false;
                                            })
                                        });
                                    }),
                            );
                        }
                        let w = weak.clone();
                        m.item(PopupMenuItem::new("Automix").checked(automix).on_click(move |_, _, cx| {
                            let _ = w.update(cx, |this, cx| this.update_settings(cx, |s| s.playback.automix = true));
                        }))
                    }),
            );

        let body = if upcoming.is_empty() {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(12.0))
                .px(px(24.0))
                .pb(px(80.0))
                .text_center()
                .ty(ty::CALLOUT)
                .text_color(p.secondary)
                .child(div().ty(ty::CALLOUT_EMPHASIZED).child("Nothing in Up Next"))
                .child(if autoplay && repeat == RepeatMode::Off && index >= 0 { "AutoPlay is finding similar music." } else { "Songs you play next appear here." })
                .into_any_element()
        } else {
            // Only what's in view (plus a margin) is built: a long queue would
            // otherwise lay out every row on each frame. The rest is spacing.
            const ROW: f32 = crate::song_drag::ROW_HEIGHT;
            const AUTOPLAY_HEADER: f32 = 72.0;
            let top = f32::from(-self.queue_scroll.offset().y);
            let view = f32::from(self.queue_scroll.bounds().size.height).max(1200.0);
            let (shown_from, shown_to) = (top - 600.0, top + view + 600.0);
            let mut rows: Vec<AnyElement> = Vec::new();
            let mut y = 0.0;
            let mut skipped = 0.0;
            let mut autoplay_header = false;
            for &i in &upcoming {
                let header = i >= autoplay_at && !autoplay_header;
                autoplay_header |= header;
                // A song dragged in opens a gap where it would land.
                let gap = self.queue_gap.height_before(i);
                let height = if header { AUTOPLAY_HEADER } else { 0.0 } + gap + ROW;
                if y + height < shown_from || y > shown_to {
                    y += height;
                    skipped += height;
                    continue;
                }
                y += height;
                if skipped > 0.0 {
                    rows.push(div().h(px(skipped)).flex_none().into_any_element());
                    skipped = 0.0;
                }
                if header {
                    rows.push(
                        div()
                            .h(px(AUTOPLAY_HEADER))
                            .flex_none()
                            .mx(px(10.0))
                            .pb(px(8.0))
                            .flex()
                            .flex_col()
                            .justify_end()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .ty(ty::CALLOUT_EMPHASIZED)
                                    .text_color(p.primary)
                                    .child(svg_icon("infinity", 14.0, p.primary))
                                    .child("AutoPlay"),
                            )
                            .child(div().ty(ty::CALLOUT).text_color(p.secondary).child("Similar music, from YouTube Music’s radio."))
                            .into_any_element(),
                    );
                }
                if gap > 0.0 {
                    rows.push(div().h(px(gap)).flex_none().into_any_element());
                }
                let e = self.player.queue[i].clone();
                let e = &e;
                let i = &i;
                let row = self.queue_row(*i, e, cx);
                // The song just dropped in slides into its place.
                let landed = self.queue_inserted.as_ref().filter(|(id, at)| *id == e.entry_id && at.elapsed().as_secs_f32() < 0.5).map(|(_, at)| *at);
                rows.push(match landed {
                    Some(at) => div()
                        .child(row)
                        .with_animation(SharedString::from(format!("landed-{at:?}")), Animation::new(crate::motion::ms(320)), |el, t| {
                            let e = crate::motion::Curve::EaseOut.apply(t);
                            el.opacity(e).ml(px(24.0 * (1.0 - e)))
                        })
                        .into_any_element(),
                    None => row,
                });
            }
            let end_gap = skipped + self.queue_gap.height_before(self.player.queue.len());
            if end_gap > 0.0 {
                rows.push(div().h(px(end_gap)).flex_none().into_any_element());
            }
            div().id("upnext").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.queue_scroll).px(px(10.0)).pb(px(120.0)).children(rows).into_any_element()
        };
        let layout = self.queue_layout.clone();
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(canvas(move |b, _, _| layout.borrow_mut().area = Some(b), |_, _, _, _| {}).absolute().inset_0())
            .child(header)
            .child(body)
            .into_any_element()
    }

    /// A row: 55px, [art] 40px [title] 1fr [right] 40px, gap 12px, radius 6px.
    fn queue_row(&mut self, i: usize, e: &state::queue::QueueEntry, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let art = artwork(self, e.track.thumbnail.as_deref(), 40.0, size::R_ART_SMALL, false, cx);
        let weak = cx.weak_entity();
        let t = e.track.clone();
        let group: SharedString = format!("q{i}").into();
        let dropping = self.queue_drop == Some(i) && self.queue_drag.is_some_and(|f| f != i);
        let dragged = self.queue_drag == Some(i);
        let duration = e.track.duration_sec.map(|d| clock(d as f64)).unwrap_or_default();
        let artists_el = artist_links(format!("queue-{i}"), &e.track.artists, false, p.secondary, cx);
        let layout = self.queue_layout.clone();
        div()
            .id(("queue", i))
            // Measured for dropping songs between rows.
            .child(canvas(move |b, _, _| layout.borrow_mut().rows.push((i, b)), |_, _, _, _| {}).absolute().inset_0())
            .group(group.clone())
            .relative()
            .h(px(55.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .rounded(px(size::R_ROW))
            .hover(move |d| d.bg(p.quinary))
            .when(dragged, |d| d.opacity(0.4))
            .when(dropping, |d| d.child(div().absolute().left(px(10.0)).right(px(10.0)).top(px(-1.0)).h(px(2.0)).bg(p.key)))
            .child(
                div()
                    .relative()
                    .size(px(40.0))
                    .flex_none()
                    .child(art)
                    .child(
                        div()
                            .id(("queue-remove", i))
                            .absolute()
                            .top(px(-6.0))
                            .left(px(-6.0))
                            .size(px(22.0))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(p.thick_material)
                            .shadow(vec![BoxShadow { color: hsla(0.0, 0.0, 0.0, 0.27), offset: point(px(0.0), px(1.0)), blur_radius: px(3.0), spread_radius: px(0.0), inset: false }])
                            .invisible()
                            .group_hover(group.clone(), |s| s.visible())
                            .cursor_pointer()
                            .child(svg_icon("x", 12.0, p.primary))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.player.remove_at(i);
                                this.prepared_next = None;
                                this.prepare_next(cx);
                                cx.stop_propagation();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .cursor_pointer()
                    .child(div().truncate().ty(ty::BODY).text_color(p.primary).child(e.track.title.clone()))
                    .child(artists_el),
            )
            .child(
                div()
                    .relative()
                    .w(px(40.0))
                    .flex()
                    .justify_end()
                    .child(div().ty(ty::BODY).text_color(p.secondary).group_hover(group.clone(), |s| s.invisible()).child(duration))
                    .child(div().absolute().right_0().invisible().group_hover(group, |s| s.visible()).child(svg_icon("more-horizontal", 16.0, p.key))),
            )
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                if ev.click_count() >= 1 {
                    this.jump_to(i, cx);
                }
            }))
            // Drag to reorder: a key-colour line marks where it would land.
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _: &MouseDownEvent, _, _| {
                this.queue_drag = Some(i);
                this.queue_drop = None;
            }))
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                if this.queue_drag.is_some() && ev.pressed_button == Some(MouseButton::Left) && this.queue_drop != Some(i) {
                    this.queue_drop = Some(i);
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(move |this, _: &MouseUpEvent, _, cx| {
                if let (Some(from), Some(to)) = (this.queue_drag.take(), this.queue_drop.take()) {
                    if from != to {
                        this.player.move_entry(from, to);
                        this.prepared_next = None;
                        this.prepare_next(cx);
                        cx.stop_propagation();
                    }
                }
                cx.notify();
            }))
            .context_menu(move |menu, _, _| {
                let (w1, w2, w3) = (weak.clone(), weak.clone(), weak.clone());
                let track = t.clone();
                menu.item(PopupMenuItem::new("Play Now").on_click(move |_, _, cx| {
                    let _ = w1.update(cx, |this, cx| this.jump_to(i, cx));
                }))
                .item(PopupMenuItem::new("Play Next").on_click(move |_, _, cx| {
                    let track = track.clone();
                    let _ = w2.update(cx, |this, cx| {
                        this.player.remove_at(i);
                        this.play_next(track, cx);
                    });
                }))
                .separator()
                .item(PopupMenuItem::new("Remove from Up Next").on_click(move |_, _, cx| {
                    let _ = w3.update(cx, |this, cx| {
                        this.player.remove_at(i);
                        this.prepared_next = None;
                        this.prepare_next(cx);
                        cx.notify();
                    });
                }))
            })
            .into_any_element()
    }

    // ---- lyrics ----------------------------------------------------------------------

    // ---- Stats for nerds -------------------------------------------------------------

    pub fn render_nerd_stats(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let s = self.stats.clone().unwrap_or_default();
        let snap = self.snapshot.clone();
        let pb = &self.settings.playback;
        let mut rows: Vec<(&str, String)> = vec![
            ("Format", s.summary()),
            ("Codec", s.codec.clone().unwrap_or_else(|| "—".into())),
            ("Bitrate", s.bitrate_kbps.map(|k| format!("{k} kbps")).unwrap_or_else(|| "—".into())),
            ("Sample rate", s.sample_rate_hz.map(|r| format!("{:.1} kHz", r as f32 / 1000.0)).unwrap_or_else(|| "—".into())),
            ("Bit depth", s.bit_depth.map(|b| format!("{b}-bit")).unwrap_or_else(|| "—".into())),
            ("Channels", s.channels.map(|c| c.to_string()).unwrap_or_else(|| "—".into())),
            ("Source", if s.source.is_empty() { "—".into() } else { s.source.clone() }),
        ];
        if let Some(itag) = &s.itag {
            rows.push(("itag", itag.clone()));
        }
        if let Some(l) = s.loudness_db {
            rows.push(("Loudness", format!("{l:+.1} dB{}", if pb.normalize { " (normalised)" } else { "" })));
        }
        rows.push(("Buffer", format!("{:.1} s ahead", snap.buffered_ahead_sec)));
        rows.push(("Output", format!("{} · {:.1} kHz", snap.device, snap.output_rate as f32 / 1000.0)));
        rows.push(("Speed", format!("{:.2}×{}", pb.speed, if pb.keep_pitch && pb.speed != 1.0 { " (pitch kept)" } else { "" })));
        rows.push(("Transition", if pb.automix { format!("Automix, {} bars", pb.automix_bars) } else if pb.crossfade_sec > 0.0 { format!("Crossfade {:.0} s", pb.crossfade_sec) } else { "Gapless".into() }));
        if let Some(bpm) = snap.bpm {
            rows.push(("Tempo", format!("{bpm:.1} BPM")));
        }
        if let Some((_, f)) = &snap.blending {
            rows.push(("Blend", format!("{:.0}%", f * 100.0)));
        }
        rows.push(("EQ", if pb.equalizer.enabled { pb.equalizer.preset.label().to_string() } else { "Off".into() }));
        rows.push(("Skip silence", if pb.skip_silence { "On".into() } else { "Off".into() }));
        div()
            .id("nerd-stats")
            .absolute()
            .top(px(60.0))
            .right(px(24.0))
            .w(px(320.0))
            .p(px(14.0))
            .rounded(px(12.0))
            .bg(hsla(0.0, 0.0, 0.0, 0.72))
            .text_color(gpui_kit::white())
            .occlude()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .pb(px(6.0))
                    .child(div().ty(ty::HEADLINE).child("Stats for Nerds"))
                    .child(icon_button("stats-close", "x", 12.0, gpui_kit::white(), self, |a, _, cx| {
                        a.nerd_stats_open = false;
                        cx.notify();
                    }, cx)),
            )
            .children(rows.into_iter().map(|(k, v)| div().flex().gap(px(8.0)).ty(ty::FOOTNOTE).child(div().w(px(90.0)).flex_none().text_color(hsla(0.0, 0.0, 1.0, 0.6)).child(k.to_string())).child(div().flex_1().child(v))))
            .into_any_element()
    }
}

/// The player's "…" menu: sleep timer, speed, Stats for Nerds, Audio Pipeline, song actions.
pub(crate) fn player_menu(menu: gpui_kit::component::menu::PopupMenu, weak: WeakEntity<Anora>, cx: &App) -> gpui_kit::component::menu::PopupMenu {
    let Some(app) = weak.upgrade() else { return menu };
    let a = app.read(cx);
    let track = a.player.current().map(|e| e.track.clone());
    let sleep_label = a.sleep.label(now_ms());
    let act = |label: String, f: fn(&mut Anora, &mut Context<Anora>)| {
        let w = weak.clone();
        PopupMenuItem::new(label).on_click(move |_, _, cx| {
            let _ = w.update(cx, |this, cx| {
                f(this, cx);
                cx.notify();
            });
        })
    };
    let mut m = menu;
    if let Some(t) = &track {
        m = track_menu(m, t, weak.clone(), cx);
        if !t.video_id.starts_with("spotify:") {
            let (w, t) = (weak.clone(), t.clone());
            m = m.item(PopupMenuItem::new("Edit Song Info…").icon(Icon::empty().path(crate::assets::icon("pencil"))).on_click(move |_, _, cx| {
                let t = t.clone();
                let _ = w.update(cx, |this, cx| this.open_edit_song(t, cx));
            }));
        }
        m = m.separator();
    }
    m = m.label(match &sleep_label {
        Some(l) => format!("Sleep Timer — {l}"),
        None => "Sleep Timer".to_string(),
    });
    for minutes in state::sleep::SLEEP_PRESETS {
        let w = weak.clone();
        m = m.item(PopupMenuItem::new(format!("{minutes} minutes")).on_click(move |_, _, cx| {
            let _ = w.update(cx, |this, cx| {
                let fade = this.settings.sleep.fade_out;
                this.sleep.fade_out = fade;
                this.sleep.start_minutes(now_ms(), minutes);
                cx.notify();
            });
        }));
    }
    m = m.item(act("End of Song".into(), |a, _| a.sleep.start_after_track()));
    m = m.item(act("Custom…".into(), |a, _| a.dialog = Some(crate::views::dialogs::DialogRequest::SleepCustom)));
    if sleep_label.is_some() {
        m = m.item(act("Turn Off Timer".into(), |a, _| {
            a.sleep.cancel();
            if let Some(e) = &a.engine {
                e.set_sleep_gain(1.0);
            }
        }));
    }
    m.separator()
        .item(act(
            if a.private_session { "End Private Session".into() } else { "Private Session".into() },
            |a, cx| a.set_private_session(!a.private_session, cx),
        ))
        .item(act("Full Screen Player".into(), |a, cx| a.open_full_screen(cx)))
        .item(act(if a.nerd_stats_open { "Hide Stats for Nerds".into() } else { "Stats for Nerds".into() }, |a, _| a.nerd_stats_open = !a.nerd_stats_open))
        .item(act("Audio Pipeline…".into(), |a, _| a.dialog = Some(crate::views::dialogs::DialogRequest::Pipeline)))
        .item(act("Playback Settings…".into(), |a, cx| a.navigate(state::ui::Route::SettingsPage { section: state::ui::SettingsSection::Playback }, cx)))
}
