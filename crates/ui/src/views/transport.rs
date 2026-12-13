//! The web's animated transport glyphs (`components/icons/Transport.tsx`):
//! the play/pause morph, the skip "conveyor belt", shuffle's strands drawing
//! in, repeat's spin and badge pop, and the pill loader's wave. Each draws
//! the web's own SVG parts, moved by its keyframes and spring curves.
//!
//! gpui can move, scale, rotate and fade an SVG but not blur it or trim its
//! stroke, so the morph's 4px blur is left out and shuffle's stroke drawing
//! becomes a left-to-right reveal of the same strand.

use std::time::Duration;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::assets::web_icon;
use crate::motion::{Curve, lerp, ms, segment};

/// The transport viewBox, `2 0 28 28`.
const VB_X: f32 = 2.0;
const VB: f32 = 28.0;

/// Pulse counters: each bump replays that glyph's animation, as the web's
/// `pulse` props do. Zero draws the plain glyph.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pulses {
    pub prev: u32,
    pub next: u32,
    pub shuffle: u32,
    pub repeat: u32,
    /// Bumped whenever playing flips, so the morph plays once per flip.
    pub play: u32,
    pub was_playing: bool,
}

/// One part's transform at a point, in viewBox units, about `origin`
/// (CSS `transform-origin`), then mapped to the element at `px_size`.
#[derive(Clone, Copy)]
struct Part {
    tx: f32,
    ty: f32,
    scale: f32,
    rotate_deg: f32,
    alpha: f32,
    /// The scale/rotation origin, in viewBox units.
    origin: (f32, f32),
    mirror: bool,
}

impl Part {
    fn rest() -> Self {
        Self { tx: 0.0, ty: 0.0, scale: 1.0, rotate_deg: 0.0, alpha: 1.0, origin: (VB_X + VB / 2.0, VB / 2.0), mirror: false }
    }

    fn transformation(self, px_size: f32) -> Transformation {
        let k = px_size / VB;
        // gpui applies scale and rotation about the element's centre; move
        // the result so they happen about `origin` instead.
        let c = (VB_X + VB / 2.0, VB / 2.0);
        let (ox, oy) = ((self.origin.0 - c.0) * k, (self.origin.1 - c.1) * k);
        let (sin, cos) = self.rotate_deg.to_radians().sin_cos();
        // origin + R·S·(p − origin) = centre + [o − R·S·o] + R·S·(p − centre)
        let (rsx, rsy) = (cos * self.scale * ox - sin * self.scale * oy, sin * self.scale * ox + cos * self.scale * oy);
        let mut tx = ox - rsx + self.tx * k;
        let ty = oy - rsy + self.ty * k;
        let mut sx = self.scale;
        if self.mirror {
            // The backward glyph is the forward one flipped about its centre.
            tx = -tx;
            sx = -sx;
        }
        Transformation::scale(size(sx, self.scale))
            .with_translation(point(px(tx), px(ty)))
            .with_rotation(radians(if self.mirror { -self.rotate_deg.to_radians() } else { self.rotate_deg.to_radians() }))
            .with_alpha(self.alpha)
    }
}

fn layer(name: &str, px_size: f32, color: Hsla) -> Svg {
    svg().path(web_icon(name)).size(px(px_size)).absolute().top_0().left_0().text_color(color)
}

fn frame(px_size: f32) -> Div {
    div().relative().size(px(px_size)).flex_none()
}

/// Play/pause (web `PlayPauseIcon`): both glyphs stacked, the hidden one at
/// half scale and transparent, crossing over 340ms on the soft spring.
pub fn play_pause(id: &str, playing: bool, pulse: u32, px_size: f32, color: Hsla) -> AnyElement {
    let draw = move |t: f32| {
        // t runs 0 → 1 from the previous state to this one.
        let shown = Curve::Soft.apply(t);
        let (play_v, pause_v) = if playing { (1.0 - shown, shown) } else { (shown, 1.0 - shown) };
        let style = |v: f32| Part { scale: lerp(0.5, 1.0, v), alpha: v.clamp(0.0, 1.0), ..Part::rest() };
        frame(px_size)
            .child(layer("t-play", px_size, color).with_transformation(style(play_v).transformation(px_size)))
            .child(layer("t-pause", px_size, color).with_transformation(style(pause_v).transformation(px_size)))
    };
    if pulse == 0 {
        return draw(1.0).into_any_element();
    }
    draw(0.0)
        .with_animation(SharedString::from(format!("{id}-pp-{pulse}")), Animation::new(ms(340)), move |_, t| draw(t))
        .into_any_element()
}

/// Next/previous (web `ForwardIcon`/`BackwardIcon`): a new triangle grows in
/// on the left, the left one slides into the right one's place, and the
/// right one slides on, shrinking away.
pub fn skip(id: &str, backward: bool, pulse: u32, px_size: f32, color: Hsla) -> AnyElement {
    if pulse == 0 {
        return svg()
            .path(web_icon(if backward { "t-backward" } else { "t-forward" }))
            .size(px(px_size))
            .flex_none()
            .text_color(color)
            .into_any_element();
    }
    const STEP: f32 = 11.795;
    // The left triangle's fill box (t-forward-triangle), its centre the origin for scaling.
    const LEFT_CENTRE: (f32, f32) = (11.12, 14.0);
    let total = ms(520);
    let draw = move |t: f32| {
        let mirror = backward;
        let incoming = {
            let v = Curve::Soft.apply(segment(t, total, Duration::ZERO, ms(520)));
            Part { tx: lerp(-6.0, 0.0, v), scale: lerp(0.2, 1.0, v), alpha: v.clamp(0.0, 1.0), origin: LEFT_CENTRE, mirror, ..Part::rest() }
        };
        let middle = {
            let v = Curve::Soft.apply(segment(t, total, Duration::ZERO, ms(520)));
            Part { tx: lerp(0.0, STEP, v), mirror, ..Part::rest() }
        };
        let outgoing = {
            let v = Curve::EaseOut.apply(segment(t, total, Duration::ZERO, ms(420)));
            // Scaled about its own centre, one step to the right of the left one's.
            Part {
                tx: lerp(STEP, 18.0, v),
                scale: lerp(1.0, 0.2, v),
                alpha: 1.0 - v,
                origin: (LEFT_CENTRE.0, LEFT_CENTRE.1),
                mirror,
                ..Part::rest()
            }
        };
        frame(px_size)
            .child(layer("t-forward-triangle", px_size, color).with_transformation(incoming.transformation(px_size)))
            .child(layer("t-forward-triangle", px_size, color).with_transformation(middle.transformation(px_size)))
            .child(layer("t-forward-triangle", px_size, color).with_transformation(outgoing.transformation(px_size)))
    };
    draw(0.0)
        .with_animation(SharedString::from(format!("{id}-skip-{pulse}")), Animation::new(total), move |_, t| draw(t))
        .into_any_element()
}

/// Shuffle (web `ShuffleIcon`): the two strands draw in, the second 90ms
/// behind, then each arrowhead springs out from its left edge.
pub fn shuffle(id: &str, pulse: u32, px_size: f32, color: Hsla) -> AnyElement {
    if pulse == 0 {
        return svg().path(web_icon("t-shuffle")).size(px(px_size)).flex_none().text_color(color).into_any_element();
    }
    let total = ms(290 + 420);
    let k = px_size / VB;
    // Strands span x 8.85 → 20.8 (plus their round caps).
    let (strand_from, strand_to) = ((8.85 - 0.84 - VB_X) * k, (20.8 + 0.84 - VB_X) * k);
    let draw = move |t: f32| {
        let strand = |delay: u64, name: &'static str| {
            let v = Curve::Panel.apply(segment(t, total, ms(delay), ms(480)));
            let w = strand_from + (strand_to - strand_from) * v;
            div()
                .absolute()
                .top_0()
                .left_0()
                .h(px(px_size))
                .w(px(w.max(0.0)))
                .overflow_hidden()
                .child(layer(name, px_size, color))
        };
        let head = |delay: u64, name: &'static str, centre_y: f32| {
            let v = Curve::Hero.apply(segment(t, total, ms(delay), ms(420)));
            let part = Part {
                tx: lerp(-3.0, 0.0, v),
                scale: lerp(0.45, 1.0, v),
                alpha: segment(t, total, ms(delay), ms(420)).min(1.0) * v.clamp(0.0, 1.0).max(0.0),
                origin: (20.094, centre_y),
                ..Part::rest()
            };
            layer(name, px_size, color).with_transformation(part.transformation(px_size))
        };
        frame(px_size)
            .child(strand(0, "t-shuffle-strand-top"))
            .child(strand(90, "t-shuffle-strand-bottom"))
            .child(head(200, "t-shuffle-head-bottom", 17.7))
            .child(head(290, "t-shuffle-head-top", 10.55))
    };
    draw(0.0)
        .with_animation(SharedString::from(format!("{id}-shuffle-{pulse}")), Animation::new(total), move |_, t| draw(t))
        .into_any_element()
}

/// Repeat / repeat one (web `RepeatIcon`, `RepeatOneIcon`): the arrows spin
/// half a turn into place about (16.14, 13.94); the "1" pops in after.
pub fn repeat(id: &str, one: bool, pulse: u32, px_size: f32, color: Hsla) -> AnyElement {
    if pulse == 0 {
        return svg().path(web_icon(if one { "t-repeat-one" } else { "t-repeat" })).size(px(px_size)).flex_none().text_color(color).into_any_element();
    }
    let total = if one { ms(650) } else { ms(580) };
    let draw = move |t: f32| {
        let spin = Curve::Hero.apply(segment(t, total, Duration::ZERO, ms(580)));
        let arrows = Part { rotate_deg: lerp(-180.0, 0.0, spin), origin: (16.14, 13.94), ..Part::rest() };
        let arrows_name = if one { "t-repeat-one-arrows" } else { "t-repeat" };
        frame(px_size)
            .child(layer(arrows_name, px_size, color).with_transformation(arrows.transformation(px_size)))
            .when(one, |d| {
                let raw = segment(t, total, ms(150), ms(500));
                let v = Curve::Hero.apply(raw);
                let badge = Part { scale: lerp(0.2, 1.0, v), alpha: raw.min(1.0), origin: (22.2, 9.95), ..Part::rest() };
                d.child(layer("t-repeat-one-badge", px_size, color).with_transformation(badge.transformation(px_size)))
            })
    };
    draw(0.0)
        .with_animation(SharedString::from(format!("{id}-repeat-{pulse}")), Animation::new(total), move |_, t| draw(t))
        .into_any_element()
}

/// The volume glyph for a level (web `VolumeIcon`): muted at 0, low below
/// half, full from half up.
pub fn volume_icon(level: f32, px_size: f32, color: Hsla) -> Svg {
    let name = if level <= 0.0 {
        "t-volume-muted"
    } else if level < 0.5 {
        "t-volume-low"
    } else {
        "t-volume"
    };
    svg().path(web_icon(name)).size(px(px_size)).flex_none().text_color(color)
}

/// The pill loader (web `PillLoader`): three bars, 18% wide with 18% gaps,
/// waving in height and opacity, each 160ms behind the last.
pub fn pill_loader(id: &str, px_size: f32, color: Hsla) -> AnyElement {
    let bar_w = px_size * 0.18;
    let bar_h = px_size * 0.78;
    let draw = move |t: f32| {
        div().size(px(px_size)).flex().flex_none().items_center().justify_center().gap(px(bar_w)).children((0..3).map(|i| {
            // pill-wave: 0.96s; 0%/100% scaleY .38, opacity .42; 50% scaleY 1, opacity 1.
            let phase = (t - i as f32 * 160.0 / 960.0).rem_euclid(1.0);
            let wave = Curve::Ease.apply(if phase < 0.5 { phase * 2.0 } else { (1.0 - phase) * 2.0 });
            let h = bar_h * lerp(0.38, 1.0, wave);
            div().w(px(bar_w)).h(px(h)).rounded(px(bar_w)).bg(color).opacity(lerp(0.42, 1.0, wave))
        }))
    };
    draw(0.0).with_animation(SharedString::from(format!("{id}-loader")), Animation::new(ms(960)).repeat(), move |_, t| draw(t)).into_any_element()
}
