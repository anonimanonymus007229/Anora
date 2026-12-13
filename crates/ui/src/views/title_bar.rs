//! The frameless window's title bar (web `AppShell` drag region and
//! `WindowControls`): an invisible 32px strip along the top that moves the
//! window, and minimise / maximise / close at the top right, 44px square, in
//! the page's colours (the artist page's tint included).
//!
//! On Windows the strip and the buttons are native hit areas
//! (`window_control_area`), so the system handles them: drag, double-click to
//! maximise, Aero Snap, and the snap layouts flyout over maximise. On Linux the
//! buttons act themselves. macOS keeps its own traffic lights, as the web does.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::widgets::svg_icon;
use crate::app::Sonora;

/// The drag strip's height (web: `h-8`).
pub const DRAG_HEIGHT: f32 = 32.0;
/// One control's side (web: `size-11`).
pub const CONTROL: f32 = 44.0;

/// Whether the app draws its own minimise / maximise / close.
pub fn draws_controls() -> bool {
    cfg!(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))
}

/// Paints `child` above the title bar, so it takes its own clicks there
/// (Electron's `app-region: no-drag`). Give it `.occlude()` so the drag strip
/// under it doesn't count.
pub fn above_title_bar(child: impl IntoElement) -> Deferred {
    deferred(child).with_priority(2)
}

#[derive(Clone, Copy)]
enum Control {
    Minimize,
    Maximize,
    Close,
}

impl Sonora {
    pub fn render_title_bar(&self, window: &Window) -> AnyElement {
        // In OS full screen there's no window to move or resize.
        if window.is_fullscreen() {
            return div().into_any_element();
        }
        // The controls take the colours of what's under them: the full-screen
        // player is always dark; a tinted page lends its tint.
        let p = if self.full_screen.is_some() {
            crate::theme::Palette::for_mode(true)
        } else if let Some((tint, dark)) = self.page_tint {
            super::artist::tinted(self.palette, tint, dark)
        } else {
            self.palette
        };
        let red = hsla(0.0, 0.84, 0.55, 1.0);
        let button = |control: Control| {
            let (id, icon, size, area) = match control {
                Control::Minimize => ("win-min", "window-minus", 16.0, WindowControlArea::Min),
                Control::Maximize => ("win-max", "window-square", 13.0, WindowControlArea::Max),
                Control::Close => ("win-close", "window-x", 16.0, WindowControlArea::Close),
            };
            let close = matches!(control, Control::Close);
            let lit = if close { white() } else { p.primary };
            div()
                .id(id)
                .group(id)
                .size(px(CONTROL))
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.secondary)
                .when(!close, |d| d.hover(move |s| s.bg(p.quinary).text_color(p.primary)))
                .when(close, |d| d.hover(move |s| s.bg(red).text_color(white())))
                .when(cfg!(target_os = "windows"), |d| d.window_control_area(area))
                .when(!cfg!(target_os = "windows"), |d| {
                    d.on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        match control {
                            Control::Minimize => window.minimize_window(),
                            Control::Maximize => window.zoom_window(),
                            Control::Close => window.remove_window(),
                        }
                    })
                })
                .child(svg_icon(icon, size, p.secondary).group_hover(id, move |s| s.text_color(lit)))
        };
        let bar = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(DRAG_HEIGHT))
            .child(
                div()
                    .id("title-drag")
                    .absolute()
                    .inset_0()
                    .window_control_area(WindowControlArea::Drag)
                    .when(!cfg!(target_os = "windows"), |d| {
                        d.on_mouse_down(MouseButton::Left, |ev, window, _| {
                            if ev.click_count == 2 {
                                window.zoom_window();
                            } else {
                                window.start_window_move();
                            }
                        })
                    }),
            )
            .when(draws_controls(), |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .right_0()
                        .flex()
                        .occlude()
                        .child(button(Control::Minimize))
                        .child(button(Control::Maximize))
                        .child(button(Control::Close)),
                )
            });
        // Over everything (web `--z-web-chrome`), but under what asks to be above it.
        deferred(bar).with_priority(1).into_any_element()
    }
}
