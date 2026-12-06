//! Badges: small rounded labels.

use gpui_kit::*;

/// A small rounded label, e.g. a count or a state.
pub fn badge(text: impl Into<SharedString>, bg: Hsla, fg: Hsla) -> Div {
    div()
        .px(px(5.))
        .rounded(px(4.))
        .bg(bg)
        .text_color(fg)
        .text_xs()
        .child(text.into())
}
