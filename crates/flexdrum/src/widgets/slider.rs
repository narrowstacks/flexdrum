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
        .rounded_full()
        .bg(p.fg.opacity(0.15))
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(from))
                .right(relative(1. - to))
                .rounded_full()
                .bg(p.control),
        );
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

// GPUI Fast implements IntoElement for every Element itself.
#[cfg(not(feature = "gpui-fast"))]
impl IntoElement for FixedRem {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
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

/// A labelled slider: the label, the value and a reset button over the track. `neutral` is
/// where Reset puts the value and, with [`Fill::Neutral`], where the fill starts.
#[allow(clippy::too_many_arguments)]
pub fn slider_row(
    id: &str,
    label: &str,
    value: String,
    s: &Entity<SliderState>,
    neutral: f32,
    fill: Fill,
    on_reset: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let p = palette(cx);
    div()
        .v_flex()
        .gap_1()
        .py_1()
        .child(
            div()
                .h_flex()
                .justify_between()
                .text_role(TextRole::Body, cx)
                .child(label.to_string())
                .child(
                    div()
                        .h_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_role(TextRole::Caption, cx)
                                .numeric()
                                .text_color(p.muted)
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
                            .on_click(on_reset),
                        )),
                ),
        )
        .child(tid(
            format_args!("slider-{id}"),
            slider(s, (fill == Fill::Neutral).then_some(neutral), cx),
        ))
}

#[cfg(test)]
mod tests {
    use super::fraction;

    #[test]
    fn fraction_clamps() {
        assert_eq!(fraction(0.0, -1.0, 1.0), 0.5);
        assert_eq!(fraction(5.0, -1.0, 1.0), 1.0);
        assert_eq!(fraction(0.0, 1.0, 1.0), 0.0);
    }
}
