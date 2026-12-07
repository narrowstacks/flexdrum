//! Part of a full-resolution render: the pixels a rectangle of [`develop::develop`]'s oriented
//! output holds, rendered from only the scan pixels they depend on. The viewer's tiles when it
//! zooms past the working copy's resolution.

use crate::develop::{self, DustDetector};
use crate::image::Image;
use crate::orient::Orient;
use crate::pipeline;
use crate::repair::{self, Mask};
use crate::settings::ImageSetting;
use crate::straighten;

/// x, y, width, height in pixels.
pub type Rect = (usize, usize, usize, usize);

/// Size of [`develop::develop`]'s oriented output for `linear` under `s`.
pub fn output_size(linear: &Image, s: &ImageSetting) -> (usize, usize) {
    develop::oriented_size(linear.width, linear.height, s)
}

/// The dust mask every rect of `linear` under `s` shares: Flexdrum's Auto detector looks at the
/// whole scan, so it is found once up front. None when the setting finds no dust that way.
pub fn shared_mask(linear: &Image, s: &ImageSetting, dpi: f64) -> Option<Mask> {
    match develop::repair_params(s, dpi)? {
        (p, DustDetector::Auto) => Some(crate::dust::detect(linear, p.dpi, p.level)),
        (_, DustDetector::Classic) => None,
    }
}

/// Pixels `rect` of `develop(linear, s, dark_std_dev, dpi, true).image`, and whether the
/// setting is a gray mode. `mask` is [`shared_mask`] (found here when it is needed and None).
pub fn develop_rect(
    linear: &Image,
    s: &ImageSetting,
    dark_std_dev: f32,
    dpi: f64,
    mask: Option<&Mask>,
    rect: Rect,
) -> (Image, bool) {
    let full = (linear.width, linear.height);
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
    let engine = pipeline::engine(
        &develop::choice(s),
        &s.correction,
        dark_std_dev,
        develop::gray_mix(s),
        1.0,
    );
    let repair = develop::repair_params(s, dpi);
    // Context the repair and the engine's filters read around each pixel.
    let margin = engine.margin() + repair.map_or(0, |(p, _)| p.margin());
    let ctx = grow(src, margin, full);
    let mut part = crop(linear, ctx);
    if let Some((p, detector)) = repair {
        let m = (detector == DustDetector::Auto).then(|| {
            let found;
            let m = match mask {
                Some(m) => m,
                None => {
                    found = crate::dust::detect(linear, p.dpi, p.level);
                    &found
                }
            };
            crop_mask(m, ctx)
        });
        part = repair::apply(&part, &p, m).0;
    }
    let dev = engine.render(&part);
    let dev = crop(&dev, (src.0 - ctx.0, src.1 - ctx.1, src.2, src.3));
    let upright = if skewed {
        straighten::straighten_part(&dev, (src.0, src.1), full, deg, film)
    } else {
        dev
    };
    (orient.image(upright), engine.grayscale())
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
fn grow(r: Rect, m: usize, size: (usize, usize)) -> Rect {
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

fn crop_mask(m: &Mask, (x, y, w, h): Rect) -> Mask {
    let mut data = Vec::with_capacity(w * h);
    for row in y..y + h {
        data.extend_from_slice(&m.data[row * m.width + x..row * m.width + x + w]);
    }
    Mask {
        width: w,
        height: h,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop::{Adjustments, Dust, Film, Sharpening, develop};
    use crate::repair::tests::{add_specks, grainy};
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

    fn check(scan: &Image, s: &ImageSetting, dpi: f64, side: usize, what: &str) {
        let whole = develop(scan, s, 2.0, dpi, true).image;
        let size = output_size(scan, s);
        assert_eq!((whole.width, whole.height), size, "{what}");
        let mask = shared_mask(scan, s, dpi);
        for r in tiling(size, side) {
            let (tile, _) = develop_rect(scan, s, 2.0, dpi, mask.as_ref(), r);
            assert_eq!(tile, crop(&whole, r), "{what}: rect {r:?}");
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
    fn rects_equal_the_whole_render_when_skewed() {
        let scan = grainy(96, 80, 4);
        for (deg, rotation) in [(3.5f32, 0), (-6.0, 1), (0.8, 2)] {
            let mut s = oriented(sharp(), rotation, rotation == 1);
            develop::set_skew(&mut s, deg);
            check(&scan, &s, 0.0, 24, &format!("skew {deg} r{rotation}"));
        }
    }

    #[test]
    fn rects_equal_the_whole_render_with_dust_repair() {
        let mut scan = grainy(120, 110, 5);
        let specks: Vec<_> = (0..10)
            .map(|i| (8 + (i * 23) % 100, 8 + i * 10, 1 + i % 3))
            .collect();
        add_specks(&mut scan, &specks);
        for detector in [DustDetector::Classic, DustDetector::Auto] {
            let mut s = oriented(sharp(), 1, false);
            develop::set_dust(
                &mut s,
                &Dust {
                    on: true,
                    level: 60,
                    grain: true,
                    detector,
                },
            );
            let marked = develop(&scan, &s, 2.0, 2400.0, false)
                .dust
                .unwrap()
                .marked();
            assert!(marked > 20, "{detector:?}: {marked} marked");
            check(&scan, &s, 2400.0, 40, &format!("{detector:?}"));
        }
    }
}
