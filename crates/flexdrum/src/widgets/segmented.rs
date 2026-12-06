//! Segmented controls: a rounded group of mutually exclusive options (film type, engine).

use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::icons::IconName;
use crate::theme::{icon, palette};
use crate::workspace::testid::{Tagged, tid};

/// A rounded group of mutually exclusive options; add `segment`s as children.
pub fn segmented(cx: &App) -> Div {
    let p = palette(cx);
    div()
        .h_flex()
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(7.))
        .bg(p.app)
        .border_1()
        .border_color(p.border)
}

/// One option of a [`segmented`] control.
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
    tid(
        &id,
        div()
            .id(id.clone())
            .flex_1()
            .h_flex()
            .justify_center()
            .gap_1()
            .px_2()
            .py(px(3.))
            .rounded(px(5.))
            .text_xs()
            .whitespace_nowrap()
            .when(selected, |d| d.bg(p.accent).text_color(p.accent_fg))
            .when(!selected && !disabled, |d| {
                d.text_color(p.fg).cursor_pointer().hover(|d| d.bg(p.hover))
            })
            .when(disabled && !selected, |d| d.text_color(p.disabled))
            .when_some(icon_name, |d, n| d.child(icon(n).xsmall()))
            .child(label.to_string()),
    )
}
