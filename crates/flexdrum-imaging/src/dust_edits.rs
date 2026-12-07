//! Brush edits on top of a detected dust mask: strokes that mark pixels the detector missed or
//! clear marks it got wrong. Stored in a setting (`develop::DUST_EDITS_KEY`, Flexdrum's own key,
//! dropped from the FlexColor flavor) in the pixel coordinates of the stored scan, film
//! orientation, so one set of edits applies to the view, the stored preview and the full-size
//! export alike: each rasterizes the strokes at its own size.

use crate::repair::{Marks, Mask, state};

/// One brush stroke: a disk of `radius` dragged through `points`.
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    /// Marks pixels when true, clears marks when false.
    pub add: bool,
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

    /// Applies the strokes to `mask`, a mask of the whole scan at any size: added pixels become
    /// [`state::BRUSH`], removed ones [`state::CLEAN`]. A pixel is covered when its center lies
    /// within the brush; a brush finer than a pixel still covers the pixels it passes over.
    pub fn apply(&self, mask: &mut Mask) {
        let w = mask.width;
        self.rasterize((mask.width, mask.height), |x, y, to| {
            mask.data[y * w + x] = to;
        });
    }

    /// [`DustEdits::apply`] on [`Marks`].
    pub fn apply_marks(&self, marks: &mut Marks) {
        let mut changes = Vec::new();
        let w = marks.width;
        self.rasterize((marks.width, marks.height), |x, y, to| {
            changes.push((y * w + x, to));
        });
        marks.set(changes);
    }

    /// Calls `set(x, y, state)` for each pixel the strokes cover on a mask of `size`, in order.
    fn rasterize(&self, size: (usize, usize), mut set: impl FnMut(usize, usize, u8)) {
        if self.width == 0 || self.height == 0 || size.0 == 0 || size.1 == 0 {
            return;
        }
        let sx = size.0 as f32 / self.width as f32;
        let sy = size.1 as f32 / self.height as f32;
        for s in &self.strokes {
            let to = if s.add { state::BRUSH } else { state::CLEAN };
            let r = (s.radius * (sx + sy) / 2.0).max(std::f32::consts::FRAC_1_SQRT_2);
            let pts: Vec<(f32, f32)> = s.points.iter().map(|&(x, y)| (x * sx, y * sy)).collect();
            let segments = pts.windows(2).map(|w| (w[0], w[1]));
            let single = (pts.len() == 1).then(|| (pts[0], pts[0]));
            for (a, b) in segments.chain(single) {
                stamp(size, a, b, r, |x, y| set(x, y, to));
            }
        }
    }

    /// The edits as stored in a setting.
    pub fn to_plist(&self) -> plist::Value {
        let strokes = self
            .strokes
            .iter()
            .map(|s| {
                let mut d = plist::Dictionary::new();
                d.insert(
                    "Mode".into(),
                    plist::Value::String(if s.add { "Add" } else { "Remove" }.into()),
                );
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
                let add = match s.get("Mode")?.as_string()? {
                    "Add" => true,
                    "Remove" => false,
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
                    add,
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
            add,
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
            ],
        };
        let v = e.to_plist();
        assert_eq!(DustEdits::from_plist(&v), Some(e));
        assert_eq!(DustEdits::from_plist(&plist::Value::Boolean(true)), None);
    }
}
