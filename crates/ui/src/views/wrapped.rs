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
        let key = if so_far { format!("{year}-so-far") } else { year.to_string() };
        if !self.wrapped_story_done.contains(&key) && self.wrapped_story.map(|s| s.0) != Some(year) {
            self.wrapped_story = Some((year, 0));
        }
        if let Some((y, slide)) = self.wrapped_story.filter(|s| s.0 == year) {
            let _ = y;
            return self.wrapped_story_view(w, slide, key, cx);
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
                            .child(hero_button("wrapped-save", "list-plus", "Save as Anora Playlist", false, move |a, cx| a.save_wrapped_playlist(year, &t2, cx), cx))
                            .child(hero_button("wrapped-replay", "repeat-2", "Watch Again", false, move |a, cx| {
                                a.wrapped_story = Some((year, 0));
                                cx.notify();
                            }, cx))
                            .when(storage::wrapped::season(storage::now_secs()) == Some(year) && self.wrapped_hidden != Some(year), |d| {
                                d.child(hero_button("wrapped-hide", "x", "Hide from Sidebar", false, move |a, cx| a.set_wrapped_hidden(year, true, cx), cx))
                            }),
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

// ---- the story: one thing at a time, then the full Wrapped ---------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Slide {
    Intro,
    Minutes,
    Discovery,
    TopSong,
    TopSongs,
    TopArtist,
    TopArtists,
    TopAlbum,
    Months,
    Habits,
    Outro,
}

fn slides(w: &Wrapped) -> Vec<Slide> {
    let mut s = vec![Slide::Intro, Slide::Minutes, Slide::Discovery];
    if !w.top_songs.is_empty() {
        s.push(Slide::TopSong);
    }
    if w.top_songs.len() > 1 {
        s.push(Slide::TopSongs);
    }
    if !w.top_artists.is_empty() {
        s.push(Slide::TopArtist);
    }
    if w.top_artists.len() > 1 {
        s.push(Slide::TopArtists);
    }
    if !w.top_albums.is_empty() {
        s.push(Slide::TopAlbum);
    }
    s.extend([Slide::Months, Slide::Habits, Slide::Outro]);
    s
}

/// Each slide's own colours, light to deep.
fn backdrop(slide: Slide) -> (u32, u32) {
    match slide {
        Slide::Intro | Slide::Outro => (0xff4d6d, 0xc8102e),
        Slide::Minutes => (0x7b2ff7, 0x2a0a6b),
        Slide::Discovery => (0x00b4d8, 0x03045e),
        Slide::TopSong => (0xff8a00, 0xc2185b),
        Slide::TopSongs => (0x1db954, 0x0b3d20),
        Slide::TopArtist => (0xff4d6d, 0x6a0dad),
        Slide::TopArtists => (0xf72585, 0x3a0ca3),
        Slide::TopAlbum => (0xffb703, 0xfb5607),
        Slide::Months => (0x4cc9f0, 0x3a0ca3),
        Slide::Habits => (0x06d6a0, 0x118ab2),
    }
}

impl Anora {
    fn wrapped_story_view(&mut self, w: &Wrapped, at: usize, key: String, cx: &mut Context<Self>) -> AnyElement {
        let list = slides(w);
        let at = at.min(list.len() - 1);
        let slide = list[at];
        let last = at + 1 == list.len();
        let year = w.year;
        let white = hsla(0.0, 0.0, 1.0, 1.0);
        let soft = hsla(0.0, 0.0, 1.0, 0.78);
        let big = |text: String| div().ty(ty::t(800.0, 54.0, 60.0)).text_color(white).child(text);
        let huge = |text: String| div().ty(ty::t(800.0, 96.0, 100.0)).text_color(white).child(text);
        let line = |text: String| div().ty(ty::t(500.0, 20.0, 28.0)).text_color(soft).child(text);
        let small = |text: String| div().ty(ty::TITLE_3).text_color(soft).child(text);
        let mut ranked = |rows: Vec<(Option<String>, String, String)>, round: bool, cx: &mut Context<Self>| {
            let items: Vec<AnyElement> = rows
                .into_iter()
                .enumerate()
                .map(|(i, (image, title, sub))| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(16.0))
                        .child(div().w(px(34.0)).ty(ty::t(800.0, 28.0, 32.0)).text_color(white).child((i + 1).to_string()))
                        .child(artwork(self, image.as_deref(), 56.0, if round { 28.0 } else { 8.0 }, round, cx))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(div().truncate().ty(ty::t(700.0, 20.0, 26.0)).text_color(white).child(title))
                                .child(div().truncate().ty(ty::BODY).text_color(soft).child(sub)),
                        )
                        .into_any_element()
                })
                .collect();
            div().flex().flex_col().gap(px(14.0)).pt(px(12.0)).w(px(460.0)).children(items)
        };

        let content: AnyElement = match slide {
            Slide::Intro => div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.0))
                .child(img(crate::assets::logo()).size(px(64.0)).rounded(px(14.0)))
                .child(small(if key.ends_with("so-far") { "Anora Wrapped · so far".into() } else { "Anora Wrapped".into() }))
                .child(huge(year.to_string()))
                .child(line("Let's look back at your year in music.".into()))
                .into_any_element(),
            Slide::Minutes => div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.0))
                .child(line("This year you listened for".into()))
                .child(huge(thousands(w.minutes)))
                .child(big("minutes".into()))
                .child(small(format!("That's about {} hours of music.", thousands(w.minutes / 60))))
                .into_any_element(),
            Slide::Discovery => div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.0))
                .child(line("You played".into()))
                .child(huge(thousands(w.songs)))
                .child(big(format!("different songs by {}", plural(w.artists, "artist"))))
                .when_some(w.first.clone(), |d, t| d.child(small(format!("It all started with {} by {}.", t.title, t.artist_line()))))
                .into_any_element(),
            Slide::TopSong => {
                let s = &w.top_songs[0];
                let art = artwork(self, s.track.thumbnail.as_deref(), 240.0, 16.0, false, cx);
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.0))
                    .child(line("Your song of the year".into()))
                    .child(div().shadow_lg().rounded(px(16.0)).child(art))
                    .child(big(s.track.title.clone()))
                    .child(small(format!("{} · you played it {}", s.track.artist_line(), plural(s.plays, "time"))))
                    .into_any_element()
            }
            Slide::TopSongs => {
                let rows = w.top_songs.iter().take(5).map(|s| (s.track.thumbnail.clone(), s.track.title.clone(), s.track.artist_line())).collect();
                div().flex().flex_col().items_center().gap(px(6.0)).child(line("Your top songs".into())).child(ranked(rows, false, cx)).into_any_element()
            }
            Slide::TopArtist => {
                let a = &w.top_artists[0];
                let art = artwork(self, a.image.as_deref(), 240.0, 120.0, true, cx);
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.0))
                    .child(line("The artist you couldn't stop playing".into()))
                    .child(div().shadow_lg().rounded(px(120.0)).child(art))
                    .child(big(a.name.clone()))
                    .child(small(format!("{} minutes together, {}", thousands(a.minutes), plural(a.plays, "play"))))
                    .into_any_element()
            }
            Slide::TopArtists => {
                let rows = w.top_artists.iter().take(5).map(|a| (a.image.clone(), a.name.clone(), format!("{} minutes", thousands(a.minutes)))).collect();
                div().flex().flex_col().items_center().gap(px(6.0)).child(line("Your top artists".into())).child(ranked(rows, true, cx)).into_any_element()
            }
            Slide::TopAlbum => {
                let a = &w.top_albums[0];
                let art = artwork(self, a.image.as_deref(), 240.0, 16.0, false, cx);
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.0))
                    .child(line("Your album of the year".into()))
                    .child(div().shadow_lg().rounded(px(16.0)).child(art))
                    .child(big(a.name.clone()))
                    .child(small(format!("{} · {}", a.artist, plural(a.plays, "play"))))
                    .into_any_element()
            }
            Slide::Months => {
                let top = w.months.iter().enumerate().max_by_key(|(_, m)| **m).map(|(i, _)| i).unwrap_or(0);
                let peak = w.months[top].max(1);
                let bars = w.months.iter().enumerate().map(|(i, m)| {
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_end()
                        .gap(px(6.0))
                        .w(px(34.0))
                        .h(px(170.0))
                        .child(div().w(px(22.0)).h(px(6.0 + 140.0 * (*m as f32 / peak as f32))).rounded(px(5.0)).bg(if i == top { white } else { hsla(0.0, 0.0, 1.0, 0.3) }))
                        .child(div().ty(ty::CALLOUT_EMPHASIZED).text_color(if i == top { white } else { soft }).child(MONTHS[i]))
                });
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.0))
                    .child(line("Your biggest month was".into()))
                    .child(big(MONTH_NAMES[top].into()))
                    .child(small(format!("{} minutes of music", thousands(w.months[top]))))
                    .child(div().flex().items_end().gap(px(4.0)).pt(px(16.0)).children(bars))
                    .into_any_element()
            }
            Slide::Habits => div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.0))
                .child(line("Music found you on".into()))
                .child(huge(thousands(w.days)))
                .child(big(if w.days == 1 { "day".into() } else { "days".into() }))
                .child(small(format!("Your longest streak: {} in a row.", plural(w.streak, "day"))))
                .when_some(w.top_day, |d, (m, day, minutes)| d.child(small(format!("Your biggest day was {} {day}, with {} minutes.", MONTH_NAMES[(m - 1) as usize], thousands(minutes)))))
                .into_any_element(),
            Slide::Outro => div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.0))
                .child(line("That was".into()))
                .child(huge(format!("your {year}")))
                .child(line("Thanks for listening with Anora.".into()))
                .into_any_element(),
        };

        let (light, deep) = backdrop(slide);
        let progress = (0..list.len()).map(|i| div().flex_1().h(px(4.0)).rounded(px(2.0)).bg(if i <= at { white } else { hsla(0.0, 0.0, 1.0, 0.3) }));
        let done_key = key.clone();
        let advance = move |this: &mut Anora, cx: &mut Context<Anora>| {
            if last {
                this.finish_wrapped_story(&done_key, cx);
            } else {
                this.wrapped_story = Some((year, at + 1));
                cx.notify();
            }
        };
        let skip_key = key.clone();
        div()
            .id("wrapped-story")
            .relative()
            .flex()
            .flex_col()
            .mt(px(if super::title_bar::draws_controls() { super::title_bar::CONTROL } else { 20.0 }))
            .mb(px(90.0))
            .min_h(px(620.0))
            .p(px(28.0))
            .rounded(px(28.0))
            .overflow_hidden()
            .cursor_pointer()
            .bg(linear_gradient(150.0, linear_color_stop(rgb(light), 0.0), linear_color_stop(rgb(deep), 1.0)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| advance(this, cx)))
            .child(div().flex().gap(px(6.0)).children(progress))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .py(px(30.0))
                    .child(div().child(content).with_animation(SharedString::from(format!("wrapped-{year}-{at}")), Animation::new(crate::motion::ms(520)), |el, t| {
                        let e = crate::motion::Curve::EaseOut.apply(t);
                        el.opacity(e).mt(px(28.0 * (1.0 - e)))
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div().w(px(160.0)).when(at > 0, |d| {
                            d.child(hero_button("wrapped-back", "chevron-left", "Back", false, move |a, cx| {
                                cx.stop_propagation();
                                a.wrapped_story = Some((year, at - 1));
                                cx.notify();
                            }, cx))
                        }),
                    )
                    .child(div().ty(ty::CALLOUT_EMPHASIZED).text_color(soft).child(if last { "Click to see your full Wrapped" } else { "Click anywhere to continue" }))
                    .child(div().w(px(160.0)).flex().justify_end().child(if last {
                        hero_button("wrapped-full", "sparkles", "See It All", true, move |a, cx| {
                            cx.stop_propagation();
                            a.finish_wrapped_story(&skip_key, cx);
                        }, cx)
                    } else {
                        hero_button("wrapped-skip", "chevron-right", "Skip", false, move |a, cx| {
                            cx.stop_propagation();
                            a.finish_wrapped_story(&skip_key, cx);
                        }, cx)
                    })),
            )
            .into_any_element()
    }

    /// The story's end: the full Wrapped from now on (Watch Again replays it).
    fn finish_wrapped_story(&mut self, key: &str, cx: &mut Context<Self>) {
        self.wrapped_story = None;
        if !self.wrapped_story_done.iter().any(|k| k == key) {
            self.wrapped_story_done.push(key.to_string());
            let _ = self.db.session_put("wrapped_story_done", &self.wrapped_story_done);
        }
        cx.notify();
    }

    pub fn set_wrapped_hidden(&mut self, year: i32, hidden: bool, cx: &mut Context<Self>) {
        self.wrapped_hidden = if hidden { Some(year) } else { None };
        let _ = self.db.session_put("wrapped_hidden", &self.wrapped_hidden);
        if hidden {
            self.toast("Wrapped is hidden from the sidebar. Settings › Wrapped brings it back.");
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{slides, Slide};
    use storage::wrapped::Wrapped;

    #[test]
    fn the_story_skips_what_isnt_there() {
        let empty = Wrapped { plays: 3, ..Default::default() };
        assert_eq!(slides(&empty).len(), 6, "intro, minutes, discovery, months, habits, outro");
        assert!(slides(&empty).first() == Some(&Slide::Intro) && slides(&empty).last() == Some(&Slide::Outro));
    }
}
