//! Named export presets: what to write and how, saved by name, shared by the app's export sheet,
//! its batch export and `flexctl --export-preset`.
//!
//! Every preset is one of four [`OutputKind`]s, named the same everywhere so the user always
//! knows which file they get: an edited image, the 3F file itself, a raw DNG that Flexdrum
//! inverted, or a raw negative DNG that it did not.
//!
//! The built-in presets come first and cannot be changed; the user's own are stored in the
//! app's `settings.json` under `export_presets`.

use serde::{Deserialize, Serialize};

use flexdrum_imaging::dng::DngContent;
use flexdrum_imaging::export::{ExportSpec, Format, OutputSharpening};
use flexdrum_imaging::icc::OutputSpace;

use crate::settings::ExportSettings;

/// What an export writes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OutputKind {
    /// The developed picture with its edits (TIFF, JPEG, PNG, WebP, AVIF), sized, sharpened and
    /// converted to an output space.
    #[default]
    Edited,
    /// The scan file itself, with its settings: no pixels change. `flexcolor` writes the strict
    /// FlexColor 3F that FlexColor opens; otherwise a Flexdrum 3F.
    File3F { flexcolor: bool },
    /// Linear DNG for a raw editor. Negatives are inverted by Flexdrum into a linear positive,
    /// before any curve; slides are the scan as it is.
    Raw,
    /// Linear DNG of the scan as it is: a negative stays a negative, for Negative Lab Pro or a
    /// raw editor to invert.
    RawNegative,
}

impl OutputKind {
    /// The four kinds as the export sheet shows them (3F as a Flexdrum 3F).
    pub const ALL: [OutputKind; 4] = [
        OutputKind::Edited,
        OutputKind::File3F { flexcolor: false },
        OutputKind::Raw,
        OutputKind::RawNegative,
    ];

    pub fn label(self) -> &'static str {
        match self {
            OutputKind::Edited => "Edited image",
            OutputKind::File3F { .. } => "3F file",
            OutputKind::Raw => "Raw",
            OutputKind::RawNegative => "Raw negative",
        }
    }

    /// One sentence about the kind, for a tooltip.
    pub fn tooltip(self) -> &'static str {
        match self {
            OutputKind::Edited => "The picture with your edits, in the format and size you set.",
            OutputKind::File3F { .. } => {
                "The scan file with its settings. The pixels do not change."
            }
            OutputKind::Raw => "A linear DNG. Flexdrum inverts negatives. Slides are as scanned.",
            OutputKind::RawNegative => {
                "A linear DNG of the negative as scanned. Flexdrum does not invert it."
            }
        }
    }

    /// Same kind, whatever the 3F flavor.
    pub fn same_kind(self, other: OutputKind) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
    }

    /// The file name extension, without the dot, for `spec`'s format when edited.
    pub fn extension(self, spec: &ExportSpec) -> &'static str {
        match self {
            OutputKind::Edited => spec.format.extension(),
            OutputKind::File3F { .. } => "fff",
            OutputKind::Raw | OutputKind::RawNegative if spec.linear => "tif",
            OutputKind::Raw | OutputKind::RawNegative => "dng",
        }
    }
}

/// A named set of export choices.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportPreset {
    pub name: String,
    pub kind: OutputKind,
    /// Format, depth, quality, size and sharpening of an edited image; GPS and credit for every
    /// kind but 3F. The kind decides the format and DNG content of the others.
    pub spec: ExportSpec,
    /// The RGB output space of an edited image; `None` keeps the one in Settings.
    pub space: Option<OutputSpace>,
    /// Added to the file name, so two presets can write beside each other.
    pub suffix: String,
}

impl Default for ExportPreset {
    fn default() -> Self {
        ExportPreset {
            name: String::new(),
            kind: OutputKind::Edited,
            spec: ExportSpec::default(),
            space: None,
            suffix: String::new(),
        }
    }
}

/// Long edge of the Web JPEG preset, pixels.
pub const WEB_EDGE: u32 = 2048;

impl ExportPreset {
    /// The presets every install has, in the order they are offered.
    pub fn builtins() -> Vec<ExportPreset> {
        let d = ExportSpec::default();
        vec![
            ExportPreset {
                name: "Web JPEG".into(),
                kind: OutputKind::Edited,
                spec: ExportSpec {
                    format: Format::Jpeg,
                    bits: 8,
                    quality: 85,
                    long_edge: Some(WEB_EDGE),
                    sharpening: OutputSharpening::Low,
                    ..d.clone()
                },
                space: Some(OutputSpace::Srgb),
                suffix: String::new(),
            },
            ExportPreset {
                name: "Print TIFF".into(),
                kind: OutputKind::Edited,
                spec: ExportSpec {
                    format: Format::Tiff,
                    bits: 16,
                    ..d.clone()
                },
                space: Some(OutputSpace::AdobeRgb),
                suffix: String::new(),
            },
            ExportPreset {
                name: "Archive JPEG XL".into(),
                kind: OutputKind::Edited,
                spec: ExportSpec {
                    format: Format::Jxl,
                    bits: 16,
                    quality: 100,
                    ..d.clone()
                },
                space: Some(OutputSpace::ProPhoto),
                suffix: String::new(),
            },
            ExportPreset {
                name: "Flat positive".into(),
                kind: OutputKind::Edited,
                spec: ExportSpec {
                    format: Format::Tiff,
                    bits: 16,
                    flat: true,
                    ..d.clone()
                },
                space: Some(OutputSpace::ProPhoto),
                suffix: "-flat".into(),
            },
            ExportPreset {
                name: "Raw DNG".into(),
                kind: OutputKind::Raw,
                spec: d.clone(),
                space: None,
                suffix: String::new(),
            },
            ExportPreset {
                name: "Raw negative DNG".into(),
                kind: OutputKind::RawNegative,
                spec: d.clone(),
                space: None,
                suffix: "-negative".into(),
            },
            ExportPreset {
                name: "Raw negative TIFF".into(),
                kind: OutputKind::RawNegative,
                spec: ExportSpec {
                    format: Format::Tiff,
                    linear: true,
                    ..d.clone()
                },
                space: None,
                suffix: "-negative".into(),
            },
            ExportPreset {
                name: "3F".into(),
                kind: OutputKind::File3F { flexcolor: false },
                spec: d.clone(),
                space: None,
                suffix: String::new(),
            },
            ExportPreset {
                name: "FlexColor 3F".into(),
                kind: OutputKind::File3F { flexcolor: true },
                spec: d,
                space: None,
                suffix: " (FlexColor)".into(),
            },
        ]
    }

    /// Whether `name` is a built-in preset's (any letter case).
    pub fn is_builtin(name: &str) -> bool {
        Self::builtins()
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case(name))
    }

    /// The export spec this preset writes, its kind applied: an edited image is never a DNG or
    /// linear, a raw is a DNG, or a linear TIFF when its spec says `linear`. `None` for a 3F, which is saved, not exported.
    pub fn spec(&self) -> Option<ExportSpec> {
        let mut s = self.spec.clone();
        match self.kind {
            OutputKind::Edited => {
                if s.format == Format::Dng {
                    s.format = Format::Tiff;
                }
                s.linear = false;
            }
            OutputKind::Raw | OutputKind::RawNegative => {
                // A raw is a DNG unless it asks for a linear TIFF.
                s.format = if s.linear { Format::Tiff } else { Format::Dng };
                s.bits = 16;
                s.dng_content = if self.kind == OutputKind::Raw {
                    DngContent::LinearPositive
                } else {
                    DngContent::Scan
                };
                s.long_edge = None;
                s.scale_percent = None;
                s.short_edge = None;
                s.fit = None;
                s.sharpening = OutputSharpening::Off;
                s.flat = false;
            }
            OutputKind::File3F { .. } => return None,
        }
        Some(s)
    }

    /// The file name extension of what the preset writes, without the dot.
    pub fn extension(&self) -> &'static str {
        self.spec().map_or("fff", |s| s.format.extension())
    }

    /// What the preset writes, in a few words: "JPEG 8-bit q85, long edge 2048 px, sRGB".
    pub fn describe(&self) -> String {
        let Some(spec) = self.spec() else {
            return match self.kind {
                OutputKind::File3F { flexcolor: true } => "FlexColor 3F".into(),
                _ => "Flexdrum 3F".into(),
            };
        };
        match self.kind {
            OutputKind::Raw | OutputKind::RawNegative => {
                let file = if spec.linear {
                    "linear TIFF"
                } else {
                    "linear DNG"
                };
                let inverted = if self.kind == OutputKind::Raw {
                    "negatives inverted"
                } else {
                    "negatives not inverted"
                };
                return format!("{file}, {inverted}");
            }
            _ => {}
        }
        let mut head = format!("{} {}-bit", spec.format.label(), spec.bits());
        if spec.format == Format::Jxl && spec.quality() >= 100 {
            head.push_str(" lossless");
        } else if spec.format.has_quality() {
            head.push_str(&format!(" q{}", spec.quality()));
        }
        let mut parts = vec![head];
        let mut size = Vec::new();
        if let Some(e) = spec.long_edge {
            size.push(format!("long edge {e} px"));
        }
        if let Some(e) = spec.short_edge {
            size.push(format!("short edge {e} px"));
        }
        if let Some((w, h)) = spec.fit {
            size.push(format!("fit {w} x {h} px"));
        }
        if let Some(pc) = spec.scale_percent {
            size.push(format!("{pc}%"));
        }
        parts.push(if size.is_empty() {
            "full size".into()
        } else {
            size.join(", ")
        });
        if let Some(s) = self.space {
            parts.push(s.label().into());
        }
        if spec.flat {
            parts.push("flat".into());
        }
        parts.join(", ")
    }

    /// The preset made from the export settings as they are: what an export does with no preset.
    pub fn from_settings(name: &str, settings: &ExportSettings) -> ExportPreset {
        let kind = match (settings.spec.is_raw(), settings.spec.dng_content) {
            (true, DngContent::Scan) => OutputKind::RawNegative,
            (true, DngContent::LinearPositive) => OutputKind::Raw,
            _ => OutputKind::Edited,
        };
        ExportPreset {
            name: name.into(),
            kind,
            spec: settings.spec.clone(),
            space: Some(settings.space),
            suffix: String::new(),
        }
    }
}

impl ExportSettings {
    /// These settings with `preset`'s choices in place of the export ones: its spec and, when it
    /// sets one, its output space. Rounding, compression, gray space and linking stay. A 3F
    /// preset changes nothing.
    pub fn with_preset(&self, preset: &ExportPreset) -> ExportSettings {
        let Some(spec) = preset.spec() else {
            return self.clone();
        };
        ExportSettings {
            spec,
            space: match preset.space {
                // A custom profile is only known by the copy Settings keeps; a preset cannot
                // name one, so it keeps Settings' space.
                Some(OutputSpace::Custom(_)) | None => self.space,
                Some(s) => s,
            },
            ..self.clone()
        }
    }
}

/// The user's own presets in the bytes of `settings.json` (`export_presets`). Missing or
/// unreadable entries give none; one named like a built-in is left out.
pub fn user_presets(bytes: &[u8]) -> Vec<ExportPreset> {
    let v: serde_json::Value = serde_json::from_slice(bytes).unwrap_or_default();
    v.get("export_presets")
        .and_then(|p| serde_json::from_value::<Vec<ExportPreset>>(p.clone()).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|p| !p.name.trim().is_empty() && !ExportPreset::is_builtin(&p.name))
        .collect()
}

/// The built-in presets, then the user's from `settings.json`.
pub fn all_presets(bytes: &[u8]) -> Vec<ExportPreset> {
    let mut all = ExportPreset::builtins();
    all.extend(user_presets(bytes));
    all
}

/// The preset called `name` (any letter case) among `presets`.
pub fn find<'a>(presets: &'a [ExportPreset], name: &str) -> Option<&'a ExportPreset> {
    presets
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(name.trim()))
}

/// The file name suffixes for `presets` when one scan is exported with all of them into one
/// folder: each preset's own, with the preset's name added to a later one that would write the
/// same file name as an earlier one ("frame.tif", then "frame-print-tiff.tif").
pub fn distinct_suffixes(presets: &[ExportPreset]) -> Vec<String> {
    let mut taken: Vec<(String, &'static str)> = Vec::new();
    presets
        .iter()
        .map(|p| {
            let ext = p.extension();
            // Some disks ignore letter case in names.
            let free = |s: &str, taken: &[(String, &'static str)]| {
                !taken.contains(&(s.to_lowercase(), ext))
            };
            let mut suffix = p.suffix.clone();
            if !free(&suffix, &taken) {
                let slug: String = p
                    .name
                    .to_lowercase()
                    .chars()
                    .map(|c| if c.is_alphanumeric() { c } else { '-' })
                    .collect();
                let named = format!("{}-{slug}", p.suffix);
                suffix = named.clone();
                let mut n = 2;
                while !free(&suffix, &taken) {
                    suffix = format!("{named}-{n}");
                    n += 1;
                }
            }
            taken.push((suffix.to_lowercase(), ext));
            suffix
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_with_the_same_file_name_get_their_own_suffix() {
        let b = ExportPreset::builtins();
        let get = |n: &str| find(&b, n).unwrap().clone();
        // Different extensions share a stem.
        let s = distinct_suffixes(&[get("Print TIFF"), get("Web JPEG"), get("Flat positive")]);
        assert_eq!(s, ["", "", "-flat"]);
        let own = |name: &str, suffix: &str| ExportPreset {
            name: name.into(),
            suffix: suffix.into(),
            ..get("Web JPEG")
        };
        let s = distinct_suffixes(&[
            get("Web JPEG"),
            own("Small Übersicht", ""),
            own("Small-Übersicht", ""),
            own("Upper", "-SMALL-ÜBERSICHT"),
        ]);
        assert_eq!(
            s,
            [
                "",
                "-small-übersicht",
                "-small-übersicht-2",
                "-SMALL-ÜBERSICHT-upper"
            ]
        );
        // Both raw negatives keep their suffix: one is a DNG, one a TIFF.
        let s = distinct_suffixes(&[get("Raw negative DNG"), get("Raw negative TIFF")]);
        assert_eq!(s, ["-negative", "-negative"]);
    }

    #[test]
    fn builtins_have_unique_names_and_each_kind() {
        let b = ExportPreset::builtins();
        for (i, p) in b.iter().enumerate() {
            assert!(
                b[i + 1..]
                    .iter()
                    .all(|q| !q.name.eq_ignore_ascii_case(&p.name)),
                "{} twice",
                p.name
            );
        }
        for k in OutputKind::ALL {
            assert!(b.iter().any(|p| p.kind.same_kind(k)), "{k:?}");
        }
        // Presets that write the same extension do not write the same name.
        let dngs: Vec<_> = b
            .iter()
            .filter(|p| p.kind.extension(&p.spec) == "dng")
            .map(|p| p.suffix.as_str())
            .collect();
        assert_eq!(dngs.len(), 2);
        assert_ne!(dngs[0], dngs[1]);
        // A raw negative can also be a linear TIFF.
        let tif = find(&b, "Raw negative TIFF").unwrap();
        assert_eq!(tif.kind.extension(&tif.spec), "tif");
        let s = tif.spec().unwrap();
        assert!(s.linear && s.format == Format::Tiff && s.dng_content == DngContent::Scan);
        assert_eq!(tif.describe(), "linear TIFF, negatives not inverted");
    }

    #[test]
    fn the_kind_decides_the_format_and_dng_content() {
        let all = ExportPreset::builtins();
        let get = |n| find(&all, n).unwrap().spec();
        let raw = get("raw dng").unwrap();
        assert_eq!(
            (raw.format, raw.dng_content),
            (Format::Dng, DngContent::LinearPositive)
        );
        let neg = get("Raw negative DNG").unwrap();
        assert_eq!(
            (neg.format, neg.dng_content),
            (Format::Dng, DngContent::Scan)
        );
        assert_eq!(get("3F"), None);
        // An edited image is never a DNG, even if its spec says so.
        let odd = ExportPreset {
            spec: ExportSpec {
                format: Format::Dng,
                ..ExportSpec::default()
            },
            ..ExportPreset::default()
        };
        assert_eq!(odd.spec().unwrap().format, Format::Tiff);
        // A raw is never resized or sharpened.
        let resized = ExportPreset {
            kind: OutputKind::Raw,
            spec: ExportSpec {
                long_edge: Some(100),
                fit: Some((10, 10)),
                sharpening: OutputSharpening::High,
                ..ExportSpec::default()
            },
            ..ExportPreset::default()
        };
        let s = resized.spec().unwrap();
        assert_eq!(
            (s.long_edge, s.fit, s.sharpening),
            (None, None, OutputSharpening::Off)
        );
    }

    #[test]
    fn a_preset_replaces_the_spec_and_space_and_keeps_the_rest() {
        let base = ExportSettings {
            space: OutputSpace::ProPhoto,
            compress: false,
            link: true,
            ..ExportSettings::default()
        };
        let all = ExportPreset::builtins();
        let web = base.with_preset(find(&all, "Web JPEG").unwrap());
        assert_eq!(web.spec.format, Format::Jpeg);
        assert_eq!(web.spec.long_edge, Some(WEB_EDGE));
        assert_eq!(web.space, OutputSpace::Srgb);
        assert!(!web.compress && web.link);
        // No space in the preset: Settings' space stays. A 3F changes nothing.
        let raw = base.with_preset(find(&all, "Raw DNG").unwrap());
        assert_eq!(raw.space, OutputSpace::ProPhoto);
        assert_eq!(base.with_preset(find(&all, "3F").unwrap()), base);
    }

    #[test]
    fn user_presets_load_from_settings_and_never_shadow_a_builtin() {
        let json = serde_json::json!({
            "export_presets": [
                { "name": "Instagram", "spec": { "format": "Jpeg", "quality": 80,
                  "fit": [1080, 1350] }, "space": "Srgb" },
                { "name": "web jpeg", "spec": { "format": "Png" } },
                { "name": "  " },
                { "name": "NLP", "kind": "RawNegative" },
                { "name": "Old FC", "kind": { "File3F": { "flexcolor": true } } }
            ]
        });
        let bytes = json.to_string();
        let user = user_presets(bytes.as_bytes());
        let names: Vec<_> = user.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Instagram", "NLP", "Old FC"]);
        assert_eq!(user[0].spec.fit, Some((1080, 1350)));
        assert_eq!(user[0].spec.quality, 80);
        assert_eq!(user[1].kind, OutputKind::RawNegative);
        assert_eq!(user[2].kind, OutputKind::File3F { flexcolor: true });
        let all = all_presets(bytes.as_bytes());
        assert_eq!(all.len(), ExportPreset::builtins().len() + 3);
        assert_eq!(find(&all, "WEB JPEG").unwrap().spec.format, Format::Jpeg);
        // Nothing in the file, or a broken list: only the built-ins.
        assert!(user_presets(b"").is_empty());
        assert!(user_presets(br#"{"export_presets": 3}"#).is_empty());
    }

    #[test]
    fn a_preset_round_trips_through_json() {
        for p in ExportPreset::builtins() {
            let back: ExportPreset =
                serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
            assert_eq!(back, p);
        }
    }

    #[test]
    fn presets_describe_what_they_write() {
        let all = ExportPreset::builtins();
        let d = |n| find(&all, n).unwrap().describe();
        assert_eq!(d("Web JPEG"), "JPEG 8-bit q85, long edge 2048 px, sRGB");
        assert_eq!(d("Raw negative DNG"), "linear DNG, negatives not inverted");
        assert_eq!(
            d("Archive JPEG XL"),
            "JPEG XL 16-bit lossless, full size, ProPhoto"
        );
        assert_eq!(d("FlexColor 3F"), "FlexColor 3F");
        assert!(d("Flat positive").ends_with(", flat"));
    }

    #[test]
    fn the_settings_name_their_kind() {
        let mut s = ExportSettings::default();
        assert_eq!(
            ExportPreset::from_settings("x", &s).kind,
            OutputKind::Edited
        );
        s.spec.format = Format::Dng;
        assert_eq!(
            ExportPreset::from_settings("x", &s).kind,
            OutputKind::RawNegative
        );
        s.spec.dng_content = DngContent::LinearPositive;
        assert_eq!(ExportPreset::from_settings("x", &s).kind, OutputKind::Raw);
    }
}
