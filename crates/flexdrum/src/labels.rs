//! Shown names for values from the shared crates. Those crates keep English labels for
//! `flexctl`, logs and ids; the app shows these instead.

use flexdrum_imaging::develop::EngineKind;
use flexdrum_imaging::export::Format;
use flexdrum_imaging::export::OutputSharpening;
use flexdrum_imaging::exposure::Band;
use flexdrum_imaging::film_guess::Clue;
use flexdrum_imaging::icc::{GrayOutput, OutputSpace};
use flexdrum_imaging::naming::Conflict;
use flexdrum_imaging::orient::Orient;
use flexdrum_imaging::paste::{PasteGroup, PasteGroups};
use flexdrum_imaging::reference::Registration;
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::setups::{Setup, Slider, SummaryPart};
use flexdrum_imaging::stocks::StockType;
use flexdrum_library::FixityStatus;
use flexdrum_library::presets::{ExportPreset, OutputKind};
use flexdrum_session::{HolderMismatch, JobFailure, Lost, Step, StepError};
use flextight::holders::Detection;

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

/// What the text of a failure in session step `s` starts with: "Cannot connect".
fn step_failed(s: Step) -> String {
    match s {
        Step::Connect => t!("step-failed-connect"),
        Step::Reconnect => t!("step-failed-reconnect"),
        Step::HolderRead => t!("step-failed-holder-read"),
        Step::Preview => t!("step-failed-preview"),
        Step::Scan => t!("step-failed-scan"),
        Step::ReadUsage => t!("step-failed-read-usage"),
        Step::CheckFocus => t!("step-failed-check-focus"),
        Step::Detail => t!("step-failed-detail"),
        Step::SendFirmware => t!("step-failed-send-firmware"),
    }
}

/// A failed session step, for the status line. The app's [`StepError::describe`].
pub fn step_error<E: std::fmt::Display>(step: Step, e: &StepError<E>) -> String {
    let failed = step_failed(step);
    match e {
        StepError::Scanner(e) => t!("step-error", failed = failed, error = e.to_string()),
        StepError::NoScanner { lost: Some(l), .. } => {
            t!("step-error-no-scanner-why", why = lost(l))
        }
        StepError::NoScanner { why: None, .. } => t!("step-error-no-scanner"),
        StepError::NoScanner { why: Some(w), .. } => {
            t!("step-error-no-scanner-why", why = w.as_str())
        }
        StepError::NothingToReconnect => t!("step-error-nothing-to-reconnect"),
        StepError::NoScannerOnHost => t!("step-error-no-scanner-on-host", failed = failed),
        StepError::HostMayNotSearch => t!("step-error-host-may-not-search", failed = failed),
        StepError::HostMayNotUse => t!("step-error-host-may-not-use", failed = failed),
        StepError::Unreachable { address, why } => t!(
            "step-error-unreachable",
            failed = failed,
            address = address.as_str(),
            why = why.as_str()
        ),
        StepError::Incomplete => t!(
            "step-error",
            failed = failed,
            error = t!("failure-incomplete")
        ),
        StepError::Incompatible(m) => incompatible(m),
    }
}

/// Which end to update when the scanner host and this app cannot work together.
pub fn incompatible(m: &flexdrum_session::remote::compat::Mismatch) -> String {
    use flexdrum_session::remote::compat::Update;
    match (m.update(), &m.feature) {
        (Update::Host, Some(_)) => t!("host-compat-status-feature"),
        (Update::Host, None) => t!("host-compat-status-host-old"),
        (Update::App, _) => t!("host-compat-status-app-old"),
    }
}

/// Why a batch job was not scanned, as the queue and the status line show it. The app's
/// `Display` of [`JobFailure`].
pub fn job_failure<E: std::fmt::Display>(f: &JobFailure<E>) -> String {
    match f {
        JobFailure::Canceled => t!("failure-canceled"),
        JobFailure::Removed => t!("failure-removed"),
        JobFailure::HolderChanged {
            mismatch: Some(m), ..
        } => t!("failure-holder-changed", message = holder_mismatch(m)),
        JobFailure::HolderChanged { message, .. } => {
            t!("failure-holder-changed", message = message.as_str())
        }
        JobFailure::NotScanned => t!("failure-not-scanned"),
        JobFailure::HostLost { why } => t!("failure-host-lost", why = why.as_str()),
        JobFailure::Incomplete => t!("failure-incomplete"),
        JobFailure::Scanner(e) => e.to_string(),
    }
}

/// A holder as a holder check names it: "no holder", "the 60x60 holder". The app's
/// [`flexdrum_session::describe_holder`].
pub fn holder(d: Detection) -> String {
    match d {
        Detection::Empty => t!("holder-is-none"),
        Detection::Unreadable => t!("holder-is-unreadable"),
        Detection::Code(c) => match flexdrum_session::holder_frame_name(c) {
            Some(name) => t!("holder-is-named", name = name),
            None => t!("holder-is-unknown", code = format!("{c:04X}")),
        },
    }
}

/// What a holder check before a batch job found. The app's [`HolderMismatch::english`].
pub fn holder_mismatch(m: &HolderMismatch) -> String {
    let expected = match &m.frame {
        Some(name) => t!("holder-is-named", name = name.as_str()),
        None => holder(m.expected),
    };
    t!(
        "holder-mismatch",
        expected = expected,
        found = holder(m.found)
    )
}

/// Why the connection to the scanner was lost. The app's `Display` of [`Lost`].
pub fn lost(l: &Lost) -> String {
    match l {
        Lost::Step { during, error } => t!(
            "step-error",
            failed = step_failed(*during),
            error = error.as_str()
        ),
        Lost::Scan { job, error } => t!("lost-scan", job = job.to_string(), error = error.as_str()),
        Lost::HostLink { address, error } => t!(
            "lost-host-link",
            address = address.as_str(),
            error = error.as_str()
        ),
    }
}

/// How a color reference lies on the scan, for the match status line: "turned 90 degrees,
/// mirrored, covers 64% of the scan". The app's [`Registration::describe`].
pub fn registration(r: &Registration) -> String {
    use crate::i18n::{decimal, signed};
    let mut parts = Vec::new();
    if r.quarter_turns != 0 {
        let degrees = u32::from(r.quarter_turns) * 90;
        parts.push(t!("registration-turned", degrees = degrees));
    }
    if r.mirrored {
        parts.push(t!("registration-mirrored"));
    }
    if r.angle_deg.abs() >= 0.1 {
        parts.push(t!(
            "registration-tilted",
            degrees = signed(f64::from(r.angle_deg), 1)
        ));
    }
    parts.push(t!(
        "registration-covers",
        percent = decimal(f64::from(r.coverage) * 100.0, 0)
    ));
    parts.join(", ")
}

/// Why Film type Auto picked a film, or why it made no guess.
pub fn film_clue(c: Clue) -> String {
    match c {
        Clue::OrangeBase => t!("film-clue-orange-base"),
        Clue::NeutralFilm => t!("film-clue-neutral"),
        Clue::NoOrangeMask => t!("film-clue-no-mask"),
        Clue::TooLittleFilm => t!("film-clue-too-little"),
    }
}

/// What applying a setup sets, in a line: shown in the setups list. The app's
/// [`Setup::summary`].
pub fn setup_summary(s: &Setup) -> String {
    let parts: Vec<String> = s.summary_parts().iter().map(setup_part).collect();
    if parts.is_empty() {
        return t!("setup-part-nothing");
    }
    let mut line = parts.join(", ");
    if let Some(first) = line.chars().next() {
        line = first.to_uppercase().collect::<String>() + &line[first.len_utf8()..];
    }
    line
}

/// What a setup sets that `onto`'s engine does not use, as a note for the setup's box; None
/// when all of it applies.
pub fn setup_ignored(s: &Setup, onto: &ImageSetting) -> Option<String> {
    let ignored = s.ignored_parts(onto);
    if ignored.is_empty() {
        return None;
    }
    let e = engine(flexdrum_imaging::develop::engine(onto));
    Some(if ignored.len() == s.summary_parts().len() {
        t!(
            "setups-ignored-all",
            engine = e,
            classic = engine(EngineKind::Classic)
        )
    } else {
        let parts: Vec<String> = ignored.iter().map(setup_part).collect();
        t!("setups-ignored", engine = e, parts = parts.join(", "))
    })
}

fn setup_part(p: &SummaryPart) -> String {
    use crate::i18n::decimal;
    match *p {
        SummaryPart::Film(f) => crate::workspace::film_name(f),
        SummaryPart::Engine(e) => t!("setup-part-engine", engine = engine(e)),
        SummaryPart::Slider(slider, v) => {
            let value = if v == 0 { "0".into() } else { format!("{v:+}") };
            match slider {
                Slider::Brightness => t!("setup-part-brightness", value = value),
                Slider::Contrast => t!("setup-part-contrast", value = value),
                Slider::Saturation => t!("setup-part-saturation", value = value),
            }
        }
        SummaryPart::Levels => t!("setup-part-levels"),
        SummaryPart::Curves { curved: true } => t!("setup-part-curves"),
        SummaryPart::Curves { curved: false } => t!("setup-part-straight-curves"),
        SummaryPart::ColorCorrection => t!("setup-part-color-correction"),
        SummaryPart::NoSharpening => t!("setup-part-no-sharpening"),
        SummaryPart::Sharpening { amount, radius_px } => t!(
            "setup-part-sharpening",
            amount = amount,
            radius = decimal(f64::from(radius_px), 1)
        ),
        SummaryPart::ColorNoise => t!("setup-part-color-noise"),
        SummaryPart::ModernSharpening { amount, radius_um } => t!(
            "setup-part-modern-sharpening",
            amount = decimal(f64::from(amount), 0),
            radius = decimal(f64::from(radius_um), 0)
        ),
        SummaryPart::Lut { amount } => {
            t!("setup-part-lut", amount = decimal(f64::from(amount), 0))
        }
        SummaryPart::NoiseReduction { grain, color } => t!(
            "setup-part-noise-reduction",
            grain = decimal(f64::from(grain), 0),
            color = decimal(f64::from(color), 0)
        ),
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
    fn english_sentences_match_the_shared_english() {
        use flexdrum_imaging::film_guess::Clue;
        for c in [
            Clue::OrangeBase,
            Clue::NeutralFilm,
            Clue::NoOrangeMask,
            Clue::TooLittleFilm,
        ] {
            assert_eq!(film_clue(c), c.as_str());
        }
        for s in flexdrum_imaging::setups::builtins() {
            assert_eq!(setup_summary(s), s.summary(), "{}", s.name);
        }
        let steps = [
            Step::Connect,
            Step::Reconnect,
            Step::HolderRead,
            Step::Preview,
            Step::Scan,
            Step::ReadUsage,
            Step::CheckFocus,
            Step::Detail,
        ];
        let errors: [StepError<String>; 9] = [
            StepError::Scanner("x".into()),
            StepError::NoScanner {
                why: None,
                lost: None,
            },
            StepError::NoScanner {
                why: Some("y".into()),
                lost: None,
            },
            StepError::NothingToReconnect,
            StepError::NoScannerOnHost,
            StepError::HostMayNotSearch,
            StepError::HostMayNotUse,
            StepError::Unreachable {
                address: "10.0.0.2".into(),
                why: "z".into(),
            },
            StepError::Incomplete,
        ];
        for step in steps {
            for e in &errors {
                assert_eq!(step_error(step, e), e.describe(step));
            }
        }
        let failures: [JobFailure<String>; 7] = [
            JobFailure::Canceled,
            JobFailure::Removed,
            JobFailure::HolderChanged {
                message: "m".into(),
                mismatch: None,
            },
            JobFailure::NotScanned,
            JobFailure::HostLost { why: "w".into() },
            JobFailure::Incomplete,
            JobFailure::Scanner("s".into()),
        ];
        for f in &failures {
            assert_eq!(job_failure(f), f.to_string());
        }
        // The session's typed sentences (#514): the same English as flexctl prints.
        let found = [
            Detection::Empty,
            Detection::Unreadable,
            Detection::Code(0x4321),
            Detection::Code(0x7707),
        ];
        for expected in found {
            for f in found {
                for frame in [None, Some("60x60".to_string())] {
                    let m = HolderMismatch {
                        expected,
                        found: f,
                        frame,
                    };
                    assert_eq!(holder_mismatch(&m), m.english());
                    let failed = JobFailure::<String>::HolderChanged {
                        message: m.english(),
                        mismatch: Some(m),
                    };
                    assert_eq!(job_failure(&failed), failed.to_string());
                }
            }
        }
        let lost_all = [
            Lost::Step {
                during: Step::HolderRead,
                error: "e".into(),
            },
            Lost::Step {
                during: Step::ReadUsage,
                error: "e".into(),
            },
            Lost::Scan {
                job: 3,
                error: "e".into(),
            },
            Lost::HostLink {
                address: "10.0.0.2:48848".into(),
                error: "reset".into(),
            },
        ];
        for l in &lost_all {
            assert_eq!(lost(l), l.to_string());
            let e = StepError::<String>::NoScanner {
                why: Some(l.to_string()),
                lost: Some(l.clone()),
            };
            assert_eq!(step_error(Step::Scan, &e), e.describe(Step::Scan));
        }
        let r = Registration {
            quarter_turns: 1,
            mirrored: true,
            angle_deg: 1.25,
            center: (0.5, 0.5),
            coverage: 0.64,
            score: 0.9,
        };
        assert_eq!(registration(&r), r.describe());
    }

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
