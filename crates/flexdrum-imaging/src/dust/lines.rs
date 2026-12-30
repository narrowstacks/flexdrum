//! Scratches at any angle (#142): thin lines, straight or gently curved, at least
//! [`MIN_LEN_MM`] long, denser than the film or (emulsion scratches, #181) less dense.
//!
//! On a copy of the density reduced to about 800 dpi (4 x 4 pixels at 3200 dpi), each pixel's
//! ridge (how much denser it is than both pixels about 60 microns to either side across the
//! line, so the dense side of an edge scores nothing) is averaged along segments of half a
//! millimetre at many angles, and the strongest angle kept, in grain units and over the local
//! roughness of the picture (so texture scores less). Connected strong pixels at about one angle
//! form pieces, and pieces that continue one another across short gaps (where texture crosses
//! the line) are linked into a candidate line. A line is kept when it is long, thin and about
//! straight, and the scan's density across it, averaged along it, shows a peak with the same
//! film on both sides (a picture edge has a different side each way), standing out along its
//! whole length, with no other picture structure running beside it (picture lines rarely come
//! alone; a scratch crosses the picture regardless of it). One that passes on plain film is
//! followed on into texture too dense for the search. Then its ends: a line of the picture ends
//! where something holds it, or goes on past what stopped the search (an insulator, a roof it
//! passes in front of), a scratch ends anywhere ([`End`], [`continues`]). A line that lies along
//! a picture's line is the same line, found twice or in pieces, and is not marked either. The search runs again on the density
//! turned over for lines less dense than the film.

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
/// Length of film [`follow`] averages a line's profile over, mm.
const FOLLOW_MM: f32 = 0.5;
/// How far past a line's end [`ends`] looks at the film, mm: the widest gap linked within a line.
const BEYOND_MM: f32 = 0.3;
/// How far past a line's end [`continues`] looks for the same line again, mm: past an insulator,
/// a crossing wire or a picture edge the line passes in front of.
const CONTINUE_MM: f32 = 3.0;
/// A line ending this near the scan's border ends at it, mm (the search cannot follow a line to
/// the border).
const BORDER_MM: f32 = 0.5;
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
        let mut along: Vec<f32> = flexdrum_pool::map(&which, |&(steep, k)| {
            let (rg, iw, ih) = if steep {
                (&rgt, hr, wr)
            } else {
                (&rgr, wr, hr)
            };
            let mut v = Vec::with_capacity(iw * ih);
            strip(rg, iw, ih, g, (0, iw), &[k], |_, _, _, a| {
                v.push(a);
            });
            noise(&v)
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
    /// Its cross-section, when it passed the tests before (None too when it is too short to tell).
    pub section: Option<Section>,
    /// On a frame or film edge.
    pub on_edge: bool,
    /// Less dense than the film (an emulsion scratch, or a dark wire on a negative).
    pub light: bool,
    /// How each end meets the film beyond it (see [`End`]).
    pub ends: [End; 2],
    pub kept: bool,
}

/// How a line's end meets the film beyond it. A line of the picture ends where something holds
/// it (the picture's edge, or a pole, a roof, a tree); a scratch ends anywhere, or runs on past
/// the picture onto the film.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum End {
    /// Not seen: beyond the rows the band holds.
    #[default]
    Unknown,
    /// In film like that beside it, or outside the pictures (the line crossed a picture's edge).
    Free,
    /// At the scan's border or a picture's edge, or where the film beyond changes by more than
    /// the line's contrast.
    Held,
}

/// Searches `linear` for lines at any angle, adding the pixels of kept ones to `scratch`.
/// Returns every line weighed, each once, and how many were left out on an edge.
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
    // Each band judges every line it sees and marks it in all the rows it sees, so a line
    // across bands is marked wherever one of them keeps it; a line is counted in the band
    // holding its middle. Ends a band cannot see are taken from the next band's line.
    let mut seen: Vec<Seen> = Vec::new();
    for (b, y0) in (0..h).step_by(BAND).enumerate() {
        let y1 = (y0 + BAND).min(h);
        let (c0, c1) = (y0.saturating_sub(m), (y1 + m).min(h));
        let d = Dens::new(linear, c0);
        let reach = (4 * g.f) as f32;
        let border = |x: f32, y: f32| {
            x < reach || y < reach || x + reach >= w as f32 || y + reach >= h as f32
        };
        for mut line in band(linear, (c0, c1), g, levels, t, dpi, film) {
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
            for p in &mut line.points {
                p.1 += c0 as f32;
            }
            seen.push(Seen {
                band: b,
                rows: (c0, c1),
                counted,
                line,
            });
        }
    }
    resolve_ends(&mut seen);
    // A picture's line is blurred or colored ([`Section`]), or held at both ends; a light one
    // needs a free end seen, since dark wires on a negative are common and emulsion scratches end
    // anywhere.
    let mut held: Vec<bool> = seen
        .iter()
        .map(|s| {
            let light = s.line.light;
            s.line.section.is_some_and(|c| c.is_picture(light))
                || if light {
                    !s.line.ends.contains(&End::Free)
                } else {
                    s.line.ends == [End::Held; 2]
                }
        })
        .collect();
    join_picture_lines(&seen, &mut held, (dpi / 25.4) as f32);
    let along = along_picture_lines(&seen, &held);
    for ((s, held), along) in seen.into_iter().zip(held).zip(along) {
        let mut line = s.line;
        line.kept &= !held && !along;
        if line.kept {
            mark(scratch, (w, h), &line, s.rows, film);
        }
        if s.counted {
            out.push(line);
        }
    }
    (out, dropped)
}

/// Adds to the picture's lines (`held`) those that one of them goes on as, past something in front
/// of it (a person before a wall's seam), and those that meet another line end to end at a corner
/// (a truss, a roof). One of them must show it is picture itself, because a hair can be kinked and
/// a scratch run through an object: by its section, or at a corner by an end that is held.
fn join_picture_lines(seen: &[Seen], held: &mut [bool], px_mm: f32) {
    /// Widest gap in front of a line that goes on, and at a corner, mm.
    const GAP_MM: f32 = 5.0;
    const CORNER_MM: f32 = 0.8;
    /// Turn (degrees) up to which a line goes on, and those of a corner.
    const STRAIGHT: f32 = 2.5;
    const CORNER: std::ops::Range<f32> = 8.0..60.0;
    /// How far off the path a line may go on: pixels, and a share of the gap.
    const OFF: (f32, f32) = (4.0, 0.03);
    // Each end: the tip, and the direction the line leaves it in, over its last 2 mm.
    let tips: Vec<Option<[Tip; 2]>> = seen
        .iter()
        .map(|s| {
            let tip = |tip: (f32, f32), back: &mut dyn Iterator<Item = &(f32, f32)>| {
                let far = back
                    .take_while(|p| (p.0 - tip.0).hypot(p.1 - tip.1) <= 2.0 * px_mm)
                    .last()?;
                let (dx, dy) = (tip.0 - far.0, tip.1 - far.1);
                let len = dx.hypot(dy);
                (len > 1.0).then_some((tip, (dx / len, dy / len)))
            };
            let p = &s.line.points;
            let (first, last) = (*p.first()?, *p.last()?);
            let ends = [tip(first, &mut p.iter())?, tip(last, &mut p.iter().rev())?];
            s.line.kept.then_some(ends)
        })
        .collect();
    // How two ends meet: whether one goes on as the other, and whether they form a corner.
    let meet = |(a, da): Tip, (b, db): Tip| {
        let (gx, gy) = (b.0 - a.0, b.1 - a.1);
        let gap = gx.hypot(gy);
        let turn = (-(da.0 * db.0 + da.1 * db.1))
            .clamp(-1.0, 1.0)
            .acos()
            .to_degrees();
        let ahead = gx * da.0 + gy * da.1 > 0.0;
        let off = (gx * da.1 - gy * da.0).abs();
        let on = gap <= GAP_MM * px_mm && turn <= STRAIGHT && ahead && off <= OFF.0 + OFF.1 * gap;
        (on, gap <= CORNER_MM * px_mm && CORNER.contains(&turn))
    };
    // The colors count for a light line too: it is not the only sign here.
    let shows = |i: usize| {
        let section = seen[i].line.section;
        section.is_some_and(|c| c.is_picture(false))
    };
    let mut on = Vec::new();
    for (i, a) in tips.iter().enumerate() {
        for (j, b) in tips.iter().enumerate().skip(i + 1) {
            let (Some(a), Some(b)) = (a, b) else { continue };
            if seen[i].line.light != seen[j].line.light {
                continue;
            }
            for (goes_on, corner) in a.iter().flat_map(|&a| b.iter().map(move |&b| meet(a, b))) {
                let ends = || {
                    [i, j]
                        .iter()
                        .any(|&k| seen[k].line.ends.contains(&End::Held))
                };
                if corner && (shows(i) || shows(j) || ends()) {
                    held[i] = true;
                    held[j] = true;
                }
                if goes_on && (shows(i) || shows(j)) {
                    on.push((i, j));
                }
            }
        }
    }
    // As far as the pieces go.
    while let Some(&(i, j)) = on.iter().find(|&&(i, j)| held[i] != held[j]) {
        held[i] = true;
        held[j] = true;
    }
}

/// A line's end, and the unit direction the line leaves it in.
type Tip = ((f32, f32), (f32, f32));

/// Which lines lie mostly along a line of the picture: one that passes the line tests and is
/// held at its ends (`held`), of the same sign. The search can find a wire twice, or in a piece
/// that ends where the wire crosses a roof; the piece is the same wire.
fn along_picture_lines(seen: &[Seen], held: &[bool]) -> Vec<bool> {
    const CELL: f32 = 4.0;
    let cell = |(x, y): (f32, f32)| ((x / CELL).floor() as i64, (y / CELL).floor() as i64);
    let picture: [std::collections::HashSet<(i64, i64)>; 2] = [false, true].map(|light| {
        seen.iter()
            .zip(held)
            .filter(|(s, held)| **held && s.line.kept && s.line.light == light)
            .flat_map(|(s, _)| s.line.points.iter().map(|&p| cell(p)))
            .collect()
    });
    seen.iter()
        .zip(held)
        .map(|(s, &held)| {
            let cells = &picture[usize::from(s.line.light)];
            if held || !s.line.kept || cells.is_empty() {
                return false;
            }
            let near = s
                .line
                .points
                .iter()
                .filter(|&&p| {
                    let (cx, cy) = cell(p);
                    (cx - 1..=cx + 1).any(|x| (cy - 1..=cy + 1).any(|y| cells.contains(&(x, y))))
                })
                .count();
            2 * near >= s.line.points.len()
        })
        .collect()
}

/// A line as a band saw it, in scan coordinates.
struct Seen {
    band: usize,
    /// The band's rows.
    rows: (usize, usize),
    /// Whether its middle is in the band's own rows.
    counted: bool,
    line: Line,
}

/// Gives each end a band could not see ([`End::Unknown`]) the end of the same line in the next
/// band up or down (one of the same sign along it), as far as bands go.
fn resolve_ends(seen: &mut [Seen]) {
    const CELL: f32 = 4.0;
    let cell = |(x, y): (f32, f32)| ((x / CELL).floor() as i64, (y / CELL).floor() as i64);
    let cells: Vec<std::collections::HashSet<(i64, i64)>> = seen
        .iter()
        .map(|s| s.line.points.iter().map(|&p| cell(p)).collect())
        .collect();
    // The line in band `band` that `i` runs on into, if any.
    let next = |i: usize, band: usize| {
        (0..seen.len()).find(|&j| {
            seen[j].band == band
                && seen[j].line.light == seen[i].line.light
                && seen[i]
                    .line
                    .points
                    .iter()
                    .filter(|&&p| {
                        let (cx, cy) = cell(p);
                        (cx - 1..=cx + 1)
                            .any(|x| (cy - 1..=cy + 1).any(|y| cells[j].contains(&(x, y))))
                    })
                    .count()
                    >= 8
        })
    };
    // Which of a line's ends is the upper one (the lesser row).
    let upper = |l: &Line| usize::from(l.points[0].1 > l.points[l.points.len() - 1].1);
    let mut found = Vec::new();
    for i in 0..seen.len() {
        for e in 0..2 {
            if seen[i].line.ends[e] != End::Unknown {
                continue;
            }
            let up = e == upper(&seen[i].line);
            let (mut at, mut end) = (i, End::Unknown);
            while end == End::Unknown {
                let band = seen[at].band;
                let Some(band) = (if up {
                    band.checked_sub(1)
                } else {
                    Some(band + 1)
                }) else {
                    break;
                };
                let Some(j) = next(at, band) else { break };
                let u = upper(&seen[j].line);
                end = seen[j].line.ends[if up { u } else { 1 - u }];
                at = j;
            }
            found.push((i, e, end));
        }
    }
    for (i, e, end) in found {
        seen[i].line.ends[e] = end;
    }
}

/// Adds a kept line's pixels in scan rows `rows` to `scratch`, left out where they are outside
/// the pictures or near a frame edge.
fn mark(
    scratch: &mut Vec<usize>,
    (w, h): (usize, usize),
    line: &Line,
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
                let (x, y) = ((cx - uy * o).round(), (cy + ux * o).round());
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

/// The lines in rows `c0..c1` of `linear`, in band coordinates: denser than the film, then less
/// dense.
fn band(
    linear: &Image,
    (c0, c1): (usize, usize),
    g: &Geometry,
    levels: &Levels,
    t: f32,
    dpi: f64,
    film: &Film,
) -> Vec<Line> {
    let (mut dr, wr, hr) = reduced(linear, (c0, c1), g.f);
    let mut lines = signed(
        linear,
        (c0, c1),
        (&dr, wr, hr),
        g,
        levels,
        t,
        dpi,
        film,
        1.0,
    );
    dr.iter_mut().for_each(|v| *v = -*v);
    lines.extend(signed(
        linear,
        (c0, c1),
        (&dr, wr, hr),
        g,
        levels,
        t,
        dpi,
        film,
        -1.0,
    ));
    lines
}

/// [`band`]'s lines of one sign: denser than the film for 1, less dense for -1, on the reduced
/// density `dr` times that sign.
#[allow(clippy::too_many_arguments)] // the band, its reduced copy, the search's sizes and levels
fn signed(
    linear: &Image,
    (c0, c1): (usize, usize),
    (dr, wr, hr): (&[f32], usize, usize),
    g: &Geometry,
    levels: &Levels,
    t: f32,
    dpi: f64,
    film: &Film,
    sign: f32,
) -> Vec<Line> {
    let (w, h, d) = (linear.width, c1 - c0, Dens::new(linear, c0));
    let (z, k) = strongest(dr, wr, hr, g, levels);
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
        if len < g.min_len / 3.0 || area as f32 > len * wide {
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
            light: sign < 0.0,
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
        profile(d, sign, w, h, g, &mut line, &normals);
        let like = line.straightness >= 0.75
            && line.width_px <= g.max_width
            && line.asymmetry <= 0.3
            && line.clutter <= 0.15
            && line.significance >= 2.0 * t
            && line.evenness >= 0.35
            && line.contrast >= super::min_excess(t);
        // Where texture as dense as the line crosses it every few pixels, the search breaks it
        // up: a line that looks like a scratch on plain film is followed on into the texture.
        if like {
            follow(d, sign, (w, h), g, &mut line);
        }
        if line.length_mm < MIN_LEN_MM as f32 {
            continue;
        }
        if like {
            line.section = section(d, sign, (w, h), &line.points, dpi);
        }
        line.ends = ends(d, (w, h), (c0, linear.height), g, &line, film, t);
        // Whether it is held at its ends is judged once every band is searched.
        line.kept = like;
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
/// The density is taken times `sign` (-1 for a line less dense than the film).
fn profile(
    d: Dens,
    sign: f32,
    w: usize,
    h: usize,
    g: &Geometry,
    line: &mut Line,
    normals: &[(f32, f32)],
) {
    let reach = (g.max_width / 2.0).ceil() as i32 + 1;
    let side = (g.r * g.f) as i32 + 2;
    let outer = (OUTER_UM * g.px_per_um).round() as i32;
    let p = reach + side + outer;
    let at = |x: f32, y: f32| sign * between(d, w, h, x, y);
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

/// The cross-section of a line, averaged along it with each short run of it centred first, so a
/// path that is a pixel off does not blur it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Section {
    /// Its contrast over the steepest slope of its sides, pixels: the wider or the more blurred,
    /// the more. A scratch is imaged only by the scanner's lens; a cable, a pole or a rail
    /// passed the camera's first.
    /// Pixels of 3200 dpi in a finer scan.
    pub rise_px: f32,
    /// The difference between its contrast in the channels where it is most and least, over the
    /// mean. Dirt and scratches in the film's base block or scatter light of every color alike.
    pub tint: f32,
}

impl Section {
    /// On the owner's color and black-and-white scans at 3200 dpi (#219), fibers and scratches
    /// had 2.9 to 3.6, and most cables, poles and rails 4.5 to 7.
    const PICTURE_RISE_PX: f32 = 4.0;
    /// There too, poles, cables and seams of a stage had 0.4 and more.
    const PICTURE_TINT: f32 = 0.35;

    /// Whether it is a line of the picture. An emulsion scratch (`light`) takes some of the
    /// color layers off, so its tint tells nothing.
    pub(super) fn is_picture(&self, light: bool) -> bool {
        self.rise_px > Self::PICTURE_RISE_PX || (!light && self.tint > Self::PICTURE_TINT)
    }
}

/// The [`Section`] of the line through `points` (band coordinates, `w` x `h`; density times
/// `sign`). None when under four runs of it have film to both sides.
pub(super) fn section(
    d: Dens,
    sign: f32,
    (w, h): (usize, usize),
    points: &[(f32, f32)],
    dpi: f64,
) -> Option<Section> {
    /// Length of a run, px.
    const RUN: usize = 24;
    /// Half the width of the mean section, how far off its path the line may be, and the inner
    /// and outer distance of the film beside it, half pixels.
    const HALF: usize = 28;
    const OFF: usize = 8;
    const FILM: std::ops::RangeInclusive<usize> = 22..=HALF;
    /// Densities a channel tells apart well: short of full scale, and over a few levels.
    const RANGE: std::ops::RangeInclusive<f32> = 0.02..=3.3;
    let path = smooth_path(points);
    let reach = (HALF + OFF + 2) as f32 / 2.0;
    let mut mean = [0f32; 2 * HALF + 1];
    // Each channel's density on the line and on the film beside it.
    let mut color = [[0f32; 3]; 2];
    let mut runs = 0usize;
    for run in path.windows(RUN + 1).step_by(RUN) {
        let (a, b) = (run[0], run[RUN]);
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        if len < 1.0 {
            continue;
        }
        let (nx, ny) = (-(b.1 - a.1) / len, (b.0 - a.0) / len);
        let inside = |(x, y): (f32, f32)| {
            [-reach, reach].iter().all(|o| {
                let (x, y) = (x + nx * o, y + ny * o);
                x >= 0.0 && y >= 0.0 && x <= (w - 2) as f32 && y <= (h - 2) as f32
            })
        };
        if !inside(a) || !inside(b) {
            continue;
        }
        let at = |k: usize| (k as f32 - (HALF + OFF) as f32) / 2.0;
        let row: Vec<f32> = (0..=2 * (HALF + OFF))
            .map(|k| {
                let o = at(k);
                let v = |p: &(f32, f32)| between(d, w, h, p.0 + nx * o, p.1 + ny * o);
                sign * run[..RUN].iter().map(v).sum::<f32>() / RUN as f32
            })
            .collect();
        // Centred between its sides, where it falls to half its peak (over two pixels): the top
        // of a wide scratch is flat, and its peak anywhere on it.
        let near = |k: usize| row[k - 2..=k + 2].iter().sum::<f32>();
        let top = (HALF..=HALF + 2 * OFF).max_by(|&a, &b| near(a).total_cmp(&near(b)))?;
        let film = |k: &usize| FILM.contains(&k.abs_diff(top));
        let beside = (top - HALF..=top + HALF).filter(film).map(|k| row[k]);
        let half = (near(top) / 5.0 + beside.sum::<f32>() / (2.0 * FILM.count() as f32)) / 2.0;
        let left = (top - HALF..top).rev().find(|&k| row[k] < half);
        let right = (top + 1..=top + HALF).find(|&k| row[k] < half);
        let top = match (left, right) {
            (Some(a), Some(b)) => ((a + b) / 2).clamp(HALF, HALF + 2 * OFF),
            _ => top,
        };
        for (m, v) in mean.iter_mut().zip(&row[top - HALF..]) {
            *m += v;
        }
        let film = |k: usize| FILM.contains(&k.abs_diff(top));
        let mut sums = [([0f32; 3], 0usize); 2];
        for k in (top - HALF..=top + HALF).filter(|&k| film(k) || k.abs_diff(top) <= 2) {
            let (sum, n) = &mut sums[usize::from(film(k))];
            for p in &run[..RUN] {
                let c = d.channels(p.0 + nx * at(k), p.1 + ny * at(k));
                sum.iter_mut().zip(c).for_each(|(s, c)| *s += c);
                *n += 1;
            }
        }
        for (color, (sum, n)) in color.iter_mut().zip(sums) {
            for (v, s) in color.iter_mut().zip(sum) {
                *v += s / n.max(1) as f32;
            }
        }
        runs += 1;
    }
    if runs < 4 {
        return None;
    }
    let mean = mean.map(|v| v / runs as f32);
    let side = |k: usize| (mean[k - 2] + mean[k - 1] + mean[k] + mean[k + 1] + mean[k + 2]) / 5.0;
    let contrast = mean[HALF] - (side(2) + side(2 * HALF - 2)) / 2.0;
    // Half pixels, so two steps apart is a pixel.
    let slope = mean
        .windows(3)
        .map(|p| (p[2] - p[0]).abs())
        .fold(1e-6, f32::max);
    // A channel at an end of the scan's range shows less of the contrast than the film has.
    let over: Vec<f32> = (0..3)
        .map(|c| color.map(|v| v[c] / runs as f32))
        .filter(|v| v.iter().all(|v| RANGE.contains(v)))
        .map(|[line, film]| sign * (line - film))
        .collect();
    let mean = over.iter().sum::<f32>() / over.len().max(1) as f32;
    let (lo, hi) = over
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    Some(Section {
        rise_px: contrast / slope / super::fine(dpi),
        tint: if over.len() < 2 {
            0.0
        } else {
            (hi - lo) / mean.max(1e-6)
        },
    })
}

/// `points` a pixel apart along their path, each the mean of those within some pixels.
fn smooth_path(points: &[(f32, f32)]) -> Vec<(f32, f32)> {
    const NEAR: usize = 9;
    let mut path: Vec<(f32, f32)> = Vec::new();
    let mut left = 0f32;
    for p in points.windows(2) {
        let (dx, dy) = (p[1].0 - p[0].0, p[1].1 - p[0].1);
        let len = dx.hypot(dy);
        while left < len {
            path.push((p[0].0 + dx * left / len, p[0].1 + dy * left / len));
            left += 1.0;
        }
        left -= len;
    }
    (0..path.len())
        .map(|i| {
            // As many each side, so an end is not pulled along the line.
            let r = NEAR.min(i).min(path.len() - 1 - i);
            let near = &path[i - r..=i + r];
            let n = near.len() as f32;
            let (x, y) = near.iter().fold((0.0, 0.0), |(x, y), p| (x + p.0, y + p.1));
            (x / n, y / n)
        })
        .collect()
}

/// Extends `line` (band coordinates, `w` x `h`; density times `sign`) past each end for as long
/// as the mean profile across its path, over [`FOLLOW_MM`] at a time, shows a peak of at least
/// half its contrast within two pixels of where it should be; up to two steps without one are
/// bridged. The steps' density averages texture that crosses the line out, where the search's
/// short segments break.
fn follow(d: Dens, sign: f32, (w, h): (usize, usize), g: &Geometry, line: &mut Line) {
    let px_mm = (g.px_per_um * 1000.0) as f32;
    let reach = (g.max_width / 2.0).ceil() as i32 + 1;
    let side = (g.r * g.f) as i32 + 2;
    let q = reach + side;
    let step = ((FOLLOW_MM * px_mm / 2.0).round() as i32).max(2);
    let window = 2 * step;
    let need = 0.5 * line.contrast;
    let inside =
        |x: f32, y: f32| x >= 0.0 && y >= 0.0 && x <= (w - 2) as f32 && y <= (h - 2) as f32;
    let mut added = 0usize;
    for end in 0..2 {
        // The path from the far end to this one, and what is found beyond.
        let mut path: Vec<(f32, f32)> = if end == 0 {
            line.points.iter().rev().copied().collect()
        } else {
            line.points.clone()
        };
        let start = path.len();
        let (mut kept, mut misses) = (start, 0);
        loop {
            let tip = path[path.len() - 1];
            let Some(&back) = path
                .iter()
                .rev()
                .find(|p| (p.0 - tip.0).hypot(p.1 - tip.1) >= px_mm)
                .or(path.first())
            else {
                break;
            };
            let len = (tip.0 - back.0).hypot(tip.1 - back.1);
            if len < 1.0 {
                break;
            }
            let (ux, uy) = ((tip.0 - back.0) / len, (tip.1 - back.1) / len);
            let (nx, ny) = (-uy, ux);
            let far = (tip.0 + ux * window as f32, tip.1 + uy * window as f32);
            if [-1.0, 1.0].iter().any(|s| {
                let o = s * q as f32;
                !inside(far.0 + nx * o, far.1 + ny * o) || !inside(tip.0 + nx * o, tip.1 + ny * o)
            }) {
                break;
            }
            let prof: Vec<f32> = (-q..=q)
                .map(|o| {
                    (1..=window)
                        .map(|a| {
                            let (a, o) = (a as f32, o as f32);
                            between(d, w, h, tip.0 + ux * a + nx * o, tip.1 + uy * a + ny * o)
                        })
                        .sum::<f32>()
                        * sign
                        / window as f32
                })
                .collect();
            let at = |o: i32| prof[(o + q) as usize];
            let best = (-2..=2)
                .max_by(|&a, &b| {
                    let s = |o: i32| at(o - 1) + at(o) + at(o + 1);
                    s(a).total_cmp(&s(b))
                })
                .unwrap_or(0);
            let mean = |r: std::ops::RangeInclusive<i32>| {
                let n = r.clone().count().max(1) as f32;
                r.map(at).sum::<f32>() / n
            };
            let (l, r) = (
                mean((best - reach - side + 2).max(-q)..=best - reach),
                mean(best + reach..=(best + reach + side - 2).min(q)),
            );
            let c = at(best) - (l + r) / 2.0;
            let hit = c >= need && (l - r).abs() <= c;
            // On one step along the line, halfway to the peak's offset.
            let shift = best as f32 / 2.0;
            for a in 1..=step {
                let t = a as f32 / step as f32;
                let (a, o) = (a as f32, shift * t);
                path.push((tip.0 + ux * a + nx * o, tip.1 + uy * a + ny * o));
            }
            if hit {
                kept = path.len();
                misses = 0;
            } else {
                misses += 1;
                if misses > 2 {
                    break;
                }
            }
        }
        path.truncate(kept);
        added += kept - start;
        if end == 0 {
            path.reverse();
        }
        line.points = path;
    }
    line.length_mm += added as f32 / px_mm;
}

/// The density at `(x, y)` between pixels (bilinear), clamped to the band (`w` x `h`).
fn between(d: Dens, w: usize, h: usize, x: f32, y: f32) -> f32 {
    let (x, y) = (x.clamp(0.0, (w - 2) as f32), y.clamp(0.0, (h - 2) as f32));
    let (xi, yi) = (x as usize, y as usize);
    let (fx, fy) = (x - xi as f32, y - yi as f32);
    let i = yi * w + xi;
    (d.at(i) * (1.0 - fx) + d.at(i + 1) * fx) * (1.0 - fy)
        + (d.at(i + w) * (1.0 - fx) + d.at(i + w + 1) * fx) * fy
}

/// Whether `line` (band coordinates, `w` x `h`) shows again on the straight path past its end
/// `order[0]` (`order` runs from that end back along the line): between [`BEYOND_MM`] and
/// [`CONTINUE_MM`] past it, the mean profile across the path over [`FOLLOW_MM`] at a time has a
/// peak of the line's sign, at least half its contrast, near the path and with the same film on
/// both sides. The path's direction comes from the line's last two millimetres, and the peak may
/// lie further off it the further out it is.
fn continues(
    d: Dens,
    (w, h): (usize, usize),
    g: &Geometry,
    line: &Line,
    order: &[(f32, f32)],
    t: f32,
) -> End {
    let px_mm = (g.px_per_um * 1000.0) as f32;
    let sign = if line.light { -1.0 } else { 1.0 };
    let tip = order[0];
    let back = order
        .iter()
        .copied()
        .find(|p| (p.0 - tip.0).hypot(p.1 - tip.1) >= 2.0 * px_mm)
        .unwrap_or(order[order.len() - 1]);
    let len = (tip.0 - back.0).hypot(tip.1 - back.1);
    if len < 0.5 * px_mm {
        return End::Free;
    }
    let (ux, uy) = ((tip.0 - back.0) / len, (tip.1 - back.1) / len);
    let (nx, ny) = (-uy, ux);
    let reach = (g.max_width / 2.0).ceil() as i32 + 1;
    let side = (g.r * g.f) as i32 + 2;
    let window = ((FOLLOW_MM * px_mm).round() as i32).max(4);
    let inside =
        |x: f32, y: f32| x >= 0.0 && y >= 0.0 && x <= (w - 2) as f32 && y <= (h - 2) as f32;
    let mut a0 = (BEYOND_MM * px_mm).round() as i32;
    let last = (CONTINUE_MM * px_mm).round() as i32;
    while a0 + window <= last {
        // About a pixel of drift per two millimetres of direction, each way, beyond two pixels.
        let tol = 2 + ((a0 + window) as f32 / len).ceil() as i32;
        let q = tol + reach + side;
        let ends_in = |a: i32| {
            [-1.0, 1.0].iter().all(|s| {
                let o = s * q as f32;
                let a = a as f32;
                inside(tip.0 + ux * a + nx * o, tip.1 + uy * a + ny * o)
            })
        };
        if !ends_in(a0) || !ends_in(a0 + window) {
            return End::Unknown;
        }
        let prof: Vec<f32> = (-q..=q)
            .map(|o| {
                (a0..a0 + window)
                    .map(|a| {
                        let (a, o) = (a as f32, o as f32);
                        between(d, w, h, tip.0 + ux * a + nx * o, tip.1 + uy * a + ny * o)
                    })
                    .sum::<f32>()
                    * sign
                    / window as f32
            })
            .collect();
        let at = |o: i32| prof[(o + q) as usize];
        let best = (-tol..=tol)
            .max_by(|&a, &b| {
                let s = |o: i32| at(o - 1) + at(o) + at(o + 1);
                s(a).total_cmp(&s(b))
            })
            .unwrap_or(0);
        let mean = |r: std::ops::RangeInclusive<i32>| {
            let n = r.clone().count().max(1) as f32;
            r.map(at).sum::<f32>() / n
        };
        let (l, r) = (
            mean((best - reach - side + 2).max(-q)..=best - reach),
            mean(best + reach..=(best + reach + side - 2).min(q)),
        );
        let c = at(best) - (l + r) / 2.0;
        if c >= (0.3 * line.contrast).max(super::min_excess(t)) && (l - r).abs() <= c {
            return End::Held;
        }
        a0 += window / 2;
    }
    End::Free
}

/// How each end of `line` (its points from [`profile`], in band rows from scan row `c0`; the
/// band `w` x `h`, the scan `scan_h` rows) meets the film beyond it ([`End`]): the film within
/// [`BEYOND_MM`] past it, across the width of the line's profile, against the film beside its
/// last half millimetre.
fn ends(
    d: Dens,
    (w, h): (usize, usize),
    (c0, scan_h): (usize, usize),
    g: &Geometry,
    line: &Line,
    film: &Film,
    t: f32,
) -> [End; 2] {
    let px_mm = (g.px_per_um * 1000.0) as f32;
    let reach = (g.max_width / 2.0).ceil() + 1.0;
    let side = (g.r * g.f) as f32 + 2.0;
    let beyond = (BEYOND_MM * px_mm).round() as i32;
    let border = BORDER_MM * px_mm;
    let pts = &line.points;
    let off_scan = |x: f32, y: f32| {
        let y = y + c0 as f32;
        x < border || y < border || x > w as f32 - 1.0 - border || y > scan_h as f32 - 1.0 - border
    };
    let off_band = |y: f32| y < 0.0 || y > (h - 2) as f32;
    let one = |order: &mut dyn Iterator<Item = (f32, f32)>| -> End {
        let order: Vec<(f32, f32)> = order.collect();
        let tip = order[0];
        let back = order
            .iter()
            .copied()
            .find(|p| (p.0 - tip.0).hypot(p.1 - tip.1) >= 0.5 * px_mm)
            .unwrap_or(order[order.len() - 1]);
        let len = (tip.0 - back.0).hypot(tip.1 - back.1);
        if len < 1.0 {
            return End::Unknown;
        }
        let (ux, uy) = ((tip.0 - back.0) / len, (tip.1 - back.1) / len);
        let (nx, ny) = (-uy, ux);
        let scan_y = tip.1 + c0 as f32;
        if film.beyond(tip.0, scan_y) {
            return End::Free;
        }
        let far = tip.0 + ux * beyond as f32;
        let far_y = tip.1 + uy * beyond as f32;
        if film.scratch_on_edge(tip.0, scan_y)
            || off_scan(tip.0, tip.1)
            || [-1.0, 1.0].iter().any(|s| {
                off_scan(
                    far + nx * s * (reach + side),
                    far_y + ny * s * (reach + side),
                )
            })
        {
            return End::Held;
        }
        if [-1.0, 1.0].iter().any(|s| {
            off_band(far_y + ny * s * (reach + side)) || off_band(tip.1 + ny * s * (reach + side))
        }) {
            return End::Unknown;
        }
        // The film beside the line's last half millimetre.
        let (mut sum, mut n) = (0f32, 0usize);
        for p in order
            .iter()
            .take_while(|p| (p.0 - tip.0).hypot(p.1 - tip.1) < 0.5 * px_mm)
        {
            for s in [-1.0, 1.0] {
                let mut o = reach;
                while o <= reach + side {
                    sum += between(d, w, h, p.0 + nx * s * o, p.1 + ny * s * o);
                    n += 1;
                    o += 1.0;
                }
            }
        }
        let base = sum / n.max(1) as f32;
        // The film beyond, in four stretches: the most it differs.
        let q = (reach + side) as i32;
        let step = (beyond / 4).max(1);
        let change = (0..4)
            .map(|k| {
                let (mut sum, mut n) = (0f32, 0usize);
                for a in 2 + k * step..2 + (k + 1) * step {
                    for o in -q..=q {
                        let (a, o) = (a as f32, o as f32);
                        sum += between(d, w, h, tip.0 + ux * a + nx * o, tip.1 + uy * a + ny * o);
                        n += 1;
                    }
                }
                (sum / n.max(1) as f32 - base).abs()
            })
            .fold(0f32, f32::max);
        // A wire goes on past what stopped the search (an insulator, a crossing wire, the edge of
        // a roof it passes in front of); a scratch that ends is gone.
        if change > line.contrast {
            End::Held
        } else {
            continues(d, (w, h), g, line, &order, t)
        }
    };
    if pts.len() < 2 {
        return [End::Unknown; 2];
    }
    [
        one(&mut pts.iter().copied()),
        one(&mut pts.iter().rev().copied()),
    ]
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

/// [`strongest`] over the shallow slopes of `d`, on the worker pool: in strips of columns, and the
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
    let groups = (3 * flexdrum_pool::threads()).div_ceil(strips).clamp(1, n);
    let tasks = strips * groups;
    let rg = ridge_rows(d, w, h, g.r, clamp);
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
    flexdrum_pool::map(0..tasks, |task| {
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
        let img = render(&dd, w, h, &mut rng);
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

    /// A negative from its density `dd` (`w` x `h`): coarse grain (0.04 D a pixel), shared by
    /// the channels like silver, through the scanner's lens (a 3 x 3 binomial blur).
    fn render(dd: &[f64], w: usize, h: usize, rng: &mut Rng) -> Image {
        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let base = 9000.0 - 2000.0 * y as f64 / h as f64;
                let light = base * 10f64.powf(-dd[y * w + x]);
                let g = 1.0 + 0.09 * rng.normal();
                let i = (y * w + x) * 3;
                for (c, k) in [1.0, 0.85, 0.7].into_iter().enumerate() {
                    img.data[i + c] = (light * g * k).clamp(0.0, 16383.0) as u16;
                }
            }
        }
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
        img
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

    /// What the #181 fixture holds: centre lines by kind.
    struct FollowUps {
        img: Image,
        /// Scratches that must be marked: a light one (an emulsion scratch, less dense than the
        /// film) across plain sky, and a dense one across fine ripples.
        light: Vec<(usize, usize)>,
        ripples: Vec<(usize, usize)>,
        /// Picture that must not be: a cable across the sky from border to border, a cable
        /// from the border to a pole, and a dark wire (less dense on the negative).
        cable: Vec<(usize, usize)>,
        pole_cable: Vec<(usize, usize)>,
        wire: Vec<(usize, usize)>,
        /// Row from which the ripples fill the scan.
        ripple_top: usize,
    }

    /// A 1800 x 1500 px negative at 3200 dpi like [`fixture`]'s. Plain sky above, with two
    /// dense cables (0.1 D, 2.4 px at half height) alone on it, one held by the scan's borders
    /// and one by a pole, and a dark wire (0.12 D less dense) from border to border; a light
    /// scratch (0.08 D less dense, 3 px) crosses the sky diagonally and ends in it. Below, fine
    /// ripples: dense streaks (0.06 to 0.12 D) at about 15 degrees every 3 to 6 rows, as dense as the scratch,
    /// crossed by a dense scratch (0.08 D).
    fn follow_ups() -> FollowUps {
        let (w, h) = (1800usize, 1500usize);
        let ripple_top = 960usize;
        let mut rng = Rng::new(29);
        let gauss = |d: f64, s: f64| (-d * d / (2.0 * s * s)).exp();
        let cable = ((0.0, 120.0), (1799.0, 200.0));
        let pole = (1300.0, 1330.0, 380.0, 560.0);
        let pole_cable = ((0.0, 470.0), (1300.0, 500.0));
        let wire = ((0.0, 650.0), (1799.0, 620.0));
        let light = ((250.0, 260.0), (1050.0, 400.0));
        let scratch = ((300.0, 700.0), (1300.0, 1480.0));
        let mut dd = vec![0f64; w * h];
        // Fine ripples at about 15 degrees, stamped: dense streaks 20 to 80 px long, a new one
        // every 3 to 6 rows.
        let mut y0 = ripple_top as f64;
        while y0 < h as f64 {
            let mut x0 = -40.0 * rng.next();
            while x0 < w as f64 {
                let len = 20.0 + 60.0 * rng.next();
                let (cx, cy) = (x0 + len / 2.0, y0 + 2.0 * (rng.next() - 0.5));
                let (tilt, s, d) = (
                    -0.27 + (rng.next() - 0.5) * 0.15,
                    0.8 + 0.7 * rng.next(),
                    0.06 + 0.06 * rng.next(),
                );
                let (xa, xb) = ((cx - len).max(0.0) as usize, ((cx + len) as usize).min(w));
                let (ya, yb) = (
                    (cy - 0.3 * len - 8.0).max(ripple_top as f64) as usize,
                    ((cy + 0.3 * len + 8.0) as usize).min(h),
                );
                for y in ya..yb {
                    for x in xa..xb {
                        let (dx, dy) = (x as f64 - cx, y as f64 - cy - tilt * (x as f64 - cx));
                        dd[y * w + x] += d * gauss(dy, s) * gauss(dx, len / 2.0);
                    }
                }
                x0 += len * (0.6 + 0.6 * rng.next());
            }
            y0 += 3.0 + 3.0 * rng.next();
        }
        for y in 0..h {
            for x in 0..w {
                let p = (x as f64, y as f64);
                let mut v = dd[y * w + x];
                v += 0.1 * gauss(to_segment(p, cable.0, cable.1), 1.0);
                v += 0.1 * gauss(to_segment(p, pole_cable.0, pole_cable.1), 1.0);
                if (pole.0..pole.1).contains(&p.0) && (pole.2..pole.3).contains(&p.1) {
                    v += 0.35;
                }
                v -= 0.12 * gauss(to_segment(p, wire.0, wire.1), 1.0);
                // The scratches lie on the film, over everything.
                v -= 0.08 * gauss(to_segment(p, light.0, light.1), 1.3);
                v += 0.08 * gauss(to_segment(p, scratch.0, scratch.1), 1.3);
                dd[y * w + x] = v;
            }
        }
        FollowUps {
            img: render(&dd, w, h, &mut rng),
            light: along(light.0, light.1),
            ripples: along(scratch.0, scratch.1),
            cable: along(cable.0, cable.1),
            pole_cable: along(pole_cable.0, (pole_cable.1.0 - 1.0, pole_cable.1.1)),
            wire: along(wire.0, wire.1),
            ripple_top,
        }
    }

    /// #181: a light scratch and a scratch through ripples are marked; cables alone on plain film
    /// and a dark wire, each held at both ends, are not.
    #[test]
    fn light_scratches_and_scratches_through_ripples_are_marked_and_cables_are_not() {
        let f = follow_ups();
        let (w, h) = (f.img.width, f.img.height);
        let m = detect(&f.img, 3200.0, 0.5);
        for l in super::super::lines(&f.img, 3200.0, 0.5) {
            let (a, b) = (l.points[0], l.points[l.points.len() - 1]);
            println!(
                "({:.0}, {:.0}) to ({:.0}, {:.0}) light {} {:.1} mm str {:.2} c {:.3} asym {:.2} w {:.0} sig {:.0} even {:.2} clut {:.2} ends {:?} edge {} kept {}",
                a.0,
                a.1,
                b.0,
                b.1,
                l.light,
                l.length_mm,
                l.straightness,
                l.contrast,
                l.asymmetry,
                l.width_px,
                l.significance,
                l.evenness,
                l.clutter,
                l.ends,
                l.on_edge,
                l.kept
            );
        }
        let marked = |x: usize, y: usize, r: usize| {
            (y.saturating_sub(r)..(y + r + 1).min(h)).any(|yy| {
                (x.saturating_sub(r)..(x + r + 1).min(w)).any(|xx| m.get(xx, yy) == state::SCRATCH)
            })
        };
        let scratches: Vec<_> = f.light.iter().chain(&f.ripples).copied().collect();
        let crossing = |x: usize, y: usize| {
            scratches
                .iter()
                .any(|&(sx, sy)| sx.abs_diff(x) <= 10 && sy.abs_diff(y) <= 10)
        };
        let cover = |pts: &[(usize, usize)]| {
            pts.iter().filter(|&&(x, y)| marked(x, y, 1)).count() as f64 / pts.len() as f64
        };
        let near = |pts: &[(usize, usize)]| {
            pts.iter()
                .filter(|&&(x, y)| !crossing(x, y) && marked(x, y, 6))
                .count()
        };
        let texture = (f.ripple_top..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .filter(|&(x, y)| m.get(x, y) == state::SCRATCH && !crossing(x, y))
            .count();
        let (light, ripples) = (cover(&f.light), cover(&f.ripples));
        let (cable, pole, wire) = (near(&f.cable), near(&f.pole_cable), near(&f.wire));
        println!(
            "light {light:.2}, through ripples {ripples:.2}; near cable {cable}, pole cable {pole}, wire {wire}; {texture} px in ripples"
        );
        assert!(light >= 0.85, "light scratch {light:.2} marked");
        assert!(
            ripples >= 0.85,
            "scratch through ripples {ripples:.2} marked"
        );
        assert_eq!((cable, pole, wire), (0, 0, 0));
        assert_eq!(texture, 0);
    }

    /// Dark wires on a negative (lighter than the film), as a photo of overhead power lines
    /// shows them: one that goes on past a small insulator as a thinner, fainter wire, and one
    /// that passes in front of a roof (much denser film) and on into the sky. The search loses
    /// the first at the insulator, where the wire grows too faint for it, so that piece looks
    /// like a line that ends in plain sky. Neither is marked. A light scratch that ends in the
    /// sky beside them still is.
    #[test]
    fn wires_through_insulators_and_across_roofs_are_not_marked() {
        let (w, h) = (1800usize, 1500usize);
        let mut rng = Rng::new(41);
        let gauss = |d: f64, s: f64| (-d * d / (2.0 * s * s)).exp();
        let insulated = ((0.0, 250.0), (1799.0, 330.0));
        let insulator = (900.0, 290.0, 6.0, 4.0);
        let roof = (700.0, 1250.0, 760.0, 1500.0);
        let crossing = ((0.0, 820.0), (1799.0, 1060.0));
        let scratch = ((300.0, 520.0), (1150.0, 620.0));
        let mut dd = vec![0f64; w * h];
        for y in 0..h {
            for x in 0..w {
                let p = (x as f64, y as f64);
                let mut v = 0.0;
                if (roof.0..roof.1).contains(&p.0) && (roof.2..roof.3).contains(&p.1) {
                    v += 0.5;
                }
                // Each wire hides what is behind it. Past the insulator the wire is thinner.
                for (a, b) in [insulated, crossing] {
                    let thin = a == insulated.0 && p.0 > insulator.0;
                    let k = gauss(to_segment(p, a, b), 1.0) * if thin { 0.45 } else { 1.0 };
                    v = v * (1.0 - k) - 0.12 * k;
                }
                // The insulator, a dense bead on the wire, over it.
                let (ix, iy, half_len, half_w) = insulator;
                if (p.0 - ix).abs() < half_len && (p.1 - iy).abs() < half_w {
                    v = 0.25;
                }
                v -= 0.08 * gauss(to_segment(p, scratch.0, scratch.1), 1.3);
                dd[y * w + x] = v;
            }
        }
        let img = render(&dd, w, h, &mut rng);
        let m = detect(&img, 3200.0, 0.5);
        for l in super::super::lines(&img, 3200.0, 0.5) {
            let (a, b) = (l.points[0], l.points[l.points.len() - 1]);
            println!(
                "({:.0}, {:.0}) to ({:.0}, {:.0}) light {} {:.1} mm c {:.3} ends {:?} kept {}",
                a.0, a.1, b.0, b.1, l.light, l.length_mm, l.contrast, l.ends, l.kept
            );
        }
        let marked = |x: usize, y: usize, r: usize| {
            (y.saturating_sub(r)..(y + r + 1).min(h)).any(|yy| {
                (x.saturating_sub(r)..(x + r + 1).min(w)).any(|xx| m.get(xx, yy) == state::SCRATCH)
            })
        };
        let near = |pts: &[(usize, usize)]| pts.iter().filter(|&&(x, y)| marked(x, y, 6)).count();
        let ours = along(scratch.0, scratch.1);
        let cover =
            ours.iter().filter(|&&(x, y)| marked(x, y, 1)).count() as f64 / ours.len() as f64;
        let (a, b) = (
            near(&along(insulated.0, insulated.1)),
            near(&along(crossing.0, crossing.1)),
        );
        println!("insulated wire {a} px, wire across the roof {b} px, scratch {cover:.2}");
        assert_eq!((a, b), (0, 0));
        assert!(cover >= 0.85, "light scratch {cover:.2} marked");
    }

    /// #219: lines of a picture that end in plain film, as a stage shows them: a stand (wide,
    /// blurred by the camera's lens), a cable colored by its light, a truss with a corner, and a
    /// seam from the scan's border that goes on past a person who stands before it.
    /// None is marked; scratches and hairs of the truss's width that end in plain film are.
    #[test]
    fn stands_cables_and_trusses_that_end_in_plain_film_are_not_marked() {
        let (w, h) = (2500usize, 1500usize);
        let mut rng = Rng::new(53);
        let gauss = |d: f64, s: f64| (-d * d / (2.0 * s * s)).exp();
        let stand = ((300.0, 300.0), (330.0, 900.0));
        let cable = ((500.0, 300.0), (560.0, 850.0));
        let truss = [
            ((800.0, 150.0), (820.0, 700.0)),
            ((835.0, 745.0), (1160.0, 1499.0)),
        ];
        let seam = [
            ((1180.0, 0.0), (1206.0, 520.0)),
            ((1218.0, 760.0), (1242.0, 1240.0)),
        ];
        let scratch = ((1350.0, 300.0), (1650.0, 1000.0));
        // Sharp and gray, with a free end each: a kinked hair, and a scratch past an object.
        let kinked = [
            ((1800.0, 200.0), (1820.0, 700.0)),
            ((1835.0, 745.0), (2060.0, 1250.0)),
        ];
        let past = [
            ((2280.0, 0.0), (2306.0, 520.0)),
            ((2318.0, 760.0), (2342.0, 1240.0)),
        ];
        let wide = ((2100.0, 200.0), (2150.0, 900.0));
        let mut dd = vec![0f64; w * h];
        let mut tint = vec![0f64; w * h];
        for y in 0..h {
            for x in 0..w {
                let p = (x as f64, y as f64);
                let on = |(a, b): ((f64, f64), (f64, f64)), s: f64| gauss(to_segment(p, a, b), s);
                let i = y * w + x;
                let d = to_segment(p, stand.0, stand.1);
                dd[i] += 0.25 / (1.0 + ((d - 4.5) / 1.7).exp());
                tint[i] = 0.12 * on(cable, 1.6);
                tint[i] += seam.iter().map(|&t| 0.12 * on(t, 1.8)).fold(0.0, f64::max);
                let sharp = kinked.iter().chain(&past);
                dd[i] += sharp.map(|&t| 0.12 * on(t, 1.8)).fold(0.0, f64::max);
                let d = to_segment(p, wide.0, wide.1);
                dd[i] += 0.12 / (1.0 + ((d - 4.0) / 0.5).exp());
                dd[i] += truss.iter().map(|&t| 0.12 * on(t, 1.8)).fold(0.0, f64::max);
                dd[i] += 0.12 * on(scratch, 1.8);
                // The person before the seam, and the object.
                let object = (1170..1250).contains(&x) || (2270..2350).contains(&x);
                if object && (520..760).contains(&y) {
                    dd[i] = 0.5;
                }
            }
        }
        let mut img = render(&dd, w, h, &mut rng);
        // The cable and the seam: most in blue, least in red.
        for (i, t) in tint.iter().enumerate().filter(|(_, t)| **t > 1e-4) {
            for (c, k) in [0.7, 1.0, 1.3].into_iter().enumerate() {
                let v = &mut img.data[i * 3 + c];
                *v = (f64::from(*v) * 10f64.powf(-t * k)) as u16;
            }
        }
        for l in super::super::lines(&img, 3200.0, 0.5) {
            println!(
                "{:?} to {:?} ends {:?} {:?} kept {}",
                l.points[0],
                l.points[l.points.len() - 1],
                l.ends,
                l.section,
                l.kept
            );
        }
        let m = detect(&img, 3200.0, 0.5);
        let marked = |(a, b): ((f64, f64), (f64, f64)), r: usize| {
            let pts = along(a, b);
            let on = |&&(x, y): &&(usize, usize)| {
                (y.saturating_sub(r)..(y + r + 1).min(h)).any(|yy| {
                    (x.saturating_sub(r)..(x + r + 1).min(w))
                        .any(|xx| m.get(xx, yy) == state::SCRATCH)
                })
            };
            pts.iter().filter(on).count() as f64 / pts.len() as f64
        };
        for (name, line) in [
            ("stand", stand),
            ("cable", cable),
            ("truss", truss[0]),
            ("truss", truss[1]),
            ("seam", seam[0]),
            ("seam", seam[1]),
        ] {
            assert_eq!(marked(line, 6), 0.0, "{name}");
        }
        for (name, line) in [
            ("scratch", scratch),
            ("hair", kinked[0]),
            ("hair", kinked[1]),
            ("scratch past an object", past[1]),
            ("wide scratch", wide),
        ] {
            let found = marked(line, 1);
            assert!(found >= 0.85, "{name} {found:.2} marked");
        }
    }
}
