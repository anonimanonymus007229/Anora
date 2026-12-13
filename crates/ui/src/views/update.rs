//! The update offer: a card that rises in at the bottom left, over the
//! sidebar's foot, with Update and Later.

use gpui_kit::*;

use super::widgets::*;
use crate::app::{Sonora, UpdateState};
use crate::motion::{ease_out_panel, ms};
use crate::theme::{TypeExt as _, ty};

impl Sonora {
    pub fn render_update(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let u = self.update.as_ref()?;
        let p = self.palette;
        let version = u.release.version.clone();
        let page = u.release.page_url.clone();
        let state = u.state.clone();
        let (title, body): (String, String) = match &state {
            UpdateState::Offered => ("Update available".into(), format!("Sonora {version} is ready to install. You have {}.", crate::updater::current())),
            UpdateState::Downloading(f) => (format!("Downloading Sonora {version}"), format!("{:.0}%", f * 100.0)),
            UpdateState::Installing => (format!("Installing Sonora {version}"), "Sonora will close and open again by itself.".into()),
            UpdateState::Failed(e) => ("Update didn't finish".into(), e.clone()),
        };
        let buttons = match &state {
            UpdateState::Offered | UpdateState::Failed(_) => Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .mt(px(12.0))
                    .child(pill_button(
                        "update-now",
                        Some("download"),
                        if matches!(state, UpdateState::Failed(_)) { "Try Again" } else { "Update" },
                        true,
                        self,
                        |this, _, cx| this.start_update(cx),
                        cx,
                    ))
                    .child(pill_button("update-later", None, "Later", false, self, |this, _, cx| this.dismiss_update(cx), cx))
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("update-notes")
                            .ty(ty::CALLOUT)
                            .text_color(p.secondary)
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .child("What's new")
                            .on_click(move |_, _, _| {
                                let _ = open::that(&page);
                            }),
                    ),
            ),
            _ => None,
        };
        let bar = match state {
            UpdateState::Downloading(f) => Some(
                div()
                    .mt(px(10.0))
                    .h(px(4.0))
                    .w_full()
                    .rounded_full()
                    .bg(p.shelf_bg)
                    .child(div().h_full().w(relative(f.clamp(0.02, 1.0))).rounded_full().bg(p.key_bg)),
            ),
            _ => None,
        };
        let card = div()
            .id("update-offer")
            .absolute()
            .left(px(12.0))
            .w(px(300.0))
            .p(px(14.0))
            .rounded(px(14.0))
            .bg(p.menu_bg)
            .border_1()
            .border_color(p.divider)
            .shadow(vec![BoxShadow { color: hsla(0.0, 0.0, 0.0, 0.35), offset: point(px(0.0), px(10.0)), blur_radius: px(30.0), spread_radius: px(-8.0), inset: false }])
            .occlude()
            .child(
                div()
                    .flex()
                    .gap(px(12.0))
                    .child(img(crate::assets::logo()).size(px(36.0)).flex_none().rounded(px(8.0)))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(div().ty(ty::BODY_EMPHASIZED).text_color(p.primary).child(title))
                            .child(div().ty(ty::CALLOUT).text_color(p.secondary).child(body)),
                    ),
            )
            .children(bar)
            .children(buttons);
        // It rises in once per release, then stays put.
        Some(
            card.with_animation(SharedString::from(format!("update-in-{version}")), Animation::new(ms(360)).with_easing(ease_out_panel()), |el, t| {
                el.bottom(px(64.0 - 16.0 * (1.0 - t))).opacity(t)
            })
            .into_any_element(),
        )
    }
}
