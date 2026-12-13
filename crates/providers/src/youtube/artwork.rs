//! Artwork sizes (web: `lib/artwork.ts`). googleusercontent resizes on demand
//! and answers bursts of uncached sizes with 429, so requests snap to the
//! sizes YouTube Music's own pages ask for.

const SQUARE_SIZES: [u32; 5] = [60, 120, 226, 544, 1200];
pub const HIGHEST_SQUARE_SIZE: u32 = 1200;

fn resizable(url: &str) -> bool {
    url.contains("googleusercontent.com") || url.contains("ggpht.com")
}

/// The smallest standard size at least as large as the rendered pixels.
pub fn sized(url: &str, logical_px: f32, scale: f32) -> String {
    if !resizable(url) {
        return url.to_string();
    }
    let needed = (logical_px * scale.clamp(1.0, 3.0)).ceil() as u32;
    let size = SQUARE_SIZES.iter().copied().find(|&s| s >= needed).unwrap_or(HIGHEST_SQUARE_SIZE);
    at_pixels(url, size)
}

pub fn highest(url: &str) -> String {
    at_pixels(url, HIGHEST_SQUARE_SIZE)
}

/// A square artwork at an exact pixel size.
pub fn at_pixels(url: &str, px: u32) -> String {
    if !resizable(url) {
        return url.to_string();
    }
    let base = match url.rfind('=') {
        Some(i) if !url[i + 1..].contains('/') => &url[..i],
        _ => url,
    };
    format!("{base}=w{px}-h{px}-l90-rj")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snaps_to_cached_sizes() {
        let u = "https://lh3.googleusercontent.com/abc=w60-h60-l90-rj";
        assert_eq!(sized(u, 40.0, 2.0), "https://lh3.googleusercontent.com/abc=w120-h120-l90-rj");
        assert_eq!(sized(u, 300.0, 2.0), "https://lh3.googleusercontent.com/abc=w1200-h1200-l90-rj");
        assert_eq!(sized("https://i.ytimg.com/vi/x/hq.jpg", 40.0, 2.0), "https://i.ytimg.com/vi/x/hq.jpg");
    }
}
