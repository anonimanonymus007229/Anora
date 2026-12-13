//! The full-screen backdrop (web `MeshBackdrop`): its WebGL fragment shader,
//! run on the CPU at a small size and stretched over the window, where the
//! scaling smooths it the way the shader's soft pools already are.
//!
//! The drift is glacial (45–90 s cycles), so a new frame every half second
//! moves less than a pixel; a change of song cross-fades the colours over
//! 1.4 s, as the web's does, drawn every 50 ms.

use std::sync::Arc;
use std::time::Instant;

use gpui_kit::*;

use crate::art::{Trio, Vec3};

const FADE_MS: f32 = 1400.0;
pub const WIDTH: u32 = 160;

pub struct Mesh {
    epoch: Instant,
    from: Trio,
    to: Trio,
    changed: Instant,
    image: Option<Arc<RenderImage>>,
    drawn_at: Option<Instant>,
    size: (u32, u32),
    retired: Vec<Arc<RenderImage>>,
}

impl Default for Mesh {
    fn default() -> Self {
        Self {
            epoch: Instant::now(),
            from: crate::art::FALLBACK_TRIO,
            to: crate::art::FALLBACK_TRIO,
            changed: Instant::now(),
            image: None,
            drawn_at: None,
            size: (0, 0),
            retired: Vec::new(),
        }
    }
}

fn mix3(a: Vec3, b: Vec3, k: f32) -> Vec3 {
    [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, a[2] + (b[2] - a[2]) * k]
}

impl Mesh {
    /// The frame to show for `trio` in a `viewport`-sized window, redrawn when due.
    pub fn frame(&mut self, trio: Trio, viewport: Size<Pixels>, window: &mut Window) -> Option<Arc<RenderImage>> {
        for old in self.retired.drain(..) {
            let _ = window.drop_image(old);
        }
        let now = Instant::now();
        if trio != self.to {
            self.from = self.current_trio(now);
            self.to = trio;
            self.changed = now;
        }
        let (w, h) = (f32::from(viewport.width).max(1.0), f32::from(viewport.height).max(1.0));
        let size = (WIDTH, ((WIDTH as f32 * h / w).round() as u32).clamp(40, 200));
        let fading = now.duration_since(self.changed).as_secs_f32() * 1000.0 < FADE_MS;
        let due = self.drawn_at.map(|d| now.duration_since(d).as_millis() as u64 >= if fading { 50 } else { 500 }).unwrap_or(true);
        if due || size != self.size {
            let colours = self.current_trio(now);
            let t = Instant::now();
            let image = paint(colours, self.epoch.elapsed().as_secs_f32(), size.0, size.1, w / h);
            crate::views::hosts::meter::slow("mesh paint", t.elapsed());
            if let Some(old) = self.image.replace(image) {
                self.retired.push(old);
            }
            self.drawn_at = Some(now);
            self.size = size;
        }
        self.image.clone()
    }

    /// Whether the colours are still crossing over, so frames should keep coming.
    pub fn fading(&self) -> bool {
        self.changed.elapsed().as_secs_f32() * 1000.0 < FADE_MS
    }

    fn current_trio(&self, now: Instant) -> Trio {
        let k = (now.duration_since(self.changed).as_secs_f32() * 1000.0 / FADE_MS).clamp(0.0, 1.0);
        Trio { deep: mix3(self.from.deep, self.to.deep, k), prim: mix3(self.from.prim, self.to.prim, k), acc: mix3(self.from.acc, self.to.acc, k) }
    }
}

/// The web's fragment shader, pixel by pixel.
fn paint(trio: Trio, seconds: f32, width: u32, height: u32, ratio: f32) -> Arc<RenderImage> {
    let t = seconds;
    let angle = -0.26 + 0.14 * (t * 0.022).sin();
    let (rc, rs) = (angle.cos(), angle.sin());
    let orbit = [-0.42 + 0.18 * (t * 0.024).sin(), -0.18 + 0.14 * (t * 0.019).cos(), 0.44 + 0.16 * (t * 0.021).cos(), 0.16 + 0.15 * (t * 0.017).sin()];
    let aspect = ratio.clamp(0.7, 2.0);
    let line = mix3(trio.prim, trio.acc, 0.72);
    let mut buf = image::RgbaImage::new(width, height);
    for (x, y, px) in buf.enumerate_pixels_mut() {
        let u = (x as f32 + 0.5) / width as f32;
        let v = (y as f32 + 0.5) / height as f32;
        let p = [(u - 0.5) * aspect, v - 0.5];
        let d1 = [p[0] - orbit[0], p[1] - orbit[1]];
        let d2 = [p[0] - orbit[2], p[1] - orbit[3]];
        let d3 = [p[0] + orbit[0] * 0.65, p[1] + orbit[1] * 0.65];
        let dot = |d: [f32; 2]| d[0] * d[0] + d[1] * d[1];
        let pool1 = (-dot(d1) * 1.35).exp();
        let pool2 = (-dot(d2) * 1.65).exp();
        let pool3 = (-dot(d3) * 1.15).exp();
        let mut c = trio.deep;
        c = mix3(c, trio.prim, (pool1 * 0.76 + pool3 * 0.32).clamp(0.0, 0.86));
        c = mix3(c, [trio.acc[0] * 0.88, trio.acc[1] * 0.88, trio.acc[2] * 0.88], (pool2 * 0.46).clamp(0.0, 0.56));
        let rp = [rc * p[0] - rs * p[1], rs * p[0] + rc * p[1]];
        let curve = 0.16 * (rp[0] * 1.85 + t * 0.055).sin() + 0.06 * (rp[0] * 1.1 - t * 0.038).cos();
        let dist = rp[1] - curve;
        let halo = (-dist * dist * 6.5).exp();
        let core = (-dist * dist * 20.0).exp();
        c = mix3(c, line, halo * 0.44);
        for i in 0..3 {
            c[i] += line[i] * core * 0.28;
            c[i] = c[i].clamp(0.0, 1.0);
            let s = c[i] * c[i] * (3.0 - 2.0 * c[i]);
            c[i] += (s - c[i]) * 0.22;
        }
        let luma = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        if luma > 0.44 {
            let target = 0.44 + (luma - 0.44) * 0.28;
            for ch in c.iter_mut() {
                *ch *= target / luma;
            }
        }
        let (du, dv) = (u - 0.5, v - 0.5);
        let vig = (1.0 - 0.24 * (du * du + dv * dv) * 2.2).clamp(0.70, 1.0);
        let to8 = |f: f32| ((f * vig).clamp(0.0, 1.0) * 255.0).round() as u8;
        // BGRA, as gpui wants it.
        *px = image::Rgba([to8(c[2]), to8(c[1]), to8(c[0]), 255]);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(buf)]))
}
