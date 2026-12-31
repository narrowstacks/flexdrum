//! The edge of a panel that a drag moves, to make the panel wider or narrower. It draws and
//! reports; the panel keeps its width and the state of the drag.

use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{Follow, follow_pointer};
use crate::theme::palette;

/// What the pointer does on a [`resize_edge`]. Places are x in the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EdgeEvent {
    Press(f32),
    Drag(f32),
    Release,
    /// A double-click: back to the normal width.
    Reset,
}

/// A vertical edge that fills the height and the width of its parent. `value` is the panel's width
/// and `range` its limits, for screen readers. `dragging` is true between a press and its
/// release: the edge then follows the pointer outside itself too. Add the focus and the keys.
pub fn resize_edge(
    id: impl Into<ElementId>,
    name: String,
    tip: String,
    (value, range): (f32, (f32, f32)),
    dragging: bool,
    on: impl Fn(EdgeEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let p = palette(cx);
    let on = Rc::new(on);
    let press = on.clone();
    let line = div()
        .w(px(2.))
        .h_full()
        .rounded_full()
        .when(dragging, |d| d.bg(p.fg.opacity(0.6)))
        .group_hover("resize-edge", |s| s.bg(p.fg.opacity(0.6)));
    let follow = dragging.then(|| {
        div()
            .absolute()
            .size_full()
            .child(follow_pointer(move |what, _, window, cx| {
                let ev = match what {
                    Follow::Move(p) => EdgeEvent::Drag(p.x.into()),
                    Follow::Release => EdgeEvent::Release,
                };
                on(ev, window, cx);
            }))
            // The pointer can leave the edge, for example at a limit.
            .child(canvas(
                |_, _, _| {},
                |_, _, window, _| window.set_window_cursor_style(CursorStyle::ResizeLeftRight),
            ))
    });
    let label = tip.clone();
    div()
        .id(id)
        .group("resize-edge")
        .role(Role::Splitter)
        .aria_orientation(accesskit::Orientation::Vertical)
        .aria_label(name)
        .aria_description(label)
        .aria_numeric_value(value.into())
        .aria_min_numeric_value(range.0.into())
        .aria_max_numeric_value(range.1.into())
        .relative()
        .size_full()
        .flex()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .border_color(transparent_black())
        .focus_visible(|s| s.border_color(p.fg))
        .cursor_col_resize()
        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
            // A press leaves the focus where it is, so the shortcuts of the picture still work.
            window.prevent_default();
            cx.stop_propagation();
            let what = match ev.click_count {
                0 | 1 => EdgeEvent::Press(ev.position.x.into()),
                _ => EdgeEvent::Reset,
            };
            press(what, window, cx);
        })
        .when(!dragging, |d| {
            d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        })
        .child(line)
        .children(follow)
}
