//! The web app's motion vocabulary (styles/tokens.css, styles/global.css):
//! its spring curves, sampled exactly as CSS `linear()` easings, the CSS
//! keyword and cubic-bézier curves, and the keyframes the views play.

use std::time::Duration;

/// `--spring-hero`: the full-screen player, repeat and shuffle heads.
pub const SPRING_HERO: &[f32] = &[
    0.0, 0.0111, 0.0407, 0.0844, 0.1382, 0.1988, 0.2634, 0.3297, 0.3961, 0.4611, 0.5236, 0.5828, 0.6381, 0.6893, 0.7361,
    0.7785, 0.8165, 0.8502, 0.8799, 0.9057, 0.928, 0.9471, 0.9632, 0.9766, 0.9877, 0.9966, 1.0037, 1.0092, 1.0133,
    1.0162, 1.0182, 1.0194, 1.0199, 1.0199, 1.0194, 1.0186, 1.0177, 1.0165, 1.0152, 1.0139, 1.0126, 1.0113, 1.01,
    1.0088, 1.0077, 1.0066, 1.0056, 1.0048, 1.004, 1.0033, 1.0026, 1.0021, 1.0016, 1.0012, 1.0009, 1.0006, 1.0003,
    1.0001, 1.0, 0.9999, 1.0,
];

/// `--spring-soft`: menus, switches, the play/pause morph, skip belts.
pub const SPRING_SOFT: &[f32] = &[
    0.0, 0.0085, 0.0314, 0.0656, 0.108, 0.1564, 0.2088, 0.2634, 0.319, 0.3744, 0.4287, 0.4814, 0.5318, 0.5796, 0.6246,
    0.6666, 0.7054, 0.7412, 0.774, 0.8038, 0.8307, 0.8549, 0.8766, 0.8959, 0.9129, 0.928, 0.9411, 0.9525, 0.9624,
    0.9709, 0.9782, 0.9843, 0.9894, 0.9937, 0.9972, 1.0, 1.0023, 1.004, 1.0054, 1.0064, 1.007, 1.0075, 1.0077, 1.0077,
    1.0076, 1.0074, 1.0072, 1.0068, 1.0064, 1.006, 1.0056, 1.0052, 1.0047, 1.0043, 1.0039, 1.0035, 1.0032, 1.0028,
    1.0025, 1.0022, 1.0,
];

/// `--spring-close`: closing the full-screen player.
pub const SPRING_CLOSE: &[f32] = &[
    0.0, 0.0092, 0.0338, 0.0697, 0.1139, 0.1635, 0.2165, 0.2712, 0.3261, 0.3804, 0.4331, 0.4837, 0.5319, 0.5772, 0.6196,
    0.659, 0.6953, 0.7287, 0.7592, 0.787, 0.8121, 0.8348, 0.8552, 0.8735, 0.8898, 0.9043, 0.9172, 0.9285, 0.9386,
    0.9474, 0.9551, 0.9618, 0.9677, 0.9728, 0.9772, 0.981, 0.9842, 0.987, 0.9894, 0.9914, 0.9931, 0.9946, 0.9958,
    0.9968, 0.9976, 0.9983, 0.9988, 0.9993, 0.9996, 0.9999, 1.0001, 1.0003, 1.0004, 1.0005, 1.0006, 1.0006, 1.0006,
    1.0006, 1.0006, 1.0006, 1.0,
];

/// A CSS `linear()` easing: evenly spaced samples, joined by straight lines.
pub fn sampled(samples: &'static [f32]) -> impl Fn(f32) -> f32 + Clone + 'static {
    move |t| {
        let t = t.clamp(0.0, 1.0);
        let last = samples.len() - 1;
        let at = t * last as f32;
        let i = (at.floor() as usize).min(last.saturating_sub(1));
        let f = at - i as f32;
        samples[i] + (samples[i + 1] - samples[i]) * f
    }
}

/// A CSS `cubic-bezier(x1, y1, x2, y2)` easing.
pub fn bezier(x1: f32, y1: f32, x2: f32, y2: f32) -> impl Fn(f32) -> f32 + Clone + 'static {
    move |x| {
        let x = x.clamp(0.0, 1.0);
        let curve = |t: f32, a: f32, b: f32| {
            let u = 1.0 - t;
            3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
        };
        let slope = |t: f32, a: f32, b: f32| {
            let u = 1.0 - t;
            3.0 * u * u * a + 6.0 * u * t * (b - a) + 3.0 * t * t * (1.0 - b)
        };
        // Newton first, bisection when the slope flattens out.
        let mut t = x;
        for _ in 0..8 {
            let err = curve(t, x1, x2) - x;
            if err.abs() < 1e-5 {
                return curve(t, y1, y2);
            }
            let d = slope(t, x1, x2);
            if d.abs() < 1e-6 {
                break;
            }
            t = (t - err / d).clamp(0.0, 1.0);
        }
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        t = x;
        for _ in 0..30 {
            let v = curve(t, x1, x2);
            if (v - x).abs() < 1e-5 {
                break;
            }
            if v < x {
                lo = t;
            } else {
                hi = t;
            }
            t = (lo + hi) / 2.0;
        }
        curve(t, y1, y2)
    }
}

pub fn ease() -> impl Fn(f32) -> f32 + Clone {
    bezier(0.25, 0.1, 0.25, 1.0)
}
pub fn ease_out() -> impl Fn(f32) -> f32 + Clone {
    bezier(0.0, 0.0, 0.58, 1.0)
}
/// `--ease-out-panel`.
pub fn ease_out_panel() -> impl Fn(f32) -> f32 + Clone {
    bezier(0.215, 0.61, 0.355, 1.0)
}
/// am-lyrics' line glide, `cubic-bezier(.41,0,.12,.99)`.
pub fn lyric_glide() -> impl Fn(f32) -> f32 + Clone {
    bezier(0.41, 0.0, 0.12, 0.99)
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// A keyframe's progress `t` in [0, 1] for something `delay` into a run of
/// `total`, lasting `duration` (CSS `animation-delay` with `both` fill).
pub fn segment(t: f32, total: Duration, delay: Duration, duration: Duration) -> f32 {
    let at = t * total.as_secs_f32();
    ((at - delay.as_secs_f32()) / duration.as_secs_f32()).clamp(0.0, 1.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    Ease,
    EaseOut,
    Panel,
    Soft,
    Hero,
}

impl Curve {
    pub fn apply(self, t: f32) -> f32 {
        match self {
            Curve::Ease => ease()(t),
            Curve::EaseOut => ease_out()(t),
            Curve::Panel => ease_out_panel()(t),
            Curve::Soft => sampled(SPRING_SOFT)(t),
            Curve::Hero => sampled(SPRING_HERO)(t),
        }
    }
}

pub fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn curves_start_and_end_in_place() {
        for f in [sampled(SPRING_SOFT), sampled(SPRING_HERO)] {
            assert_eq!(f(0.0), 0.0);
            assert!((f(1.0) - 1.0).abs() < 1e-6);
        }
        let e = ease_out_panel();
        assert!(e(0.0).abs() < 1e-4 && (e(1.0) - 1.0).abs() < 1e-4);
        // ease at the midpoint is about 0.8 (CSS reference value 0.8024).
        assert!((ease()(0.5) - 0.8024).abs() < 0.01, "{}", ease()(0.5));
        // The hero spring overshoots, as its samples do.
        assert!(sampled(SPRING_HERO)(0.55) > 1.0);
    }

    #[::core::prelude::v1::test]
    fn segments_follow_delay() {
        let total = ms(1000);
        assert_eq!(segment(0.1, total, ms(200), ms(400)), 0.0);
        assert!((segment(0.4, total, ms(200), ms(400)) - 0.5).abs() < 1e-5);
        assert_eq!(segment(1.0, total, ms(200), ms(400)), 1.0);
    }
}
