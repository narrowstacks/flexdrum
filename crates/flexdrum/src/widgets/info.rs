//! The info card: a small ⓘ button that opens a card of explanation beside a label. It is where a
//! setting's "how it works" text goes (`docs/style/ui-text.md`), so panels show controls, not
//! paragraphs. The button takes keyboard focus; Enter or Space opens the card and Esc closes it,
//! so the text is never reachable by hover alone.

use gpui_kit::component::Sizable;
use gpui_kit::component::popover::Popover;
use gpui_kit::*;

use super::{ButtonKind, ButtonSize, button};
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};

/// Widest an info card grows before its text wraps.
const CARD_W: f32 = 280.;

/// An ⓘ button for the control called `label`, whose card shows `text` (one or more paragraphs,
/// split on blank lines). `id` must be unique in the view.
pub fn info_button(
    id: impl Into<ElementId>,
    label: &str,
    text: impl Into<SharedString>,
    cx: &App,
) -> AnyElement {
    let id = id.into();
    let text: SharedString = text.into();
    let muted = palette(cx).muted;
    let trigger = button(
        ElementId::Name(format!("{id}-button").into()),
        ButtonKind::Ghost,
        ButtonSize::XSmall,
        cx,
    )
    .icon(icon(IconName::Info).xsmall().text_color(muted))
    .accessibility_label(t!("info-about", label = label.to_string()));
    Popover::new(id)
        .trigger(trigger)
        .content(move |_, _, cx| card_body(&text, cx))
        .into_any_element()
}

/// The card's text: each paragraph in Caption type, wrapped at the card's width.
fn card_body(text: &str, cx: &App) -> Div {
    let p = palette(cx);
    div()
        .max_w(px(CARD_W))
        .flex()
        .flex_col()
        .gap_2()
        .text_role(TextRole::Caption, cx)
        .text_color(p.fg)
        .children(
            paragraphs(text)
                .into_iter()
                .map(|para| div().child(para.to_string())),
        )
}

/// The paragraphs of an info text: split on blank lines, trimmed, empty ones left out.
pub fn paragraphs(text: &str) -> Vec<&str> {
    text.split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::paragraphs;

    #[test]
    fn splits_paragraphs_on_blank_lines() {
        assert_eq!(paragraphs("One.\n\n Two. \n\n\n"), vec!["One.", "Two."]);
        assert!(paragraphs("  ").is_empty());
    }
}
