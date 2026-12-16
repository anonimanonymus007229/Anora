//! Routed pages (web `routes/*`): Home, New, Search, Album, Artist,
//! Playlist, Browse, Library sections, Spotify import.

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use model::{HeaderInfo, Track, format_duration};
use state::queue::SourceType;
use state::ui::{LibrarySection, Route};

use super::widgets::*;
use crate::app::{Anora, Page, Scope};
use crate::art;
use crate::theme::{TypeExt as _, size, ty};

impl Anora {
    pub fn render_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let route = self.route().clone();
        match &route {
            Route::Settings | Route::SettingsPage { .. } => return self.render_settings(cx),
            Route::Debug => return self.render_debug(cx),
            Route::Extension { id } => return self.render_extension(&id.clone(), cx),
            _ => {}
        }
        let key = crate::app::page_key(&route, &self.scope);
        // Take the page out while rendering so views can borrow `self` mutably.
        let Some(page) = self.pages.remove(&key) else { return loading(self) };
        let body = match &page {
            Page::Loading => {
                if let Route::Search { query } = &route {
                    self.search_frame(query, loading(self), cx)
                } else {
                    loading(self)
                }
            }
            Page::Failed(e) => failure(self, e, cx),
            Page::Home(home) => {
                let shelves: Vec<AnyElement> = home.shelves.iter().enumerate().map(|(i, s)| shelf_view(self, s, i, cx)).collect();
                div().flex().flex_col().child(page_title(self, "Home")).children(shelves).into_any_element()
            }
            Page::Browse(b) => self.browse_view(&route, b, cx),
            Page::Categories(groups) => {
                let content = self.categories_view(groups, cx);
                self.search_frame("", content, cx)
            }
            Page::Album(a) => self.album_view(a, cx),
            Page::Artist(a) => self.artist_view(a, cx),
            Page::Playlist(pl) => {
                let tracks = Rc::new(self.filter_explicit(&pl.tracks));
                self.collection_view(&pl.header, tracks, SourceType::Playlist, &pl.id, false, Vec::new(), cx)
            }
            Page::Search(results) => {
                let query = if let Route::Search { query } = &route { query.clone() } else { String::new() };
                let content = self.search_results(results, cx);
                self.search_frame(&query, content, cx)
            }
            Page::ModuleSearch(tracks) => {
                let query = if let Route::Search { query } = &route { query.clone() } else { String::new() };
                let content = self.module_results(tracks, cx);
                self.search_frame(&query, content, cx)
            }
            Page::PluginSearch { plugin_id, tracks } => {
                let query = if let Route::Search { query } = &route { query.clone() } else { String::new() };
                let content = self.plugin_results(plugin_id, tracks, cx);
                self.search_frame(&query, content, cx)
            }
            Page::Tracks { title, tracks } => self.tracks_page(&route, title, tracks, cx),
            Page::SpotifyHome(lists) => self.spotify_home(lists, cx),
            Page::SpotifyPlaylist { playlist, tracks, matching } => self.spotify_playlist(playlist, tracks, *matching, cx),
            Page::AnoraPlaylist { id, name, tracks } => self.anora_playlist_view(*id, name, tracks, cx),
            Page::Wrapped(w) => self.wrapped_view(w, cx),
        };
        self.pages.entry(key).or_insert(page);
        body
    }

    // ---- headers -----------------------------------------------------------------

    /// Album/playlist header (web `CollectionHeader`): art, title, artist,
    /// meta, description, Play/Shuffle.
    fn collection_view(&mut self, header: &HeaderInfo, tracks: Rc<Vec<Track>>, kind: SourceType, id: &str, album: bool, extra: Vec<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let art_url = header.thumbnail.as_deref().map(|u| providers::youtube::artwork::at_pixels(u, 544));
        let decoded = art_url.as_deref().and_then(|u| self.artwork(u, 270.0, cx));
        let tint = decoded.as_ref().filter(|_| self.settings.appearance.page_tint).map(|d| art::color(d.tint));
        let on_dark_tint = decoded.as_ref().map(|d| d.tint_is_dark).unwrap_or(false) && tint.is_some();
        let (title_c, sub_c) = if on_dark_tint { (hsla(0.0, 0.0, 1.0, 0.92), hsla(0.0, 0.0, 1.0, 0.64)) } else { (p.primary, p.secondary) };
        let art_el = artwork(self, header.thumbnail.as_deref(), 270.0, size::R_ART_LARGE, false, cx);
        let source = Anora::source(&header.title, kind, Some(id));
        let total: u32 = tracks.iter().filter_map(|t| t.duration_sec).sum();
        let all = tracks.len();
        let tracks = self.filter_by_query(&tracks, cx);
        let no_match = self.list_query(cx).filter(|_| tracks.is_empty());
        let artist_link = header.artists.iter().find_map(|a| a.id.clone());
        let artist_line = if header.artists.is_empty() { header.subtitle.clone() } else { model::join_artists(&header.artists) };
        let (t1, t2, t3, s1) = (tracks.clone(), tracks.clone(), tracks.clone(), source.clone());
        let s2 = source.clone();
        let ctx = RowContext { id: "collection", tracks: tracks.clone(), source, show_art: !album, show_album: !album, numbered: album };
        let list = track_list(self, &ctx, cx);
        let library = header.library.clone();
        let signed_in = self.yt.signed_in();
        div()
            .flex()
            .flex_col()
            // Web `DetailHeader` pt-5, clear of the window controls' row when drawn.
            .pt(px(if super::title_bar::draws_controls() { super::title_bar::CONTROL } else { 20.0 }))
            .child(
                div()
                    .relative()
                    .flex()
                    .gap(px(32.0))
                    .items_end()
                    .pb(px(28.0))
                    .when_some(tint, |d, c| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(-120.0))
                                .left(px(-40.0))
                                .right(px(-40.0))
                                .bottom(px(0.0))
                                .bg(linear_gradient(180.0, linear_color_stop(c.opacity(0.85), 0.0), linear_color_stop(p.page_bg.opacity(0.0), 1.0))),
                        )
                    })
                    .child(div().shadow_lg().rounded(px(size::R_ART_LARGE)).child(art_el))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .min_w_0()
                            .flex_1()
                            .child(div().ty(ty::LARGE_TITLE_EMPHASIZED).text_color(title_c).line_clamp(2).child(header.title.clone()))
                            .child(
                                div()
                                    .id("header-artist")
                                    .ty(ty::TITLE_2)
                                    .text_color(p.key)
                                    .when(artist_link.is_some(), |d| d.cursor_pointer().hover(|s| s.underline()))
                                    .child(artist_line)
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        if let Some(id) = artist_link.clone() {
                                            this.navigate(Route::Artist { id }, cx);
                                        }
                                    })),
                            )
                            .child(div().ty(ty::CALLOUT_EMPHASIZED).text_color(sub_c).child(header.meta.clone()))
                            .when_some(header.description.clone(), |d, desc| {
                                d.child(div().pt(px(6.0)).max_w(px(640.0)).line_clamp(3).ty(ty::BODY_TALL).text_color(sub_c).child(desc))
                            })
                            .child(
                                div()
                                    .flex()
                                    .gap(px(12.0))
                                    .pt(px(16.0))
                                    .child(pill_button("play-all", Some("play"), "Play", true, self, move |a, _, cx| a.play_list(&t1, 0, s1.clone(), cx), cx))
                                    .child(pill_button("shuffle-all", Some("shuffle"), "Shuffle", true, self, move |a, _, cx| a.shuffle_list(&t2, s2.clone(), cx), cx))
                                    .when(!t3.is_empty() && !self.plugins.is_empty(), |d| {
                                        d.child(pill_button("download-collection", Some("download"), "Download", false, self, move |a, _, cx| a.open_plugin_download(t3.as_ref().clone(), cx), cx))
                                    })
                                    .when_some(library.filter(|_| signed_in), |d, lib| {
                                        let label = if lib.saved { "Remove from Library" } else { "Add to Library" };
                                        d.child(pill_button("library-toggle", Some(if lib.saved { "check" } else { "plus" }), label, false, self, move |a, _, cx| a.toggle_saved(lib.playlist_id.clone(), !lib.saved, cx), cx))
                                    })
                                    .children(extra)
                                    .child(list_search(self, cx)),
                            ),
                    ),
            )
            .child(list)
            .when_some(no_match, |d, _| d.child(div().py(px(20.0)).ty(ty::BODY).text_color(p.secondary).child("No songs match your search.")))
            .child(div().pt(px(14.0)).ty(ty::CALLOUT).text_color(p.secondary).child(if tracks.len() == all {
                format!("{all} songs, {}", long_duration(total))
            } else {
                format!("{} of {all} songs", tracks.len())
            }))
            .into_any_element()
    }

    fn album_view(&mut self, a: &model::AlbumPage, cx: &mut Context<Self>) -> AnyElement {
        let tracks = Rc::new(self.filter_explicit(&a.tracks));
        let head = self.collection_view(&a.header, tracks, SourceType::Album, &a.id, true, Vec::new(), cx);
        let more: Vec<AnyElement> = a.more.iter().enumerate().map(|(i, s)| shelf_view(self, s, 40 + i, cx)).collect();
        div().flex().flex_col().child(head).child(div().pt(px(40.0)).children(more)).into_any_element()
    }

    fn browse_view(&mut self, route: &Route, b: &model::BrowsePage, cx: &mut Context<Self>) -> AnyElement {
        let title = match route {
            Route::New => "New".to_string(),
            Route::Library { section } => section.title().to_string(),
            _ => b.title.clone(),
        };
        let shelves: Vec<AnyElement> = b.shelves.iter().enumerate().map(|(i, s)| shelf_view(self, s, i, cx)).collect();
        let grid_el = (!b.grid.is_empty()).then(|| grid(self, &b.grid.clone(), "browse-grid", cx));
        let tracks = (!b.tracks.is_empty()).then(|| {
            let ctx = RowContext {
                id: "browse-tracks",
                tracks: Rc::new(self.filter_explicit(&b.tracks)),
                source: Anora::source(&title, SourceType::Library, None),
                show_art: true,
                show_album: true,
                numbered: false,
            };
            track_list(self, &ctx, cx)
        });
        let empty = shelves.is_empty() && grid_el.is_none() && tracks.is_none();
        div()
            .flex()
            .flex_col()
            .child(page_title(self, title))
            .when(empty, |d| d.child(empty_state(self, "library", "Nothing here yet", "Music you save on YouTube Music shows up here.")))
            .when_some(tracks, |d, t| d.child(t))
            .when_some(grid_el, |d, g| d.child(g))
            .children(shelves)
            .into_any_element()
    }

    fn tracks_page(&mut self, route: &Route, title: &str, tracks: &[Track], cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let every = Rc::new(tracks.to_vec());
        let tracks = self.filter_by_query(&every, cx);
        let no_match = self.list_query(cx).filter(|_| tracks.is_empty());
        let section = if let Route::Library { section } = route { Some(*section) } else { None };
        let (t1, t2) = (tracks.clone(), tracks.clone());
        let source = Anora::source(title, if section == Some(LibrarySection::Local) { SourceType::Local } else { SourceType::Library }, None);
        let (s1, s2) = (source.clone(), source.clone());
        let ctx = RowContext { id: "tracks", tracks: tracks.clone(), source, show_art: true, show_album: true, numbered: false };
        let list = track_list(self, &ctx, cx);
        let empty = match section {
            Some(LibrarySection::Local) => Some(empty_state(self, "folder", "No local music", "Add a folder in Settings › Library and Anora will scan it.")),
            Some(LibrarySection::Downloads) => Some(empty_state(self, "download", "No downloads", "Choose Download on any song to keep it on this computer.")),
            _ => Some(empty_state(self, "clock", "No history", "Songs you play show up here.")),
        };
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    // On the title's line, clear of the window controls above.
                    .items_end()
                    .justify_between()
                    .child(page_title(self, title.to_string()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .pb(px(14.0))
                            .gap(px(10.0))
                            .when(section == Some(LibrarySection::Local), |d| {
                                d.child(div().ty(ty::CALLOUT).text_color(p.secondary).child(self.scan_status.clone().unwrap_or_default()))
                                    .child(pill_button("local-add", Some("folder"), "Add Folder…", false, self, |a, _, cx| a.choose_library_folder(cx), cx))
                                    .child(pill_button("rescan", Some("refresh-cw"), "Rescan", false, self, |a, _, cx| a.scan_library(cx), cx))
                            })
                            .when(section == Some(LibrarySection::History) && !tracks.is_empty(), |d| {
                                d.child(pill_button("clear-history", Some("trash"), "Clear", false, self, |a, _, cx| {
                                    let _ = a.db.clear_history();
                                    a.reload(cx);
                                }, cx))
                            }),
                    ),
            )
            .when(!every.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .pb(px(16.0))
                        .child(pill_button("play-tracks", Some("play"), "Play", true, self, move |a, _, cx| a.play_list(&t1, 0, s1.clone(), cx), cx))
                        .child(pill_button("shuffle-tracks", Some("shuffle"), "Shuffle", true, self, move |a, _, cx| a.shuffle_list(&t2, s2.clone(), cx), cx))
                        .child(list_search(self, cx)),
                )
                .child(list)
                .when_some(no_match, |d, _| d.child(div().py(px(20.0)).ty(ty::BODY).text_color(p.secondary).child("No songs match your search.")))
            })
            .when(every.is_empty(), |d| d.children(empty))
            .into_any_element()
    }

    // ---- search --------------------------------------------------------------------

    /// The search page frame: scope chips (YouTube Music and each module) above results.
    fn search_frame(&mut self, query: &str, content: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let mut scopes = vec![Scope::All, Scope::Songs, Scope::Albums, Scope::Artists, Scope::Playlists, Scope::Videos];
        for m in self.modules.iter().filter(|m| m.enabled) {
            if self.manifests.get(&m.url).map(|mf| mf.declares("search")).unwrap_or(false) {
                scopes.push(Scope::Module(m.url.clone()));
            }
        }
        for plugin in &self.plugins {
            for pr in plugin.providers.iter().filter(|e| e.enabled && e.has_search) {
                scopes.push(Scope::Plugin(plugin.manifest.id.clone(), pr.id.clone()));
            }
        }
        let options: Vec<(Scope, SharedString)> = scopes.iter().map(|s| (s.clone(), s.label(self).into())).collect();
        let selected = self.scope.clone();
        div()
            .flex()
            .flex_col()
            .child(self.search_bar(cx))
            .when(!query.is_empty(), |d| d.child(div().mt(px(4.0)).pb(px(20.0)).child(segmented("scope", options, &selected, self, |a, s, cx| a.set_scope(s, cx), cx))))
            .when(query.is_empty(), |d| d.child(div().h(px(14.0))))
            .child(content)
            .into_any_element()
    }

    /// The search page's bar (web SearchPage + SearchField): a 38px pill,
    /// at most 492px wide, centred, 12px above and below, on header material.
    fn search_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let current_label = match &self.scope {
            Scope::Plugin(plugin_id, provider_id) => self
                .plugins
                .iter()
                .find(|p| p.manifest.id == *plugin_id)
                .and_then(|p| p.providers.iter().find(|pr| pr.id == *provider_id))
                .map(|pr| pr.label().to_string())
                .unwrap_or_else(|| provider_id.clone()),
            _ => "YouTube Music".to_string(),
        };
        let menu_open = self.search_provider_menu;
        let providers: Vec<(Option<(String, String)>, String)> = std::iter::once((None, "YouTube Music".to_string()))
            .chain(self.plugins.iter().flat_map(|pl| {
                pl.providers
                    .iter()
                    .filter(|pr| pr.enabled && pr.has_search)
                    .map(|pr| (Some((pl.manifest.id.clone(), pr.id.clone())), pr.label().to_string()))
            }))
            .collect();

        div()
            .relative()
            .flex()
            .justify_center()
            .py(px(12.0))
            .bg(p.header_material)
            .child(
                div()
                    .relative()
                    .w(px(560.0))
                    .max_w_full()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("search-provider-btn")
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .h(px(38.0))
                            .px(px(12.0))
                            .rounded(px(1000.0))
                            .bg(p.page_bg)
                            .border_1()
                            .border_color(p.search_border)
                            .cursor_pointer()
                            .hover(move |d| d.bg(p.quinary))
                            .child(svg_icon("search", 14.0, p.secondary))
                            .child(div().ty(ty::BODY_EMPHASIZED).text_color(p.primary).child(current_label))
                            .child(svg_icon("chevron-down", 13.0, p.secondary))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.search_provider_menu = !this.search_provider_menu;
                                cx.notify();
                            })),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            gpui_kit::component::input::Input::new(&self.search_input)
                                .prefix(svg_icon("search", 15.0, p.secondary))
                                .cleanable(true)
                                .h(px(38.0))
                                .rounded(px(1000.0))
                                .ty(ty::BODY)
                                .border_color(p.search_border)
                                .bg(p.page_bg),
                        ),
                    )
                    .when(menu_open, |d| {
                        d.child(
                            div()
                                .id("search-provider-menu")
                                .absolute()
                                .top(px(44.0))
                                .left_0()
                                .w(px(230.0))
                                .p(px(6.0))
                                .rounded(px(12.0))
                                .bg(p.page_bg)
                                .border_1()
                                .border_color(p.divider)
                                .shadow_lg()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .children(providers.into_iter().enumerate().map(|(i, (id, label))| {
                                    let active = match (&self.scope, &id) {
                                        (Scope::Plugin(cur_pl, cur_pr), Some((pl, pr))) => cur_pl == pl && cur_pr == pr,
                                        (s, None) if !matches!(s, Scope::Plugin(_, _)) => true,
                                        _ => false,
                                    };
                                    div()
                                        .id(("sp-item", i))
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .px(px(10.0))
                                        .py(px(7.0))
                                        .rounded(px(8.0))
                                        .cursor_pointer()
                                        .ty(ty::BODY)
                                        .when(active, |d| d.bg(p.key.opacity(0.22)).text_color(p.primary))
                                        .when(!active, |d| d.text_color(p.primary).hover(move |d| d.bg(p.quinary)))
                                        .child(svg_icon("search", 13.0, p.secondary))
                                        .child(label)
                                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                            this.search_provider_menu = false;
                                            let next = match &id {
                                                Some((pl, pr)) => Scope::Plugin(pl.clone(), pr.clone()),
                                                None => Scope::All,
                                            };
                                            this.set_scope(next, cx);
                                        }))
                                })),
                        )
                    }),
            )
            .into_any_element()
    }

    fn categories_view(&mut self, groups: &[model::CategoryGroup], cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        div()
            .flex()
            .flex_col()
            .gap(px(28.0))
            .children(groups.iter().enumerate().map(|(g, group)| {
                div().flex().flex_col().gap(px(12.0)).child(section_title(self, group.title.clone())).child(div().flex().flex_wrap().gap(px(12.0)).children(
                    group.categories.iter().enumerate().map(|(i, c)| {
                        let link = c.link.clone();
                        let color = crate::theme::hex6(c.color);
                        div()
                            .id(("category", g * 1000 + i))
                            .w(px(196.0))
                            .h(px(64.0))
                            .rounded(px(size::R_ART_MEDIUM))
                            .bg(p.shelf_bg)
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.85))
                            .child(div().w(px(6.0)).h_full().bg(color))
                            .child(div().px(px(12.0)).ty(ty::BODY_EMPHASIZED).text_color(p.primary).child(c.title.clone()))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.navigate(Route::Browse { id: link.browse_id.clone(), params: link.params.clone() }, cx)
                            }))
                    }),
                ))
            }))
            .into_any_element()
    }

    fn search_results(&mut self, r: &model::SearchResults, cx: &mut Context<Self>) -> AnyElement {
        if r.is_empty() {
            return empty_state(self, "search", "No Results", "Try a different search.");
        }
        let songs: Vec<Track> = r.songs.iter().chain(r.top.iter()).filter_map(|i| i.as_track()).collect();
        let mut seen = std::collections::HashSet::new();
        let songs: Vec<Track> = songs.into_iter().filter(|t| seen.insert(t.video_id.clone())).collect();
        let videos: Vec<Track> = r.videos.iter().filter_map(|i| i.as_track()).collect();
        let mut sections: Vec<AnyElement> = Vec::new();
        let top_cards: Vec<model::MusicItem> = r.top.iter().filter(|i| i.as_track().is_none()).cloned().collect();
        if !top_cards.is_empty() {
            sections.push(div().flex().flex_col().gap(px(10.0)).pb(px(28.0)).child(section_title(self, "Top Results")).child(grid(self, &top_cards, "top", cx)).into_any_element());
        }
        if !songs.is_empty() {
            let ctx = RowContext { id: "songs", tracks: Rc::new(self.filter_explicit(&songs)), source: Anora::source("Search", SourceType::Search, None), show_art: true, show_album: true, numbered: false };
            let list = track_list(self, &ctx, cx);
            sections.push(div().flex().flex_col().gap(px(6.0)).pb(px(28.0)).child(section_title(self, "Songs")).child(list).into_any_element());
        }
        for (title, items, id) in [("Artists", &r.artists, "artists"), ("Albums", &r.albums, "albums"), ("Playlists", &r.playlists, "playlists")] {
            if !items.is_empty() {
                let g = grid(self, &items.clone(), id, cx);
                sections.push(div().flex().flex_col().gap(px(10.0)).pb(px(28.0)).child(section_title(self, title)).child(g).into_any_element());
            }
        }
        if !videos.is_empty() {
            let ctx = RowContext { id: "videos", tracks: Rc::new(videos), source: Anora::source("Search", SourceType::Search, None), show_art: true, show_album: false, numbered: false };
            let list = track_list(self, &ctx, cx);
            sections.push(div().flex().flex_col().gap(px(6.0)).child(section_title(self, "Videos")).child(list).into_any_element());
        }
        div().flex().flex_col().children(sections).into_any_element()
    }

    fn module_results(&mut self, tracks: &[providers::modules::ModuleTrack], cx: &mut Context<Self>) -> AnyElement {
        let Scope::Module(url) = self.scope.clone() else { return div().into_any_element() };
        if tracks.is_empty() {
            return empty_state(self, "search", "No Results", "This module found nothing for that search.");
        }
        let p = self.palette;
        let rows: Vec<Track> = tracks.iter().filter_map(|t| self.module_track(&url, t)).collect();
        let badges: Vec<(bool, String)> = tracks.iter().map(|t| (t.is_hi_res, t.audio_quality.clone())).collect();
        let ctx = RowContext { id: "module", tracks: Rc::new(rows), source: Anora::source("Search", SourceType::Search, None), show_art: true, show_album: true, numbered: false };
        let list = track_list(self, &ctx, cx);
        let hi_res = badges.iter().filter(|b| b.0).count();
        div()
            .flex()
            .flex_col()
            .when(hi_res > 0, |d| d.child(div().pb(px(8.0)).ty(ty::CALLOUT).text_color(p.secondary).child(format!("{hi_res} Hi-Res results"))))
            .child(list)
            .into_any_element()
    }

    fn plugin_results(&mut self, plugin_id: &str, tracks: &[providers::plugins::PluginTrack], cx: &mut Context<Self>) -> AnyElement {
        if tracks.is_empty() {
            return empty_state(self, "search", "No Results", "This plugin provider found nothing for that search.");
        }
        let rows: Vec<Track> = tracks.iter().map(|t| self.plugin_track_to_track(plugin_id, t)).collect();
        let ctx = RowContext {
            id: "plugin-search",
            tracks: Rc::new(rows),
            source: Anora::source("Plugin Search", SourceType::Search, None),
            show_art: true,
            show_album: true,
            numbered: false,
        };
        track_list(self, &ctx, cx).into_any_element()
    }

    // ---- Spotify -------------------------------------------------------------------

    fn spotify_home(&mut self, lists: &[providers::spotify::SpotifyPlaylist], cx: &mut Context<Self>) -> AnyElement {
        let items: Vec<model::MusicItem> = lists
            .iter()
            .map(|l| model::MusicItem {
                kind: model::ItemKind::SpotifyPlaylist,
                id: l.id.clone(),
                title: l.name.clone(),
                subtitle: format!("{} · {} songs", l.owner, l.track_count),
                thumbnail: l.image.clone(),
                ..Default::default()
            })
            .collect();
        let who = self.accounts.spotify_name.clone().unwrap_or_default();
        div()
            .flex()
            .flex_col()
            .child(page_title(self, "Spotify"))
            .child(div().pb(px(20.0)).ty(ty::BODY).text_color(self.palette.secondary).child(format!(
                "Playlists from {who}. Songs play from YouTube Music, matched by title, artist and length."
            )))
            .child(grid(self, &items, "spotify", cx))
            .into_any_element()
    }

    fn spotify_playlist(&mut self, pl: &providers::spotify::SpotifyPlaylist, tracks: &[Track], matching: bool, cx: &mut Context<Self>) -> AnyElement {
        let matched = tracks.iter().filter(|t| t.unavailable.is_none()).count();
        let header = HeaderInfo {
            title: pl.name.clone(),
            subtitle: pl.owner.clone(),
            meta: if matching { format!("Matching {matched} of {}…", tracks.len()) } else { format!("{matched} of {} songs found on YouTube Music", tracks.len()) },
            thumbnail: pl.image.clone(),
            ..Default::default()
        };
        let playable: Vec<Track> = tracks.to_vec();
        let (name, rows) = (pl.name.clone(), playable.clone());
        let copy = pill_button("copy-to-yt", Some("arrow-right-left"), "Copy to YouTube Music", false, self, move |a, _, cx| {
            if matching {
                a.toast("Still matching songs on YouTube Music: try again when it's done");
            } else {
                a.copy_to_youtube(name.clone(), &rows, cx);
            }
        }, cx);
        self.collection_view(&header, Rc::new(playable), SourceType::Playlist, &pl.id, false, vec![copy.into_any_element()], cx)
    }

    // ---- Anora playlists ------------------------------------------------------------

    fn anora_playlist_view(&mut self, id: i64, name: &str, tracks: &[Track], cx: &mut Context<Self>) -> AnyElement {
        let header = HeaderInfo {
            title: name.to_string(),
            subtitle: "Anora Playlist".into(),
            meta: "Saved on this computer".into(),
            thumbnail: tracks.iter().find_map(|t| t.thumbnail.clone()),
            ..Default::default()
        };
        let extra = vec![
            pill_button("anora-rename", Some("pencil"), "Rename", false, self, move |a, _, cx| a.open_anora_playlist_name(Some(id), None, cx), cx).into_any_element(),
            pill_button("anora-delete", Some("trash"), "Delete", false, self, move |a, _, cx| a.delete_anora_playlist(id, cx), cx).into_any_element(),
        ];
        let mut extra = extra;
        if !tracks.is_empty() {
            let (title, rows) = (name.to_string(), tracks.to_vec());
            extra.push(
                pill_button("anora-copy-yt", Some("arrow-right-left"), "Copy to YouTube Music", false, self, move |a, _, cx| a.copy_to_youtube(title.clone(), &rows, cx), cx)
                    .into_any_element(),
            );
        }
        let view = self.collection_view(&header, Rc::new(tracks.to_vec()), SourceType::Playlist, &format!("anora:{id}"), false, extra, cx);
        if !tracks.is_empty() {
            return view;
        }
        div()
            .flex()
            .flex_col()
            .child(view)
            .child(div().py(px(20.0)).ty(ty::BODY).text_color(self.palette.secondary).child(
                "Empty for now. Every song's ⋯ menu has Add to Anora Playlist: songs from YouTube Music, your Spotify playlists, downloads and files on this computer.",
            ))
            .into_any_element()
    }

    pub fn toggle_saved(&mut self, playlist_id: String, saved: bool, cx: &mut Context<Self>) {
        let yt = self.yt.clone();
        self.bg(cx, move || yt.set_saved(&playlist_id, saved), move |this, res, cx| match res {
            Ok(()) => {
                this.toast(if saved { "Added to your library" } else { "Removed from your library" });
                this.reload(cx);
            }
            Err(e) => this.toast_error(format!("{e:#}")),
        });
    }

    fn render_debug(&mut self, _cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let lines = vec![
            format!("Audio device: {} @ {} Hz", self.snapshot.device, self.snapshot.output_rate),
            format!("Engine: {}", if self.engine.is_some() { "running" } else { "unavailable" }),
            format!("Queue: {} entries, index {}", self.player.queue.len(), self.player.index),
            format!("Visitor: {}", self.yt.visitor_data().map(|_| "set").unwrap_or("none")),
            format!("Discord: {}", self.presence_status()),
            format!("Artwork cache: data dir {}", storage::cache_dir().display()),
        ];
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(page_title(self, "Debug"))
            .children(lines.into_iter().map(|l| div().ty(ty::BODY).text_color(p.secondary).child(l)))
            .into_any_element()
    }
}

pub fn long_duration(total: u32) -> String {
    let h = total / 3600;
    let m = (total % 3600) / 60;
    if h > 0 { format!("{h} hour{} {m} minutes", if h == 1 { "" } else { "s" }) } else { format!("{m} minutes") }
}

#[allow(dead_code)]
fn short(seconds: u32) -> String {
    format_duration(seconds)
}
