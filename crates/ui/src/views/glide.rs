//! Moving an element by a fraction of a pixel.
//!
//! gpui snaps every element's position to a whole device pixel, so text moved
//! through layout (`.top(px(y))`) climbs a pixel at a time, and the slow tail
//! of an ease-out reads as a low frame rate. A browser moves a transformed
//! layer by fractions of a pixel. [`glide`] does that: it lays its child out
//! where it would sit at rest, then shifts it by an offset that isn't snapped
//! (`Window::with_unsnapped_offset`, in `vendor/gpui-pre`), and the glyphs are
//! placed at quarter pixels on both axes.

use std::panic::Location;

use gpui_kit::*;

pub struct Glide {
    child: AnyElement,
    offset: Point<Pixels>,
}

/// `child`, drawn `dy` pixels lower (or higher) than layout puts it.
pub fn glide(child: impl IntoElement, dy: f32) -> Glide {
    glide_xy(child, 0.0, dy)
}

/// `child`, drawn `dx` pixels right and `dy` lower than layout puts it.
pub fn glide_xy(child: impl IntoElement, dx: f32, dy: f32) -> Glide {
    Glide { child: child.into_any_element(), offset: point(px(dx), px(dy)) }
}

impl Element for Glide {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        let offset = self.offset;
        window.with_unsnapped_offset(offset, |window| {
            self.child.prepaint(window, cx);
        });
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.child.paint(window, cx);
    }
}
