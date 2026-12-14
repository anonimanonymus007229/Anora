//! The pages' scroll bar: a thin overlay thumb on the right edge (macOS and
//! Apple Music style). It shows while the page scrolls or the pointer is near
//! it, fades a moment later, thickens under the pointer, drags, and a click
//! on its track moves a page.

use std::time::Instant;

use gpui_kit::*;

use crate::app::Sonora;

#[derive(Default)]
pub struct PageBar {
    /// The scroll offset last drawn, to notice scrolling.
    last: f32,
    /// When it last had a reason to show.
    shown_at: Option<Instant>,
    hover: bool,
    /// Pointer y and scroll offset where a thumb drag began.
    drag: Option<(f32, f32)>,
}

/// Shown this long after the last scroll, then faded over `FADE`.
const LINGER: f32 = 1.0;
const FADE: f32 = 0.3;
const MIN_THUMB: f32 = 32.0;
/// The track's inset from the page's top and bottom.
const INSET: f32 = 4.0;

impl Sonora {
    /// The bar over the page's right edge; `None` when the page fits.
    pub fn page_scrollbar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let viewport = f32::from(self.page_scroll.bounds().size.height);
        let max = f32::from(self.page_scroll.max_offset().y);
        let offset = f32::from(-self.page_scroll.offset().y).clamp(0.0, max.max(0.0));
        let bar = &mut self.page_bar;
        if (offset - bar.last).abs() > 0.5 {
            bar.last = offset;
            bar.shown_at = Some(Instant::now());
        }
        if max <= 1.0 || viewport <= 0.0 {
            return None;
        }
        let held = bar.hover || bar.drag.is_some();
        let since = bar.shown_at.map(|t| t.elapsed().as_secs_f32()).unwrap_or(f32::MAX);
        let opacity = if held { 1.0 } else { (1.0 - (since - LINGER) / FADE).clamp(0.0, 1.0) };
        if !held && opacity > 0.0 {
            window.request_animation_frame();
        }
        let track = (viewport - 2.0 * INSET).max(MIN_THUMB);
        let thumb = (track * viewport / (viewport + max)).max(MIN_THUMB).min(track);
        let travel = (track - thumb).max(1.0);
        let top = INSET + offset / max * travel;
        let p = self.palette;
        let wide = held;

        let mut strip = div()
            .id("page-scrollbar")
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(14.0))
            .on_hover(cx.listener(|this, on: &bool, _, cx| {
                this.page_bar.hover = *on;
                this.page_bar.shown_at = Some(Instant::now());
                cx.notify();
            }))
            // A click on the track moves a page towards it.
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                let bounds = this.page_scroll.bounds();
                let y = f32::from(ev.position.y - bounds.origin.y);
                let page = f32::from(bounds.size.height) * 0.9;
                let to = if y < top { offset - page } else { offset + page };
                this.page_scroll.set_offset(point(px(0.0), px(-to.clamp(0.0, max))));
                this.page_bar.shown_at = Some(Instant::now());
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .id("page-scrollbar-thumb")
                    .absolute()
                    .top(px(top))
                    .h(px(thumb))
                    .right(px(if wide { 3.0 } else { 4.0 }))
                    .w(px(if wide { 8.0 } else { 6.0 }))
                    .rounded_full()
                    .bg(p.primary.opacity(if wide { 0.5 } else { 0.32 }))
                    .opacity(opacity)
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        this.page_bar.drag = Some((f32::from(ev.position.y), offset));
                        cx.stop_propagation();
                        cx.notify();
                    })),
            );
        // While the thumb is held, follow the pointer anywhere in the window.
        if self.page_bar.drag.is_some() {
            let app = cx.entity().downgrade();
            strip = strip.child(
                canvas(|_, _, _| {}, move |_, _, window, _| {
                    let mv = app.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        let _ = mv.update(cx, |this, cx| {
                            let Some((y0, from)) = this.page_bar.drag else { return };
                            let to = from + (f32::from(ev.position.y) - y0) / travel * max;
                            this.page_scroll.set_offset(point(px(0.0), px(-to.clamp(0.0, max))));
                            this.page_bar.shown_at = Some(Instant::now());
                            cx.notify();
                        });
                    });
                    let up = app.clone();
                    window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                            let _ = up.update(cx, |this, cx| {
                                this.page_bar.drag = None;
                                this.page_bar.shown_at = Some(Instant::now());
                                cx.notify();
                            });
                        }
                    });
                })
                .absolute()
                .size_0(),
            );
        }
        Some(strip.into_any_element())
    }
}
