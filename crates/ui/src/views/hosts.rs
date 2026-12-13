//! Separate views for the parts of the window that redraw at different rates.
//!
//! gpui rebuilds a view's whole subtree when it is notified. With everything
//! in one view, every lyric frame and every playhead tick rebuilt the sidebar
//! and the whole page with all its artwork, 60 times a second. Each part here
//! is its own view that draws from `Sonora`:
//!
//! - the page and the sidebar are cached: they rebuild only when `Sonora`
//!   itself is notified (a real change), never for animation frames;
//! - the pill, the side panel and the full-screen player redraw on their own
//!   frames and on the playhead tick, which no longer notifies `Sonora`.

use gpui_kit::*;

use crate::app::Sonora;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Page,
    Sidebar,
    Pill,
    SidePanel,
    FullScreen,
}

pub struct Host {
    app: WeakEntity<Sonora>,
    part: Part,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(app) = self.app.upgrade() else { return div().into_any_element() };
        let part = self.part;
        let started = std::time::Instant::now();
        // Requests for frames made while drawing go to this view (the one being drawn).
        let element = app.update(cx, |a, cx| a.render_part(part, window, cx));
        if part == Part::FullScreen {
            meter::frame(started.elapsed());
        }
        element
    }
}

/// `SONORA_FPS=1`: logs the full-screen player's frames per second and how
/// long building each one took, once a second.
pub mod meter {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    struct Meter {
        since: Instant,
        frames: u32,
        build: Duration,
        worst_gap: Duration,
        last: Instant,
    }

    static METER: Mutex<Option<Meter>> = Mutex::new(None);

    /// Logs a slow stretch of UI-thread work (with `SONORA_FPS`).
    pub fn slow(what: &str, took: Duration) {
        if std::env::var_os("SONORA_FPS").is_some() && took >= Duration::from_millis(4) {
            log::info!("slow on the UI thread: {what} took {:.1} ms", took.as_secs_f64() * 1000.0);
        }
    }

    pub fn frame(build: Duration) {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| std::env::var_os("SONORA_FPS").is_some()) {
            return;
        }
        let now = Instant::now();
        let mut slot = METER.lock().unwrap();
        let m = slot.get_or_insert(Meter { since: now, frames: 0, build: Duration::ZERO, worst_gap: Duration::ZERO, last: now });
        m.frames += 1;
        m.build += build;
        m.worst_gap = m.worst_gap.max(now - m.last);
        m.last = now;
        let span = now - m.since;
        if span >= Duration::from_secs(1) {
            log::info!(
                "full screen: {:.1} fps, build {:.2} ms avg, worst gap {:.1} ms",
                m.frames as f64 / span.as_secs_f64(),
                m.build.as_secs_f64() * 1000.0 / m.frames.max(1) as f64,
                m.worst_gap.as_secs_f64() * 1000.0
            );
            *slot = Some(Meter { since: now, frames: 0, build: Duration::ZERO, worst_gap: Duration::ZERO, last: now });
        }
    }
}

pub struct Hosts {
    pub page: Entity<Host>,
    pub sidebar: Entity<Host>,
    pub pill: Entity<Host>,
    pub side_panel: Entity<Host>,
    pub full_screen: Entity<Host>,
}

impl Hosts {
    pub fn new(cx: &mut Context<Sonora>) -> Self {
        let entity = cx.entity();
        let app = entity.downgrade();
        let mut host = |part: Part| {
            let app = app.clone();
            let entity = entity.clone();
            cx.new(move |cx| {
                // A change to the app redraws every part. The playhead's own ticks
                // only reach the player's parts (`notify_playhead`).
                cx.observe(&entity, |_, _, cx| cx.notify()).detach();
                Host { app, part }
            })
        };
        Self {
            page: host(Part::Page),
            sidebar: host(Part::Sidebar),
            pill: host(Part::Pill),
            side_panel: host(Part::SidePanel),
            full_screen: host(Part::FullScreen),
        }
    }
}

impl Sonora {
    /// Redraws what shows the playhead (the pill, the panels, full screen)
    /// without rebuilding the page.
    pub fn notify_playhead(&mut self, cx: &mut Context<Self>) {
        match &self.hosts {
            Some(h) => {
                let ids = [h.pill.entity_id(), h.side_panel.entity_id(), h.full_screen.entity_id()];
                let app: &mut App = cx;
                for id in ids {
                    app.notify(id);
                }
            }
            None => cx.notify(),
        }
    }
}
