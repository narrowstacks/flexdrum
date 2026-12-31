//! Tabs that switch what a place shows: the toolbar's Scan, Library and Edit. Underlined text tabs, apart from [`segmented`] chips: the active tab is in
//! the text color, semibold, over a 2 px accent bar; the others are muted.
//!
//! [`segmented`]: super::segmented

use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::density::density;
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::workspace::testid::{Tagged, tid};

/// Height of the active tab's bar.
const BAR: Pixels = px(2.);

/// A compact row of tabs with no line under it, for the toolbar.
pub fn compact_tabs(_cx: &App) -> Div {
    div().h_flex().gap_1()
}

/// One tab of [`compact_tabs`].
pub fn tab(
    id: impl Into<ElementId>,
    label: &str,
    icon_name: Option<IconName>,
    selected: bool,
    cx: &App,
) -> Tagged<Stateful<Div>> {
    let p = palette(cx);
    let id = id.into();
    tid(
        &id,
        div()
            .id(id.clone())
            .relative()
            .flex_1()
            .h_flex()
            .justify_center()
            .gap_1p5()
            .h(px(density(cx).row + 4.))
            .px_2()
            .text_role(TextRole::Body, cx)
            .whitespace_nowrap()
            .map(|d| {
                if selected {
                    d.text_color(p.fg).font_semibold().child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            // Over the row's 1 px line.
                            .bottom(px(-1.))
                            .h(BAR)
                            .bg(p.accent),
                    )
                } else {
                    d.text_color(p.muted)
                        .cursor_pointer()
                        .hover(|d| d.text_color(p.fg))
                }
            })
            .when_some(icon_name, |d, n| d.child(icon(n).xsmall()))
            .child(label.to_string()),
    )
}
