//! The Ridgelines live effect: every fraction of a second the newest row leaves the scan line as
//! a curve, high where the row is bright and in the row's colors. The scan line is the horizon:
//! the curves grow and spread apart as they come closer, like flying over hills, and each one
//! hides what is behind it.
//!
//! [`ridgelines`] is a pure function of time and the rows that arrived, like the effects in
//! [`super::fx`]; [`ridge_canvas`] paints it. It uses no blurred glows, so it also runs with
//! light effects, with fewer curves and no halo.

use std::f32::consts::TAU;

use gpui_kit::*;

use super::fx::{average, glow_color, mix, tint_at, vivid, whiten};
use super::live::{LiveDraw, LiveOrient, NRect};

/// Seconds a ridge takes to roll out and fade.
pub const LIFE: f32 = 5.2;
/// Seconds between ridges.
const SLOT: f32 = 0.26;
const SLOT_LIGHT: f32 = 0.4;
/// Curve steps along the line.
const POINTS: usize = 60;
/// How far the ridges travel, in points, and their height at the end, where there is room.
const REACH: f32 = 480.0;
const HEIGHT: f32 = 106.0;
/// Ridges that travel less than this are in a small picture (the welcome guide's preview).
const SMALL: f32 = 160.0;
/// How far a ridge's body goes below its lowest point, to reach under the next one.
const DEPTH: f32 = 46.0;

/// The newest row's colors when a band of rows landed (seconds since the scan began).
pub type Landed = (f32, Vec<[f32; 3]>);

/// Adds the row that landed at `t`, and lets go of rows that no ridge needs any more.
pub fn land(history: &mut Vec<Landed>, t: f32, tint: Vec<[f32; 3]>) {
    // The newest row older than every ridge stays: the oldest ridge is made from it.
    let old = history.partition_point(|(at, _)| t - at > LIFE + 1.0);
    history.drain(..old.saturating_sub(1));
    history.push((t, tint));
}

/// One ridge. They are drawn from the scan line outward, so a near one hides those behind it.
pub struct Ridge {
    /// Where the crest is at evenly spaced places along the line (fraction of the scan).
    pub crest: Vec<f32>,
    pub colors: Vec<[f32; 3]>,
    /// The lowest point of the ridge's body (fraction of the scan).
    pub foot: f32,
    pub body: [f32; 3],
    pub alpha: f32,
    /// Width of the crest's line, in points.
    pub width: f32,
}

fn luma(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

/// The row as it was at the moment `at`, eased from one band to the next and averaged over its
/// neighbors, so grain and dust do not make spikes.
fn row(history: &[Landed], at: f32, accent: [f32; 3]) -> Vec<[f32; 3]> {
    let i = history.partition_point(|(t, _)| *t <= at);
    let new = &history[i.saturating_sub(1)];
    let old = &history[i.saturating_sub(2)];
    let k = ((at - new.0) / 0.35).clamp(0.0, 1.0);
    (0..=POINTS)
        .map(|p| {
            let u = p as f32 / POINTS as f32;
            let mut c = [0.0; 3];
            for (j, w) in [(-2.0, 0.1), (-1.0, 0.2), (0.0, 0.4), (1.0, 0.2), (2.0, 0.1)] {
                let v = u + j / 80.0;
                let m = mix(tint_at(&old.1, v, accent), tint_at(&new.1, v, accent), k);
                c = [0, 1, 2].map(|q| c[q] + w * m[q]);
            }
            c
        })
        .collect()
}

/// How flat the profile is around each place (1 flat, 0 detailed), without hard edges.
fn calm(h: &[f32]) -> Vec<f32> {
    let around = |i: usize, r: usize| i.saturating_sub(r)..(i + r + 1).min(h.len());
    let flat: Vec<f32> = (0..h.len())
        .map(|i| {
            let (lo, hi) = h[around(i, 6)]
                .iter()
                .fold((f32::MAX, f32::MIN), |(l, h), &v| (l.min(v), h.max(v)));
            1.0 - ((hi - lo) / 0.3).min(1.0)
        })
        .collect();
    (0..h.len())
        .map(|i| {
            let near = &flat[around(i, 5)];
            near.iter().sum::<f32>() / near.len() as f32
        })
        .collect()
}

/// The ridges at `t` seconds, the one nearest the scan line first. `f` is where the line is,
/// `along` and `down` the scan's size in points along and across the line, `boost` 0..1 (just
/// after rows arrive), `light` for fewer of them.
#[allow(clippy::too_many_arguments)]
pub fn ridgelines(
    t: f32,
    boost: f32,
    history: &[Landed],
    f: f32,
    along: f32,
    down: f32,
    accent: [f32; 3],
    light: bool,
) -> Vec<Ridge> {
    let Some(&(first, _)) = history.first() else {
        return Vec::new();
    };
    if along <= 0.0 || down <= 0.0 || f >= 1.0 {
        return Vec::new();
    }
    let reach = (down * 0.75).min(REACH);
    // A small picture gets lower hills, and half as many.
    let scale = (reach / REACH).powf(0.7).min(along / 300.0);
    let slot = if light { SLOT_LIGHT } else { SLOT } * if reach < SMALL { 2.0 } else { 1.0 };
    let now = (t / slot).floor() as i64;
    let mut out = Vec::new();
    for s in (now - (LIFE / slot) as i64..=now).rev() {
        let born = s as f32 * slot;
        let age = t - born;
        if born < first || !(0.0..LIFE).contains(&age) {
            continue;
        }
        let life = age / LIFE;
        // Slow at the horizon, faster as it comes closer.
        let far = 0.35 * life + 0.65 * life.powf(1.9);
        let place = f + far * reach / down;
        let amp = (14.0 + (HEIGHT - 14.0) * far)
            * scale
            * (age / 0.9).min(1.0)
            * (1.0 + 0.1 * boost * (1.0 - life));
        if place - amp / down >= 1.0 {
            continue;
        }
        let colors = row(history, born, accent);
        let (lo, hi) = colors
            .iter()
            .map(|&c| luma(c))
            .fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(v), h.max(v)));
        // A row with little contrast is stretched, up to a limit.
        let gain = 1.0 / (hi - lo).max(0.25);
        let heights: Vec<f32> = colors.iter().map(|&c| (luma(c) - lo) * gain).collect();
        let calm = calm(&heights);
        let crest: Vec<f32> = heights
            .iter()
            .zip(&calm)
            .enumerate()
            .map(|(i, (&h, &calm))| {
                // A swell rolls through the flat parts (a clear sky, a blown highlight).
                let u = i as f32 / POINTS as f32;
                let s = s as f32 * slot;
                let swell = 0.6 * (TAU * (u * 1.4 + t * 0.16 + s * 0.31)).sin()
                    + 0.4 * (TAU * (u * 3.3 - t * 0.11 + s * 0.53)).sin();
                let h = h + 0.06 + (0.04 + 0.2 * calm) * swell;
                place + amp * (0.35 - h) / down
            })
            .collect();
        let low = crest.iter().copied().fold(place, f32::max);
        out.push(Ridge {
            foot: low + DEPTH * (slot / SLOT) * (reach / REACH) / down,
            crest,
            body: glow_color(average(&colors).unwrap_or(accent), accent),
            colors: colors
                .iter()
                .zip(&heights)
                .map(|(&c, &h)| {
                    let c = mix(vivid(c), vivid(accent), 0.15).map(|v| v * (0.55 + 0.45 * h));
                    whiten(c, 0.25 * h * (1.0 - life))
                })
                .collect(),
            alpha: ((1.0 - life) / 0.45).min(1.0) * (age / 0.5).min(1.0),
            width: 0.9 + 1.5 * far * scale,
        });
    }
    out
}

/// A smooth curve through `pts`, from its first point, where the path already is: quadratics
/// between the points' middles.
fn smooth(path: &mut PathBuilder, pts: &[Point<Pixels>]) {
    for w in pts.windows(2).skip(1) {
        path.curve_to(
            point((w[0].x + w[1].x) / 2.0, (w[0].y + w[1].y) / 2.0),
            w[0],
        );
    }
    if let Some(&last) = pts.last() {
        path.line_to(last);
    }
}

/// The effect over the rows still to come. `ground` is their placeholder color: each ridge's
/// body fades into it.
pub(super) fn ridge_canvas(
    d: &LiveDraw,
    accent: [f32; 3],
    ground: Hsla,
    area: (f32, f32, f32, f32),
    (along, down): (f32, f32),
) -> AnyElement {
    let (ax, ay, aw, ah) = area;
    let (o, f, light) = (d.orientation, d.fraction, !d.full);
    // Reduced motion holds the time at 0: the newest row makes a still set of ridges.
    let still;
    let history = if d.t == 0.0 && !d.tint.is_empty() {
        still = [(-2.0 * LIFE, d.tint.to_vec())];
        &still[..]
    } else {
        d.history
    };
    let ridges = ridgelines(d.t, d.boost, history, f, along, down, accent, light);
    let ahead = o.advance_angle();
    let across = {
        let (a, b) = (o.point((0.0, 0.5)), o.point((1.0, 0.5)));
        match ((b.0 - a.0).round() as i32, (b.1 - a.1).round() as i32) {
            (1, _) => 90.0,
            (-1, _) => 270.0,
            (_, 1) => 180.0,
            _ => 0.0,
        }
    };
    let rest = o.rect(NRect {
        x: 0.0,
        y: f,
        w: 1.0,
        h: 1.0 - f,
    });
    let color = |[r, g, b]: [f32; 3], a: f32| Hsla::from(Rgba { r, g, b, a });
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let at = |u: f32, y: f32| {
                let (x, y) = o.point((u, y));
                bounds.origin + point(px(x * aw), px(y * ah))
            };
            let mask = Bounds::new(
                bounds.origin + point(px(rest.x * aw), px(rest.y * ah)),
                size(px(rest.w * aw), px(rest.h * ah)),
            );
            window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
                for r in &ridges {
                    let n = r.crest.len() - 1;
                    let pts: Vec<_> = (0..=n)
                        .map(|i| at(i as f32 / n as f32, r.crest[i]))
                        .collect();
                    let mut body = PathBuilder::fill();
                    body.move_to(pts[0]);
                    smooth(&mut body, &pts);
                    body.line_to(at(1.0, r.foot));
                    body.line_to(at(0.0, r.foot));
                    body.close();
                    if let Ok(path) = body.build() {
                        let top = ground.blend(color(r.body, 0.3 * r.alpha));
                        window.paint_path(
                            path,
                            linear_gradient(
                                ahead,
                                linear_color_stop(top, 0.0),
                                linear_color_stop(ground, 1.0),
                            ),
                        );
                    }
                    // A path takes two gradient stops, so the crest is drawn in pieces to follow
                    // the row's colors. Its halo is faint enough for one piece.
                    let mut line = |i0: usize, i1: usize, width: f32, alpha: f32| {
                        let mut line = PathBuilder::stroke(px(width));
                        line.move_to(pts[i0]);
                        smooth(&mut line, &pts[i0..=i1]);
                        if let Ok(path) = line.build() {
                            window.paint_path(
                                path,
                                linear_gradient(
                                    across,
                                    linear_color_stop(color(r.colors[i0], alpha), 0.0),
                                    linear_color_stop(color(r.colors[i1], alpha), 1.0),
                                ),
                            );
                        }
                    };
                    let pieces = if light { 4 } else { 10 };
                    if !light {
                        line(0, n, r.width * 4.5, 0.16 * r.alpha);
                    }
                    for k in 0..pieces {
                        line(k * n / pieces, (k + 1) * n / pieces, r.width, r.alpha);
                    }
                }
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

#[cfg(test)]
mod tests {
    use super::{LIFE, Landed, Ridge, land, ridgelines};

    const ACCENT: [f32; 3] = [1.0, 0.7, 0.2];

    fn at(t: f32, history: &[Landed], f: f32, light: bool) -> Vec<Ridge> {
        ridgelines(t, 0.0, history, f, 600.0, 800.0, ACCENT, light)
    }

    /// Dark, with one bright place two thirds along the line.
    fn peak() -> Vec<[f32; 3]> {
        (0..80)
            .map(|i| [if (48..58).contains(&i) { 0.9 } else { 0.1 }; 3])
            .collect()
    }

    #[test]
    fn nothing_rolls_out_before_a_row_lands_or_after_the_scan() {
        assert!(at(3.0, &[], 0.3, false).is_empty());
        let rows = [(4.0, peak())];
        assert!(at(3.0, &rows, 0.3, false).is_empty());
        assert!(at(6.0, &rows, 1.0, false).is_empty());
        assert!(!at(6.0, &rows, 0.3, false).is_empty());
    }

    #[test]
    fn a_bright_place_makes_a_peak_toward_the_line() {
        let ridges = at(8.0, &[(0.0, peak())], 0.2, false);
        for r in &ridges[4..] {
            let top = (0..r.crest.len())
                .min_by(|&a, &b| r.crest[a].total_cmp(&r.crest[b]))
                .unwrap();
            assert!((34..=46).contains(&top), "peak at {top}");
        }
    }

    #[test]
    fn ridges_come_nearest_the_line_first_and_reach_under_the_next() {
        // The viewer's size, and the welcome guide's preview.
        let sizes = [(600.0, 800.0), (228.0, 86.0)];
        for (light, (along, down)) in [false, true]
            .into_iter()
            .flat_map(|l| sizes.map(|s| (l, s)))
        {
            let rows = [(0.0, vec![[0.5; 3]; 80])];
            let ridges = ridgelines(8.0, 0.0, &rows, 0.1, along, down, ACCENT, light);
            let mean = |r: &Ridge| r.crest.iter().sum::<f32>() / r.crest.len() as f32;
            for w in ridges.windows(2) {
                assert!(mean(&w[0]) < mean(&w[1]));
                // No gap shows the ridges further back between the two.
                assert!(w[1].crest.iter().all(|&y| y < w[0].foot), "light {light}");
            }
        }
    }

    #[test]
    fn a_flat_row_still_moves() {
        let rows = [(0.0, vec![[0.8; 3]; 80])];
        for r in &at(8.0, &rows, 0.1, false)[8..] {
            let (lo, hi) = r
                .crest
                .iter()
                .fold((f32::MAX, f32::MIN), |(l, h), &y| (l.min(y), h.max(y)));
            assert!((hi - lo) * 800.0 > 5.0, "{} points", (hi - lo) * 800.0);
        }
    }

    #[test]
    fn light_effects_draw_fewer() {
        let rows = [(0.0, peak())];
        let (full, light) = (at(8.0, &rows, 0.1, false), at(8.0, &rows, 0.1, true));
        assert!(light.len() < full.len() && light.len() > 8);
    }

    #[test]
    fn rows_no_ridge_needs_are_let_go() {
        let mut history = Vec::new();
        for i in 0..1000 {
            land(&mut history, i as f32 * 0.1, peak());
        }
        assert!(history.len() < 70, "{}", history.len());
        // The oldest ridge still has its row.
        assert!(history[0].0 <= 99.9 - LIFE);
    }
}
