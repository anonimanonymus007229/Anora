//! Extension page: renders a loaded `.anp` extension's own Search and
//! Downloaded tabs, creator credit card, and sub-provider toggles.

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use model::Track;
use state::queue::SourceType;
use state::ui::{Route, SettingsSection};

use super::widgets::*;
use crate::app::{Anora, PluginTab};
use crate::theme::{TypeExt as _, mix, size, ty};

impl Anora {
    pub fn render_extension(&mut self, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let Some(pl) = self.plugins.iter().find(|pl| pl.manifest.id == id).cloned() else {
            return div()
                .flex()
                .flex_col()
                .gap(px(16.0))
                .child(page_title(self, "Extensions"))
                .child(empty_state(
                    self,
                    "plug",
                    "Extension not loaded",
                    "Add an extension (.anp) in Settings › Extensions.",
                ))
                .child(pill_button(
                    "ext-open-settings",
                    Some("settings"),
                    "Open Settings › Extensions",
                    true,
                    self,
                    |a, _, cx| a.navigate(Route::SettingsPage { section: SettingsSection::Extensions }, cx),
                    cx,
                ))
                .into_any_element();
        };

        let m = &pl.manifest;
        let pid = m.id.clone();
        let prefix = format!("plugin:{pid}:");
        let dl_tracks: Vec<Track> = self
            .plugin_downloaded
            .iter()
            .filter(|t| t.video_id.starts_with(&prefix))
            .cloned()
            .collect();

        let has_playlists = pl.providers.iter().any(|pr| pr.enabled && pr.has_playlists);
        let mut active_tab = self.plugin_tab;
        if active_tab == PluginTab::Playlists && !has_playlists {
            active_tab = PluginTab::Providers;
        }
        let mut tabs = vec![(PluginTab::Providers, "Search".into())];
        if has_playlists {
            tabs.push((PluginTab::Playlists, "Playlists".into()));
        }
        tabs.push((PluginTab::Downloaded, format!("Downloaded ({})", dl_tracks.len()).into()));
        let tab_pid = pid.clone();
        let tab_bar = segmented(
            "ext-tabs",
            tabs,
            &active_tab,
            self,
            move |a, tab, cx| {
                a.plugin_tab = tab;
                if tab == PluginTab::Downloaded {
                    a.refresh_plugin_downloaded(cx);
                }
                if tab == PluginTab::Playlists && a.plugin_playlists.as_ref().is_none_or(|(id, _)| id != &tab_pid) {
                    a.load_plugin_playlists(tab_pid.clone(), cx);
                }
                cx.notify();
            },
            cx,
        );

        if active_tab == PluginTab::Playlists {
            let body = self.render_extension_playlists(&pid, &m.name, cx);
            return div()
                .flex()
                .flex_col()
                .gap(px(20.0))
                .child(page_title(self, m.name.clone()))
                .child(tab_bar)
                .child(body)
                .into_any_element();
        }

        if active_tab == PluginTab::Downloaded {
            let body = if dl_tracks.is_empty() {
                empty_state(
                    self,
                    "download",
                    "No downloads yet",
                    "Search with any provider and click a track to download it here.",
                )
            } else {
                let ctx = RowContext {
                    id: "ext-downloaded-list",
                    tracks: Rc::new(dl_tracks),
                    source: Anora::source(&m.name, SourceType::Local, None),
                    show_art: true,
                    show_album: true,
                    numbered: false,
                };
                track_list(self, &ctx, cx).into_any_element()
            };
            return div()
                .flex()
                .flex_col()
                .gap(px(20.0))
                .child(page_title(self, m.name.clone()))
                .child(tab_bar)
                .child(body)
                .into_any_element();
        }

        let cta_url = m.cta_url.clone();
        let credit = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .p(px(18.0))
            .rounded(px(size::R_ART_MEDIUM))
            .bg(p.shelf_bg)
            .border_1()
            .border_color(p.divider)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(svg_icon("sparkles", 16.0, p.key))
                            .child(div().ty(ty::TITLE_3_EMPHASIZED).text_color(p.primary).child(m.name.clone()))
                            .when(!m.badge.is_empty(), |d| {
                                d.child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(2.0))
                                        .rounded(px(1000.0))
                                        .bg(mix(p.key, 0.14))
                                        .ty(ty::CALLOUT)
                                        .text_color(p.key)
                                        .child(m.badge.clone()),
                                )
                            }),
                    )
                    .when(!m.author.is_empty() || !m.description.is_empty(), |d| {
                        d.child(
                            div()
                                .ty(ty::BODY)
                                .text_color(p.secondary)
                                .child(if m.author.is_empty() {
                                    m.description.clone()
                                } else if m.description.is_empty() {
                                    format!("Created by {}", m.author)
                                } else {
                                    format!("Created by {} · {}", m.author, m.description)
                                }),
                        )
                    }),
            )
            .when(!m.cta_label.is_empty() && !m.cta_url.is_empty(), |d| {
                d.child(pill_button(
                    "ext-cta-btn",
                    Some("star"),
                    m.cta_label.clone(),
                    true,
                    self,
                    move |_, _, _| {
                        let _ = open::that(&cta_url);
                    },
                    cx,
                ))
            });

        let search_providers: Vec<((String, String), SharedString)> = pl
            .providers
            .iter()
            .filter(|pr| pr.enabled && pr.has_search)
            .map(|pr| ((pid.clone(), pr.id.clone()), SharedString::from(pr.label().to_string())))
            .collect();
        let selected_provider = self
            .plugin_search_provider
            .clone()
            .filter(|(p, _)| p == &pid)
            .or_else(|| search_providers.first().map(|(k, _)| k.clone()))
            .unwrap_or_default();
        if self.plugin_search_provider.as_ref().is_none_or(|(p, _)| p != &pid) && !selected_provider.1.is_empty() {
            self.plugin_search_provider = Some(selected_provider.clone());
        }

        let search_results = self.plugin_search_results.clone();
        let result_tracks: Vec<Track> = match &search_results {
            Some((pl_id, list)) if pl_id == &pid => {
                list.iter().map(|t| self.plugin_track_to_track(pl_id, t)).collect()
            }
            _ => Vec::new(),
        };
        let result_section = if self.plugin_searching {
            loading(self)
        } else if result_tracks.is_empty() {
            div()
                .py(px(16.0))
                .ty(ty::BODY)
                .text_color(p.secondary)
                .child("Pick a provider above and search. Clicking any track opens the download & quality picker.")
                .into_any_element()
        } else {
            let ctx = RowContext {
                id: "ext-tab-results",
                tracks: Rc::new(result_tracks),
                source: Anora::source(&m.name, SourceType::Search, None),
                show_art: true,
                show_album: true,
                numbered: false,
            };
            track_list(self, &ctx, cx).into_any_element()
        };

        let provider_rows: Vec<AnyElement> = pl
            .providers
            .iter()
            .enumerate()
            .map(|(ri, pr)| {
                let mut caps = Vec::new();
                if pr.has_search {
                    caps.push("Search");
                }
                if pr.has_download {
                    caps.push("Download");
                }
                if pr.has_stream {
                    caps.push("Play");
                }
                if pr.has_lyrics {
                    caps.push("Lyrics");
                }
                if pr.has_playlists {
                    caps.push("Playlists");
                }
                if !pr.actions.is_empty() {
                    caps.push("Song menu");
                }
                let q_labels: Vec<String> = pr.quality_options.iter().map(|q| q.label.clone()).collect();
                let mut detail = format!("v{} · {}", pr.version, caps.join(" · "));
                if !q_labels.is_empty() {
                    detail.push_str(&format!(" · Qualities: {}", q_labels.join(", ")));
                }
                if !pr.error_message.is_empty() {
                    detail.push_str(&format!(" · Error: {}", pr.error_message));
                }
                let pl_id_sw = pid.clone();
                let pr_id_sw = pr.id.clone();
                div()
                    .id(("ext-prov", ri))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .px(px(14.0))
                    .py(px(10.0))
                    .rounded(px(10.0))
                    .bg(p.shelf_bg)
                    .border_1()
                    .border_color(p.divider)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .min_w_0()
                            .flex_1()
                            .child(div().ty(ty::BODY_EMPHASIZED).text_color(p.primary).child(pr.label().to_string()))
                            .child(div().ty(ty::CALLOUT).text_color(p.secondary).truncate().child(detail)),
                    )
                    .child(switch(
                        ("ext-sw", ri),
                        pr.enabled,
                        self,
                        move |a, on, cx| a.set_plugin_provider_enabled(pl_id_sw.clone(), pr_id_sw.clone(), on, cx),
                        cx,
                    ))
                    .into_any_element()
            })
            .collect();

        div()
            .flex()
            .flex_col()
            .gap(px(20.0))
            .child(page_title(self, m.name.clone()))
            .child(tab_bar)
            .child(credit)
            .when(!search_providers.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .child(section_title(self, format!("Search with {}", m.name)))
                        .child(segmented(
                            "ext-search-provider",
                            search_providers,
                            &selected_provider,
                            self,
                            |a, pair, cx| {
                                a.plugin_search_provider = Some(pair);
                                cx.notify();
                            },
                            cx,
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(8.0))
                                .child(self.field("plugin_search", 320.0))
                                .child(pill_button(
                                    "ext-search-go",
                                    Some("search"),
                                    "Search",
                                    true,
                                    self,
                                    |a, _, cx| a.search_plugin(cx),
                                    cx,
                                )),
                        )
                        .child(result_section),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(section_title(self, format!("Providers ({})", pl.providers.len())))
                    .children(provider_rows),
            )
            .into_any_element()
    }

    /// An extension's Playlists tab: its playlists, or the one open with
    /// "Save as Anora Playlist".
    fn render_extension_playlists(&mut self, pid: &str, name: &str, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        if self.plugin_playlists_loading {
            return loading(self);
        }
        if let Some((_, pl, tracks)) = self.plugin_playlist_open.clone().filter(|(id, _, _)| id == pid) {
            let list: Vec<Track> = tracks.iter().map(|t| self.plugin_track_to_track(pid, t)).collect();
            let ctx = RowContext {
                id: "ext-playlist-tracks",
                tracks: Rc::new(list),
                source: Anora::source(&pl.name, SourceType::Search, None),
                show_art: true,
                show_album: true,
                numbered: true,
            };
            return div()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(10.0))
                        .child(pill_button("ext-pl-back", Some("chevron-left"), "All Playlists", false, self, |a, _, cx| {
                            a.plugin_playlist_open = None;
                            cx.notify();
                        }, cx))
                        .child(div().ty(ty::TITLE_3_EMPHASIZED).text_color(p.primary).child(format!("{} · {} songs", pl.name, tracks.len())))
                        .child(pill_button("ext-pl-save", Some("list-plus"), "Save as Anora Playlist", true, self, |a, _, cx| a.import_plugin_playlist(cx), cx)),
                )
                .child(track_list(self, &ctx, cx))
                .into_any_element();
        }
        let lists = self.plugin_playlists.clone().filter(|(id, _)| id == pid).map(|(_, l)| l).unwrap_or_default();
        if lists.is_empty() {
            return empty_state(self, "list-music", "No playlists", &format!("{name} has no playlists to show."));
        }
        let rows = lists.into_iter().enumerate().map(|(i, (prov, pl))| {
            let (plugin_id, label) = (pid.to_string(), format!("{} · {} songs", pl.name, pl.track_count));
            div()
                .id(("ext-pl", i))
                .flex()
                .items_center()
                .gap(px(10.0))
                .h(px(40.0))
                .px(px(10.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .hover(move |d| d.bg(p.hover))
                .child(svg_icon("list-music", 16.0, p.key))
                .child(div().ty(ty::BODY).text_color(p.primary).truncate().child(label))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.open_plugin_playlist(plugin_id.clone(), prov.clone(), pl.clone(), cx)))
        });
        div().flex().flex_col().gap(px(2.0)).children(rows).into_any_element()
    }
}
