//! Live check against YouTube: search, resolve a stream, read bytes from it.
//! `cargo run -p providers --example live -- "let down radiohead"`
use std::io::Read;

fn main() -> anyhow::Result<()> {
    let q = std::env::args().nth(1).unwrap_or_else(|| "let down radiohead".into());
    let yt = std::sync::Arc::new(providers::youtube::YouTube::default());
    let r = yt.search(&q, Some(providers::youtube::SearchFilter::Songs))?;
    let song = r.songs.first().ok_or_else(|| anyhow::anyhow!("no songs"))?;
    println!("song: {} — {} ({})", song.title, model::join_artists(&song.artists), song.id);
    let s = yt.resolve_stream(&song.id)?;
    println!("stream: itag {} {} {} kbps {:?} Hz via {} len {:?} loudness {:?}", s.itag, s.codec, s.bitrate_kbps, s.sample_rate_hz, s.client, s.content_length, s.loudness_db);
    let total = s.content_length.unwrap_or(0);
    for (from, to) in [(0u64, 65_535u64), (total / 2, total / 2 + 65_535), (total.saturating_sub(65_536), total - 1)] {
        let resp = providers::http::agent().get(&s.url).set("Range", &format!("bytes={from}-{to}")).call().map_err(providers::http::describe)?;
        let status = resp.status();
        let mut buf = Vec::new();
        resp.into_reader().read_to_end(&mut buf)?;
        println!("range {from}-{to}: HTTP {status}, {} bytes", buf.len());
    }
    let radio = yt.radio(&song.id)?;
    println!("radio: {} tracks, first {:?}", radio.len(), radio.get(1).map(|t| &t.title));
    let q = providers::lyrics::LyricsTrack { title: song.title.clone(), artist: model::join_artists(&song.artists), album: song.album.as_ref().map(|a| a.name.clone()), duration_ms: song.duration_sec.unwrap_or(0) as u64 * 1000, video_id: song.id.clone() };
    let sources: Vec<String> = state_sources();
    match providers::lyrics::lookup(yt.clone(), &q, &sources, false, |s, st| println!("  {s}: {st:?}")) {
        Some(r) => println!("lyrics: {} lines from {} (word-synced: {}, synced: {})", r.lines.len(), r.label, r.word_synced, r.synced),
        None => println!("lyrics: none"),
    }
    Ok(())
}

fn state_sources() -> Vec<String> {
    ["lrc-red", "bini", "better-lyrics", "better-lyrics-portato", "lyrics-plus", "unison", "youtube-captions", "youtube-music", "kugou", "lrclib", "genius"].map(String::from).to_vec()
}
