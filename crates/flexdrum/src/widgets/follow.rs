//! Follows the pointer from a press to its release, also outside the element it began on. The
//! color pad and the tool cards use it.

use std::rc::Rc;

use gpui_kit::*;

/// What the pointer does after the press.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Follow {
    /// It moves with the button down, to a place in the window.
    Move(Point<Pixels>),
    Release,
}

/// Fills its parent and reports the pointer while it is drawn: draw it from the press on, and stop
/// at [`Follow::Release`]. `on` also gets the bounds it fills.
pub fn follow_pointer(
    on: impl Fn(Follow, Bounds<Pixels>, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let on = Rc::new(on);
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let moved = on.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    // A release outside the window sends no event: the next move tells.
                    let what = match ev.pressed_button {
                        Some(MouseButton::Left) => Follow::Move(ev.position),
                        _ => Follow::Release,
                    };
                    moved(what, b, window, cx);
                }
            });
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                    on(Follow::Release, b, window, cx);
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}
