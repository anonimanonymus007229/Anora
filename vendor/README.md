# Vendored crates

## gpui-pre 0.3.16

An unmodified copy of `gpui-pre` 0.3.16 from crates.io, with one change in
`src/text_system.rs`: `SUBPIXEL_VARIANTS_Y` is 4 instead of 1.

Upstream rounds every glyph's vertical position to a whole device pixel, so
text that moves slowly up or down (the lyrics' line glide, whose ease-out has
a long tail) jumps a pixel every few frames, which reads as a low frame rate.
With four vertical variants it moves in quarter-pixel steps, like a browser's
composited layers. The Windows rasteriser (`gpui-pre-windows`, DirectWrite)
already offsets glyphs by `subpixel_variant.y`.

And one addition in `src/window.rs`: `Window::paint_quad_unsnapped`, which
paints a quad at its exact fractional bounds. `paint_quad` snaps each edge to
a device pixel but keeps the exact corner radius, so a small circle whose size
animates (the lyrics' instrumental-break dots) wobbles between a circle, an
oval and a rounded square.

And `Window::with_unsnapped_offset`: layout snaps every element's position
to a whole device pixel (`layout_bounds`, and `element_offset` too), so text
moved through layout still climbs a pixel at a time however finely its
glyphs could be placed. This offset is added after the snapping; the lyrics
wrap each line's glide in it (`ui/src/views/glide.rs`).

And smooth wheel scrolling (`gestures.rs` `OngoingScroll::add_smooth` /
`step_smooth`, used in `elements/div.rs`): a mouse wheel notch is travelled
over about 180 ms instead of in one jump, in every scrolling container.
Touchpad scrolling, already smooth, applies at once as before.

To update: copy the new release over this folder and make the same change.

## No-drag over clickable things (`src/window.rs`, `src/elements/div.rs`)

A `WindowControlArea::Drag` gives way to anything clickable under the pointer
(click or drag handlers, a non-arrow cursor), as Electron's `no-drag` does for
buttons and inputs: `Frame::no_drag_hitboxes`, replayed for cached views like
cursor styles. Without it, the title bar's drag strip swallowed clicks on
everything drawn in the top 32px.

And a browser-style window zoom (`Window::set_zoom` / `zoom`, used by
Ctrl +/−/0): the scale factor becomes the display's times the zoom, the
layout viewport shrinks by the zoom, and incoming pointer positions (and
IME bounds going out) are mapped between the two, so the layout, hit-testing
and the title bar's drag strip stay right at every size and text is
rasterised sharp at the new size.

## Overlay em (`src/window.rs`, `src/elements/deferred.rs`)

`Window::set_deferred_rem_scale` scales the em used to lay out and draw
everything inside `deferred` (gpui-component's menus and popovers are sized
in rems), so Sonora's context menus are a little larger without growing the
switches and fields drawn in the window itself. Always taken from the
window's own em, so nested overlays aren't scaled twice.
