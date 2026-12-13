//! The web build's design tokens (`web/app/src/styles/tokens.css`), light and
//! dark, as one palette the views read, and pushed into gpui-component's
//! `Theme` so its controls (inputs, menus, dialogs, switches) match.

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

/// `#rrggbbaa` → Hsla.
pub fn hex(v: u32) -> Hsla {
    rgba(v).into()
}

/// `#rrggbb` → Hsla.
pub fn hex6(v: u32) -> Hsla {
    rgb(v).into()
}

/// Every colour token of tokens.css, light and dark.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    pub page_bg: Hsla,
    pub primary: Hsla,
    pub secondary: Hsla,
    pub tertiary: Hsla,
    pub quaternary: Hsla,
    pub quinary: Hsla,
    pub primary_on_dark: Hsla,
    pub secondary_on_dark: Hsla,
    pub tertiary_on_dark: Hsla,
    pub key: Hsla,
    pub key_rollover: Hsla,
    pub key_pressed: Hsla,
    pub key_bg: Hsla,
    pub red: Hsla,
    pub green: Hsla,
    pub blue: Hsla,
    pub gray: Hsla,
    pub gray2: Hsla,
    pub gray3: Hsla,
    pub gray4: Hsla,
    pub gray5: Hsla,
    pub gray6: Hsla,
    pub divider: Hsla,
    pub vibrant_divider: Hsla,
    /// `--glassMaterialBackground`, as written (translucent).
    pub glass_tint: Hsla,
    /// The glass as it reads over the page: the web blurs the page behind a
    /// translucent tint; gpui has no backdrop blur, so the composite colour.
    pub glass: Hsla,
    pub glass_shadow: Hsla,
    /// `--glassMaterialInnerStroke` at `--glassMaterialInnerStrokeAlpha`.
    pub glass_stroke: Hsla,
    pub liquid_glass: Hsla,
    pub thin_material: Hsla,
    pub thick_material: Hsla,
    pub menu_bg: Hsla,
    pub header_material: Hsla,
    pub nav_selected: Hsla,
    /// `--tracklistHoverColor`.
    pub hover: Hsla,
    pub shelf_bg: Hsla,
    pub opaque_shelf: Hsla,
    pub lockup_hover: Hsla,
    pub joe: Hsla,
    pub scrim: Hsla,
    pub search_border: Hsla,
    pub segmented_bg: Hsla,
    pub segmented_selected: Hsla,
    pub pill_fg: Hsla,
    pub pill_bg: Hsla,
    pub radiosity: Hsla,
    pub dialog_shadow: Hsla,
    pub destructive: Hsla,
    /// `--containerInnerStroke` at `--containerInnerStrokeAlpha` (artwork's 0.5px rim).
    pub art_stroke: Hsla,
    pub skeleton: Hsla,
    pub skeleton_shimmer: Hsla,
    /// Kept for older call sites: the glass shadow.
    pub shadow: Hsla,
}

/// CSS `color-mix(in srgb, c amount, transparent)`.
pub fn mix(c: Hsla, amount: f32) -> Hsla {
    Hsla { a: c.a * amount, ..c }
}

/// `over` drawn at its alpha on an opaque `under`.
pub fn composite(over: Hsla, under: Hsla) -> Hsla {
    let (o, u) = (over.to_rgb(), under.to_rgb());
    let a = o.a;
    Rgba { r: o.r * a + u.r * (1.0 - a), g: o.g * a + u.g * (1.0 - a), b: o.b * a + u.b * (1.0 - a), a: 1.0 }.into()
}

impl Palette {
    pub fn light() -> Self {
        let page_bg = hex6(0xffffff);
        let glass_tint = hex(0xf5f5f78c);
        Self {
            dark: false,
            page_bg,
            primary: hex(0x000000e0),
            secondary: hex(0x0000008f),
            tertiary: hex(0x0000007a),
            quaternary: hex(0x0000001a),
            quinary: hex(0x0000000d),
            primary_on_dark: hex(0xffffffeb),
            secondary_on_dark: hex(0xffffffa3),
            tertiary_on_dark: hex(0xffffff66),
            key: hex6(0xd60017),
            key_rollover: hex6(0xa20000),
            key_pressed: hex6(0xbb0000),
            key_bg: hex6(0xd60017),
            red: hex6(0xff3b30),
            green: hex6(0x28cd41),
            blue: hex6(0x007aff),
            gray: hex6(0x8e8e93),
            gray2: hex6(0xaeaeb2),
            gray3: hex6(0xc7c7cc),
            gray4: hex6(0xd1d1d6),
            gray5: hex6(0xe5e5ea),
            gray6: hex6(0xf2f2f7),
            divider: hex(0x00000026),
            vibrant_divider: hex(0x3c3c434a),
            glass_tint,
            glass: composite(glass_tint, page_bg),
            glass_shadow: hex(0x0000001a),
            glass_stroke: hex(0x0000000d),
            liquid_glass: hex(0x0000000a),
            thin_material: hex(0xf6f6f67a),
            thick_material: hex(0xf6f6f6b8),
            menu_bg: composite(hex(0xffffffad), page_bg),
            header_material: hex(0xffffffcc),
            nav_selected: hex(0x3c3c431a),
            hover: hex(0x0000000f),
            shelf_bg: hex(0x0000000d),
            opaque_shelf: hex6(0xf2f2f2),
            lockup_hover: hex(0x3333334d),
            joe: hex6(0xebebeb),
            scrim: hex(0x00000073),
            search_border: hex(0x00000026),
            segmented_bg: hex(0x7676801f),
            segmented_selected: hex6(0xffffff),
            pill_fg: hex6(0xffffff),
            pill_bg: hex6(0x000000),
            radiosity: hex(0x0000001a),
            dialog_shadow: hex(0x00000040),
            destructive: hex6(0xff3b30),
            art_stroke: hex(0x0000001a),
            skeleton: hex(0x0000000f),
            skeleton_shimmer: hex(0xffffff99),
            shadow: hex(0x0000001a),
        }
    }

    pub fn dark() -> Self {
        let page_bg = hex6(0x1f1f1f);
        let glass_tint = hex(0x26262899);
        Self {
            dark: true,
            page_bg,
            primary: hex(0xffffffeb),
            secondary: hex(0xffffffa3),
            tertiary: hex(0xffffff66),
            quaternary: hex(0xffffff1a),
            quinary: hex(0xffffff0d),
            primary_on_dark: hex(0xffffffeb),
            secondary_on_dark: hex(0xffffffa3),
            tertiary_on_dark: hex(0xffffff66),
            key: hex6(0xfa586a),
            key_rollover: hex6(0xff5f7a),
            key_pressed: hex6(0xff4661),
            key_bg: hex6(0xfa233b),
            red: hex6(0xff453a),
            green: hex6(0x32d74b),
            blue: hex6(0x0a84ff),
            gray: hex6(0x98989d),
            gray2: hex6(0x636366),
            gray3: hex6(0x48484a),
            gray4: hex6(0x3a3a3c),
            gray5: hex6(0x2c2c2e),
            gray6: hex6(0x1c1c1e),
            divider: hex(0xffffff1a),
            vibrant_divider: hex(0xebebf530),
            glass_tint,
            glass: composite(glass_tint, page_bg),
            glass_shadow: hex(0x00000033),
            glass_stroke: hex(0xffffff40),
            liquid_glass: hex(0xffffff0f),
            thin_material: hex(0x28282880),
            thick_material: hex(0x282828b3),
            menu_bg: composite(hex(0x28282c6e), page_bg),
            header_material: hex(0x1e1e1ecc),
            nav_selected: hex(0xffffff0d),
            hover: hex(0xffffff0f),
            shelf_bg: hex(0xffffff0d),
            opaque_shelf: hex6(0x2b2b2b),
            lockup_hover: hex(0x3333334d),
            joe: hex6(0x323232),
            scrim: hex(0x00000073),
            search_border: hex(0xffffff26),
            segmented_bg: hex(0x7676803d),
            segmented_selected: hex6(0x636366),
            pill_fg: hex6(0x000000),
            pill_bg: hex6(0xffffff),
            radiosity: hex(0x0000004d),
            dialog_shadow: hex(0x0000008c),
            destructive: hex6(0xff3b30),
            art_stroke: hex(0xffffff40),
            skeleton: hex(0xffffff12),
            skeleton_shimmer: hex(0xffffff14),
            shadow: hex(0x00000033),
        }
    }

    pub fn for_mode(dark: bool) -> Self {
        if dark { Self::dark() } else { Self::light() }
    }

    /// The full-screen player's on-dark colours (`[data-full-screen]`).
    pub fn full_screen(self) -> Self {
        Self {
            dark: true,
            primary: self.primary_on_dark,
            secondary: self.secondary_on_dark,
            tertiary: self.tertiary_on_dark,
            quaternary: hex(0xffffff2e),
            quinary: hex(0xffffff1a),
            liquid_glass: hex(0xffffff0f),
            ..self
        }
    }
}

/// Sizes from tokens.css (`--web-navigation-width` etc.).
pub mod size {
    pub const NAV_WIDTH: f32 = 260.0;
    pub const GUTTER: f32 = 40.0;
    pub const GUTTER_NARROW: f32 = 25.0;
    pub const PILL_HEIGHT: f32 = 56.0;
    pub const PILL_MAX_WIDTH: f32 = 668.0;
    pub const PLAYER_BOTTOM: f32 = 20.0;
    pub const SIDE_PANEL: f32 = 300.0;
    pub const R_ART_SMALL: f32 = 5.0;
    pub const R_ART_MEDIUM: f32 = 7.0;
    pub const R_ART_LARGE: f32 = 10.0;
    pub const R_NAV: f32 = 8.0;
    pub const R_ROW: f32 = 6.0;
}

/// `font: <weight> <size>/<line-height>` presets from tokens.css.
#[derive(Clone, Copy)]
pub struct Type {
    pub weight: FontWeight,
    pub size: f32,
    pub line: f32,
}

pub mod ty {
    use super::Type;
    use gpui_kit::FontWeight;
    pub const fn t(w: f32, size: f32, line: f32) -> Type {
        Type { weight: FontWeight(w), size, line }
    }
    pub const HEADER_EMPHASIZED: Type = t(700.0, 34.0, 40.0);
    pub const LARGE_TITLE_EMPHASIZED: Type = t(700.0, 26.0, 32.0);
    pub const TITLE_1_EMPHASIZED: Type = t(700.0, 22.0, 26.0);
    pub const TITLE_2: Type = t(400.0, 17.0, 22.0);
    pub const TITLE_2_EMPHASIZED: Type = t(700.0, 17.0, 22.0);
    pub const TITLE_3: Type = t(400.0, 15.0, 20.0);
    pub const TITLE_3_EMPHASIZED: Type = t(600.0, 15.0, 20.0);
    pub const BODY: Type = t(400.0, 13.0, 16.0);
    pub const BODY_EMPHASIZED: Type = t(600.0, 13.0, 16.0);
    pub const BODY_TALL: Type = t(400.0, 13.0, 18.0);
    pub const HEADLINE: Type = t(700.0, 13.0, 16.0);
    pub const CALLOUT: Type = t(400.0, 12.0, 15.0);
    pub const CALLOUT_MEDIUM: Type = t(500.0, 12.0, 15.0);
    pub const BODY_REDUCED: Type = t(400.0, 14.0, 20.0);
    /// The LCD's times, `type-[600_11px/13px]`.
    pub const TIME: Type = t(600.0, 11.0, 13.0);
    pub const CALLOUT_EMPHASIZED: Type = t(600.0, 12.0, 15.0);
    pub const FOOTNOTE: Type = t(400.0, 11.0, 14.0);
    pub const LOGO: Type = t(700.0, 19.0, 24.0);
}

/// The bundled DM Sans instances. The web lets the browser pick DM Sans'
/// optical size from the font size; two frozen cuts stand in for that.
pub const FONT_TEXT: &str = "Sonora DM Sans";
pub const FONT_DISPLAY: &str = "Sonora DM Sans Display";
/// The lyric face (web: `LYRIC_FONT`).
pub const FONT_LYRICS: &str = "Sonora SF Pro Display";

pub trait TypeExt: Styled + Sized {
    fn ty(self, t: Type) -> Self {
        let family = if t.size >= 20.0 { FONT_DISPLAY } else { FONT_TEXT };
        self.font_family(family).font_weight(t.weight).text_size(px(t.size)).line_height(px(t.line))
    }
}

impl<E: Styled> TypeExt for E {}

/// Applies the palette to gpui-component's theme, and picks DM Sans (the web
/// typeface) when the system has it.
pub fn apply(p: &Palette, window: Option<&mut Window>, cx: &mut App) {
    Theme::change(if p.dark { ThemeMode::Dark } else { ThemeMode::Light }, window, cx);
    let t = Theme::global_mut(cx);
    t.font_family = FONT_TEXT.into();
    t.font_size = px(13.0);
    t.radius = px(size::R_NAV);
    t.radius_lg = px(12.0);
    t.background = p.page_bg;
    t.foreground = p.primary;
    t.muted_foreground = p.secondary;
    t.border = p.divider;
    t.input = p.divider;
    t.ring = p.key.opacity(0.6);
    t.caret = p.key;
    t.selection = p.key.opacity(0.35);
    t.primary = p.key;
    t.primary_hover = p.key_rollover;
    t.primary_active = p.key_rollover;
    t.primary_foreground = hex6(0xffffff);
    t.accent = p.hover;
    t.accent_foreground = p.primary;
    t.popover = p.menu_bg;
    t.popover_foreground = p.primary;
    t.list_hover = p.hover;
    t.list_active = p.nav_selected;
    t.switch = p.segmented_bg;
    t.slider_bar = p.key;
    t.slider_thumb = hex6(0xffffff);
    t.link = p.key;
    t.link_hover = p.key_rollover;
    t.skeleton = p.skeleton;
    t.danger = p.red;
    t.success = p.green;
    t.scrollbar = gpui_kit::transparent_black();
}
