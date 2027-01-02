//! Film base from the rebate: the clear, unexposed film between and around the frames that frame
//! detection (`detect.rs`) leaves outside the pictures. Its density is exactly what a negative
//! conversion divides out, so sampling it beats guessing the base from the clearest pixels
//! (which open light around the film, or a thin shadow, can fool).
//!
//! Works on the linear scan, in the units of `negative.rs` (values over full scale).

use crate::density::{DensityScale, PixelRect, density_cutoff};
use crate::detect::{self, DetectOptions};
use crate::image::Image;

/// The engines' scale (`negative.rs`). The densitometer's scanner density reads the same base
/// about 0.026 D denser, more with the pedestal; switching is a separate, measured change (#25).
const SCALE: DensityScale = DensityScale::full_scale();

/// Long side of the work copy, pixels.
const WORK_SIDE: usize = 1000;
/// First sample considered clipped for rebate sampling.
const CLIPPED: u16 = 16000;
/// Densest film taken for rebate (the holder mask and opaque areas are denser), D.
pub(crate) const MAX_D: f32 = 2.5;
/// Clearest film taken for rebate: denser than open light in at least one channel, D.
const OPEN_D: f32 = 0.06;
/// Width of the band above the clearest rebate that counts as base, summed D over 3 channels.
const BAND: f32 = 0.15;
/// Width of the rebate sampled around each picture, cm: the gap between frames and the film edge
/// beside them, not the neighbouring frames that show in a crop beyond it.
const REBATE_CM: f32 = 0.2;

/// Density of the holder in every channel, with the light that spills around its edges, D.
const HOLDER_D: f32 = 1.75;
/// How far the channel densities of the holder lie apart at most, D. Dense color negative film is
/// never this neutral: its base alone is about 0.5 D denser in blue than in red.
const HOLDER_SPREAD: f32 = 0.35;
/// How far the light spills over the edges of the holder and of open light, work pixels.
const SPILL: usize = 3;
/// The same for a fit that reads only a crop, where a thin line of holder left at the edge is
/// enough to set the density range: the soft edge can be less neutral than the holder.
const CROP_SPILL: usize = 2 * SPILL;

/// Which parts of a scan show film: not the holder, and not open light beside the film or in its
/// perforations.
pub(crate) struct FilmMask {
    film: Vec<bool>,
    /// Size of the mask, and of the scan it is for.
    size: (usize, usize),
    scan: (usize, usize),
}

impl FilmMask {
    /// Finds the film on a linear scan. The holder is dense, neutral and reaches the edge of the
    /// scan, so a dense highlight inside a picture stays film. All of the scan is film when
    /// nothing else is left.
    pub fn find(scan: &Image) -> FilmMask {
        FilmMask::with_spill(scan, SPILL)
    }

    /// [`FilmMask::find`] with `spill` work pixels left out around the holder and open light.
    fn with_spill(scan: &Image, spill: usize) -> FilmMask {
        let work = scan.downscale(WORK_SIDE);
        let (w, h) = (work.width, work.height);
        let density: Vec<[f32; 3]> = crate::negative::pixels(&work)
            .iter()
            .map(|p| p.map(|v| SCALE.density(f32::from(v))))
            .collect();
        let min = |d: &[f32; 3]| d.iter().copied().fold(f32::INFINITY, f32::min);
        let max = |d: &[f32; 3]| d.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let dense = |d: &[f32; 3]| min(d) > HOLDER_D && max(d) - min(d) < HOLDER_SPREAD;

        let mut other: Vec<bool> = density.iter().map(|d| max(d) < OPEN_D).collect();
        let mut next: Vec<usize> = (0..w * h)
            .filter(|i| i % w == 0 || i % w == w - 1 || i / w == 0 || i / w == h - 1)
            .collect();
        while let Some(i) = next.pop() {
            if other[i] || !dense(&density[i]) {
                continue;
            }
            other[i] = true;
            let (x, y) = (i % w, i / w);
            next.extend((x > 0).then(|| i - 1));
            next.extend((x + 1 < w).then_some(i + 1));
            next.extend((y > 0).then(|| i - w));
            next.extend((y + 1 < h).then_some(i + w));
        }

        let mut film = vec![true; w * h];
        for i in (0..w * h).filter(|&i| other[i]) {
            let (x, y) = (i % w, i / w);
            for yy in y.saturating_sub(spill)..(y + spill + 1).min(h) {
                film[yy * w + x.saturating_sub(spill)..yy * w + (x + spill + 1).min(w)].fill(false);
            }
        }
        if !film.contains(&true) {
            film.fill(true);
        }
        FilmMask {
            film,
            size: (w, h),
            scan: (scan.width, scan.height),
        }
    }

    /// Whether the scan's pixel shows film.
    pub fn is_film(&self, x: usize, y: usize) -> bool {
        let (w, h) = self.size;
        self.film[y * h / self.scan.1 * w + x * w / self.scan.0]
    }
}

/// The pixels of `scan` inside `rect` (fractions of it) that show film, when the holder or open
/// light takes up some of it ([`FilmMask`]). None when all of it is film, or nothing is left.
pub(crate) fn film_in(scan: &Image, rect: (f32, f32, f32, f32)) -> Option<Vec<[u16; 3]>> {
    let mask = FilmMask::with_spill(scan, CROP_SPILL);
    let r = PixelRect::from_fractions(rect, scan.width, scan.height);
    let film: Vec<[u16; 3]> = (r.y0..r.y1)
        .flat_map(|y| (r.x0..r.x1).map(move |x| (x, y)))
        .filter(|&(x, y)| mask.is_film(x, y))
        .map(|(x, y)| scan.pixel(x, y))
        .collect();
    (!film.is_empty() && film.len() < r.area()).then_some(film)
}

/// What sampling the film found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FilmSample {
    /// Base transmittance per channel (0..1 of full scale) when the rebate showed.
    pub base: Option<[f32; 3]>,
    /// The pixels of each picture found (inset from its edges), for fitting density ranges on
    /// pictures only. Empty when detection found none.
    pub pictures: Vec<Vec<[u16; 3]>>,
}

/// Finds the frames on a linear negative scan and samples the rebate around them. `size_cm` is
/// the image's size on the film (across, along), `nominal_cm` the holder's picture size if known.
pub fn sample(image: &Image, size_cm: (f32, f32), nominal_cm: Option<(f32, f32)>) -> FilmSample {
    let work = image.downscale(WORK_SIDE);
    if work.width < 8 || work.height < 8 || size_cm.0 <= 0.0 || size_cm.1 <= 0.0 {
        return FilmSample::default();
    }
    let found = detect::detect(
        &work,
        &DetectOptions {
            size_cm,
            positive: Some(false),
            nominal_cm,
        },
    );
    let (kx, ky) = (
        work.width as f32 / size_cm.0,
        work.height as f32 / size_cm.1,
    );
    // Blank frames are unexposed film too: they stay in the rebate.
    let found: Vec<Picture> = found
        .pictures()
        .map(|f| Picture {
            center: (f.center.0 * kx, f.center.1 * ky),
            size: (f.size.0 * kx, f.size.1 * ky),
            skew_deg: f.skew_deg,
        })
        .collect();
    let pictures = found
        .iter()
        .map(|p| region(&work, inset(p.bounds(), 0.03)))
        .filter(|r| !r.is_empty())
        .collect();
    FilmSample {
        base: rebate_base(&work, &found, (kx + ky) / 2.0),
        pictures,
    }
}

/// A picture on the work image, pixels: its center, size (across, along) and tilt (degrees,
/// clockwise as shown).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Picture {
    pub center: (f32, f32),
    pub size: (f32, f32),
    pub skew_deg: f32,
}

impl Picture {
    /// Whether a pixel center lies within the turned picture grown by `grow` pixels.
    fn contains(&self, x: usize, y: usize, grow: f32) -> bool {
        let (u, v) = self.local(x, y);
        u.abs() <= self.size.0 / 2.0 + grow && v.abs() <= self.size.1 / 2.0 + grow
    }

    /// A pixel center in the turned picture's frame: across and along from its center.
    fn local(&self, x: usize, y: usize) -> (f32, f32) {
        let (s, c) = self.skew_deg.to_radians().sin_cos();
        let (dx, dy) = (
            x as f32 + 0.5 - self.center.0,
            y as f32 + 0.5 - self.center.1,
        );
        (dx * c + dy * s, -dx * s + dy * c)
    }

    /// Which side of the turned picture a pixel center lies beyond: 0 left, 1 right, 2 top,
    /// 3 bottom.
    fn side(&self, x: usize, y: usize) -> usize {
        let (u, v) = self.local(x, y);
        if u.abs() - self.size.0 / 2.0 > v.abs() - self.size.1 / 2.0 {
            usize::from(u > 0.0)
        } else {
            2 + usize::from(v > 0.0)
        }
    }

    /// The axis-aligned box (left, top, width, height) inside the turned picture's middle: the
    /// picture less what its tilt moves in at the edges.
    fn bounds(&self) -> [f32; 4] {
        let t = self.skew_deg.to_radians().sin().abs();
        let (w, h) = (
            (self.size.0 - self.size.1 * t).max(1.0),
            (self.size.1 - self.size.0 * t).max(1.0),
        );
        [self.center.0 - w / 2.0, self.center.1 - h / 2.0, w, h]
    }
}

/// `b` (left, top, width, height) shrunk by `share` of its size on every side.
fn inset(b: [f32; 4], share: f32) -> [f32; 4] {
    let (dx, dy) = (b[2] * share, b[3] * share);
    [b[0] + dx, b[1] + dy, b[2] - 2.0 * dx, b[3] - 2.0 * dy]
}

/// Integer pixel bounds x0, y0, x1, y1 of a box, clamped to the image.
fn px_bounds(img: &Image, b: [f32; 4]) -> (usize, usize, usize, usize) {
    let c = |v: f32, n: usize| (v.max(0.0) as usize).min(n);
    (
        c(b[0].floor(), img.width),
        c(b[1].floor(), img.height),
        c((b[0] + b[2]).ceil(), img.width),
        c((b[1] + b[3]).ceil(), img.height),
    )
}

/// The pixels inside a box.
fn region(img: &Image, b: [f32; 4]) -> Vec<[u16; 3]> {
    let (x0, y0, x1, y1) = px_bounds(img, b);
    let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0));
    for y in y0..y1 {
        for x in x0..x1 {
            out.push(img.pixel(x, y));
        }
    }
    out
}

/// The same rejection rules as film_density on the engines' scale, for a whole fit.
pub(crate) fn film_filter() -> impl Fn([u16; 3]) -> bool {
    let dark = density_cutoff(|v| SCALE.density(f32::from(v)) > MAX_D);
    let open = density_cutoff(|v| SCALE.density(f32::from(v)) >= OPEN_D);
    move |[r, g, b]| {
        let min = u32::from(r.min(g).min(b));
        min >= dark && min < open && r.max(g).max(b) < CLIPPED
    }
}

/// Summed density of a pixel when it can be film base: unclipped, not open light, not opaque.
fn film_density(p: [u16; 3], scale: DensityScale) -> Option<f32> {
    if p.iter().any(|&v| v >= CLIPPED) {
        return None;
    }
    let d = p.map(|v| scale.density(f32::from(v)));
    if d.iter().all(|&x| x < OPEN_D) || d.iter().any(|&x| x > MAX_D) {
        return None;
    }
    Some(d.iter().sum())
}

/// Film base sampled from a linear image in a band of [`REBATE_CM`] around the pictures (work
/// pixels, `px_per_cm` of them per cm on the film). None when too little rebate shows or what
/// shows does not look like base: it must be one clear, even population, and no denser than the
/// clearest picture areas.
pub fn rebate_base(img: &Image, pictures: &[Picture], px_per_cm: f32) -> Option<[f32; 3]> {
    rebate_base_on(img, pictures, px_per_cm, SCALE)
}

/// [`rebate_base`] with densities and the returned transmittance on `scale`.
fn rebate_base_on(
    img: &Image,
    pictures: &[Picture],
    px_per_cm: f32,
    scale: DensityScale,
) -> Option<[f32; 3]> {
    if pictures.is_empty() {
        return None;
    }
    // Grown a little so the pictures' soft edges stay out (a rebate can be under a millimeter).
    let grow = |p: &Picture| (p.size.0.min(p.size.1) * 0.004).max(2.0);
    let band = REBATE_CM * px_per_cm;
    let inside = |x: usize, y: usize| pictures.iter().any(|p| p.contains(x, y, grow(p)));
    // Film within the band of a picture, with the picture side it lies on (picture * 4 + side).
    let mut film: Vec<(f32, [u16; 3], usize)> = Vec::new();
    for y in 0..img.height {
        for x in 0..img.width {
            if inside(x, y) {
                continue;
            }
            let Some(i) = pictures
                .iter()
                .position(|p| p.contains(x, y, grow(p) + band))
            else {
                continue;
            };
            let p = img.pixel(x, y);
            if let Some(s) = film_density(p, scale) {
                film.push((s, p, i * 4 + pictures[i].side(x, y)));
            }
        }
    }
    let total = img.width * img.height;
    let enough = (total / 500).max(100);
    if film.len() < enough {
        return None;
    }
    film.sort_by(|a, b| a.0.total_cmp(&b.0));
    // The clearest few percent (pinholes and dust holes are clearer still), then what lies close
    // to them. Each side of a picture is its own stretch of film (the gap to the next frame, or
    // the film edge): one that is mostly near that clearest film is rebate, edge print the rest;
    // one that is mostly denser (a neighbouring frame in the crop, fogged edges) is left out.
    let lo = film[film.len() * 3 / 100].0;
    let is_near = |f: &(f32, [u16; 3], usize)| f.0 < lo + BAND;
    let mut sides = vec![(0usize, 0usize); pictures.len() * 4];
    for f in &film {
        sides[f.2].0 += 1;
        sides[f.2].1 += usize::from(is_near(f));
    }
    let near: Vec<[u16; 3]> = film
        .iter()
        .filter(|f| is_near(f) && sides[f.2].1 * 5 >= sides[f.2].0)
        .map(|f| f.1)
        .collect();
    if near.len() < enough {
        return None;
    }
    let base: [u16; 3] = std::array::from_fn(|c| {
        let mut v: Vec<u16> = near.iter().map(|p| p[c]).collect();
        v.sort_unstable();
        v[v.len() / 2]
    });
    let base_sum: f32 = base.map(|v| scale.density(f32::from(v))).iter().sum();
    // Base is the clearest film there is: pictures may only reach it in their deepest shadows.
    let mut clearer = 0usize;
    let mut picture = 0usize;
    for p in pictures {
        let (x0, y0, x1, y1) = px_bounds(img, inset(p.bounds(), 0.03));
        for y in y0..y1 {
            for x in x0..x1 {
                if let Some(s) = film_density(img.pixel(x, y), scale) {
                    picture += 1;
                    clearer += usize::from(s < base_sum - 0.06);
                }
            }
        }
    }
    if picture > 0 && clearer * 100 > picture {
        return None;
    }
    Some(base.map(|v| scale.transmittance(f32::from(v))))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Transmittance of a color negative: orange base, then `d` more density in every channel.
    const BASE: [f32; 3] = [0.70, 0.45, 0.22];

    /// The holder around the film and open light are not film; a dense neutral spot inside the
    /// film is.
    #[test]
    fn the_film_mask_leaves_out_the_holder_and_open_light() {
        let mut img = Image::new(100, 80);
        for y in 0..80 {
            for x in 0..100 {
                let t = match (x, y) {
                    (0..15, _) => [0.004, 0.003, 0.003],
                    (90.., _) => [0.98; 3],
                    (50..56, 40..46) => [0.004, 0.003, 0.003],
                    _ => BASE,
                };
                img.data[(y * 100 + x) * 3..][..3].copy_from_slice(&px(t));
            }
        }
        let mask = FilmMask::find(&img);
        assert!(!mask.is_film(5, 40) && !mask.is_film(95, 40));
        assert!(!mask.is_film(17, 40), "light spills over the edge");
        assert!(mask.is_film(25, 40) && mask.is_film(80, 40) && mask.is_film(52, 42));
        let holder = Image::from_interleaved(4, px([0.003; 3]).repeat(4));
        assert!(FilmMask::find(&holder).is_film(0, 0), "never nothing");
    }

    #[test]
    fn a_crop_leaves_the_soft_edge_of_the_holder_out() {
        // Holder, its soft edge (too far from neutral to count as holder), then film.
        let (holder, edge, film) = (
            px([0.003; 3]),
            px([0.009, 0.005, 0.003]),
            px([0.3, 0.1, 0.05]),
        );
        let row: Vec<u16> = (0..100)
            .flat_map(|x| match x {
                0..10 => holder,
                10..15 => edge,
                _ => film,
            })
            .collect();
        let scan = Image::from_interleaved(100, row.repeat(50));
        let kept = film_in(&scan, (0.0, 0.0, 1.0, 1.0)).unwrap();
        assert!(kept.len() > 80 * 50 && kept.iter().all(|&p| p == film));
        assert_eq!(film_in(&scan, (0.3, 0.0, 1.0, 1.0)), None, "only film");
    }

    #[test]
    fn film_filter_matches_density_checks_at_every_level() {
        let keep = film_filter();
        for v in 0..=u16::MAX {
            for p in [[v; 3], [v, 1000, 15000], [15000, v, 15000]] {
                assert_eq!(keep(p), film_density(p, SCALE).is_some(), "{p:?}");
            }
        }
    }

    fn picture(b: [f32; 4]) -> Picture {
        Picture {
            center: (b[0] + b[2] / 2.0, b[1] + b[3] / 2.0),
            size: (b[2], b[3]),
            skew_deg: 0.0,
        }
    }

    fn px(t: [f32; 3]) -> [u16; 3] {
        t.map(|v| (v * 16383.0).round() as u16)
    }

    /// A strip 2.4 cm across and 9 cm along at 100 px/cm with two pictures, rebate around them,
    /// open light at the sides and the holder mask at the ends.
    fn strip() -> (Image, [[f32; 4]; 2]) {
        let (w, h) = (300, 900);
        let mut img = Image::new(w, h);
        let pics = [[38.0, 60.0, 224.0, 340.0], [38.0, 480.0, 224.0, 340.0]];
        for y in 0..h {
            for x in 0..w {
                let t = if !(20..280).contains(&x) {
                    [1.2; 3] // open light (clips)
                } else if !(20..880).contains(&y) {
                    [0.001; 3] // holder mask
                } else if let Some(p) = pics.iter().find(|p| {
                    (x as f32) >= p[0]
                        && (x as f32) < p[0] + p[2]
                        && (y as f32) >= p[1]
                        && (y as f32) < p[1] + p[3]
                }) {
                    // Picture: a ramp of density over base, never as clear as the base.
                    let d = 0.15 + 1.6 * ((x as f32 - p[0]) / p[2]);
                    let k = 10f32.powf(-d);
                    std::array::from_fn(|c| BASE[c] * k)
                } else {
                    BASE
                };
                let v = px(t.map(|v| v.min(1.0)));
                img.row_mut(y)[x * 3..x * 3 + 3].copy_from_slice(&v);
            }
        }
        (img, pics)
    }

    #[test]
    fn base_comes_from_the_rebate_not_open_light() {
        let (img, pics) = strip();
        let base = rebate_base(&img, &pics.map(picture), 100.0).expect("rebate");
        for c in 0..3 {
            assert!((base[c] - BASE[c]).abs() < 0.005, "{base:?}");
        }
    }

    #[test]
    fn densitometer_and_rebate_agree_on_the_scanner_scale() {
        use crate::density::Densitometer;
        let (img, pics) = strip();
        let base = rebate_base_on(&img, &pics.map(picture), 100.0, DensityScale::scanner())
            .expect("rebate");
        // A plain stretch of rebate between the two pictures.
        let reading = Densitometer::default().point(&img, 150, 440, 3);
        for c in 0..3 {
            let d = crate::density::from_transmittance(base[c]);
            assert!(
                (d - reading[c].d).abs() < 1e-4,
                "{c}: {d} vs {:?}",
                reading[c]
            );
        }
    }

    /// One picture of a crop at 100 px/cm that also holds slivers of the neighbouring frames above
    /// and below (#435): open light, then a thin rebate above the picture (1.5 mm), a thinner one
    /// below (1 mm), and fogged film edges at the sides. The slivers and fogged edges are most of
    /// the film outside the picture; the base still comes from the rebate.
    #[test]
    fn base_comes_from_the_rebate_beside_neighbouring_frames() {
        let (w, h) = (600, 520);
        let pic = [40.0, 60.0, 520.0, 400.0];
        let over = |d: f32| -> [f32; 3] { std::array::from_fn(|c| BASE[c] * 10f32.powf(-d)) };
        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let xf = x as f32 / w as f32;
                let t = if !(30..470).contains(&y) {
                    over(0.5 + 0.4 * xf) // a neighbouring frame
                } else if y < 45 {
                    [1.2; 3] // open light between the frames (clips)
                } else if !(40..560).contains(&x) {
                    over(0.3) // fogged film edge
                } else if (60..460).contains(&y) {
                    over(0.15 + 1.6 * (x as f32 - pic[0]) / pic[2]) // the picture
                } else {
                    BASE
                };
                let v = px(t.map(|v| v.min(1.0)));
                img.row_mut(y)[x * 3..x * 3 + 3].copy_from_slice(&v);
            }
        }
        let base = rebate_base(&img, &[picture(pic)], 100.0).expect("rebate");
        for c in 0..3 {
            assert!((base[c] - BASE[c]).abs() < 0.005, "{base:?}");
        }
    }

    #[test]
    fn no_rebate_when_the_boxes_cover_everything_but_picture() {
        let (img, _) = strip();
        // A "frame" covering only part of a picture: what lies around it is picture, denser
        // than the clearest picture areas inside the box.
        let boxes = [[38.0, 60.0, 60.0, 340.0]];
        let crop = region(&img, [38.0, 60.0, 224.0, 340.0]);
        let img = Image::from_interleaved(224, crop.iter().flatten().copied().collect());
        assert_eq!(
            rebate_base(&img, &boxes.map(|b| picture([0.0, 0.0, b[2], b[3]])), 100.0),
            None
        );
    }

    #[test]
    fn sample_finds_pictures_and_base_on_a_strip() {
        let (img, _) = strip();
        let s = sample(&img, (3.0, 9.0), None);
        assert_eq!(s.pictures.len(), 2, "{:?}", s.pictures.len());
        let base = s.base.expect("rebate");
        for c in 0..3 {
            assert!((base[c] - BASE[c]).abs() < 0.005, "{base:?}");
        }
    }

    #[test]
    fn classic_levels_come_from_the_pictures_not_open_light() {
        use crate::develop::{self, EngineKind, FitHints};
        use crate::workflow::default_setting;
        let (img, _) = strip();
        let base = default_setting(crate::develop::Film::ColorNegative);
        let levels = |s: &crate::settings::ImageSetting| {
            (
                s.correction.shadow4().to_vec(),
                s.correction.highlight4().to_vec(),
            )
        };
        let hints = FitHints {
            size_cm: Some((3.0, 9.0)),
            ..Default::default()
        };
        let fitted =
            develop::fit_with(base.clone(), EngineKind::Classic, &img, true, hints).unwrap();
        let whole = develop::fit(base.clone(), EngineKind::Classic, &img, true).unwrap();

        let found = sample(&img.downscale(1024), (3.0, 9.0), None);
        let data: Vec<u16> = found.pictures.iter().flatten().flatten().copied().collect();
        let mut pictures = base.correction.clone();
        crate::pipeline::auto_levels(
            &mut pictures,
            &Image::from_interleaved(data.len() / 3, data),
        );

        assert_eq!(levels(&fitted).0, pictures.shadow4().to_vec());
        assert_eq!(levels(&fitted).1, pictures.highlight4().to_vec());
        assert_ne!(
            levels(&fitted),
            levels(&whole),
            "open light should move the whole-image fit"
        );
    }

    /// A fit that finds a strip's pictures puts them on an automatic roll; Fit roll makes an
    /// explicit one; a roll stored without the flag reads as automatic (#319).
    #[test]
    fn automatic_and_explicit_rolls_are_told_apart() {
        use crate::develop::{self, EngineKind, FitHints};
        use crate::workflow::default_setting;
        let (img, _) = strip();
        let hints = FitHints {
            size_cm: Some((3.0, 9.0)),
            ..Default::default()
        };
        let base = default_setting(crate::develop::Film::ColorNegative);
        let mut s = develop::fit_with(base, EngineKind::Print, &img, true, hints).unwrap();
        let p = develop::negative_params(&s).unwrap();
        let roll = p.roll.clone().expect("a strip fit is a roll");
        assert_eq!((roll.frames, roll.explicit), (2, false));
        assert!(!format!("{:?}", s.extra).contains("Explicit"));

        assert!(develop::join_roll(&mut s, "R1", 2, &p, true));
        let roll = develop::negative_params(&s).unwrap().roll.unwrap();
        assert!(roll.explicit);
        // The flag survives the plist the 3F stores.
        let back: crate::negative::Roll =
            plist::from_value(&plist::to_value(&roll).unwrap()).unwrap();
        assert!(back.explicit);
    }
}
