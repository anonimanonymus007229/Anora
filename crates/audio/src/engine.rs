//! The playback engine (web: the two-deck player in `state/player.ts`, the
//! Shaka adapter and the Automix graph).
//!
//! - Every track plays on a **deck**: a thread that fetches and decodes it
//!   with symphonia, applies skip-silence, speed (WSOLA with the pitch kept,
//!   or varispeed) and resampling to the device rate, and fills a ring of
//!   a few seconds.
//! - The **mixer** runs in the device callback. It reads the playing deck and,
//!   when the next track has been queued, moves to it with no gap, or blends
//!   into it (crossfade, or an Automix plan), then applies the equalizer, the
//!   volume, the sleep timer's fade and a soft limiter.
//! - The UI never blocks on any of it: it sends commands and polls a
//!   [`Snapshot`]; transitions arrive as [`Event`]s.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{Receiver, Sender, unbounded};
use parking_lot::{Condvar, Mutex};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;

use crate::automix::{self, Analyzer, BeatGrid};
use crate::dsp::{self, CHANNELS, Equalizer, Resampler, SilenceSkipper, TimeStretch};
use crate::source::{self, Media};

/// How much decoded audio a deck keeps ready, in seconds.
const RING_SECONDS: f64 = 4.0;
/// Seconds of audio Automix analyses at a track's start.
const ANALYSIS_SECONDS: f64 = 30.0;

#[derive(Clone, Debug, PartialEq)]
pub struct TrackSpec {
    /// The queue entry's key; events name it.
    pub key: String,
    pub media: Media,
    pub start_sec: f64,
    /// YouTube's loudness figure (dB relative to its target), for normalisation.
    pub loudness_db: Option<f32>,
    pub duration_hint: Option<f64>,
}

/// What the decoder found, for "Stats for nerds".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DecodedInfo {
    pub codec: String,
    pub sample_rate_hz: u32,
    pub bit_depth: Option<u32>,
    pub channels: u32,
    pub duration_sec: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The decoder opened the track.
    Loaded { key: String, info: DecodedInfo },
    /// The queued track took over (gaplessly, or at the start of a blend).
    Advanced { key: String },
    /// The playing track finished and nothing was queued.
    Ended { key: String },
    Error { key: String, message: String },
    Buffering { key: String, buffering: bool },
    Analysed { key: String, bpm: f64, confidence: f64 },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub key: Option<String>,
    pub position_sec: f64,
    pub duration_sec: Option<f64>,
    pub playing: bool,
    pub buffering: bool,
    pub buffered_ahead_sec: f64,
    pub info: Option<DecodedInfo>,
    pub device: String,
    pub output_rate: u32,
    /// Set while a blend runs: (incoming key, progress 0..1).
    pub blending: Option<(String, f32)>,
    pub bpm: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dsp {
    pub speed: f32,
    pub keep_pitch: bool,
    pub skip_silence: bool,
    pub normalize: bool,
}

impl Default for Dsp {
    fn default() -> Self {
        Self { speed: 1.0, keep_pitch: true, skip_silence: false, normalize: false }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Transition {
    #[default]
    Gapless,
    Crossfade(f32),
    /// Automix with a maximum blend in bars, and a fallback crossfade length.
    Automix { bars: u32, fallback_sec: f32 },
}

// ---- Deck ------------------------------------------------------------------------------

/// Gapless edges. YouTube's AAC carries no edit list, so the encoder's
/// priming (about 2,100 samples) and end padding play as silence, and an
/// album's seamless transitions get a ~50 ms hole. Digital silence this
/// quiet (−80 dBFS), at most this long, is cut from a track's two ends.
const EDGE_SILENCE: f32 = 1e-4;
const EDGE_TRIM_SEC: f64 = 0.05;

/// Frames of `data` (interleaved stereo) below `EDGE_SILENCE` from its start.
fn silent_lead(data: &[f32]) -> usize {
    data.chunks_exact(CHANNELS).take_while(|f| f.iter().all(|s| s.abs() < EDGE_SILENCE)).count()
}

/// Frames below `EDGE_SILENCE` at the end of `data`.
fn silent_tail(data: &[f32]) -> usize {
    data.chunks_exact(CHANNELS).rev().take_while(|f| f.iter().all(|s| s.abs() < EDGE_SILENCE)).count()
}

/// Cuts up to `max` silent frames off the unread end of the ring.
fn trim_ring_tail(ring: &mut Ring, max: usize) -> usize {
    let mut cut = 0;
    while cut < max {
        let Some(last) = ring.chunks.back_mut() else { break };
        let unread = &last.data[last.read..];
        let quiet = silent_tail(unread).min(max - cut);
        let len = last.data.len() - quiet * CHANNELS;
        last.data.truncate(len);
        cut += quiet;
        if last.data.len() > last.read {
            break;
        }
        ring.chunks.pop_back();
    }
    ring.frames -= cut.min(ring.frames);
    cut
}

struct Chunk {
    data: Vec<f32>,
    read: usize,
    /// Source seconds at the chunk's first frame, and per output frame.
    t0: f64,
    dt: f64,
}

#[derive(Default)]
struct Ring {
    chunks: VecDeque<Chunk>,
    frames: usize,
    /// Bumped by every seek, so chunks decoded before it are dropped.
    generation: u64,
}

struct Deck {
    key: String,
    ring: Mutex<Ring>,
    space: Condvar,
    finished: AtomicBool,
    failed: AtomicBool,
    stop: AtomicBool,
    seek_to: Mutex<Option<f64>>,
    /// f64 bits of the extra rate Automix applies while blending.
    tempo: AtomicU64,
    info: Mutex<Option<DecodedInfo>>,
    grid: Mutex<Option<BeatGrid>>,
    duration: Mutex<Option<f64>>,
    position: AtomicU64,
    gain: f32,
}

impl Deck {
    fn new(spec: &TrackSpec, dsp: &Dsp) -> Arc<Self> {
        let gain = match (dsp.normalize, spec.loudness_db) {
            // YouTube's own rule: only ever turn loud tracks down.
            (true, Some(db)) if db > 0.0 => dsp::db_to_gain(-db),
            _ => 1.0,
        };
        Arc::new(Self {
            key: spec.key.clone(),
            ring: Mutex::new(Ring::default()),
            space: Condvar::new(),
            finished: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            seek_to: Mutex::new(None),
            tempo: AtomicU64::new(1f64.to_bits()),
            info: Mutex::new(None),
            grid: Mutex::new(None),
            duration: Mutex::new(spec.duration_hint),
            position: AtomicU64::new(spec.start_sec.to_bits()),
            gain,
        })
    }

    fn position(&self) -> f64 {
        f64::from_bits(self.position.load(Ordering::Relaxed))
    }

    fn duration(&self) -> Option<f64> {
        *self.duration.lock()
    }

    fn tempo(&self) -> f64 {
        f64::from_bits(self.tempo.load(Ordering::Relaxed))
    }

    /// Reads up to `out.len()` samples; returns how many were written.
    fn pull(&self, out: &mut [f32]) -> usize {
        let mut ring = self.ring.lock();
        let mut written = 0;
        while written < out.len() {
            let Some(chunk) = ring.chunks.front_mut() else { break };
            let n = (out.len() - written).min(chunk.data.len() - chunk.read);
            out[written..written + n].copy_from_slice(&chunk.data[chunk.read..chunk.read + n]);
            chunk.read += n;
            written += n;
            let pos = chunk.t0 + (chunk.read / CHANNELS) as f64 * chunk.dt;
            self.position.store(pos.to_bits(), Ordering::Relaxed);
            if chunk.read == chunk.data.len() {
                ring.chunks.pop_front();
            }
        }
        ring.frames = ring.frames.saturating_sub(written / CHANNELS);
        drop(ring);
        self.space.notify_one();
        written
    }

    fn buffered_frames(&self) -> usize {
        self.ring.lock().frames
    }

    fn drained(&self) -> bool {
        self.finished.load(Ordering::Acquire) && self.buffered_frames() == 0
    }

    fn halt(&self) {
        self.stop.store(true, Ordering::Release);
        self.space.notify_all();
    }
}

// ---- Decoder thread ----------------------------------------------------------------------

#[derive(Clone)]
struct DeckParams {
    out_rate: u32,
    dsp: Arc<Mutex<Dsp>>,
    events: Sender<Event>,
}

fn spawn_decoder(deck: Arc<Deck>, spec: TrackSpec, params: DeckParams) {
    let name = format!("deck-{}", &spec.key.chars().take(12).collect::<String>());
    let _ = thread::Builder::new().name(name).spawn(move || {
        let key = deck.key.clone();
        if let Err(e) = decode(&deck, &spec, &params) {
            if !deck.stop.load(Ordering::Acquire) {
                deck.failed.store(true, Ordering::Release);
                let _ = params.events.send(Event::Error { key, message: format!("{e:#}") });
            }
        }
        deck.finished.store(true, Ordering::Release);
    });
}

fn decode(deck: &Deck, spec: &TrackSpec, p: &DeckParams) -> Result<()> {
    let mut start = spec.start_sec;
    'open: loop {
        let (src, ext, src_offset) = source::open(&spec.media, start).context("opening the stream")?;
        let mut hint = Hint::new();
        if let Some(e) = &ext {
            hint.with_extension(e);
        }
        // Fragmented YouTube streams and segments only read forward: seek them by reopening.
        let seekable = src.is_seekable();
        let mss = MediaSourceStream::new(src, Default::default());
        let probed = symphonia::default::get_probe()
            .format(&hint, mss, &FormatOptions { enable_gapless: true, ..Default::default() }, &MetadataOptions::default())
            .context("couldn't read the audio")?;
        let mut format = probed.format;
        let track = format.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL).ok_or_else(|| anyhow!("no audio track"))?.clone();
        let mut decoder = symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default()).context("no decoder for this codec")?;
        let cp = &track.codec_params;
        let src_rate = cp.sample_rate.unwrap_or(44_100);
        let duration = cp.n_frames.zip(cp.time_base).map(|(n, tb)| {
            let t = tb.calc_time(n);
            t.seconds as f64 + t.frac
        }).map(|d| d + src_offset).or(spec.duration_hint);
        if let Some(d) = duration {
            if src_offset == 0.0 || deck.duration().is_none() {
                *deck.duration.lock() = Some(d);
            }
        }
        let info = DecodedInfo {
            codec: symphonia::default::get_codecs().get_codec(cp.codec).map(|d| d.short_name.to_string()).unwrap_or_else(|| "unknown".into()),
            sample_rate_hz: src_rate,
            bit_depth: cp.bits_per_sample,
            channels: cp.channels.map(|c| c.count() as u32).unwrap_or(2),
            duration_sec: duration,
        };
        if deck.info.lock().is_none() {
            let _ = p.events.send(Event::Loaded { key: deck.key.clone(), info: info.clone() });
        }
        *deck.info.lock() = Some(info);

        // Start mid-file: an accurate seek for seekable sources; segments opened at the right one.
        let mut skip_until = 0.0;
        if start > src_offset + 0.05 {
            match format.seek(SeekMode::Accurate, SeekTo::Time { time: Time::from(start - src_offset), track_id: Some(track.id) }) {
                Ok(_) => decoder.reset(),
                Err(_) => skip_until = start,
            }
        }

        let tb = cp.time_base;
        let mut resampler = Resampler::new();
        let mut stretch = TimeStretch::new(src_rate);
        let mut silence = SilenceSkipper::new(src_rate);
        let mut analyzer = Analyzer::new(src_rate, start);
        let mut analysed = false;
        let mut sample_buf: Option<SampleBuffer<f32>> = None;
        let (mut stereo, mut cleaned, mut stretched, mut out) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let generation = deck.ring.lock().generation;
        // From the top: the encoder's priming silence is cut (see EDGE_SILENCE).
        let mut lead_left = if start <= 0.05 { (EDGE_TRIM_SEC * p.out_rate as f64) as usize } else { 0 };

        loop {
            if deck.stop.load(Ordering::Acquire) {
                return Ok(());
            }
            if let Some(to) = deck.seek_to.lock().take() {
                let mut ring = deck.ring.lock();
                ring.chunks.clear();
                ring.frames = 0;
                ring.generation += 1;
                drop(ring);
                deck.position.store(to.to_bits(), Ordering::Relaxed);
                deck.finished.store(false, Ordering::Release);
                if !seekable {
                    start = to;
                    continue 'open;
                }
                match format.seek(SeekMode::Accurate, SeekTo::Time { time: Time::from((to - src_offset).max(0.0)), track_id: Some(track.id) }) {
                    Ok(_) => {
                        decoder.reset();
                        resampler.reset();
                        stretch.reset();
                        silence.reset();
                        continue;
                    }
                    // Segments: reopen at the segment holding the time.
                    Err(_) => {
                        start = to;
                        continue 'open;
                    }
                }
            }

            let packet = match format.next_packet() {
                Ok(p) => p,
                Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(SymError::ResetRequired) => {
                    decoder.reset();
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            if packet.track_id() != track.id {
                continue;
            }
            let t0 = tb.map(|tb| {
                let t = tb.calc_time(packet.ts());
                t.seconds as f64 + t.frac
            }).unwrap_or(0.0) + src_offset;
            let decoded = match decoder.decode(&packet) {
                Ok(d) => d,
                Err(SymError::DecodeError(_)) => continue,
                Err(e) => return Err(e.into()),
            };
            if t0 + 0.2 < skip_until {
                continue;
            }
            let spec_ = *decoded.spec();
            let buf = sample_buf.get_or_insert_with(|| SampleBuffer::new(decoded.capacity() as u64, spec_));
            if buf.capacity() < decoded.capacity() * spec_.channels.count() {
                *buf = SampleBuffer::new(decoded.capacity() as u64, spec_);
            }
            buf.copy_interleaved_ref(decoded);
            stereo.clear();
            dsp::to_stereo(buf.samples(), spec_.channels.count(), &mut stereo);
            let in_frames = stereo.len() / CHANNELS;
            if in_frames == 0 {
                continue;
            }

            if !analysed {
                analyzer.push(&stereo);
                if analyzer.seconds() >= ANALYSIS_SECONDS {
                    analysed = true;
                    if let Some(g) = analyzer.grid() {
                        *deck.grid.lock() = Some(g);
                        let _ = p.events.send(Event::Analysed { key: deck.key.clone(), bpm: g.bpm, confidence: g.confidence });
                    }
                }
            }

            let d = *p.dsp.lock();
            let speed = (d.speed as f64 * deck.tempo()).clamp(0.25, 4.0);
            let input: &[f32] = if d.skip_silence {
                cleaned.clear();
                silence.process(&stereo, &mut cleaned);
                &cleaned
            } else {
                &stereo
            };
            out.clear();
            let base_ratio = src_rate as f64 / p.out_rate as f64;
            if d.keep_pitch && (speed - 1.0).abs() > 0.001 {
                stretched.clear();
                stretch.process(input, speed, &mut stretched);
                resampler.process(&stretched, base_ratio, &mut out);
            } else {
                resampler.process(input, base_ratio * speed, &mut out);
            }
            let out_frames = out.len() / CHANNELS;
            if out_frames == 0 {
                continue;
            }
            let dt = (in_frames as f64 / src_rate as f64) / out_frames as f64;
            let mut t0 = t0;
            if lead_left > 0 {
                let quiet = silent_lead(&out).min(lead_left);
                lead_left = if quiet < out_frames { 0 } else { lead_left - quiet };
                out.drain(..quiet * CHANNELS);
                t0 += quiet as f64 * dt;
                if out.is_empty() {
                    continue;
                }
            }
            let out_frames = out.len() / CHANNELS;

            // Wait for room, waking for seeks and stops.
            let mut ring = deck.ring.lock();
            while ring.frames as f64 > RING_SECONDS * p.out_rate as f64 && !deck.stop.load(Ordering::Acquire) && deck.seek_to.lock().is_none() {
                deck.space.wait_for(&mut ring, Duration::from_millis(50));
            }
            if ring.generation != generation && deck.seek_to.lock().is_none() {
                // A seek happened while decoding this packet: drop it.
            }
            ring.frames += out_frames;
            ring.chunks.push_back(Chunk { data: std::mem::take(&mut out), read: 0, t0, dt });
        }
        // The analysis window was longer than the track: use what there is.
        if !analysed {
            if let Some(g) = analyzer.grid() {
                *deck.grid.lock() = Some(g);
            }
        }
        // Flush the stretcher's and resampler's tails.
        let tail = vec![0.0f32; 2048 * CHANNELS];
        out.clear();
        resampler.process(&tail, src_rate as f64 / p.out_rate as f64, &mut out);
        let keep = (out.len() / 8) & !1;
        out.truncate(keep);
        if !out.is_empty() {
            let mut ring = deck.ring.lock();
            let t0 = deck.duration().unwrap_or(0.0);
            ring.frames += out.len() / CHANNELS;
            ring.chunks.push_back(Chunk { data: out, read: 0, t0, dt: 0.0 });
        }
        // The encoder's end padding and the flush's zeros (see EDGE_SILENCE).
        trim_ring_tail(&mut deck.ring.lock(), (EDGE_TRIM_SEC * p.out_rate as f64) as usize);
        return Ok(());
    }
}

// ---- Mixer -----------------------------------------------------------------------------

struct Fade {
    incoming: Arc<Deck>,
    total: usize,
    done: usize,
    in_rate: f64,
}

pub(crate) struct Mixer {
    out_rate: u32,
    current: Option<Arc<Deck>>,
    queued: Option<Arc<Deck>>,
    /// Loaded ahead for a skip only: never played on its own when the current
    /// track ends (repeat-one keeps repeating).
    standby: Option<Arc<Deck>>,
    fade: Option<Fade>,
    /// Decks being faded out or stopped, kept until their threads notice.
    playing: bool,
    volume: f32,
    sleep_gain: f32,
    transition: Transition,
    eq: Equalizer,
    events: Sender<Event>,
    buffering: bool,
    scratch_a: Vec<f32>,
    scratch_b: Vec<f32>,
    /// A 5 ms ramp after a pause or start, so playback never clicks.
    ramp: f32,
}

impl Mixer {
    fn new(out_rate: u32, events: Sender<Event>) -> Self {
        Self {
            out_rate,
            current: None,
            queued: None,
            standby: None,
            fade: None,
            playing: false,
            volume: 1.0,
            sleep_gain: 1.0,
            transition: Transition::Gapless,
            eq: Equalizer::new(out_rate),
            events,
            buffering: false,
            scratch_a: Vec::new(),
            scratch_b: Vec::new(),
            ramp: 0.0,
        }
    }

    fn take_over(&mut self, next: Arc<Deck>) {
        if let Some(old) = self.current.replace(next.clone()) {
            old.halt();
        }
        let _ = self.events.send(Event::Advanced { key: next.key.clone() });
    }

    /// When to start blending into the queued track, and how.
    fn blend_plan(&self, cur: &Deck, next: &Deck) -> Option<(f64, f64, f64)> {
        let duration = cur.duration()?;
        match self.transition {
            Transition::Gapless => None,
            Transition::Crossfade(sec) if sec > 0.0 => {
                let len = (sec as f64).min(duration * 0.4);
                Some((duration - len, len, 1.0))
            }
            Transition::Crossfade(_) => None,
            Transition::Automix { bars, fallback_sec } => {
                let plan = automix::plan(*cur.grid.lock(), duration, *next.grid.lock(), bars, fallback_sec as f64);
                Some((plan.start_out, plan.length, plan.in_rate))
            }
        }
    }

    pub(crate) fn render(&mut self, out: &mut [f32]) {
        out.iter_mut().for_each(|s| *s = 0.0);
        if !self.playing {
            self.ramp = 0.0;
            return;
        }
        let Some(cur) = self.current.clone() else { return };

        // Start a blend when the playing track reaches the plan's start.
        if self.fade.is_none() {
            if let Some(next) = self.queued.clone() {
                if let Some((start, len, rate)) = self.blend_plan(&cur, &next) {
                    if cur.position() >= start && next.buffered_frames() > 0 {
                        next.tempo.store(rate.to_bits(), Ordering::Relaxed);
                        self.queued = None;
                        let _ = self.events.send(Event::Advanced { key: next.key.clone() });
                        self.fade = Some(Fade { incoming: next, total: (len * self.out_rate as f64) as usize, done: 0, in_rate: rate });
                    }
                }
            }
        }

        self.scratch_a.resize(out.len(), 0.0);
        let got = cur.pull(&mut self.scratch_a);
        for (o, s) in out.iter_mut().zip(&self.scratch_a[..got]) {
            *o = s * cur.gain;
        }

        if let Some(fade) = self.fade.as_mut() {
            self.scratch_b.resize(out.len(), 0.0);
            let got_in = fade.incoming.pull(&mut self.scratch_b);
            let frames = out.len() / CHANNELS;
            for f in 0..frames {
                let t = ((fade.done + f) as f32 / fade.total.max(1) as f32).min(1.0);
                let (g_out, g_in) = dsp::equal_power(t);
                for ch in 0..CHANNELS {
                    let i = f * CHANNELS + ch;
                    let incoming = if i < got_in { self.scratch_b[i] * fade.incoming.gain } else { 0.0 };
                    out[i] = out[i] * g_out + incoming * g_in;
                }
            }
            fade.done += frames;
            // Ease the incoming tempo back to 1 over the blend's second half.
            let t = fade.done as f64 / fade.total.max(1) as f64;
            if t > 0.5 && fade.in_rate != 1.0 {
                let eased = fade.in_rate + (1.0 - fade.in_rate) * ((t - 0.5) * 2.0).min(1.0);
                fade.incoming.tempo.store(eased.to_bits(), Ordering::Relaxed);
            }
            if fade.done >= fade.total || cur.drained() {
                let fade = self.fade.take().unwrap();
                fade.incoming.tempo.store(1f64.to_bits(), Ordering::Relaxed);
                if let Some(old) = self.current.replace(fade.incoming) {
                    old.halt();
                }
            }
        } else if got < out.len() {
            if cur.drained() {
                // Gapless: the queued track continues in this same buffer.
                if let Some(next) = self.queued.take() {
                    self.take_over(next.clone());
                    let rest = &mut out[got..];
                    self.scratch_a.resize(rest.len(), 0.0);
                    let n = next.pull(&mut self.scratch_a[..rest.len()]);
                    for (o, s) in rest.iter_mut().zip(&self.scratch_a[..n]) {
                        *o = s * next.gain;
                    }
                } else {
                    self.playing = false;
                    let _ = self.events.send(Event::Ended { key: cur.key.clone() });
                }
            } else if !cur.failed.load(Ordering::Acquire) && !self.buffering {
                self.buffering = true;
                let _ = self.events.send(Event::Buffering { key: cur.key.clone(), buffering: true });
            }
        }
        if got == out.len() && self.buffering {
            self.buffering = false;
            let _ = self.events.send(Event::Buffering { key: cur.key.clone(), buffering: false });
        }

        self.eq.process(out);
        let gain = self.volume * self.sleep_gain;
        let ramp_step = 1.0 / (self.out_rate as f32 * 0.005);
        for f in out.chunks_exact_mut(CHANNELS) {
            self.ramp = (self.ramp + ramp_step).min(1.0);
            for s in f {
                *s = dsp::soft_limit(*s * gain * self.ramp);
            }
        }
    }
}

// ---- Output ------------------------------------------------------------------------------

fn pick_device(name: Option<&str>) -> Result<cpal::Device> {
    let host = cpal::default_host();
    if let Some(name) = name {
        if let Ok(mut devices) = host.output_devices() {
            if let Some(d) = devices.find(|d| d.name().map(|n| n == name).unwrap_or(false)) {
                return Ok(d);
            }
        }
    }
    host.default_output_device().ok_or_else(|| anyhow!("no audio output device"))
}

pub fn output_devices() -> Vec<String> {
    cpal::default_host().output_devices().map(|ds| ds.filter_map(|d| d.name().ok()).collect()).unwrap_or_default()
}

fn build_stream<T>(device: &cpal::Device, config: &cpal::StreamConfig, mixer: Arc<Mutex<Mixer>>) -> Result<cpal::Stream>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let channels = config.channels as usize;
    let mut scratch: Vec<f32> = Vec::new();
    let stream = device.build_output_stream(
        config,
        move |data: &mut [T], _| {
            let frames = data.len() / channels;
            scratch.resize(frames * CHANNELS, 0.0);
            mixer.lock().render(&mut scratch);
            for (f, frame) in data.chunks_exact_mut(channels).enumerate() {
                for (ch, s) in frame.iter_mut().enumerate() {
                    let v = if ch < CHANNELS { scratch[f * CHANNELS + ch] } else { 0.0 };
                    *s = T::from_sample(v);
                }
            }
        },
        |e| log::warn!("audio output: {e}"),
        None,
    )?;
    Ok(stream)
}

enum OutputCmd {
    Stop,
}

fn start_output(device_name: Option<String>, mixer_slot: Arc<Mutex<Option<Arc<Mutex<Mixer>>>>>, events: Sender<Event>) -> Result<(u32, String, Sender<OutputCmd>)> {
    let (ready_tx, ready_rx) = crossbeam_channel::bounded::<Result<(u32, String)>>(1);
    let (cmd_tx, cmd_rx) = unbounded::<OutputCmd>();
    thread::Builder::new().name("audio-output".into()).spawn(move || {
        let setup = (|| -> Result<(cpal::Stream, u32, String)> {
            let device = pick_device(device_name.as_deref())?;
            let name = device.name().unwrap_or_else(|_| "Output".into());
            let supported = device.default_output_config()?;
            let format = supported.sample_format();
            let config: cpal::StreamConfig = supported.into();
            let rate = config.sample_rate.0;
            let mixer = Arc::new(Mutex::new(Mixer::new(rate, events.clone())));
            *mixer_slot.lock() = Some(mixer.clone());
            let stream = match format {
                cpal::SampleFormat::F32 => build_stream::<f32>(&device, &config, mixer)?,
                cpal::SampleFormat::I16 => build_stream::<i16>(&device, &config, mixer)?,
                cpal::SampleFormat::U16 => build_stream::<u16>(&device, &config, mixer)?,
                cpal::SampleFormat::I32 => build_stream::<i32>(&device, &config, mixer)?,
                other => return Err(anyhow!("unsupported output format {other:?}")),
            };
            stream.play()?;
            Ok((stream, rate, name))
        })();
        match setup {
            Ok((stream, rate, name)) => {
                let _ = ready_tx.send(Ok((rate, name)));
                // The stream lives as long as this thread.
                let _ = cmd_rx.recv();
                drop(stream);
            }
            Err(e) => {
                let _ = ready_tx.send(Err(e));
            }
        }
    })?;
    let (rate, name) = ready_rx.recv().map_err(|_| anyhow!("audio thread died"))??;
    Ok((rate, name, cmd_tx))
}

/// Decodes `media` from `start_sec` through a real deck, without an output
/// device, until `seconds` of audio are buffered. For diagnostics (the Debug
/// page) and tests: proves a stream opens, decodes and seeks.
pub fn decode_probe(media: Media, start_sec: f64, seconds: f64) -> Result<(DecodedInfo, f64)> {
    let (tx, rx) = unbounded();
    let spec = TrackSpec { key: "probe".into(), media, start_sec, loudness_db: None, duration_hint: None };
    let deck = Deck::new(&spec, &Dsp::default());
    spawn_decoder(deck.clone(), spec, DeckParams { out_rate: 48_000, dsp: Arc::new(Mutex::new(Dsp::default())), events: tx });
    let info = match rx.recv_timeout(Duration::from_secs(30)) {
        Ok(Event::Loaded { info, .. }) => info,
        Ok(Event::Error { message, .. }) => return Err(anyhow!(message)),
        Ok(other) => return Err(anyhow!("unexpected {other:?}")),
        Err(_) => return Err(anyhow!("timed out opening the stream")),
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while deck.buffered_frames() < (seconds * 48_000.0) as usize && !deck.finished.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
        thread::sleep(Duration::from_millis(50));
    }
    let first = deck.ring.lock().chunks.front().map(|c| c.t0).unwrap_or(0.0);
    let buffered = deck.buffered_frames() as f64 / 48_000.0;
    deck.halt();
    if buffered <= 0.0 {
        return Err(anyhow!("decoded nothing"));
    }
    // The source time of the first decoded chunk: proves a start offset landed.
    Ok((info, first))
}

// ---- Public handle -----------------------------------------------------------------------

pub struct Engine {
    mixer: Arc<Mutex<Option<Arc<Mutex<Mixer>>>>>,
    output: Mutex<Option<Sender<OutputCmd>>>,
    out_rate: Mutex<u32>,
    device: Mutex<String>,
    dsp: Arc<Mutex<Dsp>>,
    events_tx: Sender<Event>,
    events_rx: Receiver<Event>,
}

impl Engine {
    pub fn new(device: Option<String>) -> Result<Self> {
        let (events_tx, events_rx) = unbounded();
        let slot = Arc::new(Mutex::new(None));
        let (rate, name, cmd) = start_output(device, slot.clone(), events_tx.clone())?;
        Ok(Self {
            mixer: slot,
            output: Mutex::new(Some(cmd)),
            out_rate: Mutex::new(rate),
            device: Mutex::new(name),
            dsp: Arc::new(Mutex::new(Dsp::default())),
            events_tx,
            events_rx,
        })
    }

    fn with<R>(&self, f: impl FnOnce(&mut Mixer) -> R) -> Option<R> {
        let slot = self.mixer.lock();
        let m = slot.as_ref()?;
        let mut guard = m.lock();
        Some(f(&mut guard))
    }

    fn params(&self) -> DeckParams {
        DeckParams { out_rate: *self.out_rate.lock(), dsp: self.dsp.clone(), events: self.events_tx.clone() }
    }

    pub fn events(&self) -> &Receiver<Event> {
        &self.events_rx
    }

    /// Plays `spec` now, replacing whatever plays.
    pub fn load(&self, spec: TrackSpec, play: bool) {
        let deck = Deck::new(&spec, &self.dsp.lock());
        spawn_decoder(deck.clone(), spec, self.params());
        self.with(|m| {
            if let Some(f) = m.fade.take() {
                f.incoming.halt();
            }
            if let Some(old) = m.current.replace(deck) {
                old.halt();
            }
            for d in [m.queued.take(), m.standby.take()].into_iter().flatten() {
                d.halt();
            }
            m.buffering = false;
            m.playing = play;
        });
    }

    /// Loads `spec` ahead so a skip to it starts at once, without making it
    /// the track that follows (see `queue_next`). `None` drops it.
    pub fn standby(&self, spec: Option<TrackSpec>) {
        let deck = spec.map(|s| {
            let d = Deck::new(&s, &self.dsp.lock());
            spawn_decoder(d.clone(), s, self.params());
            d
        });
        self.with(|m| {
            if let Some(old) = std::mem::replace(&mut m.standby, deck) {
                old.halt();
            }
        });
    }

    /// The track to move to when this one ends (or blends). `None` clears it.
    pub fn queue_next(&self, spec: Option<TrackSpec>) {
        let deck = spec.map(|s| {
            let d = Deck::new(&s, &self.dsp.lock());
            spawn_decoder(d.clone(), s, self.params());
            d
        });
        self.with(|m| {
            if let Some(old) = std::mem::replace(&mut m.queued, deck) {
                old.halt();
            }
        });
    }

    /// Makes the queued track the playing one at once (a skip to it), keeping
    /// what it has already loaded. False if `key` isn't the queued track.
    pub fn promote_queued(&self, key: &str, play: bool) -> bool {
        self.with(|m| {
            let deck = if m.queued.as_ref().is_some_and(|d| d.key == key) {
                m.queued.take()
            } else if m.standby.as_ref().is_some_and(|d| d.key == key) {
                m.standby.take()
            } else {
                return false;
            };
            for d in [m.queued.take(), m.standby.take()].into_iter().flatten() {
                d.halt();
            }
            if let Some(f) = m.fade.take() {
                f.incoming.halt();
            }
            if let Some(old) = std::mem::replace(&mut m.current, deck) {
                old.halt();
            }
            m.buffering = false;
            m.playing = play;
            true
        })
        .unwrap_or(false)
    }

    pub fn queued_key(&self) -> Option<String> {
        self.with(|m| m.queued.as_ref().map(|d| d.key.clone())).flatten()
    }

    pub fn play(&self) {
        self.with(|m| m.playing = m.current.is_some());
    }

    pub fn pause(&self) {
        self.with(|m| m.playing = false);
    }

    pub fn stop(&self) {
        self.with(|m| {
            m.playing = false;
            for d in [m.current.take(), m.queued.take(), m.standby.take(), m.fade.take().map(|f| f.incoming)].into_iter().flatten() {
                d.halt();
            }
        });
    }

    pub fn seek(&self, seconds: f64) {
        self.with(|m| {
            // A seek ends any blend: the incoming track becomes the one sought in.
            if let Some(f) = m.fade.take() {
                if let Some(old) = m.current.replace(f.incoming) {
                    old.halt();
                }
            }
            if let Some(d) = &m.current {
                *d.seek_to.lock() = Some(seconds.max(0.0));
                d.position.store(seconds.max(0.0).to_bits(), Ordering::Relaxed);
                d.space.notify_all();
            }
        });
    }

    pub fn set_volume(&self, gain: f32) {
        self.with(|m| m.volume = gain.clamp(0.0, 1.0));
    }

    pub fn set_sleep_gain(&self, gain: f32) {
        self.with(|m| m.sleep_gain = gain.clamp(0.0, 1.0));
    }

    pub fn set_transition(&self, t: Transition) {
        self.with(|m| m.transition = t);
    }

    pub fn set_dsp(&self, d: Dsp) {
        *self.dsp.lock() = d;
    }

    pub fn set_equalizer(&self, enabled: bool, freqs: &[f32], gains_db: &[f32], preamp_db: f32) {
        self.with(|m| m.eq.configure(enabled, freqs, gains_db, preamp_db));
    }

    /// Moves to another output device; the caller reloads the track at its position.
    pub fn set_device(&self, name: Option<String>) -> Result<()> {
        if let Some(cmd) = self.output.lock().take() {
            let _ = cmd.send(OutputCmd::Stop);
        }
        let (rate, dev, cmd) = start_output(name, self.mixer.clone(), self.events_tx.clone())?;
        *self.out_rate.lock() = rate;
        *self.device.lock() = dev;
        *self.output.lock() = Some(cmd);
        Ok(())
    }

    pub fn snapshot(&self) -> Snapshot {
        let rate = *self.out_rate.lock();
        let device = self.device.lock().clone();
        self.with(|m| {
            let cur = m.current.as_ref();
            Snapshot {
                key: cur.map(|d| d.key.clone()),
                position_sec: cur.map(|d| d.position()).unwrap_or(0.0),
                duration_sec: cur.and_then(|d| d.duration()),
                playing: m.playing,
                buffering: m.buffering,
                buffered_ahead_sec: cur.map(|d| d.buffered_frames() as f64 / rate as f64).unwrap_or(0.0),
                info: cur.and_then(|d| d.info.lock().clone()),
                device: device.clone(),
                output_rate: rate,
                blending: m.fade.as_ref().map(|f| (f.incoming.key.clone(), (f.done as f32 / f.total.max(1) as f32).min(1.0))),
                bpm: cur.and_then(|d| d.grid.lock().map(|g| g.bpm)),
            }
        })
        .unwrap_or_default()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
        if let Some(cmd) = self.output.lock().take() {
            let _ = cmd.send(OutputCmd::Stop);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A deck filled by hand, as a decoder thread would.
    fn deck(key: &str, seconds: f64, rate: u32, level: f32) -> Arc<Deck> {
        let spec = TrackSpec { key: key.into(), media: Media::File("x".into()), start_sec: 0.0, loudness_db: None, duration_hint: Some(seconds) };
        let d = Deck::new(&spec, &Dsp::default());
        let frames = (seconds * rate as f64) as usize;
        let mut ring = d.ring.lock();
        ring.chunks.push_back(Chunk { data: vec![level; frames * CHANNELS], read: 0, t0: 0.0, dt: 1.0 / rate as f64 });
        ring.frames = frames;
        drop(ring);
        d.finished.store(true, Ordering::Release);
        d
    }

    #[test]
    fn gapless_handover_within_one_buffer() {
        let (tx, rx) = unbounded();
        let mut m = Mixer::new(1000, tx);
        m.current = Some(deck("a", 0.1, 1000, 0.5));
        m.queued = Some(deck("b", 1.0, 1000, 0.25));
        m.playing = true;
        m.ramp = 1.0;
        let mut out = vec![0.0; 300 * CHANNELS];
        m.render(&mut out);
        // 100 frames of A, then B straight after.
        assert!((out[99 * 2] - 0.5).abs() < 1e-6);
        assert!((out[100 * 2] - 0.25).abs() < 1e-6);
        assert_eq!(rx.try_recv().unwrap(), Event::Advanced { key: "b".into() });
        assert_eq!(m.current.as_ref().unwrap().key, "b");
    }

    #[test]
    fn silent_edges_are_cut_but_sound_is_kept() {
        let frames = |v: &[f32]| v.iter().flat_map(|x| [*x, *x]).collect::<Vec<f32>>();
        assert_eq!(silent_lead(&frames(&[0.0, 0.00005, 0.3, 0.0])), 2);
        assert_eq!(silent_tail(&frames(&[0.3, 0.0, 0.0, 0.0])), 3);
        // The tail spans two chunks; 0.001 (−60 dB) is sound and stays.
        let mut ring = Ring { chunks: VecDeque::new(), frames: 6, generation: 0 };
        ring.chunks.push_back(Chunk { data: frames(&[0.5, 0.001, 0.0]), read: 0, t0: 0.0, dt: 0.0 });
        ring.chunks.push_back(Chunk { data: frames(&[0.0, 0.0, 0.0]), read: 0, t0: 0.0, dt: 0.0 });
        assert_eq!(trim_ring_tail(&mut ring, 10), 4);
        assert_eq!(ring.frames, 2);
        assert_eq!(ring.chunks.len(), 1);
        assert_eq!(ring.chunks[0].data, frames(&[0.5, 0.001]));
        // At most `max` frames go.
        let mut ring = Ring { chunks: VecDeque::new(), frames: 4, generation: 0 };
        ring.chunks.push_back(Chunk { data: frames(&[0.5, 0.0, 0.0, 0.0]), read: 0, t0: 0.0, dt: 0.0 });
        assert_eq!(trim_ring_tail(&mut ring, 2), 2);
        assert_eq!(ring.chunks[0].data.len(), 2 * CHANNELS);
    }

    #[test]
    fn ends_when_nothing_is_queued() {
        let (tx, rx) = unbounded();
        let mut m = Mixer::new(1000, tx);
        m.current = Some(deck("a", 0.05, 1000, 0.5));
        m.playing = true;
        let mut out = vec![0.0; 100 * CHANNELS];
        m.render(&mut out);
        assert!(!m.playing);
        assert_eq!(rx.try_recv().unwrap(), Event::Ended { key: "a".into() });
    }

    #[test]
    fn crossfade_blends_equal_power() {
        let (tx, rx) = unbounded();
        let mut m = Mixer::new(1000, tx);
        m.transition = Transition::Crossfade(1.0);
        m.current = Some(deck("a", 3.0, 1000, 0.5));
        m.queued = Some(deck("b", 3.0, 1000, 0.5));
        m.playing = true;
        m.ramp = 1.0;
        let mut out = vec![0.0; 1000 * CHANNELS];
        m.render(&mut out); // 0..1 s of A
        m.render(&mut out); // 1..2 s of A; the blend starts at 2 s
        assert!(m.fade.is_none());
        m.render(&mut out[..2]); // one frame to cross the start
        m.render(&mut out);
        assert!(m.fade.is_some() || m.current.as_ref().unwrap().key == "b");
        assert_eq!(rx.try_iter().find(|e| matches!(e, Event::Advanced { .. })), Some(Event::Advanced { key: "b".into() }));
        // Mid-blend, equal power keeps the sum near 0.5·(cos+sin) ≥ 0.5.
        assert!(out.iter().all(|s| *s >= 0.49 && *s <= 0.71), "{:?}", &out[..4]);
    }

    #[test]
    fn decodes_a_wav_end_to_end() {
        // Write a 0.5 s 440 Hz WAV and decode it through a real deck thread.
        let dir = std::env::temp_dir().join(format!("bc-audio-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tone.wav");
        let rate = 22_050u32;
        let n = rate / 2;
        let mut wav = Vec::new();
        let data_len = n * 2;
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 2).to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..n {
            let s = ((2.0 * std::f32::consts::PI * 440.0 * i as f32 / rate as f32).sin() * 12_000.0) as i16;
            wav.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::write(&path, wav).unwrap();

        let (tx, rx) = unbounded();
        let spec = TrackSpec { key: "t".into(), media: Media::File(path), start_sec: 0.0, loudness_db: None, duration_hint: None };
        let deck = Deck::new(&spec, &Dsp::default());
        spawn_decoder(deck.clone(), spec, DeckParams { out_rate: 44_100, dsp: Arc::new(Mutex::new(Dsp::default())), events: tx });
        let loaded = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        match loaded {
            Event::Loaded { info, .. } => {
                assert_eq!(info.sample_rate_hz, rate);
                assert_eq!(info.bit_depth, Some(16));
                assert!((info.duration_sec.unwrap() - 0.5).abs() < 0.01);
            }
            other => panic!("{other:?}"),
        }
        for _ in 0..100 {
            if deck.finished.load(Ordering::Acquire) {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        // Resampled 2×: about 22,050 output frames.
        let frames = deck.buffered_frames();
        assert!((frames as i64 - 22_050).abs() < 600, "{frames}");
        let _ = std::fs::remove_dir_all(dir);
    }
}
