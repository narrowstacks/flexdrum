//! The layered cards the window's regions sit on.

use gpui_kit::*;

use crate::theme::Palette;

/// Corner radius of the layered cards.
pub const CARD_RADIUS: Pixels = px(10.);

/// A layered card: `content` on a rounded panel tile over the window ground. GPUI clips children
/// to rectangles only, so a ring in the ground colour masks the four corners over whatever the
/// content paints, and a faint inner outline lifts the card off the ground in dark themes.
pub fn card(content: AnyElement, p: &Palette) -> Div {
    let r = CARD_RADIUS;
    let mut corners = div()
        .absolute()
        .top(-r)
        .left(-r)
        .right(-r)
        .bottom(-r)
        .rounded(r * 2.)
        .border_color(p.app);
    corners.style().border_widths = EdgesRefinement {
        top: Some(r.into()),
        right: Some(r.into()),
        bottom: Some(r.into()),
        left: Some(r.into()),
    };
    div()
        .relative()
        .rounded(r)
        .overflow_hidden()
        .bg(p.panel)
        .child(content)
        .child(corners)
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(r)
                .border_1()
                .border_color(white().opacity(0.05)),
        )
}
