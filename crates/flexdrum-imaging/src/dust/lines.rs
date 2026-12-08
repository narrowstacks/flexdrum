//! Scratches at any angle (#142): thin dense lines, straight or gently curved, at least
//! [`MIN_LEN_MM`] long.
//!
//! On a copy of the density reduced to about 800 dpi (4 x 4 pixels at 3200 dpi), each pixel's
//! ridge (how much denser it is than both pixels about 60 microns to either side across the
//! line, so the dense side of an edge scores nothing) is averaged along segments of half a millimetre at many angles, and
//! the strongest angle kept, in grain units and over the local roughness of the picture (so
//! texture scores less). Connected strong pixels at about one angle form pieces, and pieces that
//! continue one another across short gaps (where texture crosses the line) are linked into a
//! candidate line. A line is kept when it is long, thin and about straight, and the scan's density
//! across it, averaged along it, shows a peak with the same film on both sides (a picture edge
//! has a different side each way), standing out along its whole length, with no other picture
//! structure running beside it (picture lines rarely come alone; a scratch crosses the picture
//! regardless of it). Lines less dense than the film (a dark wire against the sky, on a negative)
//! are never candidates.

use super::{Dens, FRAME_STEP, Film, cropped, noise, px_density, straight_edge};
use crate::helpers::{Pages, gaussian_blur, median_high};
use crate::image::Image;
use crate::pipeline::{band_rows, par_rows};

/// Shortest line kept, mm.
pub(super) const MIN_LEN_MM: f64 = 3.0;
/// Widest line kept, micrometres (the peak's full width at half its height).
const MAX_WIDTH_UM: f64 = 90.0;
/// Distance across a line to the film its ridge is measured against, micrometres: the widest
/// scratches seen (about 8 px at 3200 dpi at half height) need about this much.
const RIDGE_UM: f64 = 60.0;
/// How far beyond a line's sides the profile looks for other picture structure, micrometres.
const OUTER_UM: f64 = 300.0;
/// Rows the lines are searched in at a time, before the margin each side.
const BAND: usize = 2048;

/// The sizes of the search at a dpi, in pixels of the reduced copy unless noted.
#[derive(Clone, Debug)]
pub(super) struct Geometry {
    /// Scan pixels per reduced pixel, each way.
    pub(super) f: usize,
    /// Distance across the line to the film the ridge compares with.
    r: usize,
    /// Half the length a ridge is averaged along (in reduced pixels along a row or column).
    e: usize,
    /// Slopes of the shallow family, rows rising per column, from -1 to under 1; the steep
    /// family is the same on the transposed copy.
    slopes: Vec<f32>,
    /// Shortest line, and shortest piece of one, reduced pixels.
    min_len: f32,
    min_piece: f32,
    /// Widest gap bridged between pieces of a line, reduced pixels.
    gap: f32,
    /// Widest line, scan pixels.
    max_width: f32,
    px_per_um: f64,
}

impl Geometry {
    pub(super) fn at(dpi: f64) -> Geometry {
        // About 800 dpi: a scratch keeps its signal along its length, and the work drops 16 times.
        let f = ((dpi / 800.0).round() as usize).clamp(1, 4);
        let px = dpi / 25.4 / f as f64;
        let e = ((0.25 * px).round() as usize).clamp(4, 40);
        // A step that moves a segment's ends by at most about 0.6 pixel off the line.
        let n = ((std::f32::consts::FRAC_PI_2 * e as f32) / 1.2).ceil() as usize;
        let slopes = (0..n)
            .map(|k| (std::f32::consts::FRAC_PI_2 * (k as f32 / n as f32 - 0.5)).tan())
            .collect();
        Geometry {
            f,
            r: ((RIDGE_UM * dpi / 25_400.0 / f as f64).round() as usize).max(2),
            e,
            slopes,
            min_len: (MIN_LEN_MM * px) as f32,
            min_piece: (0.2 * px) as f32,
            gap: (0.3 * px) as f32,
            max_width: ((MAX_WIDTH_UM * dpi / 25_400.0) as f32).max(3.0),
            px_per_um: dpi / 25_400.0,
        }
    }

    /// Context rows a band needs each side, in scan rows: the shortest line, and a segment.
    fn margin(&self) -> usize {
        (self.min_len as usize / 2 + 2 * self.e + 2 * self.r + 4) * self.f
    }
}

/// Noise levels of the line search, measured on the central crop.
#[derive(Clone, Debug)]
pub(super) struct Levels {
    /// The ridge per reduced pixel (its samples are limited to three of these).
    ridge: f32,
    /// The averaged ridge: the lower quartile over a spread of slopes, so lines and texture of
    /// the picture along some of them do not count (on grain alone every slope gives the same).
    along: f32,
    /// Neighboring differences.
    diff: f32,
}

impl Levels {
    /// From the density `d` (`w` x `h`) of the central crop.
    pub(super) fn measure(d: &[f32], w: usize, h: usize, g: &Geometry) -> Levels {
        let (dr, wr, hr) = reduce(d, w, h, g.f);
        let ridge = noise(&ridges(&dr, wr, hr, g.r));
        let diff = noise(
            &dr.chunks_exact(wr.max(1))
                .flat_map(|r| r.windows(2).map(|p| p[1] - p[0]))
                .collect::<Vec<_>>(),
        );
        let dt = transpose(&dr, wr, hr);
        let n = g.slopes.len();
        let which: Vec<(bool, usize)> = [false, true]
            .into_iter()
            .flat_map(|steep| (0..n).step_by(n.div_ceil(6)).map(move |k| (steep, k)))
            .collect();
        let (rgr, rgt) = (
            ridge_rows(&dr, wr, hr, g.r, 3.0 * ridge),
            ridge_rows(&dt, hr, wr, g.r, 3.0 * ridge),
        );
        let mut along: Vec<f32> = std::thread::scope(|s| {
            let handles: Vec<_> = which
                .iter()
                .map(|&(steep, k)| {
                    let (rg, iw, ih) = if steep {
                        (&rgt, hr, wr)
                    } else {
                        (&rgr, wr, hr)
                    };
                    s.spawn(move || {
                        let mut v = Vec::with_capacity(iw * ih);
                        strip(rg, iw, ih, g, (0, iw), &[k], |_, _, _, a| {
                            v.push(a);
                        });
                        noise(&v)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or(1e-4))
                .collect()
        });
        along.sort_by(f32::total_cmp);
        Levels {
            ridge,
            along: along[along.len() / 4],
            diff,
        }
    }
}

/// A line the search weighed, in scan pixels.
#[derive(Clone, Debug, Default)]
pub struct Line {
    /// Its centre line, every reduced pixel or so.
    pub points: Vec<(f32, f32)>,
    /// mm.
    pub length_mm: f32,
    /// Its span (the distance between its farthest points) over its length: 1 when straight.
    pub straightness: f32,
    /// Peak of the mean profile across it over the film either side, density.
    pub contrast: f32,
    /// Difference of the film either side, over the contrast.
    pub asymmetry: f32,
    /// Full width of the peak at half its height, scan pixels.
    pub width_px: f32,
    /// The contrast over its standard error along the line.
    pub significance: f32,
    /// The weakest quarter of the line's contrast over the whole line's.
    pub evenness: f32,
    /// The strongest other line or edge along it nearby (in the mean profile across it, beyond
    /// its sides) over its contrast: picture lines run beside other picture structure.
    pub clutter: f32,
    /// On a frame or film edge.
    pub on_edge: bool,
    pub kept: bool,
}

/// Searches `linear` for lines at any angle, adding the pixels of kept ones to `scratch`. Returns every line weighed whose middle is in the band, and how many were left out on
/// an edge.
pub(super) fn search(
    linear: &Image,
    g: &Geometry,
    levels: &Levels,
    t: f32,
    film: &Film,
    dpi: f64,
    scratch: &mut Vec<usize>,
) -> (Vec<Line>, usize) {
    let (w, h) = (linear.width, linear.height);
    let mut out = Vec::new();
    let mut dropped = 0;
    if w / g.f < 4 * g.e || h / g.f < 4 * g.r + 2 {
        return (out, 0);
    }
    let m = g.margin();
    for y0 in (0..h).step_by(BAND) {
        let y1 = (y0 + BAND).min(h);
        let (c0, c1) = (y0.saturating_sub(m), (y1 + m).min(h));
        let d = Dens::new(linear, c0);
        let lines = band(linear, (c0, c1), g, levels, t, dpi);
        let reach = (4 * g.f) as f32;
        let border = |x: f32, y: f32| {
            x < reach || y < reach || x + reach >= w as f32 || y + reach >= h as f32
        };
        // Each band judges every line it sees and marks it in all the rows it sees, so a line
        // across bands is marked wherever one of them keeps it; a line is counted in the band
        // holding its middle.
        for mut line in lines {
            let mid = line.points[line.points.len() / 2];
            let at = (mid.0 as usize, mid.1 as usize);
            line.on_edge = straight_edge(d, w, c1 - c0, at, dpi) > FRAME_STEP
                || line.points.iter().all(|&(x, y)| {
                    let y = y + c0 as f32;
                    border(x, y) || film.scratch_on_edge(x, y)
                });
            let counted = (y0..y1).contains(&(at.1 + c0));
            if line.on_edge && line.kept && counted {
                dropped += 1;
            }
            line.kept &= !line.on_edge;
            if line.kept {
                mark(scratch, (w, h), &line, c0, (c0, c1), film);
            }
            if counted {
                for p in &mut line.points {
                    p.1 += c0 as f32;
                }
                out.push(line);
            }
        }
    }
    (out, dropped)
}

/// Adds a kept line's pixels in scan rows `rows` to `scratch` (the line's points are in band
/// rows from `c0`), left out where they are outside the pictures or near a frame edge.
fn mark(
    scratch: &mut Vec<usize>,
    (w, h): (usize, usize),
    line: &Line,
    c0: usize,
    rows: (usize, usize),
    film: &Film,
) {
    let half = (line.width_px / 2.0).max(1.0);
    for pair in line.points.windows(2) {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        let len = (x1 - x0).hypot(y1 - y0).max(1e-3);
        let (ux, uy) = ((x1 - x0) / len, (y1 - y0) / len);
        let steps = (len * 2.0).ceil() as usize;
        for s in 0..=steps {
            let a = s as f32 / 2.0;
            let (cx, cy) = (x0 + ux * a, y0 + uy * a);
            let k = (half * 2.0).ceil() as i32;
            for o in -k..=k {
                let o = o as f32 / 2.0;
                if o.abs() > half {
                    continue;
                }
                let (x, y) = ((cx - uy * o).round(), (cy + ux * o).round() + c0 as f32);
                if x < 0.0 || y < 0.0 || x >= w as f32 || y >= h as f32 {
                    continue;
                }
                let (x, y) = (x as usize, y as usize);
                if !(rows.0..rows.1).contains(&y) || film.scratch_on_edge(x as f32, y as f32) {
                    continue;
                }
                scratch.push(y * w + x);
            }
        }
    }
}

/// The lines in rows `c0..c1` of `linear`, in band coordinates.
fn band(
    linear: &Image,
    (c0, c1): (usize, usize),
    g: &Geometry,
    levels: &Levels,
    t: f32,
    dpi: f64,
) -> Vec<Line> {
    let (w, h, d) = (linear.width, c1 - c0, Dens::new(linear, c0));
    let (dr, wr, hr) = reduced(linear, (c0, c1), g.f);
    let (z, k) = strongest(&dr, wr, hr, g, levels);
    let n = g.slopes.len();
    let angle: Vec<f32> = (0..2 * n)
        .map(|k| {
            let a = g.slopes[k % n].atan().to_degrees();
            if k < n { a } else { 90.0 - a }
        })
        .collect();
    let turn = 2.5 * 90.0 / n as f32;
    let step = |i: usize| {
        let s = g.slopes[usize::from(k[i]) % n];
        (1.0 + s * s).sqrt()
    };
    let wide = (4 * g.r + 6) as f32;
    // Seeds a little under the level's threshold: the reduced copy blurs a faint scratch, and
    // the line tests below decide.
    let pieces: Vec<Piece> = components(&z, &k, &angle, wr, hr, (0.8 * t, 0.4 * t), turn)
        .into_iter()
        .filter_map(|comp| {
            // Centre line: pixels at least as strong as both neighbours across the line.
            let centre: Vec<usize> = comp
                .iter()
                .copied()
                .filter(|&i| {
                    let (x, y) = (i % wr, i / wr);
                    let (a, b) = if usize::from(k[i]) < n {
                        (
                            y.checked_sub(1).map(|y| y * wr + x),
                            (y + 1 < hr).then(|| i + wr),
                        )
                    } else {
                        (x.checked_sub(1).map(|_| i - 1), (x + 1 < wr).then(|| i + 1))
                    };
                    a.is_none_or(|a| z[a] <= z[i]) && b.is_none_or(|b| z[b] <= z[i])
                })
                .collect();
            let len: f32 = centre.iter().map(|&i| step(i)).sum();
            (len >= g.min_piece && comp.len() as f32 <= len * wide)
                .then(|| Piece::new(centre, len, comp.len(), wr))
        })
        .collect();
    let mut lines = Vec::new();
    for group in link(&pieces, g.gap, turn) {
        let len: f32 = group.iter().map(|&p| pieces[p].len).sum();
        let area: usize = group.iter().map(|&p| pieces[p].area).sum();
        if len < g.min_len || area as f32 > len * wide {
            continue;
        }
        let mut centre: Vec<usize> = group
            .iter()
            .flat_map(|&p| pieces[p].centre.iter().copied())
            .collect();
        // Order the centre along its principal axis.
        let (axis, (mx, my)) = principal(&centre, wr);
        let pos = |i: usize| ((i % wr) as f32 - mx) * axis.0 + ((i / wr) as f32 - my) * axis.1;
        centre.sort_by(|&p, &q| pos(p).total_cmp(&pos(q)));
        let span = pos(centre[centre.len() - 1]) - pos(centre[0]);
        let f = g.f as f32;
        let mut line = Line {
            points: centre
                .iter()
                .map(|&i| {
                    (
                        ((i % wr) as f32 + 0.5) * f - 0.5,
                        ((i / wr) as f32 + 0.5) * f - 0.5,
                    )
                })
                .collect(),
            length_mm: len * f * 25.4 / dpi as f32,
            straightness: span / len,
            ..Line::default()
        };
        let normals: Vec<(f32, f32)> = centre
            .iter()
            .map(|&i| {
                let ki = usize::from(k[i]);
                let s = g.slopes[ki % n];
                let l = (1.0 + s * s).sqrt();
                // Shallow: along (1, s); steep (transposed): along (s, 1).
                if ki < n {
                    (-s / l, 1.0 / l)
                } else {
                    (1.0 / l, -s / l)
                }
            })
            .collect();
        profile(d, w, h, g, &mut line, &normals);
        line.kept = line.straightness >= 0.75
            && line.width_px <= g.max_width
            && line.asymmetry <= 0.3
            && line.clutter <= 0.15
            && line.significance >= 2.0 * t
            && line.evenness >= 0.35
            && line.contrast >= super::min_excess(t);
        lines.push(line);
    }
    lines
}

/// Part of a line: one connected run of strong pixels at about one angle.
struct Piece {
    centre: Vec<usize>,
    /// Length of its centre line and pixels in all, reduced pixels.
    len: f32,
    area: usize,
    /// Its ends and its direction (a unit vector).
    ends: [(f32, f32); 2],
    axis: (f32, f32),
}

impl Piece {
    fn new(centre: Vec<usize>, len: f32, area: usize, w: usize) -> Piece {
        let (axis, (mx, my)) = principal(&centre, w);
        let pos = |i: usize| ((i % w) as f32 - mx) * axis.0 + ((i / w) as f32 - my) * axis.1;
        let (lo, hi) = centre.iter().fold((f32::MAX, f32::MIN), |(a, b), &i| {
            (a.min(pos(i)), b.max(pos(i)))
        });
        Piece {
            centre,
            len,
            area,
            ends: [lo, hi].map(|p| (mx + p * axis.0, my + p * axis.1)),
            axis,
        }
    }
}

/// Direction (unit vector) and centroid of pixels, from their second moments.
fn principal(px: &[usize], w: usize) -> ((f32, f32), (f32, f32)) {
    let n = px.len().max(1) as f32;
    let (mx, my) = px.iter().fold((0.0, 0.0), |(a, b), &i| {
        (a + (i % w) as f32 / n, b + (i / w) as f32 / n)
    });
    let (mut sxx, mut syy, mut sxy) = (0f32, 0f32, 0f32);
    for &i in px {
        let (dx, dy) = ((i % w) as f32 - mx, (i / w) as f32 - my);
        sxx += dx * dx;
        syy += dy * dy;
        sxy += dx * dy;
    }
    let a = 0.5 * (2.0 * sxy).atan2(sxx - syy);
    ((a.cos(), a.sin()), (mx, my))
}

/// Groups of pieces that continue one another: an end of one within `gap` of an end of the
/// other, both about in line with the step between them (within `turn` degrees, a little more
/// for a short step).
fn link(pieces: &[Piece], gap: f32, turn: f32) -> Vec<Vec<usize>> {
    let mut parent: Vec<usize> = (0..pieces.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let cell = |(x, y): (f32, f32)| ((x / gap).floor() as i64, (y / gap).floor() as i64);
    let mut grid: std::collections::HashMap<(i64, i64), Vec<(usize, usize)>> =
        std::collections::HashMap::new();
    for (p, piece) in pieces.iter().enumerate() {
        for (e, &end) in piece.ends.iter().enumerate() {
            grid.entry(cell(end)).or_default().push((p, e));
        }
    }
    let cos = |deg: f32| deg.to_radians().cos();
    for (p, a) in pieces.iter().enumerate() {
        for ea in 0..2 {
            let (cx, cy) = cell(a.ends[ea]);
            for gx in cx - 1..=cx + 1 {
                for gy in cy - 1..=cy + 1 {
                    for &(q, eb) in grid.get(&(gx, gy)).map_or(&[][..], |v| v.as_slice()) {
                        if q <= p {
                            continue;
                        }
                        let b = &pieces[q];
                        let (pa, pb) = (a.ends[ea], b.ends[eb]);
                        let (vx, vy) = (pb.0 - pa.0, pb.1 - pa.1);
                        let dist = vx.hypot(vy);
                        let dot = (a.axis.0 * b.axis.0 + a.axis.1 * b.axis.1).abs();
                        let along = |axis: (f32, f32)| (axis.0 * vx + axis.1 * vy).abs() / dist;
                        // The step must leave each piece through its end, not its side.
                        let ok = dist <= gap
                            && dot >= cos(turn)
                            && (dist < 3.0
                                || (along(a.axis) >= cos(2.0 * turn)
                                    && along(b.axis) >= cos(2.0 * turn)));
                        if ok {
                            let (ra, rb) = (root(&mut parent, p), root(&mut parent, q));
                            parent[ra.max(rb)] = ra.min(rb);
                        }
                    }
                }
            }
        }
    }
    let mut groups: std::collections::BTreeMap<usize, Vec<usize>> =
        std::collections::BTreeMap::new();
    for p in 0..pieces.len() {
        let r = root(&mut parent, p);
        groups.entry(r).or_default().push(p);
    }
    groups.into_values().collect()
}

/// Connected regions (8-neighbors) of pixels above `lo` that contain a pixel above `hi`, joined
/// only where the neighbours' strongest angles differ by at most `turn` degrees, so a line does
/// not run on into picture structure that meets it at an angle.
fn components(
    z: &[f32],
    k: &[u8],
    angle: &[f32],
    w: usize,
    h: usize,
    (hi, lo): (f32, f32),
    turn: f32,
) -> Vec<Vec<usize>> {
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    let near = |a: f32, b: f32| {
        let d = (a - b).rem_euclid(180.0);
        d.min(180.0 - d) <= turn
    };
    for start in 0..w * h {
        if seen[start] || z[start] <= hi {
            continue;
        }
        let mut comp = vec![start];
        seen[start] = true;
        let mut next = 0;
        while next < comp.len() {
            let i = comp[next];
            next += 1;
            let (x, y) = (i % w, i / w);
            let a = angle[usize::from(k[i])];
            for yy in y.saturating_sub(1)..(y + 2).min(h) {
                for xx in x.saturating_sub(1)..(x + 2).min(w) {
                    let j = yy * w + xx;
                    if !seen[j] && z[j] > lo && near(a, angle[usize::from(k[j])]) {
                        seen[j] = true;
                        comp.push(j);
                    }
                }
            }
        }
        out.push(comp);
    }
    out
}

/// The mean density profile across the line, and its contrast, symmetry, width and how evenly
/// it holds along the line.
fn profile(d: Dens, w: usize, h: usize, g: &Geometry, line: &mut Line, normals: &[(f32, f32)]) {
    let reach = (g.max_width / 2.0).ceil() as i32 + 1;
    let side = (g.r * g.f) as i32 + 2;
    let outer = (OUTER_UM * g.px_per_um).round() as i32;
    let p = reach + side + outer;
    let at = |x: f32, y: f32| {
        let (x, y) = (x.clamp(0.0, (w - 2) as f32), y.clamp(0.0, (h - 2) as f32));
        let (xi, yi) = (x as usize, y as usize);
        let (fx, fy) = (x - xi as f32, y - yi as f32);
        let i = yi * w + xi;
        (d.at(i) * (1.0 - fx) + d.at(i + 1) * fx) * (1.0 - fy)
            + (d.at(i + w) * (1.0 - fx) + d.at(i + w + 1) * fx) * fy
    };
    // Move each point onto the line's own peak (the reduced copy places it only within a
    // reduced pixel), smoothed along the line.
    let span = g.f as i32;
    let offs: Vec<f32> = line
        .points
        .iter()
        .zip(normals)
        .map(|(&(cx, cy), &(nx, ny))| {
            let v = |o: i32| at(cx + nx * o as f32, cy + ny * o as f32);
            (-span..=span)
                .max_by(|&a, &b| {
                    let s = |o: i32| v(o - 1) + v(o) + v(o + 1);
                    s(a).total_cmp(&s(b))
                })
                .unwrap_or(0) as f32
        })
        .collect();
    for (i, (pt, &(nx, ny))) in line.points.iter_mut().zip(normals).enumerate() {
        let mut near: Vec<f32> = offs[i.saturating_sub(3)..(i + 4).min(offs.len())].to_vec();
        let o = median_high(&mut near).unwrap_or_default();
        *pt = (pt.0 + nx * o, pt.1 + ny * o);
    }
    let mut mean = vec![0f32; (2 * p + 1) as usize];
    // Only where the whole profile is on the band: clamped samples would look like flat film.
    let inside =
        |x: f32, y: f32| x >= 0.0 && y >= 0.0 && x <= (w - 2) as f32 && y <= (h - 2) as f32;
    let samples: Vec<Vec<f32>> = line
        .points
        .iter()
        .zip(normals)
        .filter(|&(&(cx, cy), &(nx, ny))| {
            let r = p as f32;
            inside(cx + nx * r, cy + ny * r) && inside(cx - nx * r, cy - ny * r)
        })
        .map(|(&(cx, cy), &(nx, ny))| {
            (-p..=p)
                .map(|o| at(cx + nx * o as f32, cy + ny * o as f32))
                .collect()
        })
        .collect();
    let n = samples.len();
    if 2 * n < line.points.len() || n < 8 {
        return;
    }
    for s in &samples {
        for (m, v) in mean.iter_mut().zip(s) {
            *m += v / n as f32;
        }
    }
    // The peak within a reduced pixel or so of the centre line.
    let c = p as usize;
    let f = g.f + 1;
    let near = (reach + side) as usize;
    let top = (c - f..=c + f)
        .max_by(|&a, &b| mean[a].total_cmp(&mean[b]))
        .unwrap_or(c);
    // The film either side: beyond half the widest line from the peak.
    let sides = |v: &[f32]| {
        let lo = top.saturating_sub(reach as usize + side as usize);
        let left = &v[lo..=top.saturating_sub(reach as usize).max(lo)];
        let right = &v[(top + reach as usize).min(v.len() - 1)
            ..(top + (reach + side) as usize + 1).min(v.len())];
        let avg = |s: &[f32]| s.iter().sum::<f32>() / s.len().max(1) as f32;
        (avg(left), avg(right))
    };
    let (l, r) = sides(&mean);
    let base = (l + r) / 2.0;
    let contrast = mean[top] - base;
    line.contrast = contrast;
    line.asymmetry = (l - r).abs() / contrast.max(1e-6);
    let half = base + contrast / 2.0;
    let mut a = top;
    while a > 0 && mean[a - 1] > half {
        a -= 1;
    }
    let mut b = top;
    while b + 1 < mean.len() && mean[b + 1] > half {
        b += 1;
    }
    line.width_px = (b - a + 1) as f32;
    // Each sample's own peak over its own sides, along the line.
    let each: Vec<f32> = samples
        .iter()
        .map(|s| {
            let (l, r) = sides(s);
            s[top] - (l + r) / 2.0
        })
        .collect();
    let spread = noise(&each);
    line.significance = contrast / spread * (n as f32).sqrt();
    let quarter = |q: usize| {
        let part = &each[q * n / 4..((q + 1) * n / 4).max(q * n / 4 + 1).min(n)];
        part.iter().sum::<f32>() / part.len() as f32
    };
    line.evenness = (0..4).map(quarter).fold(f32::MAX, f32::min) / contrast.max(1e-6);
    // Other lines and edges along it beyond its sides, in the mean profile.
    let rr = g.r * g.f;
    let mut clutter = 0f32;
    for i in rr..mean.len() - rr {
        if i + near >= top && i <= top + near {
            continue;
        }
        let ridge = (mean[i] - mean[i - rr]).min(mean[i] - mean[i + rr]);
        let step = (mean[i + rr] - mean[i - rr]).abs() / 2.0;
        clutter = clutter.max(ridge).max(step);
    }
    line.clutter = clutter / contrast.max(1e-6);
}

/// [`reduce`] of the density of rows `c0..c1` of `linear`, without a full-size copy of it.
fn reduced(linear: &Image, (c0, c1): (usize, usize), f: usize) -> (Pages<f32>, usize, usize) {
    let (w, h) = (linear.width, c1 - c0);
    let lut = super::lut();
    if f == 1 {
        return (
            cropped(linear, (0, w), (c0, c1), |p| px_density(lut, p)),
            w,
            h,
        );
    }
    let (wr, hr) = (w / f, h / f);
    let norm = 1.0 / (f * f) as f32;
    let v = Pages::fill(wr, hr, |y, row| {
        let rows: Vec<&[[u16; 3]]> = (c0 + y * f..c0 + y * f + f)
            .map(|yy| linear.row(yy).as_chunks::<3>().0)
            .collect();
        for (x, o) in row.iter_mut().enumerate() {
            let mut s = 0.0;
            for r in &rows {
                s += r[x * f..x * f + f]
                    .iter()
                    .map(|p| px_density(lut, p))
                    .sum::<f32>();
            }
            *o = s * norm;
        }
    });
    (v, wr, hr)
}

/// Mean of each `f` x `f` block of `d` (`w` x `h`), and the reduced size.
fn reduce(d: &[f32], w: usize, h: usize, f: usize) -> (Pages<f32>, usize, usize) {
    if f == 1 {
        return (Pages::copy_of(d), w, h);
    }
    let (wr, hr) = (w / f, h / f);
    let norm = 1.0 / (f * f) as f32;
    let v = Pages::fill(wr, hr, |y, row| {
        for (x, o) in row.iter_mut().enumerate() {
            let mut s = 0.0;
            for yy in y * f..y * f + f {
                s += d[yy * w + x * f..yy * w + x * f + f].iter().sum::<f32>();
            }
            *o = s * norm;
        }
    });
    (v, wr, hr)
}

fn transpose(d: &[f32], w: usize, h: usize) -> Pages<f32> {
    Pages::fill(h, w, |x, col| {
        for (y, o) in col.iter_mut().enumerate() {
            *o = d[y * w + x];
        }
    })
}

/// The ridge across rows (the pixel over both pixels `r` above and below), for its noise.
fn ridges(d: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    (r..h.saturating_sub(r))
        .flat_map(|y| {
            (0..w).map(move |x| {
                let c = d[y * w + x];
                (c - d[(y - r) * w + x]).min(c - d[(y + r) * w + x])
            })
        })
        .collect()
}

/// Squared neighboring differences each way, each limited to three times their noise.
fn roughness(d: &[f32], w: usize, h: usize, diff: f32) -> Pages<f32> {
    let c = 3.0 * diff;
    Pages::fill(w, h, |y, row| {
        for (x, o) in row.iter_mut().enumerate() {
            let v = d[y * w + x];
            let dx = if x + 1 < w { d[y * w + x + 1] - v } else { 0.0 };
            let dy = if y + 1 < h {
                d[(y + 1) * w + x] - v
            } else {
                0.0
            };
            *o = (dx.clamp(-c, c).powi(2) + dy.clamp(-c, c).powi(2)) / 2.0;
        }
    })
}

/// Each pixel's strongest averaged ridge over all slopes, in its slope's noise units, over the
/// local roughness when the picture is rougher than the crop the noise was measured on; and
/// which slope (the steep family after the shallow).
fn strongest(
    d: &[f32],
    w: usize,
    h: usize,
    g: &Geometry,
    levels: &Levels,
) -> (Pages<f32>, Pages<u8>) {
    let n = g.slopes.len();
    let clamp = 3.0 * levels.ridge;
    // Each working copy is made as late and dropped as soon as it can be; the steep family's
    // slopes update the shallow family's in place.
    let (mut z, mut k) = family(d, w, h, g, clamp, levels.along, 0);
    let (zt, kt) = family(&transpose(d, w, h), h, w, g, clamp, levels.along, n as u8);
    par_rows(&mut k, w, band_rows(w, h), |y0, band| {
        for (y, row) in (y0..).zip(band.chunks_exact_mut(w)) {
            for (x, k) in row.iter_mut().enumerate() {
                let (i, j) = (y * w + x, x * h + y);
                if zt[j] > z[i] {
                    *k = kt[j];
                }
            }
        }
    });
    drop(kt);
    let rough = gaussian_blur(&roughness(d, w, h, levels.diff), w, h, g.e as f32);
    par_rows(&mut z, w, band_rows(w, h), |y0, band| {
        for (y, row) in (y0..).zip(band.chunks_exact_mut(w)) {
            for (x, z) in row.iter_mut().enumerate() {
                let r = rough[y * w + x];
                *z = z.max(zt[x * h + y]) / (r.max(0.0).sqrt() / levels.diff).max(1.0);
            }
        }
    });
    (z, k)
}

/// [`strongest`] over the shallow slopes of `d`, on every core: in strips of columns, and the
/// slopes in a few groups when the strips alone are too few to share out.
fn family(
    d: &[f32],
    w: usize,
    h: usize,
    g: &Geometry,
    clamp: f32,
    noise: f32,
    k0: u8,
) -> (Pages<f32>, Pages<u8>) {
    const STRIP: usize = 128;
    let n = g.slopes.len();
    let strips = w.div_ceil(STRIP);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let groups = (3 * threads).div_ceil(strips).clamp(1, n);
    let tasks = strips * groups;
    let rg = ridge_rows(d, w, h, g.r, clamp);
    let next = std::sync::atomic::AtomicUsize::new(0);
    // Parts are merged into the whole in task (slope) order, as one pass over all slopes would
    // keep them, each as soon as those before it are in.
    struct Merged {
        z: Pages<f32>,
        k: Pages<u8>,
        next: usize,
        waiting: Vec<(usize, Vec<f32>, Vec<u8>)>,
    }
    let merged = std::sync::Mutex::new(Merged {
        z: {
            let mut z = Pages::zeroed(w * h);
            z.fill(f32::MIN);
            z
        },
        k: Pages::zeroed(w * h),
        next: 0,
        waiting: Vec::new(),
    });
    let merge = |m: &mut Merged, task: usize, zs: &[f32], ks: &[u8]| {
        let x0 = task / groups * STRIP;
        let sw = zs.len() / h.max(1);
        for y in 0..h {
            for x in 0..sw {
                let (i, j) = (y * w + x0 + x, y * sw + x);
                if zs[j] > m.z[i] {
                    m.z[i] = zs[j];
                    m.k[i] = ks[j];
                }
            }
        }
        m.next += 1;
    };
    std::thread::scope(|s| {
        let work = || loop {
            let task = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if task >= tasks {
                break;
            }
            let (si, gi) = (task / groups, task % groups);
            let (x0, x1) = (si * STRIP, ((si + 1) * STRIP).min(w));
            let sw = x1 - x0;
            let which: Vec<usize> = (gi * n / groups..(gi + 1) * n / groups).collect();
            let mut z = vec![f32::MIN; sw * h];
            let mut k = vec![0u8; sw * h];
            strip(&rg, w, h, g, (x0, x1), &which, |ki, x, y, a| {
                let i = y * sw + x - x0;
                if a > z[i] {
                    z[i] = a;
                    k[i] = k0 + ki as u8;
                }
            });
            let mut m = merged.lock().unwrap_or_else(|e| e.into_inner());
            if m.next == task {
                merge(&mut m, task, &z, &k);
                while let Some(p) = m.waiting.iter().position(|p| p.0 == m.next) {
                    let (t, z, k) = m.waiting.swap_remove(p);
                    merge(&mut m, t, &z, &k);
                }
            } else {
                m.waiting.push((task, z, k));
            }
        };
        let handles: Vec<_> = (1..threads.min(tasks)).map(|_| s.spawn(work)).collect();
        work();
        for h in handles {
            if let Err(e) = h.join() {
                std::panic::resume_unwind(e);
            }
        }
    });
    let Merged { mut z, k, .. } = merged.into_inner().unwrap_or_else(|e| e.into_inner());
    drop(rg);
    let inv = 1.0 / noise;
    z.iter_mut().for_each(|v| *v *= inv);
    (z, k)
}

/// The ridge across rows: the pixel over both pixels `r` rows above and below (the lesser of the
/// two), limited to `clamp`; nothing where they are off the image.
fn ridge_rows(d: &[f32], w: usize, h: usize, r: usize, clamp: f32) -> Pages<f32> {
    Pages::fill(w, h, |y, row| {
        if y < r || y + r >= h {
            return;
        }
        let (up, c, down) = (&d[(y - r) * w..], &d[y * w..], &d[(y + r) * w..]);
        for (x, o) in row.iter_mut().enumerate() {
            *o = (c[x] - up[x]).min(c[x] - down[x]).clamp(-clamp, clamp);
        }
    })
}

/// The ridge `rg` (from [`ridge_rows`]) averaged along a segment of `2e + 1` columns at each
/// slope in `which`, for each pixel of columns `x0..x1`: `emit(slope, x, y, mean)`.
fn strip(
    rg: &[f32],
    w: usize,
    h: usize,
    g: &Geometry,
    (x0, x1): (usize, usize),
    which: &[usize],
    mut emit: impl FnMut(usize, usize, usize, f32),
) {
    let e = g.e;
    let (xa, xb) = (x0.saturating_sub(e), (x1 + e).min(w));
    let n = xb - xa;
    let norm = 1.0 / (2 * e + 1) as f32;
    let mut sum = vec![0f32; n + 1];
    let mut shift = vec![0isize; n];
    let h = h as isize;
    for &ki in which {
        let t = g.slopes[ki];
        for (x, s) in shift.iter_mut().enumerate() {
            *s = (t * x as f32).round() as isize;
        }
        let (lo, hi) = (shift[0].min(shift[n - 1]), shift[0].max(shift[n - 1]));
        for y0 in -hi..h - lo {
            for i in 0..n {
                let y = y0 + shift[i];
                let v = if (0..h).contains(&y) {
                    rg[y as usize * w + xa + i]
                } else {
                    0.0
                };
                sum[i + 1] = sum[i] + v;
            }
            for x in x0..x1 {
                let i = x - xa;
                let y = y0 + shift[i];
                if y < 0 || y >= h {
                    continue;
                }
                let (a, b) = (i.saturating_sub(e), (i + e + 1).min(n));
                emit(ki, x, y as usize, (sum[b] - sum[a]) * norm);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::detect;
    use crate::image::Image;
    use crate::repair::state;
    use crate::repair::tests::Rng;

    /// What the line fixture holds: the pixels on each object's centre line, by kind.
    struct Fixture {
        img: Image,
        /// Scratches that must be marked: a faint straight one across texture, a curved one.
        diagonal: Vec<(usize, usize)>,
        curved: Vec<(usize, usize)>,
        /// Picture that must not be: a straight edge, a wire, a horizon, and the texture.
        edge: Vec<(usize, usize)>,
        wire: Vec<(usize, usize)>,
        horizon: Vec<(usize, usize)>,
        /// Rows from which the water and foliage textures fill the scan, and the column
        /// between them.
        water: usize,
        foliage: usize,
    }

    /// Distance from `(x, y)` to the segment `a`-`b`.
    fn to_segment((x, y): (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let t = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        (x - a.0 - t * dx).hypot(y - a.1 - t * dy)
    }

    fn along(a: (f64, f64), b: (f64, f64)) -> Vec<(usize, usize)> {
        let n = (b.0 - a.0).hypot(b.1 - a.1).round() as usize;
        (0..=n)
            .map(|s| {
                let t = s as f64 / n as f64;
                (
                    (a.0 + t * (b.0 - a.0)).round() as usize,
                    (a.1 + t * (b.1 - a.1)).round() as usize,
                )
            })
            .collect()
    }

    /// A 1800 x 1500 px negative at 3200 dpi (14 x 12 mm) with coarse grain (0.04 D a pixel).
    /// Plain sky above, with a picture edge, a thin dark wire (less dense on the negative) and
    /// a horizon (a density step with a thin bright rim); below, rippled water on the left and
    /// foliage on the right. A faint scratch (0.06 D, 3 px at half height) runs diagonally
    /// across sky and water, and a curved one (radius 8 mm) across the sky. Everything passes
    /// the scanner's lens (sigma 0.7 px).
    fn fixture() -> Fixture {
        let (w, h) = (1800usize, 1500usize);
        let (water, foliage) = (820usize, 1150usize);
        let mut rng = Rng::new(17);
        let mut dd = vec![0f64; w * h];
        // Ripples: short horizontal dense streaks of 0.03 to 0.09 D, 30 to 120 px long, 2 to 5 px
        // thick.
        let mut ripples = Vec::new();
        for _ in 0..500 {
            let (x, y) = (
                rng.next() * foliage as f64,
                water as f64 + rng.next() * (h - water) as f64,
            );
            let len = 30.0 + 90.0 * rng.next();
            let tilt = (rng.next() - 0.5) * 0.15;
            ripples.push((
                x,
                y,
                len,
                tilt,
                1.0 + 1.5 * rng.next(),
                0.03 + 0.06 * rng.next(),
            ));
        }
        // Foliage: dense leaves (blobs, sigma 3 to 8 px) and twigs (short lines at any angle).
        let mut leaves = Vec::new();
        for _ in 0..900 {
            let (x, y) = (
                foliage as f64 + rng.next() * (w - foliage) as f64,
                water as f64 + rng.next() * (h - water) as f64,
            );
            leaves.push((x, y, 3.0 + 5.0 * rng.next(), 0.1 + 0.2 * rng.next()));
        }
        let mut twigs = Vec::new();
        for _ in 0..500 {
            let (x, y) = (
                foliage as f64 + rng.next() * (w - foliage) as f64,
                water as f64 + rng.next() * (h - water) as f64,
            );
            let a = rng.next() * std::f64::consts::PI;
            let len = 20.0 + 60.0 * rng.next();
            twigs.push((
                (x, y),
                (x + len * a.cos(), y + len * a.sin()),
                0.08 + 0.15 * rng.next(),
            ));
        }
        let gauss = |d: f64, s: f64| (-d * d / (2.0 * s * s)).exp();
        let edge = ((1150.0, 0.0), (1800.0, 560.0));
        let wire = ((80.0, 130.0), (1700.0, 330.0));
        let horizon = |x: f64| 760.0 + 0.04 * x;
        let diagonal = ((180.0, 240.0), (1060.0, 1420.0));
        let (cx, cy, radius) = (1150.0, 1550.0, 1000.0);
        let arc = |a: f64| {
            (
                cx + radius * a.to_radians().cos(),
                cy + radius * a.to_radians().sin(),
            )
        };
        let (a0, a1) = (-122.0, -76.0);
        for y in 0..h {
            for x in 0..w {
                let p = (x as f64, y as f64);
                let mut v = 0.0;
                // Picture edge: the right side 0.3 D denser, with the camera's blur.
                let (ex, ey) = (edge.1.0 - edge.0.0, edge.1.1 - edge.0.1);
                let side = ((p.0 - edge.0.0) * ey - (p.1 - edge.0.1) * ex) / ex.hypot(ey);
                v += 0.3 * 0.5 * (1.0 + libm_erf(-side / (2.0f64.sqrt() * 1.5)));
                v -= 0.15 * gauss(to_segment(p, wire.0, wire.1), 1.0);
                let hy = horizon(p.0);
                if p.1 > hy {
                    v += 0.2;
                }
                v += 0.12 * gauss(p.1 - (hy - 2.0), 1.0);
                if y >= water.saturating_sub(10) {
                    if x < foliage + 10 {
                        for &(rx, ry, len, tilt, s, a) in &ripples {
                            if (p.1 - ry).abs() < 12.0 && (p.0 - rx).abs() < len {
                                let off = p.1 - (ry + tilt * (p.0 - rx));
                                v += a * gauss(off, s) * gauss(p.0 - rx, len / 2.0);
                            }
                        }
                    }
                    if x + 10 >= foliage {
                        for &(lx, ly, s, a) in &leaves {
                            if (p.0 - lx).abs() < 3.0 * s && (p.1 - ly).abs() < 3.0 * s {
                                v += a * gauss((p.0 - lx).hypot(p.1 - ly), s);
                            }
                        }
                        for &(ta, tb, a) in &twigs {
                            if (p.0 - ta.0).abs() < 90.0 && (p.1 - ta.1).abs() < 90.0 {
                                v += a * gauss(to_segment(p, ta, tb), 1.0);
                            }
                        }
                    }
                }
                // The scratches lie on the film, over everything.
                v += 0.06 * gauss(to_segment(p, diagonal.0, diagonal.1), 1.3);
                let r = (p.0 - cx).hypot(p.1 - cy);
                let a = (p.1 - cy).atan2(p.0 - cx).to_degrees();
                if (a0..a1).contains(&a) {
                    v += 0.07 * gauss(r - radius, 1.3);
                }
                dd[y * w + x] = v;
            }
        }
        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let base = 9000.0 - 2000.0 * y as f64 / h as f64;
                let light = base * 10f64.powf(-dd[y * w + x]);
                // Coarse grain, shared by the channels like silver.
                let g = 1.0 + 0.09 * rng.normal();
                let i = (y * w + x) * 3;
                for (c, k) in [1.0, 0.85, 0.7].into_iter().enumerate() {
                    img.data[i + c] = (light * g * k).clamp(0.0, 16383.0) as u16;
                }
            }
        }
        // The scanner's lens: a 3 x 3 binomial blur.
        let src = img.clone();
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                for c in 0..3 {
                    let mut acc = 0u32;
                    for (dy, ky) in [(0, 1), (1, 2), (2, 1)] {
                        for (dx, kx) in [(0, 1), (1, 2), (2, 1)] {
                            acc += u32::from(src.data[((y + dy - 1) * w + x + dx - 1) * 3 + c])
                                * ky
                                * kx;
                        }
                    }
                    img.data[(y * w + x) * 3 + c] = (acc / 16) as u16;
                }
            }
        }
        let curved: Vec<(usize, usize)> = (0..=((a1 - a0) * 20.0) as usize)
            .map(|s| {
                let (x, y) = arc(a0 + s as f64 / 20.0);
                (x.round() as usize, y.round() as usize)
            })
            .collect();
        Fixture {
            img,
            diagonal: along(diagonal.0, diagonal.1),
            curved,
            edge: along(edge.0, (edge.1.0 - 1.0, edge.1.1 - 1.0)),
            wire: along(wire.0, wire.1),
            horizon: (0..w)
                .map(|x| (x, horizon(x as f64).round() as usize))
                .collect(),
            water,
            foliage,
        }
    }

    /// erf, Abramowitz and Stegun 7.1.26 (error under 1.5e-7).
    fn libm_erf(x: f64) -> f64 {
        let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
        let y = 1.0
            - (((((1.061_405_429 * t - 1.453_152_027) * t) + 1.421_413_741) * t - 0.284_496_736)
                * t
                + 0.254_829_592)
                * t
                * (-x * x).exp();
        if x < 0.0 { -y } else { y }
    }

    /// Long faint scratches at any angle, straight or curved, are marked across plain film and
    /// texture; picture edges, a wire, a horizon, ripples and foliage are not.
    #[test]
    fn scratches_at_any_angle_are_marked_and_picture_lines_are_not() {
        let f = fixture();
        let (w, h) = (f.img.width, f.img.height);
        let m = detect(&f.img, 3200.0, 0.5);
        let scratch = |x: usize, y: usize| {
            (y.saturating_sub(1)..(y + 2).min(h)).any(|yy| {
                (x.saturating_sub(1)..(x + 2).min(w)).any(|xx| m.get(xx, yy) == state::SCRATCH)
            })
        };
        // Where a scratch crosses a picture line, the crossing is the scratch's.
        let crossing = |x: usize, y: usize| {
            f.diagonal
                .iter()
                .chain(&f.curved)
                .any(|&(dx, dy)| dx.abs_diff(x) <= 10 && dy.abs_diff(y) <= 10)
        };
        let near = |pts: &[(usize, usize)], r: usize| {
            let pts: Vec<_> = pts.iter().filter(|&&(x, y)| !crossing(x, y)).collect();
            pts.iter()
                .filter(|&&&(x, y)| {
                    (y.saturating_sub(r)..(y + r + 1).min(h)).any(|yy| {
                        (x.saturating_sub(r)..(x + r + 1).min(w))
                            .any(|xx| m.get(xx, yy) == state::SCRATCH)
                    })
                })
                .count() as f64
                / pts.len() as f64
        };
        let cover = |pts: &[(usize, usize)]| {
            pts.iter().filter(|&&(x, y)| scratch(x, y)).count() as f64 / pts.len() as f64
        };
        // Marks in the texture away from the diagonal scratch.
        let texture = (f.water..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .filter(|&(x, y)| m.get(x, y) == state::SCRATCH && !crossing(x, y))
            .count();
        let (diagonal, curved) = (cover(&f.diagonal), cover(&f.curved));
        let (edge, wire, horizon) = (near(&f.edge, 6), near(&f.wire, 6), near(&f.horizon, 6));
        println!(
            "diagonal {diagonal:.2}, curved {curved:.2}; near edge {edge:.3}, wire {wire:.3}, horizon {horizon:.3}; {texture} px in texture (foliage from x {})",
            f.foliage
        );
        assert!(diagonal >= 0.85, "diagonal scratch {diagonal:.2} marked");
        assert!(curved >= 0.85, "curved scratch {curved:.2} marked");
        assert_eq!((edge, wire, horizon), (0.0, 0.0, 0.0));
        assert_eq!(texture, 0);
    }
}
