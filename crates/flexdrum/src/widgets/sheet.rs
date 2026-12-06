//! The sheets over the window (Settings, Keyboard Shortcuts, Scanner Firmware, About): their
//! surface, and their header with an icon and the title on the left, the caller's close button on
//! the right, padded like the panels' sections.

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use crate::icons::IconName;
use crate::theme::{effects, icon, palette};

/// The sheet's card: a rounded panel with a 1 px border, the style's card fill and the popover
/// shadow. Size it and add the header and body.
pub fn sheet_surface(cx: &App) -> Div {
    let p = palette(cx);
    div()
        .rounded(px(p.radius.card))
        .shadow(effects::popover_shadow(&p))
        .bg(effects::card_fill(&p).unwrap_or(p.panel.into()))
        .border_1()
        .border_color(p.border)
        .overflow_hidden()
}

/// The header of a sheet titled `title`; add the close button as its last child.
pub fn sheet_header(name: IconName, title: &'static str, cx: &App) -> Div {
    let p = palette(cx);
    div()
        .h_flex()
        .flex_shrink_0()
        .h(px(44.))
        .gap_2()
        .pl_4()
        .pr_2()
        .items_center()
        .border_b_1()
        .border_color(p.border)
        .child(icon(name).size(px(15.)).text_color(p.muted))
        // Title type role: 13 px semibold (a theme helper for it does not exist yet).
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
}
