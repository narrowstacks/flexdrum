//! FlexColor's per-channel tone curves on the 14-bit scale (docs/re/image-pipeline.md §I.4).
//! Each curve is a 16384-entry table; the graph is composed the way `CAggregateCurve` does it.

use std::sync::LazyLock;

use crate::print_levels::PrintLevels;
use crate::settings::{FilmType, Gradation, ImageCorrection};

pub const MAX: i32 = 16383;
const N: usize = 16384;

pub type Table = Vec<i32>;

fn identity() -> Table {
    (0..N as i32).collect()
}

fn look(t: &Table, x: i32) -> i32 {
    t[x.clamp(0, MAX) as usize]
}

/// What the [`gamma`] curve takes the root of for Gamma `g`: 1 for the identity.
pub fn gamma_exponent(g: f64) -> f64 {
    let d = g - 1.0;
    if d < 1.0 { 1.0 - 0.8 * (1.0 - d) } else { d }
}

/// The Gamma with this [`gamma_exponent`].
pub fn gamma_of_exponent(d: f64) -> f64 {
    if d < 1.0 {
        2.0 - (1.0 - d) / 0.8
    } else {
        d + 1.0
    }
}

/// `CGammaCurve`: Gamma 2.0 is the identity.
pub fn gamma(g: f64) -> Table {
    let d = gamma_exponent(g);
    (0..N)
        .map(|x| ((x as f64 / 16383.0).powf(1.0 / d) * 16383.0) as i32)
        .collect()
}

/// `CGammaNegCurve`: negative inversion, `(1 - (x/D)^2)^5`.
pub fn gamma_neg(film: FilmType, enhanced_shadow: bool) -> Table {
    if film == FilmType::Positive {
        return identity();
    }
    let d = if enhanced_shadow { 17700.0 } else { 16383.0 };
    (0..N)
        .map(|x| ((1.0 - (x as f64 / d).powi(2)).max(0.0).powf(5.0) * 16383.0) as i32)
        .collect()
}

/// Two parabolas through (0,0), (a,b), (16383,16383) with slope 1 at the join, shared by
/// `CNegativeCurve` and `CSinglePointCurve`. `a`, `b` on the 14-bit scale.
fn parabola_pair(a: f64, b: f64, below_bad: i32, above_bad: i32) -> Table {
    if a <= 0.0 || a >= 16383.0 {
        return identity();
    }
    let m = 16383.0;
    (0..N)
        .map(|xi| {
            let x = xi as f64;
            if x < a {
                let y = ((a - b) / (a * a)) * x * x + x * (1.0 - (2.0 * a - 2.0 * b) / a);
                if y <= 0.0 || y >= 16384.0 {
                    below_bad
                } else {
                    y as i32
                }
            } else {
                let u = x - a;
                let y = ((m - b) - (m - a)) / ((m - a) * (m - a)) * u * u + u + b;
                if y <= 0.0 || y >= 16384.0 {
                    above_bad
                } else {
                    y as i32
                }
            }
        })
        .collect()
}

/// `CNegativeCurve` (color negatives only); (a, b) in 8-bit units.
pub fn negative_curve(a: f64, b: f64) -> Table {
    parabola_pair(64.0 * a, 64.0 * b, 0, 0x4000)
}

pub const NEG_MASTER: (f64, f64) = (158.7, 100.6);
pub const NEG_RGB: [(f64, f64); 3] = [(107.5, 145.1), (139.9, 124.5), (146.7, 90.4)];

/// The [`negative_curve`]s of `NEG_MASTER` and `NEG_RGB`, which every color negative uses.
static NEG_CURVES: LazyLock<[Table; 4]> = LazyLock::new(|| {
    [NEG_MASTER, NEG_RGB[0], NEG_RGB[1], NEG_RGB[2]].map(|(a, b)| negative_curve(a, b))
});

/// `CSinglePointCurve` through (x0, y0), 8-bit units.
pub fn single_point(x0: f64, y0: f64) -> Table {
    parabola_pair(64.0 * x0, 64.0 * y0, 0, MAX)
}

fn fill_segment(t: &mut Table, (x0, y0): (i32, i32), (x1, y1): (i32, i32)) {
    let ((x0, y0), (x1, y1)) = if x1 < x0 {
        ((x1, y1), (x0, y0))
    } else {
        ((x0, y0), (x1, y1))
    };
    let dx = x1 - x0;
    for x in x0.max(0)..=x1.min(MAX) {
        t[x as usize] = if dx == 0 {
            y1
        } else {
            y0 + (y1 - y0) * (x - x0) / dx
        };
    }
}

/// `CPointCurve` (Gradations, Lightness): piecewise linear for 2 points or a diagonal, otherwise
/// one Bezier of degree n-1 through the control polygon. Tones outside the end
/// points (the black and white points) hold their outputs. FlexColor differs there: its Bezier
/// runs on to (0, 0) and (255, 255), so clipped highlights stay white above a lowered white
/// point, and its 2-point branch does not write those entries at all. Curves that end at the
/// corners, and Beziers whose ends only moved sideways, are the same.
pub fn point_curve(points: &[(i64, i64)]) -> Table {
    let mut pts: Vec<(i32, i32)> = points
        .iter()
        .map(|&(x, y)| (x.clamp(0, 255) as i32, y.clamp(0, 255) as i32))
        .collect();
    pts.sort_by_key(|p| p.0);
    pts.dedup_by_key(|p| p.0);
    let mut t = identity();
    if pts.len() < 2 {
        return t;
    }
    let to14 = |v: i32| if v == 255 { MAX } else { v << 6 };
    let (first, last) = (pts[0], pts[pts.len() - 1]);
    let (start, end) = ((0, to14(first.1)), (MAX, to14(last.1)));
    if pts.len() < 3 || pts.iter().all(|p| p.0 == p.1) {
        let mut prev = start;
        for &(x, y) in &pts {
            let p = (to14(x), to14(y));
            fill_segment(&mut t, prev, p);
            prev = p;
        }
        fill_segment(&mut t, prev, end);
        return t;
    }
    // Bernstein basis of degree n-1, each term truncated as FlexColor's ComputePoint does.
    let n = pts.len();
    let binom: Vec<f64> = (0..n)
        .map(|i| (0..i).fold(1.0, |acc, k| acc * (n - 1 - k) as f64 / (k + 1) as f64))
        .collect();
    let mut prev = start;
    for j in 1..MAX {
        let s = j as f64 / 16383.0;
        let (mut x, mut y) = (0i32, 0i32);
        for (i, &(px, py)) in pts.iter().enumerate() {
            let b = binom[i] * s.powi(i as i32) * (1.0 - s).powi((n - 1 - i) as i32);
            x += (64.0 * px as f64 * b) as i16 as i32;
            y += (64.0 * py as f64 * b) as i16 as i32;
        }
        let p = (x.clamp(0, MAX), y.clamp(0, MAX));
        fill_segment(&mut t, prev, p);
        prev = p;
    }
    fill_segment(&mut t, prev, end);
    t
}

pub fn gradation(g: &Gradation) -> Table {
    point_curve(&g.points.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>())
}

/// `CContrastCurve` (Contrast and Brightness sliders).
pub fn contrast(contrast: i64, brightness: i64) -> Table {
    let c = 2.0 * contrast as f64 / 50.0;
    let b = brightness as f64 / 50.0;
    (0..N)
        .map(|xi| {
            let x = xi as f64;
            let y = if x < 8192.0 {
                let k = if b > 0.0 { x / 8192.0 } else { 1.0 };
                x + k * b * 8192.0 + (x - 8192.0) * c * x / 16384.0
            } else {
                let k = if b <= 0.0 {
                    (16383.0 - x) / 8192.0
                } else {
                    1.0
                };
                x + k * b * 8192.0 + (x - 8192.0) * c * (16384.0 - x) / 16384.0
            };
            y.clamp(0.0, 16383.0) as i32
        })
        .collect()
}

/// The three final per-channel LUTs (`CalculateFinalGradations` 0x2ea38c).
pub fn final_luts(c: &ImageCorrection) -> [Vec<u16>; 3] {
    final_luts_with(c, true)
}

/// [`final_luts`] with the neutral point curves on or off (FlexColor turns them off while its
/// gray picker reads a pixel: flag +0x5eb).
pub fn final_luts_with(c: &ImageCorrection, neutral_on: bool) -> [Vec<u16>; 3] {
    let film = c.film();
    let hist = c.apply_histogram();
    let curves = c.apply_curves();
    let id = identity();
    let gamma_t = if hist { gamma(c.gamma()) } else { id.clone() };
    let grad = |i: usize| {
        if curves {
            gradation(&c.gradation(i))
        } else {
            id.clone()
        }
    };
    let master = grad(0);
    let negative = (film == FilmType::ColorNegative).then(|| &*NEG_CURVES);
    let neg_master = negative.map(|n| &n[0]);
    let contrast_t = if c.apply_sliders() {
        contrast(c.contrast.unwrap_or(0), c.brightness.unwrap_or(0))
    } else {
        id.clone()
    };
    // The negatives' two curves, kept: every color and black and white negative uses one.
    static GAMMA_NEG: LazyLock<[Table; 2]> =
        LazyLock::new(|| [false, true].map(|e| gamma_neg(FilmType::ColorNegative, e)));
    let gneg = match film {
        FilmType::Positive => &id,
        _ => &GAMMA_NEG[usize::from(c.enhanced_shadow.unwrap_or(false))],
    };
    let gray = c.gray4();
    let gray_mean = (gray[1] + gray[2] + gray[3]) as f64 / 3.0;
    let (hi, sh, dots, [sh_mode, hi_mode]) =
        (c.highlight4(), c.shadow4(), c.dot_color(), c.end_points());

    std::array::from_fn(|i| {
        let ch = i + 1;
        let neg_c = negative.map(|n| &n[ch]);
        let (rgb, cmy) = (grad(ch), grad(ch + 3));
        let neutral = if hist && neutral_on {
            single_point(gray[ch] as f64, gray_mean)
        } else {
            id.clone()
        };

        // Inner graph A_c, CAggregateCurve semantics: op0 acc = f(acc); op1 acc += f(in);
        // op2 acc = clamp(acc - f(in)); `in` is the last op0 result.
        let inner: Table = (0..N as i32)
            .map(|x| {
                let mut acc = look(&gamma_t, x);
                acc = look(&master, acc);
                if let Some(n) = neg_master {
                    acc = look(n, acc);
                }
                if let Some(n) = neg_c {
                    acc = look(n, acc);
                }
                let t = acc;
                acc += look(&rgb, t);
                acc = (acc - look(&cmy, t)).clamp(0, MAX);
                acc = look(&contrast_t, acc);
                look(&neutral, acc)
            })
            .collect();

        // CHighShadowCurve around the inner graph.
        let (s, h, dlo, dhi, sm, hm) = if hist {
            (
                sh[ch] as i32,
                hi[ch] as i32,
                (dots[i] * 16383 / 255) as i32,
                (dots[7 + i] * 16383 / 255) as i32,
                sh_mode,
                hi_mode,
            )
        } else {
            (0, MAX, 0, MAX, 0, 0)
        };
        let h = h.max(s + 1);
        // Levels sends the tones it clips to the dot values without the curves. When a curve's
        // end point lifts black or lowers white, they go there too, with the tones next to them.
        // By the points: a truncated Bezier can be a unit off at its ends.
        let moved = |x: i32| {
            curves
                && [0, ch, ch + 3].iter().any(|&k| {
                    let p = crate::tone::normalize(&crate::tone::curve(c, k));
                    if x == 0 {
                        p[0].1 > 0
                    } else {
                        p[p.len() - 1].1 < 255
                    }
                })
        };
        let at = |x: i32| dlo + (look(&inner, x) as i64 * (dhi - dlo) as i64 / 16383) as i32;
        let (black, white) = (moved(0).then(|| at(0)), moved(MAX).then(|| at(MAX)));
        let hs = |x: i32| -> i32 {
            if x < s {
                match (black, sm) {
                    (Some(b), _) => b,
                    (None, 0) => dlo,
                    (None, 1) => x * dlo / s.max(1),
                    _ => 0,
                }
            } else if x < h {
                at(((x - s) as i64 * 16383 / (h - s) as i64) as i32)
            } else {
                match (white, hm) {
                    (Some(w), _) => w,
                    (None, 0) => dhi,
                    (None, 1) => {
                        dhi + ((x - h) as i64 * (MAX - dhi) as i64 / (16384 - h) as i64) as i32
                    }
                    _ => MAX,
                }
            }
        };
        let mut lut: Vec<u16> = (0..N as i32)
            .map(|x| hs(look(gneg, x)).clamp(0, MAX) as u16)
            .collect();
        for k in 0..N - 1 {
            if lut[k + 1] > lut[k] + 64 {
                lut[k + 1] = lut[k] + 64;
            }
        }
        lut
    })
}

/// What engines other than the classic one apply to their output, per channel: `levels`, then the
/// gradation curves of `c` ([`gradation_luts`]). None when neither changes anything.
pub fn output_luts(
    c: &ImageCorrection,
    levels: Option<PrintLevels>,
    gray: bool,
) -> Option<[Vec<u16>; 3]> {
    let curves = gradation_luts(c, gray);
    let Some(l) = levels.filter(|l| !l.changes_nothing()) else {
        return curves;
    };
    let mut luts = final_luts(&if gray { l.for_gray() } else { l }.correction());
    if let Some(curves) = curves {
        for (lut, curve) in luts.iter_mut().zip(&curves) {
            for v in lut {
                *v = curve[usize::from(*v)];
            }
        }
    }
    Some(luts)
}

/// The gradation curves alone, composed per channel the way the final LUTs compose them
/// (master, then the channel's RGB curve added and its CMY curve taken away, §I.4.0), for
/// engines other than the classic one. `gray`: the master curve only. None when no curve
/// changes anything or ApplyCurves is off.
pub fn gradation_luts(c: &ImageCorrection, gray: bool) -> Option<[Vec<u16>; 3]> {
    if !crate::tone::has_curves(c) {
        return None;
    }
    let master = gradation(&c.gradation(0));
    let id = identity();
    Some(std::array::from_fn(|i| {
        let (rgb, cmy) = if gray {
            (id.clone(), id.clone())
        } else {
            (
                gradation(&c.gradation(i + 1)),
                gradation(&c.gradation(i + 4)),
            )
        };
        (0..N as i32)
            .map(|x| {
                let t = look(&master, x);
                let acc = t + look(&rgb, t);
                (acc - look(&cmy, t)).clamp(0, MAX) as u16
            })
            .collect()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identities() {
        assert_eq!(gamma(2.0)[12345], 12345);
        assert_eq!(contrast(0, 0), identity());
        assert_eq!(point_curve(&[(0, 0), (255, 255)])[8000], 8000);
        assert_eq!(single_point(128.0, 128.0)[5000], 5000);
        let neg = negative_curve(158.7, 100.6);
        assert_eq!((neg[0], neg[16383]), (0, 16383));
        assert!((neg[(158.7 * 64.0) as usize] - (100.6 * 64.0) as i32).abs() <= 2);
    }

    #[test]
    fn bezier_curve_is_monotone_and_ends_at_white() {
        let t = point_curve(&[(0, 0), (64, 96), (192, 224), (255, 255)]);
        // Per-term truncation (as in FlexColor) can jitter a sample by a few units.
        assert!(t.windows(2).all(|w| w[1] + 8 >= w[0]));
        assert_eq!(t[MAX as usize], MAX);
        assert!(t[64 << 6] > 64 << 6);
    }

    #[test]
    fn moved_end_points_set_black_and_white() {
        let at = |t: &Table, x: usize| t[(x << 6).min(MAX as usize)];
        // Straight, and as a Bezier with a point between the ends.
        for mid in [None, Some((128, 120))] {
            let curve = |a, b| {
                let pts: Vec<_> = [Some(a), mid, Some(b)].into_iter().flatten().collect();
                point_curve(&pts)
            };
            let t = curve((64, 0), (200, 255));
            assert!((0..64).all(|x| at(&t, x) == 0), "black below the point");
            assert!((200..=255).all(|x| at(&t, x) >= 254 << 6), "white above");
            // Per-term truncation can jitter a Bezier sample by a few units.
            assert!(t.windows(2).all(|w| w[1] + 8 >= w[0]), "no step back");
            // Lifted black, lowered white: held to the ends, wherever the points are.
            for (a, b) in [((0, 40), (255, 200)), ((9, 40), (250, 200))] {
                let t = curve(a, b);
                assert!((t[0] - (40 << 6)).abs() <= 8, "{}", t[0]);
                assert!((t[MAX as usize] - (200 << 6)).abs() <= 8);
                assert!(t.iter().all(|y| ((40 << 6) - 8..=200 << 6).contains(y)));
            }
        }
    }

    #[test]
    fn tones_that_levels_clip_follow_a_moved_end_point() {
        let mut c = ImageCorrection::positive();
        crate::tone::set_curve(&mut c, 0, &[(0, 40), (255, 200)]);
        let lut = &final_luts(&c)[0];
        // Master alone: each channel keeps its value (§I.4.0).
        for (x, want) in [(0, 40 << 6), (MAX as usize, 200 << 6)] {
            assert!((i32::from(lut[x]) - want).abs() <= 64, "{x}: {}", lut[x]);
        }
        assert!(lut.windows(2).all(|w| w[1] >= w[0]), "no step");
        // A brighter middle does not lift black: Levels keeps its ramp up to the shadow dot.
        crate::tone::set_curve(&mut c, 0, &[(0, 0), (128, 160), (255, 255)]);
        let mut dots = c.dot_color();
        dots[..7].fill(20);
        c.dot_color = Some(dots.to_vec());
        assert_eq!(final_luts(&c)[0][0], 0);
    }

    #[test]
    fn negative_inverts() {
        let t = gamma_neg(FilmType::ColorNegative, false);
        assert_eq!(t[0], MAX);
        assert_eq!(t[MAX as usize], 0);
    }

    /// Enhanced shadow detail on negatives moves D from 16383 to 17700 in §I.4.2's
    /// `(1 - (x/D)^2)^5`, lifting the inverted shadows (worked: 3886 and 4908 at x = 8192).
    #[test]
    fn enhanced_shadow_widens_the_negative_inversion() {
        let plain = gamma_neg(FilmType::ColorNegative, false);
        let enhanced = gamma_neg(FilmType::BwNegative, true);
        assert_eq!((plain[8192], enhanced[8192]), (3886, 4908));
        assert_eq!(enhanced[MAX as usize], 0);
    }

    #[test]
    fn default_positive_stretches_levels() {
        let luts = final_luts(&ImageCorrection::positive());
        assert_eq!(luts[0][960], 0);
        assert_eq!(luts[0][14400], 16383);
        let mid = luts[1][(960 + 14400) / 2] as i32;
        assert!((mid - 8191).abs() < 80, "{mid}");
    }
}
