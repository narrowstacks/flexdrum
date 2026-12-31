//! A rail: a narrow column of entries with an icon and a word each, for the places of a panel.
//! It scrolls when it is too low for all of them. Up and Down move the keyboard focus along it.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::workspace::testid::tid;

pub const RAIL_W: Pixels = px(60.);

actions!(rail, [RailPrevious, RailNext, RailPress]);

/// The keys of a rail that has the focus. The actions live outside the `flexdrum` namespace, so
/// the shortcut editor neither lists nor replaces them.
pub fn bind_rail_keys(cx: &mut App) {
    let on = Some("Rail");
    cx.bind_keys([
        KeyBinding::new("up", RailPrevious, on),
        KeyBinding::new("down", RailNext, on),
        KeyBinding::new("enter", RailPress, on),
        KeyBinding::new("space", RailPress, on),
    ]);
}

/// Where the focus goes from entry `at` of `len`: it stops at the ends.
pub fn rail_step(at: usize, len: usize, down: bool) -> usize {
    if down {
        (at + 1).min(len.saturating_sub(1))
    } else {
        at.saturating_sub(1)
    }
}

/// One entry of a [`rail`].
pub struct RailEntry {
    pub id: SharedString,
    pub icon: IconName,
    /// A short word.
    pub label: String,
    /// For screen readers.
    pub name: String,
    pub tooltip: String,
    /// What it stands for shows.
    pub on: bool,
    /// A dot at the icon.
    pub dot: bool,
    /// It has nothing to do now. It still takes a click, and the tooltip says why.
    pub dim: bool,
    /// A line above it starts a new group.
    pub line: bool,
    pub focus: FocusHandle,
}

/// The column; add [`rail_entry`]s as children.
pub fn rail(id: &'static str, scroll: &ScrollHandle, cx: &App) -> Stateful<Div> {
    div()
        .id(id)
        .key_context("Rail")
        .role(Role::Toolbar)
        .aria_orientation(accesskit::Orientation::Vertical)
        .v_flex()
        .w(RAIL_W)
        .h_full()
        .flex_shrink_0()
        .px_1()
        .py_1p5()
        .border_l_1()
        .border_color(palette(cx).border)
        .overflow_y_scroll()
        .track_scroll(scroll)
}

pub fn rail_entry(
    e: RailEntry,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let p = palette(cx);
    let tip = e.tooltip.clone();
    let dot = e.dot.then(|| {
        tid(
            format_args!("{}-dot", e.id),
            div()
                .absolute()
                .top(px(5.))
                .right(px(9.))
                .size(px(6.))
                .rounded_full()
                .bg(p.accent),
        )
    });
    let ink = match (e.dim, e.on) {
        (true, _) => p.muted.opacity(0.5),
        (_, true) => p.fg,
        _ => p.muted,
    };
    let button = div()
        .id(e.id.clone())
        .role(Role::Button)
        .aria_label(e.name)
        .aria_description(e.tooltip)
        .aria_toggled(e.on.into())
        .track_focus(&e.focus)
        // A click leaves the focus where it is, so the shortcuts of the picture still work.
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .relative()
        .v_flex()
        .items_center()
        .gap_0p5()
        .w_full()
        .py_1()
        .rounded(px(6.))
        .border_1()
        .border_color(transparent_black())
        .focus_visible(|s| s.border_color(p.fg))
        .cursor_pointer()
        .text_color(ink)
        .when(e.on, |d| d.bg(p.raised))
        .when(!e.on, |d| d.hover(|s| s.bg(p.hover)))
        .child(icon(e.icon).small())
        .child(
            div()
                .w_full()
                .text_center()
                .text_role(TextRole::Caption, cx)
                .text_size(px(10.))
                .truncate()
                .child(e.label),
        )
        .children(dot)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .on_click(on_click);
    let line = || div().my_1().mx_1().h(px(1.)).flex_shrink_0().bg(p.border);
    // The line is in the entry's box, so an entry's place in the rail is its number.
    div()
        .v_flex()
        .flex_shrink_0()
        .children(e.line.then(line))
        .child(tid(e.id, button))
}

#[cfg(test)]
mod tests {
    use super::rail_step;

    #[test]
    fn the_focus_stops_at_the_ends() {
        assert_eq!(rail_step(0, 12, false), 0);
        assert_eq!(rail_step(0, 12, true), 1);
        assert_eq!(rail_step(11, 12, true), 11);
        assert_eq!(rail_step(5, 12, false), 4);
    }
}
