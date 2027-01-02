//! The welcome guide's appearance preview: a small window in the current theme and style, with a
//! made-up scan running across a picture. The scan is drawn by the viewer's own live-scan code
//! (`live::draw_live`), so the unscanned-area effect and the scan line look as they will in a
//! real scan; in Rich, Scan has its ring. A view of its own, laid out cached, so its animation
//! draws only it and not the workspace.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::LiveEffect;
use super::fx::{BURST_LIFE, Burst};
use super::live::{LiveDraw, Orientation, draw_live};
use super::ridgelines;
use crate::icons::IconName;
use crate::render;
use crate::theme::{Palette, Style, effects, icon, palette};

/// The preview's height; the picture's is what the toolbar and the viewer's margin leave.
const HEIGHT: f32 = 132.;
const TOOLBAR: f32 = 26.;
const MARGIN: f32 = 10.;
const PICTURE_H: f32 = HEIGHT - TOOLBAR - 2. * MARGIN;
/// A wide frame, as a panorama on the drum shows.
const PICTURE_W: f32 = 228.;
/// The made-up picture's pixels.
const PIXELS: (u32, u32) = (106, 40);
/// One pass of the scan line from top to bottom.
const SWEEP_SECONDS: f32 = 5.;
/// How often a band of rows lands.
const BAND_SECONDS: f32 = 0.25;
/// Where the line stands at first, and stays with reduced motion: this much of the way down.
const START: f32 = 0.45;
/// Colors taken along the newest row, for the effects that use them.
const TINT_SAMPLES: usize = 24;

/// What the preview is drawn from; it draws again when this changes (and each frame while it
/// moves).
#[derive(Clone, Copy, PartialEq)]
struct Key {
    colors: [Hsla; 11],
    style: Style,
    effect: LiveEffect,
    full: bool,
    glow: bool,
    still: bool,
}

/// The live-scan settings the preview shows.
#[derive(Clone, Copy)]
pub(super) struct ScanLook {
    /// The effect as this computer shows it (its light stand-in without full effects).
    pub effect: LiveEffect,
    pub full: bool,
    pub glow: bool,
}

pub(super) struct AppearancePreview {
    key: Option<Key>,
    /// The made-up scan's picture, and its pixels for the row colors.
    picture: Arc<RenderImage>,
    pixels: image::RgbaImage,
    started: Instant,
}

impl AppearancePreview {
    pub(super) fn new() -> Self {
        let pixels = picture();
        AppearancePreview {
            key: None,
            picture: render::new_image(bgra(&pixels)),
            pixels,
            started: Instant::now(),
        }
    }

    /// Takes the theme now shown (also a theme under the pointer in the Theme menu) and the
    /// live-scan settings, and draws again only when they changed.
    pub(super) fn set(&mut self, look: ScanLook, cx: &mut Context<Self>) {
        let p = palette(cx);
        let key = Some(Key {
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
            effect: look.effect,
            full: look.full,
            glow: look.glow,
            still: cx.reduce_motion(),
        });
        if self.key != key {
            self.key = key;
            cx.notify();
        }
    }

    pub(super) fn layout() -> StyleRefinement {
        StyleRefinement::default().w_full().h(px(HEIGHT))
    }

    /// The colors of the picture's row at `f` (0..1 down), 0..1.
    fn row_tint(&self, f: f32) -> Vec<[f32; 3]> {
        let (w, h) = self.pixels.dimensions();
        let y = ((f * h as f32) as u32).min(h - 1);
        (0..TINT_SAMPLES)
            .map(|i| {
                let x = (i as u32 * w / TINT_SAMPLES as u32).min(w - 1);
                let px = self.pixels.get_pixel(x, y).0;
                [0, 1, 2].map(|c| f32::from(px[c]) / 255.)
            })
            .collect()
    }
}

/// A plain landscape in soft colors (sky, a horizon, a hill), for the made-up scan.
fn picture() -> image::RgbaImage {
    let (w, h) = PIXELS;
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
        let t = t.clamp(0., 1.);
        [0, 1, 2].map(|c| a[c] + (b[c] - a[c]) * t)
    };
    let (sky, haze) = ([0.45, 0.58, 0.72], [0.86, 0.76, 0.62]);
    let (field, shade) = ([0.36, 0.42, 0.30], [0.18, 0.17, 0.15]);
    image::RgbaImage::from_fn(w, h, |x, y| {
        let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
        let ridge = 0.58 - 0.12 * (u * 5.0 + 0.8).sin() * (1. - u * 0.4);
        let c = if v < ridge {
            mix(sky, haze, v / ridge)
        } else {
            mix(field, shade, (v - ridge) / (1. - ridge))
        };
        image::Rgba([
            (c[0] * 255.) as u8,
            (c[1] * 255.) as u8,
            (c[2] * 255.) as u8,
            255,
        ])
    })
}

/// GPUI takes images in BGRA order.
fn bgra(rgba: &image::RgbaImage) -> image::RgbaImage {
    let mut out = rgba.clone();
    for px in out.pixels_mut() {
        px.0.swap(0, 2);
    }
    out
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

impl Render for AppearancePreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let still = cx.reduce_motion();
        let edge = effects::edge(&p);
        let (effect, full, glow) = self.key.map_or((LiveEffect::default(), false, true), |k| {
            (k.effect, k.full, k.glow)
        });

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

        // The made-up scan: bands land every BAND_SECONDS and the line goes down in
        // SWEEP_SECONDS, then starts again at the top. It starts part way down, so the first
        // frame already shows some of the picture. Reduced motion holds it there.
        let elapsed = if still {
            0.
        } else {
            self.started.elapsed().as_secs_f32()
        };
        let clock = elapsed + START * SWEEP_SECONDS;
        let pass = (clock / SWEEP_SECONDS).floor() * SWEEP_SECONDS;
        let fraction = (clock - pass) / SWEEP_SECONDS;
        let band = |k: f32| pass + k * BAND_SECONDS;
        let landed = ((clock - pass) / BAND_SECONDS).floor();
        let bursts: Vec<Burst> = (0..=landed as i32)
            .map(|k| band(k as f32))
            .filter(|&at| clock - at < BURST_LIFE)
            .map(|at| Burst {
                t: at,
                at: (at - pass) / SWEEP_SECONDS,
                jump: BAND_SECONDS / SWEEP_SECONDS,
            })
            .collect();
        // The rows that landed lately, for Ridgelines. They go back into the pass before this
        // one, so the hills roll on when the line starts again at the top.
        let history: Vec<_> = if effect == LiveEffect::Ridgelines {
            let back = ((ridgelines::LIFE + 1.0) / BAND_SECONDS) as i32;
            (-back..=landed as i32)
                .map(|k| band(k as f32))
                .filter(|&at| clock - at < ridgelines::LIFE + 1.0)
                .map(|at| {
                    (
                        at,
                        self.row_tint(at.rem_euclid(SWEEP_SECONDS) / SWEEP_SECONDS),
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        let tint = self.row_tint(fraction);
        let draw = LiveDraw {
            orientation: Orientation::default(),
            fraction,
            scanning: true,
            effect,
            full,
            glow,
            t: if still { 0. } else { clock },
            boost: if still {
                0.
            } else {
                (-(clock - band(landed)) / 0.3).exp()
            },
            backdrop: Some(self.picture.clone()),
            frame: None,
            tint: &tint,
            bursts: &bursts,
            history: &history,
        };
        let layers = draw_live(&draw, &p, (0., 0., PICTURE_W, PICTURE_H));
        if !still {
            window.request_animation_frame();
        }
        let picture = div()
            .relative()
            .w(px(PICTURE_W))
            .h(px(PICTURE_H))
            .flex_shrink_0()
            .overflow_hidden()
            .child(
                img(ImageSource::Render(self.picture.clone()))
                    .size_full()
                    .object_fit(ObjectFit::Fill),
            )
            .children(layers);
        let viewer = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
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
