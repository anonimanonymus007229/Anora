//! Apple Music's artist header art, as the web's `data/apple/artistArt.ts`
//! and `artistPage.ts` read it: the artist found by exact name through the
//! iTunes search, then the header in the music.apple.com page's hydration
//! JSON (photograph, title logo, Apple's colours). When the page has no
//! header, the catalog record (through Apple's own web-player token) stands in.
//!
//! The motion header is an HLS video; the desktop app shows the still.

use std::sync::Mutex;

use anyhow::Result;
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;

use crate::http;

/// What Apple Music's artist page shows at the top.
#[derive(Clone, Debug, PartialEq)]
pub struct AppleArtistArt {
    pub hero_url: String,
    /// Width over height of the photograph.
    pub hero_aspect: f32,
    /// A transparent PNG; most artists have none.
    pub logo_url: Option<String>,
    pub logo_aspect: f32,
    /// Apple's `bgColor`, 0xRRGGBB: what the page is tinted with.
    pub background: u32,
    /// Apple's `textColor1`.
    pub accent: u32,
    /// The colour Apple fills the artist's Play button with.
    pub key_color: Option<u32>,
}

/// The desktop app asks for at most this wide (the web asks for 4320; a
/// window never shows that much and the decoded image would take 50 MB).
const HERO_MAX_WIDTH: f64 = 2560.0;
const LOGO_MAX_WIDTH: f64 = 1600.0;
const STOREFRONT: &str = "us";

const EDITORIAL_ARTWORK_KEYS: [&str; 8] =
    ["bannerUber", "storeFlowcase", "artistBanner", "superHeroWide", "centeredFullscreenBackground", "subscriptionHero", "heroPlaceholder", "vip"];

/// Case, accents and punctuation don't make two names different.
pub fn normalized(name: &str) -> String {
    name.to_lowercase().nfd().filter(|c| c.is_alphanumeric()).collect()
}

fn hex(v: Option<&Value>) -> Option<u32> {
    let s = v?.as_str()?;
    (s.len() == 6).then(|| u32::from_str_radix(s, 16).ok()).flatten()
}

fn num(v: Option<&Value>) -> f64 {
    v.and_then(Value::as_f64).filter(|n| n.is_finite()).unwrap_or(0.0)
}

/// Fills Apple's image URL template (`{w}x{h}{c}.{f}`).
fn fill(template: Option<&Value>, w: f64, h: f64, format: &str) -> Option<String> {
    let url = template?.as_str()?;
    url.contains("{w}").then(|| {
        url.replace("{w}", &(w.round() as i64).to_string())
            .replace("{h}", &(h.round() as i64).to_string())
            .replace("{c}", "bb")
            .replace("{f}", format)
    })
}

/// The first object anywhere with an `artistLogo` key: the artist page's header.
fn find_header(node: &Value) -> Option<&Map<String, Value>> {
    match node {
        Value::Array(items) => items.iter().find_map(find_header),
        Value::Object(o) => {
            if o.contains_key("artistLogo") {
                return Some(o);
            }
            o.values().find_map(find_header)
        }
        _ => None,
    }
}

fn dictionary<'a>(o: &'a Map<String, Value>, key: &str) -> Option<&'a Map<String, Value>> {
    o.get(key)?.get("dictionary")?.as_object()
}

fn build(hero: &Map<String, Value>, logo: Option<&Map<String, Value>>, key_color: Option<u32>) -> Option<AppleArtistArt> {
    let (hw, hh) = (num(hero.get("width")), num(hero.get("height")));
    if hw <= 0.0 || hh <= 0.0 {
        return None;
    }
    let tw = hw.min(HERO_MAX_WIDTH);
    let hero_url = fill(hero.get("url"), tw, tw * hh / hw, "jpg")?;
    let (lw, lh) = logo.map(|l| (num(l.get("width")), num(l.get("height")))).unwrap_or((0.0, 0.0));
    let logo_url = logo.filter(|_| lw > 0.0 && lh > 0.0).and_then(|l| {
        let tw = lw.min(LOGO_MAX_WIDTH);
        fill(l.get("url"), tw, tw * lh / lw, "png")
    });
    let background = hex(hero.get("bgColor"))?;
    Some(AppleArtistArt {
        hero_url,
        hero_aspect: (hw / hh) as f32,
        logo_aspect: if logo_url.is_some() { (lw / lh) as f32 } else { 1.0 },
        logo_url,
        background,
        accent: hex(hero.get("textColor1")).unwrap_or(background),
        key_color,
    })
}

/// The header art in an artist page's hydration JSON.
pub fn parse_artist_page(html: &str) -> Option<AppleArtistArt> {
    let marker = html.find("id=\"serialized-server-data\"")?;
    let start = marker + html[marker..].find('>')? + 1;
    let end = start + html[start..].find("</script>")?;
    let root: Value = serde_json::from_str(&html[start..end]).ok()?;
    let header = find_header(&root)?;
    let logo = dictionary(header, "artistLogo");
    let hero = dictionary(header, "artwork").or_else(|| dictionary(header, "colorBackdropArtwork"))?;
    build(hero, logo, hex(header.get("keyColor")))
}

/// An Apple catalog artist record (`?extend=editorialArtwork`).
pub fn parse_catalog_artist(root: &Value) -> Option<AppleArtistArt> {
    let attributes = root.get("data")?.get(0)?.get("attributes")?.as_object()?;
    let editorial = attributes.get("editorialArtwork").and_then(Value::as_object);
    let hero = editorial
        .and_then(|e| {
            EDITORIAL_ARTWORK_KEYS.iter().find_map(|k| e.get(*k).and_then(Value::as_object).filter(|c| num(c.get("width")) > 0.0 && num(c.get("height")) > 0.0))
        })
        .or_else(|| attributes.get("artwork").and_then(Value::as_object))?;
    build(hero, None, None)
}

/// Apple's web-player token, read from its own script; kept once found.
fn web_token() -> Option<String> {
    static TOKEN: Mutex<Option<String>> = Mutex::new(None);
    if let Some(t) = TOKEN.lock().ok()?.clone() {
        return Some(t);
    }
    let page = http::get_text("https://music.apple.com/us/new", &[]).ok()?;
    let script = regex::Regex::new(r"/assets/index~[^\x22]+\.js").ok()?.find(&page)?.as_str().to_string();
    let source = http::get_text(&format!("https://music.apple.com{script}"), &[]).ok()?;
    let token = regex::Regex::new(r"eyJ[A-Za-z0-9_-]+\.eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+").ok()?.find(&source)?.as_str().to_string();
    *TOKEN.lock().ok()? = Some(token.clone());
    Some(token)
}

fn catalog_art(artist_id: &str) -> Option<AppleArtistArt> {
    let token = web_token()?;
    let url = format!("https://amp-api.music.apple.com/v1/catalog/{STOREFRONT}/artists/{artist_id}?extend=editorialArtwork");
    let auth = format!("Bearer {token}");
    let body = http::get_json(&url, &[("Authorization", &auth), ("Origin", "https://music.apple.com")]).ok()?;
    parse_catalog_artist(&body)
}

/// The cover of `album` by `artist` in Apple's catalogue (else the cover of
/// the song `title`), 600 px, for a file whose tags name it. Only a result
/// whose artist and album (or title) agree with the tags counts.
pub fn album_cover(artist: &str, album: Option<&str>, title: &str) -> Result<Option<String>> {
    let artist_key = normalized(artist);
    if artist_key.is_empty() {
        return Ok(None);
    }
    let searches: Vec<(&str, String, &str, &str)> = [
        album.filter(|a| !a.trim().is_empty()).map(|a| ("album", format!("{artist} {a}"), "collectionName", a)),
        Some(("song", format!("{artist} {title}"), "trackName", title)),
    ]
    .into_iter()
    .flatten()
    .collect();
    for (entity, term, field, want) in searches {
        let mut search = url::Url::parse("https://itunes.apple.com/search")?;
        search.query_pairs_mut().append_pair("term", &term).append_pair("entity", entity).append_pair("media", "music").append_pair("limit", "10");
        let found = http::get_json(search.as_str(), &[])?;
        let want = normalized(want);
        let hit = found.get("results").and_then(Value::as_array).and_then(|r| {
            r.iter().find(|r| {
                let artist_ok = r.get("artistName").and_then(Value::as_str).map(normalized).is_some_and(|a| a.contains(&artist_key) || artist_key.contains(&a));
                let name_ok = r.get(field).and_then(Value::as_str).map(normalized).is_some_and(|n| n == want || n.starts_with(&want));
                artist_ok && name_ok
            })
        });
        if let Some(url) = hit.and_then(|h| h.get("artworkUrl100")).and_then(Value::as_str) {
            return Ok(Some(url.replace("100x100bb", "600x600bb")));
        }
    }
    Ok(None)
}

/// Apple's header art for the artist named `name`, or None when Apple has
/// no artist by exactly that name (or nothing to show for them).
pub fn artist_art(name: &str) -> Result<Option<AppleArtistArt>> {
    let key = normalized(name);
    if key.is_empty() {
        return Ok(None);
    }
    let mut search = url::Url::parse("https://itunes.apple.com/search")?;
    search.query_pairs_mut().append_pair("term", name).append_pair("entity", "musicArtist").append_pair("limit", "5");
    let found = http::get_json(search.as_str(), &[])?;
    let hit = found
        .get("results")
        .and_then(Value::as_array)
        .and_then(|r| r.iter().find(|r| r.get("artistName").and_then(Value::as_str).map(normalized).as_deref() == Some(&key)));
    let Some(hit) = hit else { return Ok(None) };
    let id = hit.get("artistId").and_then(Value::as_u64).map(|n| n.to_string());
    let link = hit.get("artistLinkUrl").and_then(Value::as_str).map(|l| l.split('?').next().unwrap_or(l).to_string()).filter(|l| !l.is_empty());
    let Some(page_url) = link.or_else(|| id.as_ref().map(|id| format!("https://music.apple.com/{STOREFRONT}/artist/{id}"))) else {
        return Ok(None);
    };
    let page = http::get_text(&page_url, &[]).ok().and_then(|html| parse_artist_page(&html));
    if page.is_some() {
        return Ok(page);
    }
    Ok(id.and_then(|id| catalog_art(&id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_header_from_the_page() {
        let html = r#"<html><script type="application/json" id="serialized-server-data">[{"data":{"sections":[{"items":[{"artistLogo":{"dictionary":{"url":"https://a/{w}x{h}{c}.{f}","width":2000,"height":500}},"artwork":{"dictionary":{"url":"https://h/{w}x{h}{c}.{f}","width":4000,"height":2000,"bgColor":"1a2b3c","textColor1":"ffffff"}},"keyColor":"ff0000"}]}]}}]</script></html>"#;
        let art = parse_artist_page(html).unwrap();
        assert_eq!(art.hero_url, "https://h/2560x1280bb.jpg");
        assert_eq!(art.hero_aspect, 2.0);
        assert_eq!(art.logo_url.as_deref(), Some("https://a/1600x400bb.png"));
        assert_eq!(art.logo_aspect, 4.0);
        assert_eq!(art.background, 0x1a2b3c);
        assert_eq!(art.accent, 0xffffff);
        assert_eq!(art.key_color, Some(0xff0000));
    }

    #[test]
    fn a_null_logo_is_no_logo() {
        let html = r#"<script id="serialized-server-data">{"artistLogo":null,"artwork":{"dictionary":{"url":"https://h/{w}x{h}{c}.{f}","width":1000,"height":500,"bgColor":"000000"}}}</script>"#;
        let art = parse_artist_page(html).unwrap();
        assert!(art.logo_url.is_none());
        assert_eq!(art.key_color, None);
    }

    #[test]
    fn names_match_without_case_or_accents() {
        assert_eq!(normalized("Beyoncé"), normalized("BEYONCE"));
        assert_eq!(normalized("AC/DC"), "acdc");
    }
}
