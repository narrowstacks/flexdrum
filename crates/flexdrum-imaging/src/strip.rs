//! Finds how a strip is divided into pictures from the strip itself, whatever the holder is
//! named for: how many there are, how long they are and where they lie.
//!
//! One camera made the strip, so its pictures share one length, while the room between them
//! varies. Every length from a half frame up is tried. For each one, dynamic programming finds
//! the best places for pictures of that length (none, or many), and the length that explains the
//! whole strip best wins:
//!
//! - rows between pictures must look like the film's rebate, across the whole width;
//! - rows of rebate inside a picture count against it, mildly (a clear sky looks the same);
//! - a picture's ends are straight steps, the same way across the film.
//!
//! The rebate's density is not assumed: each plain density the strip shows is tried as the
//! rebate, so neither the holder's mask nor a fogged end can pass for it.

use crate::density;
use crate::helpers::percentile;

/// Pieces across the film that each row is averaged in.
const PIECES: usize = 24;
/// Row height the search works at, cm.
const ROW_CM: f32 = 0.016;
/// How much a picture's length may differ from its strip's: the gate's edge is soft, and the
/// film may lie a little curved.
const LENGTH_TOL: f32 = 0.018;
/// Picture lengths tried: the shortest, cm, and the step between them.
const SHORTEST_CM: f32 = 1.7;
const LENGTH_STEP: f32 = 1.03;
/// The shortest part of a picture that the film's end leaves, as a share of its length.
const PART: f32 = 0.25;
/// What one clear end of a picture is worth, in millimeters of wrongly explained film, and the
/// share of it that an end which does not show costs.
const END: f32 = 5.0;
const END_MISSING: f32 = 0.4;
/// What a usual picture length is worth, mm.
const USUAL: f32 = 1.0;
/// The least score of a strip, and its lead over every other length, mm.
const MIN_SCORE: f32 = 2.0;
const MIN_LEAD: f32 = 3.0;
/// Lengths closer than this are the same answer.
const SAME_LENGTH: f32 = 0.07;

type Rgb = [f32; 3];
/// A run of rows `a..b`.
type Run = (usize, usize);

/// How a strip divides into pictures.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Strip {
    /// Rows of the work copy each picture covers, top to bottom.
    pub runs: Vec<Run>,
    /// The pictures' shared length, cm.
    pub length: f32,
    /// Density of the rebate between them.
    pub rebate: Rgb,
}

/// The part of the work copy to divide.
pub(crate) struct Film<'a> {
    /// Transmittance, `width` pixels per row.
    pub t: &'a [Rgb],
    pub width: usize,
    /// Columns that hold picture.
    pub cols: Run,
    /// cm per pixel across and along.
    pub pixel: (f32, f32),
    pub positive: bool,
}

/// Divides the strip into pictures of one length. None when it does not hold at least two whole
/// pictures, or no length is clearly better than the others. Lengths in `usual` (cm) get a
/// small lead, once for each time they are listed. `given` is the holder's picture length, cm.
pub(crate) fn divide(film: &Film, usual: &[f32], given: Option<f32>) -> Option<Strip> {
    let wide = (film.cols.1 - film.cols.0) as f32 * film.pixel.0;
    let rows = film.t.len() / film.width.max(1);
    // Two pictures of any format are longer than the film is wide.
    if rows as f32 * film.pixel.1 < wide * 1.3 {
        return None;
    }
    let grid = Grid::new(film)?;
    let rebates = grid.plain_densities();
    let grid = &grid;
    std::thread::scope(|s| {
        let tries: Vec<_> = rebates
            .into_iter()
            .map(|rebate| s.spawn(move || grid.divide(rebate, usual)))
            .collect();
        // Ties go to the later, rarer density.
        tries
            .into_iter()
            .filter_map(|t| t.join().ok().flatten())
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .and_then(|b| b.1)
            .filter(|b| !given.is_some_and(|g| b.is_halves(g, film.pixel.1)))
    })
}

impl Strip {
    /// Whether the runs are pairs that each make one picture `length` cm long: a plain band
    /// across the middle of a picture looks like the room between two. Two real pictures with
    /// room between them are mostly longer than that, and a strip of them is evenly spaced.
    fn is_halves(&self, length: f32, pixel: f32) -> bool {
        let (pairs, rest) = self.runs.as_chunks::<2>();
        let one_picture = rest.is_empty()
            && pairs
                .iter()
                .map(|p| (p[1].1 - p[0].0) as f32 * pixel)
                .all(|l| (l / length - 1.0).abs() < 0.02);
        let gaps: Vec<f32> = self
            .runs
            .windows(2)
            .map(|w| w[1].0 as f32 * pixel - w[0].1 as f32 * pixel)
            .collect();
        let mean = |first: usize| {
            let g: Vec<f32> = gaps.iter().skip(first).step_by(2).copied().collect();
            (!g.is_empty()).then(|| g.iter().sum::<f32>() / g.len() as f32)
        };
        let even = match (mean(0), mean(1)) {
            (Some(inside), Some(between)) => (inside - between).abs() < 0.03,
            _ => false,
        };
        one_picture && !even
    }
}

/// The strip as rows of [`PIECES`] densities, straightened.
struct Grid {
    /// Densities, `PIECES` per row.
    d: Vec<Rgb>,
    rows: usize,
    /// Work copy rows per grid row.
    per_row: usize,
    /// Height of a grid row, mm.
    mm: f32,
    /// Rows that hold no film: open light or the holder.
    off: Vec<bool>,
    positive: bool,
}

impl Grid {
    fn new(film: &Film) -> Option<Grid> {
        // The sides of the span may be rebate or perforations where the film lies askew.
        let inset = (film.cols.1 - film.cols.0) / 10;
        let (x0, x1) = (film.cols.0 + inset, film.cols.1 - inset);
        let per_row = ((ROW_CM / film.pixel.1).round() as usize).max(1);
        let rows = film.t.len() / film.width / per_row;
        if x1 < x0 + PIECES || rows < 16 {
            return None;
        }
        let mut d = Vec::with_capacity(rows * PIECES);
        for y in 0..rows {
            for k in 0..PIECES {
                let at = |k: usize| x0 + (x1 - x0) * k / PIECES;
                let (a, b) = (at(k), at(k + 1));
                let mut sum = [0.0f32; 3];
                for r in y * per_row..(y + 1) * per_row {
                    for p in &film.t[r * film.width + a..r * film.width + b] {
                        for (s, v) in sum.iter_mut().zip(p) {
                            *s += v;
                        }
                    }
                }
                let n = (per_row * (b - a)) as f32;
                d.push(sum.map(|s| density::from_transmittance(s / n).clamp(0.0, 4.0)));
            }
        }
        let mut grid = Grid {
            d,
            rows,
            per_row,
            mm: per_row as f32 * film.pixel.1 * 10.0,
            off: Vec::new(),
            positive: film.positive,
        };
        grid.straighten((x1 - x0) as f32 * film.pixel.0 * 10.0 / grid.mm);
        grid.off = (0..rows)
            .map(|y| {
                let m = grid.median(y);
                let open = m.iter().all(|&v| v < 0.06);
                // The holder is denser than any film, slide rebate too.
                let holder = if film.positive {
                    m.iter().all(|&v| v > 3.3)
                } else {
                    m.iter().sum::<f32>() > 7.5
                };
                open || holder
            })
            .collect();
        Some(grid)
    }

    fn row(&self, y: usize) -> &[Rgb] {
        &self.d[y * PIECES..(y + 1) * PIECES]
    }

    /// The `p` quantile of `f` over row `y`'s pieces.
    fn quantile(&self, y: usize, p: f32, f: impl Fn(&Rgb) -> f32) -> f32 {
        let mut v: [f32; PIECES] = std::array::from_fn(|k| f(&self.row(y)[k]));
        percentile(&mut v, p).unwrap_or(0.0)
    }

    fn median(&self, y: usize) -> Rgb {
        std::array::from_fn(|c| self.quantile(y, 0.5, |p| p[c]))
    }

    /// Density `px` rows lower at the right side than at the left, taken back.
    fn sheared(&self, px: f32, y: usize, k: usize) -> Rgb {
        let at = y as f32 + (k as f32 - (PIECES - 1) as f32 / 2.0) / PIECES as f32 * px;
        let at = at.clamp(0.0, (self.rows - 1) as f32);
        let (i, f) = (at as usize, at.fract());
        let (a, b) = (
            self.d[i * PIECES + k],
            self.d[(i + 1).min(self.rows - 1) * PIECES + k],
        );
        std::array::from_fn(|c| a[c] * (1.0 - f) + b[c] * f)
    }

    /// Turns the rows along the pictures' ends: the angle at which the steps across the whole
    /// width are strongest. `width` in rows.
    fn straighten(&mut self, width: f32) {
        let mean = |p: Rgb| (p[0] + p[1] + p[2]) / 3.0;
        let strongest = (self.rows / 60).max(8);
        // How strong the steps are at an angle in tenths of a degree, and its shear.
        let try_angle = |tenths: i32| -> (f32, f32) {
            let px = (tenths as f32 / 10.0).to_radians().tan() * width;
            // Density below minus above, over three rows each.
            let flat: Vec<f32> = (0..self.rows * PIECES)
                .map(|i| mean(self.sheared(px, i / PIECES, i % PIECES)))
                .collect();
            let mut steps: Vec<f32> = (3..self.rows.saturating_sub(2))
                .map(|y| {
                    let mut v: [f32; PIECES] = std::array::from_fn(|k| {
                        let at = |r: usize| flat[r * PIECES + k];
                        at(y) + at(y + 1) + at(y + 2) - at(y - 1) - at(y - 2) - at(y - 3)
                    });
                    percentile(&mut v, 0.5).unwrap_or(0.0).powi(2)
                })
                .collect();
            steps.sort_unstable_by(|a, b| b.total_cmp(a));
            (steps.iter().take(strongest).sum(), px)
        };
        // Ties go to the smaller angle.
        let strongest_of = |angles: &mut dyn Iterator<Item = i32>| {
            angles
                .map(|a| (try_angle(a), a))
                .max_by(|a, b| a.0.0.total_cmp(&b.0.0).then(b.1.abs().cmp(&a.1.abs())))
        };
        let Some((_, coarse)) = strongest_of(&mut (-6..=6).map(|a| a * 4)) else {
            return;
        };
        let Some((best, _)) = strongest_of(&mut (coarse - 3..=coarse + 3)) else {
            return;
        };
        self.d = (0..self.rows * PIECES)
            .map(|i| self.sheared(best.1, i / PIECES, i % PIECES))
            .collect();
    }

    /// The densities that whole rows share, the commonest first: one of them is the rebate.
    fn plain_densities(&self) -> Vec<Rgb> {
        let far = |a: &Rgb, b: &Rgb| (0..3).map(|c| (a[c] - b[c]).abs()).fold(0.0, f32::max);
        let mut plain: Vec<Rgb> = (0..self.rows)
            .filter(|&y| !self.off[y])
            .filter(|&y| {
                (0..3).all(|c| {
                    self.quantile(y, 0.85, |p| p[c]) - self.quantile(y, 0.15, |p| p[c]) < 0.12
                })
            })
            .map(|y| self.median(y))
            .filter(|m| !self.positive || m.iter().sum::<f32>() > 3.6)
            .collect();
        let mut out = Vec::new();
        while out.len() < 5 {
            let near = |m: &Rgb| plain.iter().filter(|o| far(m, o) < 0.06).count();
            // Ties go to the first row.
            let Some((n, _, mode)) = plain
                .iter()
                .enumerate()
                .map(|(i, m)| (near(m), std::cmp::Reverse(i), *m))
                .max_by_key(|m| (m.0, m.1))
            else {
                break;
            };
            if n < 4 {
                break;
            }
            let center: Rgb = std::array::from_fn(|c| {
                let mut v: Vec<f32> = plain
                    .iter()
                    .filter(|o| far(&mode, o) < 0.06)
                    .map(|o| o[c])
                    .collect();
                percentile(&mut v, 0.5).unwrap_or(mode[c])
            });
            plain.retain(|m| far(m, &center) >= 0.1 && far(m, &mode) >= 0.06);
            out.push(center);
        }
        out
    }

    /// The best score with this rebate, and the division when it is clear and holds at least two
    /// whole pictures. A score without one still counts against the other rebates.
    fn divide(&self, rebate: Rgb, usual: &[f32]) -> Option<(f32, Option<Strip>)> {
        let cost = Cost::new(self, rebate);
        let whole = self.rows as f32 * self.mm / 10.0;
        let mut length = SHORTEST_CM;
        let mut tried: Vec<(f32, f32, Vec<Run>)> = Vec::new();
        while length <= whole {
            let (mut score, runs) = cost.place(length * 10.0 / self.mm);
            score += USUAL
                * usual
                    .iter()
                    .filter(|u| (length / **u - 1.0).abs() < 0.03)
                    .count() as f32;
            tried.push((score, length, runs));
            length *= LENGTH_STEP;
        }
        let best = tried.iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
        let (score, length, runs) = best;
        let second = tried
            .iter()
            .filter(|t| (t.1 / length - 1.0).abs() > SAME_LENGTH)
            .map(|t| t.0)
            .fold(f32::MIN, f32::max);
        if *score < MIN_SCORE || score - second < MIN_LEAD {
            return Some((*score, None));
        }
        let size = |r: &Run| (r.1 - r.0) as f32 * self.mm / 10.0;
        // Pictures that the film's end cuts short do not say how long they are.
        let mut full: Vec<f32> = runs
            .iter()
            .map(size)
            .filter(|s| *s >= length * (1.0 - LENGTH_TOL * 2.0))
            .collect();
        if full.len() < 2 {
            return Some((*score, None));
        }
        Some((
            *score,
            Some(Strip {
                length: percentile(&mut full, 0.5)?,
                runs: runs
                    .iter()
                    .map(|r| (r.0 * self.per_row, r.1 * self.per_row))
                    .collect(),
                rebate,
            }),
        ))
    }
}

/// What each row and each boundary between rows says for and against a picture, mm.
struct Cost {
    rows: usize,
    /// Running sums: rows up to here as the room between pictures, and as picture.
    gap: Vec<f32>,
    picture: Vec<f32>,
    /// A picture starting or ending at this boundary.
    start: Vec<f32>,
    end: Vec<f32>,
    /// The film begins or ends at this boundary.
    film_start: Vec<bool>,
    film_end: Vec<bool>,
}

impl Cost {
    fn new(grid: &Grid, rebate: Rgb) -> Cost {
        let rows = grid.rows;
        // Stray light from a slide's pictures thins the narrow rebate beside them.
        let tolerance = if grid.positive {
            (0.15, 0.4)
        } else {
            (0.06, 0.12)
        };
        // 1 where the whole row is rebate. A slide's rebate is the densest film there is.
        let plain: Vec<f32> = (0..rows)
            .map(|y| {
                if grid.off[y] {
                    return 0.0;
                }
                let off = grid.quantile(y, 0.8, |p| {
                    (0..3)
                        .map(|c| {
                            let v = rebate[c] - p[c];
                            if grid.positive { v } else { v.abs() }
                        })
                        .fold(0.0, f32::max)
                });
                (1.0 - (off - tolerance.0) / tolerance.1).clamp(0.0, 1.0)
            })
            .collect();
        // The step across each boundary, piece by piece: into a picture is positive.
        let way = if grid.positive { -1.0 } else { 1.0 };
        let steps: Vec<[f32; PIECES]> = (0..=rows)
            .map(|y| {
                if y < 3 || y + 3 > rows {
                    return [0.0; PIECES];
                }
                let side = |r: std::ops::Range<usize>, k: usize| -> f32 {
                    r.map(|r| grid.row(r)[k].iter().sum::<f32>()).sum::<f32>() / 9.0
                };
                std::array::from_fn(|k| way * (side(y..y + 3, k) - side(y - 3..y, k)))
            })
            .collect();
        let height: Vec<f32> = steps
            .iter()
            .map(|s| percentile(&mut s.clone(), 0.5).unwrap_or(0.0))
            .collect();
        // How much of the width steps into (1) or out of (-1) a picture at a boundary, less
        // beside the boundary where the step is highest.
        let step = |y: usize, into: f32| -> f32 {
            let n = steps[y].iter().filter(|&&v| into * v > 0.025).count();
            let top = (y.saturating_sub(3)..=(y + 3).min(rows))
                .map(|y| into * height[y])
                .fold(f32::MIN_POSITIVE, f32::max);
            let peak = (into * height[y] / top).clamp(0.0, 1.0);
            ((n as f32 / PIECES as f32 - 0.5) * 2.0).max(0.0) * peak
        };
        // The rows two to four away, outside the picture.
        let above = |y: usize| y.saturating_sub(4)..y.saturating_sub(1);
        let below = |y: usize| (y + 1).min(rows)..(y + 4).min(rows);
        let shown = |r: std::ops::Range<usize>| r.map(|r| plain[r]).fold(0.35, f32::max);
        let worth = |v: f32| END * (v - END_MISSING);
        let sums = |f: &dyn Fn(usize) -> f32| -> Vec<f32> {
            let mut sum = 0.0;
            std::iter::once(0.0)
                .chain((0..rows).map(|y| {
                    sum += f(y) * grid.mm;
                    sum
                }))
                .collect()
        };
        Cost {
            rows,
            gap: sums(&|y| if grid.off[y] { 0.0 } else { plain[y] - 1.0 }),
            picture: sums(&|y| if grid.off[y] { -2.0 } else { -0.6 * plain[y] }),
            start: (0..=rows)
                .map(|y| worth(step(y, 1.0) * shown(above(y))))
                .collect(),
            end: (0..=rows)
                .map(|y| worth(step(y, -1.0) * shown(below(y))))
                .collect(),
            film_start: (0..=rows)
                .map(|y| y < 3 || above(y).any(|r| grid.off[r]))
                .collect(),
            film_end: (0..=rows)
                .map(|y| y + 3 > rows || below(y).any(|r| grid.off[r]))
                .collect(),
        }
    }

    /// The best places for pictures `length` rows long, and their score.
    fn place(&self, length: f32) -> (f32, Vec<Run>) {
        let rows = self.rows;
        let lo = ((length * (1.0 - LENGTH_TOL)) as usize).max(1);
        let hi = (length * (1.0 + LENGTH_TOL)).ceil() as usize;
        let part = ((length * PART) as usize).max(1);
        let mut best = vec![f32::MIN; rows + 1];
        let mut from: Vec<Option<usize>> = vec![None; rows + 1];
        best[0] = 0.0;
        for y in 0..=rows {
            if y > 0 {
                let gap = best[y - 1] + self.gap[y] - self.gap[y - 1];
                if gap > best[y] {
                    (best[y], from[y]) = (gap, None);
                }
            }
            // Each picture costs a little, so that none is added for nothing.
            let base = best[y] - self.picture[y] - 0.5;
            for e in y + lo..=(y + hi).min(rows) {
                let v = base + self.start[y] + self.picture[e] + self.end[e];
                if v > best[e] {
                    (best[e], from[e]) = (v, Some(y));
                }
            }
            // Cut short where the film starts or ends.
            let first = self.film_start[y];
            for e in y + part..(y + lo).min(rows + 1) {
                let last = self.film_end[e];
                if !first && !last {
                    continue;
                }
                let start = if first { -1.0 } else { self.start[y] };
                let end = if last { -1.0 } else { self.end[e] };
                let v = base + start + self.picture[e] + end - 1.0;
                if v > best[e] {
                    (best[e], from[e]) = (v, Some(y));
                }
            }
        }
        let mut runs = Vec::new();
        let mut y = rows;
        while y > 0 {
            match from[y] {
                Some(a) => {
                    runs.push((a, y));
                    y = a;
                }
                None => y -= 1,
            }
        }
        runs.reverse();
        (best[rows], runs)
    }
}
