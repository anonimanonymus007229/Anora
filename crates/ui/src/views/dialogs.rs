//! Dialogs (web `SongInfoDialog`, `AudioPipelineDialog`, add-to-playlist,
//! custom sleep timer). Menus ask for one; the next render opens it, since
//! opening needs the window.

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use model::{Track, format_duration};

use super::widgets::*;
use crate::app::{Anora, now_ms};
use crate::theme::{TypeExt as _, ty};

#[derive(Clone)]
pub enum DialogRequest {
    SongInfo(Track),
    AddToPlaylist(Track, Vec<(String, String)>),
    AddToAnoraPlaylist(Track),
    /// Name a new Anora playlist (then add `Track` to it, if given) or rename one.
    AnoraPlaylistName { rename: Option<i64>, add: Option<Track> },
    SleepCustom,
    Pipeline,
    /// The browser extension asks to pair: allow or refuse.
    PairExtension(String),
}

fn row(label: &str, value: String, p: &crate::theme::Palette) -> Div {
    div()
        .flex()
        .gap(px(12.0))
        .py(px(5.0))
        .border_b_1()
        .border_color(p.divider)
        .child(div().w(px(110.0)).flex_none().ty(ty::BODY).text_color(p.secondary).child(label.to_string()))
        .child(div().flex_1().ty(ty::BODY).text_color(p.primary).child(value))
}

impl Anora {
    pub fn open_song_info(&mut self, track: Track, cx: &mut Context<Self>) {
        self.dialog = Some(DialogRequest::SongInfo(track));
        cx.notify();
    }

    pub fn open_add_to_playlist(&mut self, track: Track, cx: &mut Context<Self>) {
        let yt = self.yt.clone();
        let id = track.video_id.clone();
        self.bg(cx, move || yt.editable_playlists(&id), move |this, res, _| match res {
            Ok(lists) if !lists.is_empty() => this.dialog = Some(DialogRequest::AddToPlaylist(track, lists)),
            Ok(_) => this.toast("You have no playlists you can add to"),
            Err(e) => this.toast_error(format!("{e:#}")),
        });
    }

    pub fn open_add_to_anora_playlist(&mut self, track: Track, cx: &mut Context<Self>) {
        if self.anora_playlists.is_empty() {
            return self.open_anora_playlist_name(None, Some(track), cx);
        }
        self.dialog = Some(DialogRequest::AddToAnoraPlaylist(track));
        cx.notify();
    }

    pub fn open_anora_playlist_name(&mut self, rename: Option<i64>, add: Option<Track>, cx: &mut Context<Self>) {
        self.dialog = Some(DialogRequest::AnoraPlaylistName { rename, add });
        cx.notify();
    }

    pub fn open_pending_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(req) = self.dialog.take() else { return };
        let weak = cx.weak_entity();
        match req {
            DialogRequest::SongInfo(t) => {
                window.open_dialog(cx, move |dialog, _, cx| {
                    let Some(app) = weak.upgrade() else { return dialog };
                    let a = app.read(cx);
                    let p = a.palette;
                    let stats = a.player.current().filter(|e| e.track.video_id == t.video_id).and_then(|_| a.stats.clone());
                    dialog
                        .title("Song Info")
                        .w(px(460.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(row("Title", t.title.clone(), &p))
                                .child(row("Artist", t.artist_line(), &p))
                                .child(row("Album", t.album.as_ref().map(|a| a.name.clone()).unwrap_or_else(|| "—".into()), &p))
                                .child(row("Duration", t.duration_sec.map(format_duration).unwrap_or_else(|| "—".into()), &p))
                                .when(t.plays.is_some(), |d| d.child(row("Plays", t.plays.clone().unwrap_or_default(), &p)))
                                .child(row("Explicit", if t.explicit { "Yes".into() } else { "No".into() }, &p))
                                .child(row(if t.local_path.is_some() { "File" } else { "ID" }, t.local_path.clone().unwrap_or_else(|| t.video_id.clone()), &p))
                                .when_some(stats, |d, s| d.child(row("Format", s.summary(), &p)).child(row("Source", s.source.clone(), &p))),
                        )
                });
            }
            DialogRequest::AddToPlaylist(t, lists) => {
                window.open_dialog(cx, move |dialog, _, cx| {
                    let Some(app) = weak.upgrade() else { return dialog };
                    let p = app.read(cx).palette;
                    let rows = lists.iter().enumerate().map(|(i, (id, title))| {
                        let (id, title, vid, w) = (id.clone(), title.clone(), t.video_id.clone(), weak.clone());
                        div()
                            .id(("pl", i))
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .h(px(36.0))
                            .px(px(8.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .hover(move |d| d.bg(p.hover))
                            .child(svg_icon("list-music", 15.0, p.key))
                            .child(title.clone())
                            .on_click(move |_, window, cx| {
                                let _ = w.update(cx, |this, cx| this.add_to_playlist(id.clone(), title.clone(), vid.clone(), cx));
                                window.close_dialog(cx);
                            })
                    });
                    dialog.title(format!("Add “{}” to a Playlist", t.title)).w(px(420.0)).child(div().flex().flex_col().children(rows))
                });
            }
            DialogRequest::AddToAnoraPlaylist(t) => {
                window.open_dialog(cx, move |dialog, _, cx| {
                    let Some(app) = weak.upgrade() else { return dialog };
                    let a = app.read(cx);
                    let p = a.palette;
                    let pick = |id: ElementId, glyph: &str, label: String, f: std::rc::Rc<dyn Fn(&mut Anora, &mut Context<Anora>)>| {
                        let w = weak.clone();
                        div()
                            .id(id)
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .h(px(36.0))
                            .px(px(8.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .hover(move |d| d.bg(p.hover))
                            .child(svg_icon(glyph, 15.0, p.key))
                            .child(label)
                            .on_click(move |_, window, cx| {
                                let f = f.clone();
                                let _ = w.update(cx, |this, cx| f(this, cx));
                                window.close_dialog(cx);
                            })
                    };
                    let mut rows: Vec<Stateful<Div>> = a
                        .anora_playlists
                        .iter()
                        .map(|pl| {
                            let (id, song) = (pl.id, t.clone());
                            let label = format!("{} · {} song{}", pl.name, pl.count, if pl.count == 1 { "" } else { "s" });
                            pick(ElementId::Integer(pl.id as u64), "list-music", label, std::rc::Rc::new(move |this: &mut Anora, cx: &mut Context<Anora>| this.add_to_anora_playlist(id, song.clone(), cx)))
                        })
                        .collect();
                    let song = t.clone();
                    rows.push(pick("anora-pl-new".into(), "plus", "New Playlist…".into(), std::rc::Rc::new(move |this: &mut Anora, cx: &mut Context<Anora>| this.open_anora_playlist_name(None, Some(song.clone()), cx))));
                    dialog.title(format!("Add “{}” to an Anora Playlist", t.title)).w(px(420.0)).child(div().flex().flex_col().children(rows))
                });
            }
            DialogRequest::AnoraPlaylistName { rename, add } => {
                let current = rename.and_then(|id| self.anora_playlists.iter().find(|p| p.id == id)).map(|p| p.name.clone()).unwrap_or_default();
                if let Some(input) = self.fields.get("anora_playlist_name").cloned() {
                    input.update(cx, |s, cx| {
                        s.set_value(current, window, cx);
                        s.focus(window, cx);
                    });
                }
                window.open_dialog(cx, move |dialog, _, cx| {
                    let Some(app) = weak.upgrade() else { return dialog };
                    let a = app.read(cx);
                    let input = a.fields.get("anora_playlist_name").cloned();
                    let (w, add) = (weak.clone(), add.clone());
                    dialog
                        .title(if rename.is_some() { "Rename Playlist" } else { "New Anora Playlist" })
                        .w(px(380.0))
                        .when_some(input, |d, i| d.child(Input::new(&i)))
                        .child(
                            div().flex().justify_end().pt(px(12.0)).child(
                                div()
                                    .id("anora-name-save")
                                    .px(px(14.0))
                                    .h(px(28.0))
                                    .flex()
                                    .items_center()
                                    .rounded(px(1000.0))
                                    .bg(a.palette.key_bg)
                                    .text_color(gpui_kit::white())
                                    .cursor_pointer()
                                    .child(if rename.is_some() { "Save" } else { "Create" })
                                    .on_click(move |_, window, cx| {
                                        let add = add.clone();
                                        let _ = w.update(cx, |this, cx| {
                                            let name = this.field_value("anora_playlist_name", cx).trim().to_string();
                                            this.save_anora_playlist_name(rename, if name.is_empty() { "My Playlist".into() } else { name }, add, cx);
                                        });
                                        window.close_dialog(cx);
                                    }),
                            ),
                        )
                });
            }
            DialogRequest::SleepCustom => {
                window.open_dialog(cx, move |dialog, _, cx| {
                    let Some(app) = weak.upgrade() else { return dialog };
                    let a = app.read(cx);
                    let input = a.fields.get("sleep_custom").cloned();
                    let w = weak.clone();
                    dialog
                        .title("Sleep Timer")
                        .w(px(360.0))
                        .when_some(input, |d, i| d.child(Input::new(&i)))
                        .child(
                            div().flex().justify_end().pt(px(12.0)).child(
                                div()
                                    .id("sleep-start")
                                    .px(px(14.0))
                                    .h(px(28.0))
                                    .flex()
                                    .items_center()
                                    .rounded(px(1000.0))
                                    .bg(a.palette.key_bg)
                                    .text_color(gpui_kit::white())
                                    .cursor_pointer()
                                    .child("Start")
                                    .on_click(move |_, window, cx| {
                                        let _ = w.update(cx, |this, cx| {
                                            let v: u32 = this.field_value("sleep_custom", cx).parse().unwrap_or(30);
                                            let minutes = state::sleep::clamp_custom(v);
                                            this.sleep.fade_out = this.settings.sleep.fade_out;
                                            this.sleep.start_minutes(now_ms(), minutes);
                                            this.update_settings(cx, |s| s.sleep.custom_minutes = minutes);
                                        });
                                        window.close_dialog(cx);
                                    }),
                            ),
                        )
                });
            }
            DialogRequest::PairExtension(browser) => {
                window.open_dialog(cx, move |dialog, _, cx| {
                    let Some(app) = weak.upgrade() else { return dialog };
                    let p = app.read(cx).palette;
                    let button = |id: &'static str, label: &'static str, primary: bool, allow: bool| {
                        let w = weak.clone();
                        div()
                            .id(id)
                            .px(px(14.0))
                            .h(px(28.0))
                            .flex()
                            .items_center()
                            .rounded(px(1000.0))
                            .when(primary, |d| d.bg(p.key_bg).text_color(gpui_kit::white()))
                            .when(!primary, |d| d.bg(p.quinary).text_color(p.primary))
                            .cursor_pointer()
                            .child(label)
                            .on_click(move |_, window, cx| {
                                let _ = w.update(cx, |this, cx| if allow { this.allow_pairing(cx) } else { this.refuse_pairing(cx) });
                                window.close_dialog(cx);
                            })
                    };
                    dialog
                        .title("Pair the browser extension?")
                        .w(px(420.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(12.0))
                                .child(div().ty(ty::BODY_TALL).text_color(p.secondary).child(format!(
                                    "The Anora extension in {browser} wants to sign Anora in with that browser's YouTube Music and Spotify sessions. Allow it only if you just installed or opened the extension."
                                )))
                                .child(div().flex().justify_end().gap(px(8.0)).child(button("pair-refuse", "Don't Allow", false, false)).child(button("pair-allow", "Allow", true, true))),
                        )
                });
            }
            DialogRequest::Pipeline => {
                window.open_dialog(cx, move |dialog, _, cx| {
                    let Some(app) = weak.upgrade() else { return dialog };
                    let a = app.read(cx);
                    let p = a.palette;
                    let pb = &a.settings.playback;
                    let s = a.stats.clone().unwrap_or_default();
                    // The web AudioPipelineDialog's stages, in signal order.
                    let stages: Vec<(String, String)> = vec![
                        ("Source".into(), if s.source.is_empty() { "—".into() } else { s.source.clone() }),
                        ("Decode".into(), s.summary()),
                        ("Skip silence".into(), if pb.skip_silence { "On (−50 dBFS, 250 ms)".into() } else { "Off".into() }),
                        ("Speed".into(), format!("{:.2}×{}", pb.speed, if pb.keep_pitch { ", pitch kept (WSOLA)" } else { ", resampled" })),
                        ("Normalise".into(), if pb.normalize { s.loudness_db.map(|l| format!("{l:+.1} dB")).unwrap_or_else(|| "On".into()) } else { "Off".into() }),
                        ("Equaliser".into(), if pb.equalizer.enabled { format!("{} (preamp {:+.1} dB)", pb.equalizer.preset.label(), pb.equalizer.preamp_db) } else { "Off".into() }),
                        ("Transition".into(), if pb.automix { format!("Automix, up to {} bars", pb.automix_bars) } else if pb.crossfade_sec > 0.0 { format!("Crossfade {:.0} s", pb.crossfade_sec) } else if pb.gapless { "Gapless".into() } else { "None".into() }),
                        ("Volume".into(), format!("{:.0}%{}", pb.volume * 100.0, if pb.muted { " (muted)" } else { "" })),
                        ("Output".into(), format!("{} · {:.1} kHz", a.snapshot.device, a.snapshot.output_rate as f32 / 1000.0)),
                    ];
                    dialog.title("Audio Pipeline").w(px(480.0)).child(div().flex().flex_col().children(stages.into_iter().enumerate().map(|(i, (k, v))| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .py(px(6.0))
                            .child(div().size(px(20.0)).rounded_full().bg(p.key.opacity(0.15)).flex().items_center().justify_center().text_size(px(10.0)).text_color(p.key).child((i + 1).to_string()))
                            .child(div().w(px(100.0)).ty(ty::BODY_EMPHASIZED).child(k))
                            .child(div().flex_1().ty(ty::BODY).text_color(p.secondary).child(v))
                    })))
                });
            }
        }
    }
}
