//! The viewer's docked bar: zoom, orientation and view toggles in one strip at the bottom left
//! of the image, on a solid panel with a 1 px border.

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use crate::theme::palette;

/// Inset of the bar from the viewer's bottom-left corner.
pub const INSET: Pixels = px(12.);

/// The bar, placed in its corner; add the buttons.
pub fn docked_bar(id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
    let p = palette(cx);
    div()
        .id(id)
        .absolute()
        .bottom(INSET)
        .left(INSET)
        .h_flex()
        .gap_0p5()
        .p(px(3.))
        .rounded(px(p.radius.control + 2.))
        .bg(p.panel)
        .border_1()
        .border_color(p.border)
}
