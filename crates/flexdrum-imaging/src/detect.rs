//! Frame detection on a preview: finds the pictures on the film (one on a sheet or a single
//! frame, several along a strip), measures their skew, and proposes crops.
//!
//! Works on the linear preview (`density.rs` scale). Steps:
//!
//! 1. A work copy at most [`WORK_SIDE`] pixels long, box filtered with exact pixel coverage, as
//!    transmittance per channel and density.
//! 2. Background: open light (no film), the film's rebate (a negative's base, or the dense
//!    unexposed base of slide film) and the holder mask. Everything else is picture.
//! 3. The pictures' extent across the film from the column profile of picture pixels, then the
//!    frames along it. A strip says itself how long its pictures are ([`strip`]), whatever the
//!    holder is named for. Where it does not (one picture, or no clear answer), frames come from
//!    the row profile: gaps are rows of background across the whole width, and the holder's
//!    nominal frame size, when known, splits frames whose gap does not show and joins halves of a
//!    frame split by a dark band.
//! 4. Each frame's four edges at sub-pixel precision (the step in transmittance, located by
//!    its centroid), a robust line through each; skew from the edges' angles. Frames on one strip
//!    share the strip's skew.
//! 5. A side that got no line ends in picture as clear as the base (or as dense as a slide's
//!    rebate). Averaged along the whole side, the faint straight step to the real rebate still
//!    shows ([`faint_edge`]); failing that, the picture's known size gives the side. Without a
//!    size from the holder, the strip's own frames or spacing can name the film format.
//!
//! Film and frames run along the image's y axis, as the scanner reads them (the drum direction).
//! Skew is degrees, positive when the picture is turned clockwise as shown (y down).

use crate::density::{self, DensityScale};
use crate::helpers::{Pages, percentile};
use crate::image::Image;
use crate::strip;

/// Long side of the work copy, pixels.
pub const WORK_SIDE: usize = 1400;

/// What detection knows besides the pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DetectOptions {
    /// Size of the image on the film, cm (across, along).
    pub size_cm: (f32, f32),
    /// Slide film (dense rebate); None decides from the image.
    pub positive: Option<bool>,
    /// The holder's nominal picture size (across, along), cm, when known.
    pub nominal_cm: Option<(f32, f32)>,
}

impl DetectOptions {
    /// The options the app and `flexctl` both detect with: the holder's frame name gives the
    /// nominal picture size, except that a DX code on the film (`dx_35mm`) means 35 mm pictures
    /// whatever holder carries the strip.
    pub fn for_film(
        size_cm: (f32, f32),
        positive: bool,
        frame_name: Option<&str>,
        dx_35mm: bool,
    ) -> Self {
        DetectOptions {
            size_cm,
            positive: Some(positive),
            nominal_cm: if dx_35mm {
                Some(crate::dx::PICTURE_CM)
            } else {
                frame_name.and_then(nominal_from_name)
            },
        }
    }
}

/// One picture found on the film.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoundFrame {
    /// Center, cm from the image's top-left.
    pub center: (f32, f32),
    /// Size of the picture itself (across, along), cm, before its skew.
    pub size: (f32, f32),
    /// Tilt, degrees, clockwise as shown.
    pub skew_deg: f32,
    /// 0..1: how clearly its edges and gaps showed.
    pub confidence: f32,
    /// A frame-sized stretch of plain film between pictures (an unexposed frame).
    pub blank: bool,
}

impl FoundFrame {
    /// The axis-aligned box around the picture grown by `margin_cm` on every side (negative
    /// trims inside the picture), as (left, top, width, height) cm.
    pub fn bounds(&self, margin_cm: f32) -> [f32; 4] {
        let (w, h) = (
            (self.size.0 + 2.0 * margin_cm).max(0.01),
            (self.size.1 + 2.0 * margin_cm).max(0.01),
        );
        let (bw, bh) = crate::straighten::outer_size(w, h, self.skew_deg);
        [self.center.0 - bw / 2.0, self.center.1 - bh / 2.0, bw, bh]
    }

    /// Moves one side outward by `out` cm, along the frame's own axes.
    fn move_side(&mut self, side: Side, out: f32) {
        let (s, c) = self.skew_deg.to_radians().sin_cos();
        let half = out / 2.0;
        let (du, dv) = match side {
            Side::Top => (0.0, -half),
            Side::Bottom => (0.0, half),
            Side::Left => (-half, 0.0),
            Side::Right => (half, 0.0),
        };
        self.center.0 += du * c - dv * s;
        self.center.1 += du * s + dv * c;
        match side {
            Side::Top | Side::Bottom => self.size.1 += out,
            Side::Left | Side::Right => self.size.0 += out,
        }
    }
}

/// What detection found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Detection {
    /// Pictures top to bottom along the film.
    pub frames: Vec<FoundFrame>,
    /// Whether the film was taken for slide film.
    pub positive: bool,
}

impl Detection {
    /// The exposed frames (blank ones left out).
    pub fn pictures(&self) -> impl Iterator<Item = &FoundFrame> {
        self.frames.iter().filter(|f| !f.blank)
    }
}

/// Edge step thresholds, density units.
const OPEN_D: f32 = 0.06;
const BASE_TOL: f32 = 0.10;
/// Confidence kept per side of a picture with no edge found inside the scan.
const OPEN_SIDE: f32 = 0.6;
/// Skews of separate edges that agree within this make one measurement, degrees.
const AGREE_DEG: f32 = 0.35;

/// The work copy and its classification.
struct Map {
    w: usize,
    h: usize,
    /// cm per work pixel across (x) and along (y).
    sx: f32,
    sy: f32,
    /// Transmittance per channel.
    t: Pages<[f32; 3]>,
    /// How far each pixel is from the background, density units (0 for background).
    e: Pages<f32>,
    pic: Vec<bool>,
}

impl Map {
    fn build(image: &Image, opts: &DetectOptions) -> (Map, bool) {
        let long = image.width.max(image.height).max(1);
        let k = (WORK_SIDE as f32 / long as f32).min(1.0);
        let w = ((image.width as f32 * k).round() as usize).max(1);
        let h = ((image.height as f32 * k).round() as usize).max(1);
        let scale = DensityScale::scanner();
        // In place of the resampled copy.
        let mut t = area_resample(image, w, h);
        for v in t.iter_mut() {
            *v = v.map(|x| scale.transmittance(x).min(1.2));
        }
        let mut d = Pages::copy_of(&t);
        for v in d.iter_mut() {
            *v = v.map(|x| density::from_transmittance(x).clamp(0.0, 4.0));
        }
        let mean = |p: &[f32; 3]| (p[0] + p[1] + p[2]) / 3.0;
        let open = |p: &[f32; 3]| p.iter().all(|&x| x < OPEN_D);
        let positive = opts.positive.unwrap_or_else(|| {
            let dense = d.iter().filter(|p| mean(p) > 2.2).count();
            dense * 6 > d.len()
        });
        let rebate = if positive {
            // Slide rebate and the holder mask are the densest things on the film.
            let mut m: Vec<f32> = d.iter().filter(|p| !open(p)).map(mean).collect();
            [percentile(&mut m, 0.97).unwrap_or(3.0); 3]
        } else {
            negative_base(&d, w)
        };
        drop(d);
        let mut map = Map {
            w,
            h,
            sx: opts.size_cm.0 / w as f32,
            sy: opts.size_cm.1 / h as f32,
            e: Pages::<f32>::zeroed(t.len()),
            t,
            pic: Vec::new(),
        };
        map.classify(positive, rebate);
        (map, positive)
    }

    /// Tells picture from background, given the density of the film's rebate.
    fn classify(&mut self, positive: bool, rebate: [f32; 3]) {
        let mean = |p: &[f32; 3]| (p[0] + p[1] + p[2]) / 3.0;
        let open = |p: &[f32; 3]| p.iter().all(|&x| x < OPEN_D);
        let floor = (mean(&rebate) - 0.45).max(1.4);
        for (e, t) in self.e.iter_mut().zip(self.t.iter()) {
            let p = &t.map(|x| density::from_transmittance(x).clamp(0.0, 4.0));
            *e = if open(p) {
                0.0
            } else if positive {
                (floor - mean(p)).max(0.0)
            } else if mean(p) > 2.5 {
                0.0
            } else {
                let dist = (0..3).map(|c| (p[c] - rebate[c]).abs()).fold(0.0, f32::max);
                (dist - BASE_TOL).max(0.0)
            };
        }
        // Mixed pixels where dense film meets open light look like picture; an opening (3x3
        // erosion, then dilation) drops such lines, two pixels thin at most.
        let pic: Vec<bool> = self.e.iter().map(|&v| v > 0.0).collect();
        self.pic = open3(&pic, self.w, self.h);
    }

    fn pic(&self, x: usize, y: usize) -> bool {
        self.pic[y * self.w + x]
    }

    /// Share of picture pixels in each column over rows `y0..y1`.
    fn col_profile(&self, y0: usize, y1: usize) -> Vec<f32> {
        let n = (y1 - y0).max(1) as f32;
        (0..self.w)
            .map(|x| (y0..y1).filter(|&y| self.pic(x, y)).count() as f32 / n)
            .collect()
    }

    /// Share of picture pixels in each row over columns `x0..x1`.
    fn row_profile(&self, x0: usize, x1: usize) -> Vec<f32> {
        let n = (x1 - x0).max(1) as f32;
        (0..self.h)
            .map(|y| (x0..x1).filter(|&x| self.pic(x, y)).count() as f32 / n)
            .collect()
    }
}

/// Morphological opening of a mask with a 3x3 square.
fn open3(m: &[bool], w: usize, h: usize) -> Vec<bool> {
    let pass = |src: &[bool], keep_if_all: bool| -> Vec<bool> {
        let mut out = vec![false; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut all = true;
                let mut any = false;
                for yy in y.saturating_sub(1)..(y + 2).min(h) {
                    for xx in x.saturating_sub(1)..(x + 2).min(w) {
                        let v = src[yy * w + xx];
                        all &= v;
                        any |= v;
                    }
                }
                out[y * w + x] = if keep_if_all { all } else { any };
            }
        }
        out
    };
    pass(&pass(m, true), false)
}

/// The density of a negative's base: the clearest film that is not open light.
fn negative_base(d: &[[f32; 3]], w: usize) -> [f32; 3] {
    let open = |i: usize| d.get(i).is_some_and(|p| p.iter().all(|&x| x < OPEN_D));
    // Pixels next to open light are partly open (the film's edge, perforations): too clear.
    let next_to_open =
        |i: usize| open(i.wrapping_sub(1)) || open(i + 1) || open(i.wrapping_sub(w)) || open(i + w);
    let is_film = |i: usize| {
        let p = &d[i];
        p.iter().any(|&x| x >= OPEN_D) && p.iter().all(|&x| x < 2.5) && !next_to_open(i)
    };
    // Indices, in pages of their own and sorted in place (#186): what is picked below does not
    // depend on the order of equal sums.
    let mut film = Pages::<u32>::zeroed((0..d.len()).filter(|&i| is_film(i)).count());
    for (o, i) in film.iter_mut().zip((0..d.len()).filter(|&i| is_film(i))) {
        *o = i as u32;
    }
    if film.is_empty() {
        return [0.0; 3];
    }
    let sum = |i: u32| {
        let p = &d[i as usize];
        p[0] + p[1] + p[2]
    };
    film.sort_unstable_by(|&a, &b| sum(a).total_cmp(&sum(b)));
    // The clearest few percent, then the median of what lies close to them.
    let lo = d[film[(film.len() as f32 * 0.03) as usize] as usize];
    let lo_sum = lo[0] + lo[1] + lo[2];
    let near = &film[..film.partition_point(|&i| sum(i) < lo_sum + 0.15)];
    let mut base = [0.0; 3];
    for (c, b) in base.iter_mut().enumerate() {
        let mut v = Pages::<f32>::zeroed(near.len());
        for (o, &i) in v.iter_mut().zip(near) {
            *o = d[i as usize][c];
        }
        *b = percentile(&mut v, 0.5).unwrap_or(lo[c]);
    }
    base
}

/// Box filter to `w` x `h` with exact fractional pixel coverage, so a sharp edge keeps its
/// sub-pixel position in the mixed pixel's value.
fn area_resample(img: &Image, w: usize, h: usize) -> Pages<[f32; 3]> {
    let taps = |n_in: usize, n_out: usize| -> Vec<Vec<(usize, f32)>> {
        let k = n_in as f32 / n_out as f32;
        (0..n_out)
            .map(|o| {
                let (a, b) = (o as f32 * k, (o + 1) as f32 * k);
                let mut t = Vec::new();
                let mut i = a.floor() as usize;
                while (i as f32) < b && i < n_in {
                    let cover = (b.min(i as f32 + 1.0) - a.max(i as f32)).max(0.0);
                    if cover > 0.0 {
                        t.push((i, cover / k));
                    }
                    i += 1;
                }
                t
            })
            .collect()
    };
    let (tx, ty) = (taps(img.width, w), taps(img.height, h));
    // Columns first, per input row, each row then added to the output rows it covers (in input
    // order, as a pass over all of them would), so no column-reduced copy is held.
    let mut into: Vec<Vec<(usize, f32)>> = vec![Vec::new(); img.height];
    for (oy, t) in ty.iter().enumerate() {
        for &(iy, k) in t {
            into[iy].push((oy, k));
        }
    }
    let mut row = vec![[0f32; 3]; w];
    let mut out = Pages::<[f32; 3]>::zeroed(w * h);
    for (y, into) in into.iter().enumerate() {
        let r = img.row(y);
        for (acc, t) in row.iter_mut().zip(&tx) {
            *acc = [0f32; 3];
            for &(i, k) in t {
                for c in 0..3 {
                    acc[c] += k * f32::from(r[i * 3 + c]);
                }
            }
        }
        for &(oy, k) in into {
            for (o, s) in out[oy * w..(oy + 1) * w].iter_mut().zip(&row) {
                for c in 0..3 {
                    o[c] += k * s[c];
                }
            }
        }
    }
    out
}

/// A run of indices `a..b`.
type Run = (usize, usize);

/// Runs where `p` stays above `lo`, each holding at least one value above `hi`.
fn runs(p: &[f32], hi: f32, lo: f32) -> Vec<Run> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < p.len() {
        if p[i] > lo {
            let a = i;
            let mut peak = false;
            while i < p.len() && p[i] > lo {
                peak |= p[i] > hi;
                i += 1;
            }
            if peak {
                out.push((a, i));
            }
        } else {
            i += 1;
        }
    }
    out
}

/// The span of `p` above half its peak, bridging dips shorter than `bridge`: the longest such
/// span.
fn main_span(p: &[f32], bridge: usize) -> Option<Run> {
    let peak = p.iter().copied().fold(0.0, f32::max);
    if peak <= 0.02 {
        return None;
    }
    let mut r = runs(p, peak * 0.5, peak * 0.5);
    let mut merged: Vec<Run> = Vec::new();
    for s in r.drain(..) {
        match merged.last_mut() {
            Some(last) if s.0 - last.1 <= bridge => last.1 = s.1,
            _ => merged.push(s),
        }
    }
    merged.into_iter().max_by_key(|s| s.1 - s.0)
}

fn smooth(p: &[f32], r: usize) -> Vec<f32> {
    (0..p.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(r), (i + r + 1).min(p.len()));
            p[a..b].iter().sum::<f32>() / (b - a) as f32
        })
        .collect()
}

/// Finds the frames on a preview.
pub fn detect(image: &Image, opts: &DetectOptions) -> Detection {
    if image.width < 8 || image.height < 8 {
        return Detection::default();
    }
    let (mut map, positive) = Map::build(image, opts);
    // Across: where pictures are, over the whole length.
    let cols = smooth(&map.col_profile(0, map.h), 1);
    let bridge_x = (map.w / 30).max(2);
    let Some((x0, x1)) = main_span(&cols, bridge_x) else {
        return Detection {
            frames: Vec::new(),
            positive,
        };
    };
    // Along: the strip's own evidence of how long its pictures are beats a holder that says
    // otherwise.
    let width = (x1 - x0) as f32 * map.sx;
    let usual: Vec<f32> = formats_as_wide(width)
        .map(|f| f.0)
        .chain(opts.nominal_cm)
        .map(|f| f.1)
        .collect();
    let strip = strip::divide(
        &strip::Film {
            t: &map.t,
            width: map.w,
            cols: (x0, x1),
            pixel: (map.sx, map.sy),
            positive,
        },
        &usual,
        opts.nominal_cm.map(|n| n.1),
    );
    if let Some(s) = &strip {
        map.classify(positive, s.rebate);
    }
    // Unsmoothed: a gap may be only a few pixels long.
    let rows = map.row_profile(x0, x1);
    // The length the pictures share, where the strip shows the whole of them.
    let mut shared = None;
    let (segs, nominal_cm) = if let Some(s) = strip {
        let (size, whole) = size_on_strip(&s, width, map.sy, opts.nominal_cm);
        shared = whole.then_some(s.length);
        (s.runs, Some(size))
    } else {
        let segs = runs(&rows, 0.35, 0.12);
        let nominal = format_of_strip(&segs, width, map.sy, opts.nominal_cm)
            .or(opts.nominal_cm)
            .filter(|n| n.0 > 0.0 && n.1 > 0.0);
        let along = nominal.map(|n| n.1 / map.sy);
        (merge_and_split(segs, &rows, along, map.sy), nominal)
    };
    let mut frames: Vec<FoundFrame> = Vec::new();
    let mut edges: Vec<Option<f32>> = Vec::new();
    let mut support: Vec<[f32; 4]> = Vec::new();
    let mut ends: Vec<(f32, f32)> = Vec::new();
    for &(y0, y1) in &segs {
        let cols = smooth(&map.col_profile(y0, y1), 1);
        let Some(span) = main_span(&cols, bridge_x) else {
            continue;
        };
        let ((fx0, fx1), within) = without_film_edge(&map, positive, (y0, y1), &cols, span);
        let gap_clear = gap_clarity(&rows, y0, y1);
        let (f, skew, sides) = fit_frame(&map, (fx0, y0, fx1, y1), within, gap_clear);
        frames.push(f);
        edges.push(skew);
        support.push(sides);
        ends.push((y0 as f32 * map.sy, y1 as f32 * map.sy));
    }
    share_strip_skew(&mut frames, &edges);
    // The fitted edges place a picture's ends better than the strip's division does.
    if let Some(length) = &mut shared {
        let mut fitted: Vec<f32> = frames.iter().map(|f| f.size.1).collect();
        let mid = percentile(&mut fitted, 0.5).unwrap_or(*length);
        let same = fitted.iter().filter(|l| (**l / mid - 1.0).abs() < 0.015);
        if same.count() * 2 > fitted.len() && (mid / *length - 1.0).abs() < 0.06 {
            *length = mid;
        }
        for (f, ends) in frames.iter_mut().zip(&ends) {
            use_strip_ends(f, *ends, *length);
        }
    }
    recover_open_sides(&map, positive, &mut frames, &mut support, nominal_cm);
    align_strip_sides(&mut frames, shared.and(nominal_cm).map(|n| n.0));
    let typical = nominal_cm.map(|n| n.1).or_else(|| {
        let mut l: Vec<f32> = frames.iter().map(|f| f.size.1).collect();
        (l.len() >= 3).then(|| percentile(&mut l, 0.5)).flatten()
    });
    // On a strip that shows the whole length, a shorter picture is cut off by the film's end.
    if let Some(len) = typical.filter(|_| shared.is_none()) {
        // A holder that expects more than what was found says less for the frame than a strip
        // whose own pictures do.
        let keep = if opts.nominal_cm.is_some() { 0.5 } else { 0.7 };
        complete_along(&map, positive, &mut frames, &support, (len, keep));
    }
    if let Some(n) = nominal_cm {
        for f in &mut frames {
            f.confidence *= size_fit(f.size, n);
        }
    }
    if let Some(length) = shared {
        trust_alike(&mut frames, (nominal_cm.map(|n| n.0), length));
    }
    add_blank_frames(&mut frames);
    Detection { frames, positive }
}

/// The formats that a picture `width` cm across may have: a dark side can hide part of it, but
/// not most of it.
fn formats_as_wide(width: f32) -> impl Iterator<Item = &'static ((f32, f32), (f32, f32))> {
    FORMATS
        .iter()
        .filter(move |f| (0.5..1.05).contains(&(width / f.0.0)))
}

/// The size of the pictures on a divided strip, and whether the strip shows their whole length:
/// a camera format's where one fits, else as measured.
fn size_on_strip(
    strip: &strip::Strip,
    width: f32,
    sy: f32,
    given: Option<(f32, f32)>,
) -> ((f32, f32), bool) {
    let length = strip.length;
    let mut pitch: Vec<f32> = strip
        .runs
        .windows(2)
        .map(|r| (r[1].0 - r[0].0) as f32 * sy)
        .collect();
    let least = pitch.iter().copied().fold(f32::MAX, f32::min);
    // With an unexposed picture between, the distance says nothing about the length.
    pitch.retain(|p| *p < length * 1.9);
    let usual = percentile(&mut pitch, 0.5).unwrap_or(0.0);
    let off = |f: &(f32, f32)| (length / f.1 - 1.0).abs();
    // Spaced much wider than its length allows, it is a longer picture cut short.
    let format = formats_as_wide(width)
        .filter(|(f, room)| usual <= f.1 + room.1 * 1.3)
        .map(|f| f.0)
        .filter(|f| off(f) < 0.05)
        .min_by(|a, b| off(a).total_cmp(&off(b)));
    if let Some(f) = format {
        return (f, true);
    }
    // No camera's length, but spaced as one's: a dark band hides part of each.
    let cut = format_of_strip(&strip.runs, width, sy, None)
        .or(given)
        .filter(|f| (0.6..1.0 - FORMAT_TOL).contains(&(length / f.1)) && least > f.1);
    match cut {
        Some(f) => (f, false),
        None => ((width, length), true),
    }
}

/// A picture whose fitted ends do not give it the strip's `length`, while the `ends` the strip
/// was divided at do, gets those: the fit followed detail in the picture, or stopped at a part
/// as clear as the base. One that the film's end cuts off gets them where the fit lost more.
fn use_strip_ends(f: &mut FoundFrame, ends: (f32, f32), length: f32) {
    let divided = ends.1 - ends.0;
    let tol = length * 0.03;
    let fits = if divided < length - tol {
        f.size.1 > divided - tol
    } else {
        (f.size.1 - length).abs() < tol
    };
    if fits || divided > length + tol {
        return;
    }
    let half = f.size.1 / 2.0 * f.skew_deg.to_radians().cos();
    let (top, bottom) = (f.center.1 - half, f.center.1 + half);
    f.move_side(Side::Top, top - ends.0);
    f.move_side(Side::Bottom, ends.1 - bottom);
}

/// A picture as long as its strip's others, in line with them and of the camera's `width` (when
/// known), is a sure find even where one of its sides shows poorly.
fn trust_alike(frames: &mut [FoundFrame], (width, length): (Option<f32>, f32)) {
    if frames.len() < 2 {
        return;
    }
    let (s, c) = frames[0].skew_deg.to_radians().sin_cos();
    let across = |f: &FoundFrame| f.center.0 * c + f.center.1 * s;
    let middle = |v: &dyn Fn(&FoundFrame) -> f32| {
        let mut v: Vec<f32> = frames.iter().map(v).collect();
        percentile(&mut v, 0.5).unwrap_or(0.0)
    };
    let (width, line) = (width.unwrap_or(middle(&|f| f.size.0)), middle(&across));
    for f in frames.iter_mut() {
        let alike = (f.size.1 / length - 1.0).abs() < 0.03
            && (f.size.0 / width - 1.0).abs() < 0.03
            && (across(f) - line).abs() < width * 0.03;
        if alike {
            f.confidence = f.confidence.max(0.6);
        }
    }
}

/// Leaves out a thin dense line at the scan's border (the film's edge, the holder) that
/// [`main_span`] bridged to across a narrow rebate. Returns the span and the columns its edges
/// are looked for in, which end inside that rebate. A strip of picture beside something as clear
/// as the base is kept: it is uneven, or no denser than the rest of the picture.
fn without_film_edge(map: &Map, positive: bool, rows: Run, p: &[f32], span: Run) -> (Run, Run) {
    let n = p.len();
    if positive {
        // Past a slide's rebate the film's edge is as dense as the rebate: background already.
        return (span, (0, n));
    }
    let thin = (n / 33).max(2);
    let half = p.iter().copied().fold(0.0, f32::max) * 0.5;
    let pieces = runs(&p[span.0..span.1], half, half);
    let (mut out, mut within) = (span, (0, n));
    // Mean density of column `x` over `rows`.
    let column = |x: usize, rows: Run| -> f32 {
        let sum: f32 = (rows.0..rows.1)
            .flat_map(|y| map.t[y * map.w + x].map(density::from_transmittance))
            .sum();
        sum / (3 * (rows.1 - rows.0).max(1)) as f32
    };
    let mut picture: Vec<f32> = (span.0..span.1).map(|x| column(x, rows)).collect();
    let picture = percentile(&mut picture, 0.5).unwrap_or(0.0);
    // `cols` run from the line to the scan's border. The film may lie at a slight angle, so each
    // piece along the frame counts its densest column.
    let film_edge = |cols: Run| {
        const PIECES: usize = 12;
        let len = rows.1 - rows.0;
        let mut line: Vec<f32> = (0..PIECES)
            .map(|k| (rows.0 + len * k / PIECES, rows.0 + len * (k + 1) / PIECES))
            .filter(|r| r.1 > r.0)
            .map(|r| (cols.0..cols.1).map(|x| column(x, r)).fold(0.0, f32::max))
            .collect();
        let Some(mid) = percentile(&mut line, 0.5) else {
            return false;
        };
        let even = line.iter().filter(|d| (**d - mid).abs() < 0.4).count();
        mid > picture + 0.1 && even * 4 >= line.len() * 3
    };
    if let [first, second, ..] = pieces[..]
        && span.0 <= thin
        && first.1 - first.0 <= thin
        && second.0 - first.1 >= 2
        && film_edge((0, span.0 + first.1))
    {
        out.0 = span.0 + second.0;
        within.0 = span.0 + (first.1 + second.0) / 2;
    }
    if let [.., second, last] = pieces[..]
        && n - span.1 <= thin
        && last.1 - last.0 <= thin
        && last.0 - second.1 >= 2
        && film_edge((span.0 + last.0, n))
        && span.0 + second.1 > out.0
    {
        out.1 = span.0 + second.1;
        within.1 = span.0 + (second.1 + last.0).div_ceil(2);
    }
    // A line past the rebate that the span left out by itself: the edge search stops short of it
    // too. Column densities show it, whatever its class.
    let line_past = |cols: &mut dyn Iterator<Item = usize>| {
        let mut low = f32::MAX;
        let mut lowest = 0;
        for x in cols {
            let d = column(x, rows);
            if d < low {
                (low, lowest) = (d, x);
            } else if d > low + 0.3 {
                // Rebate is clearer than the picture. Without any, the picture runs on under
                // the holder.
                return (low < picture - 0.1).then_some(lowest);
            }
        }
        None
    };
    if let Some(x) = line_past(&mut (within.0..out.0).rev()) {
        within.0 = x;
    }
    if let Some(x) = line_past(&mut (out.1..within.1)) {
        within.1 = x + 1;
    }
    (out, within)
}

/// 0.2..1: how well a picture's size fits the holder's, or a longer format's: a 6x9 picture in a
/// 6x6 holder is a likely find, but may be two pictures joined. A shorter one may be cut short.
fn size_fit(size: (f32, f32), nominal: (f32, f32)) -> f32 {
    let off = |n: (f32, f32)| ((size.0 / n.0 - 1.0).abs(), (size.1 / n.1 - 1.0).abs());
    if FORMATS.iter().any(|f| {
        let (a, b) = off(f.0);
        a.max(b) < FORMAT_TOL
            && f.0.1 > nominal.1 * (1.0 + FORMAT_TOL)
            && (f.0.0 / nominal.0 - 1.0).abs() < FORMAT_TOL
    }) {
        return 0.7;
    }
    let (across, along) = off(nominal);
    (1.0 - along.max(across * 0.5) * 2.0).clamp(0.2, 1.0)
}

/// Cameras' gates differ from the format's size by about this share.
const FORMAT_TOL: f32 = 0.03;

/// Picture sizes cameras make (across, along the film), cm: 35 mm (half, full, panoramic) and
/// 120 (6x4.5 to 6x9), with the room between pictures (least, most) their spacing leaves.
const FORMATS: [((f32, f32), (f32, f32)); 8] = [
    ((2.4, 1.8), (0.05, 0.15)),
    ((2.4, 3.6), (0.1, 0.35)),
    ((2.4, 6.5), (0.1, 0.6)),
    ((5.6, 4.15), (0.1, 0.7)),
    ((5.6, 5.6), (0.1, 0.7)),
    ((5.6, 6.95), (0.1, 0.7)),
    ((5.6, 7.7), (0.1, 0.65)),
    ((5.6, 8.4), (0.1, 0.7)),
];

/// The picture size a strip shows by itself: most runs have one format's length, or (with no
/// size given) runs all cut short are spaced as one format's pictures are.
fn format_of_strip(
    segs: &[Run],
    width: f32,
    sy: f32,
    given: Option<(f32, f32)>,
) -> Option<(f32, f32)> {
    let len = |s: &Run| (s.1 - s.0) as f32 * sy;
    // Edge print and specks are far shorter than any picture.
    let segs: Vec<&Run> = segs.iter().filter(|s| len(s) >= 1.0).collect();
    let wide = |size: (f32, f32)| (width / size.0 - 1.0).abs() < 0.05;
    let formats = || FORMATS.iter().filter(|f| wide(f.0));
    if segs.len() < 3 {
        return None;
    }
    // Start to start and end to end are both the pitch, whichever edge a dark band hides.
    let mut pitch: Vec<f32> = segs
        .windows(2)
        .flat_map(|w| [w[1].0 - w[0].0, w[1].1 - w[0].1])
        .map(|p| p as f32 * sy)
        .collect();
    let mid = percentile(&mut pitch, 0.5)?;
    // Spaced much wider than its length allows, a run is a longer picture cut short.
    let voted = formats().find(|((_, l), room)| {
        let n = segs
            .iter()
            .filter(|s| (len(s) / l - 1.0).abs() < 0.03)
            .count();
        n >= 3 && n * 3 >= segs.len() * 2 && mid <= l + room.1 * 1.3
    });
    if let Some(f) = voted {
        return Some(f.0);
    }
    if given.is_some() {
        return None;
    }
    let even = pitch
        .iter()
        .filter(|p| (**p / mid - 1.0).abs() < 0.04)
        .count();
    if even * 3 < pitch.len() * 2 {
        return None;
    }
    formats()
        .find(|((_, l), room)| {
            (l + room.0..=l + room.1).contains(&mid)
                && segs.iter().all(|s| (0.6..1.03).contains(&(len(s) / l)))
        })
        .map(|f| f.0)
}

/// Finds the true place of sides that got no edge line inside the scan: the faint step to the
/// rebate farther out, else the picture's known size: the holder's, or the camera format's that
/// the other two sides tell. A picture that then ends within a gate's tolerance of the scan's
/// border runs off the scan: with rebate in between, its faint step would have shown.
fn recover_open_sides(
    map: &Map,
    positive: bool,
    frames: &mut [FoundFrame],
    support: &mut [[f32; 4]],
    nominal: Option<(f32, f32)>,
) {
    let film = (map.w as f32 * map.sx, map.h as f32 * map.sy);
    for i in 0..frames.len() {
        // Left and right first: a whole width tells the format that gives the length.
        for k in [2, 3, 0, 1] {
            let side = SIDES[k];
            let f = frames[i];
            // A line through only part of the side may follow a stretch of a ragged boundary:
            // a faint edge farther out is the better one.
            let part = support[i][k] > 0.0;
            if support[i][k] >= 0.6 {
                continue;
            }
            let along = matches!(side, Side::Top | Side::Bottom);
            let b = f.bounds(0.0);
            let room = match side {
                Side::Top => {
                    let prev = i.checked_sub(1).map(|p| frames[p].bounds(0.0));
                    b[1] - prev.map_or(0.0, |p| p[1] + p[3])
                }
                Side::Bottom => {
                    let next = frames.get(i + 1).map(|n| n.bounds(0.0)[1]);
                    next.unwrap_or(film.1) - (b[1] + b[3])
                }
                Side::Left => b[0],
                Side::Right => film.0 - (b[0] + b[2]),
            };
            let size = if along { f.size.1 } else { f.size.0 };
            let other = if along { f.size.0 } else { f.size.1 };
            let to_border = match side {
                Side::Top => i == 0,
                Side::Bottom => i + 1 == frames.len(),
                Side::Left | Side::Right => true,
            };
            // The holder's size, unless the picture is already as long or longer.
            let given = nominal
                .map(|n| if along { n.1 } else { n.0 })
                .filter(|n| *n > size * 1.02);
            let want = given
                .or_else(|| format_size(size, other, along, room, nominal.is_some()))
                .map(|n| n - size);
            let whole = nominal
                .map(|n| if along { n.1 } else { n.0 })
                .is_some_and(|n| (size / n - 1.0).abs() < FORMAT_TOL);
            let reach = match want {
                _ if whole => 0.0,
                Some(w) if given.is_some() || positive => room.min(w + (size + w) * 0.04),
                // Past a slide's rebate the holder is denser still: a step like the picture's
                // own edge, so without a size there is no telling which one it is.
                None if positive => 0.0,
                _ => room,
            };
            // One at the side itself is the boundary the side already has.
            let faint = faint_edge(map, positive, &f, side, reach).filter(|o| *o > size * 0.02);
            if part {
                if let Some(out) = faint {
                    frames[i].move_side(side, out);
                    frames[i].confidence *= 0.85;
                    support[i][k] = 0.2;
                } else if to_border
                    && given.is_none()
                    && want.is_some_and(|w| (room - w).abs() < (size + w) * FORMAT_TOL)
                {
                    // No rebate shows either, and a whole picture would just reach the border.
                    frames[i].move_side(side, room);
                    frames[i].confidence *= OPEN_SIDE * 0.8;
                    support[i][k] = 0.0;
                }
            } else if let Some(out) = faint {
                frames[i].move_side(side, out);
                // The side is measured after all, if faintly.
                frames[i].confidence = (f.confidence * 0.85 / OPEN_SIDE).min(0.85);
                support[i][k] = 0.2;
            } else if let Some(w) = want {
                let full = size + w;
                let opposite = SIDES[k ^ 1];
                let anchored = support[i][k ^ 1] > 0.0
                    || match opposite {
                        Side::Top => b[1] < full * FORMAT_TOL,
                        Side::Bottom => film.1 - b[1] - b[3] < full * FORMAT_TOL,
                        Side::Left => b[0] < full * FORMAT_TOL,
                        Side::Right => film.0 - b[0] - b[2] < full * FORMAT_TOL,
                    };
                if !anchored || w > full * 0.6 || w > room + full * FORMAT_TOL {
                    continue;
                }
                let runs_off = to_border && room - w < full * FORMAT_TOL;
                frames[i].move_side(side, if runs_off { room } else { w.min(room) });
                frames[i].confidence *= 0.8;
            }
        }
    }
}

/// The size along (or across) the film that a camera format gives a picture found `size` long
/// with one side open, from its `other` size. 35 mm lengths are far enough apart to tell; a 120
/// length counts only where the picture then ends at the scan's border, `room` away.
/// With a holder's size (`held`), a 35 mm length does too. A picture that has a format's size
/// already is whole.
fn format_size(size: f32, other: f32, along: bool, room: f32, held: bool) -> Option<f32> {
    let near = |a: f32, b: f32| (a / b - 1.0).abs() < FORMAT_TOL;
    let has = |f: &(f32, f32)| {
        let (this, o) = if along { (f.1, f.0) } else { *f };
        near(size, this) && near(other, o)
    };
    if FORMATS.iter().any(|f| has(&f.0)) {
        return None;
    }
    FORMATS
        .iter()
        .map(|f| if along { (f.0.1, f.0.0) } else { f.0 })
        .filter(|(this, o)| *this > size * 1.02 && (other / o - 1.0).abs() < FORMAT_TOL)
        .filter(|(this, o)| {
            let small = !held && if along { *o } else { *this } < 3.0;
            small || (this - size - room).abs() < this * FORMAT_TOL
        })
        .map(|(this, _)| this)
        .min_by(f32::total_cmp)
}

/// How far outward (cm, up to `reach`) of a side the picture's real edge lies, when it is too
/// faint to see pixel by pixel. The density step across a line parallel to the side is averaged
/// in pieces along it; an edge is a line where most pieces step the same way, from picture to
/// even film background. A ragged boundary inside the picture steps at a different place in each
/// piece.
fn faint_edge(map: &Map, positive: bool, f: &FoundFrame, side: Side, reach: f32) -> Option<f32> {
    const PIECES: usize = 12;
    /// Bins averaged on each side of a step, with one between for the soft edge itself.
    const SPAN: usize = 3;
    let along = matches!(side, Side::Top | Side::Bottom);
    let (cell, len) = if along {
        (map.sy, f.size.0)
    } else {
        (map.sx, f.size.1)
    };
    if reach < cell * 2.0 || len <= 0.0 {
        return None;
    }
    let (s, c) = f.skew_deg.to_radians().sin_cos();
    let half = if along { f.size.1 } else { f.size.0 } / 2.0;
    let sign = if matches!(side, Side::Top | Side::Left) {
        -1.0
    } else {
        1.0
    };
    // Bins one work pixel deep, from a little inside the side outward.
    let back = SPAN + 1;
    let bins = (reach / cell) as usize + 2 * back;
    let per = ((len / PIECES as f32 / map.sx.min(map.sy)) as usize).clamp(3, 60);
    // Mean density and share of background pixels per bin and piece; None off the image or
    // where open light shows.
    let bin = |b: usize, piece: usize| -> Option<(f32, f32)> {
        let out = sign * (half + (b as f32 - back as f32 + 0.5) * cell);
        let (mut sum, mut plain) = (0.0, 0.0);
        for j in 0..per {
            // The middle nine tenths of the side: corners belong to two sides.
            let q = (piece as f32 + (j as f32 + 0.5) / per as f32) / PIECES as f32 - 0.5;
            let (u, v) = if along {
                (q * 0.9 * len, out)
            } else {
                (out, q * 0.9 * len)
            };
            let x = (f.center.0 + u * c - v * s) / map.sx;
            let y = (f.center.1 + u * s + v * c) / map.sy;
            if x < 0.0 || y < 0.0 || x >= map.w as f32 || y >= map.h as f32 {
                return None;
            }
            let i = y as usize * map.w + x as usize;
            let d = map.t[i].map(|t| density::from_transmittance(t).clamp(0.0, 4.0));
            if d.iter().all(|&d| d < OPEN_D) {
                return None;
            }
            sum += (d[0] + d[1] + d[2]) / 3.0;
            plain += f32::from(u8::from(map.e[i] <= 0.0));
        }
        Some((sum / per as f32, plain / per as f32))
    };
    let grid: Vec<Vec<Option<(f32, f32)>>> = (0..bins)
        .map(|b| (0..PIECES).map(|p| bin(b, p)).collect())
        .collect();
    let mean = |bs: std::ops::Range<usize>, p: usize| -> Option<(f32, f32)> {
        let n = bs.len() as f32;
        let mut m = (0.0, 0.0);
        for b in bs {
            let v = grid[b][p]?;
            m = (m.0 + v.0 / n, m.1 + v.1 / n);
        }
        Some(m)
    };
    // A picture is denser than a negative's base, and clearer than a slide's rebate.
    let way = if positive { -1.0 } else { 1.0 };
    let need = PIECES * 3 / 4;
    let mut steps: Vec<Option<f32>> = vec![None; bins];
    let mut all: Vec<f32> = Vec::new();
    let last = bins.saturating_sub(SPAN);
    for (b, found) in steps.iter_mut().enumerate().take(last).skip(SPAN) {
        let mut step = Vec::new();
        let mut outer = Vec::new();
        for p in 0..PIECES {
            if let (Some(a), Some(o)) = (mean(b - SPAN..b, p), mean(b + 1..b + 1 + SPAN, p)) {
                step.push(way * (a.0 - o.0));
                outer.push(o);
            }
        }
        if step.len() < need {
            continue;
        }
        let m = percentile(&mut step.clone(), 0.5)?;
        all.push(m);
        let same = step.iter().filter(|&&v| v > m * 0.4).count();
        let plain = outer.iter().filter(|o| o.1 > 0.9).count();
        let level = percentile(&mut outer.iter().map(|o| o.0).collect::<Vec<_>>(), 0.5)?;
        let flat = outer.iter().filter(|o| (o.0 - level).abs() < 0.04).count();
        if m > 0.0 && same >= need && plain >= need && flat >= need {
            *found = Some(m);
        }
    }
    let usual = percentile(&mut all, 0.5)?;
    let mut off: Vec<f32> = all.iter().map(|v| (v - usual).abs()).collect();
    let noise = percentile(&mut off, 0.5)? * 1.48;
    let floor = (usual + noise * 5.0).max(0.008);
    // The outermost step: beyond the picture there is only plain base, while the boundary the
    // side was first put at also steps, just inside.
    let at_step = |b: usize| steps[b].unwrap_or(f32::MIN);
    let mut b = (back..bins).rev().find(|&b| at_step(b) > floor)?;
    while b > back && at_step(b - 1) > at_step(b) {
        b -= 1;
    }
    // Centroid of the step around its bin.
    let (mut wsum, mut psum) = (0.0f32, 0.0f32);
    for (k, v) in steps
        .iter()
        .enumerate()
        .take(b + 3)
        .skip(b.saturating_sub(2))
    {
        if let Some(v) = v {
            let w = (v - floor).max(0.0);
            wsum += w;
            psum += w * (k as f32 + 0.5);
        }
    }
    let at = if wsum > 0.0 {
        psum / wsum
    } else {
        b as f32 + 0.5
    };
    Some(((at - back as f32) * cell).clamp(0.0, reach))
}

/// The pictures on one strip share the camera gate's width: with three or more frames, a frame
/// whose side lies inside the others' (a dark picture edge) gets the strip's. With the strip's
/// picture `width` known, the frames that have it say where the sides are, however few they are.
fn align_strip_sides(frames: &mut [FoundFrame], width: Option<f32>) {
    if frames.len() < 3 {
        return;
    }
    // Side positions across, in each frame's own axes, relative to a common origin.
    let whole = |f: &&FoundFrame| width.is_some_and(|w| (f.size.0 / w - 1.0).abs() < FORMAT_TOL);
    let first_whole = frames.iter().find(whole);
    let some = first_whole.is_some();
    let theta = first_whole.unwrap_or(&frames[0]).skew_deg;
    let (s, c) = theta.to_radians().sin_cos();
    let across = |f: &FoundFrame| f.center.0 * c + f.center.1 * s;
    let (mut lefts, mut rights): (Vec<f32>, Vec<f32>) = frames
        .iter()
        .filter(|f| !some || whole(f))
        .map(|f| (across(f) - f.size.0 / 2.0, across(f) + f.size.0 / 2.0))
        .unzip();
    let (Some(l), Some(r)) = (percentile(&mut lefts, 0.5), percentile(&mut rights, 0.5)) else {
        return;
    };
    let tol = (r - l) * 0.03;
    for f in frames.iter_mut() {
        if (f.skew_deg - theta).abs() > 1e-4 {
            continue;
        }
        let (mut fl, mut fr) = (across(f) - f.size.0 / 2.0, across(f) + f.size.0 / 2.0);
        let mut changed = false;
        if fl > l + tol {
            fl = l;
            changed = true;
        }
        if fr < r - tol {
            fr = r;
            changed = true;
        }
        if changed {
            let shift = (fl + fr) / 2.0 - across(f);
            f.center = (f.center.0 + shift * c, f.center.1 + shift * s);
            f.size.0 = fr - fl;
            f.confidence *= 0.8;
        }
    }
}

/// A frame shorter along the film than the strip's usual picture lost an edge to a dark part of
/// the picture (night sky on a negative, shadow on a slide): it grows to the usual length on
/// the side with room for it before the next picture, or, with room on both sides, on its
/// weaker edge. It keeps the share `keep` of its confidence.
fn complete_along(
    map: &Map,
    positive: bool,
    frames: &mut [FoundFrame],
    support: &[[f32; 4]],
    (len, keep): (f32, f32),
) {
    let image_len = map.h as f32 * map.sy;
    let n = frames.len();
    const MIN_GAP: f32 = 0.05;
    for i in 0..n {
        let f = frames[i];
        let short = len - f.size.1;
        if short < len * 0.06 || short > len * 0.4 {
            continue;
        }
        let (top, bottom) = (f.center.1 - f.size.1 / 2.0, f.center.1 + f.size.1 / 2.0);
        let above = match i {
            0 => top,
            _ => top - (frames[i - 1].center.1 + frames[i - 1].size.1 / 2.0),
        };
        let below = match frames.get(i + 1) {
            Some(next) => (next.center.1 - next.size.1 / 2.0) - bottom,
            None => image_len - bottom,
        };
        let (up, down) = (above - MIN_GAP >= short, below - MIN_GAP >= short);
        let grow_up = match (up, down) {
            // The side whose real edge still shows faintly at the full length, else the weaker.
            (true, true) => {
                let shows = |side| {
                    faint_edge(map, positive, &f, side, short * 1.3)
                        .is_some_and(|out| (out - short).abs() < len * 0.03)
                };
                match (shows(Side::Top), shows(Side::Bottom)) {
                    (true, false) => true,
                    (false, true) => false,
                    _ => support[i][0] <= support[i][1],
                }
            }
            (true, false) => true,
            (false, true) => false,
            (false, false) => continue,
        };
        let side = if grow_up { Side::Top } else { Side::Bottom };
        frames[i].move_side(side, short);
        frames[i].confidence *= keep;
    }
}

/// Joins pieces of one picture split by a band of base-like rows and splits runs holding several
/// pictures whose gaps do not show, using the nominal length along (work pixels) when known.
fn merge_and_split(segs: Vec<Run>, rows: &[f32], nominal: Option<f32>, sy: f32) -> Vec<Run> {
    // Edge print or specks: much shorter than any picture.
    let min_len = nominal.map_or(0.25 / sy, |n| n * 0.25).max(3.0);
    let typical = nominal.unwrap_or_else(|| {
        let mut l: Vec<f32> = segs.iter().map(|s| (s.1 - s.0) as f32).collect();
        percentile(&mut l, 0.75).unwrap_or(0.0)
    });
    let mut merged: Vec<Run> = Vec::new();
    for s in segs.into_iter().filter(|s| (s.1 - s.0) as f32 >= min_len) {
        if let Some(last) = merged.last_mut() {
            let (la, lb) = ((last.1 - last.0) as f32, (s.1 - s.0) as f32);
            let joined = (s.1 - last.0) as f32;
            let gap = (s.0 - last.1) as f32;
            // Two short pieces that together make about one picture, close together.
            let fits = joined <= typical * 1.15 && la < typical * 0.8 && lb < typical * 0.8;
            if typical > 0.0 && fits && gap < typical * 0.25 {
                last.1 = s.1;
                continue;
            }
        }
        merged.push(s);
    }
    let Some(n) = nominal else {
        return merged;
    };
    let mut out = Vec::new();
    for s in merged {
        let len = (s.1 - s.0) as f32;
        // How many pictures (with small gaps) fit the run.
        let k = ((len + n * 0.04) / (n * 1.04)).round().max(1.0) as usize;
        if k < 2 || len < n * 1.6 {
            out.push(s);
            continue;
        }
        let step = len / k as f32;
        let mut a = s.0;
        for i in 1..k {
            // Cut at the emptiest row near the expected boundary.
            let want = s.0 as f32 + step * i as f32;
            let r = (step * 0.2).max(2.0);
            let lo = ((want - r).max(a as f32 + 1.0)) as usize;
            let hi = ((want + r) as usize).min(s.1 - 1);
            // Cut at the emptiest row near the expected boundary, or right at it when the
            // pictures touch.
            let cut = (lo..=hi.max(lo))
                .min_by(|&p, &q| rows[p].total_cmp(&rows[q]))
                .filter(|&p| rows[p] < 0.12)
                .unwrap_or(want.round() as usize);
            out.push((a, cut));
            a = cut + 1;
        }
        out.push((a, s.1));
    }
    out
}

/// 0..1: how empty the rows just outside a run are (1 for a clean gap or the image end).
fn gap_clarity(rows: &[f32], y0: usize, y1: usize) -> f32 {
    let side = |r: std::ops::Range<usize>| -> f32 {
        if r.is_empty() {
            return 1.0;
        }
        let m = r.map(|i| rows[i]).fold(1.0, f32::min);
        (1.0 - m * 4.0).clamp(0.0, 1.0)
    };
    let above = side(y0.saturating_sub(4)..y0);
    let below = side(y1..(y1 + 4).min(rows.len()));
    above.min(below)
}

/// A line fitted to edge points: `b = a0 + slope * a` along the edge.
#[derive(Clone, Copy, Debug)]
struct Line {
    a0: f32,
    slope: f32,
    /// Points that fit, and the share of sampled positions they are.
    inliers: usize,
    ratio: f32,
}

/// Least squares through `pts` (a, b), refitted without outliers. It starts from the points
/// near the line through two of them (half the points apart) that the most points lie near, so
/// picture detail beside part of an edge cannot tilt the first fit away from the edge.
fn robust_line(pts: &[(f32, f32)], samples: usize) -> Option<Line> {
    const NEAR: f32 = 1.5;
    let half = pts.len() / 2;
    let near = |p: &(f32, f32), q: &(f32, f32), r: &(f32, f32)| {
        let slope = (q.1 - p.1) / (q.0 - p.0);
        (r.1 - p.1 - slope * (r.0 - p.0)).abs() <= NEAR
    };
    let start = (0..half)
        .filter(|&i| pts[i + half].0 > pts[i].0)
        .max_by_key(|&i| {
            let n = pts
                .iter()
                .filter(|r| near(&pts[i], &pts[i + half], r))
                .count();
            // Ties go to the first pair.
            (n, std::cmp::Reverse(i))
        })?;
    let mut use_: Vec<(f32, f32)> = pts
        .iter()
        .copied()
        .filter(|r| near(&pts[start], &pts[start + half], r))
        .collect();
    let mut line = None;
    for _ in 0..4 {
        if use_.len() < 6 {
            return None;
        }
        let n = use_.len() as f32;
        let (ma, mb) = (
            use_.iter().map(|p| p.0).sum::<f32>() / n,
            use_.iter().map(|p| p.1).sum::<f32>() / n,
        );
        let sab: f32 = use_.iter().map(|p| (p.0 - ma) * (p.1 - mb)).sum();
        let saa: f32 = use_.iter().map(|p| (p.0 - ma).powi(2)).sum();
        if saa <= 0.0 {
            return None;
        }
        let slope = sab / saa;
        let a0 = mb - slope * ma;
        let mut res: Vec<f32> = pts.iter().map(|p| (p.1 - a0 - slope * p.0).abs()).collect();
        let mad = percentile(&mut res.clone(), 0.5).unwrap_or(0.0);
        let tol = (mad * 3.0).clamp(0.35, 1.5);
        res.clear();
        use_ = pts
            .iter()
            .copied()
            .filter(|p| (p.1 - a0 - slope * p.0).abs() <= tol)
            .collect();
        line = Some(Line {
            a0,
            slope,
            inliers: use_.len(),
            ratio: use_.len() as f32 / samples.max(1) as f32,
        });
    }
    // A fifth of the edge: a frame edge seen only where the picture beside it is not as clear
    // as the base still places that side.
    line.filter(|l| l.inliers >= 6 && l.ratio >= 0.2)
}

/// Which side of a frame an edge is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Side {
    Top,
    Bottom,
    Left,
    Right,
}

/// The sides, in the order edge support is kept.
const SIDES: [Side; 4] = [Side::Top, Side::Bottom, Side::Left, Side::Right];

/// Edge points along one side of the coarse box: per column (top, bottom) or row (left,
/// right), the sub-pixel position of the step from background into picture near the box edge.
/// Left and right edges are looked for in the columns `within` only.
fn edge_points(
    map: &Map,
    bx: (usize, usize, usize, usize),
    within: Run,
    side: Side,
) -> (Vec<(f32, f32)>, usize) {
    let (x0, y0, x1, y1) = bx;
    let horizontal = matches!(side, Side::Top | Side::Bottom);
    // Positions along the edge (skip the corners) and the search window across it.
    let (along0, along1) = if horizontal { (x0, x1) } else { (y0, y1) };
    let len = along1.saturating_sub(along0);
    let inset = len / 8;
    let (a0, a1) = (along0 + inset, along1.saturating_sub(inset));
    let edge = match side {
        Side::Top => y0,
        Side::Bottom => y1,
        Side::Left => x0,
        Side::Right => x1,
    };
    let size = if horizontal { y1 - y0 } else { x1 - x0 };
    let r = ((size as f32 * 0.06) as usize).max(4);
    let (first, limit) = if horizontal { (0, map.h) } else { within };
    let (c0, c1) = (edge.saturating_sub(r).max(first), (edge + r).min(limit - 1));
    if c1 <= c0 + 3 || a1 <= a0 {
        return (Vec::new(), 0);
    }
    // Into the picture is +1 for top/left, -1 for bottom/right.
    let inward = matches!(side, Side::Top | Side::Left);
    let at = |a: usize, c: usize| -> usize {
        if horizontal {
            c * map.w + a
        } else {
            a * map.w + c
        }
    };
    let step = ((a1 - a0) / 160).max(1);
    let mut pts = Vec::new();
    let mut samples = 0;
    for a in (a0..a1).step_by(step) {
        samples += 1;
        // Distance from background, averaged over three positions along the edge.
        let e = |c: usize| -> f32 {
            let lo = a.saturating_sub(1).max(along0);
            let hi = (a + 1).min(along1.saturating_sub(1));
            (lo..=hi).map(|k| map.e[at(k, c)]).sum::<f32>() / (hi - lo + 1) as f32
        };
        // Strongest rise into the picture: boundary k lies between cells k - 1 and k.
        let mut best = (0.0f32, 0usize);
        for k in c0 + 1..=c1 {
            let g = if inward {
                e(k) - e(k - 1)
            } else {
                e(k - 1) - e(k)
            };
            if g > best.0 {
                best = (g, k);
            }
        }
        if best.0 < 0.05 {
            continue;
        }
        // The picture side must stay picture for a while.
        let k = best.1;
        let deep = if inward {
            (k..(k + 3).min(c1 + 1)).all(|c| e(c) > 0.0)
        } else {
            (k.saturating_sub(3)..k).all(|c| e(c) > 0.0)
        };
        if !deep {
            continue;
        }
        // Sub-pixel: centroid of the transmittance steps around it (linear, so a mixed pixel
        // splits the step in proportion to its coverage).
        let tsum = |c: usize| -> f32 { map.t[at(a, c)].iter().sum() };
        let (lo, hi) = (k.saturating_sub(2).max(c0 + 1), (k + 2).min(c1));
        let (mut wsum, mut psum) = (0.0f32, 0.0f32);
        for b in lo..=hi {
            let g = (tsum(b) - tsum(b - 1)).abs();
            wsum += g;
            psum += g * b as f32;
        }
        if wsum <= 0.0 {
            continue;
        }
        pts.push((a as f32 + 0.5, psum / wsum));
    }
    (pts, samples)
}

/// A side of a frame, the edge points found on it and the line fitted through them.
type SideFit = (Side, Vec<(f32, f32)>, Line);

/// Fits one frame inside the coarse box (its side edges in the columns `within`): its edges, size, center and skew. Returns the frame
/// and its own skew when its edges agreed on one.
fn fit_frame(
    map: &Map,
    bx: (usize, usize, usize, usize),
    within: Run,
    gap_clear: f32,
) -> (FoundFrame, Option<f32>, [f32; 4]) {
    let (x0, y0, x1, y1) = bx;
    let sides = SIDES;
    let mut fits: Vec<SideFit> = Vec::new();
    for side in sides {
        let (pts, n) = edge_points(map, bx, within, side);
        if let Some(l) = robust_line(&pts, n) {
            fits.push((side, pts, l));
        }
    }
    // Each edge's angle (clockwise), weighted by its support. Physical units: work pixels may
    // not be square.
    let angle = |side: Side, l: &Line| -> f32 {
        match side {
            Side::Top | Side::Bottom => (l.slope * map.sy / map.sx).atan().to_degrees(),
            Side::Left | Side::Right => -(l.slope * map.sx / map.sy).atan().to_degrees(),
        }
    };
    let mut angles: Vec<(f32, f32)> = fits
        .iter()
        .map(|(s, _, l)| (angle(*s, l), l.inliers as f32 * l.ratio))
        .collect();
    angles.sort_by(|a, b| a.0.total_cmp(&b.0));
    let skew = weighted_consensus(&angles);
    let theta = skew.unwrap_or(0.0);
    // Edge positions in the frame's own axes: turn the points back by the skew about the box
    // center (in cm), then take each side's median.
    let (ccx, ccy) = (
        (x0 + x1) as f32 / 2.0 * map.sx,
        (y0 + y1) as f32 / 2.0 * map.sy,
    );
    let (s, c) = theta.to_radians().sin_cos();
    let unturn = |x: f32, y: f32| -> (f32, f32) {
        let (dx, dy) = (x - ccx, y - ccy);
        (dx * c + dy * s, -dx * s + dy * c)
    };
    let coarse = [
        (y0 as f32) * map.sy - ccy,
        (y1 as f32) * map.sy - ccy,
        (x0 as f32) * map.sx - ccx,
        (x1 as f32) * map.sx - ccx,
    ];
    let mut pos = coarse;
    let mut found = [false; 4];
    let mut sup = [0.0f32; 4];
    for (side, pts, l) in &fits {
        let i = sides.iter().position(|s| s == side).unwrap_or(0);
        sup[i] = l.ratio.min(1.0);
        let mut v: Vec<f32> = pts
            .iter()
            .filter(|p| (p.1 - l.a0 - l.slope * p.0).abs() <= 1.5)
            .map(|&(a, b)| {
                let (x, y) = match side {
                    Side::Top | Side::Bottom => (a * map.sx, b * map.sy),
                    Side::Left | Side::Right => (b * map.sx, a * map.sy),
                };
                let (u, w) = unturn(x, y);
                if matches!(side, Side::Top | Side::Bottom) {
                    w
                } else {
                    u
                }
            })
            .collect();
        if let Some(m) = percentile(&mut v, 0.5) {
            pos[i] = m;
            found[i] = true;
        }
    }
    let (top, bottom, left, right) = (pos[0], pos[1], pos[2], pos[3]);
    let (uc, vc) = ((left + right) / 2.0, (top + bottom) / 2.0);
    // Back to image axes.
    let center = (ccx + uc * c - vc * s, ccy + uc * s + vc * c);
    let size = ((right - left).max(0.0), (bottom - top).max(0.0));
    let edges_found = found.iter().filter(|f| **f).count() as f32 / 4.0;
    let support = fits.iter().map(|f| f.2.ratio.min(1.0)).sum::<f32>() / 4.0;
    // A side with no edge found that is not at the scan's border leaves the picture's extent
    // there a guess: picture as clear as the base (or as dense as a slide's rebate) runs on.
    let at_border = [y0 <= 1, y1 + 2 >= map.h, x0 <= 1, x1 + 2 >= map.w];
    let open = (0..4).filter(|&i| !found[i] && !at_border[i]).count();
    let confidence =
        (0.35 * edges_found + 0.35 * support + 0.3 * gap_clear) * OPEN_SIDE.powi(open as i32);
    (
        FoundFrame {
            center,
            size,
            skew_deg: theta,
            confidence: confidence.clamp(0.0, 1.0),
            blank: false,
        },
        skew,
        sup,
    )
}

/// The weighted consensus of sorted (angle, weight) measurements: the weighted median, then the
/// weighted mean of those within [`AGREE_DEG`] of it. None without any.
fn weighted_consensus(sorted: &[(f32, f32)]) -> Option<f32> {
    let total: f32 = sorted.iter().map(|a| a.1).sum();
    if sorted.is_empty() || total <= 0.0 {
        return None;
    }
    let mut acc = 0.0;
    let median = sorted
        .iter()
        .find(|a| {
            acc += a.1;
            acc >= total / 2.0
        })
        .map_or(sorted[0].0, |a| a.0);
    let near: Vec<&(f32, f32)> = sorted
        .iter()
        .filter(|a| (a.0 - median).abs() <= AGREE_DEG)
        .collect();
    let w: f32 = near.iter().map(|a| a.1).sum();
    Some(near.iter().map(|a| a.0 * a.1).sum::<f32>() / w)
}

/// Frames on one strip turn together: when several frames measured a skew and most agree, every
/// frame gets their consensus. The picture boxes are refitted around their centers.
fn share_strip_skew(frames: &mut [FoundFrame], own: &[Option<f32>]) {
    if frames.len() < 2 {
        return;
    }
    let mut m: Vec<(f32, f32)> = frames
        .iter()
        .zip(own)
        .filter_map(|(f, s)| s.map(|s| (s, f.confidence.max(0.05))))
        .collect();
    if m.len() < 2 {
        return;
    }
    m.sort_by(|a, b| a.0.total_cmp(&b.0));
    let Some(shared) = weighted_consensus(&m) else {
        return;
    };
    let agreeing = m
        .iter()
        .filter(|a| (a.0 - shared).abs() <= AGREE_DEG)
        .count();
    if agreeing * 2 < m.len() + 1 {
        return;
    }
    for f in frames.iter_mut() {
        f.skew_deg = shared;
    }
}

/// Adds unexposed frames where the gap between two pictures holds one or more frames of the
/// strip's usual size and spacing.
fn add_blank_frames(frames: &mut Vec<FoundFrame>) {
    if frames.len() < 2 {
        return;
    }
    let mut lens: Vec<f32> = frames.iter().map(|f| f.size.1).collect();
    let len = percentile(&mut lens, 0.5).unwrap_or(0.0);
    let mut gaps: Vec<f32> = frames
        .windows(2)
        .map(|w| (w[1].center.1 - w[1].size.1 / 2.0) - (w[0].center.1 + w[0].size.1 / 2.0))
        .filter(|g| *g < len * 0.5)
        .collect();
    let Some(gap) = percentile(&mut gaps, 0.5) else {
        return;
    };
    let gap = gap.max(0.0);
    let mut out = Vec::new();
    for (i, f) in frames.iter().enumerate() {
        out.push(*f);
        let Some(next) = frames.get(i + 1) else {
            continue;
        };
        let space = (next.center.1 - next.size.1 / 2.0) - (f.center.1 + f.size.1 / 2.0);
        let n = ((space - gap) / (len + gap) + 0.15).floor();
        if n < 1.0 {
            continue;
        }
        let n = n as usize;
        let pitch = (next.center.1 - f.center.1) / (n + 1) as f32;
        for k in 1..=n {
            let t = k as f32 / (n + 1) as f32;
            out.push(FoundFrame {
                center: (
                    f.center.0 + (next.center.0 - f.center.0) * t,
                    f.center.1 + pitch * k as f32,
                ),
                size: (f.size.0.max(next.size.0), len),
                skew_deg: f.skew_deg,
                confidence: 0.3,
                blank: true,
            });
        }
    }
    *frames = out;
}

/// The picture size (across, along) in cm a frame or holder name such as "24x36x6", "60x45" or
/// "36x24x5" stands for. Format names round up: a 6x6 picture is 56 mm square, a 6x4.5 one 56 x
/// 41.5 mm, a 4x5" sheet holds about 95 x 120 mm. None for names without a size, and for mixed
/// holders such as "60x60 / 60x45" (either size may be loaded).
pub fn nominal_from_name(name: &str) -> Option<(f32, f32)> {
    if name.contains('/') {
        return None;
    }
    let mut nums = name
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<f32>().ok());
    let (a, b) = (nums.next()??, nums.next()??);
    if name.contains('"') {
        // Sheet film in inches: the picture leaves a few mm of the sheet's edge.
        return Some((a * 2.54 - 0.6, b * 2.54 - 0.7));
    }
    // Medium format names count in cm of the camera's nominal frame.
    let mm = |n: f32| match n as u32 {
        45 => 41.5,
        60 => 56.0,
        70 => 69.5,
        80 => 77.0,
        90 => 84.0,
        120 => 112.0,
        170 => 168.0,
        _ => n,
    };
    (a >= 10.0 && b >= 10.0).then_some((mm(a) / 10.0, mm(b) / 10.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::density::{PEDESTAL, WHITE_TARGET};

    /// Renders a synthetic film: `film(x_cm, y_cm, c)` is the transmission.
    fn render(size_cm: (f32, f32), dpi: f32, film: impl Fn(f32, f32, usize) -> f32) -> Image {
        let (w, h) = (
            (size_cm.0 / 2.54 * dpi) as usize,
            (size_cm.1 / 2.54 * dpi) as usize,
        );
        let mut img = Image::new(w, h);
        // Supersample 3x3 so edges are mixed pixels, as a scanner sees them.
        for y in 0..h {
            for x in 0..w {
                for c in 0..3 {
                    let mut t = 0.0;
                    for j in 0..3 {
                        for i in 0..3 {
                            let px = (x as f32 + (i as f32 + 0.5) / 3.0) * size_cm.0 / w as f32;
                            let py = (y as f32 + (j as f32 + 0.5) / 3.0) * size_cm.1 / h as f32;
                            t += film(px, py, c);
                        }
                    }
                    // About 1 % noise (grain and the CCD).
                    let n = ((x * 7919 + y * 104_729 + c * 31) % 1000) as f32 / 1000.0 - 0.5;
                    let v = PEDESTAL + WHITE_TARGET * t / 9.0 * (1.0 + 0.02 * n);
                    img.data[(y * w + x) * 3 + c] = v.round().clamp(0.0, 16383.0) as u16;
                }
            }
        }
        img
    }

    fn strip(spec: &str) -> (flextight_like::Strip, (f32, f32)) {
        flextight_like::Strip::parse(spec)
    }

    /// A small copy of the simulator's strip model, so this crate's tests stand alone.
    mod flextight_like {
        pub struct Strip {
            pub frames: Vec<[f32; 4]>,
            pub film: [f32; 4],
            pub skew: f32,
            pub positive: bool,
            pub gray: bool,
            pub dark_top: bool,
            pub dark_side: bool,
            pub lost_side: bool,
            pub blank: Vec<usize>,
        }

        impl Strip {
            /// `35mm`, `120`, `645` or `single`, options `positive`, `bw`, `skew=D`, `darktop`,
            /// `darkside`, `lostside`, `blank=I`, `pitch=CM`, `jitter` (uneven spacing).
            pub fn parse(spec: &str) -> (Strip, (f32, f32)) {
                let mut p = spec.split(',');
                let (size, film_w, pic, n, mut pitch) = match p.next().unwrap() {
                    "35mm" => ((3.222, 23.2), 3.5, (2.4, 3.6), 6, 3.8),
                    "half" => ((3.222, 23.2), 3.5, (2.4, 1.8), 6, 1.9),
                    "pano" => ((3.222, 23.2), 3.5, (2.4, 6.5), 3, 6.9),
                    "120" => ((6.344, 18.85), 6.15, (5.6, 5.6), 3, 6.0),
                    "645" => ((6.344, 18.85), 6.15, (5.6, 4.15), 4, 4.6),
                    "35mm-wide" => ((6.344, 17.7), 3.5, (2.4, 3.6), 4, 3.8),
                    _ => ((6.344, 7.8), 6.15, (5.6, 6.8), 1, 7.0),
                };
                let opts: Vec<&str> = p.collect();
                for o in &opts {
                    if let Some(v) = o.strip_prefix("pitch=") {
                        pitch = v.parse().unwrap();
                    }
                }
                let jitter = opts.contains(&"jitter");
                let run = pitch * (n - 1) as f32 + pic.1;
                let y0 = (size.1 - run) / 2.0;
                let mut s = Strip {
                    frames: (0..n)
                        .map(|i| {
                            let j = if jitter {
                                [0.0, 0.1, -0.02, 0.12, 0.0, 0.05][i]
                            } else {
                                0.0
                            };
                            [
                                (size.0 - pic.0) / 2.0,
                                y0 + pitch * i as f32 + j,
                                pic.0,
                                pic.1,
                            ]
                        })
                        .collect(),
                    film: [(size.0 - film_w) / 2.0, 0.05, film_w, size.1 - 0.1],
                    skew: 0.0,
                    positive: false,
                    gray: false,
                    dark_top: false,
                    dark_side: false,
                    lost_side: false,
                    blank: Vec::new(),
                };
                for o in opts {
                    match o.split_once('=') {
                        Some(("skew", v)) => s.skew = v.parse().unwrap(),
                        Some(("blank", v)) => s.blank.push(v.parse().unwrap()),
                        Some(("pitch", _)) => {}
                        _ if o == "jitter" => {}
                        _ if o == "positive" => s.positive = true,
                        _ if o == "bw" => s.gray = true,
                        _ if o == "darktop" => s.dark_top = true,
                        _ if o == "darkside" => s.dark_side = true,
                        _ if o == "lostside" => s.lost_side = true,
                        _ => panic!("{o}"),
                    }
                }
                (s, size)
            }

            /// The picture rectangles turned by the skew: (center, size).
            pub fn truth(&self) -> Vec<((f32, f32), (f32, f32))> {
                let (cx, cy) = (
                    self.film[0] + self.film[2] / 2.0,
                    self.film[1] + self.film[3] / 2.0,
                );
                let (s, c) = self.skew.to_radians().sin_cos();
                self.frames
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !self.blank.contains(i))
                    .map(|(_, f)| {
                        let (dx, dy) = (f[0] + f[2] / 2.0 - cx, f[1] + f[3] / 2.0 - cy);
                        ((cx + dx * c - dy * s, cy + dx * s + dy * c), (f[2], f[3]))
                    })
                    .collect()
            }

            pub fn at(&self, x: f32, y: f32, ch: usize) -> f32 {
                let (cx, cy) = (
                    self.film[0] + self.film[2] / 2.0,
                    self.film[1] + self.film[3] / 2.0,
                );
                let (s, c) = (-self.skew).to_radians().sin_cos();
                let (dx, dy) = (x - cx, y - cy);
                let (u, v) = (cx + dx * c - dy * s, cy + dx * s + dy * c);
                let inside =
                    |r: &[f32; 4]| u >= r[0] && u < r[0] + r[2] && v >= r[1] && v < r[1] + r[3];
                if !inside(&self.film) {
                    return 1.0;
                }
                let ch = if self.gray { 1 } else { ch };
                let base = match (self.positive, self.gray) {
                    (true, _) => [0.0016; 3],
                    (false, true) => [0.72; 3],
                    _ => [0.70, 0.40, 0.22],
                };
                // Pictures fade into the base over about 0.1 mm at their edges, as an exposure
                // does at the camera's gate.
                const SOFT: f32 = 0.01;
                let grown = |r: &[f32; 4]| {
                    [
                        r[0] - SOFT,
                        r[1] - SOFT,
                        r[2] + 2.0 * SOFT,
                        r[3] + 2.0 * SOFT,
                    ]
                };
                let Some((i, r)) = self
                    .frames
                    .iter()
                    .enumerate()
                    .find(|(i, r)| !self.blank.contains(i) && inside(&grown(r)))
                else {
                    return base[ch];
                };
                let edge = [u - r[0], r[0] + r[2] - u, v - r[1], r[1] + r[3] - v]
                    .into_iter()
                    .fold(f32::MAX, f32::min);
                let fade = ((edge + SOFT) / (2.0 * SOFT)).clamp(0.0, 1.0);
                let (fu, fv) = (
                    ((u - r[0]) / r[2]).clamp(0.0, 1.0),
                    ((v - r[1]) / r[3]).clamp(0.0, 1.0),
                );
                let k = i as f32 * 1.7 + 0.3;
                let b = 0.6 - 0.3 * fv
                    + 0.15 * (std::f32::consts::TAU * (fu * 1.3 + k)).sin()
                    + 0.05 * (k + ch as f32).sin();
                let b = b.clamp(0.0, 1.0);
                let mut t = if self.positive {
                    0.015 + 0.9 * b.powf(2.2)
                } else {
                    base[ch] * 10f32.powf(-(0.15 + 1.75 * b))
                };
                // A dark band along the top of the picture: night sky, close to the base on a
                // negative and to the rebate on a slide.
                if self.dark_top && fv < 0.25 {
                    t = if self.positive {
                        0.0025
                    } else {
                        base[ch] * 0.9
                    };
                }
                // The right side of the picture as dark, behind a ragged boundary (a shoreline).
                let shore = 0.6 + 0.06 * (std::f32::consts::TAU * fv * 4.0).sin();
                if self.lost_side && fu > shore {
                    t = base[ch];
                }
                if self.dark_side && fu > shore {
                    t = if self.positive {
                        0.0025
                    } else {
                        base[ch] * 0.9
                    };
                }
                t * fade + base[ch] * (1.0 - fade)
            }
        }
    }

    /// Found frames, the true (center, size) of each picture, and the true skew.
    type Run = (Detection, Vec<((f32, f32), (f32, f32))>, f32);

    fn run(spec: &str, dpi: f32, nominal: bool) -> Run {
        let (s, size) = strip(spec);
        let img = render(size, dpi, |x, y, c| s.at(x, y, c));
        let opts = DetectOptions {
            size_cm: size,
            positive: Some(s.positive),
            nominal_cm: nominal.then(|| (s.frames[0][2], s.frames[0][3])),
        };
        (detect(&img, &opts), s.truth(), s.skew)
    }

    /// Every true picture has a found frame within `tol` (share of its size) and skew within
    /// `deg`.
    fn check(spec: &str, dpi: f32, nominal: bool, tol: f32, deg: f32) {
        let (d, truth, skew) = run(spec, dpi, nominal);
        let found: Vec<&FoundFrame> = d.pictures().collect();
        assert_eq!(found.len(), truth.len(), "{spec}: {:#?}", d.frames);
        for (f, (c, s)) in found.iter().zip(&truth) {
            let tx = tol * s.0;
            let ty = tol * s.1;
            assert!(
                (f.center.0 - c.0).abs() < tx && (f.center.1 - c.1).abs() < ty,
                "{spec}: center {:?} want {c:?}",
                f.center
            );
            assert!(
                (f.size.0 - s.0).abs() < tx * 2.0 && (f.size.1 - s.1).abs() < ty * 2.0,
                "{spec}: size {:?} want {s:?}",
                f.size
            );
            assert!(
                (f.skew_deg - skew).abs() < deg,
                "{spec}: skew {} want {skew}",
                f.skew_deg
            );
        }
    }

    #[test]
    fn finds_six_35mm_negatives() {
        check("35mm", 300.0, true, 0.005, 0.1);
        check("35mm", 300.0, false, 0.005, 0.1);
    }

    #[test]
    fn finds_skewed_35mm_strips_positive_and_negative() {
        check("35mm,skew=1.2", 300.0, true, 0.005, 0.1);
        check("35mm,skew=-0.7,positive", 300.0, true, 0.005, 0.1);
        check("35mm,skew=2,bw", 300.0, false, 0.005, 0.1);
    }

    #[test]
    fn finds_three_120_frames() {
        check("120", 150.0, true, 0.005, 0.1);
        check("120,skew=-1.5,positive", 150.0, true, 0.005, 0.1);
    }

    #[test]
    fn finds_a_single_frame() {
        check("single", 150.0, false, 0.005, 0.1);
        check("single,skew=3", 150.0, false, 0.005, 0.1);
    }

    /// A dark band along each picture's top edge hides that edge; the holder's frame size puts
    /// it back (at a lower confidence).
    #[test]
    fn dark_picture_edges_with_the_holder_size() {
        check("35mm,darktop", 300.0, true, 0.005, 0.1);
        check("35mm,darktop,positive,skew=0.8", 300.0, true, 0.005, 0.1);
        let (d, _, _) = run("35mm,darktop", 300.0, true);
        assert!(d.frames.iter().all(|f| f.confidence < 0.6));
    }

    /// Without the holder's size, the pictures' spacing names the format, and the band's faint
    /// edge the side to grow.
    #[test]
    fn dark_picture_edges_without_a_size() {
        check("35mm,darktop", 300.0, false, 0.01, 0.1);
        check("35mm,darktop,skew=0.8", 300.0, false, 0.01, 0.1);
        check("120,darktop", 150.0, false, 0.01, 0.1);
        let (d, _, _) = run("35mm,darktop", 300.0, false);
        assert!(
            d.frames
                .iter()
                .all(|f| f.confidence < 0.8 && f.confidence > 0.5)
        );
    }

    /// A picture whose side runs into picture as clear as the base, behind a ragged boundary,
    /// still ends at the faint step to the rebate.
    #[test]
    fn a_side_as_clear_as_the_base_is_found() {
        for spec in [
            "single,darkside",
            "single,darkside,skew=1.5",
            "single,darkside,bw",
        ] {
            check(spec, 150.0, false, 0.01, 0.15);
        }
        check("35mm,darkside", 300.0, false, 0.01, 0.15);
        let (d, _, _) = run("single,darkside", 150.0, false);
        let f = d.pictures().next().unwrap();
        assert!(f.confidence < 0.8, "{f:?}");
        let (d, _, _) = run("single", 150.0, false);
        assert!(d.pictures().next().unwrap().confidence > 0.8);
    }

    /// With no step at all at the side (picture exactly as clear as the base), the holder's
    /// size gives it, and without a size the frame stays short and not confident.
    #[test]
    fn a_side_with_no_step_needs_a_size() {
        let (d, truth, _) = run("single,lostside", 150.0, false);
        let f = d.pictures().next().unwrap();
        assert!(f.size.0 < truth[0].1.0 * 0.8, "{f:?}");
        assert!(f.confidence < 0.5, "{f:?}");
        check("single,lostside", 150.0, true, 0.01, 0.1);
        let (d, _, _) = run("single,lostside", 150.0, true);
        assert!(d.pictures().next().unwrap().confidence < 0.5);
    }

    /// A 35 mm picture whose dark side runs off the scan, with no rebate there, is whole again
    /// from the camera's format, up to the scan's border.
    #[test]
    fn a_dark_side_running_off_the_scan() {
        // Clear picture past a ragged line at 1.2 cm across, or 2.4 cm along.
        for (across, size) in [(true, (2.46, 3.78)), (false, (2.5, 3.63))] {
            let img = render(size, 400.0, |x, y, _| {
                let (u, v) = if across { (x, y) } else { (y, x) };
                let ends = if across { (0.09, 3.69) } else { (0.05, 2.45) };
                if u < 0.05 || v < ends.0 || v > ends.1 {
                    0.53
                } else if u > if across { 1.2 } else { 2.4 } + 0.1 * (v * 9.0).sin() {
                    0.49
                } else {
                    0.2 + 0.1 * (x * 5.0).sin()
                }
            });
            let d = detect(
                &img,
                &DetectOptions {
                    size_cm: size,
                    positive: Some(false),
                    nominal_cm: None,
                },
            );
            let f = d.pictures().next().unwrap();
            let b = f.bounds(0.0);
            let end = if across {
                b[0] + b[2] - size.0
            } else {
                b[1] + b[3] - size.1
            };
            assert!(end.abs() < 0.03, "{f:?}");
            assert!(f.confidence < 0.5, "{f:?}");
        }
    }

    /// A picture longer than the holder's size still gets its dark end back.
    #[test]
    fn a_dark_end_past_the_holder_size() {
        let size = (5.76, 8.46);
        let img = render(size, 200.0, |x, y, _| {
            if !(0.08..5.68).contains(&x) || !(0.05..8.28).contains(&y) {
                0.84
            } else if y > 7.8 + 0.08 * (x * 6.0).sin() {
                0.79
            } else {
                0.3 + 0.1 * (x * 3.0).sin()
            }
        });
        let d = detect(
            &img,
            &DetectOptions {
                size_cm: size,
                positive: Some(false),
                nominal_cm: Some((5.6, 5.6)),
            },
        );
        let f = d.pictures().next().unwrap();
        assert!((f.size.1 - 8.23).abs() < 0.04, "{f:?}");
    }

    /// The film's edge is left out too when the rebate is wide enough to end the span itself.
    #[test]
    fn the_film_edge_past_a_wider_rebate() {
        let size = (5.76, 4.04);
        let img = render(size, 600.0, |x, y, _| {
            if x > 5.74 {
                0.0032
            } else if !(0.05..5.69).contains(&x) || y < 0.1 {
                0.4
            } else {
                0.012 + 0.004 * (x * 4.0).sin()
            }
        });
        let d = detect(
            &img,
            &DetectOptions {
                size_cm: size,
                positive: Some(false),
                nominal_cm: Some((5.6, 5.6)),
            },
        );
        let b = d.pictures().next().unwrap().bounds(0.0);
        assert!((b[0] + b[2] - 5.69).abs() < 0.015, "{b:?}");
    }

    /// A top edge seen along a third of the frame, the rest being off the end of the film, stays
    /// where it is.
    #[test]
    fn a_partly_visible_edge_does_not_move() {
        let size = (5.78, 4.51);
        let img = render(size, 400.0, |x, y, _| {
            let end = 0.1 + (x - 2.0) * 0.2;
            if x > 0.05 && y < end {
                1.0
            } else if !(0.06..5.68).contains(&x) || !(0.216..4.38).contains(&y) {
                0.5
            } else {
                0.1 + 0.05 * (x * 4.0).sin()
            }
        });
        let d = detect(
            &img,
            &DetectOptions {
                size_cm: size,
                positive: Some(false),
                nominal_cm: Some((5.6, 5.6)),
            },
        );
        let b = d.pictures().next().unwrap().bounds(0.0);
        assert!((b[1] - 0.216).abs() < 0.03, "{b:?}");
    }

    /// A strip of picture beside a post as clear as the base, at the scan's border, stays.
    #[test]
    fn a_strip_of_picture_at_the_border_stays() {
        let size = (2.46, 3.71);
        let img = render(size, 400.0, |x, y, _| {
            if !(0.05..3.65).contains(&y) || x > 2.4 || (0.05..0.09).contains(&x) {
                0.5
            } else {
                0.25 + 0.1 * (y * 4.0).sin()
            }
        });
        let opts = DetectOptions {
            size_cm: size,
            positive: Some(false),
            nominal_cm: None,
        };
        let (map, _) = Map::build(&img, &opts);
        let cols = smooth(&map.col_profile(0, map.h), 1);
        let span = main_span(&cols, map.w / 30).unwrap();
        assert_eq!(span.0, 0);
        let (kept, _) = without_film_edge(&map, false, (0, map.h), &cols, span);
        assert_eq!(kept, span);
    }

    /// Sizes that are whole already do not grow to a longer format, and a picture shorter than
    /// the holder's is not called a sure find.
    #[test]
    fn formats_only_complete_what_is_short() {
        assert_eq!(format_size(3.55, 2.4, true, 4.0, false), None);
        assert_eq!(format_size(3.0, 2.43, true, 0.6, false), Some(3.6));
        assert_eq!(format_size(1.13, 3.6, false, 1.3, false), Some(2.4));
        assert_eq!(format_size(5.0, 5.6, true, 3.0, false), None);
        assert_eq!(format_size(4.5, 2.4, true, 4.0, true), None);
        assert!(size_fit((2.4, 1.8), (2.4, 3.6)) < 0.3);
        assert_eq!(size_fit((5.57, 8.24), (5.6, 5.6)), 0.7);
        assert_eq!(size_fit((5.6, 5.6), (5.6, 5.6)), 1.0);
    }

    /// The dense line of the film's edge, past a narrow rebate, is not the picture's side.
    #[test]
    fn the_film_edge_is_not_the_picture_edge() {
        let size = (2.46, 3.71);
        let img = render(size, 400.0, |x, y, _| {
            // The film lies at a slight angle to the scan's border.
            if x > 2.43 + 0.006 * y {
                0.005
            } else if x > 2.39 || !(0.05..3.65).contains(&y) {
                0.5
            } else {
                0.06 + 0.02 * (y * 4.0).sin()
            }
        });
        let d = detect(
            &img,
            &DetectOptions {
                size_cm: size,
                positive: Some(false),
                nominal_cm: None,
            },
        );
        let b = d.pictures().next().unwrap().bounds(0.0);
        assert!((b[0] + b[2] - 2.39).abs() < 0.01, "{b:?}");
    }

    /// A whole frame does not grow over a faint one after it, even with its own end half hidden.
    #[test]
    fn a_whole_frame_does_not_swallow_a_faint_neighbor() {
        let size = (3.2, 12.0);
        let img = render(size, 300.0, |x, y, _| {
            let dark_end = y > 3.5 && x > 1.2;
            if !(0.4..2.8).contains(&x) {
                0.5
            } else if (0.5..4.1).contains(&y) && !dark_end {
                0.2 + 0.05 * (x * 5.0).sin()
            } else if (0.5..4.1).contains(&y) || (4.3..7.9).contains(&y) {
                0.46
            } else {
                0.5
            }
        });
        let d = detect(
            &img,
            &DetectOptions {
                size_cm: size,
                positive: Some(false),
                nominal_cm: Some((2.4, 3.6)),
            },
        );
        let f = d.pictures().next().unwrap();
        assert!((f.size.1 - 3.6).abs() < 0.05, "{f:?}");
    }

    /// Half frames in a holder named for full 35 mm frames are not joined in pairs, and long
    /// panoramic pictures are not cut in two.
    #[test]
    fn the_strip_overrules_the_wrong_holder_size() {
        for spec in ["half", "pano"] {
            let (s, size) = strip(spec);
            let img = render(size, 300.0, |x, y, c| s.at(x, y, c));
            let d = detect(
                &img,
                &DetectOptions {
                    size_cm: size,
                    positive: Some(false),
                    nominal_cm: Some((2.4, 3.6)),
                },
            );
            assert_eq!(d.pictures().count(), s.frames.len(), "{spec}: {d:#?}");
            for f in d.pictures() {
                assert!((f.size.1 - s.frames[0][3]).abs() < 0.03, "{spec}: {f:?}");
            }
        }
    }

    /// Picture detail beside part of an edge (a quarter of the points, all at one end) does not
    /// tilt the line away from the edge.
    /// Finds the pictures of `spec` in a holder named `holder`: all of them, whole, sure.
    fn check_in(spec: &str, holder: &str) {
        let (s, size) = strip(spec);
        let img = render(size, 200.0, |x, y, c| s.at(x, y, c));
        let d = detect(
            &img,
            &DetectOptions::for_film(size, s.positive, Some(holder), false),
        );
        let found: Vec<&FoundFrame> = d.pictures().collect();
        let truth = s.truth();
        assert_eq!(found.len(), truth.len(), "{spec} in {holder}: {found:#?}");
        for (f, (c, want)) in found.iter().zip(&truth) {
            let near = |a: f32, b: f32| (a - b).abs() < 0.1;
            assert!(
                near(f.center.1, c.1) && near(f.size.0, want.0) && near(f.size.1, want.1),
                "{spec} in {holder}: {f:?} want {c:?} {want:?}"
            );
            assert!(f.confidence >= 0.5, "{spec} in {holder}: {f:?}");
        }
    }

    #[test]
    fn the_holder_does_not_set_how_many_pictures() {
        for spec in [
            "645",
            "645,positive",
            "645,bw",
            "645,skew=1",
            // Hardly any room between the pictures.
            "645,pitch=4.2",
            "645,positive,pitch=4.25",
            "645,jitter",
            "645,blank=1",
            "645,blank=1,blank=2",
        ] {
            check_in(spec, "60x60x3");
        }
        check_in("120", "60x45");
        check_in("120,positive", "60x90");
        check_in("35mm-wide", "60x170");
    }

    #[test]
    fn a_plain_band_does_not_cut_a_picture_in_two() {
        let holders = [
            ("60x90", (6.344, 9.8), (5.6, 8.4), 1, 0.0),
            ("24x36x6", (3.222, 23.2), (2.4, 3.6), 6, 3.8),
        ];
        for (holder, size, pic, n, pitch) in holders {
            let y0 = (size.1 - pitch * (n - 1) as f32 - pic.1) / 2.0;
            let x0 = (size.0 - pic.0) / 2.0;
            // The band is as clear as the base, or nearly. One of 1 cm in each picture of a strip
            // is left out: it looks the same as a strip of shorter pictures.
            for (band, over) in [
                (0.15, 0.0),
                (0.3, 0.0),
                (1.0, 0.0),
                (0.3, 0.12),
                (1.0, 0.12),
            ] {
                if n > 1 && band > 0.5 {
                    continue;
                }
                let img = render(size, 200.0, |x, y, c| {
                    let base = [0.70, 0.40, 0.22][c];
                    let at = (0..n).map(|i| y - y0 - pitch * i as f32);
                    let Some(v) = at.into_iter().find(|v| (0.0..pic.1).contains(v)) else {
                        return base;
                    };
                    if !(x0..x0 + pic.0).contains(&x) {
                        return base;
                    }
                    let d = if (v - pic.1 / 2.0).abs() < band / 2.0 {
                        over
                    } else {
                        0.9 + 0.5 * (x * 3.0 + v).sin()
                    };
                    base * 10f32.powf(-d)
                });
                let d = detect(
                    &img,
                    &DetectOptions::for_film(size, false, Some(holder), false),
                );
                let long: Vec<f32> = d.pictures().map(|f| f.size.1).collect();
                assert!(
                    long.len() == n && long.iter().all(|l| (l - pic.1).abs() < 0.1),
                    "{holder}, band {band} cm, {over} over the base: {long:?}"
                );
            }
        }
    }

    #[test]
    fn half_frames_in_a_full_frame_holder_stay_half_frames() {
        check_in("half", "24x36x6");
    }

    #[test]
    fn an_unexposed_picture_does_not_shift_a_strip_in_another_holder() {
        let (s, size) = strip("645,blank=1");
        let img = render(size, 200.0, |x, y, c| s.at(x, y, c));
        let d = detect(
            &img,
            &DetectOptions::for_film(size, false, Some("60x60x3"), false),
        );
        let blank: Vec<bool> = d.frames.iter().map(|f| f.blank).collect();
        assert_eq!(blank, [false, true, false, false], "{:#?}", d.frames);
    }

    #[test]
    fn edge_line_ignores_detail_along_one_end() {
        let pts: Vec<(f32, f32)> = (0..160)
            .map(|i| {
                let a = 20.0 + 5.0 * i as f32;
                let b = if i >= 120 {
                    60.0 + (i % 7) as f32
                } else {
                    12.0
                };
                (a, b + 0.001 * a + 0.1 * ((i * 37) % 5) as f32)
            })
            .collect();
        let l = robust_line(&pts, 160).expect("a line");
        assert!((l.a0 - 12.2).abs() < 0.3 && l.slope.abs() < 0.01, "{l:?}");
        assert!(l.ratio > 0.7, "{l:?}");
    }

    /// Uneven spacing and frames almost touching (0.5 mm apart) still split.
    #[test]
    fn uneven_and_tight_spacing() {
        check("35mm,jitter", 300.0, true, 0.005, 0.1);
        check("35mm,pitch=3.65,skew=0.4", 300.0, true, 0.006, 0.1);
        check("35mm,pitch=3.65", 300.0, false, 0.006, 0.1);
    }

    /// An unexposed frame between pictures is reported as blank, not dropped.
    #[test]
    fn blank_frame_is_flagged() {
        let (d, truth, _) = run("35mm,blank=2", 300.0, true);
        assert_eq!(d.pictures().count(), truth.len());
        let blank: Vec<&FoundFrame> = d.frames.iter().filter(|f| f.blank).collect();
        assert_eq!(blank.len(), 1, "{:#?}", d.frames);
        let (s, _) = strip("35mm");
        let want = s.truth()[2].0;
        assert!((blank[0].center.1 - want.1).abs() < 0.05, "{:?}", blank[0]);
    }

    #[test]
    fn no_film_finds_nothing() {
        let img = render((3.0, 3.0), 100.0, |_, _, _| 1.0);
        let d = detect(
            &img,
            &DetectOptions {
                size_cm: (3.0, 3.0),
                positive: None,
                nominal_cm: None,
            },
        );
        assert!(d.frames.is_empty());
    }

    #[test]
    fn margin_grows_the_bounds() {
        let f = FoundFrame {
            center: (2.0, 3.0),
            size: (2.4, 3.6),
            skew_deg: 0.0,
            confidence: 1.0,
            blank: false,
        };
        let b = f.bounds(0.1);
        assert!((b[0] - 0.7).abs() < 1e-5 && (b[2] - 2.6).abs() < 1e-5);
        let t = FoundFrame { skew_deg: 2.0, ..f };
        assert!(t.bounds(0.0)[2] > 2.4 && t.bounds(0.0)[3] > 3.6);
    }

    #[test]
    fn nominal_sizes_from_names() {
        assert_eq!(nominal_from_name("24x36x6"), Some((2.4, 3.6)));
        assert_eq!(nominal_from_name("36x24x5"), Some((3.6, 2.4)));
        assert_eq!(nominal_from_name("60x45"), Some((5.6, 4.15)));
        assert_eq!(nominal_from_name("60x60x3"), Some((5.6, 5.6)));
        assert_eq!(nominal_from_name("Transmission"), None);
        assert_eq!(nominal_from_name("60x60 / 60x45"), None);
        assert_eq!(nominal_from_name("24x36 / 36x24"), None);
        let (a, b) = nominal_from_name("4\"x5\"").unwrap();
        assert!((a - 9.56).abs() < 1e-3 && (b - 12.0).abs() < 1e-3);
    }
}
