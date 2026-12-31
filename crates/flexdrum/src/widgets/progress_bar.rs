//! A bar that fills from the left as a job goes on. It draws the fraction it is given and does not
//! animate, so that it asks for no frames of its own.

use gpui_kit::*;

use crate::theme::palette;

/// The bar's height, in points.
const H: f32 = 4.;

/// The bar at `fraction` (0..1), as wide as what it is in.
pub fn progress_bar(fraction: f32, cx: &App) -> Div {
    let p = palette(cx);
    div()
        .w_full()
        .h(px(H))
        .flex_shrink_0()
        .rounded(px(H / 2.))
        .bg(p.raised)
        .child(
            div()
                .h_full()
                .w(relative(fraction.clamp(0., 1.)))
                .rounded(px(H / 2.))
                .bg(p.accent),
        )
}
