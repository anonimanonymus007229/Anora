//! Dragging a song from any list into Up Next while the panel is open: a card
//! follows the pointer, the queue opens a gap where the song would land, and
//! the song slides into it when let go.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::*;
use model::Track;

use crate::app::Sonora;
use state::ui::SidePanel;
use crate::theme::{TypeExt as _, ty};

pub struct SongDrag {
    track: Track,
    start: Point<Pixels>,
    pointer: Point<Pixels>,
    /// Moved far enough to be a drag rather than a click, and since when.
    active: Option<Instant>,
}

/// Where Up Next would take the song, eased open; the gap it left eases shut.
#[derive(Default)]
pub struct QueueGap {
    pub at: Option<usize>,
    prev: Option<usize>,
    changed: Option<Instant>,
}

/// What the Up Next panel measured last frame: each upcoming row (queue index,
/// bounds) and the panel itself.
#[derive(Default)]
pub struct QueueLayout {
    pub rows: Vec<(usize, Bounds<Pixels>)>,
    pub area: Option<Bounds<Pixels>>,
}

pub type QueueLayoutCell = Rc<RefCell<QueueLayout>>;

const GAP_SECS: f32 = 0.18;
/// A queue row's height (see `queue_row`).
pub const ROW_HEIGHT: f32 = 55.0;
/// How far the pointer moves before a press becomes a drag.
const SLOP: f32 = 6.0;
const CARD_W: f32 = 250.0;

impl QueueGap {
    fn progress(&self) -> f32 {
        self.changed.map(|c| (c.elapsed().as_secs_f32() / GAP_SECS).min(1.0)).unwrap_or(1.0)
    }

    /// The gap's height before queue index `i` (`queue.len()` for the end).
    pub fn height_before(&self, i: usize) -> f32 {
        let t = crate::motion::Curve::EaseOut.apply(self.progress());
        let mut h = 0.0;
        if self.at == Some(i) {
            h += ROW_HEIGHT * t;
        }
        if self.prev == Some(i) {
            h += ROW_HEIGHT * (1.0 - t);
        }
        h
    }

    pub fn moving(&self) -> bool {
        self.progress() < 1.0
    }

    fn set(&mut self, at: Option<usize>) {
        if at != self.at {
            self.prev = self.at;
            self.at = at;
            self.changed = Some(Instant::now());
        }
    }

    fn clear(&mut self) {
        *self = Self::default();
    }
}

impl Sonora {
    /// Whether a press on a song row may start a drag into Up Next.
    pub fn can_drag_songs(&self) -> bool {
        self.side_panel == Some(SidePanel::UpNext) || self.full_screen == Some(state::ui::FullScreenPanel::Queue)
    }

    /// A press on a song row: it becomes a drag once the pointer moves.
    pub fn press_song(&mut self, track: Track, at: Point<Pixels>) {
        self.drag_swallow_click = false;
        if self.can_drag_songs() {
            self.song_drag = Some(SongDrag { track, start: at, pointer: at, active: None });
        }
    }

    /// True once if the click that follows a drag should be ignored.
    pub fn take_drag_click(&mut self) -> bool {
        std::mem::take(&mut self.drag_swallow_click)
    }

    fn drop_target(&self, pointer: Point<Pixels>) -> Option<usize> {
        let layout = self.queue_layout.borrow();
        if !layout.area.is_some_and(|a| a.contains(&pointer)) {
            return None;
        }
        // Before the first row whose middle is below the pointer.
        let at = layout.rows.iter().find(|(_, b)| pointer.y < b.center().y).map(|(i, _)| *i);
        Some(at.unwrap_or(self.player.queue.len()))
    }

    fn move_song(&mut self, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(d) = self.song_drag.as_mut() else { return };
        d.pointer = pointer;
        if d.active.is_none() {
            let moved = f32::from((pointer.x - d.start.x).abs()).max(f32::from((pointer.y - d.start.y).abs()));
            if moved < SLOP {
                return;
            }
            d.active = Some(Instant::now());
        }
        let at = self.drop_target(pointer);
        self.queue_gap.set(at);
        cx.notify();
    }

    fn release_song(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.song_drag.take() else { return };
        if d.active.is_none() {
            return; // a click: the row handles it
        }
        self.drag_swallow_click = true;
        if let Some(at) = self.drop_target(d.pointer) {
            let first = self.player.current().is_none();
            let id = self.player.insert_at(at, d.track);
            self.queue_inserted = Some((id, Instant::now()));
            if first {
                if let Some(i) = self.player.queue.iter().position(|e| Some(&e.entry_id) == self.queue_inserted.as_ref().map(|(id, _)| id)) {
                    self.begin(i, true, cx);
                }
            } else {
                self.prepared_next = None;
                self.prepare_next(cx);
            }
        }
        // The new row takes the gap's place, so it doesn't close behind it.
        self.queue_gap.clear();
        cx.notify();
    }

    /// The pointer listeners while a song is held, and the card that follows it.
    pub fn render_song_drag(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.song_drag.as_ref()?;
        let (track, pointer, active) = (d.track.clone(), d.pointer, d.active);
        let app = cx.entity().downgrade();
        let listeners = canvas(|_, _, _| {}, move |_, _, window, _| {
            let mv = app.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = mv.update(cx, |this, cx| this.move_song(ev.position, cx));
                }
            });
            let up = app.clone();
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                    let _ = up.update(cx, |this, cx| this.release_song(cx));
                }
            });
        })
        .absolute()
        .size_0();
        let Some(since) = active else {
            return Some(listeners.into_any_element());
        };
        let p = self.palette;
        let over = self.queue_gap.at.is_some();
        let t = &track;
        let art = crate::views::widgets::artwork(self, t.thumbnail.as_deref(), 36.0, 5.0, false, cx);
        let card = div()
            .absolute()
            // Beside the pointer, on its left when the window has no room to the right.
            .left(if pointer.x + px(CARD_W + 24.0) > window.viewport_size().width { pointer.x - px(CARD_W + 14.0) } else { pointer.x + px(14.0) })
            .top(pointer.y - px(22.0))
            .w(px(CARD_W))
            .h(px(52.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .rounded(px(10.0))
            .bg(p.thick_material)
            .border_1()
            .border_color(if over { p.key } else { p.secondary.opacity(0.25) })
            .shadow(vec![BoxShadow { color: hsla(0.0, 0.0, 0.0, 0.35), offset: point(px(0.0), px(8.0)), blur_radius: px(24.0), spread_radius: px(0.0), inset: false }])
            .child(div().size(px(36.0)).flex_none().child(art))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .flex_1()
                    .child(div().truncate().ty(ty::BODY_EMPHASIZED).text_color(p.primary).child(t.title.clone()))
                    .child(div().truncate().ty(ty::CALLOUT).text_color(if over { p.key } else { p.secondary }).child(if over { "Drop to add to Up Next".to_string() } else { t.artist_line() })),
            )
            // Lifts off the list: fades in and rises a little.
            .with_animation(SharedString::from(format!("song-drag-{:?}", since)), Animation::new(crate::motion::ms(160)), |el, t| {
                let e = crate::motion::Curve::EaseOut.apply(t);
                el.opacity(e).mt(px(6.0 * (1.0 - e)))
            });
        Some(
            div()
                .absolute()
                .inset_0()
                .cursor(CursorStyle::ClosedHand)
                .child(listeners)
                .child(deferred(card).with_priority(3))
                .into_any_element(),
        )
    }
}
