//! Brush edits on top of a detected dust mask: strokes that mark pixels the detector missed or
//! clear marks it got wrong. Stored in a setting (`develop::DUST_EDITS_KEY`, Flexdrum's own key,
//! dropped from the FlexColor flavor) in the pixel coordinates of the stored scan, film
//! orientation, so one set of edits applies to the view, the stored preview and the full-size
//! export alike: each rasterizes the strokes at its own size.
//!
//! Rejections are strokes too: they clear whole detected spots, not pixels, so a rejection
//! holds whatever the level makes of the spot it touches.

use std::collections::HashSet;

use crate::repair::{Marks, Mask, state};

/// What a stroke does to the pixels it covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Marks them [`state::BRUSH`].
    Add,
    /// Clears their marks.
    Remove,
    /// Rejects every detected spot it touches, whole: the spot shows as rejected
    /// ([`state::REJECTED`]) and is not repaired.
    Reject,
    /// Restores every rejected spot it touches, whole.
    Restore,
}

impl Mode {
    /// The brush's mode: [`Mode::Add`] or [`Mode::Remove`].
    pub fn brush(add: bool) -> Mode {
        if add { Mode::Add } else { Mode::Remove }
    }

    fn name(self) -> &'static str {
        match self {
            Mode::Add => "Add",
            Mode::Remove => "Remove",
            Mode::Reject => "Reject",
            Mode::Restore => "Restore",
        }
    }
}

/// One brush stroke: a disk of `radius` dragged through `points`.
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub mode: Mode,
    /// Brush radius in scan pixels.
    pub radius: f32,
    /// The path in scan pixels (x across a row, y down the rows), film orientation.
    pub points: Vec<(f32, f32)>,
}

/// The brush strokes of a scan, applied in order on top of the detected mask.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DustEdits {
    /// Size of the scan the strokes' coordinates refer to.
    pub width: usize,
    pub height: usize,
    pub strokes: Vec<Stroke>,
}

impl DustEdits {
    pub fn new(width: usize, height: usize) -> DustEdits {
        DustEdits {
            width,
            height,
            strokes: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.strokes.is_empty()
    }

    /// Applies the strokes to `mask`, a mask of the whole scan at any size, in order (see
    /// [`Mode`]). A pixel is covered when its center lies within the brush; a brush finer than a
    /// pixel still covers the pixels it passes over.
    pub fn apply(&self, mask: &mut Mask) {
        let size = (mask.width, mask.height);
        for s in self.scaled(size) {
            let changes = s.changes(size, |i| mask.data[i]);
            for (i, to) in changes {
                mask.data[i] = to;
            }
        }
    }

    /// [`DustEdits::apply`] on [`Marks`].
    pub fn apply_marks(&self, marks: &mut Marks) {
        let size = (marks.width, marks.height);
        let mut pending = Vec::new();
        for s in self.scaled(size) {
            if s.spots() {
                // A spot is found on the marks as earlier strokes left them.
                marks.set(std::mem::take(&mut pending));
                let changes = s.changes(size, |i| marks.state(i));
                marks.set(changes);
            } else {
                pending.extend(s.changes(size, |_| state::CLEAN));
            }
        }
        marks.set(pending);
    }

    /// The strokes in the pixels of a mask of `size`, the radius at least a pixel's half
    /// diagonal; none when either size is empty.
    fn scaled(&self, size: (usize, usize)) -> Vec<Stroke> {
        if self.width == 0 || self.height == 0 || size.0 == 0 || size.1 == 0 {
            return Vec::new();
        }
        let sx = size.0 as f32 / self.width as f32;
        let sy = size.1 as f32 / self.height as f32;
        self.strokes
            .iter()
            .map(|s| Stroke {
                mode: s.mode,
                radius: (s.radius * (sx + sy) / 2.0).max(std::f32::consts::FRAC_1_SQRT_2),
                points: s.points.iter().map(|&(x, y)| (x * sx, y * sy)).collect(),
            })
            .collect()
    }

    /// The edits as stored in a setting.
    pub fn to_plist(&self) -> plist::Value {
        let strokes = self
            .strokes
            .iter()
            .map(|s| {
                let mut d = plist::Dictionary::new();
                d.insert("Mode".into(), plist::Value::String(s.mode.name().into()));
                d.insert("Radius".into(), plist::Value::Real(f64::from(s.radius)));
                let data = s
                    .points
                    .iter()
                    .flat_map(|&(x, y)| [x.to_le_bytes(), y.to_le_bytes()])
                    .flatten()
                    .collect();
                d.insert("Points".into(), plist::Value::Data(data));
                plist::Value::Dictionary(d)
            })
            .collect();
        let mut d = plist::Dictionary::new();
        d.insert(
            "Width".into(),
            plist::Value::Integer((self.width as u64).into()),
        );
        d.insert(
            "Height".into(),
            plist::Value::Integer((self.height as u64).into()),
        );
        d.insert("Strokes".into(), plist::Value::Array(strokes));
        plist::Value::Dictionary(d)
    }

    /// The edits stored in a setting; None when the value is not edits.
    pub fn from_plist(v: &plist::Value) -> Option<DustEdits> {
        let d = v.as_dictionary()?;
        let size = |k: &str| usize::try_from(d.get(k)?.as_unsigned_integer()?).ok();
        let strokes = d
            .get("Strokes")?
            .as_array()?
            .iter()
            .map(|s| {
                let s = s.as_dictionary()?;
                let mode = match s.get("Mode")?.as_string()? {
                    "Add" => Mode::Add,
                    "Remove" => Mode::Remove,
                    "Reject" => Mode::Reject,
                    "Restore" => Mode::Restore,
                    _ => return None,
                };
                let bytes = s.get("Points")?.as_data()?;
                let f: Vec<f32> = bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_le_bytes(*b))
                    .collect();
                Some(Stroke {
                    mode,
                    radius: s.get("Radius")?.as_real()? as f32,
                    points: f.as_chunks::<2>().0.iter().map(|p| (p[0], p[1])).collect(),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(DustEdits {
            width: size("Width")?,
            height: size("Height")?,
            strokes,
        })
    }
}

impl Stroke {
    /// Whether the stroke acts on whole spots rather than pixels.
    fn spots(&self) -> bool {
        matches!(self.mode, Mode::Reject | Mode::Restore)
    }

    /// Calls `set(x, y)` for each pixel the stroke (in the mask's pixels) covers on a mask of
    /// `size`.
    fn cover(&self, size: (usize, usize), mut set: impl FnMut(usize, usize)) {
        let pts = &self.points;
        let segments = pts.windows(2).map(|w| (w[0], w[1]));
        let single = (pts.len() == 1).then(|| (pts[0], pts[0]));
        for (a, b) in segments.chain(single) {
            stamp(size, a, b, self.radius, &mut set);
        }
    }

    /// The pixels the stroke (in the mask's pixels) changes on a mask of `size` whose pixel `i`
    /// (in raster order) has state `get(i)`, each with its new state, in order.
    fn changes(&self, size: (usize, usize), get: impl Fn(usize) -> u8) -> Vec<(usize, u8)> {
        let w = size.0;
        let mut covered = Vec::new();
        self.cover(size, |x, y| covered.push(y * w + x));
        // Rejecting sets the flag on a detected spot, restoring clears it on a rejected one.
        let (takes, flag): (fn(u8) -> bool, bool) = match self.mode {
            Mode::Add => return covered.into_iter().map(|i| (i, state::BRUSH)).collect(),
            Mode::Remove => return covered.into_iter().map(|i| (i, state::CLEAN)).collect(),
            Mode::Reject => (state::detected, true),
            Mode::Restore => (state::rejected, false),
        };
        spots(size, covered, |i| takes(get(i)))
            .into_iter()
            .map(|i| {
                let s = get(i) & !state::REJECTED;
                (i, if flag { s | state::REJECTED } else { s })
            })
            .collect()
    }
}

/// The detected spots of `mask` (8-connected detected pixels) and the rejected ones.
pub fn count_spots(mask: &Mask) -> (usize, usize) {
    let mut at = Vec::new();
    // Marks are sparse: skip clean words of 8 pixels at a time.
    for (n, word) in mask.data.chunks(8).enumerate() {
        if word.iter().any(|&v| v != state::CLEAN) {
            at.extend((0..word.len()).map(|k| n * 8 + k));
        }
    }
    at.retain(|&i| mask.data[i] != state::CLEAN);
    let states: Vec<u8> = at.iter().map(|&i| mask.data[i]).collect();
    count_marked((mask.width, mask.height), &at, &states)
}

/// [`count_spots`] of the marks of a mask of `size` given as its marked pixels `at` (in raster
/// order) and their `states`: spots are counted where the marks were found, as a click rejects
/// them, not on a smaller copy of the mask, where nearby spots share a pixel (#447).
pub fn count_marked(size: (usize, usize), at: &[usize], states: &[u8]) -> (usize, usize) {
    let (w, h) = size;
    let index = |i: usize| at.binary_search(&i).ok();
    let mut seen = vec![false; at.len()];
    let (mut live, mut rejected) = (0, 0);
    let mut todo = Vec::new();
    for (k, &s) in states.iter().enumerate() {
        if seen[k] {
            continue;
        }
        let class: fn(u8) -> bool = if state::detected(s) {
            live += 1;
            state::detected
        } else if state::rejected(s) {
            rejected += 1;
            state::rejected
        } else {
            continue;
        };
        seen[k] = true;
        todo.push(k);
        while let Some(j) = todo.pop() {
            let (x, y) = (at[j] % w, at[j] / w);
            for ny in y.saturating_sub(1)..(y + 2).min(h) {
                for nx in x.saturating_sub(1)..(x + 2).min(w) {
                    if let Some(q) = index(ny * w + nx)
                        && !seen[q]
                        && class(states[q])
                    {
                        seen[q] = true;
                        todo.push(q);
                    }
                }
            }
        }
    }
    (live, rejected)
}

/// The pixel of a spot (detected or rejected) of `mask` nearest `at` (in the mask's pixels,
/// x across), within `r` pixels of it, and whether its spot is rejected.
pub fn spot_near(mask: &Mask, at: (f32, f32), r: f32) -> Option<((usize, usize), bool)> {
    let (w, h) = (mask.width as f32, mask.height as f32);
    let x0 = (at.0 - r).floor().clamp(0.0, w) as usize;
    let x1 = (at.0 + r).ceil().clamp(0.0, w) as usize;
    let y0 = (at.1 - r).floor().clamp(0.0, h) as usize;
    let y1 = (at.1 + r).ceil().clamp(0.0, h) as usize;
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let s = mask.get(x, y);
            state::detected(s) || state::rejected(s)
        })
        .map(|(x, y)| {
            let (dx, dy) = (x as f32 + 0.5 - at.0, y as f32 + 0.5 - at.1);
            ((x, y), dx * dx + dy * dy)
        })
        .filter(|&(_, d)| d <= r * r)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|((x, y), _)| ((x, y), state::rejected(mask.get(x, y))))
}

/// The pixels of every spot (8-connected pixels for which `takes` holds) holding one of
/// `seeds`, on a mask of `size`.
fn spots(size: (usize, usize), seeds: Vec<usize>, takes: impl Fn(usize) -> bool) -> Vec<usize> {
    let (w, h) = size;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut todo: Vec<usize> = seeds.into_iter().filter(|&i| takes(i)).collect();
    while let Some(i) = todo.pop() {
        if !seen.insert(i) {
            continue;
        }
        out.push(i);
        let (x, y) = (i % w, i / w);
        for ny in y.saturating_sub(1)..(y + 2).min(h) {
            for nx in x.saturating_sub(1)..(x + 2).min(w) {
                let j = ny * w + nx;
                if !seen.contains(&j) && takes(j) {
                    todo.push(j);
                }
            }
        }
    }
    out
}

/// Calls `set(x, y)` for every pixel of a mask of `size` whose center lies within `r` of the
/// segment `a`-`b`.
fn stamp(
    size: (usize, usize),
    a: (f32, f32),
    b: (f32, f32),
    r: f32,
    mut set: impl FnMut(usize, usize),
) {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let x0 = (a.0.min(b.0) - r).floor().clamp(0.0, w) as usize;
    let x1 = (a.0.max(b.0) + r).ceil().clamp(0.0, w) as usize;
    let y0 = (a.1.min(b.1) - r).floor().clamp(0.0, h) as usize;
    let y1 = (a.1.max(b.1) + r).ceil().clamp(0.0, h) as usize;
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    for y in y0..y1 {
        for x in x0..x1 {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let t = if len2 > 0.0 {
                (((px - a.0) * dx + (py - a.1) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (ex, ey) = (a.0 + t * dx - px, a.1 + t * dy - py);
            if ex * ex + ey * ey <= r * r {
                set(x, y);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stroke(add: bool, radius: f32, points: &[(f32, f32)]) -> Stroke {
        Stroke {
            mode: Mode::brush(add),
            radius,
            points: points.to_vec(),
        }
    }

    #[test]
    fn strokes_mark_and_clear_in_order() {
        let mut m = Mask::new(20, 10);
        m.data[5 * 20 + 15] = state::DUST;
        let e = DustEdits {
            width: 20,
            height: 10,
            strokes: vec![
                stroke(true, 0.6, &[(2.5, 2.5), (9.5, 2.5)]),
                stroke(false, 0.6, &[(6.0, 2.5)]),
                stroke(false, 2.0, &[(15.5, 5.5)]),
            ],
        };
        let mut marks = Marks::of(&m);
        e.apply(&mut m);
        e.apply_marks(&mut marks);
        assert_eq!(marks.to_mask(), m);
        // Row 2 from x 2 to 9, minus the hole the second stroke punched.
        for x in 1..11 {
            let want = if (2..10).contains(&x) && !(5..7).contains(&x) {
                state::BRUSH
            } else {
                state::CLEAN
            };
            assert_eq!(m.get(x, 2), want, "x {x}");
            assert_eq!(m.get(x, 1), state::CLEAN, "x {x}");
            assert_eq!(m.get(x, 3), state::CLEAN, "x {x}");
        }
        assert_eq!(m.get(15, 5), state::CLEAN, "the detected speck was cleared");
        assert_eq!(m.get(0, 1), state::CLEAN);
    }

    #[test]
    fn rejections_take_whole_spots() {
        let mut m = Mask::new(20, 10);
        // A spot of dust and growth, a scratch beside it, and a separate speck.
        for (x, y, s) in [
            (3, 3, state::DUST),
            (4, 3, state::DUST),
            (5, 4, state::GROWN),
            (6, 5, state::SCRATCH),
            (15, 5, state::DUST),
            (9, 8, state::BRUSH),
        ] {
            m.data[y * 20 + x] = s;
        }
        let at = |mode, p| DustEdits {
            width: 40,
            height: 20,
            strokes: vec![Stroke {
                mode,
                radius: 0.5,
                points: vec![p],
            }],
        };
        let check = |e: &DustEdits, before: &Mask| {
            let mut dense = before.clone();
            let mut marks = Marks::of(before);
            e.apply(&mut dense);
            e.apply_marks(&mut marks);
            assert_eq!(marks.to_mask(), dense);
            dense
        };
        // Touching one pixel (scan pixel (12, 10) is mask pixel (6, 5)) rejects the spot.
        let rejected = check(&at(Mode::Reject, (12.5, 10.5)), &m);
        for i in [3 * 20 + 3, 3 * 20 + 4, 4 * 20 + 5, 5 * 20 + 6] {
            assert_eq!(rejected.data[i], m.data[i] | state::REJECTED, "{i}");
        }
        assert_eq!(rejected.data[5 * 20 + 15], state::DUST);
        assert_eq!(
            rejected.data[8 * 20 + 9],
            state::BRUSH,
            "a brush mark is not a spot"
        );
        // A clean pixel rejects nothing; a rejected spot rejects no further.
        assert_eq!(check(&at(Mode::Reject, (20.5, 2.5)), &m), m);
        assert_eq!(check(&at(Mode::Reject, (7.5, 7.5)), &rejected), rejected);
        // Restoring anywhere on it brings the whole spot back as it was.
        assert_eq!(check(&at(Mode::Restore, (6.5, 6.5)), &rejected), m);
        assert_eq!(check(&at(Mode::Restore, (30.5, 10.5)), &rejected), rejected);
    }

    #[test]
    fn spots_are_counted_and_found_near_a_click() {
        let mut m = Mask::new(20, 10);
        for (x, y, s) in [
            (3, 3, state::DUST),
            (4, 4, state::GROWN),
            (10, 3, state::SCRATCH),
            (15, 5, state::DUST | state::REJECTED),
            (16, 6, state::GROWN | state::REJECTED),
            (9, 8, state::BRUSH),
        ] {
            m.data[y * 20 + x] = s;
        }
        assert_eq!(count_spots(&m), (2, 1));
        assert_eq!(spot_near(&m, (3.4, 3.6), 1.0), Some(((3, 3), false)));
        assert_eq!(spot_near(&m, (17.5, 7.5), 2.0), Some(((16, 6), true)));
        assert_eq!(spot_near(&m, (7.0, 3.5), 2.0), None, "too far");
        assert_eq!(
            spot_near(&m, (9.5, 8.5), 1.0),
            None,
            "brushed marks are not spots"
        );
    }

    /// Rejecting a spot leaves one fewer and one rejected, restoring it brings the count back,
    /// and a stroke over clean film adds none, on the marks and their mask alike (#447).
    #[test]
    fn edits_change_the_count_by_the_spots_they_touch() {
        let mut m = Mask::new(30, 20);
        for (x, y, s) in [
            (3, 3, state::DUST),
            (4, 4, state::GROWN),
            (5, 5, state::SCRATCH),
            (8, 3, state::DUST),
            (20, 10, state::DUST),
        ] {
            m.data[y * 30 + x] = s;
        }
        let at = |mode, radius, points: &[(f32, f32)]| Stroke {
            mode,
            radius,
            points: points.to_vec(),
        };
        let count = |strokes: Vec<Stroke>| {
            let e = DustEdits {
                width: 30,
                height: 20,
                strokes,
            };
            let mut dense = m.clone();
            let mut marks = Marks::of(&m);
            e.apply(&mut dense);
            e.apply_marks(&mut marks);
            assert_eq!(marks.spots(), count_spots(&dense));
            count_spots(&dense)
        };
        let reject = at(Mode::Reject, 0.5, &[(5.5, 5.5)]);
        assert_eq!(count(vec![]), (3, 0));
        assert_eq!(count(vec![reject.clone()]), (2, 1));
        assert_eq!(
            count(vec![reject.clone(), at(Mode::Restore, 0.5, &[(3.5, 3.5)])]),
            (3, 0)
        );
        let add = at(Mode::Add, 2.0, &[(12.0, 14.0), (26.0, 16.0)]);
        assert_eq!(count(vec![add.clone()]), (3, 0));
        assert_eq!(count(vec![reject, add]), (2, 1));
    }

    #[test]
    fn edits_scale_to_any_size_of_the_scan() {
        let e = DustEdits {
            width: 400,
            height: 200,
            strokes: vec![stroke(true, 20.0, &[(100.0, 100.0)])],
        };
        let mut full = Mask::new(400, 200);
        e.apply(&mut full);
        let mut quarter = Mask::new(100, 50);
        e.apply(&mut quarter);
        let n = full.marked() as f32;
        assert!((n - std::f32::consts::PI * 400.0).abs() < 40.0, "{n}");
        // A quarter the size: a sixteenth of the pixels, in the same place.
        assert!((quarter.marked() as f32 - n / 16.0).abs() < 8.0);
        assert_eq!(quarter.get(25, 25), state::BRUSH);
        // Even a brush finer than the view's pixels marks the pixel under it.
        let fine = DustEdits {
            strokes: vec![stroke(true, 0.5, &[(201.0, 101.0)])],
            ..e
        };
        let mut tiny = Mask::new(40, 20);
        fine.apply(&mut tiny);
        assert_eq!(tiny.marked(), 1);
        assert_eq!(tiny.get(20, 10), state::BRUSH);
    }

    #[test]
    fn edits_round_trip_through_a_plist() {
        let e = DustEdits {
            width: 9000,
            height: 6000,
            strokes: vec![
                stroke(true, 12.5, &[(1.25, 2.5), (100.0, 4000.75)]),
                stroke(false, 3.0, &[(7.0, 8.0)]),
                Stroke {
                    mode: Mode::Reject,
                    radius: 1.5,
                    points: vec![(20.0, 30.0)],
                },
                Stroke {
                    mode: Mode::Restore,
                    radius: 1.5,
                    points: vec![(20.0, 30.0)],
                },
            ],
        };
        let v = e.to_plist();
        assert_eq!(DustEdits::from_plist(&v), Some(e));
        assert_eq!(DustEdits::from_plist(&plist::Value::Boolean(true)), None);
    }
}
