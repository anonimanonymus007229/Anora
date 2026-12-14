//! Middle-click scrolling, as browsers do it: press the wheel and move away
//! from that spot, and whatever is under it scrolls, faster the further the
//! pointer goes. A quick click keeps it going until the next click; holding
//! the wheel down scrolls only while held.

use std::cell::Cell;
use std::time::{Duration, Instant};

use gpui_kit::*;

use crate::app::Sonora;

pub struct AutoScroll {
    origin: Point<Pixels>,
    pointer: Point<Pixels>,
    started: Instant,
    /// The button was let go after a quick click: keep going until a click.
    sticky: bool,
}

/// Pixels around the starting spot that don't scroll.
const DEAD_ZONE: f32 = 12.0;

thread_local! {
    /// Set while Sonora feeds its own scroll events, so they aren't taken for
    /// the wheel (which would end the scrolling).
    static FEEDING: Cell<bool> = const { Cell::new(false) };
}

/// Pixels a second for a pointer `distance` px from the start: slow near it,
/// quick further away (300 px off is about 3 000 px/s).
fn speed(distance: f32) -> f32 {
    let d = (distance.abs() - DEAD_ZONE).max(0.0);
    (d * 4.0 + d * d * 0.02) * distance.signum()
}

impl Sonora {
    pub fn autoscrolling(&self) -> bool {
        self.autoscroll.is_some()
    }

    pub fn stop_autoscroll(&mut self, cx: &mut Context<Self>) {
        if self.autoscroll.take().is_some() {
            cx.notify();
        }
    }

    fn start_autoscroll(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.autoscroll = Some(AutoScroll { origin: at, pointer: at, started: Instant::now(), sticky: false });
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let mut last = Instant::now();
            loop {
                cx.background_executor().timer(Duration::from_millis(8)).await;
                let Ok(Some((origin, dy))) = this.read_with(cx, |this, _| this.autoscroll.as_ref().map(|a| (a.origin, f32::from(a.pointer.y - a.origin.y)))) else {
                    break;
                };
                let now = Instant::now();
                let dt = (now - last).as_secs_f32().min(0.05);
                last = now;
                let step = speed(dy) * dt;
                if step == 0.0 {
                    continue;
                }
                let _ = cx.update(|window, cx| {
                    // Events are given in the window's own (zoomed) pixels.
                    let z = window.zoom();
                    let event = ScrollEvent {
                        position: point(origin.x * z, origin.y * z),
                        // Content moves up as the pointer goes down, like the wheel.
                        delta: ScrollDelta::Pixels(point(px(0.0), px(-step))),
                        ..Default::default()
                    };
                    FEEDING.with(|f| f.set(true));
                    window.dispatch_event(PlatformInput::Scroll(event), cx);
                    FEEDING.with(|f| f.set(false));
                });
            }
        })
        .detach();
    }

    /// The listeners (on every frame, ahead of everything) and the marker
    /// drawn where the scrolling started.
    pub fn render_autoscroll(&self, cx: &mut Context<Self>) -> AnyElement {
        let app = cx.entity().downgrade();
        let listeners = canvas(|_, _, _| {}, move |_, _, window, _| {
            let down = app.clone();
            window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let _ = down.update(cx, |this, cx| {
                    if this.autoscroll.is_some() {
                        // Any click ends it, and does nothing else.
                        this.stop_autoscroll(cx);
                        cx.stop_propagation();
                    } else if ev.button == MouseButton::Middle {
                        this.start_autoscroll(ev.position, window, cx);
                        cx.stop_propagation();
                    }
                });
            });
            let up = app.clone();
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture || ev.button != MouseButton::Middle {
                    return;
                }
                let _ = up.update(cx, |this, cx| {
                    let Some(a) = this.autoscroll.as_mut() else { return };
                    let moved = f32::from((a.pointer.y - a.origin.y).abs()) > DEAD_ZONE;
                    if a.sticky {
                        return;
                    }
                    // Held and moved: stop on release. A quick click: keep going.
                    if moved || a.started.elapsed() > Duration::from_millis(400) {
                        this.stop_autoscroll(cx);
                    } else {
                        a.sticky = true;
                    }
                });
            });
            let mv = app.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let _ = mv.update(cx, |this, cx| {
                    if let Some(a) = this.autoscroll.as_mut() {
                        a.pointer = ev.position;
                        cx.notify();
                    }
                });
            });
            let wheel = app.clone();
            window.on_mouse_event(move |_: &ScrollEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture || FEEDING.with(|f| f.get()) {
                    return;
                }
                // Turning the wheel takes over.
                let _ = wheel.update(cx, |this, cx| this.stop_autoscroll(cx));
            });
        })
        .absolute()
        .size_0();

        let Some(a) = self.autoscroll.as_ref() else {
            return listeners.into_any_element();
        };
        let p = self.palette;
        let dy = f32::from(a.pointer.y - a.origin.y);
        let lit = |on: bool| if on { p.primary } else { p.secondary.opacity(0.6) };
        let marker = div()
            .absolute()
            .left(a.origin.x - px(16.0))
            .top(a.origin.y - px(16.0))
            .size(px(32.0))
            .rounded_full()
            .bg(p.page_bg.opacity(0.92))
            .border_1()
            .border_color(p.secondary.opacity(0.5))
            .shadow_md()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(crate::views::widgets::svg_icon("chevron-up", 12.0, lit(dy < -DEAD_ZONE)))
            .child(crate::views::widgets::svg_icon("chevron-down", 12.0, lit(dy > DEAD_ZONE)));
        div()
            .absolute()
            .inset_0()
            .cursor(if dy < -DEAD_ZONE { CursorStyle::ResizeUp } else if dy > DEAD_ZONE { CursorStyle::ResizeDown } else { CursorStyle::ResizeUpDown })
            .child(listeners)
            .child(deferred(marker).with_priority(3))
            .into_any_element()
    }
}
