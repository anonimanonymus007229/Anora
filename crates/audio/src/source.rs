//! Where bytes come from: a local file, an HTTP file read with range
//! requests (googlevideo, module files), or a list of segments (DASH / HLS
//! from modules). All three are symphonia `MediaSource`s.

use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::Duration;

use symphonia::core::io::MediaSource;

/// What to play.
#[derive(Clone, Debug, PartialEq)]
pub enum Media {
    File(PathBuf),
    Http { url: String, length: Option<u64> },
    /// An init segment (duration 0) and media segments, in order.
    Segments { urls: Vec<String>, durations: Vec<f64> },
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout_read(Duration::from_secs(20)).build()
}

/// Worded without the URL: a stream address is long and only means
/// something to YouTube.
fn http_err(e: ureq::Error) -> io::Error {
    match e {
        ureq::Error::Status(code, _) => io::Error::other(format!("the server refused the audio (status {code})")),
        ureq::Error::Transport(t) => io::Error::other(format!("the audio couldn't be fetched ({})", t.kind())),
    }
}

/// googlevideo throttles long single reads; 1 MiB windows stream at line rate.
const CHUNK: u64 = 1 << 20;

/// A seekable HTTP file over `Range` requests, one window cached.
pub struct HttpSource {
    agent: ureq::Agent,
    url: String,
    len: u64,
    pos: u64,
    window_start: u64,
    window: Vec<u8>,
}

impl HttpSource {
    pub fn open(url: &str, length: Option<u64>) -> io::Result<Self> {
        let agent = agent();
        let len = match length {
            Some(l) => l,
            None => {
                // A one-byte range tells the total in Content-Range.
                let resp = agent.get(url).set("Range", "bytes=0-0").call().map_err(http_err)?;
                resp.header("Content-Range")
                    .and_then(|r| r.rsplit('/').next())
                    .and_then(|n| n.parse().ok())
                    .or_else(|| resp.header("Content-Length").and_then(|n| n.parse().ok()))
                    .ok_or_else(|| io::Error::other("the server didn't say how long the file is"))?
            }
        };
        Ok(Self { agent, url: url.into(), len, pos: 0, window_start: 0, window: Vec::new() })
    }

    fn fill(&mut self) -> io::Result<()> {
        let end = (self.pos + CHUNK).min(self.len) - 1;
        let mut attempt = 0;
        loop {
            let result = self.agent.get(&self.url).set("Range", &format!("bytes={}-{end}", self.pos)).call();
            match result {
                Ok(resp) => {
                    let mut buf = Vec::with_capacity((end - self.pos + 1) as usize);
                    resp.into_reader().take(end - self.pos + 1).read_to_end(&mut buf)?;
                    self.window_start = self.pos;
                    self.window = buf;
                    return Ok(());
                }
                Err(e) if attempt < 3 && !matches!(e, ureq::Error::Status(403 | 404 | 410, _)) => {
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(300 * attempt));
                }
                Err(e) => return Err(http_err(e)),
            }
        }
    }
}

impl Read for HttpSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.len {
            return Ok(0);
        }
        let in_window = self.pos >= self.window_start && self.pos < self.window_start + self.window.len() as u64;
        if !in_window {
            self.fill()?;
            if self.window.is_empty() {
                return Ok(0);
            }
        }
        let offset = (self.pos - self.window_start) as usize;
        let n = buf.len().min(self.window.len() - offset);
        buf[..n].copy_from_slice(&self.window[offset..offset + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for HttpSource {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let target = match to {
            SeekFrom::Start(p) => p as i64,
            SeekFrom::End(d) => self.len as i64 + d,
            SeekFrom::Current(d) => self.pos as i64 + d,
        };
        if target < 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "seek before start"));
        }
        self.pos = (target as u64).min(self.len);
        Ok(self.pos)
    }
}

impl MediaSource for HttpSource {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.len)
    }
}

/// Segments read one after another as one stream. Not byte-seekable; the
/// decoder seeks by reopening from the segment that holds the time.
pub struct SegmentSource {
    agent: ureq::Agent,
    urls: Vec<String>,
    next: usize,
    current: Option<Box<dyn Read + Send + Sync>>,
}

impl SegmentSource {
    /// Starts with the init segment (if any), then media segment `from`.
    pub fn open(urls: Vec<String>, has_init: bool, from: usize) -> Self {
        let mut order: Vec<String> = Vec::new();
        if has_init {
            order.push(urls[0].clone());
        }
        let first_media = if has_init { 1 } else { 0 };
        order.extend(urls.into_iter().skip(first_media + from));
        Self { agent: agent(), urls: order, next: 0, current: None }
    }
}

impl Read for SegmentSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if let Some(r) = self.current.as_mut() {
                let n = r.read(buf)?;
                if n > 0 {
                    return Ok(n);
                }
                self.current = None;
            }
            let Some(url) = self.urls.get(self.next) else { return Ok(0) };
            self.next += 1;
            let resp = self.agent.get(url).call().map_err(http_err)?;
            let mut bytes = Vec::new();
            resp.into_reader().read_to_end(&mut bytes)?;
            self.current = Some(Box::new(io::Cursor::new(bytes)));
        }
    }
}

impl Seek for SegmentSource {
    fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "segmented stream"))
    }
}

impl MediaSource for SegmentSource {
    fn is_seekable(&self) -> bool {
        false
    }
    fn byte_len(&self) -> Option<u64> {
        None
    }
}

/// Opens `media` from `start_sec`. Returns the source, a hint extension, and
/// the time the source actually starts at (segments start on a boundary).
pub fn open(media: &Media, start_sec: f64) -> io::Result<(Box<dyn MediaSource>, Option<String>, f64)> {
    match media {
        Media::File(path) => {
            let ext = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase());
            Ok((Box::new(std::fs::File::open(path)?), ext, 0.0))
        }
        Media::Http { url, length } => {
            let ext = url::Url::parse(url).ok().and_then(|u| u.path().rsplit('.').next().filter(|e| e.len() <= 4).map(str::to_ascii_lowercase));
            Ok((Box::new(HttpSource::open(url, *length)?), ext, 0.0))
        }
        Media::Segments { urls, durations } => {
            let has_init = durations.first() == Some(&0.0);
            let media_durs: &[f64] = if has_init { &durations[1..] } else { durations };
            let mut t = 0.0;
            let mut from = 0;
            for (i, d) in media_durs.iter().enumerate() {
                if t + d > start_sec {
                    from = i;
                    break;
                }
                t += d;
                from = i + 1;
            }
            from = from.min(media_durs.len().saturating_sub(1));
            let offset: f64 = media_durs[..from].iter().sum();
            let ext = urls.last().and_then(|u| u.split('?').next()).and_then(|u| u.rsplit('.').next()).map(str::to_ascii_lowercase);
            Ok((Box::new(SegmentSource::open(urls.clone(), has_init, from)), ext, offset))
        }
    }
}
