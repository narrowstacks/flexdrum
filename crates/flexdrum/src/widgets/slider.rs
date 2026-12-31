//! The app's sliders: the stock slider for input (thumb, dragging, keys, focus) over a track
//! drawn here. Values that go either way from a neutral point (exposure, the color balance pairs)
//! fill from that point to the thumb, so it shows at a glance which way and how far a value has
//! moved; the others fill from the left end.
//!
//! The stock slider sizes its thumb in rems and its offsets in pixels, so the thumb sits off the
//! track's center at any text size but one (by 0.6 px at Normal). It is laid out at a fixed rem
//! of 16 px, where the two centers meet on whole pixels, whatever the text size.

use gpui_kit::component::slider::{Slider, SliderState};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::button::tool_button;
use crate::icons::IconName;
use crate::theme::{Palette, TextRole, TextRoleExt, palette};
use crate::workspace::testid::tid;

/// The rem the stock slider is laid out at: its thumb (1 rem, a 14 px disc inside 1 px of
/// padding) then centers on the track exactly, with the thumb's -5 px offset.
const SLIDER_REM: f32 = 16.;
/// Height of the stock slider (1.5 rem) at that rem; the thumb's center is half of it.
const TRACK_H: f32 = 1.5 * SLIDER_REM;
/// The track drawn here, its neutral tick and the thumb's ring.
const BAR_H: f32 = 4.;
const TICK_H: f32 = 8.;
const THUMB: f32 = 14.;
const RING: f32 = 0.5;

/// Position of `v` along a linear slider, 0 to 1.
fn fraction(v: f32, min: f32, max: f32) -> f32 {
    if max > min {
        ((v - min) / (max - min)).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// The thumb's fill: near-white in dark themes, white in light ones.
fn thumb_color(p: &Palette) -> Hsla {
    if p.dark {
        rgb(0xf2f2f4).into()
    } else {
        white()
    }
}

/// A slider whose fill runs from `neutral` (None: the left end) to the thumb. Flat: a 4 px
/// track in the text color at 15%, the fill in the neutral control color, a white thumb with a
/// 0.5 px dark ring, and a 1 x 8 px tick at the neutral point.
pub fn slider(s: &Entity<SliderState>, neutral: Option<f32>, cx: &App) -> Div {
    slider_tinted(s, neutral, None, cx)
}

/// A [`slider`] whose track runs from one color at the low end to another at the high end, for
/// a two-color balance (issue 722). The track shows no fill: the thumb on the colors says it.
pub fn slider_tinted(
    s: &Entity<SliderState>,
    neutral: Option<f32>,
    tint: Option<(Hsla, Hsla)>,
    cx: &App,
) -> Div {
    let p = palette(cx);
    let st = s.read(cx);
    let (min, max) = (st.min_value(), st.max_value());
    let at = fraction(st.value().start(), min, max);
    let zero = neutral.map_or(0.0, |n| fraction(n, min, max));
    let (from, to) = (at.min(zero), at.max(zero));
    let track = div()
        .absolute()
        .left_0()
        .right_0()
        .top(px((TRACK_H - BAR_H) / 2.))
        .h(px(BAR_H))
        .rounded_full();
    let track = match tint {
        Some((low, high)) => track.bg(linear_gradient(
            90.,
            linear_color_stop(low, 0.0),
            linear_color_stop(high, 1.0),
        )),
        None => track.bg(p.fg.opacity(0.15)).child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(from))
                .right(relative(1. - to))
                .rounded_full()
                .bg(p.control),
        ),
    };
    // The neutral point, so a centered thumb still shows where zero is.
    let track = match neutral {
        Some(_) => track.child(
            div()
                .absolute()
                .top(px((BAR_H - TICK_H) / 2.))
                .h(px(TICK_H))
                .w(px(1.))
                .left(relative(zero))
                .bg(p.muted),
        ),
        None => track,
    };
    // The thumb's ring, under the stock thumb whose 1 px padding is transparent.
    let ring = THUMB + 2. * RING;
    let thumb_ring = div()
        .absolute()
        .top(px((TRACK_H - ring) / 2.))
        .left(relative(at))
        .ml(px(-ring / 2.))
        .size(px(ring))
        .rounded_full()
        .bg(black().opacity(0.35));
    div()
        .relative()
        // A click leaves the focus on the slider: Enter still accepts a crop there.
        .key_context("Slider")
        .w_full()
        .h(px(TRACK_H))
        .child(track)
        .child(thumb_ring)
        .child(FixedRem {
            rem: px(SLIDER_REM),
            // A transparent background hides the stock fill and track; the text color is the
            // thumb's.
            child: Slider::new(s)
                .bg(transparent_black())
                .text_color(thumb_color(&p))
                .into_any_element(),
        })
}

/// Lays out, prepaints and paints `child` with the window's rem set to `rem`.
struct FixedRem {
    rem: Pixels,
    child: AnyElement,
}

impl Element for FixedRem {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let id = window.with_rem_size(Some(self.rem), |w| self.child.request_layout(w, cx));
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_rem_size(Some(self.rem), |w| {
            self.child.prepaint(w, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_rem_size(Some(self.rem), |w| self.child.paint(w, cx));
    }
}

/// Where a slider's track fill starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    /// From the left end.
    Left,
    /// From the neutral point, for values that go either way (exposure, color balance).
    Neutral,
}

/// Free space at the two ends of a [`slider_row`]'s track. At either end of its travel the thumb
/// goes past the track by half its width, and it must not touch the label or the value.
const END_GAP: f32 = THUMB / 2.;
/// Width of a [`slider_row`]'s label; a longer label wraps to a second line.
const LABEL_W: f32 = 88.;
/// Width of a [`slider_row`]'s value, so tracks line up from row to row.
const VALUE_W: f32 = 50.;
/// Width of the color name at the left end of a two-color slider. It gives the row's end gaps back
/// to the track, which is short already: there are names on both sides of it.
const LOW_W: f32 = LABEL_W - 2. * END_GAP;
/// Width of the color name at the right end of a two-color slider, so those rows line up.
const END_W: f32 = 52.;

/// The hover group of a [`slider_row`].
const ROW: &str = "slider-row";

/// Whether a slider is away from its neutral point, by more than the rounding of its steps.
fn changed(value: f32, neutral: f32) -> bool {
    (value - neutral).abs() > 5e-4
}

/// What a [`slider_row`] shows around its track.
pub enum Lead<'a> {
    /// A label before the track.
    Label(&'a str),
    /// A two-color balance: the color at the low end before the track and the color at the
    /// high end after it, so the row stays one line high (issue 722).
    Ends(&'a str, &'a str),
}

/// A labelled slider on one row: the label (or the two colors), the track, the value and a
/// reset button. `on_press` hears each press on the
/// track or its thumb before the slider does, with its click count. The slider itself gets only
/// first clicks, so that a double-click can reset it. `neutral` is where Reset
/// puts the value and, with [`Fill::Neutral`], where the fill starts. `tint` colors the track from its low end to its high end (see
/// [`slider_tinted`]). Reset shows when there is something to reset, under the pointer and with the
/// keyboard focus; it always keeps its place.
#[allow(clippy::too_many_arguments)]
pub fn slider_row(
    id: &str,
    lead: Lead,
    tint: Option<(Hsla, Hsla)>,
    value: AnyElement,
    s: &Entity<SliderState>,
    neutral: f32,
    fill: Fill,
    on_press: impl Fn(usize, &mut Window, &mut App) + 'static,
    on_reset: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let p = palette(cx);
    let quiet = !changed(s.read(cx).value().start(), neutral);
    let (label, label_w, end) = match lead {
        Lead::Label(l) => (
            div().text_role(TextRole::Body, cx).child(l.to_string()),
            LABEL_W,
            None,
        ),
        Lead::Ends(low, high) => (
            div()
                .flex()
                .justify_end()
                .whitespace_nowrap()
                .text_role(TextRole::Caption, cx)
                .text_color(p.muted)
                .child(low.to_string()),
            LOW_W,
            Some(
                div()
                    .w(px(END_W))
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(high.to_string()),
            ),
        ),
    };
    div()
        .group(ROW)
        .h_flex()
        .items_center()
        .gap_1()
        // A full panel must not squeeze the row, or a label of two lines runs into the next row.
        .flex_shrink_0()
        .min_h(px(TRACK_H + 4.))
        .child(label.w(px(label_w)).flex_shrink_0())
        .child(tid(
            format_args!("slider-{id}"),
            div()
                .flex_1()
                .min_w_0()
                // Padding, not a margin: the thumb at an end of its travel is pressed here too.
                .px(px(END_GAP))
                // The stock slider would move its thumb to the second click, so the press is
                // taken on its way down.
                .capture_any_mouse_down(move |ev, window, cx| {
                    if ev.button == MouseButton::Left {
                        if ev.click_count >= 2 {
                            cx.stop_propagation();
                        }
                        on_press(ev.click_count, window, cx);
                    }
                })
                .child(slider_tinted(
                    s,
                    (fill == Fill::Neutral).then_some(neutral),
                    tint,
                    cx,
                )),
        ))
        .children(end)
        .child(
            div()
                .w(px(VALUE_W))
                .flex_shrink_0()
                .flex()
                .justify_end()
                .text_right()
                .whitespace_nowrap()
                .text_role(TextRole::Caption, cx)
                .numeric()
                .text_color(p.fg)
                .child(value),
        )
        .child(tid(
            format_args!("reset-{id}"),
            tool_button(
                SharedString::from(format!("reset-{id}")),
                IconName::RefreshCw,
                "Reset",
            )
            .xsmall()
            .when(quiet, |b| {
                b.opacity(0.)
                    .group_hover(ROW, |s| s.opacity(1.))
                    .focus_visible(|s| s.opacity(1.))
            })
            .on_click(on_reset),
        ))
}

#[cfg(test)]
mod tests {
    use super::{changed, fraction};

    #[test]
    fn one_step_is_a_change() {
        assert!(!changed(0.1 + 0.2, 0.3));
        assert!(changed(0.001, 0.));
    }

    #[test]
    fn fraction_clamps() {
        assert_eq!(fraction(0.0, -1.0, 1.0), 0.5);
        assert_eq!(fraction(5.0, -1.0, 1.0), 1.0);
        assert_eq!(fraction(0.0, 1.0, 1.0), 0.0);
    }
}
