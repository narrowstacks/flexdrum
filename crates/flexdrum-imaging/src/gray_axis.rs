//! Where the grays of a color negative lie: the red and blue density a gray has at each green
//! density. The Print and Flat fits take their red and blue ranges from it.
//!
//! Stretching each channel between its own thinnest and densest areas (what the range fit does
//! alone) makes those two ends gray whatever they show. A blue sky or a brown shadow at one end
//! then tints every gray between them. But on one film grays are not free: with the base
//! removed they lie close to a straight line, `d_red = o + s * d_green` (and so for blue). The
//! film sets the slopes `s`, nearly the same for all stocks, and the light the offsets `o`,
//! mostly along the line from daylight to tungsten.
//!
//! So this finds the line that is likely for a film and a light, passes near the picture's
//! brightest area, and has as many pixels as possible close to it. Pixels far from it (colored
//! things) count little. A robust least squares fit, reweighted from several lights as starts.
//!
//! The numbers below were tuned on simulated negatives (docs/roadmap/modern-negative-engines.md,
//! "Gray line").

use crate::it8::solve;

/// Slopes of red and blue against green on this scanner, and how far films stray from them.
/// Published curves of eleven stocks give 0.79 to 0.99 for red, depending on what is assumed for
/// the scanner's lamp and filters, and 1.16 to 1.18 for blue; the owner's 848 scan of a color
/// negative fits 0.87 and 1.16.
const SLOPE: [f64; 2] = [0.90, 1.15];
const SLOPE_SPREAD: [f64; 2] = [0.09, 0.06];
/// Offsets of red and blue in daylight, and their covariance over the lights people photograph
/// in: warm light raises red and lowers blue.
const OFFSET: [f64; 2] = [0.0, -0.04];
const OFFSET_COV: [[f64; 2]; 2] = [[0.012, -0.010], [-0.010, 0.022]];
/// Green density the line's height is fitted at, so that height and slope are nearly independent.
const PIVOT: f64 = 0.6;
/// How far the brightest area may lie from gray, red and blue density.
const BRIGHT_SPREAD: [f64; 2] = [0.06, 0.10];
/// Percentage of pixels past the picture's brightest area.
const BRIGHT_CLIP: f32 = 0.5;
/// Distance from the line at which a pixel stops counting as gray, density.
const NEAR: f64 = 0.04;
/// What all pixels together weigh against the film and light above.
const PIXELS_WEIGHT: f64 = 1.5;
/// How much more dense (bright) pixels count, per unit of green density (natural exponent).
const BRIGHT_WEIGHT: f64 = 3.0;
/// Starting offsets along the daylight to tungsten line, in standard deviations.
const STARTS: [f64; 5] = [-1.0, -0.5, 0.0, 0.5, 1.0];
/// [`NEAR`] is this much wider in each reweighting, so that the first ones see more pixels.
const WIDEN: [f64; 8] = [3.0, 2.0, 1.5, 1.0, 1.0, 1.0, 1.0, 1.0];
/// Fewest pixels a fit is made from.
const MIN_PIXELS: usize = 100;

/// The line grays lie on, as net densities (over film base).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GrayAxis {
    /// Red and blue density over the line's slope at no green density.
    offset: [f64; 2],
    slope: [f64; 2],
}

impl GrayAxis {
    /// Fits the line to a picture's net densities (R, G, B), without the clear film. None with
    /// too few pixels to tell.
    pub fn fit(densities: &[[f32; 3]]) -> Option<GrayAxis> {
        if densities.len() < MIN_PIXELS {
            return None;
        }
        let bright: [f64; 3] = std::array::from_fn(|c| {
            let mut v: Vec<f32> = densities.iter().map(|d| d[c]).collect();
            v.sort_unstable_by(f32::total_cmp);
            let p = crate::helpers::percentile_sorted_pct(&v, 100.0 - BRIGHT_CLIP);
            f64::from(p.unwrap_or_default())
        });
        let mean = densities.iter().map(|d| f64::from(d[1])).sum::<f64>() / densities.len() as f64;
        let mut px: Vec<Pixel> = densities
            .iter()
            .map(|d| {
                let g = f64::from(d[1]);
                Pixel {
                    u: g - PIVOT,
                    rb: [f64::from(d[0]), f64::from(d[2])],
                    weight: (BRIGHT_WEIGHT * (g - mean)).exp(),
                }
            })
            .collect();
        let total: f64 = px.iter().map(|p| p.weight).sum();
        px.iter_mut().for_each(|p| p.weight /= total);

        let prior = Prior::new(bright);
        let alone = prior.solve(None)?;
        let axis = light_axis();
        STARTS
            .iter()
            .filter_map(|&t| {
                let mut v = alone;
                v[0] += t * axis[0];
                v[1] += t * axis[1];
                for widen in WIDEN {
                    v = prior.solve(Some(&Sums::near(&px, &v, NEAR * widen)))?;
                }
                Some((prior.score(&px, &v), v))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, v)| GrayAxis {
                offset: [v[0] - v[2] * PIVOT, v[1] - v[3] * PIVOT],
                slope: [v[2], v[3]],
            })
            .filter(|a| a.slope.iter().all(|s| (0.5..2.0).contains(s)))
    }

    /// The green densities between which the line's grays take in the density ranges `min` to
    /// `max` of all three channels.
    pub fn green_covering(&self, min: [f32; 3], max: [f32; 3]) -> [f32; 2] {
        let green =
            |d: [f32; 3], i: usize| ((f64::from(d[i * 2]) - self.offset[i]) / self.slope[i]) as f32;
        [
            min[1].min(green(min, 0)).min(green(min, 1)),
            max[1].max(green(max, 0)).max(green(max, 1)),
        ]
    }

    /// The densities (R, G, B) of the gray with green density `green`.
    pub fn at(&self, green: f32) -> [f32; 3] {
        let g = f64::from(green);
        let rb: [f64; 2] = std::array::from_fn(|i| self.offset[i] + self.slope[i] * g);
        [rb[0] as f32, green, rb[1] as f32]
    }
}

struct Pixel {
    /// Green density from [`PIVOT`].
    u: f64,
    /// Red and blue density.
    rb: [f64; 2],
    weight: f64,
}

/// A line being fitted: red and blue at [`PIVOT`], then the slopes of red and blue.
type Line = [f64; 4];

fn residual(p: &Pixel, v: &Line) -> [f64; 2] {
    std::array::from_fn(|i| p.rb[i] - v[i] - v[i + 2] * p.u)
}

/// How gray a pixel is, 0 to 1, by its distance from the line.
fn nearness(p: &Pixel, v: &Line, near: f64) -> f64 {
    let r = residual(p, v);
    (-(r[0] * r[0] + r[1] * r[1]) / (2.0 * near * near)).exp()
}

/// One standard deviation along the main direction of [`OFFSET_COV`].
fn light_axis() -> [f64; 2] {
    let [[a, b], [_, d]] = OFFSET_COV;
    let largest = (a + d) / 2.0 + (((a - d) / 2.0).powi(2) + b * b).sqrt();
    let (x, y) = (b, largest - a);
    let k = largest.sqrt() / x.hypot(y);
    [x * k, y * k]
}

/// Weighted sums over the pixels near a line, for the next least squares step.
struct Sums {
    u: f64,
    uu: f64,
    rb: [f64; 2],
    urb: [f64; 2],
}

impl Sums {
    fn near(px: &[Pixel], v: &Line, near: f64) -> Sums {
        let mut s = Sums {
            u: 0.0,
            uu: 0.0,
            rb: [0.0; 2],
            urb: [0.0; 2],
        };
        let mut n = 0.0;
        for p in px {
            let w = p.weight * nearness(p, v, near);
            n += w;
            s.u += w * p.u;
            s.uu += w * p.u * p.u;
            for i in 0..2 {
                s.rb[i] += w * p.rb[i];
                s.urb[i] += w * p.u * p.rb[i];
            }
        }
        // Only the shares matter: with next to no pixel near, the floor leaves the line to the
        // film and light.
        let k = 1.0 / n.max(1e-12);
        Sums {
            u: s.u * k,
            uu: s.uu * k,
            rb: s.rb.map(|x| x * k),
            urb: s.urb.map(|x| x * k),
        }
    }
}

/// What is known without the pixels: likely films and lights, and the brightest area.
struct Prior {
    mean: Line,
    /// Inverse covariance of the offsets.
    offsets: [[f64; 2]; 2],
    /// Green density of the brightest area from [`PIVOT`], and its red and blue density.
    bright_u: f64,
    bright: [f64; 2],
}

impl Prior {
    fn new(bright: [f64; 3]) -> Prior {
        let [[a, b], [c, d]] = OFFSET_COV;
        let det = a * d - b * c;
        Prior {
            mean: [
                OFFSET[0] + SLOPE[0] * PIVOT,
                OFFSET[1] + SLOPE[1] * PIVOT,
                SLOPE[0],
                SLOPE[1],
            ],
            offsets: [[d / det, -b / det], [-c / det, a / det]],
            bright_u: bright[1] - PIVOT,
            bright: [bright[0], bright[2]],
        }
    }

    /// The least squares line through the prior, the brightest area and the pixels in `near`.
    fn solve(&self, near: Option<&Sums>) -> Option<Line> {
        let mut a = [[0.0; 4]; 4];
        let mut b = [0.0; 4];
        for i in 0..2 {
            for j in 0..2 {
                a[i][j] += self.offsets[i][j];
                b[i] += self.offsets[i][j] * self.mean[j];
            }
            let slope = SLOPE_SPREAD[i].powi(-2);
            a[i + 2][i + 2] += slope;
            b[i + 2] += slope * self.mean[i + 2];
            let mut add = |k: f64, u: f64, uu: f64, y: f64, uy: f64| {
                a[i][i] += k;
                a[i][i + 2] += k * u;
                a[i + 2][i] += k * u;
                a[i + 2][i + 2] += k * uu;
                b[i] += k * y;
                b[i + 2] += k * uy;
            };
            let (u, y) = (self.bright_u, self.bright[i]);
            add(BRIGHT_SPREAD[i].powi(-2), u, u * u, y, u * y);
            if let Some(s) = near {
                add(PIXELS_WEIGHT / (NEAR * NEAR), s.u, s.uu, s.rb[i], s.urb[i]);
            }
        }
        solve(a, b)
    }

    /// How well a line explains the picture; the highest of the starts wins.
    fn score(&self, px: &[Pixel], v: &Line) -> f64 {
        let near: f64 = px.iter().map(|p| p.weight * nearness(p, v, NEAR)).sum();
        let e: [f64; 4] = std::array::from_fn(|i| v[i] - self.mean[i]);
        let mut cost = 0.0;
        for i in 0..2 {
            cost += e[i] * (self.offsets[i][0] * e[0] + self.offsets[i][1] * e[1]);
            cost += (e[i + 2] / SLOPE_SPREAD[i]).powi(2);
            let miss = v[i] + v[i + 2] * self.bright_u - self.bright[i];
            cost += (miss / BRIGHT_SPREAD[i]).powi(2);
        }
        PIXELS_WEIGHT * (near + 1e-6).ln() - cost / 2.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Grays of a film with the given slopes and light, green density 0.1 to 1.1.
    fn gray(slope: [f32; 2], light: [f32; 2], g: f32) -> [f32; 3] {
        [light[0] + slope[0] * g, g, light[1] + slope[1] * g]
    }

    fn scene(slope: [f32; 2], light: [f32; 2]) -> Vec<[f32; 3]> {
        let mut px: Vec<_> = (0..600)
            .map(|i| gray(slope, light, 0.1 + i as f32 / 600.0))
            .collect();
        // A blue sky over the grays and brown ground under them: the ends are not gray.
        px.extend((0..500).map(|i| {
            let d = gray(slope, light, 1.0 + 0.1 * (i % 10) as f32 / 10.0);
            [d[0] - 0.16, d[1], d[2] + 0.12]
        }));
        px.extend((0..300).map(|i| {
            let d = gray(slope, light, 0.08 + 0.1 * (i % 10) as f32 / 10.0);
            [d[0] + 0.10, d[1], d[2] - 0.05]
        }));
        px
    }

    #[test]
    fn grays_are_found_between_colored_ends() {
        for (slope, light) in [
            ([0.90, 1.15], [0.0, -0.04]),
            ([0.85, 1.18], [0.05, -0.09]),
            ([0.95, 1.10], [-0.04, 0.05]),
        ] {
            let px = scene(slope, light);
            let axis = GrayAxis::fit(&px).unwrap();
            // Both ends of the green range, where stretching each channel makes the sky and the
            // ground gray.
            let end = |c: usize, pick: fn(f32, f32) -> f32| px.iter().map(|d| d[c]).reduce(pick);
            let (mut new, mut old) = (0.0, 0.0);
            for pick in [f32::min, f32::max] {
                let green = end(1, pick).unwrap();
                let (want, got) = (gray(slope, light, green), axis.at(green));
                for c in [0, 2] {
                    new += (got[c] - want[c]).abs();
                    old += (end(c, pick).unwrap() - want[c]).abs();
                }
            }
            assert!(new < old / 2.0, "{new} was {old}, {axis:?}");
        }
    }

    /// A picture of one strong color has no grays to find. An orange one is mostly taken for
    /// warm light, but its red goes part of the way to what films and lights allow.
    #[test]
    fn one_strong_color_is_pulled_toward_film_grays() {
        let px: Vec<[f32; 3]> = (0..500)
            .map(|i| {
                let g = 0.4 + 0.4 * i as f32 / 500.0;
                let d = gray([0.90, 1.15], [0.0, -0.04], g);
                [d[0] + 0.5, d[1], d[2] - 0.3]
            })
            .collect();
        let d = GrayAxis::fit(&px).unwrap().at(0.6);
        assert!(d[0] < px[250][0] - 0.02, "{d:?}");
    }

    #[test]
    fn too_few_pixels_have_no_line() {
        assert_eq!(GrayAxis::fit(&[[0.5; 3]; 20]), None);
    }
}
