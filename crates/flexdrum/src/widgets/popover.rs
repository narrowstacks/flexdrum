//! Popovers the app draws itself (the holder list, the scan queue): one floating surface and one
//! way to lift it above the window. Menus from the component library (the Save menu) draw their
//! own surface from the theme's popover colours.

use gpui_kit::component::ActiveTheme;
use gpui_kit::*;

use gpui_kit::component::{Sizable, StyledExt};

use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, effects, icon, palette};

/// The floating surface: a rounded panel edged by the style's 1 px line, with its popover shadow. Size
/// it and add the content.
pub fn popover_surface(cx: &App) -> Div {
    let p = palette(cx);
    div()
        .rounded(cx.theme().radius_lg)
        .overflow_hidden()
        .shadow(effects::popover_shadow(&p))
        .bg(p.panel)
        .border_1()
        .border_color(effects::edge(&p))
}

/// A panel that stays over the picture: the picture under it takes no clicks and does not zoom,
/// and a click on an empty part of it moves the focus to `focus` (the workspace), as a click on
/// a docked panel does, so a field in it sets its value and the shortcuts work again.
pub fn over_picture(panel: Stateful<Div>, focus: &FocusHandle) -> Stateful<Div> {
    let focus = focus.clone();
    panel
        .occlude()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            // A control in the panel that took the click has prevented the default.
            if !window.default_prevented() {
                window.focus(&focus, cx);
            }
            cx.stop_propagation();
        })
}

/// Draws `placed`, an absolutely positioned wrapper around a popover, above the window's other
/// content.
pub fn float(placed: impl IntoElement) -> AnyElement {
    deferred(placed).with_priority(1).into_any_element()
}

/// The surface of a dropdown trigger (the Holder pill and the Resolution button): full width,
/// one height and padding, the raised fill. One place, so the two cannot drift apart.
pub fn select_chrome<E: Styled>(el: E, open: bool, cx: &App) -> E {
    let p = palette(cx);
    el.w_full()
        .h(px(24.))
        .px_2()
        .py_1()
        .rounded(px(6.))
        .bg(if open { p.hover } else { p.raised })
}

/// The content of a dropdown trigger: a leading icon, the label and a chevron, in Caption type.
pub fn select_content(lead: IconName, warn: bool, label: String, cx: &App) -> Div {
    let p = palette(cx);
    div()
        .h_flex()
        .w_full()
        .gap_1()
        .text_role(TextRole::Caption, cx)
        .child(
            icon(lead)
                .xsmall()
                .text_color(if warn { p.warn } else { p.muted }),
        )
        .child(div().flex_1().min_w_0().text_left().truncate().child(label))
        .child(icon(IconName::ChevronDown).xsmall().text_color(p.muted))
}
