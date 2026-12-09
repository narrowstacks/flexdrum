//! The command-line spellings of the imaging option enums. Each table names a variant once and
//! parses straight to it, so there is no mirror enum to convert (`Custom` profiles can not be
//! `ValueEnum` variants anyway). A test checks every table covers its enum's `ALL`.

use clap::builder::{PossibleValue, PossibleValuesParser, TypedValueParser};
use flexdrum_imaging::dng::DngContent;
use flexdrum_imaging::document::Rounding8;
use flexdrum_imaging::export::{Format, OutputSharpening};
use flexdrum_imaging::icc::{GrayOutput, OutputSpace};
use flexdrum_imaging::naming::Conflict;

pub struct Choice<T> {
    name: &'static str,
    help: Option<&'static str>,
    value: T,
}

const fn c<T>(name: &'static str, value: T) -> Choice<T> {
    Choice {
        name,
        help: None,
        value,
    }
}

const fn ch<T>(name: &'static str, value: T, help: &'static str) -> Choice<T> {
    Choice {
        name,
        help: Some(help),
        value,
    }
}

/// A clap value parser over `choices`: the names are the possible values, the result the variant.
fn parser<T: Copy + Send + Sync + 'static>(
    choices: &'static [Choice<T>],
) -> impl TypedValueParser<Value = T> {
    let names = choices.iter().map(|x| {
        let v = PossibleValue::new(x.name);
        match x.help {
            Some(h) => v.help(h),
            None => v,
        }
    });
    PossibleValuesParser::new(names).map(move |s| {
        choices
            .iter()
            .find(|x| x.name == s)
            .expect("the parser only passes listed names")
            .value
    })
}

static SPACES: [Choice<OutputSpace>; 5] = [
    c("srgb", OutputSpace::Srgb),
    c("adobe-rgb", OutputSpace::AdobeRgb),
    c("prophoto", OutputSpace::ProPhoto),
    c("display-p3", OutputSpace::DisplayP3),
    ch(
        "none",
        OutputSpace::Unconverted,
        "No conversion: the developed pixels, tagged with the profile they are in",
    ),
];

/// RGB export spaces, including "none".
pub fn output_space() -> impl TypedValueParser<Value = OutputSpace> {
    parser(&SPACES)
}

/// The spaces a contact sheet can be drawn in (everything but "none").
pub fn sheet_space() -> impl TypedValueParser<Value = OutputSpace> {
    parser(&SPACES[..4])
}

static GRAYS: [Choice<GrayOutput>; 3] = [
    c("gamma22", GrayOutput::Gamma22),
    c("gamma18", GrayOutput::Gamma18),
    ch(
        "none",
        GrayOutput::Unconverted,
        "No conversion: tagged with the synthesized scanner gray profile",
    ),
];

pub fn gray_output() -> impl TypedValueParser<Value = GrayOutput> {
    parser(&GRAYS)
}

static ROUNDINGS: [Choice<Rounding8>; 3] = [
    ch("truncate", Rounding8::Truncate, "FlexColor's `v >> 6`"),
    c("round", Rounding8::Round),
    ch("dither", Rounding8::Dither, "Ordered (Bayer 8x8) dither"),
];

pub fn rounding() -> impl TypedValueParser<Value = Rounding8> {
    parser(&ROUNDINGS)
}

static FORMATS: [Choice<Format>; 6] = [
    c("tiff", Format::Tiff),
    c("jpeg", Format::Jpeg),
    c("png", Format::Png),
    c("webp", Format::WebP),
    c("avif", Format::Avif),
    ch("dng", Format::Dng, "Same as --dng (uses --dng-content)"),
];

/// The `--export-format` spelling of `f`, as `--json` reports it.
pub fn format_name(f: Format) -> &'static str {
    FORMATS.iter().find(|x| x.value == f).map_or("", |x| x.name)
}

pub fn export_format() -> impl TypedValueParser<Value = Format> {
    parser(&FORMATS)
}

static SHARPENINGS: [Choice<OutputSharpening>; 4] = [
    c("off", OutputSharpening::Off),
    c("low", OutputSharpening::Low),
    c("standard", OutputSharpening::Standard),
    c("high", OutputSharpening::High),
];

pub fn sharpening() -> impl TypedValueParser<Value = OutputSharpening> {
    parser(&SHARPENINGS)
}

static DNG_CONTENTS: [Choice<DngContent>; 2] = [
    ch(
        "scan",
        DngContent::Scan,
        "The linear scan as calibrated: a positive for slides, a raw negative (to invert in the \
         editor) for negatives",
    ),
    ch(
        "positive",
        DngContent::LinearPositive,
        "Negatives: the Flat/Print engine's scene-linear positive, before its output curve",
    ),
];

pub fn dng_content() -> impl TypedValueParser<Value = DngContent> {
    parser(&DNG_CONTENTS)
}

static CONFLICTS: [Choice<Conflict>; 3] = [
    ch(
        "counter",
        Conflict::Counter,
        "Keep the existing file and add a number to the new one",
    ),
    ch("skip", Conflict::Skip, "Write nothing when the file exists"),
    ch(
        "overwrite",
        Conflict::Overwrite,
        "Replace the existing file",
    ),
];

pub fn conflict() -> impl TypedValueParser<Value = Conflict> {
    parser(&CONFLICTS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn covers<T: PartialEq + Copy>(table: &[Choice<T>], all: &[T]) {
        for v in all {
            assert!(table.iter().any(|x| x.value == *v), "a variant has no name");
        }
        assert_eq!(table.len(), all.len());
    }

    #[test]
    fn every_variant_has_a_name() {
        covers(&SPACES, &OutputSpace::ALL);
        covers(&GRAYS, &GrayOutput::ALL);
        covers(&FORMATS, &Format::ALL);
        covers(&SHARPENINGS, &OutputSharpening::ALL);
        covers(&CONFLICTS, &Conflict::ALL);
        covers(
            &DNG_CONTENTS,
            &[DngContent::Scan, DngContent::LinearPositive],
        );
        covers(
            &ROUNDINGS,
            &[Rounding8::Truncate, Rounding8::Round, Rounding8::Dither],
        );
    }
}
