//! A two-way pad for a pair of color values, one across and one up (the temperature and the tint
//! of a white balance), on a soft ground of the colors that each side adds. It draws the point and
//! reports what the pointer does; the caller keeps the values, the focus and the keys.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::*;

use crate::theme::palette;

/// The pad's height, in points. It is as wide as the panel.
const PAD_H: f32 = 150.;
/// The point's size.
const DOT: f32 = 14.;
/// How strong the ground's colors are at the edges.
const GROUND: f32 = 0.55;

/// What the pointer does on a [`color_pad`]. Places are fractions of the pad, from its lower left
/// corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PadEvent {
    /// The button goes down, for the `clicks`th time in a row.
    Press {
        at: (f32, f32),
        clicks: usize,
    },
    /// The pointer moves with the button down, also outside the pad (held to its edge).
    Drag((f32, f32)),
    Release,
}

/// The place of a window position on a pad: fractions from the lower left corner, held to the pad.
fn place(b: Bounds<Pixels>, p: Point<Pixels>) -> (f32, f32) {
    let part = |v: Pixels, from: Pixels, len: Pixels| {
        ((f32::from(v) - f32::from(from)) / f32::from(len).max(1.)).clamp(0., 1.)
    };
    (
        part(p.x, b.origin.x, b.size.width),
        1. - part(p.y, b.origin.y, b.size.height),
    )
}

/// The pad with its point at `at`. `neutral` is where a thin cross marks no correction, `inks` the
/// colors at the left, right, lower and upper edge. `dragging` is true between a press and its
/// release: the pad then follows the pointer outside itself too.
pub fn color_pad(
    id: impl Into<ElementId>,
    at: (f32, f32),
    neutral: (f32, f32),
    inks: [Hsla; 4],
    dragging: bool,
    on: impl Fn(PadEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let p = palette(cx);
    let on = Rc::new(on);
    let bounds: Rc<Cell<Bounds<Pixels>>> = Rc::default();
    let [left, right, low, high] = inks.map(|c| c.opacity(GROUND));
    let clear = |c: Hsla| c.opacity(0.);
    // Each edge's color fades to nothing in the middle, over a gray.
    let ramp = |angle: f32, c: Hsla| {
        linear_gradient(
            angle,
            linear_color_stop(c, 0.),
            linear_color_stop(clear(c), 1.),
        )
    };
    let half = || div().absolute();
    let line = |d: Div| d.absolute().bg(p.fg.opacity(0.25));
    let dot = div()
        .absolute()
        .left(relative(at.0))
        .top(relative(1. - at.1))
        .ml(px(-DOT / 2.))
        .mt(px(-DOT / 2.))
        .size(px(DOT))
        .rounded_full()
        .bg(white())
        .border_2()
        .border_color(black().opacity(0.7));
    let follow = {
        let (bounds, on) = (bounds.clone(), on.clone());
        canvas(
            move |b, _, _| bounds.set(b),
            move |b, _, window, _| {
                if !dragging {
                    return;
                }
                let moved = on.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        // A release outside the window sends no event: the next move tells.
                        moved(
                            match ev.pressed_button {
                                Some(MouseButton::Left) => PadEvent::Drag(place(b, ev.position)),
                                _ => PadEvent::Release,
                            },
                            window,
                            cx,
                        );
                    }
                });
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                        on(PadEvent::Release, window, cx);
                    }
                });
            },
        )
        .absolute()
        .size_full()
    };
    div()
        .id(id)
        .relative()
        .w_full()
        .h(px(PAD_H))
        .flex_shrink_0()
        .rounded(px(6.))
        .border_1()
        .border_color(p.border)
        .bg(rgb(0x777777))
        .cursor_crosshair()
        .child(
            half()
                .left_0()
                .top_0()
                .bottom_0()
                .right(relative(0.5))
                .bg(ramp(90., left)),
        )
        .child(
            half()
                .right_0()
                .top_0()
                .bottom_0()
                .left(relative(0.5))
                .bg(ramp(270., right)),
        )
        .child(
            half()
                .left_0()
                .right_0()
                .bottom_0()
                .top(relative(0.5))
                .bg(ramp(0., low)),
        )
        .child(
            half()
                .left_0()
                .right_0()
                .top_0()
                .bottom(relative(0.5))
                .bg(ramp(180., high)),
        )
        .child(
            line(div())
                .left(relative(neutral.0))
                .top_0()
                .bottom_0()
                .w(px(1.)),
        )
        .child(
            line(div())
                .top(relative(1. - neutral.1))
                .left_0()
                .right_0()
                .h(px(1.)),
        )
        .child(dot)
        .child(follow)
        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
            cx.stop_propagation();
            let at = place(bounds.get(), ev.position);
            on(
                PadEvent::Press {
                    at,
                    clicks: ev.click_count,
                },
                window,
                cx,
            );
        })
}

#[cfg(test)]
mod tests {
    use super::place;
    use gpui_kit::{Bounds, point, px, size};

    #[test]
    fn a_place_starts_at_the_lower_left_and_stays_on_the_pad() {
        let b = Bounds::new(point(px(10.), px(20.)), size(px(200.), px(100.)));
        assert_eq!(place(b, point(px(10.), px(120.))), (0., 0.));
        assert_eq!(place(b, point(px(110.), px(45.))), (0.5, 0.75));
        assert_eq!(place(b, point(px(900.), px(-5.))), (1., 1.));
    }
}
