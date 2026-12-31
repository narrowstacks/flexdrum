//! The classic engine's tone tools as the app edits them: levels (Highlight and Shadow per
//! channel, in FlexColor's 8-bit units), Midtone (the Gamma key), Shadow depth (Lightness), the
//! black, white and gray point pickers, the output levels and what happens beyond Shadow and
//! Highlight (DotColor, EndPoints), and the gradation curves. Each edit writes FlexColor's own
//! keys the way FlexColor's tool windows write them (docs/re/image-pipeline.md §I.1, §I.3, §I.4),
//! so FlexColor shows the same picture. The curves also apply to the Print and Flat engines, and
//! the same functions edit the Print engine's own levels ([`develop::edit_levels`]).

use crate::curves;
use crate::density::PixelRect;
use crate::develop;
use crate::image::{Image, gamma2_lut};
use crate::pipeline::{self, EngineChoice};
use crate::print_levels::PrintLevels;
use crate::settings::{CurvePoint, FilmType, Gradation, ImageCorrection, ImageSetting};

/// Highest level in FlexColor's 8-bit units (`SetHighlight(c, v)` stores `v << 6`).
pub const LEVEL_MAX: i64 = 255;
/// FlexColor's pickers keep Highlight and Shadow this many 8-bit steps apart.
const PICK_GAP: i64 = 10;
/// Gradation curves per setting: master, R, G, B, C, M, Y (`eColorType` 0..6).
pub const CURVES: usize = 7;
/// FlexColor's `CPointCurve` holds at most this many points.
pub const MAX_POINTS: usize = 10;
/// Midtone shown as FlexColor's histogram window shows it: `(Gamma - 1) * 100`.
pub const MIDTONE_RANGE: (i64, i64) = (0, 300);

/// One end of the levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Shadow,
    Highlight,
}

/// Which levels the picker sets: FlexColor's `eCorrType` 0 shadow, 1 gray, 2 highlight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Shadow,
    Neutral,
    Highlight,
}

fn arr(v: [i64; 4]) -> Option<Vec<i64>> {
    Some(v.to_vec())
}

/// Turns a FlexColor `Apply*` switch on when it was stored off, so an edit shows.
pub(crate) fn enable(flag: &mut Option<bool>) {
    if *flag == Some(false) {
        *flag = Some(true);
    }
}

/// The level of `end` for channel `ch` (0 all, 1..3 R, G, B), 0..255. For all channels: the
/// darkest shadow or the lightest highlight of the three.
pub fn level(c: &ImageCorrection, ch: usize, end: End) -> i64 {
    let v = match end {
        End::Shadow => c.shadow4(),
        End::Highlight => c.highlight4(),
    };
    let v8 = |i: usize| (v[i] >> 6).clamp(0, LEVEL_MAX);
    match (ch, end) {
        (0, End::Shadow) => (1..4).map(v8).min().unwrap_or(0),
        (0, End::Highlight) => (1..4).map(v8).max().unwrap_or(LEVEL_MAX),
        (i, _) => v8(i.min(3)),
    }
}

/// Sets a level (see [`level`]); for all channels the three move together by the same step,
/// keeping a removed cast. The other end moves out of the way, so Highlight stays above Shadow.
/// False when the level is already `v`.
pub fn set_level(c: &mut ImageCorrection, ch: usize, end: End, v: i64) -> bool {
    let v = v.clamp(0, LEVEL_MAX);
    let old = level(c, ch, end);
    if v == old {
        return false;
    }
    let (mut sh, mut hi) = (c.shadow4(), c.highlight4());
    let top = LEVEL_MAX << 6;
    let channels = if ch == 0 {
        1..4
    } else {
        ch.min(3)..ch.min(3) + 1
    };
    for i in channels {
        let to = if ch == 0 {
            match end {
                End::Shadow => sh[i] + (v - old) * 64,
                End::Highlight => hi[i] + (v - old) * 64,
            }
        } else {
            v << 6
        }
        .clamp(0, top);
        match end {
            End::Shadow => {
                sh[i] = to;
                hi[i] = hi[i].max((to + 64).min(curves::MAX as i64));
            }
            End::Highlight => {
                hi[i] = to;
                sh[i] = sh[i].min((to - 64).max(0));
            }
        }
    }
    if ch == 0 {
        match end {
            End::Shadow => sh[0] = v << 6,
            End::Highlight => hi[0] = v << 6,
        }
    }
    c.shadow = arr(sh);
    c.highlight = arr(hi);
    enable(&mut c.apply_histogram);
    true
}

/// The output level of `end` for channel `ch` (0 all, 1..3 R, G, B), 0..255: what Shadow and
/// Highlight become in the picture (FlexColor's DotColor key, its Setup window's Dot values). For
/// all channels: the lowest shadow or the highest highlight of the three.
pub fn output(c: &ImageCorrection, ch: usize, end: End) -> i64 {
    let d = c.dot_color();
    let d = match end {
        End::Shadow => &d[0..3],
        End::Highlight => &d[7..10],
    };
    let v = match (ch, end) {
        (0, End::Shadow) => d.iter().min(),
        (0, End::Highlight) => d.iter().max(),
        (i, _) => d.get(i.min(3) - 1),
    };
    v.copied().unwrap_or(0).clamp(0, LEVEL_MAX)
}

/// Sets an output level (see [`output`]); for all channels the three get the same value, as in
/// FlexColor's histogram window. The other end moves out of the way, so the picture is never
/// inverted. False when the level is already `v`.
pub fn set_output(c: &mut ImageCorrection, ch: usize, end: End, v: i64) -> bool {
    let v = match end {
        End::Shadow => v.clamp(0, LEVEL_MAX - 1),
        End::Highlight => v.clamp(1, LEVEL_MAX),
    };
    let channels = if ch == 0 {
        0..3
    } else {
        ch.min(3) - 1..ch.min(3)
    };
    // The level shown for all channels is that of one: the others can differ.
    if channels.clone().all(|i| output(c, i + 1, end) == v) {
        return false;
    }
    let mut d = c.dot_color();
    for i in channels {
        match end {
            End::Shadow => {
                d[i] = v;
                d[7 + i] = d[7 + i].max(v + 1);
            }
            End::Highlight => {
                d[7 + i] = v;
                d[i] = d[i].min(v - 1);
            }
        }
    }
    c.dot_color = Some(d.to_vec());
    enable(&mut c.apply_histogram);
    true
}

/// What becomes of tones beyond Shadow or Highlight when the output level there is not 0 or 255
/// (FlexColor's `eEndPointType`, in its order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndPoint {
    /// They stay at the output level.
    CutOff,
    /// They spread evenly between the output level and 0 or 255.
    RoundOff,
    /// They become 0 or 255.
    Force,
}

impl EndPoint {
    pub const ALL: [EndPoint; 3] = [EndPoint::CutOff, EndPoint::RoundOff, EndPoint::Force];
}

/// The end point choice at `end`; Round-off when the setting has none.
pub fn end_point(c: &ImageCorrection, end: End) -> EndPoint {
    match c.end_points()[end as usize] {
        0 => EndPoint::CutOff,
        1 => EndPoint::RoundOff,
        _ => EndPoint::Force,
    }
}

/// Sets the end point choice at `end`. False when it is already `to`.
pub fn set_end_point(c: &mut ImageCorrection, end: End, to: EndPoint) -> bool {
    if end_point(c, end) == to {
        return false;
    }
    let mut e = c.end_points();
    e[end as usize] = to as i64;
    c.end_points = Some(e.to_vec());
    enable(&mut c.apply_histogram);
    true
}

/// Takes the output levels and end points back to FlexColor's defaults: 0, 255 and Round-off.
/// False when they are there already.
pub fn reset_output(c: &mut ImageCorrection) -> bool {
    if !has_output(c) {
        return false;
    }
    let mut d = c.dot_color();
    d[0..3].fill(0);
    d[7..10].fill(LEVEL_MAX);
    c.dot_color = Some(d.to_vec());
    c.end_points = Some(vec![EndPoint::RoundOff as i64; 2]);
    true
}

/// Whether the output levels or end points are not FlexColor's defaults.
pub fn has_output(c: &ImageCorrection) -> bool {
    let d = c.dot_color();
    d[0..3] != [0; 3] || d[7..10] != [LEVEL_MAX; 3] || c.end_points() != [1, 1]
}

/// Midtone as FlexColor shows it: `(Gamma - 1) * 100`, 100 for Gamma 2.0 (no change).
pub fn midtone(c: &ImageCorrection) -> i64 {
    ((c.gamma() - 1.0) * 100.0).round() as i64
}

/// Sets Midtone (see [`midtone`]) as FlexColor's histogram window does: `Gamma = v / 100 + 1`.
pub fn set_midtone(c: &mut ImageCorrection, v: i64) -> bool {
    let v = v.clamp(MIDTONE_RANGE.0, MIDTONE_RANGE.1);
    if v == midtone(c) {
        return false;
    }
    c.gamma = Some(v as f64 / 100.0 + 1.0);
    enable(&mut c.apply_histogram);
    true
}

/// Where between Shadow and Highlight (0 to 1) the tone lies that Midtone `v` takes to the
/// middle: the place of its handle under the histogram.
pub fn midtone_place(v: i64) -> f32 {
    0.5f64.powf(curves::gamma_exponent(v as f64 / 100.0 + 1.0)) as f32
}

/// The Midtone whose handle is at `place` (see [`midtone_place`]).
pub fn midtone_at(place: f32) -> i64 {
    let d = f64::from(place.clamp(0.001, 0.999)).ln() / 0.5f64.ln();
    let v = curves::gamma_of_exponent(d) - 1.0;
    ((v * 100.0).round() as i64).clamp(MIDTONE_RANGE.0, MIDTONE_RANGE.1)
}

/// Takes Shadow, Highlight, Midtone and the neutral point to values that change nothing. False
/// when they are there already.
pub fn reset_levels(c: &mut ImageCorrection) -> bool {
    let mut changed = false;
    for ch in 1..4 {
        changed |= set_level(c, ch, End::Shadow, 0);
        changed |= set_level(c, ch, End::Highlight, LEVEL_MAX);
    }
    changed |= set_midtone(c, 100);
    changed | set_neutral(c, [128; 3])
}

/// Gives every channel the same levels, the mean of the three, and takes the neutral point away, so
/// that they color nothing. Whether the levels apply stays. False when nothing changed.
pub fn even_levels(c: &mut ImageCorrection) -> bool {
    let apply = c.apply_histogram;
    let mut changed = false;
    // Highlight first: a mean highlight is above every mean shadow, but not above every shadow.
    let mean = |end| [1, 2, 3].map(|ch| level(c, ch, end)).iter().sum::<i64>() / 3;
    let (lo, hi) = (mean(End::Shadow), mean(End::Highlight));
    for (end, v) in [
        (End::Highlight, hi),
        (End::Shadow, lo),
        (End::Highlight, hi),
    ] {
        for ch in 1..4 {
            changed |= set_level(c, ch, end, v);
        }
    }
    changed |= set_neutral(c, [128; 3]);
    c.apply_histogram = apply;
    changed
}

/// Pixels a patch holds, at most: a measured area can be most of a scan.
const PATCH_MAX: usize = 400_000;

/// The pixels of `image` inside `rect` (fractions of it), at least one; evenly strided over a
/// large one.
pub fn patch(image: &Image, rect: (f32, f32, f32, f32)) -> Vec<[u16; 3]> {
    PixelRect::from_fractions(rect, image.width, image.height).pixels_at_most(image, PATCH_MAX)
}

/// `image` cut to `rect` (fractions of it).
pub fn crop(image: &Image, rect: (f32, f32, f32, f32)) -> Image {
    let r = PixelRect::from_fractions(rect, image.width, image.height);
    image.cut((r.x0, r.y0, r.x1 - r.x0, r.y1 - r.y0))
}

/// The 8-bit values FlexColor's picker reads for `which` from linear scan pixels: for the
/// shadow and highlight pickers the input levels (after the negative inversion, before any
/// curve), for the gray picker the corrected values with the neutral point off
/// (`TCorrPickToolHandler::DoMouseCommand`, `CImageData::GetPreviewPixel`). The mean over the
/// patch, as FlexColor averages its 1x1 to 5x5 picker.
pub fn picked(c: &ImageCorrection, which: Pick, patch: &[[u16; 3]]) -> [i64; 3] {
    let tables: [Vec<u16>; 3] = match which {
        Pick::Neutral => curves::final_luts_with(c, false),
        Pick::Shadow | Pick::Highlight => {
            let t = input_table(c);
            [t.clone(), t.clone(), t]
        }
    };
    mean_through(&tables, patch).map(|v| i64::from(v >> 6))
}

/// What the classic levels read, by gamma 2.0 scan value: the negative inversion alone.
fn input_table(c: &ImageCorrection) -> Vec<u16> {
    curves::gamma_neg(c.film(), c.enhanced_shadow.unwrap_or(false))
        .iter()
        .map(|&v| v.clamp(0, curves::MAX) as u16)
        .collect()
}

/// Linear scan pixels as the levels of `s` read them, on their 14-bit scale: after the negative
/// inversion for the classic engine, and the picture before levels and curves for Print. What
/// the histogram over the levels counts.
pub fn levels_input(s: &ImageSetting, dark_std_dev: f32, linear: &Image) -> Image {
    if develop::choice(s) != EngineChoice::Classic {
        return output_engine(s, None, dark_std_dev).render(linear);
    }
    let (g2, t) = (gamma2_lut(), input_table(&s.correction));
    let mut out = linear.clone();
    for v in &mut out.data {
        *v = t[usize::from(g2[usize::from((*v).min(16383))])];
    }
    out
}

/// The Print or Flat engine of `s` with `levels` and no curves.
fn output_engine(
    s: &ImageSetting,
    levels: Option<PrintLevels>,
    dark_std_dev: f32,
) -> Box<dyn pipeline::Engine> {
    let mut plain = s.correction.clone();
    plain.apply_curves = Some(false);
    let mix = develop::gray_mix(s);
    pipeline::engine(&develop::choice(s), &plain, levels, dark_std_dev, mix, 1.0)
}

/// `patch` as an image, one black pixel when it is empty.
fn patch_image(patch: &[[u16; 3]]) -> Image {
    let n = patch.len().max(1);
    let mut d: Vec<u16> = patch.iter().flatten().copied().collect();
    d.resize(n * 3, 0);
    Image::from_interleaved(n, d)
}

/// The mean of each channel of `image`, on the 14-bit scale.
fn mean(image: &Image) -> [i64; 3] {
    let n = image.data.len().max(3) as i64 / 3;
    let sum = |ch| image.data.iter().skip(ch).step_by(3).map(|&v| i64::from(v));
    std::array::from_fn(|ch| sum(ch).sum::<i64>() / n)
}

/// `s` without its levels, curves and LUT: the same for any of them, so it can key what
/// [`levels_input`] makes.
pub fn without_levels(s: &ImageSetting) -> ImageSetting {
    let mut s = without_curves(s);
    s.extra.remove(develop::LEVELS_KEY);
    let c = &mut s.correction;
    c.apply_histogram = None;
    c.shadow = None;
    c.highlight = None;
    c.gamma = None;
    c.gray = None;
    c.dot_color = None;
    c.end_points = None;
    s
}

/// The corrected 14-bit color FlexColor's selective color picker reads from linear scan pixels:
/// the mean over the patch of the final tone LUTs, before the color map
/// (`TColorPickToolHandler::DoMouseCommand`, `CImageData::GetPreviewPixel` with `true`).
pub fn color_sample(c: &ImageCorrection, patch: &[[u16; 3]]) -> [u16; 3] {
    mean_through(&curves::final_luts(c), patch)
}

/// The integer mean over `patch` of each channel through its table, as `GetPreviewPixel` sums and
/// divides.
fn mean_through(tables: &[Vec<u16>; 3], patch: &[[u16; 3]]) -> [u16; 3] {
    let g2 = gamma2_lut();
    let n = patch.len().max(1) as u64;
    std::array::from_fn(|ch| {
        let sum: u64 = patch
            .iter()
            .map(|px| u64::from(tables[ch][usize::from(g2[usize::from(px[ch].min(16383))])]))
            .sum();
        (sum / n) as u16
    })
}

/// FlexColor's black, white or gray point picker (`TCorrPickCommand`) on linear scan pixels:
/// Shadow or Highlight becomes the picked level of each channel (their mean unless the setting
/// removes that cast or `per_channel`, FlexColor's Option key), kept 10 steps from the other
/// end; the gray picker makes the picked color the neutral point (the Gray key). False when
/// nothing changed.
pub fn pick(c: &mut ImageCorrection, which: Pick, patch: &[[u16; 3]], per_channel: bool) -> bool {
    // Read the color with the levels on, as they are after the pick.
    let mut on = c.clone();
    enable(&mut on.apply_histogram);
    let v = picked(&on, which, patch);
    set_picked(c, which, v, per_channel)
}

/// The black or white point picker on a setting of either engine that has levels: [`pick`] for
/// the classic one, and for Print the same with the picture before its levels. False when nothing
/// changed.
pub fn pick_level(
    s: &mut ImageSetting,
    dark_std_dev: f32,
    which: Pick,
    patch: &[[u16; 3]],
    per_channel: bool,
) -> bool {
    if develop::choice(s) == EngineChoice::Classic {
        return pick(&mut s.correction, which, patch, per_channel);
    }
    let v = mean(&levels_input(s, dark_std_dev, &patch_image(patch))).map(|v| v >> 6);
    develop::edit_levels(s, |c| set_picked(c, which, v, per_channel))
}

/// Puts the picked 8-bit color `v` in the levels as [`pick`] says.
fn set_picked(c: &mut ImageCorrection, which: Pick, mut v: [i64; 3], per_channel: bool) -> bool {
    let remove_cast = match which {
        Pick::Shadow => c.remove_cast_shadow.unwrap_or(false),
        Pick::Highlight => c.remove_cast_highlight.unwrap_or(false),
        Pick::Neutral => true,
    };
    if !remove_cast && !per_channel {
        v = [(v[0] + v[1] + v[2]) / 3; 3];
    }
    let before = c.clone();
    match which {
        Pick::Neutral => {
            let mut g = c.gray4();
            g[1..].copy_from_slice(&v.map(|x| x.clamp(1, LEVEL_MAX - 1)));
            c.gray = arr(g);
        }
        Pick::Shadow => {
            let (mut sh, hi) = (c.shadow4(), c.highlight4());
            for i in 1..4 {
                sh[i] = v[i - 1].min((hi[i] >> 6) - PICK_GAP).clamp(0, LEVEL_MAX) << 6;
            }
            c.shadow = arr(sh);
        }
        Pick::Highlight => {
            let (sh, mut hi) = (c.shadow4(), c.highlight4());
            for i in 1..4 {
                hi[i] = v[i - 1].max((sh[i] >> 6) + PICK_GAP).clamp(0, LEVEL_MAX) << 6;
            }
            c.highlight = arr(hi);
        }
    }
    if *c == before {
        return false;
    }
    enable(&mut c.apply_histogram);
    true
}

/// The neutral point (Gray key) of R, G, B; 128 each when there is none.
pub fn neutral(c: &ImageCorrection) -> [i64; 3] {
    let g = c.gray4();
    [g[1], g[2], g[3]]
}

/// Sets the neutral point; `[128; 3]` is none. False when it is already `rgb`.
pub fn set_neutral(c: &mut ImageCorrection, rgb: [i64; 3]) -> bool {
    if neutral(c) == rgb {
        return false;
    }
    let mut g = c.gray4();
    g[1..].copy_from_slice(&rgb.map(|x| x.clamp(1, LEVEL_MAX - 1)));
    c.gray = arr(g);
    enable(&mut c.apply_histogram);
    true
}

/// Sets the neutral point of one channel (1..3 R, G, B), FlexColor's gray slider under the
/// histogram. False when it is already `v`.
pub fn set_neutral_channel(c: &mut ImageCorrection, ch: usize, v: i64) -> bool {
    let mut rgb = neutral(c);
    rgb[ch.clamp(1, 3) - 1] = v;
    set_neutral(c, rgb)
}

/// Gradation curve `i` (see [`CURVES`]) as its control points, 0..255.
pub fn curve(c: &ImageCorrection, i: usize) -> Vec<(i64, i64)> {
    c.gradation(i).points.iter().map(|p| (p.x, p.y)).collect()
}

/// Points kept as FlexColor's `CPointCurve` keeps them: 0..255, sorted, one per x, at most
/// [`MAX_POINTS`], at least the two ends of the identity.
pub fn normalize(points: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let mut p: Vec<(i64, i64)> = points
        .iter()
        .map(|&(x, y)| (x.clamp(0, LEVEL_MAX), y.clamp(0, LEVEL_MAX)))
        .collect();
    p.sort_by_key(|q| q.0);
    p.dedup_by_key(|q| q.0);
    p.truncate(MAX_POINTS);
    if p.len() < 2 {
        return vec![(0, 0), (LEVEL_MAX, LEVEL_MAX)];
    }
    p
}

/// Whether a curve's points change nothing: points on the diagonal draw straight lines on it,
/// and ends in the corners clip nothing.
pub fn is_identity(points: &[(i64, i64)]) -> bool {
    points.len() < 2
        || points.iter().all(|p| p.0 == p.1)
            && points[0].0 <= 0
            && points[points.len() - 1].0 >= LEVEL_MAX
}

/// Sets gradation curve `i` (points as [`normalize`] keeps them). The Gradations key gets all
/// seven curves, as FlexColor writes it. False when the curve already has these points.
pub fn set_curve(c: &mut ImageCorrection, i: usize, points: &[(i64, i64)]) -> bool {
    let i = i.min(CURVES - 1);
    let points = normalize(points);
    if curve(c, i) == points {
        return false;
    }
    let mut all: Vec<Gradation> = (0..CURVES).map(|k| c.gradation(k)).collect();
    all[i] = Gradation {
        points: points
            .iter()
            .map(|&(x, y)| CurvePoint {
                x,
                y,
                dy: 1.0,
                extra: Default::default(),
            })
            .collect(),
        extra: all[i].extra.clone(),
    };
    c.gradations = Some(all);
    enable(&mut c.apply_curves);
    true
}

/// Whether any gradation curve changes the picture.
pub fn has_curves(c: &ImageCorrection) -> bool {
    c.apply_curves() && (0..CURVES).any(|i| !is_identity(&curve(c, i)))
}

/// Whether the picture that the curves of `s` start from differs from its render: it has curves,
/// or a LUT, which comes after them.
pub fn differs_from_curve_input(s: &ImageSetting) -> bool {
    has_curves(&s.correction) || develop::creative_lut(s).is_some_and(|l| l.amount > 0.0)
}

/// `s` with every gradation curve and the LUT off: the picture the curves start from. The same for any
/// curves, so it can key what is made from it.
pub fn without_curves(s: &ImageSetting) -> ImageSetting {
    let mut s = s.clone();
    s.correction.gradations = None;
    s.correction.apply_curves = Some(false);
    develop::set_creative_lut(&mut s, None);
    s
}

/// Where a point on curve `i` should go when the gradation picker reads `v` (0..255) on it: at
/// `v`, on the curve as it runs there now.
pub fn point_on_curve(c: &ImageCorrection, i: usize, v: i64) -> (i64, i64) {
    let x = v.clamp(0, LEVEL_MAX);
    let t = curves::gradation(&c.gradation(i));
    let y = t[((x << 6) as usize).min(curves::MAX as usize)] >> 6;
    (x, i64::from(y).clamp(0, LEVEL_MAX))
}

/// What a gradation curve with `points` makes of the tone `x` while its point `n` is at the bottom
/// and at the top. The curve does not go through its points, so a point must move further than the
/// tone near it. In between, the output follows the point in a straight line.
pub fn outputs_at(points: &[(i64, i64)], n: usize, x: i64) -> (f32, f32) {
    let at = |y| {
        let mut p = points.to_vec();
        p[n].1 = y;
        let t = curves::point_curve(&p);
        t[((x.clamp(0, LEVEL_MAX) << 6) as usize).min(curves::MAX as usize)] as f32 / 64.0
    };
    (at(0), at(LEVEL_MAX))
}

/// Where linear scan pixels enter gradation curve `k` (0..255, their mean over `patch`), for the
/// gradation picker. Classic: after the negative inversion, the levels stretch and Midtone, and
/// for a channel's curves after the master curve and negative shaping (§I.4.0). Print and Flat:
/// the engine's output after the levels, and for a channel's curves after the master curve. The
/// master curve reads the mean of the channels.
pub fn curve_input(s: &ImageSetting, dark_std_dev: f32, patch: &[[u16; 3]], k: usize) -> i64 {
    let c = &s.correction;
    let n = patch.len().max(1) as i64;
    let per_channel: [i64; 3] = match develop::choice(s) {
        EngineChoice::Classic => {
            let g2 = gamma2_lut();
            let neg = curves::gamma_neg(c.film(), c.enhanced_shadow.unwrap_or(false));
            let gamma = if c.apply_histogram() {
                curves::gamma(c.gamma())
            } else {
                (0..=curves::MAX).collect()
            };
            let master = curves::gradation(&c.gradation(0));
            let negative = c.film() == FilmType::ColorNegative;
            let neg_master = negative
                .then(|| curves::negative_curve(curves::NEG_MASTER.0, curves::NEG_MASTER.1));
            let (sh, hi) = (c.shadow4(), c.highlight4());
            std::array::from_fn(|ch| {
                let neg_c = negative
                    .then(|| curves::negative_curve(curves::NEG_RGB[ch].0, curves::NEG_RGB[ch].1));
                let (lo, top) = if c.apply_histogram() {
                    (sh[ch + 1], hi[ch + 1].max(sh[ch + 1] + 1))
                } else {
                    (0, i64::from(curves::MAX))
                };
                let look = |t: &[i32], v: i32| t[v.clamp(0, curves::MAX) as usize];
                patch
                    .iter()
                    .map(|px| {
                        let x =
                            i64::from(look(&neg, i32::from(g2[usize::from(px[ch].min(16383))])));
                        let u = ((x - lo).clamp(0, top - lo) * i64::from(curves::MAX) / (top - lo))
                            as i32;
                        let mut a = look(&gamma, u);
                        if k > 0 {
                            a = look(&master, a);
                            for t in [&neg_master, &neg_c].into_iter().flatten() {
                                a = look(t, a);
                            }
                        }
                        i64::from(a)
                    })
                    .sum::<i64>()
                    / n
            })
        }
        _ => {
            let e = output_engine(s, develop::print_levels(s), dark_std_dev);
            let v = mean(&e.render(&patch_image(patch)));
            if k == 0 {
                v
            } else {
                let master = curves::gradation(&c.gradation(0));
                v.map(|v| i64::from(master[v.clamp(0, i64::from(curves::MAX)) as usize]))
            }
        }
    };
    let v = match k {
        0 => per_channel.iter().sum::<i64>() / 3,
        k => per_channel[(k - 1) % 3],
    };
    (v >> 6).clamp(0, LEVEL_MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn positive() -> ImageCorrection {
        ImageCorrection::positive()
    }

    #[test]
    fn the_midtone_handle_is_where_the_middle_comes_from() {
        assert!((midtone_place(100) - 0.5).abs() < 1e-6);
        for v in (MIDTONE_RANGE.0..=MIDTONE_RANGE.1).step_by(7) {
            assert_eq!(midtone_at(midtone_place(v)), v);
            let t = curves::gamma(v as f64 / 100.0 + 1.0);
            let x = midtone_place(v) * curves::MAX as f32;
            assert!((t[x as usize] - curves::MAX / 2).abs() < 40, "{v}");
        }
        assert_eq!((midtone_at(1.0), midtone_at(0.0)), MIDTONE_RANGE);
    }

    /// The selective color picker's sample: each pixel through gamma 2.0 and the final LUTs,
    /// summed and divided as `GetPreviewPixel` does.
    #[test]
    fn color_sample_is_the_mean_after_the_final_luts() {
        let c = positive();
        let (g2, luts) = (gamma2_lut(), curves::final_luts(&c));
        let patch = [[9000, 5000, 3000], [9101, 5203, 3107]];
        let want: [u16; 3] = std::array::from_fn(|ch| {
            let sum: u32 = patch
                .iter()
                .map(|p| u32::from(luts[ch][usize::from(g2[usize::from(p[ch])])]))
                .sum();
            (sum / 2) as u16
        });
        assert_eq!(color_sample(&c, &patch), want);
        assert!(want[0] > want[1] && want[1] > want[2]);
    }

    #[test]
    fn levels_read_and_write_flexcolor_units() {
        let mut c = positive();
        assert_eq!(level(&c, 1, End::Shadow), 15);
        assert_eq!(level(&c, 0, End::Highlight), 225);
        assert!(set_level(&mut c, 2, End::Highlight, 240));
        assert_eq!(c.highlight4(), [14400, 14400, 240 << 6, 14400]);
        assert_eq!(level(&c, 0, End::Highlight), 240);
        assert!(!set_level(&mut c, 2, End::Highlight, 240));
    }

    #[test]
    fn all_channels_move_together_and_keep_their_offsets() {
        let mut c = ImageCorrection {
            shadow: Some(vec![0, 10 << 6, 12 << 6, 20 << 6]),
            ..positive()
        };
        assert_eq!(level(&c, 0, End::Shadow), 10);
        assert!(set_level(&mut c, 0, End::Shadow, 15));
        assert_eq!(c.shadow4(), [15 << 6, 15 << 6, 17 << 6, 25 << 6]);
    }

    #[test]
    fn highlight_stays_above_shadow() {
        let mut c = positive();
        set_level(&mut c, 1, End::Highlight, 3);
        let (s, h) = (c.shadow4()[1], c.highlight4()[1]);
        assert!(h > s, "{s} {h}");
        set_level(&mut c, 2, End::Shadow, 255);
        let (s, h) = (c.shadow4()[2], c.highlight4()[2]);
        assert!(h > s, "{s} {h}");
        assert_eq!(level(&c, 2, End::Shadow), 255);
    }

    #[test]
    fn output_levels_limit_the_picture() {
        let mut c = positive();
        c.apply_histogram = Some(false);
        assert!(!has_output(&c));
        assert_eq!(output(&c, 0, End::Highlight), 255);
        assert!(set_output(&mut c, 0, End::Shadow, 20));
        assert!(set_output(&mut c, 3, End::Highlight, 200));
        assert!(!set_output(&mut c, 3, End::Highlight, 200));
        assert_eq!(c.apply_histogram, Some(true), "an edit shows");
        assert_eq!(c.dot_color()[..10], [20, 20, 20, 0, 0, 0, 0, 255, 255, 200]);
        assert_eq!(output(&c, 0, End::Highlight), 255);
        let mut all = c.clone();
        assert!(set_output(&mut all, 0, End::Highlight, 255), "blue differs");
        assert_eq!(all.dot_color()[7..10], [255; 3]);
        // At Shadow and Highlight the picture has the output levels.
        let at = |c: &ImageCorrection, ch: usize, x: i64| {
            i64::from(curves::final_luts(c)[ch][x as usize]) * 255 / i64::from(curves::MAX)
        };
        let (sh, hi) = (c.shadow4()[1], c.highlight4()[1]);
        assert!((at(&c, 0, sh) - 20).abs() <= 1);
        assert!((at(&c, 2, hi) - 200).abs() <= 1);
        // Round-off goes on to white, Cut-off stops at the limit, Force is white.
        assert_eq!(at(&c, 2, i64::from(curves::MAX)), 254);
        assert!(set_end_point(&mut c, End::Highlight, EndPoint::CutOff));
        assert!(!set_end_point(&mut c, End::Highlight, EndPoint::CutOff));
        assert_eq!(c.end_points(), [1, 0]);
        assert!((at(&c, 2, i64::from(curves::MAX)) - 200).abs() <= 1);
        assert!(set_end_point(&mut c, End::Highlight, EndPoint::Force));
        assert_eq!(at(&c, 2, i64::from(curves::MAX)), 255);
        assert!(reset_output(&mut c) && !has_output(&c) && !reset_output(&mut c));
    }

    #[test]
    fn output_highlight_stays_above_output_shadow() {
        let mut c = positive();
        set_output(&mut c, 1, End::Highlight, 0);
        assert_eq!((c.dot_color()[0], c.dot_color()[7]), (0, 1));
        set_output(&mut c, 0, End::Shadow, 255);
        assert_eq!(c.dot_color()[..3], [254; 3]);
        assert_eq!(c.dot_color()[7..10], [255; 3]);
    }

    #[test]
    fn one_channel_of_the_neutral_point_moves_alone() {
        let mut c = positive();
        assert!(set_neutral_channel(&mut c, 2, 140));
        assert_eq!(neutral(&c), [128, 140, 128]);
        assert!(!set_neutral_channel(&mut c, 2, 140));
    }

    #[test]
    fn midtone_is_flexcolors_gamma_number() {
        let mut c = positive();
        assert_eq!(midtone(&c), 100);
        assert!(set_midtone(&mut c, 130));
        assert_eq!(c.gamma, Some(2.3));
        assert!(!set_midtone(&mut c, 130));
    }

    #[test]
    fn white_pick_keeps_the_cast_unless_asked() {
        // Linear values whose gamma-2 levels are about 200, 180, 160 (8-bit).
        let lin = |v8: f64| ((v8 * 64.0 / 16383.0).powi(2) * 16383.0) as u16;
        let px = [lin(200.0), lin(180.0), lin(160.0)];
        let mut c = positive();
        assert!(pick(&mut c, Pick::Highlight, &[px], false));
        let h = c.highlight4();
        assert_eq!(h[1], h[2]);
        assert!(((h[1] >> 6) - 180).abs() <= 1, "{h:?}");
        let mut c = positive();
        pick(&mut c, Pick::Highlight, &[px], true);
        let h = c.highlight4().map(|v| v >> 6);
        assert!((h[1] - 200).abs() <= 1 && (h[3] - 160).abs() <= 1, "{h:?}");
    }

    #[test]
    fn gray_pick_makes_the_patch_neutral() {
        let px = [5200u16, 4100, 2600];
        let mut c = positive();
        assert!(pick(&mut c, Pick::Neutral, &[px], false));
        let luts = curves::final_luts(&c);
        let g2 = gamma2_lut();
        let out: [i32; 3] =
            std::array::from_fn(|ch| i32::from(luts[ch][usize::from(g2[usize::from(px[ch])])]));
        let spread = out.iter().max().unwrap() - out.iter().min().unwrap();
        assert!(spread < 200, "{out:?}");
    }

    #[test]
    fn a_gray_pick_with_the_levels_off_reads_them_on() {
        let px = [5200u16, 4100, 2600];
        let (mut on, mut off) = (positive(), positive());
        on.apply_histogram = Some(true);
        off.apply_histogram = Some(false);
        assert!(pick(&mut on, Pick::Neutral, &[px], false));
        assert!(pick(&mut off, Pick::Neutral, &[px], false));
        assert_eq!(off, on);
    }

    #[test]
    fn curves_normalize_and_fill_all_seven() {
        let mut c = positive();
        assert!(!has_curves(&c));
        assert!(set_curve(
            &mut c,
            2,
            &[(255, 255), (0, 0), (64, 90), (64, 10)]
        ));
        assert_eq!(curve(&c, 2), [(0, 0), (64, 90), (255, 255)]);
        assert_eq!(c.gradations.as_ref().unwrap().len(), CURVES);
        assert!(has_curves(&c));
        assert!(!set_curve(&mut c, 2, &[(0, 0), (64, 90), (255, 255)]));
        let (x, y) = point_on_curve(&c, 2, 64);
        assert_eq!(x, 64);
        assert!(y > 64, "{y}");
        assert!(set_curve(&mut c, 2, &[]));
        assert!(!has_curves(&c));
    }

    #[test]
    fn curve_input_follows_the_levels() {
        let s = ImageSetting::new("t", positive());
        // Linear value whose gamma-2 level is half way between Shadow 15 and Highlight 225.
        let mid = (((15.0 + 225.0) / 2.0 * 64.0 / 16383.0f64).powi(2) * 16383.0) as u16;
        let v = curve_input(&s, 2.0, &[[mid; 3]], 0);
        assert!((v - 127).abs() <= 2, "{v}");
        let dark = curve_input(&s, 2.0, &[[0; 3]], 2);
        assert_eq!(dark, 0);
    }
}
