//! Segmented controls: mutually exclusive options drawn as separate outlined chips (resolution,
//! film type, engine, aspect, and the Settings choices).

use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::density::density;
use crate::icons::IconName;
use crate::theme::model::SELECTED_TINT;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::workspace::testid::{Tagged, tid};

/// Corner radius of a chip.
pub const CHIP_RADIUS: Pixels = px(8.);

/// A row of chips with 4 px between them and no track; add `segment`s as children.
pub fn segmented(_cx: &App) -> Div {
    div().h_flex().gap(px(4.))
}

/// One option of a [`segmented`] control: a 1 px border ring and muted text; selected, a 1.5 px
/// accent ring, accent text (4.5:1 on the tint) and a 10% accent fill; disabled, a fainter ring and disabled text.
/// `disabled` changes only the look: give a disabled option no `on_click`.
pub fn segment(
    id: impl Into<ElementId>,
    label: &str,
    icon_name: Option<IconName>,
    selected: bool,
    disabled: bool,
    cx: &App,
) -> Tagged<Stateful<Div>> {
    let p = palette(cx);
    let id = id.into();
    let mut chip = div()
        .id(id.clone())
        .flex_1()
        .h_flex()
        .justify_center()
        .gap_1()
        .h(px(density(cx).segment))
        .px_1p5()
        .rounded(CHIP_RADIUS)
        .text_role(TextRole::Caption, cx)
        .whitespace_nowrap()
        .border_1();
    if selected && disabled {
        // The choice of a group that is off: a neutral ring, not the accent, so it does not
        // look on (issue 724).
        chip = chip.border_color(p.disabled).text_color(p.disabled);
    } else if selected {
        chip.style().border_widths = EdgesRefinement {
            top: Some(px(1.5).into()),
            right: Some(px(1.5).into()),
            bottom: Some(px(1.5).into()),
            left: Some(px(1.5).into()),
        };
        chip = chip
            .border_color(p.accent)
            .bg(p.accent.opacity(SELECTED_TINT))
            .text_color(p.accent_selected_text);
    } else if disabled {
        chip = chip
            .border_color(p.border.opacity(0.5))
            .text_color(p.disabled);
    } else {
        chip = chip
            .border_color(p.border)
            .text_color(p.muted)
            .cursor_pointer()
            .hover(|d| d.bg(p.hover).text_color(p.fg));
    }
    tid(
        &id,
        chip.when_some(icon_name, |d, n| d.child(icon(n).xsmall()))
            .child(label.to_string()),
    )
}
