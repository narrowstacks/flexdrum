//! Panel section titles.

use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::status::Status;
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::workspace::testid::{Tagged, tid};

/// A panel section title in sentence case at the header role (13 px semibold): the chevron when
/// it can collapse, then the title. `state` is a status mark (the archive's health); a title has
/// no icon for its looks. Callers add an info icon after it.
pub fn section_header(
    id: impl Into<ElementId>,
    title: &str,
    state: Option<Status>,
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
            .text_role(TextRole::Header, cx)
            .text_color(p.fg)
            .when(collapsed.is_some(), |d| d.cursor_pointer())
            .when_some(collapsed, |d, c| {
                let chevron = icon(if c {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronDown
                });
                // Its own tag for UI scripts: the header's center can be an info button.
                d.child(tid(
                    format_args!("{id}-fold"),
                    div().child(chevron.xsmall()),
                ))
            })
            .when_some(state, |d, s| {
                d.child(icon(s.icon()).xsmall().text_color(s.color(&p)))
            })
            .child(title.to_string()),
    )
}
