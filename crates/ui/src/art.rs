//! Artwork: fetched off the UI thread, decoded once, cached, with the colours
//! the web build derives from it — the page tint (`lib/artworkColor.ts`) and
//! the full-screen backdrop trio (`lib/meshPalette.ts`), ported exactly.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::*;

pub type Vec3 = [f32; 3];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trio {
    pub deep: Vec3,
    pub prim: Vec3,
    pub acc: Vec3,
}

pub const FALLBACK_TRIO: Trio = Trio { deep: [0.07, 0.07, 0.085], prim: [0.16, 0.16, 0.19], acc: [0.28, 0.28, 0.33] };

#[derive(Clone)]
pub struct Decoded {
    pub image: Arc<RenderImage>,
    /// The Glassy full-screen backdrop: the cover blurred (52px at full size) and saturated 1.22×.
    pub blurred: Arc<RenderImage>,
    /// `artworkColor.ts`: the tint behind album/playlist headers, and whether it is dark.
    pub tint: Vec3,
    pub tint_is_dark: bool,
    pub trio: Trio,
}

enum Slot {
    Loading,
    Ready(Decoded, usize),
    Failed,
}

/// Decoded artwork, kept within a byte budget: the images used longest ago
/// go first (and leave the GPU's atlas with them, see `Sonora::artwork`).
#[derive(Default)]
pub struct ArtCache {
    slots: HashMap<String, (Slot, std::time::Instant)>,
    bytes: usize,
}

/// Decoded pixels kept (each also has a copy in the GPU atlas).
const BUDGET_BYTES: usize = 40 << 20;
/// What was drawn this recently stays, budget or not (it would only come back).
const IN_USE: std::time::Duration = std::time::Duration::from_secs(2);

/// The decode size for something drawn `px` wide: a few steps, so one image
/// isn't kept at many sizes.
pub fn size_step(px: u32) -> u32 {
    [64, 128, 192, 256, 384, 512, 768, 1024, 1600, 2400].into_iter().find(|s| *s >= px).unwrap_or(2400)
}

impl ArtCache {
    pub fn key(url: &str, max_px: u32) -> String {
        format!("{url}#{max_px}")
    }

    pub fn get(&mut self, key: &str) -> Option<Decoded> {
        match self.slots.get_mut(key) {
            Some((Slot::Ready(d, _), used)) => {
                *used = std::time::Instant::now();
                Some(d.clone())
            }
            _ => None,
        }
    }

    /// True if the caller should start a fetch for `key`.
    pub fn claim(&mut self, key: &str) -> bool {
        if self.slots.contains_key(key) {
            return false;
        }
        self.slots.insert(key.to_string(), (Slot::Loading, std::time::Instant::now()));
        true
    }

    /// Stores a result; returns the images evicted to stay in budget, for the
    /// caller to drop from the GPU.
    pub fn finish(&mut self, key: &str, result: Option<Decoded>) -> Vec<Arc<RenderImage>> {
        if let Some((slot, used)) = self.slots.get_mut(key) {
            *used = std::time::Instant::now();
            *slot = match result {
                Some(d) => {
                    let size = d.bytes();
                    self.bytes += size;
                    Slot::Ready(d, size)
                }
                None => Slot::Failed,
            };
        }
        let dropped = self.evict();
        log::debug!("artwork: {} images, {:.1} MB decoded", self.slots.values().filter(|(s, _)| matches!(s, Slot::Ready(..))).count(), self.bytes as f64 / (1 << 20) as f64);
        dropped
    }

    fn evict(&mut self) -> Vec<Arc<RenderImage>> {
        let mut dropped = Vec::new();
        while self.bytes > BUDGET_BYTES {
            let oldest = self
                .slots
                .iter()
                .filter(|(_, (slot, used))| matches!(slot, Slot::Ready(..)) && used.elapsed() > IN_USE)
                .min_by_key(|(_, (_, used))| *used)
                .map(|(k, _)| k.clone());
            let Some(k) = oldest else { break };
            if let Some((Slot::Ready(d, size), _)) = self.slots.remove(&k) {
                self.bytes -= size;
                dropped.push(d.image);
                dropped.push(d.blurred);
            }
        }
        // Failed lookups are cheap; keep the map from growing without end.
        if self.slots.len() > 2000 {
            self.slots.retain(|_, (slot, _)| !matches!(slot, Slot::Failed));
        }
        dropped
    }
}

impl Decoded {
    /// Decoded pixel bytes held (both images).
    pub fn bytes(&self) -> usize {
        let px = |i: &RenderImage| {
            let s = i.size(0);
            s.width.0 as usize * s.height.0 as usize * 4
        };
        px(&self.image) + px(&self.blurred)
    }
}

/// Fetches and decodes on the calling (background) thread.
pub fn load(url: &str, max_px: u32) -> Option<Decoded> {
    let bytes = if let Some(path) = url.strip_prefix("file://") {
        std::fs::read(path).ok()?
    } else if std::path::Path::new(url).is_absolute() {
        std::fs::read(url).ok()?
    } else {
        providers::http::get_bytes(url, 16 << 20).ok()?
    };
    decode(&bytes, max_px)
}

/// Decodes, no larger than `max_px` on its longer side: a YouTube video
/// thumbnail comes at 1280×720 whatever size it's drawn, an embedded cover
/// often at 3000×3000.
pub fn decode(bytes: &[u8], max_px: u32) -> Option<Decoded> {
    let mut img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    if w.max(h) > max_px {
        let k = max_px as f32 / w.max(h) as f32;
        let (nw, nh) = (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1));
        img = image::imageops::resize(&img, nw, nh, image::imageops::FilterType::CatmullRom);
    }
    let small = image::imageops::resize(&img, 8, 8, image::imageops::FilterType::Triangle);
    let (tint, tint_is_dark) = artwork_color(small.as_raw());
    let cells = image::imageops::resize(&img, 4, 4, image::imageops::FilterType::Triangle);
    let trio = trio_from_pixels(cells.as_raw());
    let mut soft = image::imageops::blur(&image::imageops::resize(&img, 48, 48, image::imageops::FilterType::Triangle), 2.6);
    for px in soft.pixels_mut() {
        let [r, g, b, a] = px.0.map(|c| c as f32 / 255.0);
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let sat = |c: f32| ((luma + (c - luma) * 1.22).clamp(0.0, 1.0) * 255.0) as u8;
        px.0 = [sat(b), sat(g), sat(r), (a * 255.0) as u8];
    }
    let blurred = Arc::new(RenderImage::new(vec![image::Frame::new(soft)]));
    let mut bgra = img;
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let frame = image::Frame::new(bgra);
    Some(Decoded { image: Arc::new(RenderImage::new(vec![frame])), blurred, tint, tint_is_dark, trio })
}

/// `artworkColor.ts`: the 8×8 average, darkened for a header backdrop.
pub fn artwork_color(rgba: &[u8]) -> (Vec3, bool) {
    let (mut r, mut g, mut b, mut n) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for px in rgba.chunks_exact(4) {
        r += px[0] as f32;
        g += px[1] as f32;
        b += px[2] as f32;
        n += 1.0;
    }
    if n == 0.0 {
        return ([0.12, 0.12, 0.12], true);
    }
    let (r, g, b) = (r / n, g / n, b / n);
    let lum = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0;
    let dark = lum < 0.6;
    let k = (0.55 / lum.max(0.05)).min(1.0) * 0.6;
    let ch = |v: f32| (v * k).min(90.0) / 255.0;
    ([ch(r), ch(g), ch(b)], dark)
}

fn clamp(v: f32, lo: f32, hi: f32) -> f32 {
    v.max(lo).min(hi)
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> Vec3 {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-4 {
        return [0.0, 0.0, l];
    }
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        ((g - b) / d + if g < b { 6.0 } else { 0.0 }) / 6.0
    } else if max == g {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    [h, s, l]
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> Vec3 {
    if s <= 1e-4 {
        return [l, l, l];
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue = |t: f32| {
        let x = if t < 0.0 { t + 1.0 } else if t > 1.0 { t - 1.0 } else { t };
        if x < 1.0 / 6.0 {
            p + (q - p) * 6.0 * x
        } else if x < 0.5 {
            q
        } else if x < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - x) * 6.0
        } else {
            p
        }
    };
    [clamp(hue(h + 1.0 / 3.0), 0.0, 1.0), clamp(hue(h), 0.0, 1.0), clamp(hue(h - 1.0 / 3.0), 0.0, 1.0)]
}

fn shape_hsl(h: f32, s: f32, target: f32) -> Vec3 {
    let mut l = target;
    let mut rgb = hsl_to_rgb(h, s, l);
    let y = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    if y > 1e-4 {
        l = clamp(l + (target - y) * 0.75, 0.05, 0.72);
        rgb = hsl_to_rgb(h, s, l);
    }
    rgb
}

/// `meshPalette.ts` `trioFromPixels`, line for line.
pub fn trio_from_pixels(data: &[u8]) -> Trio {
    const BINS: usize = 12;
    let mut bins = [(0.0f32, 0.0f32, 0.0f32, 0.0f32); BINS];
    let (mut sr, mut sg, mut sb, mut sl, mut ss, mut count) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for px in data.chunks_exact(4) {
        let (r, g, b) = (px[0] as f32 / 255.0, px[1] as f32 / 255.0, px[2] as f32 / 255.0);
        let [h, s, l] = rgb_to_hsl(r, g, b);
        sr += r;
        sg += g;
        sb += b;
        sl += l;
        ss += s;
        count += 1.0;
        let w = s * s * (std::f32::consts::PI * l).sin();
        if w > 0.008 {
            let bin = &mut bins[((h * BINS as f32).floor() as usize) % BINS];
            bin.0 += w;
            bin.1 += r * w;
            bin.2 += g * w;
            bin.3 += b * w;
        }
    }
    if count == 0.0 {
        return FALLBACK_TRIO;
    }
    let avg_l = sl / count;
    let avg_s = ss / count;
    let best_idx = (1..BINS).fold(0, |best, i| if bins[i].0 > bins[best].0 { i } else { best });
    let best = bins[best_idx];
    if best.0 / count < 0.012 || avg_s < 0.08 {
        let [nh, ns, _] = rgb_to_hsl(sr / count, sg / count, sb / count);
        let s = ns.min(0.07);
        let k = if avg_l < 0.18 { 0.78 } else { 1.0 };
        return Trio { deep: hsl_to_rgb(nh, s, 0.08 * k), prim: hsl_to_rgb(nh, s, 0.17 * k), acc: hsl_to_rgb(nh, s, 0.3 * k) };
    }
    let [ph, ps, pl] = rgb_to_hsl(best.1 / best.0, best.2 / best.0, best.3 / best.0);
    let mut second: Option<usize> = None;
    for i in 0..BINS {
        let d = (i as i32 - best_idx as i32).unsigned_abs() as usize;
        let dist = d.min(BINS - d);
        if dist < 2 {
            continue;
        }
        if bins[i].0 >= best.0 * 0.25 && second.is_none_or(|j| bins[i].0 > bins[j].0) {
            second = Some(i);
        }
    }
    let [ah, as_, al] = match second {
        Some(i) => rgb_to_hsl(bins[i].1 / bins[i].0, bins[i].2 / bins[i].0, bins[i].3 / bins[i].0),
        None => [(ph + 0.06) % 1.0, ps, pl],
    };
    let dark_scale = if avg_l < 0.18 { 0.72 + (avg_l / 0.18) * 0.28 } else { 1.0 };
    Trio {
        deep: shape_hsl(ph, clamp(ps * 0.85, 0.24, 0.58), clamp(0.08 + pl * 0.05, 0.07, 0.12) * dark_scale),
        prim: shape_hsl(ph, clamp(ps * 1.12, 0.42, 0.76), clamp(0.18 + pl * 0.1, 0.17, 0.27) * dark_scale),
        acc: shape_hsl(ah, clamp(as_ * 1.18, 0.48, 0.84), clamp(0.28 + al * 0.12, 0.28, 0.4) * dark_scale),
    }
}

pub fn color(v: Vec3) -> Hsla {
    Rgba { r: v[0], g: v[1], b: v[2], a: 1.0 }.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn grey_art_gives_neutral_trio() {
        let px: Vec<u8> = (0..16).flat_map(|_| [128u8, 128, 128, 255]).collect();
        let t = trio_from_pixels(&px);
        assert!((t.deep[0] - t.deep[2]).abs() < 0.01);
        assert!(t.deep[0] < t.prim[0] && t.prim[0] < t.acc[0]);
    }

    #[::core::prelude::v1::test]
    fn red_art_gives_red_trio() {
        let px: Vec<u8> = (0..16).flat_map(|_| [200u8, 30, 40, 255]).collect();
        let t = trio_from_pixels(&px);
        assert!(t.prim[0] > t.prim[1] && t.prim[0] > t.prim[2]);
    }

    #[::core::prelude::v1::test]
    fn tint_darkens_bright_art() {
        let px: Vec<u8> = (0..64).flat_map(|_| [250u8, 250, 250, 255]).collect();
        let (c, dark) = artwork_color(&px);
        assert!(!dark);
        assert!(c[0] <= 90.0 / 255.0 + 1e-6);
    }
}
