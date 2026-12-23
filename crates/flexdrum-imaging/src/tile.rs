//! Part of a full-resolution render: the pixels a rectangle of [`develop::develop`]'s oriented
//! output holds, rendered from only the scan pixels they depend on, and the same rectangle of
//! its dust mask. The viewer's tiles when it zooms past the working copy's resolution.

use crate::crop::ScanSize;
use crate::develop;
use crate::image::Image;
use crate::orient::Orient;
use crate::repair::{Mask, Params, Patch, state};
use crate::settings::ImageSetting;
use crate::straighten;

/// x, y, width, height in pixels.
pub type Rect = (usize, usize, usize, usize);

/// Size of [`develop::develop`]'s oriented output for `linear`, at `dpi`, under `s`.
pub fn output_size(linear: &Image, s: &ImageSetting, dpi: f64) -> (usize, usize) {
    develop::oriented_size(ScanSize::new(linear.width, linear.height, dpi), s)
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

impl SharedRepair {
    /// The rects of the full render of the scan (oriented as [`develop_rect`]'s, a pixel more
    /// each way for a tile's apron and the dust overlay's growing) whose pixels or dust marks
    /// can differ between this repair and `before`, under settings `s` that differ only in
    /// their dust edits. None when the two cannot be compared (another scan, or other repair
    /// parameters): everything may differ.
    pub fn changed_output(
        &self,
        before: &SharedRepair,
        s: &ImageSetting,
        dark_std_dev: f32,
        dpi: f64,
    ) -> Option<Vec<Rect>> {
        if before.size != self.size || before.p != self.p {
            return None;
        }
        let (sw, _) = self.size;
        let mut scan = self.patch.changed(&before.patch);
        scan.extend(crate::repair::boxes(sw, self.marks_changed(before)));
        let engine = develop::render_engine(s, dark_std_dev, dpi, 1.0);
        // How far a changed scan pixel reaches in the render: the engine's filters and the
        // grain filter.
        let reach = engine.margin() + self.p.margin();
        let size = ScanSize::new(self.size.0, self.size.1, dpi);
        let out = develop::oriented_size(size, s);
        Some(
            scan.into_iter()
                .filter_map(|(x0, y0, x1, y1)| {
                    let r = grow((x0, y0, x1 - x0, y1 - y0), reach, self.size);
                    Some(grow(scan_to_output(size, s, r)?, 1, out))
                })
                .collect(),
        )
    }

    /// Scan pixels whose mark differs from `before`'s.
    fn marks_changed(&self, before: &SharedRepair) -> Vec<usize> {
        let (a, b) = (
            self.at.iter().zip(&self.states),
            before.at.iter().zip(&before.states),
        );
        let (mut a, mut b) = (a.peekable(), b.peekable());
        let mut out = Vec::new();
        loop {
            match (a.peek(), b.peek()) {
                (Some(&(i, s)), Some(&(j, t))) if i == j => {
                    if s != t {
                        out.push(*i);
                    }
                    a.next();
                    b.next();
                }
                (Some(&(i, _)), Some(&(j, _))) if i < j => {
                    out.push(*i);
                    a.next();
                }
                (Some(&(i, _)), None) => {
                    out.push(*i);
                    a.next();
                }
                (_, Some(&(j, _))) => {
                    out.push(*j);
                    b.next();
                }
                (None, None) => return out,
            }
        }
    }
}

/// The rect of the full render (cropped, oriented) that scan pixels `r` reach, a little
/// generously: the straightening's taps and rounding are covered. None when the crop leaves
/// them out.
fn scan_to_output(scan: ScanSize, s: &ImageSetting, r: Rect) -> Option<Rect> {
    let (cx, cy, cw, ch) = scan.crop(s).unwrap_or((0, 0, scan.width, scan.height));
    let full = (cw, ch);
    let r = {
        let (x0, y0) = (r.0.max(cx), r.1.max(cy));
        let (x1, y1) = ((r.0 + r.2).min(cx + cw), (r.1 + r.3).min(cy + ch));
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        (x0 - cx, y0 - cy, x1 - x0, y1 - y0)
    };
    let deg = develop::skew(s);
    let film_size = straighten::straightened_size(full.0, full.1, deg);
    let film = if straighten::is_skewed(deg) {
        let deg = deg.clamp(-straighten::MAX_SKEW_DEG, straighten::MAX_SKEW_DEG);
        let (sn, cs) = deg.to_radians().sin_cos();
        let (cx, cy) = (full.0 as f32 / 2.0, full.1 as f32 / 2.0);
        let (ocx, ocy) = (film_size.0 as f32 / 2.0, film_size.1 as f32 / 2.0);
        let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        let (x0, y0, w, h) = r;
        for (px, py) in [(x0, y0), (x0 + w, y0), (x0, y0 + h), (x0 + w, y0 + h)] {
            // The inverse of `straighten::source_rect`'s mapping.
            let (dx, dy) = (px as f32 - cx, py as f32 - cy);
            let (u, v) = (dx * cs + dy * sn, -dx * sn + dy * cs);
            lo = (lo.0.min(u + ocx), lo.1.min(v + ocy));
            hi = (hi.0.max(u + ocx), hi.1.max(v + ocy));
        }
        let clamp = |v: f32, n: usize| (v.max(0.0) as usize).min(n);
        let (l, t) = (
            clamp(lo.0.floor() - 3.0, film_size.0),
            clamp(lo.1.floor() - 3.0, film_size.1),
        );
        let (rr, b) = (
            clamp(hi.0.ceil() + 3.0, film_size.0),
            clamp(hi.1.ceil() + 3.0, film_size.1),
        );
        (l, t, rr - l, b - t)
    } else {
        r
    };
    let o = Orient::of_setting(s);
    let (ow, oh) = o.size(film_size);
    let norm = |x: usize, y: usize| {
        o.point((
            (x as f64 / film_size.0 as f64) as f32,
            (y as f64 / film_size.1 as f64) as f32,
        ))
    };
    let (x0, y0, w, h) = film;
    let (a, b) = (norm(x0, y0), norm(x0 + w, y0 + h));
    // One more pixel each way absorbs the rounding of the normalized corners.
    let px = |v: f32, n: usize| (f64::from(v) * n as f64).round() as isize;
    let (l, rr) = (px(a.0.min(b.0), ow) - 1, px(a.0.max(b.0), ow) + 1);
    let (t, btm) = (px(a.1.min(b.1), oh) - 1, px(a.1.max(b.1), oh) + 1);
    let c = |v: isize, n: usize| v.clamp(0, n as isize) as usize;
    let (l, t, rr, btm) = (c(l, ow), c(t, oh), c(rr, ow), c(btm, oh));
    Some((l, t, rr - l, btm - t))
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
        size: (usize, usize),
        key: develop::RepairKey,
    ) -> develop::Repaired {
        self.view_repair_since(linear, size, key, None)
    }

    /// [`SharedRepair::view_repair`], given `before`: an earlier repair of the same scan and
    /// its view repair at the same size. Only the bands of rows where the two patches differ
    /// are made again; the rest are copied from `before`'s. The result is the same.
    pub fn view_repair_since(
        &self,
        linear: &Image,
        (w, h): (usize, usize),
        key: develop::RepairKey,
        before: Option<(&SharedRepair, &develop::Repaired)>,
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
        // The scan rows each edit since `before` changed, the grain filter's reach included.
        let margin = self.p.margin();
        let reuse = before
            .filter(|(r, v)| {
                r.p == self.p && r.size == self.size && (v.image.width, v.image.height) == (w, h)
            })
            .map(|(r, v)| {
                let rows: Vec<(usize, usize)> = self
                    .patch
                    .changed(&r.patch)
                    .into_iter()
                    .map(|(_, y0, _, y1)| (y0.saturating_sub(margin), y1 + margin))
                    .collect();
                (rows, v)
            });
        let bands: Vec<usize> = (0..h).step_by(VIEW_BAND_ROWS).collect();
        let parts = flexdrum_pool::map(bands, |oy0| {
            let oy1 = (oy0 + VIEW_BAND_ROWS).min(h);
            let (y0, y1) = (span(oy0, sh, h).0, span(oy1 - 1, sh, h).1);
            if let Some((rows, v)) = &reuse
                && !rows.iter().any(|&(a, b)| a < y1 && y0 < b)
            {
                return v.image.data[oy0 * w * 3..oy1 * w * 3].to_vec();
            }
            let ctx = grow((0, y0, sw, y1 - y0), self.p.margin(), (sw, sh));
            let part = self
                .patch
                .apply_part(&linear.cut(ctx), (ctx.0, ctx.1), &self.p);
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
        // Counted on the scan's marks, where a click rejects a spot: on the smaller mask
        // nearby spots share pixels and a brush mark can hide part of a scratch (#447).
        let spots = crate::dust_edits::count_marked(self.size, &self.at, &self.states);
        develop::Repaired {
            key,
            image,
            mask,
            spots,
        }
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
    /// Size of the setting's crop, which the straightening turns; the whole scan without one.
    full: (usize, usize),
    /// The rect in the straightened, unoriented image.
    film: Rect,
    /// The pixels of the crop it reads (with a skew's bicubic taps).
    in_crop: Rect,
    /// `in_crop` in scan pixels.
    src: Rect,
}

fn source(scan: ScanSize, s: &ImageSetting, rect: Rect) -> Source {
    let (left, top, w, h) = scan.crop(s).unwrap_or((0, 0, scan.width, scan.height));
    let full = (w, h);
    let deg = develop::skew(s);
    let skewed = straighten::is_skewed(deg);
    let orient = Orient::of_setting(s);
    let film = unorient(
        orient,
        straighten::straightened_size(full.0, full.1, deg),
        rect,
    );
    let in_crop = if skewed {
        straighten::source_rect(full, deg, film)
    } else {
        film
    };
    Source {
        orient,
        deg,
        skewed,
        full,
        film,
        in_crop,
        src: (left + in_crop.0, top + in_crop.1, in_crop.2, in_crop.3),
    }
}

impl Source {
    /// `part`, the pixels `src` of the scan, straightened and oriented.
    fn finish(&self, part: Image) -> Image {
        let upright = if self.skewed {
            let origin = (self.in_crop.0, self.in_crop.1);
            straighten::straighten_part(&part, origin, self.full, self.deg, self.film)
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
    let at = source(ScanSize::new(full.0, full.1, dpi), s, rect);
    let src = at.src;
    let engine = develop::render_engine(s, dark_std_dev, dpi, 1.0);
    let repair = develop::repair_params(s, dpi);
    // Context the engine's filters and the grain filter read around each pixel.
    let margin = engine.margin() + repair.as_ref().map_or(0, |plan| plan.p.margin());
    let ctx = grow(src, margin, full);
    let mut part = linear.cut(ctx);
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
    let dev = dev.cut((src.0 - ctx.0, src.1 - ctx.1, src.2, src.3));
    (at.finish(dev), engine.grayscale())
}

/// Pixels `rect` of `develop(linear, s, ..., true).dust`, the dust mask oriented like the
/// picture, from the whole scan's mask in `repair` ([`shared_repair`] of `linear` under `s`).
pub fn mask_rect(repair: &SharedRepair, s: &ImageSetting, rect: Rect) -> Mask {
    let scan = ScanSize::new(repair.size.0, repair.size.1, repair.p.dpi);
    let at = source(scan, s, rect);
    develop::image_mask(at.finish(repair.crop(at.src)))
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
        let size = output_size(scan, s, dpi);
        assert_eq!((whole.image.width, whole.image.height), size, "{what}");
        let shared = shared_repair(scan, s, dpi);
        assert_eq!(shared.is_some(), whole.dust.is_some(), "{what}");
        if let (Some(r), Some(m)) = (&shared, &whole.dust) {
            assert_eq!((m.width, m.height), size, "{what}");
            // A straightened mask has other pixels, and a crop leaves some out.
            let cropped = crate::crop::crop_key(s).is_some();
            if !straighten::is_skewed(develop::skew(s)) && !cropped {
                assert_eq!(r.marked(), m.marked(), "{what}");
            }
        }
        for r in tiling(size, side) {
            let (tile, _) = develop_rect(scan, s, 2.0, dpi, shared.as_ref().map(|r| &r.patch), r);
            assert_eq!(tile, whole.image.cut(r), "{what}: rect {r:?}");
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
            let mut s = oriented(s.clone(), rotation, rotation == 1);
            check(&scan, &s, 2400.0, 32, &format!("modern r{rotation}"));
            // And after the noise reduction.
            let noise = develop::NoiseReduction {
                grain: 70.0,
                color: 90.0,
                ..Default::default()
            };
            assert!(develop::set_noise_reduction(&mut s, &noise));
            check(&scan, &s, 2400.0, 32, &format!("denoised r{rotation}"));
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
        // The grain filter without the repair.
        let mut s = dusty(oriented(sharp(), 1, false), DustDetector::Classic, true);
        let alone = Dust {
            on: false,
            ..develop::dust(&s)
        };
        develop::set_dust(&mut s, &alone);
        check(&scan, &s, 2400.0, 32, "grain alone");
    }

    #[test]
    fn rects_equal_the_whole_render_of_a_crop() {
        let mut scan = grainy(120, 110, 5);
        let specks: Vec<_> = (0..10)
            .map(|i| (8 + (i * 23) % 100, 8 + i * 10, 1 + i % 3))
            .collect();
        add_specks(&mut scan, &specks);
        for (rect, rotation, deg, dust) in [
            ((13, 9, 80, 71), 0, 0.0f32, false),
            ((13, 9, 80, 71), 1, 0.0, true),
            ((0, 40, 120, 70), 2, 0.0, true),
            ((40, 0, 80, 110), 3, 2.5, true),
            ((13, 9, 80, 71), 1, -5.0, false),
        ] {
            let mut s = oriented(sharp(), rotation, rotation == 1);
            if dust {
                s = dusty(s, DustDetector::Classic, true);
            }
            develop::set_skew(&mut s, deg);
            assert!(ScanSize::new(120, 110, 2400.0).set_crop(&mut s, rect));
            let what = format!("crop {rect:?} r{rotation} {deg} dust {dust}");
            check(&scan, &s, 2400.0, 32, &what);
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

    /// After a stroke, the view repair made from the one before it (only the bands the stroke
    /// changed made again) is the view repair made afresh.
    #[test]
    fn a_view_repair_since_an_edit_is_made_afresh() {
        use crate::dust_edits::{DustEdits, Mode, Stroke};
        let (sw, sh) = (150, 400);
        let mut scan = grainy(sw, sh, 5);
        let specks: Vec<_> = (0..20)
            .map(|i| (8 + (i * 23) % 130, 8 + i * 19, 1 + i % 3))
            .collect();
        add_specks(&mut scan, &specks);
        for detector in [DustDetector::Classic, DustDetector::Auto] {
            for grain in [false, true] {
                let what = format!("{detector:?} grain {grain}");
                let mut s = dusty(sharp(), detector, grain);
                let (w, h) = (61, 160);
                let key = develop::repair_key(&s, 2400.0 * w as f64 / sw as f64).unwrap();
                let a = shared_repair(&scan, &s, 2400.0).unwrap();
                let va = a.view_repair(&scan, (w, h), key.clone());
                let edits = DustEdits {
                    width: sw,
                    height: sh,
                    strokes: vec![Stroke {
                        mode: Mode::Add,
                        radius: 4.0,
                        points: vec![(60.0, 200.0), (70.0, 204.0)],
                    }],
                };
                develop::set_dust_edits(&mut s, Some(&edits));
                let b = shared_repair(&scan, &s, 2400.0).unwrap();
                let fresh = b.view_repair(&scan, (w, h), key.clone());
                let since = b.view_repair_since(&scan, (w, h), key.clone(), Some((&a, &va)));
                assert!(since.image == fresh.image, "{what}: pixels differ");
                assert_eq!(since.mask, fresh.mask, "{what}");
                assert!(
                    fresh.image != va.image,
                    "{what}: the stroke changed nothing"
                );
                // Another size than `before`'s is made whole.
                let other = b.view_repair_since(&scan, (40, 107), key.clone(), Some((&a, &va)));
                assert!(other.image == b.view_repair(&scan, (40, 107), key).image);
            }
        }
    }

    /// An edit changes the full render (pixels and dust marks) only inside the rects
    /// [`SharedRepair::changed_output`] gives, however the picture is turned or straightened.
    #[test]
    fn an_edit_changes_the_render_only_where_it_says() {
        use crate::dust_edits::{DustEdits, Mode, Stroke};
        use crate::settings::ImageDescription;
        let (sw, sh) = (140, 110);
        let mut scan = grainy(sw, sh, 3);
        let specks: Vec<_> = (0..12)
            .map(|i| (10 + (i * 29) % 120, 10 + i * 8, 1 + i % 2))
            .collect();
        add_specks(&mut scan, &specks);
        let stroke = |mode, points: Vec<(f32, f32)>| Stroke {
            mode,
            radius: 3.0,
            points,
        };
        for (rotation, mirror, deg, crop) in [
            (0, false, 0.0, None),
            (1, false, 0.0, None),
            (3, true, 0.0, None),
            (2, false, 3.0, None),
            // The second one leaves the rejected speck out.
            (1, true, 0.0, Some((15, 12, 110, 85))),
            (2, false, 3.0, Some((62, 5, 70, 90))),
        ] {
            for (detector, grain) in [(DustDetector::Classic, true), (DustDetector::Auto, false)] {
                let what =
                    format!("r{rotation} m{mirror} {deg} {crop:?} {detector:?} grain {grain}");
                let mut s = dusty(sharp(), detector, grain);
                s.description = Some(ImageDescription {
                    rotation: Some(rotation),
                    mirror: Some(mirror),
                    ..Default::default()
                });
                develop::set_skew(&mut s, deg);
                if let Some(r) = crop {
                    assert!(ScanSize::new(sw, sh, 2400.0).set_crop(&mut s, r));
                }
                let a = shared_repair(&scan, &s, 2400.0).unwrap();
                let before = develop::develop(&scan, &s, 2.0, 2400.0, true);
                let edits = DustEdits {
                    width: sw,
                    height: sh,
                    strokes: vec![
                        stroke(Mode::Add, vec![(70.0, 30.0), (76.0, 33.0)]),
                        stroke(
                            Mode::Reject,
                            vec![(specks[5].0 as f32 + 0.5, specks[5].1 as f32 + 0.5)],
                        ),
                    ],
                };
                develop::set_dust_edits(&mut s, Some(&edits));
                let b = shared_repair(&scan, &s, 2400.0).unwrap();
                let after = develop::develop(&scan, &s, 2.0, 2400.0, true);
                let rects = b.changed_output(&a, &s, 2.0, 2400.0).unwrap();
                let (w, h) = (after.image.width, after.image.height);
                let inside = |x: usize, y: usize| {
                    rects.iter().any(|&(rx, ry, rw, rh)| {
                        (rx..rx + rw).contains(&x) && (ry..ry + rh).contains(&y)
                    })
                };
                let (ma, mb) = (before.dust.unwrap(), after.dust.unwrap());
                let mut changed = 0;
                for y in 0..h {
                    for x in 0..w {
                        let i = (y * w + x) * 3;
                        let differs = before.image.data[i..i + 3] != after.image.data[i..i + 3]
                            || ma.get(x, y) != mb.get(x, y);
                        if differs {
                            changed += 1;
                            assert!(inside(x, y), "{what}: {x},{y} changed outside {rects:?}");
                        }
                    }
                }
                assert!(changed > 0, "{what}: the edit changed nothing");
                let area: usize = rects.iter().map(|r| r.2 * r.3).sum();
                assert!(area < w * h / 3, "{what}: {area} of {}", w * h);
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

    /// The fit view's spot count is the whole scan's, where a click rejects or restores a spot:
    /// spots that share a working-copy pixel are not one, a rejected one leaves its neighbors
    /// as they were, and a brush mark sharing a pixel with a scratch does not split it (#447).
    #[test]
    fn a_view_repair_counts_the_scans_spots() {
        use crate::dust_edits::{DustEdits, Mode, Stroke, count_spots};
        let (sw, sh) = (60, 60);
        let scan = grainy(sw, sh, 5);
        // Three specks 2 pixels apart (one view pixel each, side by side at a third the size)
        // and a scratch.
        let mut m = Mask::new(sw, sh);
        for (x, y, v) in [
            (10, 10, state::DUST),
            (13, 10, state::DUST),
            (13, 11, state::GROWN),
            (16, 10, state::DUST),
        ] {
            m.data[y * sw + x] = v;
        }
        for y in 5..30 {
            m.data[y * sw + 40] = state::SCRATCH;
        }
        let detected = crate::repair::Marks::of(&m);
        let at = |mode, p| Stroke {
            mode,
            radius: 0.5,
            points: vec![p],
        };
        let reject = at(Mode::Reject, (13.5, 10.5));
        let restore = at(Mode::Restore, (13.5, 11.5));
        // One pixel just before the scratch's in its view pixel.
        let add = at(Mode::Add, (39.5, 15.5));
        let plain = dusty(sharp(), DustDetector::Auto, false);
        let spots = |strokes: Vec<Stroke>| {
            let mut s = plain.clone();
            develop::set_dust_edits(
                &mut s,
                Some(&DustEdits {
                    width: sw,
                    height: sh,
                    strokes,
                }),
            );
            let full = develop::repair_detected(&scan, &s, 2400.0, &detected, None).unwrap();
            let shared = shared_repair_detected(&scan, &s, 2400.0, &detected, None).unwrap();
            let key = develop::repair_key(&s, 800.0).unwrap();
            let v = shared.view_repair(&scan, (20, 20), key);
            assert_eq!(full.spots, count_spots(&full.mask));
            assert_eq!(v.spots, full.spots, "the view counts the scan's spots");
            v.spots
        };
        assert_eq!(spots(vec![]), (4, 0));
        assert_eq!(spots(vec![reject.clone()]), (3, 1));
        assert_eq!(spots(vec![reject, restore]), (4, 0));
        assert_eq!(spots(vec![add]), (4, 0));
    }
}
