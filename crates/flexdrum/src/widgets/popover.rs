//! Popovers the app draws itself (the holder list, the scan queue): one floating surface and one
//! way to lift it above the window. Menus from the component library (the Save menu) draw their
//! own surface from the theme's popover colours.

use gpui_kit::component::ActiveTheme;
use gpui_kit::*;

use crate::theme::{effects, palette};

/// The floating surface: a rounded panel with a 1 px border and the style's popover shadow. Size
/// it and add the content.
pub fn popover_surface(cx: &App) -> Div {
    let p = palette(cx);
    div()
        .rounded(cx.theme().radius_lg)
        .overflow_hidden()
        .shadow(effects::popover_shadow(&p))
        .bg(p.panel)
        .border_1()
        .border_color(p.border)
}

/// Draws `placed`, an absolutely positioned wrapper around a popover, above the window's other
/// content.
pub fn float(placed: Div) -> AnyElement {
    deferred(placed).with_priority(1).into_any_element()
}
