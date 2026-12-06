//! Panel section titles.

use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::icons::IconName;
use crate::theme::{icon, palette};
use crate::workspace::testid::{Tagged, tid};

/// A panel section title in sentence case, optional icon, a chevron when it can collapse.
pub fn section_header(
    id: impl Into<ElementId>,
    title: &str,
    icon_name: Option<IconName>,
    collapsed: Option<bool>,
    cx: &App,
) -> Tagged<Stateful<Div>> {
    let p = palette(cx);
    let id = id.into();
    tid(
        &id,
        div()
            .id(id.clone())
            .h_flex()
            .gap_1p5()
            .pt_3()
            .pb_1p5()
            .text_size(px(13.))
            .font_semibold()
            .text_color(p.fg)
            .when(collapsed.is_some(), |d| d.cursor_pointer())
            .when_some(collapsed, |d, c| {
                d.child(
                    icon(if c {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    })
                    .xsmall(),
                )
            })
            .when_some(icon_name, |d, n| {
                d.child(icon(n).xsmall().text_color(p.muted))
            })
            .child(title.to_string()),
    )
}
