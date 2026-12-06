//! Sliders for values that go either way from a neutral point (exposure, the color balance
//! pairs): the track fills from the neutral point to the thumb, not from the left end, so it
//! shows at a glance which way and how far a value has moved.

use gpui_kit::component::slider::{Slider, SliderState};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, palette, tool_button};

/// Height of the stock slider's track area and of its bar, as the component draws them.
const TRACK_H: f32 = 24.;
const BAR_H: f32 = 6.;

/// Position of `v` along a linear slider, 0 to 1.
fn fraction(v: f32, min: f32, max: f32) -> f32 {
    if max > min {
        ((v - min) / (max - min)).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// The stock slider (thumb, dragging, keys) over a track of our own that fills from `neutral`.
pub fn bipolar_slider(s: &Entity<SliderState>, neutral: f32, cx: &App) -> Div {
    let p = palette(cx);
    let st = s.read(cx);
    let (min, max) = (st.min_value(), st.max_value());
    let at = fraction(st.value().start(), min, max);
    let zero = fraction(neutral, min, max);
    let (from, to) = (at.min(zero), at.max(zero));
    let track = div()
        .absolute()
        .left_0()
        .right_0()
        .top(px((TRACK_H - BAR_H) / 2.))
        .h(px(BAR_H))
        .rounded_full()
        .bg(p.control.opacity(0.2))
        // The neutral point, so a centered thumb still shows where zero is.
        .child(
            div()
                .absolute()
                .top(px(-2.))
                .h(px(BAR_H + 4.))
                .w(px(2.))
                .left(relative(zero))
                .ml(px(-1.))
                .rounded_full()
                .bg(p.control.opacity(0.6)),
        )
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
    div()
        .relative()
        .w_full()
        .child(track)
        // A transparent background hides the stock fill and track; the thumb keeps its color.
        .child(Slider::new(s).bg(transparent_black()))
}

impl Workspace {
    /// `slider_row` with a [`bipolar_slider`].
    pub(super) fn bipolar_slider_row(
        &self,
        id: &'static str,
        label: &str,
        value: String,
        s: &Entity<SliderState>,
        neutral: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let entity = s.clone();
        div()
            .v_flex()
            .gap_1()
            .py_1()
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .text_xs()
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
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.reset_slider(&entity, neutral, window, cx)
                                    },
                                )),
                            )),
                    ),
            )
            .child(tid(
                format_args!("slider-{id}"),
                bipolar_slider(s, neutral, cx),
            ))
    }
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
