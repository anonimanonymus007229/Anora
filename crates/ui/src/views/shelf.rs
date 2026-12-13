//! Horizontal shelves as the web lays them out (`components/shelf.ts`,
//! `ShelfView.tsx`): a column count per window width, columns sized to fill
//! the page exactly, and Apple's hover arrows that page by a screen of
//! columns. A mouse wheel scrolls the page, never the shelf (a browser only
//! scrolls a row sideways for sideways input); a trackpad's sideways swipe
//! still moves it.

use std::time::Instant;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::Sonora;
use crate::assets::icon;
use crate::theme::{TypeExt as _, size, ty};

/// What a shelf holds (Apple's letters in the web's comments).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShelfKind {
    Square,
    Tracks,
    Video,
    Circle,
}

impl ShelfKind {
    /// (columns at s/m/l/xl, width under 1000px)
    fn spec(self) -> ([usize; 4], f32) {
        match self {
            ShelfKind::Square => ([4, 5, 6, 6], 144.0),
            ShelfKind::Tracks => ([2, 3, 4, 4], 270.0),
            ShelfKind::Video => ([3, 4, 5, 5], 200.0),
            ShelfKind::Circle => ([6, 8, 10, 10], 118.0),
        }
    }
}

/// A shelf's sideways position: gliding from `from` to `to` since `at`.
#[derive(Clone, Copy, Debug)]
pub struct ShelfMotion {
    from: f32,
    to: f32,
    at: Instant,
}

/// The web's `scroll-behavior: smooth` takes about this long.
const GLIDE_MS: f32 = 450.0;

impl ShelfMotion {
    fn now(&self) -> f32 {
        let t = (self.at.elapsed().as_secs_f32() * 1000.0 / GLIDE_MS).clamp(0.0, 1.0);
        self.from + (self.to - self.from) * crate::motion::ease_out_panel()(t)
    }

    fn moving(&self) -> bool {
        self.at.elapsed().as_secs_f32() * 1000.0 < GLIDE_MS
    }
}

impl Sonora {
    /// The page's content width and side gutter, as last laid out.
    pub fn page_box(&self) -> (f32, f32) {
        (self.page_layout.0.max(200.0), self.page_layout.1)
    }

    /// Column width and gap for a shelf of `kind` at the current window width.
    pub fn shelf_columns(&self, kind: ShelfKind) -> (f32, f32) {
        let (cols, xs) = kind.spec();
        let vw = self.page_layout.2;
        if vw < 1000.0 {
            return (xs, 10.0);
        }
        let n = if vw >= 1940.0 { cols[3] } else if vw >= 1580.0 { cols[2] } else if vw >= 1260.0 { cols[1] } else { cols[0] } as f32;
        let (width, _) = self.page_box();
        let gap = 20.0;
        (((width - (n - 1.0) * gap) / n).floor(), gap)
    }

    fn shelf_offset(&self, key: &str) -> f32 {
        self.shelf_scroll.get(key).map(ShelfMotion::now).unwrap_or(0.0)
    }

    fn shelf_go(&mut self, key: SharedString, to: f32, glide: bool) {
        let from = self.shelf_offset(&key);
        let at = if glide { Instant::now() } else { Instant::now() - std::time::Duration::from_secs(1) };
        self.shelf_scroll.insert(key, ShelfMotion { from, to, at });
    }
}

/// A row of `columns`, each `col` wide with `gap` between, that bleeds into
/// the page's gutters and pages sideways with the hover arrows.
pub fn shelf_scroller(app: &mut Sonora, key: impl Into<SharedString>, columns: Vec<AnyElement>, col: f32, gap: f32, cx: &mut Context<Sonora>) -> AnyElement {
    let items = columns.into_iter().enumerate().map(|(i, c)| (c, col, if i == 0 { 0.0 } else { gap })).collect();
    shelf_row(app, key, items, cx)
}

/// The same row with items of their own widths: (item, width, space before it).
pub fn shelf_row(app: &mut Sonora, key: impl Into<SharedString>, items: Vec<(AnyElement, f32, f32)>, cx: &mut Context<Sonora>) -> AnyElement {
    let key: SharedString = key.into();
    let p = app.palette;
    let (width, gutter) = app.page_box();
    // Where each item starts: the snap points.
    let mut stops: Vec<f32> = Vec::with_capacity(items.len());
    let mut x = 0.0;
    for (_, w, before) in &items {
        x += before;
        stops.push(x);
        x += w;
    }
    let total = x;
    let max = (total - width).max(0.0);
    let stops = std::rc::Rc::new(stops);
    let motion = app.shelf_scroll.get(&key).copied();
    let offset = motion.map(|m| m.now()).unwrap_or(0.0).clamp(0.0, max);
    if motion.is_some_and(|m| m.moving()) {
        app.page_frames = true;
    }
    let at_start = offset <= 2.0;
    let at_end = offset >= max - 2.0;
    let arrow = |id: &'static str, glyph: &'static str, dir: f32, hidden: bool, left: bool, cx: &mut Context<Sonora>| {
        let group = key.clone();
        let key = key.clone();
        let stops = stops.clone();
        div()
            .id(id)
            .absolute()
            .top(px(15.0))
            .bottom(px(15.0))
            .when(left, |d| d.left(px(6.0)))
            .when(!left, |d| d.right(px(6.0)))
            .flex()
            .items_center()
            .child(
                div()
                    .id(id)
                    .w(px(28.0))
                    .h(px(52.0))
                    .rounded_full()
                    .bg(p.thin_material)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_color(p.secondary)
                    .hover(|s| s.text_color(p.primary))
                    .child(svg().path(icon(glyph)).size(px(20.0)).text_color(p.secondary))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let now = this.shelf_offset(&key);
                        // Page by a screen of columns, landing on a column (the web's snap).
                        let want = now + dir * width;
                        let snapped = stops.iter().copied().min_by(|a, b| (a - want).abs().total_cmp(&(b - want).abs())).unwrap_or(want);
                        // Never stay put: a step that rounds back to here takes the next stop.
                        let snapped = if (snapped - now).abs() < 1.0 { want } else { snapped };
                        this.shelf_go(key.clone(), snapped.clamp(0.0, max), true);
                        cx.stop_propagation();
                        cx.notify();
                    })),
            )
            .opacity(0.0)
            .when(!hidden, |d| d.group_hover(group, |s| s.opacity(1.0)))
            .when(hidden, |d| d.invisible())
    };
    let show_arrows = app.page_layout.2 >= 1000.0;
    let left = arrow("shelf-prev", "chevron-left", -1.0, at_start, true, cx);
    let right = arrow("shelf-next", "chevron-right", 1.0, at_end, false, cx);
    let scroll_key = key.clone();
    div()
        .id(ElementId::Name(key.clone()))
        .group(key.clone())
        .relative()
        .mx(px(-gutter))
        .my(px(-15.0))
        .child(
            div()
                .id(ElementId::Name(format!("{key}-clip").into()))
                .overflow_hidden()
                .px(px(gutter))
                .py(px(15.0))
                .child(div().relative().left(px(-offset)).flex().items_start().children(items.into_iter().map(|(el, w, before)| div().flex_none().w(px(w)).ml(px(before)).child(el))))
                // Sideways swipes move the row; up and down go on to the page.
                .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                    let d = ev.delta.pixel_delta(px(20.0));
                    let (dx, dy) = (f32::from(d.x), f32::from(d.y));
                    if dx.abs() > dy.abs() && dx != 0.0 {
                        let now = this.shelf_offset(&scroll_key);
                        this.shelf_go(scroll_key.clone(), (now - dx).clamp(0.0, max), false);
                        cx.stop_propagation();
                        cx.notify();
                    }
                })),
        )
        .when(show_arrows && max > 0.0, |d| d.child(left).child(right))
        .into_any_element()
}

/// A shelf's title: a link with a chevron when there's a page behind it.
pub fn shelf_title(app: &Sonora, id: impl Into<ElementId>, title: SharedString, on_open: Option<Box<dyn Fn(&mut Sonora, &mut Window, &mut Context<Sonora>)>>, cx: &mut Context<Sonora>) -> AnyElement {
    let p = app.palette;
    let linked = on_open.is_some();
    let id = id.into();
    div()
        .id(id.clone())
        .group("shelf-title")
        .mb(px(14.0))
        .min_h(px(22.0))
        .flex()
        .items_center()
        .gap(px(2.0))
        .ty(ty::TITLE_2_EMPHASIZED)
        .text_color(p.primary)
        .child(title)
        .when(linked, |d| {
            d.cursor_pointer().child(
                svg()
                    .path(icon("chevron-right"))
                    .size(px(18.0))
                    .text_color(p.secondary)
                    .group_hover("shelf-title", |s| s.text_color(p.primary)),
            )
        })
        .when_some(on_open, |d, f| d.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| f(this, window, cx))))
        .into_any_element()
}

/// The page width the shelves fill, for `render_part`.
pub fn page_layout(window: &Window, panel_open: bool) -> (f32, f32, f32, f32) {
    let vw = f32::from(window.viewport_size().width);
        let gutter = if vw > 1000.0 { size::GUTTER } else { size::GUTTER_NARROW };
    let page = vw - size::NAV_WIDTH - if panel_open { size::SIDE_PANEL } else { 0.0 };
    (page - gutter * 2.0, gutter, vw, f32::from(window.viewport_size().height))
}
