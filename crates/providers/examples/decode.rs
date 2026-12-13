//! Resolves a YouTube song and decodes it through the native engine's deck,
//! at the start and from 2:00, with no audio device.
fn main() -> anyhow::Result<()> {
    let yt = providers::youtube::YouTube::default();
    let id = std::env::args().nth(1).unwrap_or_else(|| "ZVgHPSyEIqk".into());
    let s = yt.resolve_stream(&id)?;
    let media = audio::Media::Http { url: s.url.clone(), length: s.content_length };
    let t = std::time::Instant::now();
    let (info, first) = audio::decode_probe(media.clone(), 0.0, 3.0)?;
    println!("start: {} {} Hz {} ch, duration {:?}, first chunk at {first:.2}s ({:?})", info.codec, info.sample_rate_hz, info.channels, info.duration_sec, t.elapsed());
    let t = std::time::Instant::now();
    let (_, first) = audio::decode_probe(media, 120.0, 2.0)?;
    println!("from 2:00: first chunk at {first:.2}s ({:?})", t.elapsed());
    Ok(())
}
