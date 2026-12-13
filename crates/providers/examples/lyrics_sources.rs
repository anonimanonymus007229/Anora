//! Live check of the newer lyric sources: which ones answer, and how.
use providers::lyrics::providers::{self as p, LyricsQuery, SharedGet};

struct Plain;
impl SharedGet for Plain {
    fn get(&self, url: &str) -> Option<String> {
        p::lyrics_get(url)
    }
}

fn main() {
    let songs = [("Blinding Lights", "The Weeknd", 200_040u64, Some("0VjIjW4GlUZAMYd2vXMi3b")), ("Lemon", "Kenshi Yonezu", 255_500, None)];
    for (title, artist, ms, spotify) in songs {
        let q = LyricsQuery { video_id: String::new(), title: title.into(), artist: artist.into(), duration_ms: ms, album: None, isrc: None, spotify_id: spotify.map(String::from) };
        println!("== {title} — {artist}");
        let show = |name: &str, r: Option<providers::lyrics::Parsed>| match r {
            Some(parsed) => {
                let sung: Vec<_> = parsed.lines.iter().filter(|l| !l.is_gap()).collect();
                println!("  {name:<10} {} lines, word-timed: {}, first: {:?}", sung.len(), sung.iter().any(|l| l.is_word_synced()), sung.first().map(|l| l.text.clone()).unwrap_or_default());
            }
            None => println!("  {name:<10} none"),
        };
        show("netease", p::netease(&q, &Plain));
        show("amll", p::amll(&q, &Plain));
        show("petit", p::petit_lyrics(&q));
        show("spicy", p::spicy_lyrics(&q));
    }
}
