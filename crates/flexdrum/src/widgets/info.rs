//! The info card: a small ⓘ button that opens a card of explanation beside a label. It is where a
//! setting's "how it works" text goes (`docs/style/ui-text.md`), so panels show controls, not
//! paragraphs. The button takes keyboard focus; Enter or Space opens the card and Esc closes it,
//! so the text is never reachable by hover alone. A card can end with a "More in Help" link to
//! the help topic that tells more.

use gpui_kit::component::Sizable;
use gpui_kit::component::popover::{Popover, PopoverState};
use gpui_kit::*;

use super::{ButtonKind, ButtonSize, button};
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::workspace::testid::tid;

/// Widest an info card grows before its text wraps.
const CARD_W: f32 = 280.;

/// Opens the help topic with this id: the workspace sets it, so that a card's "More in Help"
/// link reaches help without the widgets knowing the workspace.
pub struct HelpOpener(pub fn(&'static str, &mut Window, &mut App));

impl Global for HelpOpener {}

/// An ⓘ button for the control called `label`, whose card shows `text` (one or more paragraphs,
/// split on blank lines) and, with `topic`, a link to that help topic. `id` must be unique in
/// the view.
pub fn info_button(
    id: impl Into<ElementId>,
    label: &str,
    text: impl Into<SharedString>,
    topic: Option<&'static str>,
    cx: &App,
) -> AnyElement {
    let id = id.into();
    let text: SharedString = text.into();
    let link_id = ElementId::Name(format!("{id}-more").into());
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
        .content(move |_, _, cx| {
            let body = card_body(&text, cx);
            match topic.filter(|_| cx.has_global::<HelpOpener>()) {
                Some(topic) => body.child(more_in_help(link_id.clone(), topic, cx)),
                None => body,
            }
        })
        .into_any_element()
}

/// The card's link to a help topic: it closes the card and opens the topic.
fn more_in_help(id: ElementId, topic: &'static str, cx: &mut Context<PopoverState>) -> AnyElement {
    let p = palette(cx);
    let link = div()
        .id(id.clone())
        .flex()
        .items_center()
        .gap_1()
        .pt_1()
        .text_color(p.accent_text)
        .cursor_pointer()
        .hover(|d| d.underline())
        .child(t!("info-more-in-help"))
        .child(icon(IconName::ChevronRight).xsmall())
        .on_click(cx.listener(move |state, _, window, cx| {
            state.dismiss(window, cx);
            if let Some(open) = cx.try_global::<HelpOpener>().map(|o| o.0) {
                open(topic, window, cx);
            }
        }));
    tid(format!("{id}"), link).into_any_element()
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
