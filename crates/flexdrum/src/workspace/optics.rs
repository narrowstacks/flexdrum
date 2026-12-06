//! Light and optics effects for the live scan: Bokeh, Prism and Lens.
//!
//! Like `fx.rs`, the effect logic is pure: functions of time and the arriving rows that place
//! [`Blob`]s, soft sprites in scanner space. The viewer paints every blob from one cached
//! mask (a tinted, stretched and rotated monochrome sprite, see [`sprite_svg`]) instead of a
//! blurred GPU shadow, so a glow costs one texture sample per pixel rather than a few dozen
//! math operations, and all of them share a single draw batch.
//!
//! Positions are in scanner space like `fx.rs`: `u` along the scan line (0..1), `y` a fraction
//! of the scan growing in the direction the scan advances. Sizes are in points.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use gpui_kit::*;

use super::fx::{average, glow_color, tint_at, whiten};
use super::live::{NRect, Orientation};

/// The shape of a sprite mask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A soft gaussian-like blob: glows, beams, dust.
    Soft,
    /// A lens aperture seen out of focus: a faint disc with a brighter, soft rim.
    Disc,
    /// The same with six aperture blades.
    Hex,
}

/// A soft sprite of light. `w` runs along `angle` (radians from the scan line's direction, in
/// scanner points) and `h` across it; the blob is centered on (`u`, `y`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blob {
    pub u: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub angle: f32,
    pub color: [f32; 3],
    pub alpha: f32,
    pub kind: Kind,
}

fn hash(a: u32, b: u32, c: u32) -> u32 {
    super::live::hash(a, b, c)
}

fn unit(h: u32) -> f32 {
    (h >> 8) as f32 / (1u32 << 24) as f32
}

fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let k = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

fn luma(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

/// The newest row's color at `u`, averaged with its neighbors so dust and noise on the film
/// do not flip a glow's color. `fallback` before any row is developed.
pub fn tint_soft(tint: &[[f32; 3]], u: f32, fallback: [f32; 3]) -> [f32; 3] {
    if tint.is_empty() {
        return fallback;
    }
    let step = 1.0 / tint.len() as f32;
    let (a, b, c) = (
        tint_at(tint, u - step, fallback),
        tint_at(tint, u, fallback),
        tint_at(tint, u + step, fallback),
    );
    [0, 1, 2].map(|i| 0.25 * a[i] + 0.5 * b[i] + 0.25 * c[i])
}

/// How bright the scanned scene is at `u` (0.12..1), as the lens beams and bokeh see it: the
/// newest row's brightness with some gain, so a dim scan still lights up.
pub fn brightness(tint: &[[f32; 3]], u: f32) -> f32 {
    if tint.is_empty() {
        return 0.6;
    }
    let c = tint_soft(tint, u, [0.5; 3]);
    let peak = c[0].max(c[1]).max(c[2]);
    ((0.55 * peak + 0.45 * luma(c)) * 1.6).clamp(0.12, 1.0)
}

/// The bokeh discs' repeat distance in points: a disc starts this far ahead of the line and
/// drifts toward it, shrinking into focus.
pub const BOKEH_CYCLE: f32 = 560.0;

/// Bokeh: the area still to come is a lens focused on the scan line. Out-of-focus discs in the
/// colors of the arriving rows drift toward the line, shrink as they near it and sharpen out of
/// the blur into the image. Their size is the circle of confusion of their distance, discs
/// toward the edges are squashed into cat's eyes, and every band of rows that lands racks the
/// focus a little tighter for a moment. A broad glow along the line is the light itself.
#[allow(clippy::too_many_arguments)]
pub fn bokeh(
    t: f32,
    boost: f32,
    f: f32,
    along: f32,
    down: f32,
    tint: &[[f32; 3]],
    accent: [f32; 3],
    light: bool,
) -> Vec<Blob> {
    let room = 1.0 - f;
    if room <= 0.0 || along <= 0.0 || down <= 0.0 {
        return Vec::new();
    }
    let boost = boost.clamp(0.0, 1.0);
    let n: u32 = if light { 26 } else { 72 };
    let mut out = Vec::with_capacity(n as usize + 8);

    // The light on the line, in the colors beneath it.
    let spill: u32 = if light { 4 } else { 8 };
    for k in 0..spill {
        let u = (k as f32 + 0.5) / spill as f32;
        out.push(Blob {
            u,
            y: f,
            w: along / spill as f32 * 1.9,
            h: 150.0 + 60.0 * boost,
            angle: 0.0,
            color: glow_color(tint_soft(tint, u, accent), accent),
            alpha: (0.30 + 0.30 * boost) * (0.75 + 0.25 * brightness(tint, u)),
            kind: Kind::Soft,
        });
    }

    let cy = f + 0.5 * room;
    for i in 0..n {
        let h = hash(i, 0xB0, 0x4E);
        let (r1, r2, r3, r4) = (
            unit(h),
            unit(hash(h, 1, 0)),
            unit(hash(h, 2, 0)),
            unit(hash(h, 3, 0)),
        );
        let rate = 16.0 + 26.0 * r2;
        let cycle = (r3 + t * rate / BOKEH_CYCLE).rem_euclid(1.0);
        // Far end first: a disc is born at the top of its cycle and reaches the line at 0.
        let d = BOKEH_CYCLE * (1.0 - cycle);
        if d >= room * down {
            continue;
        }
        let u = r1 + 0.012 * (t * (0.3 + 0.4 * r4) + TAU * r2).sin();
        if !(-0.05..=1.05).contains(&u) {
            continue;
        }
        let y = f + d / down;
        // Circle of confusion grows with the distance from the focal plane (the line).
        let coc = (5.0 + 0.17 * d * (0.7 + 0.6 * r4)) * (1.0 - 0.28 * boost * (-d / 220.0).exp());
        // Born from the dark at the far end, absorbed into the image at the line.
        let life = smooth(0.0, 0.12, 1.0 - cycle) * smooth(0.0, 30.0, d);
        let near = (-d / 140.0).exp();
        let c = glow_color(tint_soft(tint, u, accent), accent);
        let c = whiten(c, 0.18 * near);
        let hex = i % 7 == 0;
        // Cat's eye: discs far from the optical axis are cut by the lens barrel, and squashed
        // along the direction to the axis.
        let (dx, dy) = ((u - 0.5) * along, (y - cy) * down);
        let off = (dx * dx + dy * dy).sqrt();
        let squash = 1.0 - 0.38 * smooth(0.15 * along, 0.65 * along, off);
        let a = (0.20 + 0.22 * r1 + 0.16 * r4)
            * (0.85 + 0.9 * boost * near)
            * (0.6 + 0.6 * brightness(tint, u))
            * if hex { 1.35 } else { 1.0 };
        out.push(Blob {
            u,
            y,
            w: coc * squash,
            h: coc,
            angle: dy.atan2(dx),
            color: c,
            alpha: (a * life).min(0.9),
            kind: if hex { Kind::Hex } else { Kind::Disc },
        });
    }
    out
}

/// The seven spectral colors, red to violet.
const SPECTRUM: [[f32; 3]; 7] = [
    [1.0, 0.12, 0.10],
    [1.0, 0.50, 0.05],
    [1.0, 0.90, 0.12],
    [0.25, 1.0, 0.30],
    [0.10, 0.80, 1.0],
    [0.25, 0.38, 1.0],
    [0.65, 0.22, 1.0],
];

/// How strongly spectral color `i` is carried by the scan color `c` (0..1).
fn spectral_weight(i: usize, c: [f32; 3]) -> f32 {
    let s = SPECTRUM[i];
    (s[0] * c[0] + s[1] * c[1] + s[2] * c[2]) / (s[0] + s[1] + s[2])
}

/// Prism: the scan line is a slit of white light and glass in front of it fans each beam out
/// into a spectrum that reaches into the rows to come. Each emitter fans out the colors its
/// own part of the scan carries (a blue sky throws mostly blue), the fan widens and kicks every
/// time rows land and settles, and ghost reflections of the lens slide the other way as the
/// read head sweeps along.
#[allow(clippy::too_many_arguments)]
pub fn prism(
    t: f32,
    boost: f32,
    f: f32,
    along: f32,
    down: f32,
    tint: &[[f32; 3]],
    accent: [f32; 3],
    light: bool,
) -> Vec<Blob> {
    let room = 1.0 - f;
    if room <= 0.0 || along <= 0.0 || down <= 0.0 {
        return Vec::new();
    }
    let boost = boost.clamp(0.0, 1.0);
    let emitters: u32 = if light { 2 } else { 4 };
    let reach = (room * down).min(down * 0.7).min(460.0);
    let mut out = Vec::with_capacity(emitters as usize * 16 + 8);
    for k in 0..emitters {
        let h = hash(k, 0x9C, 0x15);
        let u = (k as f32 + 0.5) / emitters as f32 + 0.5 / emitters as f32 * 0.5 * (t * 0.17 + TAU * unit(h)).sin();
        let c = tint_soft(tint, u, [0.8, 0.8, 0.8]);
        // Raw scene color with gain: a dark scan throws a dim spectrum.
        let local = [0, 1, 2].map(|i| (c[i] * 1.6).min(1.0));
        let lum = brightness(tint, u);
        let spread = (0.085 + 0.025 * (t * 0.45 + k as f32 * 1.9).sin()) * (1.0 + 1.5 * boost);
        let fan = FRAC_PI_2;
        // The slit's white-hot source.
        out.push(Blob {
            u,
            y: f,
            w: 120.0 + 70.0 * boost,
            h: 70.0 + 30.0 * boost,
            angle: 0.0,
            color: whiten(glow_color(c, accent), 0.55),
            alpha: 0.42 + 0.3 * boost,
            kind: Kind::Soft,
        });
        for (i, s) in SPECTRUM.iter().enumerate() {
            let wgt = 0.25 + 0.75 * spectral_weight(i, local);
            let theta = fan + (i as f32 - 3.0) * spread;
            let len = reach * (0.55 + 0.45 * wgt) * (1.0 + 0.3 * boost);
            let width = 26.0 + 0.045 * len;
            let pos = (t * 0.7 - i as f32 * 0.5 + k as f32 * 2.3).sin();
            let a = (0.16 + 0.26 * lum) * wgt * (1.0 + 0.5 * boost) * (0.9 + 0.1 * pos);
            // The broad beam. Its center is on the slit and half of it lies behind the line,
            // where the viewer's clip hides it.
            out.push(Blob {
                u,
                y: f,
                w: len * 2.0,
                h: width,
                angle: theta,
                color: *s,
                alpha: a.min(0.9),
                kind: Kind::Soft,
            });
            // The bright narrow core.
            out.push(Blob {
                u,
                y: f,
                w: len * 1.5,
                h: 3.0 + 0.012 * len,
                angle: theta,
                color: whiten(*s, 0.5),
                alpha: (a * 1.6).min(0.95),
                kind: Kind::Soft,
            });
        }
    }
    if !light {
        // Ghosts of the lens: rings strung along the axis from the read head through the
        // middle, sliding opposite to the head.
        let head = 0.5 + 0.47 * (t * 1.35).sin();
        let avg = glow_color(average(tint).unwrap_or(accent), accent);
        for (g, (dist, size, shift)) in [(70.0f32, 54.0f32, 0.35f32), (150.0, 86.0, 0.6), (260.0, 130.0, 0.9)]
            .into_iter()
            .enumerate()
        {
            if dist / down > room {
                continue;
            }
            let hue = SPECTRUM[(g * 2 + 1) % 7];
            out.push(Blob {
                u: 0.5 - (head - 0.5) * shift,
                y: f + dist / down,
                w: size,
                h: size,
                angle: PI * 0.1 * g as f32,
                color: [0, 1, 2].map(|i| 0.5 * hue[i] + 0.5 * avg[i]),
                alpha: (0.07 + 0.11 * boost) * (1.0 - g as f32 * 0.2),
                kind: Kind::Hex,
            });
        }
    }
    out
}

/// Where the lens focuses, in points ahead of the line: it hunts about a middle distance, and
/// swings and settles again every time rows land.
pub fn focus_distance(t: f32, boost: f32, room_pts: f32) -> f32 {
    let base = (room_pts * 0.55).clamp(60.0, 300.0);
    base * (1.0 + 0.16 * (t * 0.8).sin() + 0.34 * boost.clamp(0.0, 1.0) * (t * 9.0).sin())
}

/// Lens: light through the film is gathered by a lens and brought to a focus. One beam leaves
/// every few points of the line, as bright as the scene is there (a dense, dark patch passes
/// little light), and they all lean toward a focal point that hunts back and forth and rings
/// when rows land. Where they cross, the light blooms into a star the color of the scan, and
/// dust motes drift through the beams catching it.
#[allow(clippy::too_many_arguments)]
pub fn lens(
    t: f32,
    boost: f32,
    f: f32,
    along: f32,
    down: f32,
    tint: &[[f32; 3]],
    accent: [f32; 3],
    light: bool,
) -> Vec<Blob> {
    let room = 1.0 - f;
    if room <= 0.0 || along <= 0.0 || down <= 0.0 || room * down < 40.0 {
        return Vec::new();
    }
    let boost = boost.clamp(0.0, 1.0);
    let cols: u32 = if light { 18 } else { 40 };
    let focus = focus_distance(t, boost, room * down).min(room * down * 0.95);
    let fu = 0.5 + 0.05 * (t * 0.37).sin();
    let mut out = Vec::with_capacity(cols as usize + 48);
    let mut sum = 0.0;
    for i in 0..cols {
        let u = (i as f32 + 0.5) / cols as f32;
        let lum = brightness(tint, u);
        sum += lum;
        let c = glow_color(tint_soft(tint, u, accent), accent);
        // The beam leans toward the focus and runs on past it.
        let dx = (fu - u) * along;
        let theta = focus.atan2(dx);
        let len = (focus * (1.0 + 0.65 * lum)).hypot(dx).min(room * down * 1.1);
        let shimmer = 0.85 + 0.15 * (t * (1.1 + 1.3 * unit(hash(i, 0x1E, 5))) + TAU * unit(hash(i, 0x1E, 6))).sin();
        let a = (0.07 + 0.5 * lum.powf(1.3)) * shimmer * (0.85 + 0.7 * boost);
        out.push(Blob {
            u,
            y: f,
            w: len * 2.0,
            h: (along / cols as f32 * 1.1).clamp(6.0, 40.0),
            angle: theta,
            color: c,
            alpha: a.min(0.8),
            kind: Kind::Soft,
        });
    }
    // The hotspot where the beams cross.
    let mean = sum / cols as f32;
    let avg = whiten(glow_color(average(tint).unwrap_or(accent), accent), 0.55);
    let fy = f + focus / down;
    let bloom = 0.35 + 0.65 * mean + 0.5 * boost;
    out.push(Blob {
        u: fu,
        y: fy,
        w: 130.0 * (0.8 + 0.4 * mean),
        h: 130.0 * (0.8 + 0.4 * mean),
        angle: 0.0,
        color: avg,
        alpha: (0.40 * bloom).min(0.85),
        kind: Kind::Soft,
    });
    for (axis, (w, h)) in [(520.0f32, 7.0f32), (7.0, 230.0)].into_iter().enumerate() {
        out.push(Blob {
            u: fu,
            y: fy,
            w,
            h,
            angle: if axis == 0 { 0.0 } else { FRAC_PI_2 },
            color: avg,
            alpha: (0.34 * bloom).min(0.9),
            kind: Kind::Soft,
        });
    }
    if !light {
        // Dust in the light: motes drifting slowly ahead of the line, brightest near beams.
        for m in 0..36u32 {
            let h = hash(m, 0xD5, 0x7);
            let (r1, r2, r3) = (unit(h), unit(hash(h, 1, 0)), unit(hash(h, 2, 0)));
            let d = ((r2 + t * (0.01 + 0.012 * r3)).rem_euclid(1.0)) * room * down * 0.9;
            let u = r1 + 0.02 * (t * (0.2 + 0.3 * r3) + TAU * r2).sin();
            let lum = brightness(tint, u);
            let tw = 0.5 + 0.5 * (t * (0.8 + 1.8 * r3) + TAU * r1).sin();
            // The nearer the focal plane, the sharper the mote glints.
            let near = (-((d - focus) / 90.0).powi(2)).exp();
            out.push(Blob {
                u,
                y: f + d / down,
                w: 3.0 + 4.0 * r3 + 3.0 * near,
                h: 3.0 + 4.0 * r3 + 3.0 * near,
                angle: 0.0,
                color: whiten(glow_color(tint_soft(tint, u, accent), accent), 0.6),
                alpha: ((0.10 + 0.5 * near) * lum * (0.35 + 0.65 * tw) * smooth(0.0, 20.0, d)).min(0.9),
                kind: Kind::Soft,
            });
        }
    }
    out
}

/// Edge length of every cached sprite mask, in points.
pub const SPRITE: f32 = 64.0;

/// The SVG of a sprite mask: white on transparent, `SPRITE` points square.
pub fn sprite_svg(kind: Kind) -> String {
    let s = SPRITE;
    let c = s / 2.0;
    // A gaussian falloff sampled into gradient stops, forced to zero at the edge.
    let stops = |f: &dyn Fn(f32) -> f32| {
        (0..=12)
            .map(|i| {
                let r = i as f32 / 12.0;
                format!(
                    "<stop offset=\"{r:.4}\" stop-color=\"#fff\" stop-opacity=\"{:.4}\"/>",
                    f(r).clamp(0.0, 1.0)
                )
            })
            .collect::<String>()
    };
    let body = match kind {
        Kind::Soft => {
            let edge = (-4.5f32).exp();
            let g = stops(&|r| ((-4.5 * r * r).exp() - edge) / (1.0 - edge));
            format!(
                "<defs><radialGradient id=\"g\">{g}</radialGradient></defs><circle cx=\"{c}\" cy=\"{c}\" r=\"{c}\" fill=\"url(#g)\"/>"
            )
        }
        Kind::Disc => {
            // A flat faint disc with a brighter rim that softens into the outside.
            let g = stops(&|r| {
                let rim = (-(((r - 0.9) / 0.07).powi(2))).exp();
                (0.42 + 0.58 * rim) * (1.0 - smooth(0.93, 1.0, r))
            });
            format!(
                "<defs><radialGradient id=\"g\">{g}</radialGradient></defs><circle cx=\"{c}\" cy=\"{c}\" r=\"{c}\" fill=\"url(#g)\"/>"
            )
        }
        Kind::Hex => {
            let pts = (0..6)
                .map(|i| {
                    let a = TAU * i as f32 / 6.0 + PI / 6.0;
                    format!("{:.3},{:.3}", c + (c - 2.5) * a.cos(), c + (c - 2.5) * a.sin())
                })
                .collect::<Vec<_>>()
                .join(" ");
            format!(
                "<defs><filter id=\"b\" x=\"-10%\" y=\"-10%\" width=\"120%\" height=\"120%\"><feGaussianBlur stdDeviation=\"1.1\"/></filter></defs><polygon points=\"{pts}\" fill=\"#fff\" fill-opacity=\"0.42\" stroke=\"#fff\" stroke-width=\"3.2\" stroke-opacity=\"0.95\" stroke-linejoin=\"round\" filter=\"url(#b)\"/>"
            )
        }
    };
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{s}\" height=\"{s}\" viewBox=\"0 0 {s} {s}\">{body}</svg>")
}

/// The sprite's stretch and turn as a 2x2 matrix `[[a, b], [c, d]]` (row-major) for a blob that
/// should measure `w` by `h` points with its long axis at `angle` radians, from the mask's
/// native `SPRITE` square.
pub fn sprite_matrix(w: f32, h: f32, angle: f32) -> [[f32; 2]; 2] {
    let (sx, sy) = (w / SPRITE, h / SPRITE);
    let (c, s) = (angle.cos(), angle.sin());
    [[c * sx, -s * sy], [s * sx, c * sy]]
}

/// Paints `blobs` straight onto the GPU: no layout, one cached mask per [`Kind`] stretched,
/// turned and tinted per blob. `clip` (normalized to `area`) keeps them inside part of it.
/// Drawn in one layer so the sprites share a batch.
pub fn blob_canvas(
    blobs: Vec<Blob>,
    o: Orientation,
    area: (f32, f32, f32, f32),
    clip: Option<NRect>,
    along: f32,
    down: f32,
) -> AnyElement {
    let (ax, ay, aw, ah) = area;
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let scale = window.scale_factor();
            let at = |r: NRect| {
                Bounds::new(
                    bounds.origin + point(px(r.x * aw), px(r.y * ah)),
                    size(px(r.w * aw), px(r.h * ah)),
                )
            };
            let mask = clip.map_or(bounds, at);
            // A vector in scanner points as it lies in the viewer, in points.
            let view_vec = |dx: f32, dy: f32| {
                let (x0, y0) = o.point((0.5, 0.5));
                let (x1, y1) = o.point((0.5 + dx / along, 0.5 + dy / down));
                ((x1 - x0) * aw, (y1 - y0) * ah)
            };
            window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
                window.paint_layer(mask, |window| {
                    for b in &blobs {
                        if b.alpha < 0.004 {
                            continue;
                        }
                        let (vx, vy) = o.point((b.u, b.y));
                        let (cx_pt, cy_pt) = (
                            f32::from(bounds.origin.x) + vx * aw,
                            f32::from(bounds.origin.y) + vy * ah,
                        );
                        let (lx, ly) = view_vec(b.angle.cos(), b.angle.sin());
                        let angle = ly.atan2(lx);
                        let [[m00, m01], [m10, m11]] = sprite_matrix(b.w, b.h, angle);
                        // The mask is drawn centered on a whole point; the transform turns it
                        // about the origin of the window, so shift by the difference.
                        let (ix, iy) = (cx_pt.round(), cy_pt.round());
                        let (tx, ty) = (
                            cx_pt * scale - (m00 * ix + m01 * iy) * scale,
                            cy_pt * scale - (m10 * ix + m11 * iy) * scale,
                        );
                        let tm = TransformationMatrix {
                            rotation_scale: [[m00, m01], [m10, m11]],
                            translation: [tx, ty],
                        };
                        let [r, g, bl] = b.color;
                        let color = Hsla::from(Rgba { r, g, b: bl, a: b.alpha });
                        let half = SPRITE / 2.0;
                        let _ = window.paint_svg(
                            Bounds::new(
                                point(px(ix - half), px(iy - half)),
                                size(px(SPRITE), px(SPRITE)),
                            ),
                            sprite_path(b.kind),
                            Some(sprite_bytes(b.kind)),
                            tm,
                            color,
                            cx,
                        );
                    }
                });
            });
        },
    )
    .absolute()
    .left(px(ax))
    .top(px(ay))
    .w(px(aw))
    .h(px(ah))
    .into_any_element()
}

fn sprite_path(kind: Kind) -> SharedString {
    SharedString::from(match kind {
        Kind::Soft => "flexdrum://fx/soft",
        Kind::Disc => "flexdrum://fx/disc",
        Kind::Hex => "flexdrum://fx/hex",
    })
}

/// The mask's SVG, built once (the atlas only asks for it on a miss, but the call site needs
/// bytes at hand).
fn sprite_bytes(kind: Kind) -> &'static [u8] {
    use std::sync::OnceLock;
    static MASKS: OnceLock<[String; 3]> = OnceLock::new();
    let m = MASKS.get_or_init(|| [Kind::Soft, Kind::Disc, Kind::Hex].map(sprite_svg));
    m[kind as usize].as_bytes()
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would bring in GPUI's own `test` attribute.
    use super::{
        Blob, FRAC_PI_2, Kind, SPECTRUM, bokeh, focus_distance, lens, prism, sprite_matrix,
        sprite_svg,
    };

    const AMBER: [f32; 3] = [1.0, 0.7, 0.2];
    const GREEN: [[f32; 3]; 80] = [[0.2, 0.9, 0.4]; 80];

    fn sane(blobs: &[Blob], f: f32) {
        for b in blobs {
            assert!((0.0..=1.0).contains(&b.alpha), "{b:?}");
            assert!(b.w > 0.0 && b.h > 0.0, "{b:?}");
            assert!(b.y >= f - 1e-4, "behind the line: {b:?}");
            assert!(b.color.iter().all(|c| (0.0..=1.0001).contains(c)), "{b:?}");
        }
    }

    #[test]
    fn bokeh_discs_shrink_as_they_near_the_line_and_move() {
        let at = |t: f32| bokeh(t, 0.0, 0.3, 800.0, 600.0, &GREEN, AMBER, false);
        let a = at(1.0);
        assert!(a.len() > 40, "{}", a.len());
        sane(&a, 0.3);
        assert_ne!(a, at(2.0));
        assert_eq!(a, at(1.0), "deterministic");
        // The size follows the distance from the line, apart from the cat's eye squash.
        let discs: Vec<_> = a.iter().filter(|b| b.kind != Kind::Soft).collect();
        let near = discs.iter().filter(|b| (b.y - 0.3) * 600.0 < 100.0);
        let far = discs.iter().filter(|b| (b.y - 0.3) * 600.0 > 300.0);
        let mean = |it: &mut dyn Iterator<Item = &&Blob>| {
            let v: Vec<f32> = it.map(|b| b.h).collect();
            v.iter().sum::<f32>() / v.len().max(1) as f32
        };
        assert!(mean(&mut far.into_iter()) > mean(&mut near.into_iter()) * 2.0);
        // Landing rows brighten the discs by the line.
        let sum = |v: &[Blob]| v.iter().map(|b| b.alpha).sum::<f32>();
        assert!(sum(&bokeh(1.0, 1.0, 0.3, 800.0, 600.0, &GREEN, AMBER, false)) > sum(&a));
        // The light variant draws fewer sprites; a finished scan draws none.
        assert!(bokeh(1.0, 0.0, 0.3, 800.0, 600.0, &GREEN, AMBER, true).len() < a.len() / 2);
        assert!(bokeh(1.0, 0.0, 1.0, 800.0, 600.0, &GREEN, AMBER, false).is_empty());
        // The still frame (reduced motion) has something to show.
        assert!(!bokeh(0.0, 0.0, 0.0, 800.0, 600.0, &[], AMBER, true).is_empty());
    }

    #[test]
    fn prism_fans_the_colors_the_scan_carries() {
        let blue = vec![[0.1, 0.2, 0.9]; 80];
        let red = vec![[0.9, 0.2, 0.1]; 80];
        let a = prism(1.0, 0.0, 0.3, 800.0, 600.0, &blue, AMBER, false);
        sane(&a, 0.3);
        assert!(a.len() > 50, "{}", a.len());
        // Strongest band follows the scan's color: violet beats red under blue, and the
        // other way round under red.
        let band = |v: &[Blob], col: [f32; 3]| {
            v.iter()
                .filter(|b| b.color == col)
                .map(|b| b.alpha)
                .sum::<f32>()
        };
        assert!(band(&a, SPECTRUM[5]) > band(&a, SPECTRUM[0]));
        let r = prism(1.0, 0.0, 0.3, 800.0, 600.0, &red, AMBER, false);
        assert!(band(&r, SPECTRUM[0]) > band(&r, SPECTRUM[5]));
        // The fan opens when rows land, and the emitters and ghosts move.
        let spread = |v: &[Blob]| {
            let angles: Vec<f32> = v
                .iter()
                .filter(|b| b.color == SPECTRUM[0] || b.color == SPECTRUM[6])
                .map(|b| b.angle)
                .collect();
            angles.iter().cloned().fold(f32::MIN, f32::max)
                - angles.iter().cloned().fold(f32::MAX, f32::min)
        };
        let kicked = prism(1.0, 1.0, 0.3, 800.0, 600.0, &blue, AMBER, false);
        assert!(spread(&kicked) > spread(&a) * 1.5);
        assert_ne!(a, prism(2.0, 0.0, 0.3, 800.0, 600.0, &blue, AMBER, false));
        assert!(prism(1.0, 0.0, 0.3, 800.0, 600.0, &blue, AMBER, true).len() < a.len() / 2);
        assert!(prism(1.0, 0.0, 1.0, 800.0, 600.0, &blue, AMBER, false).is_empty());
    }

    #[test]
    fn lens_beams_follow_the_scene_and_meet_at_a_hunting_focus() {
        let mut row = vec![[0.9, 0.9, 0.9]; 80];
        for p in row.iter_mut().take(20) {
            *p = [0.03, 0.03, 0.03];
        }
        let a = lens(1.0, 0.0, 0.3, 800.0, 600.0, &row, AMBER, false);
        sane(&a, 0.3 - 1e-3);
        // The dark patch (left quarter) passes less light than the bright part.
        let beams: Vec<_> = a.iter().filter(|b| b.y == 0.3 && b.kind == Kind::Soft).collect();
        assert_eq!(beams.len(), 40);
        assert!(beams[2].alpha < beams[30].alpha * 0.5);
        // Beams lean toward the middle from both sides.
        assert!(beams[2].angle.cos() > 0.0 && beams[37].angle.cos() < 0.0);
        // The focus hunts, and rings when rows land.
        let fd = |t: f32, b: f32| focus_distance(t, b, 300.0);
        assert!((fd(0.0, 0.0) - fd(2.0, 0.0)).abs() > 5.0);
        assert!((fd(0.1, 0.0) - fd(0.1, 1.0)).abs() > 20.0);
        assert!(fd(1.0, 1.0) > 0.0);
        assert!(lens(1.0, 0.0, 0.3, 800.0, 600.0, &row, AMBER, true).len() < a.len() / 2);
        assert!(lens(1.0, 0.0, 1.0, 800.0, 600.0, &row, AMBER, false).is_empty());
        assert_eq!(a, lens(1.0, 0.0, 0.3, 800.0, 600.0, &row, AMBER, false));
    }

    #[test]
    fn sprite_masks_and_matrix() {
        for k in [Kind::Soft, Kind::Disc, Kind::Hex] {
            let s = sprite_svg(k);
            assert!(s.starts_with("<svg") && s.ends_with("</svg>"));
        }
        let m = sprite_matrix(128.0, 32.0, 0.0);
        assert_eq!(m, [[2.0, 0.0], [0.0, 0.5]]);
        let q = sprite_matrix(64.0, 64.0, FRAC_PI_2);
        assert!(q[0][0].abs() < 1e-5 && (q[1][0] - 1.0).abs() < 1e-5);
    }
}
