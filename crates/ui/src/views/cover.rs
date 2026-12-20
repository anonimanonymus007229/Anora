//! The album cover blown up in the middle of the window (click the art in a
//! collection header). It tilts toward the pointer like a card under a lamp:
//! the corner under the pointer presses in and the opposite one rises.
//!
//! gpui draws images only as upright rectangles, so the tilted cover is drawn
//! as a grid of tiles, each the image clipped to where its patch lands.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::Anora;
use crate::motion::lerp;
use crate::theme::size;

const OPEN_MS: f32 = 380.0;
const CLOSE_MS: f32 = 260.0;
/// The most the cover turns, in radians (about 16°), with the pointer at an edge.
const MAX_TILT: f32 = 0.28;
const GRID: usize = 16;

#[derive(Default)]
pub struct CoverZoom {
    /// Where the header's art was last drawn: the cover flies out from there.
    pub slot: Rc<Cell<Option<Bounds<Pixels>>>>,
    open: Option<Open>,
}

struct Open {
    thumbnail: String,
    from: Option<Bounds<Pixels>>,
    at: Instant,
    closing: Option<Instant>,
    /// Where the cover settles, for hit-testing the pointer.
    rect: Option<Bounds<Pixels>>,
    tilt: (f32, f32),
    target: (f32, f32),
    last: Instant,
}

/// Projects a point of the cover, `(u, v)` in 0..1, turned by `(ax, ay)`.
fn project(u: f32, v: f32, ax: f32, ay: f32, side: f32, c: (f32, f32)) -> (f32, f32) {
    let (x, y) = ((u - 0.5) * side, (v - 0.5) * side);
    let (x1, z1) = (x * ay.cos(), -x * ay.sin());
    let (y2, z2) = (y * ax.cos() - z1 * ax.sin(), y * ax.sin() + z1 * ax.cos());
    let k = side * 2.5 / (side * 2.5 - z2); // perspective, CSS-like
    (c.0 + x1 * k, c.1 + y2 * k)
}

/// The angles for a pointer at `(nx, ny)` across the cover, -1..1 each way.
fn angles(nx: f32, ny: f32) -> (f32, f32) {
    (-ny * MAX_TILT, nx * MAX_TILT)
}

fn paint_tilted(image: &Arc<RenderImage>, b: Bounds<Pixels>, tilt: (f32, f32), radius: f32, window: &mut Window) {
    let side = f32::from(b.size.width);
    let c = (f32::from(b.center().x), f32::from(b.center().y));
    let (ax, ay) = angles(tilt.0, tilt.1);
    if ax.abs() < 1e-4 && ay.abs() < 1e-4 {
        let _ = window.paint_image(b, b, Corners::all(px(radius)), image.clone(), 0, false);
        return;
    }
    let step = 1.0 / GRID as f32;
    for j in 0..GRID {
        for i in 0..GRID {
            let (u0, v0) = (i as f32 * step, j as f32 * step);
            let pts = [(u0, v0), (u0 + step, v0), (u0, v0 + step), (u0 + step, v0 + step)].map(|(u, v)| project(u, v, ax, ay, side, c));
            let (l, r) = pts.iter().fold((f32::MAX, f32::MIN), |(l, r), p| (l.min(p.0), r.max(p.0)));
            let (t, bt) = pts.iter().fold((f32::MAX, f32::MIN), |(t, b), p| (t.min(p.1), b.max(p.1)));
            // Half a pixel over each edge, so no seam shows between tiles.
            let (l, t, r, bt) = (l - 0.5, t - 0.5, r + 0.5, bt + 0.5);
            let clip = Bounds { origin: point(px(l), px(t)), size: size(px(r - l), px(bt - t)) };
            let (w, h) = ((r - l) / step, (bt - t) / step);
            let whole = Bounds { origin: point(px(l - u0 * w), px(t - v0 * h)), size: size(px(w), px(h)) };
            let k = (pts.iter().map(|p| p.0).fold(f32::MIN, f32::max) - pts.iter().map(|p| p.0).fold(f32::MAX, f32::min)) / (step * side);
            let rr = px(radius * k);
            let last = GRID - 1;
            let corners = Corners {
                top_left: if i == 0 && j == 0 { rr } else { px(0.0) },
                top_right: if i == last && j == 0 { rr } else { px(0.0) },
                bottom_left: if i == 0 && j == last { rr } else { px(0.0) },
                bottom_right: if i == last && j == last { rr } else { px(0.0) },
            };
            let _ = window.paint_image(clip, whole, corners, image.clone(), 0, false);
        }
    }
}

impl Anora {
    pub fn open_cover(&mut self, thumbnail: String, cx: &mut Context<Self>) {
        let now = Instant::now();
        self.cover.open = Some(Open { thumbnail, from: self.cover.slot.get(), at: now, closing: None, rect: None, tilt: (0.0, 0.0), target: (0.0, 0.0), last: now });
        cx.notify();
    }

    /// Starts the way back to the header; true if there was a cover to close.
    pub fn close_cover(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(o) = self.cover.open.as_mut() else { return false };
        if o.closing.is_none() {
            o.closing = Some(Instant::now());
            o.target = (0.0, 0.0);
            o.from = self.cover.slot.get().or(o.from);
            cx.notify();
        }
        true
    }

    fn cover_pointer(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(o) = self.cover.open.as_mut() else { return };
        let Some(r) = o.rect.filter(|_| o.closing.is_none()) else { return };
        let half = f32::from(r.size.width) / 2.0;
        let nx = (f32::from(at.x) - f32::from(r.center().x)) / half;
        let ny = (f32::from(at.y) - f32::from(r.center().y)) / half;
        o.target = if nx.abs() <= 1.0 && ny.abs() <= 1.0 { (nx, ny) } else { (0.0, 0.0) };
        cx.notify();
    }

    pub fn render_cover(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let o = self.cover.open.as_ref()?;
        let thumb = o.thumbnail.clone();
        let vp = window.viewport_size();
        let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
        let side = (vw.min(vh) * 0.66).min(720.0);
        let to = Bounds { origin: point(px((vw - side) / 2.0), px((vh - side) / 2.0)), size: size(px(side), px(side)) };

        let big = providers::youtube::artwork::at_pixels(&thumb, 1200);
        let image = self
            .artwork(&big, side, cx)
            .or_else(|| self.artwork(&providers::youtube::artwork::at_pixels(&thumb, 544), 270.0, cx))
            .map(|d| d.image);

        let o = self.cover.open.as_mut()?;
        o.rect = Some(to);
        let now = Instant::now();
        let dt = now.duration_since(o.last).as_secs_f32().min(0.1);
        o.last = now;
        let ease = crate::motion::ease_out_panel();
        let t = match o.closing {
            Some(c) => 1.0 - ease((c.elapsed().as_secs_f32() * 1000.0 / CLOSE_MS).min(1.0)),
            None => ease((o.at.elapsed().as_secs_f32() * 1000.0 / OPEN_MS).min(1.0)),
        };
        if o.closing.is_some() && t <= 0.0 {
            self.cover.open = None;
            cx.notify();
            return None;
        }
        // The tilt follows the pointer with a little lag, as a card on a spring would.
        let k = 1.0 - (-dt * 10.0).exp();
        o.tilt = (lerp(o.tilt.0, o.target.0, k), lerp(o.tilt.1, o.target.1, k));
        let settling = (o.tilt.0 - o.target.0).abs() + (o.tilt.1 - o.target.1).abs() > 0.001;
        if settling || (t > 0.0 && t < 1.0) || o.closing.is_some() {
            window.request_animation_frame();
        }
        let tilt = o.tilt;
        let from = o.from.unwrap_or(Bounds { origin: point(to.origin.x + px(side * 0.3), to.origin.y + px(side * 0.3)), size: size(px(side * 0.4), px(side * 0.4)) });
        let b = Bounds {
            origin: point(px(lerp(f32::from(from.origin.x), f32::from(to.origin.x), t)), px(lerp(f32::from(from.origin.y), f32::from(to.origin.y), t))),
            size: size(px(lerp(f32::from(from.size.width), side, t)), px(lerp(f32::from(from.size.width), side, t))),
        };
        let radius = lerp(size::R_ART_LARGE, 14.0, t);

        Some(
            div()
                .id("cover-zoom")
                .absolute()
                .inset_0()
                .occlude()
                .bg(hsla(0.0, 0.0, 0.0, 0.62 * t))
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| this.cover_pointer(ev.position, cx)))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.close_cover(cx);
                }))
                // Soft shadow under the cover, a little away from the raised side.
                .child(
                    div()
                        .absolute()
                        .left(b.origin.x - px(tilt.0 * 10.0))
                        .top(b.origin.y - px(tilt.1 * 10.0) + px(12.0 * t))
                        .size(b.size.width)
                        .rounded(px(radius))
                        .shadow(vec![BoxShadow { color: hsla(0.0, 0.0, 0.0, 0.5 * t), offset: point(px(0.0), px(18.0)), blur_radius: px(60.0), spread_radius: px(-8.0), inset: false }]),
                )
                .when_some(image, |d, image| {
                    d.child(canvas(|_, _, _| {}, move |_, _, window, _| paint_tilted(&image, b, tilt, radius, window)).absolute().inset_0())
                })
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{angles, project};

    #[test]
    fn bottom_right_presses_in_top_left_rises() {
        let (ax, ay) = angles(1.0, 1.0);
        let c = (0.0, 0.0);
        let flat = |u: f32, v: f32| project(u, v, 0.0, 0.0, 100.0, c);
        let tilted = |u: f32, v: f32| project(u, v, ax, ay, 100.0, c);
        let dist = |p: (f32, f32)| (p.0 * p.0 + p.1 * p.1).sqrt();
        // Nearer corners look bigger: further from the centre than when flat.
        assert!(dist(tilted(0.0, 0.0)) > dist(flat(0.0, 0.0)));
        assert!(dist(tilted(1.0, 1.0)) < dist(flat(1.0, 1.0)));
        assert_eq!(angles(0.0, 0.0), (0.0, 0.0));
    }
}
