//! The welcome guide's appearance preview: a small window in the current theme and style, with a
//! scan line that moves across a picture and, in Rich, the ring on Scan. A view of its own, laid
//! out cached, so its animation draws only it and not the workspace.

use std::time::Duration;

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::live::scan_line_layers;
use crate::icons::IconName;
use crate::theme::{Palette, Style, effects, icon, palette};

/// The preview's height; the picture's is what the toolbar and the viewer's margin leave.
const HEIGHT: f32 = 116.;
const TOOLBAR: f32 = 26.;
const MARGIN: f32 = 10.;
const PICTURE: f32 = HEIGHT - TOOLBAR - 2. * MARGIN;
/// One pass of the scan line from top to bottom.
const SWEEP_SECONDS: f32 = 3.2;
/// Where the line stands at first, and stays with reduced motion: this much of the way down.
const START: f32 = 0.6;

/// What the preview is drawn from; it draws again only when this changes.
#[derive(Clone, Copy, PartialEq)]
struct Key {
    colors: [Hsla; 11],
    style: Style,
    glow: bool,
    still: bool,
}

impl Key {
    fn new(p: &Palette, glow: bool, still: bool) -> Key {
        Key {
            colors: [
                p.app,
                p.panel,
                p.raised,
                p.border,
                p.viewer,
                p.surround,
                p.fg,
                p.muted,
                p.control,
                p.accent,
                p.accent_fg,
            ],
            style: p.style,
            glow,
            still,
        }
    }
}

#[derive(Default)]
pub(super) struct AppearancePreview {
    key: Option<Key>,
}

impl AppearancePreview {
    /// Takes the theme now shown (also a theme under the pointer in the Theme menu) and the
    /// scan line setting, and draws again only when they changed.
    pub(super) fn set(&mut self, glow: bool, cx: &mut Context<Self>) {
        let key = Some(Key::new(&palette(cx), glow, cx.reduce_motion()));
        if self.key != key {
            self.key = key;
            cx.notify();
        }
    }

    pub(super) fn layout() -> StyleRefinement {
        StyleRefinement::default().w_full().h(px(HEIGHT))
    }
}

/// A placeholder bar of text in a panel.
fn bar(p: &Palette, w: f32) -> Div {
    div()
        .w(px(w))
        .h(px(5.))
        .rounded_full()
        .bg(p.muted.opacity(0.45))
}

/// An adjustment card of the inspector: a heading bar and a slider.
fn card(p: &Palette, knob: f32) -> Div {
    div()
        .v_flex()
        .gap(px(6.))
        .p(px(7.))
        .rounded(px(p.radius.card))
        .bg(p.raised)
        .border_1()
        .border_color(effects::edge(p))
        .child(bar(p, 34.))
        .child(
            div()
                .relative()
                .h(px(3.))
                .rounded_full()
                .bg(p.control)
                .child(
                    div()
                        .absolute()
                        .top(px(-2.5))
                        .left(relative(knob))
                        .size(px(8.))
                        .rounded_full()
                        .bg(p.fg),
                ),
        )
}

/// The scan line `y` px down the picture, with the part not yet scanned covered.
fn scan_at(p: &Palette, y: f32, glow: bool) -> Vec<AnyElement> {
    let mut out = vec![
        div()
            .absolute()
            .left_0()
            .right_0()
            .top(px(y))
            .bottom_0()
            .bg(p.viewer.opacity(0.88))
            .into_any_element(),
    ];
    for &(t, a) in scan_line_layers(false, glow) {
        out.push(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(y - t / 2.))
                .h(px(t))
                .rounded(px(t / 2.))
                .bg(p.accent.opacity(a))
                .into_any_element(),
        );
    }
    out
}

impl Render for AppearancePreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let glow = self.key.is_some_and(|k| k.glow);
        let still = cx.reduce_motion();
        let edge = effects::edge(&p);

        // Scan, with the ring that Rich pulses on it during a scan.
        let scan = div()
            .h(px(20.))
            .px(px(12.))
            .rounded(px(p.radius.control))
            .bg(p.accent)
            .flex()
            .items_center()
            .child(
                icon(IconName::ScanLine)
                    .size(px(12.))
                    .text_color(p.accent_fg),
            );
        let ring = move |t: f32| {
            let mut s = effects::primary_shadow(&p);
            s.extend(effects::pulse_glow(&p, t));
            s
        };
        let scan = if still || !effects::scan_pulse(&p) {
            scan.shadow(ring(0.)).into_any_element()
        } else {
            scan.with_animation(
                "preview-pulse",
                Animation::new(Duration::from_secs_f32(effects::PULSE_SECONDS))
                    .repeat()
                    .with_easing(bounce(ease_in_out)),
                move |d, t| d.shadow(ring(t)),
            )
            .into_any_element()
        };
        let toolbar = div()
            .h(px(TOOLBAR))
            .flex_shrink_0()
            .h_flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .bg(p.panel)
            .border_b_1()
            .border_color(edge)
            .child(bar(&p, 28.))
            .child(bar(&p, 40.))
            .child(bar(&p, 22.))
            .child(div().flex_1())
            .child(scan);

        // The picture: soft sky over land, in neutral tones, as the scan line reads it.
        let sky = hsla(0.58, 0.22, 0.66, 1.);
        let land = hsla(0.09, 0.16, 0.34, 1.);
        let sweep = div().absolute().top_0().left_0().size_full();
        let sweep = if still {
            sweep
                .children(scan_at(&p, PICTURE * START, glow))
                .into_any_element()
        } else {
            sweep
                .with_animation(
                    "preview-sweep",
                    Animation::new(Duration::from_secs_f32(SWEEP_SECONDS)).repeat(),
                    // From part way down, so the first frame already shows some of the picture.
                    move |d, t| d.children(scan_at(&p, PICTURE * ((t + START) % 1.), glow)),
                )
                .into_any_element()
        };
        let picture = div()
            .relative()
            .w_full()
            .h(px(PICTURE))
            .overflow_hidden()
            .bg(linear_gradient(
                180.,
                linear_color_stop(sky, 0.),
                linear_color_stop(land, 1.),
            ))
            .child(sweep);
        let viewer = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .p(px(MARGIN))
            .bg(p.surround)
            .child(picture);
        let inspector = div()
            .w(px(112.))
            .h_full()
            .flex_shrink_0()
            .v_flex()
            .gap(px(7.))
            .p(px(8.))
            .bg(p.panel)
            .border_l_1()
            .border_color(edge)
            // Rich: the inspector floats over the viewer.
            .shadow(effects::float_shadow(&p))
            .child(card(&p, 0.35))
            .child(card(&p, 0.7));

        div()
            .size_full()
            .v_flex()
            .rounded(px(p.radius.card))
            .overflow_hidden()
            .bg(p.app)
            .border_1()
            .border_color(edge)
            .child(toolbar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .h_flex()
                    .child(viewer)
                    .child(inspector),
            )
    }
}
