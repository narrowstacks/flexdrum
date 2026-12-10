//! Part of a full-resolution render: the pixels a rectangle of [`develop::develop`]'s oriented
//! output holds, rendered from only the scan pixels they depend on, and the same rectangle of
//! its dust mask. The viewer's tiles when it zooms past the working copy's resolution.

use crate::develop;
use crate::image::Image;
use crate::orient::Orient;
use crate::repair::{Mask, Params, Patch, state};
use crate::settings::ImageSetting;
use crate::straighten;

/// x, y, width, height in pixels.
pub type Rect = (usize, usize, usize, usize);

/// Size of [`develop::develop`]'s oriented output for `linear` under `s`.
pub fn output_size(linear: &Image, s: &ImageSetting) -> (usize, usize) {
    develop::oriented_size(linear.width, linear.height, s)
}

/// The dust repair every rect of a scan shares: the pixels it writes, and the mask it used
/// (in scan pixels, unoriented), kept as its marked pixels only.
pub struct SharedRepair {
    pub patch: Patch,
    /// What the repair does besides the patch (the grain filter) and the resolution it ran at.
    p: Params,
    /// Size of the scan, pixels.
    size: (usize, usize),
    /// Marked pixels in raster order, and their states.
    at: Vec<usize>,
    states: Vec<u8>,
}

impl SharedRepair {
    /// Pixels the mask marks.
    pub fn marked(&self) -> usize {
        self.at.len()
    }

    /// `rect` of the scan's mask, as a [`develop::mask_image`].
    fn crop(&self, (x, y, w, h): Rect) -> Image {
        let mut m = Mask::new(w, h);
        for row in 0..h {
            let lo = (y + row) * self.size.0 + x;
            let span =
                self.at.partition_point(|&i| i < lo)..self.at.partition_point(|&i| i < lo + w);
            for (&i, &v) in self.at[span.clone()].iter().zip(&self.states[span]) {
                m.data[row * w + i - lo] = v;
            }
        }
        develop::mask_image(&m)
    }
}

/// Output rows [`SharedRepair::view_repair`] makes per worker job: a few megabytes of scan
/// rows each, never a full-size copy.
const VIEW_BAND_ROWS: usize = 16;

impl SharedRepair {
    /// The whole-scan repair seen at a working copy's size: `linear` (the scan this repair was
    /// found on) with the patch written and the grain filter run, box-averaged to `w` x `h`
    /// exactly as [`Image::downscale_to`] makes the working copy, and its marks, a working-copy
    /// pixel taking the mark of any scan pixel it averages (dust before scratches and brush).
    /// The working copy then shows what an export repairs, not a repair of its own at a lower
    /// resolution, which finds more. `key` is the working copy's [`develop::RepairKey`], under
    /// which its renders look the repair up. Works in bands of rows, never a full-size copy.
    pub fn view_repair(
        &self,
        linear: &Image,
        (w, h): (usize, usize),
        key: develop::RepairKey,
    ) -> develop::Repaired {
        let (sw, sh) = self.size;
        assert_eq!(
            (linear.width, linear.height),
            self.size,
            "the scan repaired"
        );
        let (w, h) = (w.clamp(1, sw), h.clamp(1, sh));
        // Image::downscale_to's boxes: output o averages source pixels a..b.
        let span = |o: usize, src: usize, dst: usize| {
            let a = o * src / dst;
            (a, ((o + 1) * src / dst).max(a + 1))
        };
        let xs: Vec<(usize, usize)> = (0..w).map(|ox| span(ox, sw, w)).collect();
        let bands: Vec<usize> = (0..h).step_by(VIEW_BAND_ROWS).collect();
        let parts = flexdrum_pool::map(bands, |oy0| {
            let oy1 = (oy0 + VIEW_BAND_ROWS).min(h);
            let (y0, y1) = (span(oy0, sh, h).0, span(oy1 - 1, sh, h).1);
            let ctx = grow((0, y0, sw, y1 - y0), self.p.margin(), (sw, sh));
            let part = self
                .patch
                .apply_part(&crop(linear, ctx), (ctx.0, ctx.1), &self.p);
            let mut out = vec![0u16; (oy1 - oy0) * w * 3];
            let mut acc = vec![0u64; w * 3];
            for (oy, dst) in (oy0..oy1).zip(out.chunks_exact_mut(w * 3)) {
                let (a, b) = span(oy, sh, h);
                acc.fill(0);
                for y in a..b {
                    let row = part.row(y - ctx.1);
                    for (sum, &(x0, x1)) in acc.as_chunks_mut::<3>().0.iter_mut().zip(&xs) {
                        for px in row[x0 * 3..x1 * 3].as_chunks::<3>().0 {
                            for c in 0..3 {
                                sum[c] += u64::from(px[c]);
                            }
                        }
                    }
                }
                let sums = acc.as_chunks::<3>().0;
                for ((d, sum), &(x0, x1)) in
                    dst.as_chunks_mut::<3>().0.iter_mut().zip(sums).zip(&xs)
                {
                    let n = ((b - a) * (x1 - x0)) as u64;
                    *d = sum.map(|v| (v / n) as u16);
                }
            }
            out
        });
        let image = Image {
            width: w,
            height: h,
            data: parts.concat(),
        };
        let of = |n: usize, spans: &[(usize, usize)]| {
            let mut to = vec![0; n];
            for (o, &(a, b)) in spans.iter().enumerate() {
                to[a..b].fill(o);
            }
            to
        };
        let ox = of(sw, &xs);
        let oy = of(sh, &(0..h).map(|o| span(o, sh, h)).collect::<Vec<_>>());
        // A view pixel shows dust over other marks, and a rejected mark only where nothing
        // else is marked.
        let rank = |v: u8| match v {
            state::CLEAN => 0,
            _ if state::rejected(v) => 1,
            state::DUST | state::GROWN => 3,
            _ => 2,
        };
        let mut mask = Mask::new(w, h);
        for (&i, &v) in self.at.iter().zip(&self.states) {
            let o = oy[i / sw] * w + ox[i % sw];
            if rank(v) > rank(mask.data[o]) {
                mask.data[o] = v;
            }
        }
        develop::Repaired { key, image, mask }
    }
}

/// The dust repair every rect of `linear` under `s` shares, None when the setting repairs
/// nothing. A repair's marks reach arbitrarily far (see [`crate::repair`]), so it is found on
/// the whole scan once, keeping only the pixels it writes and marks. Brush edits are in scan
/// pixels, so they apply to the whole scan's mask as they are.
pub fn shared_repair(linear: &Image, s: &ImageSetting, dpi: f64) -> Option<SharedRepair> {
    shared_repair_detected(linear, s, dpi, &develop::detection(linear, s, dpi)?, None)
}

/// [`shared_repair`] from `detected`, what [`develop::detection`] found on `linear` under `s` at
/// `dpi`: the brush edits applied to it, then the fill, so a brush stroke does not detect again
/// (and, with `fills` kept from earlier repairs of `linear`, refills only what it changed).
pub fn shared_repair_detected(
    linear: &Image,
    s: &ImageSetting,
    dpi: f64,
    detected: &crate::repair::Marks,
    fills: Option<&crate::repair::FillCache>,
) -> Option<SharedRepair> {
    let plan = develop::repair_params(s, dpi)?;
    let marks = develop::plan_marks(detected, &plan);
    let (patch, marks) = Patch::find_kept(linear, &plan.p, Some(marks), fills);
    let (at, states) = marks.into_marked();
    Some(SharedRepair {
        patch,
        p: plan.p,
        size: (linear.width, linear.height),
        at,
        states,
    })
}

/// Where a rect of the oriented output comes from.
struct Source {
    orient: Orient,
    deg: f32,
    skewed: bool,
    /// The rect in the straightened, unoriented image.
    film: Rect,
    /// The scan pixels it reads (with a skew's bicubic taps).
    src: Rect,
}

fn source(full: (usize, usize), s: &ImageSetting, rect: Rect) -> Source {
    let deg = develop::skew(s);
    let skewed = straighten::is_skewed(deg);
    let orient = Orient::of_setting(s);
    let film = unorient(
        orient,
        straighten::straightened_size(full.0, full.1, deg),
        rect,
    );
    let src = if skewed {
        straighten::source_rect(full, deg, film)
    } else {
        film
    };
    Source {
        orient,
        deg,
        skewed,
        film,
        src,
    }
}

impl Source {
    /// `part`, the pixels `src` of a scan `full` pixels, straightened and oriented.
    fn finish(&self, part: Image, full: (usize, usize)) -> Image {
        let upright = if self.skewed {
            straighten::straighten_part(&part, (self.src.0, self.src.1), full, self.deg, self.film)
        } else {
            part
        };
        self.orient.image(upright)
    }
}

/// Pixels `rect` of `develop(linear, s, dark_std_dev, dpi, true).image`, and whether the
/// setting is a gray mode. `patch` is [`shared_repair`]'s (found here when it is needed and
/// None).
pub fn develop_rect(
    linear: &Image,
    s: &ImageSetting,
    dark_std_dev: f32,
    dpi: f64,
    patch: Option<&Patch>,
    rect: Rect,
) -> (Image, bool) {
    let full = (linear.width, linear.height);
    let at = source(full, s, rect);
    let src = at.src;
    let engine = develop::render_engine(s, dark_std_dev, dpi, 1.0);
    let repair = develop::repair_params(s, dpi);
    // Context the engine's filters and the grain filter read around each pixel.
    let margin = engine.margin() + repair.as_ref().map_or(0, |plan| plan.p.margin());
    let ctx = grow(src, margin, full);
    let mut part = crop(linear, ctx);
    if let Some(plan) = repair {
        let found;
        let patch = match patch {
            Some(patch) => patch,
            None => {
                found = shared_repair(linear, s, dpi).expect("the setting repairs");
                &found.patch
            }
        };
        part = patch.apply_part(&part, (ctx.0, ctx.1), &plan.p);
    }
    let dev = engine.render(&part);
    let dev = crop(&dev, (src.0 - ctx.0, src.1 - ctx.1, src.2, src.3));
    (at.finish(dev, full), engine.grayscale())
}

/// Pixels `rect` of `develop(linear, s, ..., true).dust`, the dust mask oriented like the
/// picture, from the whole scan's mask in `repair` ([`shared_repair`] of `linear` under `s`).
pub fn mask_rect(repair: &SharedRepair, s: &ImageSetting, rect: Rect) -> Mask {
    let at = source(repair.size, s, rect);
    develop::image_mask(at.finish(repair.crop(at.src), repair.size))
}

/// `rect` of an image oriented by `o` back in the unoriented image of size `film`.
fn unorient(o: Orient, film: (usize, usize), rect: Rect) -> Rect {
    let (ow, oh) = o.size(film);
    let (x0, y0, w, h) = rect;
    let inv = o.inverse();
    let norm = |x: usize, y: usize| {
        inv.point(((x as f64 / ow as f64) as f32, (y as f64 / oh as f64) as f32))
    };
    let (a, b) = (norm(x0, y0), norm(x0 + w, y0 + h));
    let px = |v: f32, n: usize| ((f64::from(v) * n as f64).round() as usize).min(n);
    let (l, r) = (px(a.0.min(b.0), film.0), px(a.0.max(b.0), film.0));
    let (t, btm) = (px(a.1.min(b.1), film.1), px(a.1.max(b.1), film.1));
    (l, t, r - l, btm - t)
}

/// `r` grown by `m` on every side, within an image of `size`.
pub fn grow(r: Rect, m: usize, size: (usize, usize)) -> Rect {
    let (l, t) = (r.0.saturating_sub(m), r.1.saturating_sub(m));
    let (rr, b) = ((r.0 + r.2 + m).min(size.0), (r.1 + r.3 + m).min(size.1));
    (l, t, rr - l, b - t)
}

fn crop(img: &Image, (x, y, w, h): Rect) -> Image {
    let mut data = Vec::with_capacity(w * h * 3);
    for row in y..y + h {
        data.extend_from_slice(&img.row(row)[x * 3..(x + w) * 3]);
    }
    Image {
        width: w,
        height: h,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop::{Adjustments, Dust, DustDetector, Film, Sharpening, develop};
    use crate::repair::tests::{add_specks, grainy, twin_scratches};
    use crate::settings::ImageDescription;
    use crate::workflow::default_setting;

    fn sharp() -> ImageSetting {
        let mut s = default_setting(Film::Positive);
        develop::set_adjustments(
            &mut s,
            &Adjustments::Classic {
                saturation: 10,
                contrast: 5,
                brightness: 0,
                sharpen: Sharpening {
                    usm: true,
                    amount: 180,
                    radius: 25,
                    threshold: 4,
                    color_noise: true,
                    color_noise_radius: 15,
                },
            },
        );
        s
    }

    fn oriented(mut s: ImageSetting, rotation: i64, mirror: bool) -> ImageSetting {
        s.description = Some(ImageDescription {
            rotation: Some(rotation),
            mirror: Some(mirror),
            ..Default::default()
        });
        s
    }

    /// Every rect of a tiling, tiles of `side` pixels (smaller at the right and bottom).
    fn tiling(size: (usize, usize), side: usize) -> Vec<Rect> {
        let mut out = Vec::new();
        for y in (0..size.1).step_by(side) {
            for x in (0..size.0).step_by(side) {
                out.push((x, y, side.min(size.0 - x), side.min(size.1 - y)));
            }
        }
        out
    }

    fn crop_mask(m: &Mask, (x, y, w, h): Rect) -> Mask {
        Mask {
            width: w,
            height: h,
            data: (y..y + h)
                .flat_map(|row| &m.data[row * m.width + x..row * m.width + x + w])
                .copied()
                .collect(),
        }
    }

    /// Every rect of a tiling equals the whole render's, picture and dust mask.
    fn check(scan: &Image, s: &ImageSetting, dpi: f64, side: usize, what: &str) {
        let whole = develop(scan, s, 2.0, dpi, true);
        let size = output_size(scan, s);
        assert_eq!((whole.image.width, whole.image.height), size, "{what}");
        let shared = shared_repair(scan, s, dpi);
        assert_eq!(shared.is_some(), whole.dust.is_some(), "{what}");
        if let (Some(r), Some(m)) = (&shared, &whole.dust) {
            assert_eq!((m.width, m.height), size, "{what}");
            if !straighten::is_skewed(develop::skew(s)) {
                assert_eq!(r.marked(), m.marked(), "{what}");
            }
        }
        for r in tiling(size, side) {
            let (tile, _) = develop_rect(scan, s, 2.0, dpi, shared.as_ref().map(|r| &r.patch), r);
            assert_eq!(tile, crop(&whole.image, r), "{what}: rect {r:?}");
            if let (Some(shared), Some(m)) = (&shared, &whole.dust) {
                let mask = mask_rect(shared, s, r);
                assert_eq!(mask, crop_mask(m, r), "{what}: mask of rect {r:?}");
            }
        }
    }

    #[test]
    fn rects_equal_the_whole_render_in_every_orientation() {
        let scan = grainy(90, 70, 3);
        for rotation in 0..4 {
            for mirror in [false, true] {
                let s = oriented(sharp(), rotation, mirror);
                check(&scan, &s, 0.0, 32, &format!("r{rotation} m{mirror}"));
            }
        }
    }

    #[test]
    fn rects_equal_the_whole_render_with_the_modern_sharpener() {
        let scan = grainy(90, 70, 5);
        let mut s = develop::fit(
            default_setting(Film::ColorNegative),
            develop::EngineKind::Print,
            &scan,
            false,
        )
        .unwrap();
        develop::set_modern_sharpening(
            &mut s,
            &develop::ModernSharpening {
                amount: 160.0,
                radius_um: 20.0,
                grain_limit: 1.5,
            },
        );
        for rotation in [0, 1] {
            let s = oriented(s.clone(), rotation, rotation == 1);
            check(&scan, &s, 2400.0, 32, &format!("modern r{rotation}"));
        }
    }

    #[test]
    fn rects_equal_the_whole_render_when_skewed() {
        let scan = grainy(96, 80, 4);
        for (deg, rotation) in [(3.5f32, 0), (-6.0, 1), (0.8, 2)] {
            let mut s = oriented(sharp(), rotation, rotation == 1);
            develop::set_skew(&mut s, deg);
            check(&scan, &s, 0.0, 24, &format!("skew {deg} r{rotation}"));
        }
    }

    fn dusty(mut s: ImageSetting, detector: DustDetector, grain: bool) -> ImageSetting {
        develop::set_dust(
            &mut s,
            &Dust {
                on: true,
                level: 60,
                grain,
                detector,
                fill: None,
            },
        );
        s
    }

    #[test]
    fn rects_equal_the_whole_render_with_dust_repair() {
        let mut scan = grainy(120, 110, 5);
        let specks: Vec<_> = (0..10)
            .map(|i| (8 + (i * 23) % 100, 8 + i * 10, 1 + i % 3))
            .collect();
        add_specks(&mut scan, &specks);
        for detector in [DustDetector::Classic, DustDetector::Auto] {
            for grain in [false, true] {
                let s = dusty(oriented(sharp(), 1, false), detector, grain);
                let marked = develop(&scan, &s, 2.0, 2400.0, false)
                    .dust
                    .unwrap()
                    .marked();
                assert!(marked > 20, "{detector:?}: {marked} marked");
                let what = format!("{detector:?} grain {grain}");
                check(&scan, &s, 2400.0, 40, &what);
                for rotation in 0..4 {
                    for mirror in [false, true] {
                        let s = dusty(oriented(sharp(), rotation, mirror), detector, grain);
                        check(
                            &scan,
                            &s,
                            2400.0,
                            32,
                            &format!("{what} r{rotation} m{mirror}"),
                        );
                    }
                }
                for (deg, rotation) in [(3.5f32, 0), (-6.0, 1)] {
                    let mut s = dusty(oriented(sharp(), rotation, rotation == 1), detector, grain);
                    develop::set_skew(&mut s, deg);
                    check(
                        &scan,
                        &s,
                        2400.0,
                        24,
                        &format!("{what} skew {deg} r{rotation}"),
                    );
                }
            }
        }
    }

    /// The detection kept from before a brush stroke repairs exactly what a fresh run does, for
    /// the working copy and the whole scan alike; the detection key ignores the edits, the fill
    /// and the grain filter, and follows the level and the detector.
    #[test]
    fn a_kept_detection_repairs_as_a_fresh_one() {
        use crate::dust_edits::{DustEdits, Mode, Stroke};
        let (w, h) = (96, 120);
        let mut scan = grainy(w, h, 7);
        add_specks(&mut scan, &[(30, 40, 2), (70, 90, 2), (20, 100, 1)]);
        let strokes = [
            Stroke {
                mode: Mode::Add,
                radius: 5.0,
                points: vec![(45.0, 60.0), (50.0, 62.0)],
            },
            Stroke {
                mode: Mode::Remove,
                radius: 4.0,
                points: vec![(30.5, 40.5)],
            },
        ];
        for detector in [DustDetector::Classic, DustDetector::Auto] {
            for grain in [false, true] {
                let what = format!("{detector:?} grain {grain}");
                let plain = dusty(sharp(), detector, grain);
                let kept = develop::detection(&scan, &plain, 2400.0).unwrap();
                let key = develop::detect_key(&plain, 2400.0).unwrap();
                for n in 0..=strokes.len() {
                    let mut s = plain.clone();
                    let edits = DustEdits {
                        width: w,
                        height: h,
                        strokes: strokes[..n].to_vec(),
                    };
                    develop::set_dust_edits(&mut s, Some(&edits));
                    assert_eq!(develop::detect_key(&s, 2400.0).unwrap(), key, "{what}");
                    let fresh = develop::repair(&scan, &s, 2400.0).unwrap();
                    let from = develop::repair_detected(&scan, &s, 2400.0, &kept, None).unwrap();
                    assert!(fresh.image == from.image, "{what}, {n} strokes: pixels");
                    assert_eq!(fresh.mask, from.mask, "{what}, {n} strokes: mask");
                    assert_eq!(fresh.key, from.key);
                    let a = shared_repair(&scan, &s, 2400.0).unwrap();
                    let b = shared_repair_detected(&scan, &s, 2400.0, &kept, None).unwrap();
                    assert_eq!(
                        (a.at, a.states),
                        (b.at, b.states),
                        "{what}, {n} strokes: marks"
                    );
                    assert_eq!(a.patch.len(), b.patch.len(), "{what}, {n} strokes: patch");
                }
                // Another fill and grain filter keep the detection.
                let mut s = plain.clone();
                develop::set_dust(
                    &mut s,
                    &Dust {
                        fill: Some(crate::repair::Fill::Texture),
                        grain: !grain,
                        ..develop::dust(&plain)
                    },
                );
                assert_eq!(develop::detect_key(&s, 2400.0).unwrap(), key, "{what}");
                let mut s = plain.clone();
                develop::set_dust(
                    &mut s,
                    &Dust {
                        level: 30,
                        ..develop::dust(&plain)
                    },
                );
                assert_ne!(develop::detect_key(&s, 2400.0).unwrap(), key, "{what}");
            }
        }
    }

    /// The working copy's repair from the whole scan's is the full-resolution repair, downscaled
    /// as the working copy is, and marks every box that holds a mark.
    #[test]
    fn view_repair_is_the_full_repair_downscaled() {
        let mut scan = grainy(150, 130, 5);
        let specks: Vec<_> = (0..10)
            .map(|i| (8 + (i * 23) % 130, 8 + i * 12, 1 + i % 3))
            .collect();
        add_specks(&mut scan, &specks);
        for detector in [DustDetector::Classic, DustDetector::Auto] {
            for grain in [false, true] {
                let what = format!("{detector:?} grain {grain}");
                let s = dusty(sharp(), detector, grain);
                let full = develop::repair(&scan, &s, 2400.0).unwrap();
                let shared = shared_repair(&scan, &s, 2400.0).unwrap();
                for (w, h) in [(150, 130), (61, 53), (40, 34)] {
                    let key = develop::repair_key(&s, 2400.0 * w as f64 / 150.0).unwrap();
                    let v = shared.view_repair(&scan, (w, h), key.clone());
                    assert_eq!(v.key, key);
                    let want = full.image.downscale_to(w, h);
                    assert!(v.image == want, "{what} {w}x{h}: pixels differ");
                    let marked = |m: &Mask| m.data.iter().filter(|&&v| v != state::CLEAN).count();
                    assert!(marked(&v.mask) > 0, "{what} {w}x{h}: nothing marked");
                    for y in 0..h {
                        for x in 0..w {
                            let (x0, x1) = (x * 150 / w, ((x + 1) * 150 / w).max(x * 150 / w + 1));
                            let (y0, y1) = (y * 130 / h, ((y + 1) * 130 / h).max(y * 130 / h + 1));
                            let any = (y0..y1)
                                .any(|yy| (x0..x1).any(|xx| full.mask.get(xx, yy) != state::CLEAN));
                            assert_eq!(
                                v.mask.get(x, y) != state::CLEAN,
                                any,
                                "{what} {w}x{h} at {x},{y}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// The case no fixed context repairs (see `repair::tests::marks_reach_past_any_fixed_context`):
    /// a scratch the growth pass closes row by row from its top, tiles far below the top.
    #[test]
    fn rects_far_from_where_a_scratch_starts_equal_the_whole_render() {
        let scan = twin_scratches(80, 420);
        for grain in [false, true] {
            let s = dusty(sharp(), DustDetector::Classic, grain);
            check(
                &scan,
                &s,
                2400.0,
                48,
                &format!("twin scratches grain {grain}"),
            );
        }
    }

    /// Brush edits, in scan pixels, reach every tile as they reach the whole render.
    #[test]
    fn rects_equal_the_whole_render_with_brush_edits() {
        use crate::dust_edits::{DustEdits, Mode, Stroke};
        let (w, h) = (96, 120);
        let mut scan = grainy(w, h, 7);
        add_specks(&mut scan, &[(30, 40, 2), (70, 90, 2)]);
        // A dim smudge no detector calls dust, for the brush to add.
        for y in 55..65 {
            for x in 40..50 {
                let i = (y * w + x) * 3;
                scan.data[i..i + 3].iter_mut().for_each(|v| *v -= *v / 10);
            }
        }
        let stroke = |add, points: &[(f32, f32)]| Stroke {
            mode: Mode::brush(add),
            radius: 6.0,
            points: points.to_vec(),
        };
        let edits = DustEdits {
            width: w,
            height: h,
            strokes: vec![
                stroke(true, &[(42.0, 60.0), (48.0, 60.0)]),
                stroke(false, &[(30.5, 40.5)]),
            ],
        };
        for detector in [DustDetector::Classic, DustDetector::Auto] {
            for grain in [false, true] {
                let what = format!("{detector:?} grain {grain}");
                for (rotation, mirror, deg) in [(0, false, 0.0f32), (1, true, 0.0), (2, false, 3.5)]
                {
                    let mut s = dusty(oriented(sharp(), rotation, mirror), detector, grain);
                    develop::set_skew(&mut s, deg);
                    let plain = develop(&scan, &s, 2.0, 2400.0, true).image;
                    develop::set_dust_edits(&mut s, Some(&edits));
                    let edited = develop(&scan, &s, 2.0, 2400.0, true).image;
                    assert_ne!(plain, edited, "{what}: the edits change nothing");
                    check(
                        &scan,
                        &s,
                        2400.0,
                        32,
                        &format!("{what} r{rotation} m{mirror} skew {deg}"),
                    );
                }
            }
        }
    }
}
