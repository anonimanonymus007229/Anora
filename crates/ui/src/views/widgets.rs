//! Pieces every page uses: artwork, icon buttons, track rows, shelves,
//! lockup cards, the track context menu (web: `components/*`).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use model::{ItemKind, MusicItem, Shelf, ShelfLayout, Track, format_duration};
use state::queue::{QueueSource, SourceType};
use state::ui::Route;

use crate::app::{Anora, DownloadState};
use crate::assets::icon;
use crate::theme::{TypeExt as _, size, ty};

pub fn svg_icon(name: &str, px_size: f32, color: Hsla) -> Svg {
    svg().path(icon(name)).size(px(px_size)).flex_none().text_color(color)
}

/// Artwork at `size` px with the token radius; a placeholder until it loads.
pub fn artwork(app: &mut Anora, url: Option<&str>, size_px: f32, radius: f32, round: bool, cx: &mut Context<Anora>) -> AnyElement {
    let p = app.palette;
    let sized = url.map(|u| {
        if u.starts_with("http") { providers::youtube::artwork::at_pixels(u, (size_px * 2.0).max(120.0) as u32) } else { u.to_string() }
    });
    let decoded = sized.as_deref().and_then(|u| app.artwork(u, size_px, cx));
    let r = if round { px(size_px / 2.0) } else { px(radius) };
    let frame = div().size(px(size_px)).flex_none().rounded(r).overflow_hidden().bg(p.joe);
    match decoded {
        Some(d) => frame.child(img(d.image).size_full().rounded(r).object_fit(ObjectFit::Cover)).into_any_element(),
        None => frame
            .flex()
            .items_center()
            .justify_center()
            .child(svg_icon(if round { "user" } else { "music" }, (size_px * 0.36).clamp(12.0, 64.0), p.tertiary))
            .into_any_element(),
    }
}

/// A borderless icon button with the web's hover tint.
pub fn icon_button(
    id: impl Into<ElementId>,
    name: &str,
    icon_px: f32,
    color: Hsla,
    app: &Anora,
    on_click: impl Fn(&mut Anora, &mut Window, &mut Context<Anora>) + 'static,
    cx: &mut Context<Anora>,
) -> Stateful<Div> {
    let hover = app.palette.hover;
    div()
        .id(id.into())
        .flex()
        .items_center()
        .justify_center()
        .size(px(icon_px + 14.0))
        .rounded(px(size::R_NAV))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(svg_icon(name, icon_px, color))
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| on_click(this, window, cx)))
}

pub fn explicit_badge(app: &Anora) -> Div {
    div()
        .flex_none()
        .px(px(3.0))
        .rounded(px(2.0))
        .bg(app.palette.tertiary)
        .text_color(app.palette.page_bg)
        .text_size(px(9.0))
        .line_height(px(12.0))
        .font_weight(FontWeight::BOLD)
        .child("E")
}

pub fn section_title(app: &Anora, text: impl Into<SharedString>) -> Div {
    div().ty(ty::TITLE_2_EMPHASIZED).text_color(app.palette.primary).child(text.into())
}

pub fn page_title(app: &Anora, text: impl Into<SharedString>) -> Div {
    // web PageHeader: pt-8, header-emphasized.
    div().pt(px(32.0)).ty(ty::HEADER_EMPHASIZED).text_color(app.palette.primary).pb(px(14.0)).child(text.into())
}

/// The web's pill button (`--button-pill-*`), filled or tinted.
pub fn pill_button(
    id: impl Into<ElementId>,
    icon_name: Option<&str>,
    label: impl Into<SharedString>,
    filled: bool,
    app: &Anora,
    on_click: impl Fn(&mut Anora, &mut Window, &mut Context<Anora>) + 'static,
    cx: &mut Context<Anora>,
) -> Stateful<Div> {
    let p = app.palette;
    let (bg, fg) = if filled { (p.key_bg, hsla(0.0, 0.0, 1.0, 1.0)) } else { (p.shelf_bg, p.key) };
    div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(6.0))
        .h(px(28.0))
        .px(px(14.0))
        .rounded(px(1000.0))
        .bg(bg)
        .text_color(fg)
        .ty(ty::BODY_EMPHASIZED)
        .cursor_pointer()
        .hover(|s| s.opacity(0.85))
        .when_some(icon_name.map(String::from), move |d, n| d.child(svg_icon(&n, 13.0, fg)))
        .child(label.into())
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| on_click(this, window, cx)))
}

/// A list's search: a round button the pill buttons' height that widens into
/// a field (the search page's pill, smaller) and back.
pub fn list_search(app: &Anora, cx: &mut Context<Anora>) -> AnyElement {
    let p = app.palette;
    let open = app.list_search_for.as_ref() == Some(app.route());
    if !open {
        return div()
            .id("list-search-open")
            .flex()
            .items_center()
            .justify_center()
            .size(px(28.0))
            .rounded(px(1000.0))
            .bg(p.shelf_bg)
            .cursor_pointer()
            .hover(|s| s.opacity(0.85))
            .child(svg_icon("search", 13.0, p.key))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_list_search(window, cx)))
            .into_any_element();
    }
    let Some(field) = app.fields.get("list_search") else { return div().into_any_element() };
    // 2 px of room all round, so the clip that keeps the "×" inside while
    // the field widens doesn't cut its focus ring.
    const ROOM: f32 = 2.0;
    const CLOSED: f32 = 28.0 + 2.0 * ROOM;
    const OPEN: f32 = 240.0 + 2.0 * ROOM;
    div()
        .flex()
        .items_center()
        .m(px(-ROOM))
        .p(px(ROOM))
        .h(px(28.0 + 2.0 * ROOM))
        .w(px(OPEN))
        .overflow_hidden()
        .child(
            div().flex_1().min_w_0().child(
                gpui_kit::component::input::Input::new(field)
                    .prefix(svg_icon("search", 13.0, p.secondary))
                    .suffix(
                        div()
                            .id("list-search-close")
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.7))
                            .child(svg_icon("x", 12.0, p.secondary))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.close_list_search(window, cx))),
                    )
                    .h(px(28.0))
                    .rounded(px(1000.0))
                    .ty(ty::BODY)
                    .border_color(p.search_border)
                    .bg(p.page_bg),
            ),
        )
        .with_animation(
            SharedString::from(format!("list-search-{}", app.list_search_opened)),
            Animation::new(crate::motion::ms(260)).with_easing(crate::motion::ease_out_panel()),
            move |el, t| el.w(px(CLOSED + (OPEN - CLOSED) * t)).opacity(0.4 + 0.6 * t),
        )
        .into_any_element()
}

/// A switch styled like the web's toggles, using gpui-component's Switch.
pub fn switch(id: impl Into<ElementId>, on: bool, app: &Anora, set: impl Fn(&mut Anora, bool, &mut Context<Anora>) + 'static, cx: &mut Context<Anora>) -> AnyElement {
    gpui_kit::component::switch::Switch::new(id)
        .checked(on)
        .color(app.palette.green)
        .on_click(cx.listener(move |this, checked: &bool, _, cx| set(this, *checked, cx)))
        .into_any_element()
}

/// A segmented control (`--segmentedControl*`).
pub fn segmented<T: Clone + PartialEq + 'static>(
    id: &'static str,
    options: Vec<(T, SharedString)>,
    selected: &T,
    app: &Anora,
    on_pick: impl Fn(&mut Anora, T, &mut Context<Anora>) + 'static,
    cx: &mut Context<Anora>,
) -> Div {
    let p = app.palette;
    let on_pick = std::rc::Rc::new(on_pick);
    div().flex().flex_wrap().gap(px(2.0)).p(px(2.0)).rounded(px(8.0)).bg(p.segmented_bg).children(options.into_iter().enumerate().map(|(i, (value, label))| {
        let active = &value == selected;
        let on_pick = on_pick.clone();
        div()
            .id((id, i))
            .px(px(12.0))
            .h(px(24.0))
            .flex()
            .items_center()
            .rounded(px(6.0))
            .ty(if active { ty::BODY_EMPHASIZED } else { ty::BODY })
            .text_color(p.primary)
            .when(active, |d| d.bg(p.segmented_selected).shadow_sm())
            .cursor_pointer()
            .child(label)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| on_pick(this, value.clone(), cx)))
    }))
}

// ---- track menu ----------------------------------------------------------------------

/// The track context menu (web `TrackMenu.tsx`): Play Next, Add to Queue,
/// Start Station, Favourite, Add to Playlist, Download, Go to Album/Artist,
/// Song Info, Copy Link.
pub fn track_menu(menu: PopupMenu, track: &Track, app: WeakEntity<Anora>, cx: &App) -> PopupMenu {
    let Some(entity) = app.upgrade() else { return menu };
    let a = entity.read(cx);
    let liked = a.liked.contains(&track.video_id);
    let downloaded = track.local_path.is_some() || a.db.downloaded_path(&track.video_id).is_some();
    let is_yt = !track.video_id.contains(':');
    let playlists: Vec<(String, String)> = Vec::new();
    let _ = playlists;
    let item = |label: &str, icon_name: &str, t: &Track, f: fn(&mut Anora, Track, &mut Context<Anora>)| {
        let t = t.clone();
        let e = app.clone();
        PopupMenuItem::new(label.to_string()).icon(Icon::empty().path(icon(icon_name))).on_click(move |_, _, cx| {
            let t = t.clone();
            let _ = e.update(cx, |this, cx| f(this, t, cx));
        })
    };
    let is_plugin_unplayed = track.video_id.starts_with("plugin:") && track.local_path.is_none() && !downloaded && a.plugin_stream_for(track).is_none();
    let mut m = menu;
    if !is_plugin_unplayed {
        m = m
            .item(item("Play Next", "list-start", track, |a, t, cx| a.play_next(t, cx)))
            .item(item("Add to Queue", "list-end", track, |a, t, cx| a.add_to_queue(t, cx)));
    }
    if is_yt {
        m = m.item(item("Start Station", "radio", track, |a, t, cx| a.start_radio(t, cx)));
    }
    // Unmatched Spotify rows aren't a song Anora can keep yet.
    if !is_plugin_unplayed && !track.video_id.starts_with("spotify:") {
        m = m.separator().item(item(
            if liked { "Undo Favourite" } else { "Favourite" },
            if liked { "heart-off" } else { "heart" },
            track,
            |a, t, cx| a.toggle_favourite(t, cx),
        ));
    }
    if is_yt {
        m = m.item(if downloaded {
            item("Remove Download", "trash", track, |a, t, cx| a.remove_download(&t, cx))
        } else {
            item("Download (YouTube)", "download", track, |a, t, cx| a.download(t, cx))
        });
    } else if track.local_path.is_some() && downloaded {
        m = m.separator().item(item("Remove Download", "trash", track, |a, t, cx| a.remove_download(&t, cx)));
    }
    if track.local_path.is_none() && !downloaded && !a.plugins.is_empty() {
        m = m.item(item("Download with Plugin…", "download", track, |a, t, cx| {
            a.open_plugin_download(vec![t], cx)
        }));
    }
    // Anora playlists take any song: YouTube Music, Spotify matches, downloads, files.
    if !track.video_id.starts_with("spotify:") {
        m = m.separator().item(item("Add to Anora Playlist…", "list-plus", track, |a, t, cx| a.open_add_to_anora_playlist(t, cx)));
    }
    // Any song can go in a YouTube Music playlist: non-YouTube ones as their match there.
    if a.yt.signed_in() {
        m = m.item(item("Add to YouTube Music Playlist…", "list-plus", track, |a, t, cx| a.open_add_to_playlist(t, cx)));
    }
    if !track.video_id.starts_with("spotify:") {
        if let state::ui::Route::AnoraPlaylist { id } = a.route().clone() {
            let (t, e) = (track.video_id.clone(), app.clone());
            m = m.item(PopupMenuItem::new("Remove from This Playlist").icon(Icon::empty().path(icon("trash"))).on_click(move |_, _, cx| {
                let t = t.clone();
                let _ = e.update(cx, |this, cx| this.remove_from_anora_playlist(id, &t, cx));
            }));
        }
    }
    // Extensions' own commands for this song (a provider's `actions`).
    let actions: Vec<(String, String, String, String)> = a
        .plugins
        .iter()
        .flat_map(|pl| {
            pl.providers.iter().filter(|pr| pr.enabled).flat_map(move |pr| {
                pr.actions.iter().map(move |ac| (pl.manifest.id.clone(), pr.id.clone(), ac.id.clone(), format!("{}: {}", pr.label(), ac.label)))
            })
        })
        .collect();
    if !actions.is_empty() {
        m = m.separator();
    }
    for (plugin_id, provider_id, action_id, label) in actions {
        let (t, e) = (track.clone(), app.clone());
        m = m.item(PopupMenuItem::new(label).icon(Icon::empty().path(icon("sparkles"))).on_click(move |_, _, cx| {
            let (pl, pr, ac, t) = (plugin_id.clone(), provider_id.clone(), action_id.clone(), t.clone());
            let _ = e.update(cx, |this, cx| this.run_plugin_action(pl, pr, ac, t, cx));
        }));
    }
    m = m.separator();
    if let Some(album) = track.album.as_ref().and_then(|al| al.id.clone()) {
        let e = app.clone();
        m = m.item(PopupMenuItem::new("Go to Album").icon(Icon::empty().path(icon("disc-3"))).on_click(move |_, _, cx| {
            let id = album.clone();
            let _ = e.update(cx, |this, cx| this.navigate(Route::Album { id }, cx));
        }));
    }
    if let Some(artist) = track.artists.iter().find_map(|ar| ar.id.clone()) {
        let e = app.clone();
        m = m.item(PopupMenuItem::new("Go to Artist").icon(Icon::empty().path(icon("user"))).on_click(move |_, _, cx| {
            let id = artist.clone();
            let _ = e.update(cx, |this, cx| this.navigate(Route::Artist { id }, cx));
        }));
    }
    m = m.item(item("Song Info", "info", track, |a, t, cx| a.open_song_info(t, cx)));
    if is_yt {
        let url = format!("https://music.youtube.com/watch?v={}", track.video_id);
        m = m.item(PopupMenuItem::new("Copy Link").icon(Icon::empty().path(icon("link"))).on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
        }));
    }
    m
}

// ---- track rows ----------------------------------------------------------------------

#[derive(Clone)]
pub struct RowContext {
    pub id: &'static str,
    pub tracks: std::rc::Rc<Vec<Track>>,
    pub source: QueueSource,
    pub show_art: bool,
    pub show_album: bool,
    pub numbered: bool,
}

/// A clickable link inside a row or card that navigates without triggering the
/// parent's mouse-down drag or click handler.
fn inline_nav_link(
    id: SharedString,
    text: String,
    route: Option<Route>,
    truncate: bool,
    cx: &mut Context<Anora>,
) -> Stateful<Div> {
    div()
        .id(id)
        .when(truncate, |d| d.min_w_0().truncate())
        .when(!truncate, |d| d.flex_none())
        .when(route.is_some(), |d| d.cursor_pointer().hover(|s| s.underline()))
        .child(text)
        .when_some(route, |d, r| {
            d.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.navigate(r.clone(), cx);
                }))
        })
}

/// Renders a list of artists with clickable links for every artist that has an
/// id. When `conjunction` is true, joins like `model::join_artists` (`", "` and
/// `" & "`); otherwise joins with `", "`.
pub fn artist_links(
    id_prefix: impl AsRef<str>,
    artists: &[model::ArtistRef],
    conjunction: bool,
    color: Hsla,
    cx: &mut Context<Anora>,
) -> AnyElement {
    artist_links_styled(id_prefix, artists, conjunction, ty::BODY, color, cx)
}

/// Like [`artist_links`], using the given type style (e.g. `ty::TITLE_2` in
/// album/single/playlist headers).
pub fn artist_links_styled(
    id_prefix: impl AsRef<str>,
    artists: &[model::ArtistRef],
    conjunction: bool,
    style: crate::theme::Type,
    color: Hsla,
    cx: &mut Context<Anora>,
) -> AnyElement {
    let prefix = id_prefix.as_ref();
    if artists.is_empty() {
        return div().truncate().ty(style).text_color(color).into_any_element();
    }
    if artists.len() == 1 {
        let a = &artists[0];
        let route = a.id.clone().map(|id| Route::Artist { id });
        return div()
            .flex()
            .min_w_0()
            .ty(style)
            .text_color(color)
            .child(inline_nav_link(SharedString::from(format!("{prefix}-artist-0")), a.name.clone(), route, true, cx))
            .into_any_element();
    }
    let mut line = div().flex().min_w_0().overflow_hidden().whitespace_nowrap().ty(style).text_color(color);
    for (i, a) in artists.iter().enumerate() {
        if i > 0 {
            let sep = if conjunction && i + 1 == artists.len() { " & " } else { ", " };
            line = line.child(div().flex_none().child(sep));
        }
        let route = a.id.clone().map(|id| Route::Artist { id });
        // The last name gives way with an ellipsis when the line is too long.
        let last = i + 1 == artists.len();
        line = line.child(inline_nav_link(SharedString::from(format!("{prefix}-artist-{i}")), a.name.clone(), route, last, cx));
    }
    line.into_any_element()
}

/// Splits a card subtitle into plain text and clickable artist/album segments.
/// Preserves separators (`" • "`, `" · "`, `", "`, `" & "`) and only matches
/// exact names on delimiter boundaries.
fn subtitle_segments(
    subtitle: &str,
    artists: &[model::ArtistRef],
    album: Option<&model::AlbumRef>,
) -> Vec<(String, Option<Route>)> {
    let mut targets: Vec<(&str, Route)> = artists
        .iter()
        .filter_map(|a| (!a.name.is_empty()).then_some((a.name.as_str(), Route::Artist { id: a.id.clone()? })))
        .collect();
    if let Some(al) = album {
        if let Some(id) = al.id.clone() {
            if !al.name.is_empty() {
                targets.push((al.name.as_str(), Route::Album { id }));
            }
        }
    }
    if targets.is_empty() {
        return vec![(subtitle.to_string(), None)];
    }
    // Prefer longer names first so overlapping names match completely.
    targets.sort_by(|a, b| b.0.len().cmp(&a.0.len()));

    let is_boundary = |c: char| c.is_whitespace() || matches!(c, ',' | '&');
    let mut out: Vec<(String, Option<Route>)> = Vec::new();
    fn push_plain(out: &mut Vec<(String, Option<Route>)>, s: &str) {
        if s.is_empty() {
            return;
        }
        if let Some((last, None)) = out.last_mut() {
            last.push_str(s);
        } else {
            out.push((s.to_string(), None));
        }
    }

    let mut rest = subtitle;
    loop {
        let next_sep = [" • ", " · "]
            .iter()
            .filter_map(|sep| rest.find(sep).map(|idx| (idx, *sep)))
            .min_by_key(|(idx, _)| *idx);
        let (field, sep) = match next_sep {
            Some((idx, sep)) => (&rest[..idx], Some(sep)),
            None => (rest, None),
        };
        let mut cursor = 0usize;
        let mut plain_start = 0usize;
        while cursor < field.len() {
            let tail = &field[cursor..];
            let before_ok = field[..cursor].chars().next_back().is_none_or(is_boundary);
            let matched = if before_ok {
                targets.iter().find(|(name, _)| {
                    tail.starts_with(name)
                        && tail[name.len()..].chars().next().is_none_or(is_boundary)
                })
            } else {
                None
            };
            if let Some((name, route)) = matched {
                push_plain(&mut out, &field[plain_start..cursor]);
                out.push(((*name).to_string(), Some(route.clone())));
                cursor += name.len();
                plain_start = cursor;
            } else {
                cursor += tail.chars().next().map(char::len_utf8).unwrap_or(1);
            }
        }
        push_plain(&mut out, &field[plain_start..]);
        if let Some(s) = sep {
            push_plain(&mut out, s);
            rest = &rest[field.len() + s.len()..];
        } else {
            break;
        }
    }
    out
}

/// One row of a track list (web `TrackRow`): number or artwork, title and
/// artist, album, duration, a "…" menu, the playing indicator.
pub fn track_row(app: &mut Anora, ctx: &RowContext, i: usize, cx: &mut Context<Anora>) -> AnyElement {
    let p = app.palette;
    let t = ctx.tracks[i].clone();
    let playing_id = app.player.current().map(|e| e.track.video_id.clone());
    let is_current = playing_id.as_deref() == Some(t.video_id.as_str());
    let unavailable = !t.playable() && t.local_path.is_none();
    let weak = cx.weak_entity();
    let menu_track = t.clone();
    let art = if ctx.show_art { Some(artwork(app, t.thumbnail.as_deref(), 40.0, size::R_ART_SMALL, false, cx)) } else { None };
    let download = app.downloads.get(&t.video_id).cloned();
    let tracks = ctx.tracks.clone();
    let source = ctx.source.clone();
    let title_color = if is_current { p.key } else if unavailable { p.tertiary } else { p.primary };
    let lead = if ctx.numbered {
        div()
            .w(px(28.0))
            .flex_none()
            .flex()
            .justify_center()
            .text_color(if is_current { p.key } else { p.secondary })
            .ty(ty::BODY)
            .child(if is_current {
                svg_icon("audio-lines", 14.0, p.key).into_any_element()
            } else {
                t.index.map(|n| n.to_string()).unwrap_or_else(|| (i + 1).to_string()).into_any_element()
            })
            .into_any_element()
    } else {
        div().into_any_element()
    };
    let album_line = t.album.as_ref().map(|a| a.name.clone()).unwrap_or_default();
    let album_route = t.album.as_ref().and_then(|a| a.id.clone()).map(|id| Route::Album { id });
    let row_prefix = format!("{}-{i}", ctx.id);
    let artist_line = match &t.unavailable {
        Some(model::Unavailable::Matching) if t.local_path.is_none() => {
            div().truncate().ty(ty::BODY).text_color(p.secondary).child("Finding on YouTube Music…").into_any_element()
        }
        // Spotify rows look in the user's files first (when they have any).
        Some(model::Unavailable::Missing) if t.local_path.is_none() => {
            let lib = &app.settings.library;
            let text = if lib.spotify_local_first && !lib.folders.is_empty() { "Not on YouTube Music or in your files" } else { "Not on YouTube Music" };
            div().truncate().ty(ty::BODY).text_color(p.secondary).child(text).into_any_element()
        }
        _ => artist_links(&row_prefix, &t.artists, true, p.secondary, cx),
    };
    let w2 = weak.clone();
    div()
        .id((ctx.id, i))
        .group("row")
        .flex()
        .items_center()
        .gap(px(12.0))
        .h(px(if ctx.show_art { 56.0 } else { 44.0 }))
        .px(px(8.0))
        .rounded(px(size::R_ROW))
        .when(!unavailable, |d| d.hover(move |s| s.bg(p.hover)).cursor_pointer())
        .when(unavailable, |d| d.opacity(0.6))
        .child(lead)
        .when_some(art, |d, a| d.child(a))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .child(div().truncate().ty(ty::BODY).text_color(title_color).child(t.title.clone()))
                        .when(t.explicit, |d| d.child(explicit_badge(app))),
                )
                .child(artist_line),
        )
        .when(ctx.show_album, |d| {
            d.child(
                div()
                    .w(relative(0.28))
                    .flex_none()
                    .flex()
                    .min_w_0()
                    .ty(ty::BODY)
                    .text_color(p.secondary)
                    .child(inline_nav_link(SharedString::from(format!("{row_prefix}-album")), album_line, album_route, true, cx)),
            )
        })
        .when_some(download, |d, s| {
            d.child(match s {
                DownloadState::Running(f) => div().ty(ty::CALLOUT).text_color(p.secondary).child(format!("{:.0}%", f * 100.0)).into_any_element(),
                DownloadState::Done => svg_icon("check", 12.0, p.secondary).into_any_element(),
                DownloadState::Failed => svg_icon("circle-alert", 12.0, p.red).into_any_element(),
            })
        })
        .child(
            div()
                .w(px(48.0))
                .flex_none()
                .flex()
                .justify_end()
                .ty(ty::BODY)
                .text_color(p.secondary)
                .child(t.duration_sec.map(format_duration).unwrap_or_default()),
        )
        .child(
            Button::new((ctx.id, i + 100_000))
                .ghost()
                .xsmall()
                .icon(Icon::empty().path(icon("ellipsis")))
                .dropdown_menu(move |menu, _, cx| track_menu(menu, &menu_track, w2.clone(), cx)),
        )
        // With Up Next open, a song can be dragged into it (see `song_drag`).
        .on_mouse_down(MouseButton::Left, {
            let t = t.clone();
            cx.listener(move |this, ev: &MouseDownEvent, _, _| this.press_song(t.clone(), ev.position))
        })
        .on_click(cx.listener({
            let t_click = t.clone();
            move |this, ev: &ClickEvent, _, cx| {
                if unavailable || this.take_drag_click() {
                    return;
                }
                // Single-click already starts playback; ignore the second click of a
                // double-click on the same song so it doesn't cancel and restart the load.
                if ev.click_count() >= 2
                    && this.player.current().is_some_and(|e| e.track.video_id == t_click.video_id)
                    && this.is_playing()
                {
                    return;
                }
                // An extension song that can't stream is offered for download instead.
                if t_click.video_id.starts_with("plugin:") && t_click.local_path.is_none() && this.db.downloaded_path(&t_click.video_id).is_none() && this.plugin_stream_for(&t_click).is_none() {
                    this.open_plugin_download(vec![t_click.clone()], cx);
                } else {
                    this.play_list(&tracks, i, source.clone(), cx);
                }
            }
        }))
        .context_menu({
            let t = t.clone();
            move |menu, _, cx| track_menu(menu, &t, weak.clone(), cx)
        })
        .into_any_element()
}

/// Lists longer than this build only the rows near the screen.
const WINDOWED_FROM: usize = 60;
/// Rows built above and below the visible ones, so a fast scroll never shows a gap.
const OVERSCAN: f32 = 12.0;

pub fn track_list(app: &mut Anora, ctx: &RowContext, cx: &mut Context<Anora>) -> Div {
    let n = ctx.tracks.len();
    if n <= WINDOWED_FROM {
        let rows: Vec<AnyElement> = (0..n).map(|i| track_row(app, ctx, i, cx)).collect();
        return div().flex().flex_col().children(rows);
    }
    // Every row has the same height, so the visible ones follow from the
    // page's scroll position; the rest are empty space of the same size. Rows
    // off screen are neither laid out nor asked for their artwork.
    let row_h = if ctx.show_art { 56.0 } else { 44.0 };
    let top_cell = app.list_tops.entry(ctx.id).or_insert_with(|| std::rc::Rc::new(std::cell::Cell::new(f32::NAN))).clone();
    let viewport = app.page_scroll.bounds();
    let view_h = f32::from(viewport.size.height).max(1200.0);
    let scrolled = -f32::from(app.page_scroll.offset().y);
    let top = top_cell.get();
    let (first, last) = if top.is_nan() {
        (0, ((view_h / row_h) + OVERSCAN) as usize)
    } else {
        let from = ((scrolled - top) / row_h - OVERSCAN).floor().max(0.0) as usize;
        let to = ((scrolled + view_h - top) / row_h + OVERSCAN).ceil().max(0.0) as usize;
        (from, to)
    };
    let last = last.min(n);
    let first = first.min(last);
    let rows: Vec<AnyElement> = (first..last).map(|i| track_row(app, ctx, i, cx)).collect();
    let scroll = app.page_scroll.clone();
    // Measures where the list sits in the page; when that moved, draws again
    // with the right rows.
    let measure = canvas(
        move |bounds, window, _| {
            let viewport = scroll.bounds();
            let at = f32::from(bounds.origin.y - viewport.origin.y - scroll.offset().y);
            let before = top_cell.get();
            top_cell.set(at);
            if before.is_nan() || (before - at).abs() > 1.0 {
                window.refresh();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_0();
    div()
        .relative()
        .flex()
        .flex_col()
        .child(measure)
        .child(div().flex_none().h(px(first as f32 * row_h)))
        .children(rows)
        .child(div().flex_none().h(px((n - last) as f32 * row_h)))
}

// ---- lockups & shelves ---------------------------------------------------------------

/// A square (or round, for artists) lockup: artwork, title, subtitle.
pub fn card(app: &mut Anora, item: &MusicItem, id: (&'static str, usize), width: f32, cx: &mut Context<Anora>) -> AnyElement {
    let p = app.palette;
    let round = item.kind == ItemKind::Artist;
    let wide = item.wide;
    let art_w = width;
    let art_h = if wide { width * 9.0 / 16.0 } else { width };
    let sized = item.thumbnail.as_deref().map(|u| providers::youtube::artwork::at_pixels(u, (width * 2.0) as u32));
    let decoded = sized.as_deref().and_then(|u| app.artwork(u, art_w.max(art_h), cx));
    let r = if round { px(art_w / 2.0) } else { px(size::R_ART_MEDIUM) };
    let art = div()
        .w(px(art_w))
        .h(px(art_h))
        .rounded(r)
        .overflow_hidden()
        .bg(p.joe)
        // gpui doesn't clip images to a parent's rounded corners: round the image itself.
        .when_some(decoded, |d, dec| d.child(img(dec.image).size_full().rounded(r).object_fit(ObjectFit::Cover)));
    let it = item.clone();
    let menu_track = item.as_track();
    let weak = cx.weak_entity();
    let subtitle_el = if item.subtitle.is_empty() {
        None
    } else if round || (!item.artists.iter().any(|a| a.id.is_some()) && !item.album.as_ref().is_some_and(|a| a.id.is_some())) {
        Some(div().truncate().ty(ty::BODY).text_color(p.secondary).child(item.subtitle.clone()).into_any_element())
    } else {
        let segs = subtitle_segments(&item.subtitle, &item.artists, item.album.as_ref());
        let count = segs.len();
        let mut line = div().flex().min_w_0().overflow_hidden().whitespace_nowrap().ty(ty::BODY).text_color(p.secondary);
        for (si, (text, route)) in segs.into_iter().enumerate() {
            // The last piece gives way with an ellipsis when the line is too long.
            let last = si + 1 == count;
            line = line.child(if let Some(r) = route {
                inline_nav_link(SharedString::from(format!("{}-{}-sub-{si}", id.0, id.1)), text, Some(r), last, cx).into_any_element()
            } else if last {
                div().min_w_0().truncate().child(text).into_any_element()
            } else {
                div().flex_none().child(text).into_any_element()
            });
        }
        Some(line.into_any_element())
    };
    div()
        .id(id)
        .w(px(width))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .cursor_pointer()
        .child(div().relative().child(art).child(div().absolute().inset_0().rounded(r).hover(|s| s.bg(hsla(0.0, 0.0, 0.2, 0.3)))))
        .child(
            div()
                .flex()
                .flex_col()
                .when(round, |d| d.items_center())
                .child(div().line_clamp(2).ty(ty::BODY).text_color(p.primary).child(item.title.clone()))
                .when_some(subtitle_el, |d, s| d.child(s)),
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.play_item(&it, Anora::source(&it.title, SourceType::Home, Some(&it.id)), cx);
        }))
        .context_menu(move |menu, _, cx| match &menu_track {
            Some(t) => track_menu(menu, t, weak.clone(), cx),
            None => menu,
        })
        .into_any_element()
}

pub fn shelf_view(app: &mut Anora, shelf: &Shelf, n: usize, cx: &mut Context<Anora>) -> AnyElement {
    use super::shelf::{ShelfKind, shelf_scroller, shelf_title};
    let p = app.palette;
    let open = shelf.see_all.clone().map(|link| -> Box<dyn Fn(&mut Anora, &mut Window, &mut Context<Anora>)> {
        Box::new(move |this, _, cx| this.navigate(Route::Browse { id: link.browse_id.clone(), params: link.params.clone() }, cx))
    });
    let header = div()
        .flex()
        .flex_col()
        .when_some(shelf.strapline.clone(), |d, s| d.child(div().ty(ty::CALLOUT).text_color(p.secondary).child(s)))
        .child(shelf_title(app, ("shelf-title", n), shelf.title.clone().into(), open, cx));
    let key = format!("shelf-{n}-{}", shelf.title);
    let body = match shelf.layout {
        ShelfLayout::Tracks => {
            // Song shelves: four rows, any one plays the whole shelf from there.
            let tracks: Vec<Track> = shelf.items.iter().filter_map(|i| i.as_track()).collect();
            let ctx = RowContext {
                id: leak_id(n),
                tracks: std::rc::Rc::new(tracks),
                source: Anora::source(&shelf.title, SourceType::Home, None),
                show_art: true,
                show_album: false,
                numbered: false,
            };
            let (col, gap) = app.shelf_columns(ShelfKind::Tracks);
            let columns = track_columns(app, &ctx, col, cx);
            shelf_scroller(app, key, columns, col, gap, cx)
        }
        _ => {
            let kind = match shelf.layout {
                ShelfLayout::Video => ShelfKind::Video,
                ShelfLayout::Circle => ShelfKind::Circle,
                _ => ShelfKind::Square,
            };
            let (col, gap) = app.shelf_columns(kind);
            let items = shelf.items.clone();
            let cards: Vec<AnyElement> = items.iter().enumerate().map(|(i, it)| div().w(px(col)).flex_none().child(card(app, it, (leak_id(n), i), col, cx)).into_any_element()).collect();
            shelf_scroller(app, key, cards, col, gap, cx)
        }
    };
    // `shelfSection`: 36px above each shelf.
    div().flex().flex_col().pt(px(36.0)).child(header).child(body).into_any_element()
}

/// Track rows stacked four to a column, `width` wide.
pub fn track_columns(app: &mut Anora, ctx: &RowContext, width: f32, cx: &mut Context<Anora>) -> Vec<AnyElement> {
    let rows: Vec<AnyElement> = (0..ctx.tracks.len()).map(|i| track_row(app, ctx, i, cx)).collect();
    let cols = ctx.tracks.len().div_ceil(4).max(1);
    let mut columns: Vec<Vec<AnyElement>> = (0..cols).map(|_| Vec::new()).collect();
    for (i, r) in rows.into_iter().enumerate() {
        columns[i / 4].push(r);
    }
    columns.into_iter().map(|c| div().w(px(width)).flex_none().flex().flex_col().children(c).into_any_element()).collect()
}

pub fn grid(app: &mut Anora, items: &[MusicItem], id: &'static str, cx: &mut Context<Anora>) -> Div {
    let cards: Vec<AnyElement> = items.iter().enumerate().map(|(i, it)| card(app, it, (id, i), 170.0, cx)).collect();
    div().flex().flex_wrap().gap(px(20.0)).children(cards)
}

/// Element ids must be `'static`; shelves are few, so their names are interned once.
pub fn leak_id(n: usize) -> &'static str {
    use std::sync::Mutex;
    static IDS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut ids = IDS.lock().unwrap();
    while ids.len() <= n {
        let s: &'static str = Box::leak(format!("shelf-{}", ids.len()).into_boxed_str());
        ids.push(s);
    }
    ids[n]
}

/// A placeholder box with a shimmer (web `Skeleton`): a band of
/// `--skeleton-shimmer` sweeping left to right every 1.6 s, ease-in-out.
pub fn skeleton(id: impl Into<ElementId>, w: f32, h: f32, radius: f32, p: &crate::theme::Palette) -> AnyElement {
    let shimmer = p.skeleton_shimmer;
    // The band: transparent → shimmer → transparent, drawn as thin slices so
    // the fade is exact (CSS `linear-gradient(90deg, transparent, shimmer 50%, transparent)`).
    const SLICES: usize = 24;
    let band = move |t: f32| {
        let x = (t * 2.0 - 1.0) * w;
        let slice = w / SLICES as f32;
        div().absolute().top_0().bottom_0().left(px(x)).w(px(w)).flex().children((0..SLICES).map(move |i| {
            let centre = (i as f32 + 0.5) / SLICES as f32;
            let strength = 1.0 - (centre - 0.5).abs() * 2.0;
            div().h_full().w(px(slice + 0.5)).flex_none().bg(Hsla { a: shimmer.a * strength, ..shimmer })
        }))
    };
    div()
        .relative()
        .flex_none()
        .w(px(w))
        .h(px(h))
        .rounded(px(radius))
        .overflow_hidden()
        .bg(p.skeleton)
        .child(
            div()
                .absolute()
                .inset_0()
                .with_animation(id, Animation::new(std::time::Duration::from_millis(1600)).repeat().with_easing(ease_in_out), move |el, t| el.child(band(t))),
        )
        .into_any_element()
}

pub fn loading(app: &Anora) -> AnyElement {
    let p = app.palette;
    div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .pt(px(44.0))
        .child(skeleton("sk-title", 220.0, 28.0, 6.0, &p))
        .children((0..3).map(|r| div().flex().gap(px(20.0)).children((0..5).map(move |c| skeleton(SharedString::from(format!("sk-{r}-{c}")), 170.0, 170.0, size::R_ART_MEDIUM, &p)))))
        .into_any_element()
}

pub fn failure(app: &Anora, message: &str, cx: &mut Context<Anora>) -> AnyElement {
    let p = app.palette;
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(12.0))
        .pt(px(80.0))
        .child(svg_icon("circle-alert", 28.0, p.secondary))
        .child(div().max_w(px(520.0)).text_center().ty(ty::TITLE_3).text_color(p.secondary).child(message.to_string()))
        .child(pill_button("retry", Some("refresh-cw"), "Try Again", false, app, |a, _, cx| a.reload(cx), cx))
        .into_any_element()
}

pub fn empty_state(app: &Anora, icon_name: &str, title: &str, body: &str) -> AnyElement {
    let p = app.palette;
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.0))
        .pt(px(80.0))
        .child(svg_icon(icon_name, 36.0, p.tertiary))
        .child(div().ty(ty::TITLE_2_EMPHASIZED).text_color(p.primary).child(title.to_string()))
        .child(div().max_w(px(420.0)).text_center().ty(ty::BODY).text_color(p.secondary).child(body.to_string()))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::subtitle_segments;
    use model::{AlbumRef, ArtistRef};
    use state::ui::Route;

    #[test]
    fn links_artists_and_album_on_boundaries_only() {
        let artists = vec![
            ArtistRef { name: "Travis Scott".into(), id: Some("UC1".into()) },
            ArtistRef { name: "Drake".into(), id: Some("UC2".into()) },
            ArtistRef { name: "A".into(), id: Some("UC3".into()) },
        ];
        let album = AlbumRef { name: "ASTROWORLD".into(), id: Some("MPRE1".into()) };
        let segs = subtitle_segments("Album • Travis Scott & Drake • ASTROWORLD", &artists, Some(&album));
        assert_eq!(
            segs,
            vec![
                ("Album • ".into(), None),
                ("Travis Scott".into(), Some(Route::Artist { id: "UC1".into() })),
                (" & ".into(), None),
                ("Drake".into(), Some(Route::Artist { id: "UC2".into() })),
                (" • ".into(), None),
                ("ASTROWORLD".into(), Some(Route::Album { id: "MPRE1".into() })),
            ]
        );
    }

    #[test]
    fn leaves_unlinked_subtitles_plain() {
        let artists = vec![ArtistRef { name: "Ed Sheeran".into(), id: None }];
        let segs = subtitle_segments("Ed Sheeran, Imagine Dragons", &artists, None);
        assert_eq!(segs, vec![("Ed Sheeran, Imagine Dragons".into(), None)]);
    }
}
