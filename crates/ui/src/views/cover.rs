//! The album cover blown up in the middle of the window (click the art in a
//! collection header). It tilts toward the pointer like a card under a lamp:
//! the corner under the pointer presses in and the opposite one rises.
//!
//! gpui draws images only as upright rectangles, so while the cover is tilted
//! it is warped on the CPU into an image of exactly the screen pixels it
//! covers, with smooth edges and rounded corners.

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

#[derive(Default)]
pub struct CoverZoom {
    /// Where the header's art was last drawn: the cover flies out from there.
    pub slot: Rc<Cell<Option<Bounds<Pixels>>>>,
    open: Option<Open>,
    /// The last warped frame and what it was drawn for.
    warped: Option<(WarpKey, Bounds<Pixels>, Arc<RenderImage>)>,
    /// Frames replaced since the last render, freed from the atlas then.
    retired: Vec<Arc<RenderImage>>,
    /// A frame being warped off the UI thread (one at a time).
    busy: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct WarpKey {
    image: ImageId,
    bounds: Bounds<Pixels>,
    tilt: (f32, f32),
    radius: f32,
    scale: f32,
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

/// The 3x3 map from the unit square onto `quad` (corners at (0,0), (1,0), (1,1), (0,1)).
fn square_to_quad(q: [(f32, f32); 4]) -> [[f32; 3]; 3] {
    let [(x0, y0), (x1, y1), (x2, y2), (x3, y3)] = q;
    let (sx, sy) = (x0 - x1 + x2 - x3, y0 - y1 + y2 - y3);
    let (dx1, dx2, dy1, dy2) = (x1 - x2, x3 - x2, y1 - y2, y3 - y2);
    let den = dx1 * dy2 - dx2 * dy1;
    let (g, h) = if den.abs() < 1e-9 { (0.0, 0.0) } else { ((sx * dy2 - dx2 * sy) / den, (dx1 * sy - sx * dy1) / den) };
    [[x1 - x0 + g * x1, x3 - x0 + h * x3, x0], [y1 - y0 + g * y1, y3 - y0 + h * y3, y0], [g, h, 1.0]]
}

/// The inverse map (up to scale, which the divide cancels).
fn adjugate(m: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let c = |r0: usize, r1: usize, c0: usize, c1: usize| m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0];
    [[c(1, 2, 1, 2), -c(0, 2, 1, 2), c(0, 1, 1, 2)], [-c(1, 2, 0, 2), c(0, 2, 0, 2), -c(0, 1, 0, 2)], [c(1, 2, 0, 1), -c(0, 2, 0, 1), c(0, 1, 0, 1)]]
}

fn apply(m: &[[f32; 3]; 3], x: f32, y: f32) -> (f32, f32) {
    let w = m[2][0] * x + m[2][1] * y + m[2][2];
    ((m[0][0] * x + m[0][1] * y + m[0][2]) / w, (m[1][0] * x + m[1][1] * y + m[1][2]) / w)
}

/// `src` (BGRA) drawn onto the quad, as an image of the device pixels in
/// `out` (`scale` per logical px). `radius` rounds the corners, in cover px of a `side`-px cover.
fn warp(src: &RenderImage, quad: [(f32, f32); 4], out: (i32, i32, u32, u32), scale: f32, radius: f32, side: f32) -> Arc<RenderImage> {
    let inv = adjugate(square_to_quad(quad));
    let (sw, sh) = (src.size(0).width.0 as usize, src.size(0).height.0 as usize);
    let bytes = src.as_bytes(0).unwrap_or(&[]);
    let (ox, oy, w, h) = out;
    let mut buf = image::RgbaImage::new(w, h);
    let r = (radius / side).clamp(0.0, 0.5);
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
    let rows_per = (h as usize).div_ceil(threads).max(1);
    // Well inside the cover (more than this in uv), pixels are fully covered.
    let inner = 4.0 * scale.recip() / side;
    let px_at = |x: usize, y: usize| {
        let i = (y * sw + x) * 4;
        bytes.get(i..i + 4).map(|b| [b[0] as f32, b[1] as f32, b[2] as f32, b[3] as f32]).unwrap_or([0.0; 4])
    };
    std::thread::scope(|scope| {
        for (chunk, rows) in buf.chunks_mut(rows_per * w as usize * 4).enumerate() {
            scope.spawn(move || {
                for (k, out_row) in rows.chunks_exact_mut(w as usize * 4).enumerate() {
                    let ly = (oy as f32 + (chunk * rows_per + k) as f32 + 0.5) / scale;
                    // The map is linear along a row before its divide: step it.
                    let lx0 = (ox as f32 + 0.5) / scale;
                    let step = 1.0 / scale;
                    let mut n = [inv[0][0] * lx0 + inv[0][1] * ly + inv[0][2], inv[1][0] * lx0 + inv[1][1] * ly + inv[1][2], inv[2][0] * lx0 + inv[2][1] * ly + inv[2][2]];
                    let dn = [inv[0][0] * step, inv[1][0] * step, inv[2][0] * step];
                    for (x, px) in out_row.chunks_exact_mut(4).enumerate() {
                        let (u, v) = (n[0] / n[2], n[1] / n[2]);
                        n = [n[0] + dn[0], n[1] + dn[1], n[2] + dn[2]];
                        let (qx, qy) = ((u - 0.5).abs() - (0.5 - r), (v - 0.5).abs() - (0.5 - r));
                        let (ex, ey) = (qx.max(0.0), qy.max(0.0));
                        let d = (ex * ex + ey * ey).sqrt() + qx.max(qy).min(0.0) - r;
                        let cover = if d < -inner {
                            1.0
                        } else {
                            // How much of the cover one pixel spans here, for a one-pixel soft edge.
                            let lx = (ox as f32 + x as f32 + 0.5) / scale;
                            let (u1, v1) = apply(&inv, lx + step, ly);
                            let (u2, v2) = apply(&inv, lx, ly + step);
                            let span = (u1 - u).hypot(v1 - v).max((u2 - u).hypot(v2 - v)).max(1e-6);
                            (0.5 - d / span).clamp(0.0, 1.0)
                        };
                        if cover <= 0.0 || bytes.is_empty() {
                            continue;
                        }
                        // Bilinear, clamped to the cover so its edge colour runs to the edge.
                        let fx = (u.clamp(0.0, 1.0) * sw as f32 - 0.5).clamp(0.0, sw as f32 - 1.0);
                        let fy = (v.clamp(0.0, 1.0) * sh as f32 - 0.5).clamp(0.0, sh as f32 - 1.0);
                        let (x0, y0) = (fx as usize, fy as usize);
                        let (x1, y1) = ((x0 + 1).min(sw - 1), (y0 + 1).min(sh - 1));
                        let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
                        let (a, b, c, e) = (px_at(x0, y0), px_at(x1, y0), px_at(x0, y1), px_at(x1, y1));
                        for ch in 0..4 {
                            let top = a[ch] + (b[ch] - a[ch]) * tx;
                            let bottom = c[ch] + (e[ch] - c[ch]) * tx;
                            let value = (top + (bottom - top) * ty) * if ch == 3 { cover } else { 1.0 };
                            px[ch] = (value + 0.5) as u8; // `as` saturates; `round()` is a slow call on Windows
                        }
                    }
                }
            });
        }
    });
    Arc::new(RenderImage::new(vec![image::Frame::new(buf)]))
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
        for old in self.cover.retired.drain(..) {
            let _ = window.drop_image(old);
        }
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
            if let Some((_, _, old)) = self.cover.warped.take() {
                let _ = window.drop_image(old);
            }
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
        // Tilted: the warped frame, redrawn only when something about it changed.
        let (ax, ay) = angles(tilt.0, tilt.1);
        let tilted = ax.abs() > 1e-3 || ay.abs() > 1e-3;
        let warped = match (&image, tilted) {
            (Some(image), true) => {
                let scale = window.scale_factor();
                let key = WarpKey { image: image.id, bounds: b, tilt, radius, scale };
                if !self.cover.busy && self.cover.warped.as_ref().is_none_or(|(k, _, _)| *k != key) {
                    let side = f32::from(b.size.width);
                    let c = (f32::from(b.center().x), f32::from(b.center().y));
                    let quad = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(u, v)| project(u, v, ax, ay, side, c));
                    let (l, r) = quad.iter().fold((f32::MAX, f32::MIN), |(l, r), p| (l.min(p.0), r.max(p.0)));
                    let (t0, b0) = quad.iter().fold((f32::MAX, f32::MIN), |(t, b), p| (t.min(p.1), b.max(p.1)));
                    let (x0, y0) = ((l * scale).floor() as i32 - 1, (t0 * scale).floor() as i32 - 1);
                    let (x1, y1) = ((r * scale).ceil() as i32 + 1, (b0 * scale).ceil() as i32 + 1);
                    let (w, h) = ((x1 - x0).max(1) as u32, (y1 - y0).max(1) as u32);
                    let at = Bounds { origin: point(px(x0 as f32 / scale), px(y0 as f32 / scale)), size: size(px(w as f32 / scale), px(h as f32 / scale)) };
                    // Warped off the UI thread (about 10 ms for a large cover); the last frame shows meanwhile.
                    self.cover.busy = true;
                    let image = image.clone();
                    self.bg(cx, move || warp(&image, quad, (x0, y0, w, h), scale, radius, side), move |this, frame, _| {
                        this.cover.busy = false;
                        if this.cover.open.is_none() {
                            this.cover.retired.push(frame);
                        } else if let Some((_, _, old)) = this.cover.warped.replace((key, at, frame)) {
                            this.cover.retired.push(old);
                        }
                    });
                }
                if self.cover.busy || self.cover.warped.as_ref().is_some_and(|(k, _, _)| *k != key) {
                    window.request_animation_frame();
                }
                self.cover.warped.as_ref().map(|(_, at, frame)| (*at, frame.clone()))
            }
            _ => None,
        };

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
                    d.child(
                        canvas(|_, _, _| {}, move |_, _, window, _| match &warped {
                            Some((at, frame)) => {
                                let _ = window.paint_image(*at, *at, Corners::default(), frame.clone(), 0, false);
                            }
                            None => {
                                let _ = window.paint_image(b, b, Corners::all(px(radius)), image.clone(), 0, false);
                            }
                        })
                        .absolute()
                        .inset_0(),
                    )
                })
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{adjugate, angles, apply, project, square_to_quad};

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

    #[test]
    fn warp_map_round_trips() {
        let (ax, ay) = angles(0.9, -0.7);
        let quad = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(u, v)| project(u, v, ax, ay, 500.0, (300.0, 300.0)));
        let m = square_to_quad(quad);
        let inv = adjugate(m);
        for (u, v) in [(0.0, 0.0), (1.0, 1.0), (0.25, 0.8), (0.5, 0.5)] {
            // The map is the projection (a plane seen in perspective is a homography)…
            let (x, y) = apply(&m, u, v);
            let (px, py) = project(u, v, ax, ay, 500.0, (300.0, 300.0));
            assert!((x - px).abs() < 0.05 && (y - py).abs() < 0.05, "{u},{v}: {x},{y} vs {px},{py}");
            // …and the inverse brings a screen point back to the cover.
            let (u2, v2) = apply(&inv, x, y);
            assert!((u - u2).abs() < 1e-3 && (v - v2).abs() < 1e-3);
        }
    }
}
