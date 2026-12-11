//! Shown names for values from the shared crates. Those crates keep English labels for
//! `flexctl`, logs and ids; the app shows these instead.

use flexdrum_imaging::develop::EngineKind;
use flexdrum_imaging::export::Format;
use flexdrum_imaging::export::OutputSharpening;
use flexdrum_imaging::exposure::Band;
use flexdrum_imaging::icc::{GrayOutput, OutputSpace};
use flexdrum_imaging::naming::Conflict;
use flexdrum_imaging::orient::Orient;
use flexdrum_imaging::paste::{PasteGroup, PasteGroups};
use flexdrum_imaging::stocks::StockType;
use flexdrum_library::FixityStatus;
use flexdrum_library::presets::{ExportPreset, OutputKind};

use crate::t;

/// A negative engine. Classic shows as FlexColor.
pub fn engine(e: EngineKind) -> String {
    match e {
        EngineKind::Classic => t!("engine-classic"),
        EngineKind::Print => t!("engine-print"),
        EngineKind::Flat => t!("engine-flat"),
    }
}

/// A film stock's type, as the roll and stock list show it.
pub fn stock_type(k: StockType) -> String {
    match k {
        StockType::ColorNegative => t!("stock-color-negative"),
        StockType::Slide => t!("stock-slide"),
        StockType::BwNegative => t!("stock-bw-negative"),
        StockType::BwPositive => t!("stock-bw-positive"),
    }
}

/// [`stock_type`] inside a sentence ("color negative").
pub fn stock_type_inline(k: StockType) -> String {
    match k {
        StockType::ColorNegative => t!("stock-inline-color-negative"),
        StockType::Slide => t!("stock-inline-slide"),
        StockType::BwNegative => t!("stock-inline-bw-negative"),
        StockType::BwPositive => t!("stock-inline-bw-positive"),
    }
}

/// What an export preset makes.
pub fn output_kind(k: OutputKind) -> String {
    match k {
        OutputKind::Edited => t!("output-kind-edited"),
        OutputKind::File3F { .. } => t!("output-kind-3f"),
        OutputKind::Raw => t!("output-kind-raw"),
        OutputKind::RawNegative => t!("output-kind-raw-negative"),
    }
}

/// One sentence about an output kind, for a tooltip.
pub fn output_kind_tip(k: OutputKind) -> String {
    match k {
        OutputKind::Edited => t!("output-kind-edited-tip"),
        OutputKind::File3F { .. } => t!("output-kind-3f-tip"),
        OutputKind::Raw => t!("output-kind-raw-tip"),
        OutputKind::RawNegative => t!("output-kind-raw-negative-tip"),
    }
}

/// A library file's check result.
pub fn fixity(s: FixityStatus) -> String {
    match s {
        FixityStatus::Ok => t!("fixity-ok"),
        FixityStatus::Damaged => t!("fixity-damaged"),
        FixityStatus::MetadataChanged => t!("fixity-metadata"),
        FixityStatus::ChangedOutside => t!("fixity-changed"),
        FixityStatus::Missing => t!("fixity-missing"),
    }
}

/// A group of adjustments that paste and setups carry.
pub fn paste_group(g: PasteGroup) -> String {
    match g {
        PasteGroup::Tone => t!("paste-group-tone"),
        PasteGroup::Color => t!("paste-group-color"),
        PasteGroup::Engine => t!("paste-group-engine"),
        PasteGroup::Sharpening => t!("paste-group-sharpening"),
        PasteGroup::Dust => t!("paste-group-dust"),
        PasteGroup::Crop => t!("paste-group-crop"),
        PasteGroup::Orientation => t!("paste-group-orientation"),
    }
}

/// What a paste group holds, in one line.
pub fn paste_group_detail(g: PasteGroup) -> String {
    match g {
        PasteGroup::Tone => t!("paste-group-tone-detail"),
        PasteGroup::Color => t!("paste-group-color-detail"),
        PasteGroup::Engine => t!("paste-group-engine-detail"),
        PasteGroup::Sharpening => t!("paste-group-sharpening-detail"),
        PasteGroup::Dust => t!("paste-group-dust-detail"),
        PasteGroup::Crop => t!("paste-group-crop-detail"),
        PasteGroup::Orientation => t!("paste-group-orientation-detail"),
    }
}

/// "tone, color" for a status line.
pub fn paste_groups(groups: PasteGroups) -> String {
    groups
        .iter()
        .map(|g| match g {
            PasteGroup::Tone => t!("paste-inline-tone"),
            PasteGroup::Color => t!("paste-inline-color"),
            PasteGroup::Engine => t!("paste-inline-engine"),
            PasteGroup::Sharpening => t!("paste-inline-sharpening"),
            PasteGroup::Dust => t!("paste-inline-dust"),
            PasteGroup::Crop => t!("paste-inline-crop"),
            PasteGroup::Orientation => t!("paste-inline-orientation"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// "90° right, flipped"; empty when upright.
pub fn orient(o: Orient) -> String {
    let turn = match o.turns % 4 {
        0 => "none",
        1 => "right",
        2 => "half",
        _ => "left",
    };
    if turn == "none" && !o.mirror {
        return String::new();
    }
    let flipped = if o.mirror { "yes" } else { "no" };
    t!("orient", turn = turn, flipped = flipped)
}

/// "40 s", "3 min" or "1.5 h".
pub fn age(s: i64) -> String {
    match s {
        0..60 => t!("age-seconds", s = s),
        60..3600 => {
            let m = s / 60;
            t!("age-minutes", m = m)
        }
        _ => {
            #[allow(clippy::cast_precision_loss)] // ages in seconds fit an f64 exactly
            let h = crate::i18n::decimal(s as f64 / 3600.0, 1);
            t!("age-hours", h = h)
        }
    }
}

/// How hard an export is sharpened.
pub fn output_sharpening(o: OutputSharpening) -> String {
    match o {
        OutputSharpening::Off => t!("out-sharpen-off"),
        OutputSharpening::Low => t!("out-sharpen-low"),
        OutputSharpening::Standard => t!("out-sharpen-standard"),
        OutputSharpening::High => t!("out-sharpen-high"),
    }
}

/// An RGB output space; profile names stay as they are.
pub fn output_space(o: OutputSpace) -> String {
    match o {
        OutputSpace::Custom(_) => t!("space-custom"),
        OutputSpace::Unconverted => t!("space-unconverted"),
        other => other.label().to_string(),
    }
}

/// A gray output space.
pub fn gray_output(g: GrayOutput) -> String {
    match g {
        GrayOutput::Custom(_) => t!("space-custom"),
        GrayOutput::Unconverted => t!("space-unconverted"),
        GrayOutput::Gamma18 => t!("gray-gamma-18"),
        GrayOutput::Gamma22 => t!("gray-gamma-22"),
        GrayOutput::Srgb => t!("gray-srgb"),
    }
}

/// A frame's exposure band in the roll report.
pub fn band(b: Band) -> String {
    match b {
        Band::Thin => t!("band-thin"),
        Band::Normal => t!("band-normal"),
        Band::Dense => t!("band-dense"),
    }
}

/// One of the six hues of selective color correction, by its index in `color::HUES`.
pub fn hue(n: usize) -> String {
    match n {
        0 => t!("hue-red"),
        1 => t!("hue-green"),
        2 => t!("hue-blue"),
        3 => t!("hue-cyan"),
        4 => t!("hue-magenta"),
        _ => t!("hue-yellow"),
    }
}

/// What a file name preset does when the file exists.
pub fn conflict(c: Conflict) -> String {
    match c {
        Conflict::Counter => t!("conflict-counter"),
        Conflict::Skip => t!("conflict-skip"),
        Conflict::Overwrite => t!("conflict-overwrite"),
    }
}

/// What an export preset writes, in a few words: "JPEG 8-bit q85, long edge 2048 px, sRGB".
/// The app's [`ExportPreset::describe`].
pub fn preset_summary(p: &ExportPreset) -> String {
    let Some(spec) = p.spec() else {
        return match p.kind {
            OutputKind::File3F { flexcolor: true } => t!("preset-3f-flexcolor"),
            _ => t!("preset-3f-flexdrum"),
        };
    };
    if matches!(p.kind, OutputKind::Raw | OutputKind::RawNegative) {
        let file = if spec.linear { "tiff" } else { "dng" };
        let inverted = if p.kind == OutputKind::Raw {
            "yes"
        } else {
            "no"
        };
        return t!("preset-raw", file = file, inverted = inverted);
    }
    let (format, bits) = (spec.format.label(), spec.bits());
    let mut parts = vec![if spec.format == Format::Jxl && spec.quality() >= 100 {
        t!("preset-head-lossless", format = format, bits = bits)
    } else if spec.format.has_quality() {
        let q = spec.quality();
        t!(
            "preset-head-quality",
            format = format,
            bits = bits,
            quality = q
        )
    } else {
        t!("preset-head", format = format, bits = bits)
    }];
    let mut size = Vec::new();
    if let Some(e) = spec.long_edge {
        size.push(t!("preset-long-edge", px = e));
    }
    if let Some(e) = spec.short_edge {
        size.push(t!("preset-short-edge", px = e));
    }
    if let Some((w, h)) = spec.fit {
        size.push(t!("preset-fit", width = w, height = h));
    }
    if let Some(pc) = spec.scale_percent {
        size.push(t!("preset-percent", percent = pc));
    }
    parts.push(if size.is_empty() {
        t!("preset-full-size")
    } else {
        size.join(", ")
    });
    if let Some(s) = p.space {
        parts.push(output_space(s));
    }
    if spec.flat {
        parts.push(t!("preset-flat"));
    }
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_names_match_the_shared_labels() {
        for e in EngineKind::ALL {
            assert_eq!(engine(e), e.label());
        }
        for g in PasteGroup::ALL {
            assert_eq!(paste_group(g), g.label());
            assert_eq!(paste_group_detail(g), g.detail());
        }
        assert_eq!(
            paste_groups(PasteGroups::look()),
            PasteGroups::look().summary()
        );
        for turns in 0..4 {
            for mirror in [false, true] {
                let o = Orient { turns, mirror };
                assert_eq!(orient(o), o.label());
            }
        }
        for s in [0, 59, 60, 3599, 3600, 5400] {
            assert_eq!(age(s), flexdrum_imaging::provenance::age_text(s));
        }
        for p in ExportPreset::builtins() {
            assert_eq!(preset_summary(&p), p.describe(), "{}", p.name);
        }
        for c in Conflict::ALL {
            assert_eq!(conflict(c), c.label());
        }
        for k in OutputKind::ALL {
            assert_eq!(output_kind(k), k.label());
            assert_eq!(output_kind_tip(k), k.tooltip());
        }
    }
}
