//! Roll exposure report (`docs/roadmap/roll-exposure-report.md`): every negative frame of a roll
//! measured on the linear scan (shadow, mid and highlight density over the film base), and a short
//! plain-language verdict for the roll: underexposed, overexposed, possibly pushed, metering that
//! varied between frames, and film base that drifts along the roll.
//!
//! Densities are on the full scale ([`DensityScale::full_scale`]), the scale rebate sampling
//! (`rebate.rs`) reports the film base on, so net densities over that base need no conversion.
//! The verdicts read the channel mean of the net densities. Every threshold is a constant here
//! and listed in the roadmap doc's Decisions.

use serde::Serialize;

use crate::density::{DensityScale, FULL_SCALE};
use crate::image::Image;
use crate::rebate;

/// The scale rebate sampling reports the film base on.
const SCALE: DensityScale = DensityScale::full_scale();

/// Nominal slope of a negative's characteristic curve (color negative; B&W developed normally is
/// close). Stop estimates use it, so they are approximate.
pub const NOMINAL_GAMMA: f32 = 0.6;
/// Width of the nominal curve's toe, log exposure units.
const TOE: f32 = 0.2;
/// Net shadow density (1st percentile over base) of a normally exposed frame, D.
pub const NORMAL_SHADOW: f32 = 0.12;
/// A frame whose shadows are less than this over the base is thin, D.
pub const THIN: f32 = 0.06;
/// A frame whose shadows are more than this over the base is dense, D.
pub const DENSE: f32 = 0.40;
/// Share of the frames that must be thin (or dense) for the roll to read underexposed
/// (overexposed).
pub const MAJORITY: f32 = 0.6;
/// Median highlight-to-shadow range above which the roll reads possibly pushed, D. Normal
/// development of an average scene gives about 1.2.
pub const PUSHED_RANGE: f32 = 1.45;
/// Consecutive frames moved by at least this in mid and highlight (same sign) count as an
/// exposure jump, D (about 1.4 stops at the nominal gamma).
pub const JUMP: f32 = 0.25;
/// ...as long as mid and highlight moved alike (the same scene shifted, not a new one), D.
pub const JUMP_MATCH: f32 = 0.12;
/// Jumps needed for "metering varied".
pub const MIN_JUMPS: usize = 2;
/// A frame's rebate denser than the roll's base by this much reads as fog or a light leak, D.
pub const BASE_DRIFT: f32 = 0.05;
/// Negative frames needed for any roll verdict.
pub const MIN_FRAMES: usize = 3;

const LOG2: f32 = std::f32::consts::LOG10_2;

/// One frame's film, measured on the linear scan. Densities per channel on the full scale.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FrameMeasure {
    /// 1st percentile density of the picture: the thin end (a negative's shadows).
    pub shadow: [f32; 3],
    /// Median density of the picture.
    pub mid: [f32; 3],
    /// 99th percentile density of the picture: the dense end (a negative's highlights).
    pub highlight: [f32; 3],
    /// 0.1th percentile density of the picture, for a base estimate when no rebate shows.
    pub clearest: [f32; 3],
    /// Share of the picture's pixels at full scale in any channel.
    pub clipped: f32,
    /// Film base sampled from this frame's rebate, when it shows.
    pub base: Option<[f32; 3]>,
}

/// Measures a frame on a linear scan. With its size on the film (across, along; cm) the frame's
/// picture is found and its rebate sampled for the film base; otherwise the whole image (less a
/// 3 % border) is the picture.
pub fn measure(image: &Image, size_cm: Option<(f32, f32)>) -> FrameMeasure {
    let film = size_cm.map(|cm| rebate::sample(image, cm, None));
    let work;
    let picture: Vec<[u16; 3]> = match film
        .as_ref()
        .and_then(|f| f.pictures.iter().max_by_key(|p| p.len()))
    {
        Some(p) => p.clone(),
        None => {
            work = image.downscale(1000);
            let (dx, dy) = (work.width * 3 / 100, work.height * 3 / 100);
            let mut px = Vec::with_capacity(work.width * work.height);
            for y in dy..work.height - dy {
                for x in dx..work.width - dx {
                    px.push(work.pixel(x, y));
                }
            }
            px
        }
    };
    let mut hist = vec![[0u32; 3]; usize::from(FULL_SCALE) + 1];
    let mut clipped = 0usize;
    for p in &picture {
        for c in 0..3 {
            hist[usize::from(p[c].min(FULL_SCALE))][c] += 1;
        }
        clipped += usize::from(p.iter().any(|&v| v >= FULL_SCALE));
    }
    let n = picture.len().max(1);
    // Density falls as the value rises: the p-th percentile density is the value with a share
    // p of the pixels at or above it.
    let pct = |p: f32| -> [f32; 3] {
        std::array::from_fn(|c| {
            let want = (p * n as f32).ceil().max(1.0) as usize;
            let mut seen = 0usize;
            for v in (0..hist.len()).rev() {
                seen += hist[v][c] as usize;
                if seen >= want {
                    return SCALE.density(v as f32);
                }
            }
            SCALE.density(0.0)
        })
    };
    let to_d = |t: [f32; 3]| t.map(|t| SCALE.density(t * SCALE.white));
    FrameMeasure {
        shadow: pct(0.01),
        mid: pct(0.5),
        highlight: pct(0.99),
        clearest: pct(0.001),
        clipped: clipped as f32 / n as f32,
        base: film.and_then(|f| f.base).map(to_d),
    }
}

/// Where the shadows of a frame sit over the base.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Band {
    Thin,
    Normal,
    Dense,
}

impl Band {
    fn of(shadow: f32) -> Band {
        if shadow < THIN {
            Band::Thin
        } else if shadow > DENSE {
            Band::Dense
        } else {
            Band::Normal
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Band::Thin => "thin",
            Band::Normal => "normal",
            Band::Dense => "dense",
        }
    }
}

/// One frame of the report: densities over the roll's film base, channel mean.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FrameRow {
    /// The frame number, or the file name when it has none.
    pub label: String,
    pub shadow: f32,
    pub mid: f32,
    pub highlight: f32,
    /// Per channel (R, G, B) net densities: shadow, mid, highlight.
    pub channels: [[f32; 3]; 3],
    /// The frame's own rebate base (absolute density, channel mean) when it shows.
    pub base: Option<f32>,
    pub clipped: f32,
    /// None when no rebate gave the film base (the shadows cannot be placed).
    pub band: Option<Band>,
}

impl FrameRow {
    /// Highlight less shadow.
    pub fn range(&self) -> f32 {
        self.highlight - self.shadow
    }
}

/// How the roll was exposed, judged from its shadows.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Exposure {
    Normal,
    /// About `stops` stops too little light; `at_least` when the shadows reached the base.
    Underexposed {
        stops: f32,
        at_least: bool,
    },
    Overexposed {
        stops: f32,
    },
    /// No verdict, and why.
    Unknown {
        reason: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Warning {
    /// Consecutive frames (labels) whose whole density moved together.
    MeteringVaried { pairs: Vec<(String, String)> },
    /// Frames (labels) whose rebate is denser than the roll's base, by how much.
    BaseDrift { frames: Vec<(String, f32)> },
}

/// What the roll catalog says, for notes next to the verdict.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RollNotes {
    pub stock: Option<String>,
    pub iso_box: Option<u32>,
    pub ei: Option<u32>,
    /// Recorded push (+) or pull (-), stops.
    pub push_pull: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RollReport {
    pub frames: Vec<FrameRow>,
    /// The roll's film base, absolute density per channel.
    pub base: [f32; 3],
    /// Frames whose rebate gave the base; 0 when it was estimated from the clearest film.
    pub base_frames: usize,
    pub exposure: Exposure,
    /// Highlights sit far over the shadows on most frames: possibly overdeveloped (pushed).
    pub pushed: bool,
    pub warnings: Vec<Warning>,
    /// Frames left out (not negatives, unreadable), with why.
    pub skipped: Vec<(String, String)>,
    /// Plain-language findings, verdict first.
    pub lines: Vec<Finding>,
}

/// What a line of the report is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FindingKind {
    /// The verdict in a few words.
    Verdict,
    /// What the verdict rests on.
    Detail,
    Warning,
    /// Context: the catalog, how the base was found, frames left out, caveats.
    Note,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    pub kind: FindingKind,
    pub text: String,
}

fn finding(kind: FindingKind, text: String) -> Finding {
    Finding { kind, text }
}

fn mean3(v: [f32; 3]) -> f32 {
    (v[0] + v[1] + v[2]) / 3.0
}

fn median(v: &mut [f32]) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f32::total_cmp);
    let m = v.len() / 2;
    if v.len().is_multiple_of(2) {
        (v[m - 1] + v[m]) / 2.0
    } else {
        v[m]
    }
}

/// Log exposure (relative) at which the nominal curve reaches net density `d`; the curve is a
/// straight line of slope [`NOMINAL_GAMMA`] with a soft toe into the base.
fn nominal_log_h(d: f32) -> f32 {
    let k = NOMINAL_GAMMA * TOE;
    TOE * ((d.max(0.005) / k).exp() - 1.0).ln()
}

/// Stops between frames whose shadows read `from` and `to` over base, on the nominal curve,
/// rounded to the half stop.
fn stops_between(from: f32, to: f32) -> f32 {
    let s = (nominal_log_h(to) - nominal_log_h(from)) / LOG2;
    (s.abs() * 2.0).round() / 2.0
}

fn stops_text(s: f32) -> String {
    let n = if s.fract() == 0.0 {
        format!("{s:.0}")
    } else {
        format!("{s:.1}")
    };
    format!("{n} stop{}", if s == 1.0 { "" } else { "s" })
}

fn list(labels: &[String]) -> String {
    match labels {
        [] => String::new(),
        [a] => a.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The report for a roll's negative frames (label and measure, in frame order). `skipped` are
/// the frames that could not be measured, shown with the report.
pub fn report(
    frames: &[(String, FrameMeasure)],
    skipped: Vec<(String, String)>,
    notes: &RollNotes,
) -> RollReport {
    let rebate: Vec<[f32; 3]> = frames.iter().filter_map(|(_, m)| m.base).collect();
    let base: [f32; 3] = if rebate.is_empty() {
        // The clearest film anywhere on the roll: base at best, a thin shadow at worst.
        std::array::from_fn(|c| {
            frames
                .iter()
                .map(|(_, m)| m.clearest[c])
                .fold(f32::INFINITY, f32::min)
        })
        .map(|v| if v.is_finite() { v } else { 0.0 })
    } else {
        std::array::from_fn(|c| median(&mut rebate.iter().map(|b| b[c]).collect::<Vec<_>>()))
    };
    let net = |v: [f32; 3]| -> [f32; 3] { std::array::from_fn(|c| (v[c] - base[c]).max(0.0)) };
    let rows: Vec<FrameRow> = frames
        .iter()
        .map(|(label, m)| {
            let ch = [net(m.shadow), net(m.mid), net(m.highlight)];
            let shadow = mean3(ch[0]);
            FrameRow {
                label: label.clone(),
                shadow,
                mid: mean3(ch[1]),
                highlight: mean3(ch[2]),
                channels: ch,
                base: m.base.map(mean3),
                clipped: m.clipped,
                band: (!rebate.is_empty()).then(|| Band::of(shadow)),
            }
        })
        .collect();

    let n = rows.len();
    let mut lines = Vec::new();
    let mut warnings = Vec::new();
    let enough = n >= MIN_FRAMES;
    let thin = rows.iter().filter(|r| r.band == Some(Band::Thin)).count();
    let dense = rows.iter().filter(|r| r.band == Some(Band::Dense)).count();
    let majority = |k: usize| k as f32 >= MAJORITY * n as f32;
    let shadow = median(&mut rows.iter().map(|r| r.shadow).collect::<Vec<_>>());
    let range = median(&mut rows.iter().map(FrameRow::range).collect::<Vec<_>>());

    let exposure = if !enough {
        Exposure::Unknown {
            reason: format!("{n} negative frame(s) measured; a roll verdict needs {MIN_FRAMES}."),
        }
    } else if rebate.is_empty() {
        Exposure::Unknown {
            reason: "No rebate (unexposed film) shows on any frame, so the film base is \
                     unknown and the shadows cannot be judged."
                .into(),
        }
    } else if majority(thin) {
        let at_least = shadow < 0.015;
        Exposure::Underexposed {
            stops: stops_between(NORMAL_SHADOW, shadow).max(0.5),
            at_least,
        }
    } else if majority(dense) {
        Exposure::Overexposed {
            stops: stops_between(NORMAL_SHADOW, shadow).max(0.5),
        }
    } else {
        Exposure::Normal
    };
    let pushed = enough && range > PUSHED_RANGE;

    // Exposure jumps between consecutive frames.
    let mut pairs = Vec::new();
    for w in rows.windows(2) {
        let (dm, dh) = (w[1].mid - w[0].mid, w[1].highlight - w[0].highlight);
        if dm.abs() >= JUMP
            && dh.abs() >= JUMP
            && dm.signum() == dh.signum()
            && (dm - dh).abs() <= JUMP_MATCH
        {
            pairs.push((w[0].label.clone(), w[1].label.clone()));
        }
    }
    if enough && pairs.len() >= MIN_JUMPS {
        warnings.push(Warning::MeteringVaried { pairs });
    }
    if !rebate.is_empty() {
        let b = mean3(base);
        let drift: Vec<(String, f32)> = rows
            .iter()
            .filter_map(|r| Some((r.label.clone(), r.base? - b)))
            .filter(|(_, d)| *d > BASE_DRIFT)
            .collect();
        if !drift.is_empty() {
            warnings.push(Warning::BaseDrift { frames: drift });
        }
    }

    // The words.
    let headline = match &exposure {
        Exposure::Normal => "Normal exposure".to_string(),
        Exposure::Underexposed { stops, at_least } => format!(
            "Underexposed, {} {}",
            if *at_least { "at least" } else { "about" },
            stops_text(*stops)
        ),
        Exposure::Overexposed { stops } => format!("Overexposed, about {}", stops_text(*stops)),
        Exposure::Unknown { .. } => "No exposure verdict".to_string(),
    };
    lines.push(finding(
        FindingKind::Verdict,
        if pushed {
            format!("{headline}; possibly overdeveloped (pushed)")
        } else {
            headline
        },
    ));
    match &exposure {
        Exposure::Normal => lines.push(finding(
 FindingKind::Detail,format!(
            "Shadows sit in the normal band on {} of {n} frames.",
            n - thin - dense
        ))),
        Exposure::Underexposed { .. } => lines.push(finding(
 FindingKind::Detail,format!(
            "Shadows are within {THIN:.2} D of the film base on {thin} of {n} frames: the roll \
             likely got less light than it needed. The stop count is approximate (nominal gamma \
             {NOMINAL_GAMMA})."
        ))),
        Exposure::Overexposed { .. } => lines.push(finding(
 FindingKind::Detail,format!(
            "Shadows are more than {DENSE:.2} D over the film base on {dense} of {n} frames: the \
             roll likely got more light than it needed. Negative film holds this well. The stop \
             count is approximate (nominal gamma {NOMINAL_GAMMA})."
        ))),
        Exposure::Unknown { reason } => lines.push(finding(
 FindingKind::Detail,reason.clone())),
    }
    if pushed {
        let recorded = notes.push_pull.filter(|p| *p > 0.0);
        lines.push(finding(
            FindingKind::Detail,
            format!(
                "Highlights sit {range:.2} D over the shadows on the median frame (normal \
             development stays under {PUSHED_RANGE:.2}): the roll was possibly overdeveloped or \
             pushed{}.",
                recorded.map_or(String::new(), |p| format!(
                    ", as the recorded push of {p:+} stops says"
                ))
            ),
        ));
    }
    for w in &warnings {
        match w {
            Warning::MeteringVaried { pairs } => {
                let p: Vec<String> = pairs.iter().map(|(a, b)| format!("{a}-{b}")).collect();
                lines.push(finding(
 FindingKind::Warning,format!(
                    "Exposure jumped between frames {}: the whole frame moved by more than about \
                     {:.1} stops. Bracketing, changing light or metering that varied.",
                    list(&p),
                    JUMP / NOMINAL_GAMMA / LOG2
                )));
            }
            Warning::BaseDrift { frames } => {
                let f: Vec<String> = frames
                    .iter()
                    .map(|(l, d)| format!("{l} (+{d:.2} D)"))
                    .collect();
                lines.push(finding(
                    FindingKind::Warning,
                    format!(
                        "The unexposed film is denser than the rest of the roll on frame{} {}: \
                     possibly fog or a light leak.",
                        if frames.len() == 1 { "" } else { "s" },
                        list(&f)
                    ),
                ));
            }
        }
    }
    if let (Some(ei), Some(iso)) = (notes.ei, notes.iso_box.filter(|i| *i > 0))
        && ei != iso
    {
        let s = (ei as f32 / iso as f32).log2();
        lines.push(finding(
            FindingKind::Note,
            format!(
                "Rated at EI {ei} on ISO {iso} film ({} {} box speed).",
                stops_text((s.abs() * 2.0).round() / 2.0),
                if s > 0.0 { "over" } else { "under" }
            ),
        ));
    }
    if rebate.is_empty() && enough {
        lines.push(finding(
            FindingKind::Note,
            "The film base was estimated from the clearest film: scan with some rebate around \
             the frames for an exposure verdict."
                .into(),
        ));
    }
    if !skipped.is_empty() {
        lines.push(finding(
            FindingKind::Note,
            format!(
                "{} frame(s) left out: {}.",
                skipped.len(),
                list(
                    &skipped
                        .iter()
                        .map(|(l, why)| format!("{l} ({why})"))
                        .collect::<Vec<_>>()
                )
            ),
        ));
    }
    if enough {
        lines.push(finding(
            FindingKind::Note,
            "Scene content moves density too (snow is dense, night is thin): this reads the \
             roll as a whole, as a likelihood, not single frames."
                .into(),
        ));
    }
    RollReport {
        frames: rows,
        base,
        base_frames: rebate.len(),
        exposure,
        pushed,
        warnings,
        skipped,
        lines,
    }
}

impl RollReport {
    /// The verdict in a few words ("Normal exposure", "Underexposed, about 1 stop").
    pub fn headline(&self) -> &str {
        self.lines.first().map_or("", |l| l.text.as_str())
    }

    /// The whole report as pretty JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Frame rows as CSV: net densities (channel mean and per channel), range, own base, clip.
    pub fn to_csv(&self) -> String {
        let mut out = String::from(
            "frame,shadow,mid,highlight,range,band,shadow_r,shadow_g,shadow_b,mid_r,mid_g,mid_b,\
             highlight_r,highlight_g,highlight_b,base,clipped\n",
        );
        for r in &self.frames {
            let label = if r.label.contains([',', '"']) {
                format!("\"{}\"", r.label.replace('"', "\"\""))
            } else {
                r.label.clone()
            };
            let ch: Vec<String> = r
                .channels
                .iter()
                .flat_map(|c| c.iter().map(|v| format!("{v:.3}")))
                .collect();
            out += &format!(
                "{label},{:.3},{:.3},{:.3},{:.3},{},{},{},{:.4}\n",
                r.shadow,
                r.mid,
                r.highlight,
                r.range(),
                r.band.map_or("", Band::label),
                ch.join(","),
                r.base.map_or(String::new(), |b| format!("{b:.3}")),
                r.clipped,
            );
        }
        out
    }

    /// The report as text: the findings, then a table of the frames.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for l in &self.lines {
            out += &l.text;
            out.push('\n');
        }
        out += &format!(
            "\nFilm base {:.2} {:.2} {:.2} D (R G B), {}\n\n",
            self.base[0],
            self.base[1],
            self.base[2],
            if self.base_frames > 0 {
                format!("from the rebate of {} frame(s)", self.base_frames)
            } else {
                "estimated from the clearest film".into()
            }
        );
        out += "frame     shadow   mid  highlight  range  band    base   clip\n";
        for r in &self.frames {
            out += &format!(
                "{:<8} {:>6.2} {:>6.2} {:>9.2} {:>6.2}  {:<6} {:>5} {:>5.1}%\n",
                r.label,
                r.shadow,
                r.mid,
                r.highlight,
                r.range(),
                r.band.map_or("", Band::label),
                r.base.map_or("-".into(), |b| format!("{b:.2}")),
                r.clipped * 100.0
            );
        }
        out
    }
}

/// Synthetic negatives with a known exposure, development and fog, for tests and fixtures: a
/// single 35 mm frame (24 x 36 mm) with rebate around it, on a nominal film curve.
#[doc(hidden)]
pub mod synthetic {
    use super::*;

    /// One frame as shot and developed.
    #[derive(Clone, Copy, Debug, Default)]
    pub struct Shot {
        /// Picks the scene (its key and pattern).
        pub scene: u32,
        /// Exposure off the meter, stops (negative is under).
        pub ev: f32,
        /// Development push, stops: each stop raises the curve's slope by 30 % and the film's
        /// speed by a third of a stop.
        pub push: f32,
        /// Extra density over the whole frame, rebate included (fog, a light leak), D.
        pub fog: f32,
        /// B&W: neutral base, equal channels.
        pub bw: bool,
    }

    /// The image's size on the film, cm (across, along).
    pub const SIZE_CM: (f32, f32) = (2.9, 4.1);
    const DPI: f32 = 400.0;
    const COLOR_BASE: [f32; 3] = [0.22, 0.52, 0.80];
    const BW_BASE: [f32; 3] = [0.30; 3];
    /// Scene log luminance range around mid gray (about 7 stops).
    const DARKEST: f32 = -1.2;
    const BRIGHTEST: f32 = 0.9;

    /// Net density of log exposure `x` (0 at a metered mid gray): a straight line of slope
    /// gamma with a soft toe, where `x` = -1.2 lands at about 0.12 D.
    pub fn net_density(x: f32, push: f32) -> f32 {
        let gamma = NOMINAL_GAMMA * (1.0 + 0.3 * push);
        let z = (x + 1.308) / TOE;
        // Softplus without overflow.
        let sp = if z > 20.0 { z } else { z.exp().ln_1p() };
        gamma * TOE * sp
    }

    fn hash(x: u32, y: u32, s: u32) -> f32 {
        let mut h = x
            .wrapping_mul(0x9E37_79B9)
            .wrapping_add(y.wrapping_mul(0x85EB_CA6B))
            .wrapping_add(s.wrapping_mul(0xC2B2_AE35));
        h ^= h >> 15;
        h = h.wrapping_mul(0x2C1B_3C6D);
        h ^= h >> 12;
        (h & 0xFFFF) as f32 / 65535.0
    }

    /// The frame's linear scan and its size on the film.
    pub fn frame(shot: &Shot) -> (Image, (f32, f32)) {
        let px = |cm: f32| (cm / 2.54 * DPI).round() as usize;
        let (w, h) = (px(SIZE_CM.0), px(SIZE_CM.1));
        let (pw, ph) = (px(2.4), px(3.6));
        let (x0, y0) = ((w - pw) / 2, (h - ph) / 2);
        let base = if shot.bw { BW_BASE } else { COLOR_BASE };
        let s = shot.scene;
        // The scene's key and the direction and frequency of its pattern.
        let key = (hash(s, 1, 7) - 0.5) * 0.2;
        let (a, b) = (1.0 + 2.0 * hash(s, 2, 7), 0.5 + 2.0 * hash(s, 3, 7));
        let phase = hash(s, 4, 7) * std::f32::consts::TAU;
        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let inside = (x0..x0 + pw).contains(&x) && (y0..y0 + ph).contains(&y);
                let net = if inside {
                    let (u, v) = ((x - x0) as f32 / pw as f32, (y - y0) as f32 / ph as f32);
                    let t = 0.5
                        + 0.5
                            * (std::f32::consts::TAU * (u * a + v * b) + phase).sin()
                            * (0.8 + 0.2 * (7.0 * u).cos());
                    let l = DARKEST + (BRIGHTEST - DARKEST) * t.clamp(0.0, 1.0) + key;
                    net_density(l + (shot.ev + shot.push / 3.0) * LOG2, shot.push)
                } else {
                    0.0
                };
                let grain = (hash(x as u32, y as u32, s) - 0.5) * 0.01;
                for c in 0..3 {
                    let d = base[c] + shot.fog + net + grain;
                    let v = (f32::from(FULL_SCALE) * 10f32.powf(-d)).round();
                    img.data[(y * w + x) * 3 + c] = v.clamp(1.0, f32::from(FULL_SCALE)) as u16;
                }
            }
        }
        (img, SIZE_CM)
    }

    /// A roll: `n` frames, each a different scene, with `f` setting each frame's shot.
    pub fn roll(n: u32, f: impl Fn(u32) -> Shot) -> Vec<(String, FrameMeasure)> {
        (0..n)
            .map(|i| {
                let shot = Shot { scene: i, ..f(i) };
                let (img, cm) = frame(&shot);
                ((i + 1).to_string(), measure(&img, Some(cm)))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::synthetic::{Shot, roll};
    use super::*;

    fn run(frames: &[(String, FrameMeasure)]) -> RollReport {
        report(frames, Vec::new(), &RollNotes::default())
    }

    fn shot(ev: f32, push: f32) -> Shot {
        Shot {
            ev,
            push,
            ..Shot::default()
        }
    }

    #[test]
    fn the_synthetic_film_curve_has_its_nominal_shadow_and_slope() {
        use synthetic::net_density;
        assert!((net_density(-1.2, 0.0) - NORMAL_SHADOW).abs() < 0.005);
        let slope = (net_density(0.3, 0.0) - net_density(0.0, 0.0)) / 0.3;
        assert!((slope - NOMINAL_GAMMA).abs() < 0.01, "{slope}");
        // The stop estimate inverts the same curve.
        let one_under = net_density(-1.2 - LOG2, 0.0);
        assert_eq!(stops_between(NORMAL_SHADOW, one_under), 1.0);
    }

    #[test]
    fn measure_finds_the_rebate_base_and_the_picture() {
        let (img, cm) = synthetic::frame(&shot(0.0, 0.0));
        let m = measure(&img, Some(cm));
        let base = m.base.expect("rebate found");
        for (c, want) in [0.22f32, 0.52, 0.80].iter().enumerate() {
            assert!((base[c] - want).abs() < 0.02, "{base:?}");
            let shadow = m.shadow[c] - base[c];
            assert!((0.08..0.25).contains(&shadow), "{c}: {shadow}");
        }
        assert_eq!(m.clipped, 0.0);
        assert!(m.highlight[1] - m.shadow[1] > 0.9);
        // Without a size there is no rebate to sample.
        assert_eq!(measure(&img, None).base, None);
    }

    #[test]
    fn a_correctly_exposed_roll_reads_normal_with_no_warnings() {
        let r = run(&roll(8, |_| shot(0.0, 0.0)));
        assert_eq!(r.exposure, Exposure::Normal, "{:#?}", r.frames);
        assert!(!r.pushed, "{:#?}", r.frames);
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        assert_eq!(r.headline(), "Normal exposure");
        assert_eq!(r.base_frames, 8);
        assert!(r.frames.iter().all(|f| f.band == Some(Band::Normal)));
        // Half a stop either way is still normal.
        let r = run(&roll(8, |i| shot(if i % 2 == 0 { 0.5 } else { -0.5 }, 0.0)));
        assert_eq!(r.exposure, Exposure::Normal);
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    }

    #[test]
    fn a_roll_one_stop_under_reads_underexposed_about_one_stop() {
        let r = run(&roll(8, |_| shot(-1.0, 0.0)));
        assert_eq!(
            r.exposure,
            Exposure::Underexposed {
                stops: 1.0,
                at_least: false
            },
            "{:#?}",
            r.frames
        );
        assert!(!r.pushed);
        assert_eq!(r.headline(), "Underexposed, about 1 stop");
        let thin = r
            .frames
            .iter()
            .filter(|f| f.band == Some(Band::Thin))
            .count();
        assert!(thin >= 6, "{thin}");
        // Two under reaches the base: the estimate becomes a lower bound.
        let r = run(&roll(8, |_| shot(-2.5, 0.0)));
        assert!(
            matches!(r.exposure, Exposure::Underexposed { stops, .. } if stops >= 2.0),
            "{:?}",
            r.exposure
        );
    }

    #[test]
    fn a_roll_pushed_one_stop_reads_possibly_pushed() {
        let r = run(&roll(8, |_| shot(0.0, 1.0)));
        assert!(r.pushed, "{:#?}", r.frames);
        assert_eq!(r.exposure, Exposure::Normal);
        assert_eq!(
            r.headline(),
            "Normal exposure; possibly overdeveloped (pushed)"
        );
        // The recorded push is quoted.
        let notes = RollNotes {
            push_pull: Some(1.0),
            ..RollNotes::default()
        };
        let r = report(&roll(8, |_| shot(0.0, 1.0)), Vec::new(), &notes);
        assert!(
            r.lines
                .iter()
                .any(|l| l.text.contains("recorded push of +1"))
        );
        // Rated at twice the box speed and pushed: the push makes up most of the lost stop.
        let notes = RollNotes {
            iso_box: Some(400),
            ei: Some(800),
            ..RollNotes::default()
        };
        let r = report(&roll(8, |_| shot(-1.0, 1.0)), Vec::new(), &notes);
        assert_eq!(r.exposure, Exposure::Normal, "{:#?}", r.frames);
        assert!(
            r.lines
                .iter()
                .any(|l| l.text.contains("1 stop over box speed"))
        );
    }

    #[test]
    fn a_roll_two_stops_over_reads_overexposed() {
        let r = run(&roll(6, |_| shot(2.0, 0.0)));
        assert!(
            matches!(r.exposure, Exposure::Overexposed { stops } if (1.5..=2.5).contains(&stops)),
            "{:?} {:#?}",
            r.exposure,
            r.frames
        );
        // One stop over is within color negative's normal band.
        assert_eq!(run(&roll(6, |_| shot(1.0, 0.0))).exposure, Exposure::Normal);
    }

    #[test]
    fn metering_that_jumps_between_frames_is_flagged() {
        // The same scene bracketed: 0, +1.5, 0, +1.5 ...
        let frames: Vec<_> = (0..6)
            .map(|i| {
                let s = Shot {
                    scene: 3,
                    ev: if i % 2 == 0 { 0.0 } else { 1.5 },
                    ..Shot::default()
                };
                let (img, cm) = synthetic::frame(&s);
                ((i + 1).to_string(), measure(&img, Some(cm)))
            })
            .collect();
        let r = run(&frames);
        let Some(Warning::MeteringVaried { pairs }) = r.warnings.first() else {
            panic!("{:?} {:#?}", r.warnings, r.frames);
        };
        assert_eq!(pairs.len(), 5);
        assert!(r.lines.iter().any(|l| l.text.contains("Exposure jumped")));
    }

    #[test]
    fn fog_on_the_first_frames_is_a_base_drift_warning() {
        let r = run(&roll(8, |i| Shot {
            fog: if i < 2 { 0.12 } else { 0.0 },
            ..Shot::default()
        }));
        assert_eq!(
            r.warnings,
            vec![Warning::BaseDrift {
                frames: r
                    .frames
                    .iter()
                    .take(2)
                    .map(|f| (f.label.clone(), f.base.unwrap() - mean3(r.base)))
                    .collect()
            }]
        );
        let Warning::BaseDrift { frames } = &r.warnings[0] else {
            unreachable!()
        };
        assert!(frames.iter().all(|(_, d)| (d - 0.12).abs() < 0.03));
        assert_eq!(r.exposure, Exposure::Normal);
    }

    #[test]
    fn without_rebate_or_with_too_few_frames_there_is_no_exposure_verdict() {
        let frames: Vec<_> = (0..4)
            .map(|i| {
                let (img, _) = synthetic::frame(&Shot {
                    scene: i,
                    ev: -1.0,
                    ..Shot::default()
                });
                (i.to_string(), measure(&img, None))
            })
            .collect();
        let r = run(&frames);
        assert!(matches!(r.exposure, Exposure::Unknown { .. }));
        assert_eq!(r.base_frames, 0);
        assert!(r.lines.iter().any(|l| l.text.contains("estimated")));
        let r = run(&roll(2, |_| shot(-1.0, 0.0)));
        assert!(matches!(r.exposure, Exposure::Unknown { .. }));
        assert!(r.warnings.is_empty());
    }

    #[test]
    fn csv_and_text_list_every_frame() {
        let r = report(
            &roll(3, |_| shot(0.0, 0.0)),
            vec![("4".into(), "slide film".into())],
            &RollNotes::default(),
        );
        let csv = r.to_csv();
        assert_eq!(csv.lines().count(), 4);
        assert!(csv.lines().nth(1).unwrap().starts_with("1,0."));
        assert_eq!(
            csv.lines().next().unwrap().split(',').count(),
            csv.lines().nth(1).unwrap().split(',').count()
        );
        let text = r.to_text();
        assert!(text.contains("from the rebate of 3 frame(s)"));
        assert!(text.contains("4 (slide film)"));
        let json = serde_json::to_value(&r).unwrap();
        assert_eq!(json["exposure"]["kind"], "normal");
        assert_eq!(json["frames"][0]["band"], "normal");
    }
}
