//! Wrapped: the year in music, from the play history (`storage::wrapped`).
//! Offered in the sidebar from December 27; the year so far is in Settings › Wrapped.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use state::queue::SourceType;
use state::ui::Route;
use storage::wrapped::Wrapped;

use super::widgets::*;
use crate::app::Anora;
use crate::theme::{TypeExt as _, size, ty};

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const MONTH_NAMES: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// The logo's red, light to deep.
fn red(light: bool) -> Hsla {
    if light { rgb(0xff4d6d).into() } else { rgb(0xc8102e).into() }
}

/// A pill on the red card: white, or white glass.
fn hero_button(id: &'static str, glyph: &str, label: &str, solid: bool, f: impl Fn(&mut Anora, &mut Context<Anora>) + 'static, cx: &mut Context<Anora>) -> Stateful<Div> {
    let (bg, fg) = if solid { (hsla(0.0, 0.0, 1.0, 1.0), red(false)) } else { (hsla(0.0, 0.0, 1.0, 0.2), hsla(0.0, 0.0, 1.0, 1.0)) };
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(7.0))
        .h(px(34.0))
        .px(px(16.0))
        .rounded(px(1000.0))
        .bg(bg)
        .text_color(fg)
        .ty(ty::BODY_EMPHASIZED)
        .cursor_pointer()
        .hover(|s| s.opacity(0.88))
        .child(svg_icon(glyph, 14.0, fg))
        .child(label.to_string())
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| f(this, cx)))
}

fn thousands(n: u32) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn plural(n: u32, one: &str) -> String {
    format!("{} {one}{}", thousands(n), if n == 1 { "" } else { "s" })
}

impl Anora {
    pub fn wrapped_view(&mut self, w: &Wrapped, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let white = hsla(0.0, 0.0, 1.0, 1.0);
        let soft = hsla(0.0, 0.0, 1.0, 0.78);
        let year = w.year;
        let so_far = storage::wrapped::date_of(storage::now_secs()).0 == year && storage::wrapped::season(storage::now_secs()).is_none();
        if w.plays == 0 {
            return div()
                .flex()
                .flex_col()
                .child(page_title(self, format!("{year} Wrapped")))
                .child(div().ty(ty::BODY).text_color(p.secondary).child("Nothing played yet this year. Play some music and your Wrapped fills in as you listen."))
                .into_any_element();
        }
        let top_tracks: Vec<model::Track> = w.top_songs.iter().map(|s| s.track.clone()).collect();
        let source = Anora::source(&format!("Your Top Songs {year}"), SourceType::Playlist, None);
        let (t1, s1, t2) = (top_tracks.clone(), source.clone(), top_tracks.clone());

        // ---- the hero card
        let stat = |value: String, label: &str| {
            div()
                .flex()
                .flex_col()
                .child(div().ty(ty::t(800.0, 34.0, 38.0)).text_color(white).child(value))
                .child(div().ty(ty::CALLOUT_EMPHASIZED).text_color(soft).child(label.to_string()))
        };
        let hero = div()
            .relative()
            .flex()
            .justify_between()
            .items_end()
            .gap(px(24.0))
            .p(px(32.0))
            .mt(px(if super::title_bar::draws_controls() { super::title_bar::CONTROL } else { 20.0 }))
            .rounded(px(24.0))
            .overflow_hidden()
            .bg(linear_gradient(135.0, linear_color_stop(red(true), 0.0), linear_color_stop(red(false), 1.0)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(div().flex().items_center().gap(px(8.0)).child(img(crate::assets::logo()).size(px(22.0)).rounded(px(5.0))).child(
                        div().ty(ty::CALLOUT_EMPHASIZED).text_color(soft).child(if so_far { "ANORA WRAPPED · SO FAR" } else { "ANORA WRAPPED" }),
                    ))
                    .child(div().ty(ty::t(800.0, 84.0, 88.0)).text_color(white).child(year.to_string()))
                    .child(div().ty(ty::TITLE_2).text_color(soft).child(format!("You pressed play {} and found {}.", plural(w.plays, "time"), plural(w.artists, "artist"))))
                    .child(
                        div()
                            .flex()
                            .gap(px(10.0))
                            .pt(px(18.0))
                            .child(hero_button("wrapped-play", "play", "Play Your Top Songs", true, move |a, cx| a.play_list(&t1, 0, s1.clone(), cx), cx))
                            .child(hero_button("wrapped-save", "list-plus", "Save as Anora Playlist", false, move |a, cx| a.save_wrapped_playlist(year, &t2, cx), cx)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(18.0))
                    .flex_none()
                    .child(stat(thousands(w.minutes), "minutes listened"))
                    .child(stat(thousands(w.songs), "different songs"))
                    .child(stat(thousands(w.days), "days with music")),
            );

        // ---- the top artist
        let top_artist = w.top_artists.first().map(|a| {
            let art = artwork(self, a.image.as_deref(), 150.0, 75.0, true, cx);
            let link = a.id.clone();
            div()
                .id("wrapped-top-artist")
                .flex()
                .items_center()
                .gap(px(28.0))
                .p(px(24.0))
                .rounded(px(20.0))
                .bg(p.shelf_bg)
                .when(link.is_some(), |d| d.cursor_pointer().hover(move |d| d.bg(p.hover)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(id) = link.clone() {
                        this.navigate(Route::Artist { id }, cx);
                    }
                }))
                .child(div().rounded(px(75.0)).shadow_lg().child(art))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(div().ty(ty::CALLOUT_EMPHASIZED).text_color(red(true)).child("YOUR TOP ARTIST"))
                        .child(div().ty(ty::t(800.0, 40.0, 46.0)).text_color(p.primary).child(a.name.clone()))
                        .child(div().ty(ty::TITLE_3).text_color(p.secondary).child(format!("{} · {} minutes together", plural(a.plays, "play"), thousands(a.minutes)))),
                )
        });

        // ---- ranked lists
        let rank_row = |rank: usize, art: AnyElement, title: String, sub: String, id: ElementId| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(12.0))
                .h(px(56.0))
                .px(px(8.0))
                .rounded(px(size::R_ROW))
                .child(div().w(px(26.0)).flex_none().ty(ty::TITLE_1_EMPHASIZED).text_color(if rank == 1 { red(true) } else { p.secondary }).child(rank.to_string()))
                .child(art)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(div().truncate().ty(ty::BODY_EMPHASIZED).text_color(p.primary).child(title))
                        .child(div().truncate().ty(ty::CALLOUT).text_color(p.secondary).child(sub)),
                )
        };
        let songs: Vec<AnyElement> = w
            .top_songs
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let art = artwork(self, s.track.thumbnail.as_deref(), 40.0, size::R_ART_SMALL, false, cx);
                let (tracks, source) = (top_tracks.clone(), source.clone());
                rank_row(i + 1, art, s.track.title.clone(), format!("{} · {}", s.track.artist_line(), plural(s.plays, "play")), ("wrapped-song", i).into())
                    .cursor_pointer()
                    .hover(move |d| d.bg(p.hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.play_list(&tracks, i, source.clone(), cx)))
                    .into_any_element()
            })
            .collect();
        let artists: Vec<AnyElement> = w
            .top_artists
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let art = artwork(self, a.image.as_deref(), 40.0, 20.0, true, cx);
                let link = a.id.clone();
                rank_row(i + 1, art, a.name.clone(), format!("{} minutes", thousands(a.minutes)), ("wrapped-artist", i).into())
                    .when(link.is_some(), |d| d.cursor_pointer().hover(move |d| d.bg(p.hover)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(id) = link.clone() {
                            this.navigate(Route::Artist { id }, cx);
                        }
                    }))
                    .into_any_element()
            })
            .collect();
        let column = |title: &str, rows: Vec<AnyElement>| {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .p(px(16.0))
                .rounded(px(20.0))
                .bg(p.shelf_bg)
                .child(div().pb(px(8.0)).px(px(8.0)).ty(ty::TITLE_2_EMPHASIZED).text_color(p.primary).child(title.to_string()))
                .children(rows)
        };

        // ---- albums
        let albums: Vec<AnyElement> = w
            .top_albums
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let art = artwork(self, a.image.as_deref(), 150.0, size::R_ART_LARGE, false, cx);
                let link = a.id.clone();
                div()
                    .id(("wrapped-album", i))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .w(px(150.0))
                    .when(link.is_some(), |d| d.cursor_pointer())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(id) = link.clone() {
                            this.navigate(Route::Album { id }, cx);
                        }
                    }))
                    .child(div().shadow_md().rounded(px(size::R_ART_LARGE)).child(art))
                    .child(div().truncate().ty(ty::BODY_EMPHASIZED).text_color(p.primary).child(format!("{}. {}", i + 1, a.name)))
                    .child(div().truncate().ty(ty::CALLOUT).text_color(p.secondary).child(format!("{} · {}", a.artist, plural(a.plays, "play"))))
                    .into_any_element()
            })
            .collect();

        // ---- month by month
        let peak = w.months.iter().copied().max().unwrap_or(0).max(1);
        let top_month = w.months.iter().enumerate().max_by_key(|(_, m)| **m).map(|(i, _)| i).unwrap_or(0);
        let bars = w.months.iter().enumerate().map(|(i, m)| {
            let h = 8.0 + 132.0 * (*m as f32 / peak as f32);
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_end()
                .gap(px(6.0))
                .flex_1()
                .h(px(170.0))
                .child(div().ty(ty::FOOTNOTE).text_color(p.secondary).child(if *m > 0 { thousands(*m) } else { String::new() }))
                .child(div().w_full().max_w(px(36.0)).h(px(h)).rounded(px(6.0)).bg(if i == top_month { red(true) } else { p.quinary }))
                .child(div().ty(ty::CALLOUT_EMPHASIZED).text_color(if i == top_month { p.primary } else { p.secondary }).child(MONTHS[i]))
        });

        // ---- facts
        let fact = |label: &str, value: String, detail: String| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .flex_1()
                .min_w(px(160.0))
                .p(px(18.0))
                .rounded(px(18.0))
                .bg(p.shelf_bg)
                .child(div().ty(ty::CALLOUT_EMPHASIZED).text_color(p.secondary).child(label.to_string()))
                .child(div().ty(ty::TITLE_1_EMPHASIZED).text_color(p.primary).line_clamp(2).child(value))
                .child(div().ty(ty::CALLOUT).text_color(p.secondary).child(detail))
        };
        let mut facts = vec![
            fact("Longest streak", plural(w.streak, "day"), "in a row with music".into()),
            fact("Biggest month", MONTH_NAMES[top_month].into(), format!("{} minutes", thousands(w.months[top_month]))),
        ];
        if let Some((m, d, minutes)) = w.top_day {
            facts.push(fact("Biggest day", format!("{} {d}", MONTH_NAMES[(m - 1) as usize]), format!("{} minutes in one day", thousands(minutes))));
        }
        if let Some(first) = &w.first {
            facts.push(fact("First song of the year", first.title.clone(), first.artist_line()));
        }

        let section = |title: &str| div().pt(px(36.0)).pb(px(12.0)).ty(ty::TITLE_1_EMPHASIZED).text_color(p.primary).child(title.to_string());
        div()
            .flex()
            .flex_col()
            .pb(px(40.0))
            .child(hero)
            .when_some(top_artist, |d, a| d.child(div().pt(px(24.0)).child(a)))
            .child(div().flex().gap(px(16.0)).pt(px(24.0)).child(column("Top Songs", songs)).child(column("Top Artists", artists)))
            .when(!albums.is_empty(), |d| d.child(section("Top Albums")).child(div().flex().flex_wrap().gap(px(20.0)).children(albums)))
            .child(section("Month by month"))
            .child(div().flex().items_end().gap(px(8.0)).p(px(20.0)).rounded(px(20.0)).bg(p.shelf_bg).children(bars))
            .child(section("The little things"))
            .child(div().flex().flex_wrap().gap(px(16.0)).children(facts))
            .into_any_element()
    }

    /// Wrapped's top songs as an Anora playlist.
    pub fn save_wrapped_playlist(&mut self, year: i32, tracks: &[model::Track], cx: &mut Context<Self>) {
        let id = match self.db.create_anora_playlist(&format!("Top Songs {year}")) {
            Ok(id) => id,
            Err(e) => return self.toast_error(format!("{e:#}")),
        };
        for t in tracks {
            let _ = self.db.add_to_anora_playlist(id, t);
        }
        self.anora_playlists = self.db.anora_playlists().unwrap_or_default();
        self.toast(format!("Saved Top Songs {year} to your Anora playlists"));
        cx.notify();
    }
}
