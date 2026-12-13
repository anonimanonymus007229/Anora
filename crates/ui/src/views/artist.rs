//! The artist page, as the web's `pages/ArtistPage.tsx` draws it: a
//! full-bleed hero (Apple Music's photograph and title logo where Apple has
//! the artist, YouTube's otherwise) melting into the page's tint, the name,
//! audience and a 56px Play; Latest Release beside Top Songs in one sideways
//! row; the shelves; About.

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use model::{ItemKind, MusicItem, Shelf};
use providers::apple::AppleArtistArt;
use state::queue::SourceType;
use state::ui::Route;

use super::shelf::{shelf_row, shelf_title};
use super::widgets::*;
use crate::app::Sonora;
use crate::assets::icon;
use crate::theme::{Palette, TypeExt as _, hex, ty};

/// The web's fallback hero shape when the photograph is too tall for a banner.
const HERO_ASPECT: f32 = 1165.0 / 604.0;

fn rgb6(c: u32) -> Hsla {
    hex((c << 8) | 0xff)
}

fn mix(a: Hsla, amount: f32, b: Hsla) -> Hsla {
    // `color-mix(in srgb, a amount, b)`.
    let (x, y) = (a.to_rgb(), b.to_rgb());
    let t = amount;
    Rgba { r: y.r + (x.r - y.r) * t, g: y.g + (x.g - y.g) * t, b: y.b + (x.b - y.b) * t, a: y.a + (x.a - y.a) * t }.into()
}

fn luminance(c: Hsla) -> f32 {
    let rgb = c.to_rgb();
    let lin = |v: f32| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    0.2126 * lin(rgb.r) + 0.7152 * lin(rgb.g) + 0.0722 * lin(rgb.b)
}

/// tokens.css `[data-tint]`: the labels recoloured for the tint behind them.
pub fn tinted(p: Palette, tint: Hsla, dark: bool) -> Palette {
    let (white, black) = (hex(0xffffffff), hex(0x000000ff));
    if dark {
        Palette {
            primary: hex(0xffffffeb),
            secondary: mix(white, 0.64, tint),
            tertiary: mix(white, 0.40, tint),
            divider: hex(0xffffff1f),
            hover: hex(0xffffff14),
            quinary: hex(0xffffff12),
            quaternary: hex(0xffffff24),
            pill_fg: black,
            pill_bg: white,
            joe: mix(white, 0.10, tint),
            ..p
        }
    } else {
        Palette {
            primary: hex(0x000000e0),
            secondary: mix(black, 0.60, tint),
            tertiary: mix(black, 0.40, tint),
            divider: hex(0x0000001f),
            hover: hex(0x00000012),
            quinary: hex(0x0000000f),
            quaternary: hex(0x00000024),
            pill_fg: white,
            pill_bg: black,
            joe: mix(black, 0.08, tint),
            ..p
        }
    }
}

fn release_year(subtitle: &str) -> i32 {
    // The first `\b(19|20)\d{2}\b`.
    let b = subtitle.as_bytes();
    for i in 0..b.len().saturating_sub(3) {
        let w = &b[i..i + 4];
        let edge_before = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        let edge_after = i + 4 == b.len() || !b[i + 4].is_ascii_alphanumeric();
        if edge_before && edge_after && w.iter().all(u8::is_ascii_digit) && (w.starts_with(b"19") || w.starts_with(b"20")) {
            return subtitle[i..i + 4].parse().unwrap_or(-1);
        }
    }
    -1
}

/// The newest album, single or EP on the artist's shelves, else a playlist.
fn latest_release(shelves: &[Shelf]) -> Option<MusicItem> {
    let pick = |kind: ItemKind| -> Vec<&MusicItem> { shelves.iter().flat_map(|s| s.items.iter().filter(move |i| i.kind == kind)).collect() };
    let mut candidates = pick(ItemKind::Album);
    if candidates.is_empty() {
        candidates = pick(ItemKind::Playlist);
    }
    let mut best: Option<(&MusicItem, i32)> = None;
    for item in candidates {
        let year = release_year(&item.subtitle);
        if best.is_none_or(|(_, y)| year > y) {
            best = Some((item, year));
        }
    }
    best.map(|(i, _)| i.clone())
}

impl Sonora {
    /// Apple Music's art for an artist, fetched once per name in the background.
    fn apple_artist(&mut self, name: &str, cx: &mut Context<Self>) -> Option<AppleArtistArt> {
        let key = providers::apple::normalized(name);
        if key.is_empty() {
            return None;
        }
        if let Some(art) = self.apple_art.get(&key) {
            return art.clone();
        }
        self.apple_art.insert(key.clone(), None);
        let name = name.to_string();
        self.bg(cx, move || providers::apple::artist_art(&name), move |this, found, _| match found {
            Ok(art) => {
                this.apple_art.insert(key, art);
            }
            Err(e) => {
                log::warn!("Apple Music artist art: {e:#}");
                // Try again next time the page opens.
                this.apple_art.remove(&key);
            }
        });
        None
    }

    pub(crate) fn artist_view(&mut self, a: &model::ArtistPage, cx: &mut Context<Self>) -> AnyElement {
        let apple = self.apple_artist(&a.name, cx);
        let yt_hero = a.hero_image.as_deref().map(|u| providers::youtube::artwork::at_pixels(u, 1600));
        let yt = yt_hero.as_deref().and_then(|u| self.artwork(u, self.page_layout.2.max(800.0), cx));
        let apple_hero = apple.as_ref().and_then(|art| self.artwork(&art.hero_url, self.page_layout.2.max(800.0), cx));
        let apple_logo = apple.as_ref().and_then(|art| art.logo_url.clone()).and_then(|u| self.artwork(&u, 400.0, cx));

        // ---- the tint: Apple's colour, or the photograph's
        let tint = match &apple {
            Some(art) => {
                let c = rgb6(art.background);
                Some((c, luminance(c) < 0.34))
            }
            None => yt.as_ref().map(|d| (crate::art::color(d.tint), d.tint_is_dark)),
        };
        let saved = self.palette;
        if let Some((c, dark)) = tint {
            self.page_tint = Some((c, dark));
            self.palette = tinted(saved, c, dark);
        }
        let p = self.palette;
        let page_bg = tint.map(|t| t.0).unwrap_or(p.page_bg);

        let (content_w, gutter, vw, vh) = self.page_layout;
        let full_w = content_w + gutter * 2.0;
        let aspect = apple.as_ref().map(|a| a.hero_aspect).filter(|a| *a >= 1.35).unwrap_or(HERO_ASPECT);
        let hero_h = (full_w / aspect).clamp(340.0, 704.0_f32.min(vh * 0.82).max(340.0));

        let top = Rc::new(self.filter_explicit(&a.top_songs));
        let source = Sonora::source(&format!("{}: Top Songs", a.name), SourceType::Artist, Some(&a.id));
        let (t1, s1) = (top.clone(), source.clone());

        // ---- the name: Apple's title logo, else the name in type
        let name_el = match (&apple, apple_logo) {
            (Some(art), Some(logo)) => {
                let max_h = (full_w / 1.93 * 0.3).min(vh * 0.21);
                let max_w = (full_w * 0.82).min(640.0);
                let h = max_h.min(max_w / art.logo_aspect.max(0.1));
                img(logo.image).w(px(h * art.logo_aspect)).h(px(h)).mb(px(6.0)).object_fit(ObjectFit::Contain).into_any_element()
            }
            _ => {
                let size = (vw * 0.05).clamp(34.0, 64.0);
                div()
                    .ty(ty::HEADER_EMPHASIZED)
                    .text_size(px(size))
                    .line_height(relative(1.05))
                    .text_color(p.primary)
                    .text_center()
                    .child(a.name.clone())
                    .into_any_element()
            }
        };
        let (play_fill, play_glyph) = match &apple {
            Some(art) => (
                art.key_color.map(rgb6).unwrap_or(if tint.is_some_and(|t| t.1) { hex(0xffffffff) } else { hex(0x111111ff) }),
                rgb6(art.background),
            ),
            None => (p.key_bg, gpui_kit::white()),
        };
        let can_play = !top.is_empty();
        let play = div()
            .id("artist-play")
            .mt(px(10.0))
            .size(px(56.0))
            .rounded_full()
            .bg(play_fill)
            .flex()
            .items_center()
            .justify_center()
            .shadow(vec![BoxShadow { color: hsla(0.0, 0.0, 0.0, 0.4), offset: point(px(0.0), px(2.0)), blur_radius: px(6.0), spread_radius: px(-4.0), inset: false }])
            .when(!can_play, |d| d.opacity(0.4))
            .when(can_play, |d| d.cursor_pointer())
            .child(svg_icon("play", 26.0, play_glyph))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if !t1.is_empty() {
                    this.play_list(&t1, 0, s1.clone(), cx);
                }
            }));

        let photo = |d: Option<crate::art::Decoded>| d.map(|d| img(d.image).absolute().inset_0().size_full().object_fit(ObjectFit::Cover));
        // The image melts into the page: on the left beside the sidebar, and at the bottom.
        let fade = |from: f32, to: f32| linear_gradient(90.0, linear_color_stop(page_bg.opacity(from), 0.0), linear_color_stop(page_bg.opacity(to), 1.0));
        let fade_down = |from: f32, to: f32| linear_gradient(180.0, linear_color_stop(page_bg.opacity(from), 0.0), linear_color_stop(page_bg.opacity(to), 1.0));
        let hero = div()
            .relative()
            .mx(px(-gutter))
            .h(px(hero_h))
            .overflow_hidden()
            .bg(page_bg)
            .when_some(if apple_hero.is_some() { None } else { photo(yt) }, |d, i| d.child(i))
            .when_some(photo(apple_hero), |d, i| d.child(i))
            .child(div().absolute().top_0().bottom_0().left_0().w(relative(0.08)).bg(fade(1.0, 0.48)))
            .child(div().absolute().top_0().bottom_0().left(relative(0.08)).w(relative(0.10)).bg(fade(0.48, 0.0)))
            .child(div().absolute().left_0().right_0().top(relative(0.45)).h(relative(0.35)).bg(fade_down(0.0, 0.7)))
            .child(div().absolute().left_0().right_0().top(relative(0.80)).bottom_0().bg(fade_down(0.7, 1.0)))
            .child(
                // The back chevron: frosted glass over the photograph.
                div()
                    .id("artist-back")
                    .absolute()
                    .top(px(16.0))
                    .left(px(gutter))
                    .size(px(36.0))
                    .rounded_full()
                    .bg(hsla(0.0, 0.0, 1.0, 0.10))
                    .border_1()
                    .border_color(hsla(0.0, 0.0, 1.0, 0.25))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(hsla(0.0, 0.0, 1.0, 0.20)))
                    .child(svg().path(icon("chevron-left")).size(px(20.0)).text_color(gpui_kit::white()))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.go_back(cx))),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(24.0))
                    .px(px(gutter))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.0))
                    .child(name_el)
                    .when_some(a.audience.clone(), |d, aud| d.child(div().ty(ty::CALLOUT_EMPHASIZED).text_color(p.secondary).child(aud)))
                    .child(play),
            );

        // ---- Latest Release beside Top Songs, in one row
        let latest = latest_release(&a.shelves);
        let row = self.latest_and_top(a, latest, top.clone(), source, cx);

        let shelves: Vec<AnyElement> = a.shelves.iter().enumerate().map(|(i, s)| shelf_view(self, s, 60 + i, cx)).collect();
        let about = a.description.clone().filter(|d| !d.trim().is_empty()).map(|desc| {
            div()
                .mt(px(12.0))
                .mb(px(40.0))
                .pt(px(36.0))
                .max_w(px(720.0))
                .child(div().ty(ty::TITLE_2_EMPHASIZED).text_color(p.primary).child(format!("About {}", a.name)))
                .child(div().mt(px(8.0)).ty(ty::BODY_TALL).text_color(p.secondary).child(desc))
        });
        let page = div().flex().flex_col().child(hero).children(row).children(shelves).children(about).into_any_element();
        self.palette = saved;
        page
    }

    fn latest_and_top(&mut self, a: &model::ArtistPage, latest: Option<MusicItem>, top: Rc<Vec<model::Track>>, source: state::queue::QueueSource, cx: &mut Context<Self>) -> Option<AnyElement> {
        if latest.is_none() && top.is_empty() {
            return None;
        }
        let p = self.palette;
        let vw = self.page_layout.2;
        let mut items: Vec<(AnyElement, f32, f32)> = Vec::new();
        if let Some(item) = latest {
            let side = if vw < 640.0 { 180.0 } else { 196.0 };
            let sized = item.thumbnail.as_deref().map(|u| providers::youtube::artwork::at_pixels(u, 400));
            let decoded = sized.as_deref().and_then(|u| self.artwork(u, side, cx));
            let r = px(crate::theme::size::R_ART_LARGE);
            let (open_a, open_b) = (item.clone(), item.clone());
            let src = Sonora::source(&item.title, SourceType::Album, Some(&item.id));
            let src2 = src.clone();
            let card = div()
                .flex()
                .flex_col()
                .child(div().mb(px(14.0)).min_h(px(22.0)).flex().items_center().ty(ty::TITLE_2_EMPHASIZED).text_color(p.primary).child("Latest Release"))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(16.0))
                        .child(
                            div()
                                .id("latest-art")
                                .size(px(side))
                                .flex_none()
                                .rounded(r)
                                .bg(p.joe)
                                .cursor_pointer()
                                .shadow(vec![BoxShadow { color: hsla(0.0, 0.0, 0.0, 0.4), offset: point(px(0.0), px(8.0)), blur_radius: px(24.0), spread_radius: px(-6.0), inset: false }])
                                .when_some(decoded, |d, dec| d.child(img(dec.image).size_full().rounded(r).object_fit(ObjectFit::Cover)))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.play_item(&open_a, src.clone(), cx))),
                        )
                        .child(
                            div()
                                .id("latest-meta")
                                .group("latest-title")
                                .max_w(px(168.0))
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .cursor_pointer()
                                .when(!item.subtitle.is_empty(), |d| d.child(div().truncate().ty(ty::CALLOUT).text_color(p.secondary).child(item.subtitle.clone())))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .ty(ty::BODY_EMPHASIZED)
                                        .text_color(p.primary)
                                        .child(div().min_w_0().line_clamp(2).group_hover("latest-title", |s| s.underline()).child(item.title.clone()))
                                        .when(item.explicit, |d| d.child(div().ml(px(4.0)).child(explicit_badge(self)))),
                                )
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.play_item(&open_b, src2.clone(), cx))),
                        ),
                );
            items.push((card.into_any_element(), side + 16.0 + 168.0, 0.0));
        }
        if !top.is_empty() {
            let col = if vw >= 1280.0 { 330.0 } else if vw >= 1000.0 { 310.0 } else if vw >= 768.0 { 295.0 } else { 270.0 };
            let gap = if vw >= 1000.0 { 20.0 } else { 10.0 };
            let ctx = RowContext { id: "top-songs", tracks: top.clone(), source, show_art: true, show_album: false, numbered: false };
            let columns = track_columns(self, &ctx, col, cx);
            let open = a.top_songs_see_all.clone().map(|link| -> Box<dyn Fn(&mut Sonora, &mut Window, &mut Context<Sonora>)> {
                Box::new(move |this, _, cx| this.navigate(Route::Playlist { id: link.browse_id.trim_start_matches("VL").to_string() }, cx))
            });
            let mut title = Some(shelf_title(self, "top-songs-title", "Top Songs".into(), open, cx));
            let first = !items.is_empty();
            for (i, column) in columns.into_iter().enumerate() {
                // The title sits over the first column and runs on past it; the
                // other columns keep its height free above them.
                let el = if i == 0 {
                    div().flex().flex_col().child(div().whitespace_nowrap().children(title.take())).child(column).into_any_element()
                } else {
                    div().pt(px(36.0)).child(column).into_any_element()
                };
                let before = if i == 0 { if first { 28.0 } else { 0.0 } } else { gap };
                items.push((el, col, before));
            }
        }
        let key = format!("artist-row-{}", a.id);
        Some(div().pt(px(36.0)).child(shelf_row(self, key, items, cx)).into_any_element())
    }
}
