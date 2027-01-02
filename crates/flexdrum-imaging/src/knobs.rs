//! The engines' adjustment knobs, described once: what each slider is called, its range, step
//! and neutral value, how its number reads, and how it reads and writes a setting. The app builds
//! its sliders, their sync, apply and reset, and the panel rows from [`KNOBS`].
//!
//! Values are in slider units: the classic engine's integers as FlexColor stores them, exposure
//! in EV, balance as density offsets, crosstalk in percent.

use crate::develop::{self, Adjustments, Sharpening};
use crate::negative::{DEFAULT_CROSSTALK, MAX_CROSSTALK, MAX_SATURATION};
use crate::pipeline::EngineChoice;
use crate::settings::{ImageCorrection, ImageSetting};
use crate::tone::{self, End, LEVEL_MAX, MIDTONE_RANGE};
use crate::white_balance::{KELVIN_RANGE, REFERENCE_KELVIN, TINT_RANGE, TempTint};

/// One knob of [`KNOBS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KnobId {
    Saturation,
    Contrast,
    Brightness,
    Midtone,
    ShadowDepth,
    /// Levels: Shadow and Highlight of all channels, then of R, G, B.
    Shadow,
    ShadowRed,
    ShadowGreen,
    ShadowBlue,
    Highlight,
    HighlightRed,
    HighlightGreen,
    HighlightBlue,
    /// The neutral point of R, G and B (FlexColor's gray sliders).
    NeutralRed,
    NeutralGreen,
    NeutralBlue,
    /// Output levels: what Shadow and Highlight become, of all channels, then of R, G, B.
    OutputShadow,
    OutputShadowRed,
    OutputShadowGreen,
    OutputShadowBlue,
    OutputHighlight,
    OutputHighlightRed,
    OutputHighlightGreen,
    OutputHighlightBlue,
    AutoShadow,
    AutoHighlight,
    UsmAmount,
    UsmRadius,
    UsmThreshold,
    UsmDarkLimit,
    ColorNoise,
    /// The Print and Flat engines' sharpener ([`develop::ModernSharpening`]).
    ModernAmount,
    ModernRadius,
    ModernGrain,
    /// The Print and Flat engines' noise reduction ([`develop::NoiseReduction`]).
    NoiseGrain,
    NoiseGrainSize,
    NoiseDetail,
    NoiseColor,
    NoiseColorSize,
    NoiseShadows,
    Exposure,
    Red,
    Green,
    Blue,
    PrintContrast,
    /// The Print engine's tone sliders ([`crate::print_tone::PrintTone`]), percent.
    PrintHighlights,
    PrintShadows,
    PrintWhites,
    PrintBlacks,
    /// The slide engine's dense-shadow recovery, percent.
    DarkDetail,
    /// The Print and Flat engines' saturation, percent.
    PrintSaturation,
    /// White balance as temperature (kelvin) and tint, another view of Red, Green and Blue.
    Temperature,
    Tint,
    Crosstalk,
    /// How much of the last match to a reference picture applies, percent.
    MatchAmount,
    /// How much of the `.cube` LUT over the picture applies, percent.
    LutAmount,
    /// The slide engine's faded-dye restoration, percent; setting it refits the white balance.
    FadeRestore,
    DustLevel,
    /// Selective color correction: ColorCorr entry `hue * 6 + added`, both indices into
    /// [`crate::color::HUES`] (the hue region corrected, the color added to it).
    ColorCorr(u8),
}

/// The inspector section a knob's row sits in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    /// Under the engine choice.
    Conversion,
    /// Exposure, contrast and the tones.
    Light,
    /// The white balance and the saturation.
    Balance,
    Levels,
    OutputLevels,
    Noise,
    Sharpening,
    Negative,
    /// The `.cube` LUT over the picture.
    Lut,
    Dust,
    /// Selective color correction.
    Color,
}

/// How a knob's value reads next to its label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Integer,
    Percent,
    /// Tenths of a pixel, shown in pixels.
    TenthsPx,
    Ev,
    Fixed2,
    Signed3,
    /// FlexColor's Auto %: a clip percentage above 0, 0.8 % at 0, none at -1, headroom below.
    AutoPct,
    /// Microns on the film.
    Microns,
    /// A percentage with one decimal.
    Fixed1Pct,
    /// A color temperature in kelvin.
    Kelvin,
    /// A whole number with its sign.
    SignedInt,
}

impl Format {
    pub fn show(self, v: f32) -> String {
        match self {
            Format::Integer => format!("{v:.0}"),
            Format::Percent => format!("{v:.0}%"),
            Format::TenthsPx => format!("{:.1} px", v / 10.0),
            Format::Ev => format!("{v:+.2} EV"),
            Format::Fixed2 => format!("{v:.2}"),
            Format::Signed3 => format!("{v:+.3}"),
            Format::AutoPct => match v.round() as i64 {
                0 => "0.8%".into(),
                -1 => "0%".into(),
                n => format!("{n}%"),
            },
            Format::Microns => format!("{v:.0} \u{b5}m"),
            Format::Fixed1Pct => format!("{v:.1}%"),
            Format::Kelvin => format!("{v:.0} K"),
            Format::SignedInt => match v.round() {
                0.0 => "0".into(),
                n => format!("{n:+.0}"),
            },
        }
    }
}

impl Format {
    /// The value as a typed entry starts out: the number of [`Format::show`] without its unit,
    /// so it can be edited and typed back (issue 749).
    pub fn edit_text(self, v: f32) -> String {
        match self {
            Format::Integer | Format::Percent | Format::Microns | Format::Kelvin => {
                format!("{v:.0}")
            }
            Format::TenthsPx => format!("{:.1}", v / 10.0),
            Format::Ev => format!("{v:+.2}"),
            Format::Fixed2 => format!("{v:.2}"),
            Format::Signed3 => format!("{v:+.3}"),
            Format::Fixed1Pct => format!("{v:.1}"),
            Format::SignedInt => format!("{:.0}", v.round()),
            Format::AutoPct => match v.round() as i64 {
                0 => "0.8".into(),
                -1 => "0".into(),
                n => n.to_string(),
            },
        }
    }

    /// A typed value in slider units, or None when `text` is not a number. The unit may be left
    /// on ("+0.5 EV", "70 %", "1.2 px"), and a decimal comma reads as a point.
    pub fn parse(self, text: &str) -> Option<f32> {
        // Whole-number values read a comma as a thousands mark ("6,500 K"); the others read it
        // as a decimal mark ("0,5").
        let whole = matches!(
            self,
            Format::Integer
                | Format::Percent
                | Format::Microns
                | Format::Kelvin
                | Format::SignedInt
        );
        let t = if whole {
            text.trim().replace(',', "")
        } else {
            text.trim().replace(',', ".")
        };
        let end = t
            .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '+' | '-')))
            .unwrap_or(t.len());
        let (number, unit) = t.split_at(end);
        let unit = unit.trim().to_ascii_lowercase();
        if self == Format::AutoPct {
            // The shown numbers, not the stored ones: "0.8 %" is 0, "0 %" is -1.
            let v: f32 = number.parse().ok()?;
            return match unit.as_str() {
                "" | "%" if v == 0.0 => Some(-1.0),
                "" | "%" if v > 0.0 && v < 1.0 => Some(0.0),
                "" | "%" => Some(v),
                _ => None,
            };
        }
        let known = ["", "ev", "%", "px", "\u{b5}m", "um", "k"];
        if !known.contains(&unit.as_str()) {
            return None;
        }
        let v: f32 = number.parse().ok()?;
        if !v.is_finite() {
            return None;
        }
        Some(match self {
            Format::TenthsPx => v * 10.0,
            _ => v,
        })
    }
}

/// A slider over one adjustment of a setting.
#[derive(Clone, Copy, Debug)]
pub struct Knob {
    pub id: KnobId,
    /// The row's id, which the UI tests address it by. Programs on the control connection (the
    /// Stream Deck plugin) keep it in their settings too, so a new name breaks their keys.
    pub test_id: &'static str,
    pub label: &'static str,
    pub section: Section,
    pub min: f32,
    pub max: f32,
    /// The lowest and highest value that can be typed, and that a file can bring: FlexColor's own
    /// range, where a slider over all of it would be too coarse. Else the slider's range.
    pub limits: (f32, f32),
    pub step: f32,
    /// Where Reset puts it.
    pub neutral: f32,
    pub format: Format,
    /// The slider fills from the neutral point (values that go either way) rather than the left.
    pub centered: bool,
    /// A color adjustment, hidden for gray documents.
    pub color: bool,
    get: fn(&ImageSetting) -> Option<f32>,
    set: fn(&mut ImageSetting, f32) -> bool,
}

impl Knob {
    /// `v` inside the knob's limits, on its step: what a typed value becomes.
    pub fn fit(&self, v: f32) -> f32 {
        let (min, max) = self.limits;
        let v = v.clamp(min, max);
        if self.step > 0.0 {
            (self.min + ((v - self.min) / self.step).round() * self.step).clamp(min, max)
        } else {
            v
        }
    }

    /// `v` moved by whole steps of the slider, up or down. It stops at the ends of the slider; a
    /// value that was typed past an end only moves back.
    pub fn stepped(&self, v: f32, steps: i32) -> f32 {
        let (low, high) = (self.min.min(v), self.max.max(v));
        match steps {
            0 => v,
            n => self.fit(v + n as f32 * self.step).clamp(low, high),
        }
    }

    /// The knob's value in `s`, or None when the setting's engine has no such knob.
    pub fn get(&self, s: &ImageSetting) -> Option<f32> {
        (self.get)(s)
    }

    /// Stores `v` in `s` (integers rounded as FlexColor stores them). False when nothing was
    /// stored: the engine has no such knob, or the dust level or crosstalk is already `v`.
    pub fn set(&self, s: &mut ImageSetting, v: f32) -> bool {
        (self.set)(s, v)
    }

    /// Whether the knob has a row for `s`: its engine has it, and it is not a color knob on a gray
    /// document.
    pub fn shows(&self, s: &ImageSetting) -> bool {
        self.get(s).is_some() && !(self.color && develop::is_gray(s))
    }
}

/// The knob described by `id`.
pub fn knob(id: KnobId) -> &'static Knob {
    KNOBS
        .iter()
        .find(|k| k.id == id)
        .expect("every KnobId is in KNOBS")
}

/// The classic engine's adjustments, for [`classic_get`] and [`classic_set`].
struct Classic {
    saturation: i64,
    contrast: i64,
    brightness: i64,
    sharpen: Sharpening,
}

/// The Print and Flat engines' adjustments, for [`negative_get`] and [`negative_set`].
struct Negative {
    exposure: f32,
    balance: [f32; 3],
    print_contrast: Option<f32>,
}

fn classic(s: &ImageSetting) -> Option<Classic> {
    match develop::adjustments(s) {
        Adjustments::Classic {
            saturation,
            contrast,
            brightness,
            sharpen,
        } => Some(Classic {
            saturation,
            contrast,
            brightness,
            sharpen,
        }),
        Adjustments::Negative { .. } => None,
    }
}

fn negative(s: &ImageSetting) -> Option<Negative> {
    match develop::adjustments(s) {
        Adjustments::Negative {
            exposure,
            balance,
            print_contrast,
        } => Some(Negative {
            exposure,
            balance,
            print_contrast,
        }),
        Adjustments::Classic { .. } => None,
    }
}

fn classic_get(s: &ImageSetting, field: fn(&mut Classic) -> &mut i64) -> Option<f32> {
    classic(s).map(|mut c| *field(&mut c) as f32)
}

/// Rounds `v` to the integer FlexColor stores.
fn classic_set(s: &mut ImageSetting, v: f32, field: fn(&mut Classic) -> &mut i64) -> bool {
    let Some(mut c) = classic(s) else {
        return false;
    };
    *field(&mut c) = v.round() as i64;
    develop::set_adjustments(
        s,
        &Adjustments::Classic {
            saturation: c.saturation,
            contrast: c.contrast,
            brightness: c.brightness,
            sharpen: c.sharpen,
        },
    );
    true
}

fn negative_get(s: &ImageSetting, field: fn(&mut Negative) -> Option<&mut f32>) -> Option<f32> {
    negative(s).and_then(|mut n| field(&mut n).copied())
}

fn negative_set(
    s: &mut ImageSetting,
    v: f32,
    field: fn(&mut Negative) -> Option<&mut f32>,
) -> bool {
    let Some(mut n) = negative(s) else {
        return false;
    };
    let Some(f) = field(&mut n) else {
        return false;
    };
    *f = v;
    develop::set_adjustments(
        s,
        &Adjustments::Negative {
            exposure: n.exposure,
            balance: n.balance,
            print_contrast: n.print_contrast,
        },
    );
    true
}

/// The correction of a setting the classic engine renders.
fn classic_correction(s: &ImageSetting) -> Option<&ImageCorrection> {
    matches!(develop::choice(s), EngineChoice::Classic).then_some(&s.correction)
}

fn tone_get(s: &ImageSetting, f: fn(&ImageCorrection) -> i64) -> Option<f32> {
    classic_correction(s).map(|c| f(c) as f32)
}

/// Stores a classic tone value, rounded as FlexColor stores it; false when it is already `v`.
fn tone_set(s: &mut ImageSetting, v: f32, f: fn(&mut ImageCorrection, i64) -> bool) -> bool {
    classic_correction(s).is_some() && f(&mut s.correction, v.round() as i64)
}

/// The get and set of a classic engine knob stored in `field`.
macro_rules! classic {
    ($($field:ident).+) => {
        (
            |s| classic_get(s, |c| &mut c.$($field).+),
            |s, v| classic_set(s, v, |c| &mut c.$($field).+),
        )
    };
}

/// The get and set of a level that the classic and the Print engine have ([`develop::levels`]).
macro_rules! levels {
    (|$c:ident| $get:expr, |$m:ident, $v:ident| $set:expr) => {
        (
            |s| develop::levels(s).map(|$c| $get as f32),
            |s, v| {
                let $v = v.round() as i64;
                develop::edit_levels(s, |$m| $set)
            },
        )
    };
}

/// The get and set of a classic tone value through `tone`'s reader and writer.
macro_rules! tone {
    (|$c:ident| $get:expr, |$m:ident, $v:ident| $set:expr) => {
        (
            |s| tone_get(s, |$c| $get),
            |s, v| tone_set(s, v, |$m, $v| $set),
        )
    };
}

/// The get and set of one level.
macro_rules! level {
    ($ch:expr, $end:expr) => {
        levels!(|c| tone::level(&c, $ch, $end), |c, v| tone::set_level(
            c, $ch, $end, v
        ))
    };
}

/// The get and set of one output level of the classic engine.
macro_rules! output {
    ($ch:expr, $end:expr) => {
        tone!(|c| tone::output(c, $ch, $end), |c, v| tone::set_output(
            c, $ch, $end, v
        ))
    };
}

/// The get and set of one channel of the neutral point.
macro_rules! neutral {
    ($ch:expr) => {
        levels!(|c| tone::neutral(&c)[$ch - 1], |c, v| {
            tone::set_neutral_channel(c, $ch, v)
        })
    };
}

/// The get and set of a Print and Flat engine knob; `field` projects to it, or None.
macro_rules! negative {
    (|$n:ident| $field:expr) => {
        (
            |s| negative_get(s, |$n| $field),
            |s, v| negative_set(s, v, |$n| $field),
        )
    };
}

/// The get and set of the temperature or tint of a Print or Flat setting's white balance.
macro_rules! temp_tint {
    ($field:ident) => {
        (
            |s| develop::temp_tint(s).map(|w| w.$field),
            |s, v| {
                let Some(mut w) = develop::temp_tint(s) else {
                    return false;
                };
                w.$field = v;
                develop::set_temp_tint(s, w)
            },
        )
    };
}

/// The get and set of one of a Print setting's tone sliders.
macro_rules! print_tone {
    ($field:ident) => {
        (
            |s| develop::print_tone(s).map(|t| t.$field * 100.0),
            |s, v| {
                let Some(mut t) = develop::print_tone(s) else {
                    return false;
                };
                t.$field = v.clamp(-100.0, 100.0) / 100.0;
                develop::set_print_tone(s, t)
            },
        )
    };
}

/// The get and set of one field of a Print or Flat setting's modern sharpening.
macro_rules! modern_sharpen {
    ($field:ident) => {
        (
            |s| develop::modern_sharpening(s).map(|m| m.$field),
            |s, v| {
                let Some(mut m) = develop::modern_sharpening(s) else {
                    return false;
                };
                m.$field = v;
                develop::set_modern_sharpening(s, &m)
            },
        )
    };
}

/// The get and set of one field of a Print or Flat setting's noise reduction.
macro_rules! noise {
    ($field:ident) => {
        (
            |s| develop::noise_reduction(s).map(|n| n.$field),
            |s, v| {
                let Some(mut n) = develop::noise_reduction(s) else {
                    return false;
                };
                n.$field = v;
                develop::set_noise_reduction(s, &n)
            },
        )
    };
}

/// The selective color knob of ColorCorr entry `$k` (row-major, §I.5.1), in FlexColor's percent.
macro_rules! cc {
    ($k:literal, $id:literal, $label:literal) => {
        limits(
            -CC_MAX,
            CC_MAX,
            centered(color(row(
                KnobId::ColorCorr($k),
                $id,
                $label,
                Section::Color,
                (-100.0, 100.0, 1.0, 0.0),
                Format::Integer,
                tone!(|c| c.color_corr()[$k], |c, v| set_color_corr(c, $k, v)),
            ))),
        )
    };
}

/// The most FlexColor's selective color fields take.
const CC_MAX: f32 = 500.0;

/// Stores one ColorCorr entry, the whole matrix written as FlexColor stores it.
fn set_color_corr(c: &mut ImageCorrection, k: usize, v: i64) -> bool {
    let mut cc = c.color_corr();
    let v = v.clamp(-CC_MAX as i64, CC_MAX as i64);
    if cc[k] == v {
        return false;
    }
    cc[k] = v;
    c.color_corr = Some(cc.to_vec());
    true
}

type Access = (
    fn(&ImageSetting) -> Option<f32>,
    fn(&mut ImageSetting, f32) -> bool,
);

const fn row(
    id: KnobId,
    test_id: &'static str,
    label: &'static str,
    section: Section,
    (min, max, step, neutral): (f32, f32, f32, f32),
    format: Format,
    (get, set): Access,
) -> Knob {
    Knob {
        id,
        test_id,
        label,
        section,
        min,
        max,
        limits: (min, max),
        step,
        neutral,
        format,
        centered: false,
        color: false,
        get,
        set,
    }
}

/// A knob that takes values outside its slider (see [`Knob::limits`]).
const fn limits(min: f32, max: f32, k: Knob) -> Knob {
    Knob {
        limits: (min, max),
        ..k
    }
}

const fn centered(k: Knob) -> Knob {
    Knob {
        centered: true,
        ..k
    }
}

const fn color(k: Knob) -> Knob {
    Knob { color: true, ..k }
}

/// The range of FlexColor's Auto % fields.
const AUTO_PCT: (f32, f32) = (-50.0, 95.0);

/// Every knob, in panel order within each section.
pub const KNOBS: &[Knob] = &[
    // Classic engine.
    color(row(
        KnobId::Saturation,
        "sat",
        "Saturation",
        Section::Balance,
        (-100.0, 100.0, 1.0, 0.0),
        Format::Integer,
        classic!(saturation),
    )),
    row(
        KnobId::Contrast,
        "con",
        "Contrast",
        Section::Light,
        (-50.0, 50.0, 1.0, 0.0),
        Format::Integer,
        classic!(contrast),
    ),
    row(
        KnobId::Brightness,
        "bri",
        "Brightness",
        Section::Light,
        (-50.0, 50.0, 1.0, 0.0),
        Format::Integer,
        classic!(brightness),
    ),
    centered(row(
        KnobId::Midtone,
        "mid",
        "Midtone",
        Section::Light,
        (MIDTONE_RANGE.0 as f32, MIDTONE_RANGE.1 as f32, 1.0, 100.0),
        Format::Integer,
        levels!(|c| tone::midtone(&c), |c, v| tone::set_midtone(c, v)),
    )),
    row(
        KnobId::ShadowDepth,
        "sdepth",
        "Shadow depth",
        Section::Light,
        (0.0, 100.0, 1.0, 0.0),
        Format::Integer,
        tone!(|c| c.lightness.unwrap_or(0).max(0), |c, v| {
            let v = v.clamp(0, 100);
            if c.lightness.unwrap_or(0).max(0) == v {
                return false;
            }
            c.lightness = Some(v);
            tone::enable(&mut c.apply_sliders);
            true
        }),
    ),
    // Levels (classic and Print), all channels then each.
    row(
        KnobId::Shadow,
        "lvl-shadow",
        "Shadow",
        Section::Levels,
        (0.0, LEVEL_MAX as f32, 1.0, 0.0),
        Format::Integer,
        level!(0, End::Shadow),
    ),
    row(
        KnobId::Highlight,
        "lvl-highlight",
        "Highlight",
        Section::Levels,
        (0.0, LEVEL_MAX as f32, 1.0, LEVEL_MAX as f32),
        Format::Integer,
        level!(0, End::Highlight),
    ),
    color(row(
        KnobId::ShadowRed,
        "lvl-shadow-r",
        "Shadow",
        Section::Levels,
        (0.0, LEVEL_MAX as f32, 1.0, 0.0),
        Format::Integer,
        level!(1, End::Shadow),
    )),
    color(row(
        KnobId::HighlightRed,
        "lvl-highlight-r",
        "Highlight",
        Section::Levels,
        (0.0, LEVEL_MAX as f32, 1.0, LEVEL_MAX as f32),
        Format::Integer,
        level!(1, End::Highlight),
    )),
    color(row(
        KnobId::ShadowGreen,
        "lvl-shadow-g",
        "Shadow",
        Section::Levels,
        (0.0, LEVEL_MAX as f32, 1.0, 0.0),
        Format::Integer,
        level!(2, End::Shadow),
    )),
    color(row(
        KnobId::HighlightGreen,
        "lvl-highlight-g",
        "Highlight",
        Section::Levels,
        (0.0, LEVEL_MAX as f32, 1.0, LEVEL_MAX as f32),
        Format::Integer,
        level!(2, End::Highlight),
    )),
    color(row(
        KnobId::ShadowBlue,
        "lvl-shadow-b",
        "Shadow",
        Section::Levels,
        (0.0, LEVEL_MAX as f32, 1.0, 0.0),
        Format::Integer,
        level!(3, End::Shadow),
    )),
    color(row(
        KnobId::HighlightBlue,
        "lvl-highlight-b",
        "Highlight",
        Section::Levels,
        (0.0, LEVEL_MAX as f32, 1.0, LEVEL_MAX as f32),
        Format::Integer,
        level!(3, End::Highlight),
    )),
    // The neutral point of each channel, which the gray picker sets too.
    color(centered(row(
        KnobId::NeutralRed,
        "lvl-neutral-r",
        "Neutral point",
        Section::Levels,
        (1.0, LEVEL_MAX as f32 - 1.0, 1.0, 128.0),
        Format::Integer,
        neutral!(1),
    ))),
    color(centered(row(
        KnobId::NeutralGreen,
        "lvl-neutral-g",
        "Neutral point",
        Section::Levels,
        (1.0, LEVEL_MAX as f32 - 1.0, 1.0, 128.0),
        Format::Integer,
        neutral!(2),
    ))),
    color(centered(row(
        KnobId::NeutralBlue,
        "lvl-neutral-b",
        "Neutral point",
        Section::Levels,
        (1.0, LEVEL_MAX as f32 - 1.0, 1.0, 128.0),
        Format::Integer,
        neutral!(3),
    ))),
    // Output levels, all channels then each.
    row(
        KnobId::OutputShadow,
        "out-min",
        "Minimum",
        Section::OutputLevels,
        (0.0, LEVEL_MAX as f32 - 1.0, 1.0, 0.0),
        Format::Integer,
        output!(0, End::Shadow),
    ),
    row(
        KnobId::OutputHighlight,
        "out-max",
        "Maximum",
        Section::OutputLevels,
        (1.0, LEVEL_MAX as f32, 1.0, LEVEL_MAX as f32),
        Format::Integer,
        output!(0, End::Highlight),
    ),
    color(row(
        KnobId::OutputShadowRed,
        "out-min-r",
        "Minimum",
        Section::OutputLevels,
        (0.0, LEVEL_MAX as f32 - 1.0, 1.0, 0.0),
        Format::Integer,
        output!(1, End::Shadow),
    )),
    color(row(
        KnobId::OutputHighlightRed,
        "out-max-r",
        "Maximum",
        Section::OutputLevels,
        (1.0, LEVEL_MAX as f32, 1.0, LEVEL_MAX as f32),
        Format::Integer,
        output!(1, End::Highlight),
    )),
    color(row(
        KnobId::OutputShadowGreen,
        "out-min-g",
        "Minimum",
        Section::OutputLevels,
        (0.0, LEVEL_MAX as f32 - 1.0, 1.0, 0.0),
        Format::Integer,
        output!(2, End::Shadow),
    )),
    color(row(
        KnobId::OutputHighlightGreen,
        "out-max-g",
        "Maximum",
        Section::OutputLevels,
        (1.0, LEVEL_MAX as f32, 1.0, LEVEL_MAX as f32),
        Format::Integer,
        output!(2, End::Highlight),
    )),
    color(row(
        KnobId::OutputShadowBlue,
        "out-min-b",
        "Minimum",
        Section::OutputLevels,
        (0.0, LEVEL_MAX as f32 - 1.0, 1.0, 0.0),
        Format::Integer,
        output!(3, End::Shadow),
    )),
    color(row(
        KnobId::OutputHighlightBlue,
        "out-max-b",
        "Maximum",
        Section::OutputLevels,
        (1.0, LEVEL_MAX as f32, 1.0, LEVEL_MAX as f32),
        Format::Integer,
        output!(3, End::Highlight),
    )),
    // FlexColor's Auto %: what Auto clips (or leaves free) at each end.
    limits(
        AUTO_PCT.0,
        AUTO_PCT.1,
        centered(row(
            KnobId::AutoShadow,
            "auto-shadow",
            "Auto % shadow",
            Section::Levels,
            (-10.0, 10.0, 1.0, 0.0),
            Format::AutoPct,
            tone!(|c| c.auto_shadow.unwrap_or(0), |c, v| {
                if c.auto_shadow.unwrap_or(0) == v {
                    return false;
                }
                c.auto_shadow = Some(v);
                true
            }),
        )),
    ),
    limits(
        AUTO_PCT.0,
        AUTO_PCT.1,
        centered(row(
            KnobId::AutoHighlight,
            "auto-highlight",
            "Auto % highlight",
            Section::Levels,
            (-10.0, 10.0, 1.0, 0.0),
            Format::AutoPct,
            tone!(|c| c.auto_highlight.unwrap_or(0), |c, v| {
                if c.auto_highlight.unwrap_or(0) == v {
                    return false;
                }
                c.auto_highlight = Some(v);
                true
            }),
        )),
    ),
    // Print and Flat engines.
    centered(row(
        KnobId::Exposure,
        "exp",
        "Exposure",
        Section::Light,
        (-2.0, 2.0, 0.05, 0.0),
        Format::Ev,
        negative!(|n| Some(&mut n.exposure)),
    )),
    row(
        KnobId::PrintContrast,
        "pcon",
        "Contrast",
        Section::Light,
        (0.4, 2.5, 0.05, 1.0),
        Format::Fixed2,
        negative!(|n| n.print_contrast.as_mut()),
    ),
    centered(row(
        KnobId::PrintHighlights,
        "phigh",
        "Highlights",
        Section::Light,
        (-100.0, 100.0, 1.0, 0.0),
        Format::SignedInt,
        print_tone!(highlights),
    )),
    centered(row(
        KnobId::PrintShadows,
        "pshad",
        "Shadows",
        Section::Light,
        (-100.0, 100.0, 1.0, 0.0),
        Format::SignedInt,
        print_tone!(shadows),
    )),
    centered(row(
        KnobId::PrintWhites,
        "pwhite",
        "Whites",
        Section::Light,
        (-100.0, 100.0, 1.0, 0.0),
        Format::SignedInt,
        print_tone!(whites),
    )),
    centered(row(
        KnobId::PrintBlacks,
        "pblack",
        "Blacks",
        Section::Light,
        (-100.0, 100.0, 1.0, 0.0),
        Format::SignedInt,
        print_tone!(blacks),
    )),
    // Slides on Print: the shadows close to the scanner's noise (`slide::Recovery`).
    row(
        KnobId::DarkDetail,
        "dark-detail",
        "Dark detail",
        Section::Light,
        (0.0, 100.0, 1.0, 0.0),
        Format::Percent,
        (
            |s| develop::shadow_recovery(s).map(|v| v * 100.0),
            |s, v| develop::set_shadow_recovery(s, v / 100.0),
        ),
    ),
    color(row(
        KnobId::PrintSaturation,
        "nsat",
        "Saturation",
        Section::Balance,
        (0.0, MAX_SATURATION * 100.0, 1.0, 100.0),
        Format::Percent,
        (
            |s| develop::saturation(s).map(|v| v * 100.0),
            |s, v| develop::set_saturation(s, v / 100.0),
        ),
    )),
    color(centered(row(
        KnobId::Temperature,
        "temp",
        "Temperature",
        Section::Balance,
        (KELVIN_RANGE.0, KELVIN_RANGE.1, 50.0, REFERENCE_KELVIN),
        Format::Kelvin,
        temp_tint!(kelvin),
    ))),
    color(centered(row(
        KnobId::Tint,
        "tint",
        "Tint",
        Section::Balance,
        (TINT_RANGE.0, TINT_RANGE.1, 1.0, TempTint::NEUTRAL.tint),
        Format::SignedInt,
        temp_tint!(tint),
    ))),
    color(centered(row(
        KnobId::Red,
        "red",
        "Cyan / Red",
        Section::Balance,
        (-0.5, 0.5, 0.005, 0.0),
        Format::Signed3,
        negative!(|n| Some(&mut n.balance[0])),
    ))),
    color(centered(row(
        KnobId::Green,
        "green",
        "Magenta / Green",
        Section::Balance,
        (-0.5, 0.5, 0.005, 0.0),
        Format::Signed3,
        negative!(|n| Some(&mut n.balance[1])),
    ))),
    color(centered(row(
        KnobId::Blue,
        "blue",
        "Yellow / Blue",
        Section::Balance,
        (-0.5, 0.5, 0.005, 0.0),
        Format::Signed3,
        negative!(|n| Some(&mut n.balance[2])),
    ))),
    // Classic engine sharpening.
    limits(
        -200.0,
        999.0,
        row(
            KnobId::UsmAmount,
            "usm-amount",
            "Amount",
            Section::Sharpening,
            (-100.0, 500.0, 5.0, 0.0),
            Format::Percent,
            classic!(sharpen.amount),
        ),
    ),
    row(
        KnobId::UsmRadius,
        "usm-radius",
        "Radius",
        Section::Sharpening,
        (1.0, 50.0, 1.0, 10.0),
        Format::TenthsPx,
        classic!(sharpen.radius),
    ),
    row(
        KnobId::UsmThreshold,
        "usm-threshold",
        "Grain limit",
        Section::Sharpening,
        (0.0, 255.0, 1.0, 0.0),
        Format::Integer,
        classic!(sharpen.threshold),
    ),
    row(
        KnobId::UsmDarkLimit,
        "usm-dark",
        "Dark limit",
        Section::Sharpening,
        (0.0, 255.0, 1.0, 10.0),
        Format::Integer,
        tone!(|c| c.usm_dark_limit.unwrap_or(10), |c, v| {
            let v = v.clamp(0, 255);
            if c.usm_dark_limit.unwrap_or(10) == v {
                return false;
            }
            c.usm_dark_limit = Some(v);
            true
        }),
    ),
    row(
        KnobId::ColorNoise,
        "cnf-strength",
        "Strength",
        Section::Noise,
        (0.0, 50.0, 1.0, 0.0),
        Format::TenthsPx,
        classic!(sharpen.color_noise_radius),
    ),
    // Print and Flat engines' noise reduction.
    row(
        KnobId::NoiseGrain,
        "noise-grain",
        "Grain",
        Section::Noise,
        (0.0, 100.0, 1.0, 0.0),
        Format::Percent,
        noise!(grain),
    ),
    row(
        KnobId::NoiseGrainSize,
        "noise-grain-size",
        "Grain size",
        Section::Noise,
        (5.0, 40.0, 1.0, 15.0),
        Format::Microns,
        noise!(grain_size),
    ),
    row(
        KnobId::NoiseDetail,
        "noise-detail",
        "Keep detail",
        Section::Noise,
        (0.0, 100.0, 1.0, 50.0),
        Format::Percent,
        noise!(detail),
    ),
    color(row(
        KnobId::NoiseColor,
        "noise-color",
        "Color noise",
        Section::Noise,
        (0.0, 100.0, 1.0, 0.0),
        Format::Percent,
        noise!(color),
    )),
    color(row(
        KnobId::NoiseColorSize,
        "noise-color-size",
        "Color size",
        Section::Noise,
        (5.0, 80.0, 1.0, 30.0),
        Format::Microns,
        noise!(color_size),
    )),
    centered(row(
        KnobId::NoiseShadows,
        "noise-shadows",
        "Highlights / Shadows",
        Section::Noise,
        (-100.0, 100.0, 1.0, 0.0),
        Format::SignedInt,
        noise!(shadows),
    )),
    // Print and Flat engines' sharpening.
    row(
        KnobId::ModernAmount,
        "msharp-amount",
        "Amount",
        Section::Sharpening,
        (0.0, 300.0, 5.0, 0.0),
        Format::Percent,
        modern_sharpen!(amount),
    ),
    row(
        KnobId::ModernRadius,
        "msharp-radius",
        "Radius",
        Section::Sharpening,
        (2.0, 40.0, 1.0, 8.0),
        Format::Microns,
        modern_sharpen!(radius_um),
    ),
    row(
        KnobId::ModernGrain,
        "msharp-grain",
        "Grain limit",
        Section::Sharpening,
        (0.0, 20.0, 0.5, 2.0),
        Format::Fixed1Pct,
        modern_sharpen!(grain_limit),
    ),
    // Classic engine selective color correction: per hue region, the six colors added.
    cc!(0, "cc-r-r", "Red"),
    cc!(1, "cc-r-g", "Green"),
    cc!(2, "cc-r-b", "Blue"),
    cc!(3, "cc-r-c", "Cyan"),
    cc!(4, "cc-r-m", "Magenta"),
    cc!(5, "cc-r-y", "Yellow"),
    cc!(6, "cc-g-r", "Red"),
    cc!(7, "cc-g-g", "Green"),
    cc!(8, "cc-g-b", "Blue"),
    cc!(9, "cc-g-c", "Cyan"),
    cc!(10, "cc-g-m", "Magenta"),
    cc!(11, "cc-g-y", "Yellow"),
    cc!(12, "cc-b-r", "Red"),
    cc!(13, "cc-b-g", "Green"),
    cc!(14, "cc-b-b", "Blue"),
    cc!(15, "cc-b-c", "Cyan"),
    cc!(16, "cc-b-m", "Magenta"),
    cc!(17, "cc-b-y", "Yellow"),
    cc!(18, "cc-c-r", "Red"),
    cc!(19, "cc-c-g", "Green"),
    cc!(20, "cc-c-b", "Blue"),
    cc!(21, "cc-c-c", "Cyan"),
    cc!(22, "cc-c-m", "Magenta"),
    cc!(23, "cc-c-y", "Yellow"),
    cc!(24, "cc-m-r", "Red"),
    cc!(25, "cc-m-g", "Green"),
    cc!(26, "cc-m-b", "Blue"),
    cc!(27, "cc-m-c", "Cyan"),
    cc!(28, "cc-m-m", "Magenta"),
    cc!(29, "cc-m-y", "Yellow"),
    cc!(30, "cc-y-r", "Red"),
    cc!(31, "cc-y-g", "Green"),
    cc!(32, "cc-y-b", "Blue"),
    cc!(33, "cc-y-c", "Cyan"),
    cc!(34, "cc-y-m", "Magenta"),
    cc!(35, "cc-y-y", "Yellow"),
    // Print and Flat engines' crosstalk correction.
    color(row(
        KnobId::Crosstalk,
        "crosstalk",
        "Crosstalk",
        Section::Negative,
        (0.0, MAX_CROSSTALK * 100.0, 5.0, DEFAULT_CROSSTALK * 100.0),
        Format::Percent,
        (
            |s| develop::crosstalk(s).map(|c| c * 100.0),
            |s, v| {
                let v = v / 100.0;
                if develop::crosstalk(s).is_none_or(|c| (c - v).abs() < 1e-4) {
                    return false;
                }
                develop::set_crosstalk(s, v);
                true
            },
        ),
    )),
    // Shown once the picture is matched to a reference.
    row(
        KnobId::MatchAmount,
        "match-amount",
        "Strength",
        Section::Negative,
        (0.0, 100.0, 1.0, 100.0),
        Format::Percent,
        (
            |s| develop::match_amount(s).map(|a| a * 100.0),
            |s, v| develop::set_match_amount(s, v / 100.0),
        ),
    ),
    // Shown once the picture has a LUT.
    color(row(
        KnobId::LutAmount,
        "lut-amount",
        "Strength",
        Section::Lut,
        (0.0, 100.0, 1.0, 100.0),
        Format::Percent,
        (
            |s| develop::creative_lut(s).map(|l| l.amount * 100.0),
            |s, v| {
                let Some(mut l) = develop::creative_lut(s) else {
                    return false;
                };
                let amount = (v / 100.0).clamp(0.0, 1.0);
                if (l.amount - amount).abs() < 1e-4 {
                    return false;
                }
                l.amount = amount;
                develop::set_creative_lut(s, Some(&l))
            },
        ),
    )),
    // The slide engine's faded-dye restoration (color slides on Print and Flat). The app refits
    // the white balance after setting it, as for Auto %.
    color(row(
        KnobId::FadeRestore,
        "fade-restore",
        "Restore dyes",
        Section::Conversion,
        (0.0, 100.0, 5.0, 0.0),
        Format::Percent,
        (
            |s| develop::fade(s).map(|f| f.restore * 100.0),
            |s, v| {
                let v = (v / 100.0).clamp(0.0, 1.0);
                if develop::fade(s).is_none_or(|f| (f.restore - v).abs() < 1e-4) {
                    return false;
                }
                develop::set_fade_restore(s, v)
            },
        ),
    )),
    // Dust repair, any engine.
    row(
        KnobId::DustLevel,
        "dust-level",
        "Level",
        Section::Dust,
        (0.0, 100.0, 1.0, 50.0),
        Format::Integer,
        (
            |s| Some(develop::dust(s).level as f32),
            |s, v| {
                let old = develop::dust(s);
                let d = develop::Dust {
                    level: v.round() as i64,
                    ..old
                };
                if d == old {
                    return false;
                }
                develop::set_dust(s, &d);
                true
            },
        ),
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop::{EngineKind, Film, fit};

    #[test]
    fn typed_values_read_with_or_without_their_unit() {
        assert_eq!(Format::Ev.parse("+0.5 EV"), Some(0.5));
        assert_eq!(Format::Ev.parse("-1,25"), Some(-1.25));
        assert_eq!(Format::Percent.parse("70 %"), Some(70.0));
        assert_eq!(Format::TenthsPx.parse("1.2 px"), Some(12.0));
        assert_eq!(Format::Kelvin.parse("5500K"), Some(5500.0));
        assert_eq!(Format::Kelvin.parse("6,500 K"), Some(6500.0));
        assert_eq!(Format::Signed3.parse("0,125"), Some(0.125));
        for (text, v) in [
            ("0.8", 0.0),
            ("0", -1.0),
            ("-20%", -20.0),
            ("-5", -5.0),
            ("3 %", 3.0),
        ] {
            assert_eq!(Format::AutoPct.parse(text), Some(v), "{text}");
        }
        assert_eq!(Format::AutoPct.parse("3 px"), None);
        assert_eq!(Format::Integer.parse("abc"), None);
        assert_eq!(Format::Integer.parse("12 apples"), None);
        assert_eq!(Format::Integer.parse(""), None);
    }

    #[test]
    fn edit_text_types_back_to_the_same_value() {
        for (f, v) in [
            (Format::Ev, 0.25),
            (Format::Percent, 70.0),
            (Format::TenthsPx, 12.0),
            (Format::Signed3, -0.125),
            (Format::Fixed1Pct, 2.5),
            (Format::SignedInt, -3.0),
            (Format::AutoPct, 0.0),
            (Format::AutoPct, -1.0),
            (Format::AutoPct, -20.0),
            (Format::AutoPct, 40.0),
        ] {
            assert_eq!(f.parse(&f.edit_text(v)), Some(v), "{f:?}");
        }
    }

    #[test]
    fn typed_values_fit_the_range_and_step() {
        let k = knob(KnobId::Exposure);
        assert_eq!(k.fit(k.max + 10.0), k.max);
        assert_eq!(k.fit(k.min - 10.0), k.min);
        let s = knob(KnobId::Saturation);
        let v = s.fit(s.min + s.step * 2.4);
        assert!((v - (s.min + s.step * 2.0)).abs() < 1e-4);
    }
    use crate::image::Image;
    use crate::negative::MAX_CROSSTALK;
    use crate::settings::{FromPlist, ToPlist};
    use crate::workflow::default_setting;

    fn scan() -> Image {
        let mut img = Image::new(64, 48);
        for (i, px) in img.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let t = 1.0 - 0.8 * i as f32 / (64.0 * 48.0);
            *px = [0.80 * t, 0.55 * t, 0.30 * t].map(|v| (v * 16383.0) as u16);
        }
        img
    }

    /// A setting of each engine, and a gray one.
    fn settings() -> Vec<(EngineKind, ImageSetting)> {
        let scan = scan();
        [
            (Film::Positive, EngineKind::Classic),
            (Film::ColorNegative, EngineKind::Print),
            (Film::ColorNegative, EngineKind::Flat),
            (Film::BwNegative, EngineKind::Print),
            (Film::Positive, EngineKind::Print),
        ]
        .into_iter()
        .map(|(f, e)| (e, fit(default_setting(f), e, &scan, false).unwrap()))
        .collect()
    }

    #[test]
    fn every_id_is_described_once_with_a_unique_test_id() {
        for (i, k) in KNOBS.iter().enumerate() {
            assert_eq!(knob(k.id).test_id, k.test_id);
            assert!(
                KNOBS[i + 1..]
                    .iter()
                    .all(|o| o.id != k.id && o.test_id != k.test_id),
                "{:?}",
                k.id
            );
        }
    }

    #[test]
    fn neutral_is_within_the_range_and_on_a_step() {
        for k in KNOBS {
            assert!(k.min < k.max && k.step > 0.0, "{:?}", k.id);
            assert!((k.min..=k.max).contains(&k.neutral), "{:?}", k.id);
            assert!(
                k.limits.0 <= k.min && k.max <= k.limits.1,
                "{:?} takes all its slider's values",
                k.id
            );
            let steps = (k.neutral - k.min) / k.step;
            assert!((steps - steps.round()).abs() < 1e-3, "{:?}", k.id);
        }
    }

    #[test]
    fn set_then_get_returns_the_value_on_every_engine() {
        for (e, s) in settings() {
            let mut seen = 0;
            for k in KNOBS {
                if k.get(&s).is_none() {
                    let mut t = s.clone();
                    assert!(!k.set(&mut t, k.neutral), "{:?} on {e:?}", k.id);
                    continue;
                }
                seen += 1;
                for v in [
                    k.neutral,
                    k.min,
                    k.max,
                    k.min + k.step,
                    k.limits.0,
                    k.limits.1,
                ] {
                    let mut t = s.clone();
                    k.set(&mut t, v);
                    let got = k.get(&t).unwrap();
                    assert!((got - v).abs() < 1e-4, "{:?} on {e:?}: {got} for {v}", k.id);
                    // Saved and read back, as a document does.
                    let back = ImageSetting::from_plist(&t.to_plist()).unwrap();
                    assert!((k.get(&back).unwrap() - v).abs() < 1e-4, "{:?}", k.id);
                }
            }
            assert!(seen > 0, "{e:?}");
        }
    }

    #[test]
    fn setting_a_knob_to_its_value_changes_nothing() {
        let unfitted = [Film::Positive, Film::ColorNegative, Film::BwNegative]
            .map(|f| (EngineKind::Classic, default_setting(f)));
        for (e, s) in settings().into_iter().chain(unfitted) {
            for k in KNOBS {
                let Some(v) = k.get(&s) else { continue };
                let mut t = s.clone();
                k.set(&mut t, v);
                assert_eq!(t, s, "{:?} on {e:?}", k.id);
            }
        }
    }

    #[test]
    fn knobs_follow_the_engine() {
        let ids = |s: &ImageSetting| -> Vec<&str> {
            KNOBS
                .iter()
                .filter(|k| k.shows(s))
                .map(|k| k.test_id)
                .collect()
        };
        let all = settings();
        let [classic, print, flat, gray_print] = [0, 1, 2, 3].map(|i| ids(&all[i].1));
        let hues = ["r", "g", "b", "c", "m", "y"];
        let cc: Vec<String> = hues
            .iter()
            .flat_map(|h| hues.iter().map(move |a| format!("cc-{h}-{a}")))
            .collect();
        let (head, tail) = classic.split_at(classic.len() - 1 - cc.len());
        assert_eq!(&tail[..cc.len()], cc.as_slice());
        assert_eq!(tail[cc.len()], "dust-level");
        assert_eq!(
            head,
            [
                "sat",
                "con",
                "bri",
                "mid",
                "sdepth",
                "lvl-shadow",
                "lvl-highlight",
                "lvl-shadow-r",
                "lvl-highlight-r",
                "lvl-shadow-g",
                "lvl-highlight-g",
                "lvl-shadow-b",
                "lvl-highlight-b",
                "lvl-neutral-r",
                "lvl-neutral-g",
                "lvl-neutral-b",
                "out-min",
                "out-max",
                "out-min-r",
                "out-max-r",
                "out-min-g",
                "out-max-g",
                "out-min-b",
                "out-max-b",
                "auto-shadow",
                "auto-highlight",
                "usm-amount",
                "usm-radius",
                "usm-threshold",
                "usm-dark",
                "cnf-strength",
            ]
        );
        assert_eq!(
            print,
            [
                "mid",
                "lvl-shadow",
                "lvl-highlight",
                "lvl-shadow-r",
                "lvl-highlight-r",
                "lvl-shadow-g",
                "lvl-highlight-g",
                "lvl-shadow-b",
                "lvl-highlight-b",
                "lvl-neutral-r",
                "lvl-neutral-g",
                "lvl-neutral-b",
                "exp",
                "pcon",
                "phigh",
                "pshad",
                "pwhite",
                "pblack",
                "nsat",
                "temp",
                "tint",
                "red",
                "green",
                "blue",
                "noise-grain",
                "noise-grain-size",
                "noise-detail",
                "noise-color",
                "noise-color-size",
                "noise-shadows",
                "msharp-amount",
                "msharp-radius",
                "msharp-grain",
                "crosstalk",
                "dust-level"
            ]
        );
        assert_eq!(
            flat,
            [
                "exp",
                "nsat",
                "temp",
                "tint",
                "red",
                "green",
                "blue",
                "noise-grain",
                "noise-grain-size",
                "noise-detail",
                "noise-color",
                "noise-color-size",
                "noise-shadows",
                "msharp-amount",
                "msharp-radius",
                "msharp-grain",
                "crosstalk",
                "dust-level"
            ]
        );
        assert_eq!(
            gray_print,
            [
                "mid",
                "lvl-shadow",
                "lvl-highlight",
                "exp",
                "pcon",
                "phigh",
                "pshad",
                "pwhite",
                "pblack",
                "noise-grain",
                "noise-grain-size",
                "noise-detail",
                "noise-shadows",
                "msharp-amount",
                "msharp-radius",
                "msharp-grain",
                "dust-level"
            ]
        );
    }

    #[test]
    fn temperature_and_tint_move_the_balance_the_right_way() {
        let balance = |s: &ImageSetting| match develop::adjustments(s) {
            Adjustments::Negative { balance, .. } => balance,
            Adjustments::Classic { .. } => unreachable!(),
        };
        // Color negative Print and Flat, and a color slide.
        for i in [1, 2, 4] {
            let s = settings().remove(i).1;
            let before = balance(&s);
            let temp = knob(KnobId::Temperature);
            assert_eq!(temp.get(&s), Some(REFERENCE_KELVIN), "a fit reads daylight");
            // Tungsten light: the picture is made cooler (less red, more blue).
            let mut t = s.clone();
            assert!(temp.set(&mut t, 3200.0));
            let b = balance(&t);
            assert!(b[0] > before[0] && b[2] < before[2], "{i}: {b:?}");
            assert_eq!(b[1], before[1], "green keeps its offset");
            assert_eq!(knob(KnobId::Tint).get(&t), Some(0.0));
            // A positive tint adds magenta: more red and blue against green.
            let mut t = s.clone();
            assert!(knob(KnobId::Tint).set(&mut t, 40.0));
            let b = balance(&t);
            assert!(b[0] < before[0] && b[2] < before[2], "{i}: {b:?}");
            // The R, G, B sliders and temperature and tint read the same balance.
            let mut t = s.clone();
            knob(KnobId::Blue).set(&mut t, before[2] + 0.05);
            assert!(
                temp.get(&t).unwrap() > REFERENCE_KELVIN,
                "less blue reads warmer"
            );
        }
    }

    #[test]
    fn saturation_is_a_print_and_flat_color_knob() {
        let k = knob(KnobId::PrintSaturation);
        let all = settings();
        assert!(k.get(&all[0].1).is_none(), "not classic");
        assert!(!k.shows(&all[3].1), "not gray");
        for i in [1, 2, 4] {
            let mut s = all[i].1.clone();
            assert_eq!(k.get(&s), Some(100.0));
            assert!(k.set(&mut s, 140.0));
            assert!((develop::saturation(&s).unwrap() - 1.4).abs() < 1e-6);
            assert!(!k.set(&mut s, 140.0), "already 140 %");
        }
    }

    /// Print has the tone sliders on negatives, gray or color, and on slides. Each changes the
    /// picture its own way, and Auto keeps them.
    #[test]
    fn tone_sliders_change_print_pictures_and_stay_through_auto() {
        let all = settings();
        assert!(develop::print_tone(&all[0].1).is_none(), "not FlexColor");
        assert!(develop::print_tone(&all[2].1).is_none(), "not Flat");
        for i in [1, 3, 4] {
            let film = develop::film(&all[i].1);
            // A gray ramp, thin to dense, over an open base.
            let data = (0..64 * 64)
                .flat_map(|n| [(300 + n * 2) as u16; 3])
                .collect();
            let ramp = crate::image::Image::from_interleaved(64, data);
            let fitted = develop::fit(default_setting(film), EngineKind::Print, &ramp, false);
            let s = fitted.unwrap();
            let sum = |s: &ImageSetting| -> u64 {
                let out = develop::render_engine(s, 0.0, 3200.0, 1.0).render(&ramp);
                out.data.iter().map(|&v| u64::from(v)).sum()
            };
            for id in [
                KnobId::PrintHighlights,
                KnobId::PrintShadows,
                KnobId::PrintWhites,
                KnobId::PrintBlacks,
            ] {
                let (mut up, mut down) = (s.clone(), s.clone());
                assert!(knob(id).set(&mut up, 100.0));
                assert!(knob(id).set(&mut down, -100.0));
                assert!(!knob(id).set(&mut down, -100.0), "already -100");
                let (d, n, u) = (sum(&down), sum(&s), sum(&up));
                assert!(d < n && n < u, "{id:?} on {film:?}: {d} {n} {u}");
                let auto = develop::auto_correct(&up, &ramp, None, Default::default());
                assert_eq!(knob(id).get(&auto), Some(100.0));
            }
        }
    }

    #[test]
    fn dark_detail_is_a_print_slide_knob() {
        let slide = settings().remove(4).1;
        let k = knob(KnobId::DarkDetail);
        assert_eq!(k.get(&slide), Some(0.0));
        let mut t = slide.clone();
        assert!(k.set(&mut t, 60.0));
        let is_60 = |s: &ImageSetting| (k.get(s).unwrap() - 60.0).abs() < 0.01;
        assert!(is_60(&t));
        assert!(!k.set(&mut t, 60.0), "already 60 %");
        // Auto measures the noise again and keeps the amount, and so does a copied look.
        let img = crate::image::Image::new(64, 64);
        let auto = develop::auto_correct(&t, &img, None, Default::default());
        assert!(is_60(&auto));
        let mut other = slide.clone();
        assert!(develop::copy_modern_adjustments(&t, &mut other));
        assert!(is_60(&other));
        // Not on negatives or the classic engine.
        for (_, s) in settings().into_iter().take(4) {
            assert!(!k.shows(&s));
        }
        // Not on Flat, which leaves the shadows to the editor.
        let flat = develop::fit(slide, EngineKind::Flat, &img, false).unwrap();
        assert!(!k.shows(&flat));
    }

    #[test]
    fn fade_restore_is_a_color_slide_knob() {
        let slide = settings().remove(4).1;
        let k = knob(KnobId::FadeRestore);
        assert!(k.shows(&slide));
        assert_eq!(k.get(&slide), Some(0.0));
        let mut t = slide.clone();
        assert!(k.set(&mut t, 60.0));
        assert!((develop::fade(&t).unwrap().restore - 0.6).abs() < 1e-6);
        assert!(!k.set(&mut t, 60.0), "already 60 %");
        // Not on negatives, the classic engine or B&W.
        for (_, s) in settings().into_iter().take(4) {
            assert!(!k.shows(&s));
        }
    }

    #[test]
    fn classic_values_round_as_flexcolor_stores_them() {
        let (_, mut s) = settings().remove(0);
        let k = knob(KnobId::Contrast);
        k.set(&mut s, 12.6);
        assert_eq!(s.correction.contrast, Some(13));
        k.set(&mut s, -3.4);
        assert_eq!(s.correction.contrast, Some(-3));
        let d = knob(KnobId::DustLevel);
        assert!(d.set(&mut s, 70.4));
        assert_eq!(s.correction.dust_level, Some(70));
        assert!(!d.set(&mut s, 69.6), "already 70");
    }

    /// An edit of a tool that is off turns it on, as levels and curves do.
    #[test]
    fn an_edit_turns_its_tool_on() {
        let (_, mut off) = settings().remove(0);
        off.correction.apply_sliders = Some(false);
        off.correction.apply_cc = Some(false);
        for id in [KnobId::Contrast, KnobId::Brightness, KnobId::ShadowDepth] {
            let mut s = off.clone();
            assert!(knob(id).set(&mut s, 12.0));
            assert_eq!(s.correction.apply_sliders, Some(true), "{id:?}");
            assert_eq!(s.correction.apply_cc, Some(false), "{id:?}");
        }
        let mut s = off.clone();
        knob(KnobId::Saturation).set(&mut s, 12.0);
        assert_eq!(s.correction.apply_cc, Some(true));
        assert_eq!(s.correction.apply_sliders, Some(false));
        // Another tool leaves them off.
        let mut s = off.clone();
        knob(KnobId::UsmAmount).set(&mut s, 100.0);
        assert!(!s.correction.apply_sliders() && !s.correction.apply_cc());
    }

    #[test]
    fn typed_values_reach_flexcolors_limits() {
        for (id, lo, hi) in [
            (KnobId::ColorCorr(7), -500.0, 500.0),
            (KnobId::UsmAmount, -200.0, 999.0),
            (KnobId::AutoShadow, -50.0, 95.0),
            (KnobId::Contrast, -50.0, 50.0),
        ] {
            let k = knob(id);
            assert_eq!((k.fit(-5000.0), k.fit(5000.0)), (lo, hi), "{id:?}");
        }
    }

    #[test]
    fn ranges_match_what_the_engines_clamp_to() {
        let (_, mut classic) = settings().remove(0);
        let t = knob(KnobId::UsmThreshold);
        t.set(&mut classic, t.max + 50.0);
        assert_eq!(t.get(&classic), Some(t.max), "USMNoiseLimit clamps to 255");
        let d = knob(KnobId::DustLevel);
        d.set(&mut classic, d.max + 20.0);
        assert_eq!(d.get(&classic), Some(d.max), "DustLevel clamps to 100");

        let (_, mut print) = settings().remove(1);
        let c = knob(KnobId::Crosstalk);
        assert_eq!(c.max, MAX_CROSSTALK * 100.0);
        c.set(&mut print, c.max + 50.0);
        assert_eq!(
            c.get(&print),
            Some(c.max),
            "crosstalk clamps to MAX_CROSSTALK"
        );
    }

    #[test]
    fn steps_land_on_the_sliders_steps_and_stop_at_its_ends() {
        let exp = knob(KnobId::Exposure);
        assert!((exp.stepped(0.0, 3) - 0.15).abs() < 1e-6);
        // A typed value between two steps goes to a step.
        assert!((exp.stepped(0.02, 1) - 0.05).abs() < 1e-6);
        assert_eq!(exp.stepped(1.9, 50), 2.0);
        // Amount takes typed values past its slider: a step up keeps them, a step down moves.
        let amount = knob(KnobId::UsmAmount);
        assert_eq!(amount.stepped(800.0, 1), 800.0);
        assert_eq!(amount.stepped(800.0, -1), 795.0);
        assert_eq!(amount.stepped(500.0, 1), 500.0);
    }
}
