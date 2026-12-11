//! The export sheet's rules, without GPUI: the preset being edited (the draft), how its size is
//! set, and the user's preset list. The sheet (`export_sheet.rs`) only draws these and calls them.

use flexdrum_imaging::export::{ExportSpec, Format, OutputSharpening};
use flexdrum_library::presets::{self, ExportPreset, OutputKind};
use flexdrum_library::settings::ExportSettings;

/// The first preset in the list: the export choices in Settings > Output as they are.
pub const SETTINGS: &str = "Settings";

/// How the export size is set in the sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeBy {
    Full,
    LongEdge,
    ShortEdge,
    Percent,
    /// Fit inside a width and a height.
    Fit,
}

impl SizeBy {
    pub const ALL: [SizeBy; 5] = [
        SizeBy::Full,
        SizeBy::LongEdge,
        SizeBy::ShortEdge,
        SizeBy::Percent,
        SizeBy::Fit,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SizeBy::Full => "Full size",
            SizeBy::LongEdge => "Long edge",
            SizeBy::ShortEdge => "Short edge",
            SizeBy::Percent => "Percent",
            SizeBy::Fit => "Fit in box",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            SizeBy::Full => "full",
            SizeBy::LongEdge => "long",
            SizeBy::ShortEdge => "short",
            SizeBy::Percent => "percent",
            SizeBy::Fit => "fit",
        }
    }

    pub fn tooltip(self) -> &'static str {
        match self {
            SizeBy::Full => "Export all pixels of the scan.",
            SizeBy::LongEdge => "Set the length of the longest side in pixels.",
            SizeBy::ShortEdge => "Set the length of the shortest side in pixels.",
            SizeBy::Percent => "Set the size as a percent of the scan.",
            SizeBy::Fit => {
                "Set a width and a height. The picture fits in them and keeps its shape."
            }
        }
    }
}

/// The preset the sheet edits: a copy of a listed preset (`from`), changed or not.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportDraft {
    pub preset: ExportPreset,
    /// The name of the preset it started from.
    pub from: String,
}

impl ExportDraft {
    /// A copy of `preset`.
    pub fn of(preset: &ExportPreset) -> ExportDraft {
        ExportDraft {
            preset: preset.clone(),
            from: preset.name.clone(),
        }
    }

    pub fn spec(&self) -> &ExportSpec {
        &self.preset.spec
    }

    pub fn kind(&self) -> OutputKind {
        self.preset.kind
    }

    /// Whether the draft differs from the preset it came from.
    pub fn changed(&self, list: &[ExportPreset]) -> bool {
        presets::find(list, &self.from).is_none_or(|p| {
            ExportPreset {
                name: self.from.clone(),
                ..self.preset.clone()
            } != *p
        })
    }

    pub fn set_kind(&mut self, kind: OutputKind) {
        if self.preset.kind.same_kind(kind) {
            return;
        }
        self.preset.kind = kind;
        // An edited image from a raw preset starts as a TIFF, not as the DNG the spec holds.
        let s = &mut self.preset.spec;
        if kind == OutputKind::Edited {
            // An edited image from a raw preset starts as a TIFF, not as the DNG it held.
            if s.format == Format::Dng {
                s.format = Format::Tiff;
            }
            s.linear = false;
        }
        self.preset.suffix = match kind {
            OutputKind::RawNegative => "-negative".into(),
            _ => String::new(),
        };
    }

    /// A raw's file type: a linear TIFF, or a DNG.
    pub fn set_raw_tiff(&mut self, tiff: bool) {
        let s = &mut self.preset.spec;
        s.format = if tiff { Format::Tiff } else { Format::Dng };
        s.linear = tiff;
        s.bits = 16;
    }

    pub fn raw_tiff(&self) -> bool {
        self.spec().linear
    }

    pub fn set_format(&mut self, f: Format) {
        let s = &mut self.preset.spec;
        s.format = f;
        s.bits = s.bits();
    }

    pub fn size_by(&self) -> SizeBy {
        let s = self.spec();
        if s.fit.is_some() {
            SizeBy::Fit
        } else if s.short_edge.is_some() {
            SizeBy::ShortEdge
        } else if s.scale_percent.is_some() {
            SizeBy::Percent
        } else if s.long_edge.is_some() {
            SizeBy::LongEdge
        } else {
            SizeBy::Full
        }
    }

    /// Sets how the size is chosen, with a first value from the current output size of a
    /// `w` x `h` scan, so the picture does not jump in size.
    pub fn set_size_by(&mut self, by: SizeBy, w: usize, h: usize) {
        let (ow, oh) = self.spec().output_size(w.max(1), h.max(1));
        let s = &mut self.preset.spec;
        let long = ow.max(oh) as u32;
        let short = ow.min(oh) as u32;
        let percent = (100.0 * ow as f64 / w.max(1) as f64)
            .round()
            .clamp(1.0, 99.0) as u32;
        s.long_edge = None;
        s.short_edge = None;
        s.scale_percent = None;
        s.fit = None;
        match by {
            SizeBy::Full => {}
            SizeBy::LongEdge => s.long_edge = Some(long),
            SizeBy::ShortEdge => s.short_edge = Some(short),
            SizeBy::Percent => s.scale_percent = Some(if ow == w { 50 } else { percent }),
            SizeBy::Fit => s.fit = Some((ow as u32, oh as u32)),
        }
    }

    /// The number typed for the size: one value, or the width (`second` false) or height of the
    /// box. Zero or text that is not a number is ignored.
    pub fn set_size_value(&mut self, text: &str, second: bool) -> bool {
        let Some(v) = text.trim().parse::<u32>().ok().filter(|v| *v > 0) else {
            return false;
        };
        let by = self.size_by();
        let s = &mut self.preset.spec;
        match by {
            SizeBy::Full => return false,
            SizeBy::LongEdge => s.long_edge = Some(v),
            SizeBy::ShortEdge => s.short_edge = Some(v),
            SizeBy::Percent => s.scale_percent = Some(v.min(99)),
            SizeBy::Fit => {
                let (w, h) = s.fit.unwrap_or((v, v));
                s.fit = Some(if second { (w, v) } else { (v, h) });
            }
        }
        true
    }

    /// The size values as the fields show them: one, or the box's two.
    pub fn size_text(&self) -> (String, String) {
        let s = self.spec();
        let n = |v: Option<u32>| v.map(|v| v.to_string()).unwrap_or_default();
        match self.size_by() {
            SizeBy::Full => (String::new(), String::new()),
            SizeBy::LongEdge => (n(s.long_edge), String::new()),
            SizeBy::ShortEdge => (n(s.short_edge), String::new()),
            SizeBy::Percent => (n(s.scale_percent), String::new()),
            SizeBy::Fit => (n(s.fit.map(|f| f.0)), n(s.fit.map(|f| f.1))),
        }
    }

    /// Sets the quality from typed text; 1 to 100.
    pub fn set_quality(&mut self, text: &str) -> bool {
        let Some(q) = text
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|q| (1..=100).contains(q))
        else {
            return false;
        };
        self.preset.spec.quality = q as u8;
        true
    }

    /// The file name extension of the draft's output.
    pub fn extension(&self) -> &'static str {
        self.kind().extension(self.spec())
    }

    /// What the export of a `w` x `h` scan will be: "2048 x 1365 px, JPEG 8-bit, quality 85".
    pub fn summary(&self, w: usize, h: usize) -> String {
        match self.preset.spec() {
            None => match self.kind() {
                OutputKind::File3F { flexcolor: true } => {
                    format!("{w} x {h} px, FlexColor 3F")
                }
                _ => format!("{w} x {h} px, Flexdrum 3F"),
            },
            Some(spec) if spec.format == Format::Dng => format!("{w} x {h} px, linear DNG"),
            Some(spec) if spec.linear => format!("{w} x {h} px, linear TIFF 16-bit"),
            Some(spec) => {
                let (ow, oh) = spec.output_size(w, h);
                let mut t = format!(
                    "{ow} x {oh} px, {} {}-bit",
                    spec.format.label(),
                    spec.bits()
                );
                if spec.format == Format::Jxl && spec.quality() >= 100 {
                    t.push_str(", lossless");
                } else if spec.format.has_quality() {
                    t.push_str(&format!(", quality {}", spec.quality()));
                }
                t
            }
        }
    }

    /// The result as one sentence, for the sheet's footer: "An edited image: JPEG XL 16-bit,
    /// lossless, 1998 x 3591 px, in ProPhoto, no sharpening."
    pub fn recipe(&self, w: usize, h: usize) -> String {
        let spec = self.preset.spec();
        match (self.kind(), spec) {
            (OutputKind::File3F { flexcolor }, _) => format!(
                "A {} 3F file: {w} x {h} px, {}.",
                if flexcolor { "FlexColor" } else { "Flexdrum" },
                if flexcolor {
                    "FlexColor 4.8 can open it"
                } else {
                    "with all Flexdrum settings"
                }
            ),
            (OutputKind::Raw | OutputKind::RawNegative, Some(spec)) => format!(
                "{}: {w} x {h} px, {}.",
                if self.kind() == OutputKind::Raw {
                    "A raw positive"
                } else {
                    "The raw negative"
                },
                if spec.linear {
                    "linear TIFF 16-bit"
                } else {
                    "linear DNG"
                }
            ),
            (_, Some(spec)) => {
                let (ow, oh) = spec.output_size(w, h);
                let mut t = format!(
                    "An edited image: {} {}-bit",
                    spec.format.label(),
                    spec.bits()
                );
                if spec.format == Format::Jxl && spec.quality() >= 100 {
                    t.push_str(", lossless");
                } else if spec.format.has_quality() {
                    t.push_str(&format!(", quality {}", spec.quality()));
                }
                t.push_str(&format!(", {ow} x {oh} px"));
                let space = if spec.format.srgb_only() {
                    "sRGB"
                } else {
                    self.preset
                        .space
                        .map_or("the Settings color space", |o| o.label())
                };
                t.push_str(&format!(", in {space}"));
                if spec.flat {
                    t.push_str(", flat for grading");
                }
                match spec.sharpening {
                    OutputSharpening::Off => t.push_str(", no sharpening."),
                    s => t.push_str(&format!(", {} sharpening.", s.label().to_lowercase())),
                }
                t
            }
            (_, None) => String::new(),
        }
    }

    /// Why the export of a `w` x `h` scan cannot be written as set, if it cannot.
    pub fn problem(&self, w: usize, h: usize) -> Option<String> {
        let spec = self.preset.spec()?;
        let (ow, oh) = spec.output_size(w, h);
        let max = spec.format.max_side();
        (ow.max(oh) > max).then(|| {
            format!(
                "{} can have at most {max} pixels on a side. Make the size smaller.",
                spec.format.label()
            )
        })
    }

    /// The export settings with the draft applied: what the export writes.
    pub fn settings(&self, base: &ExportSettings) -> ExportSettings {
        base.with_preset(&self.preset)
    }
}

/// A heading in the sheet's preset list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetGroup {
    /// Settings > Output as it is.
    Start,
    Edited,
    /// Both raw kinds: positive and negative.
    Raw,
    File3F,
    /// The user's own presets, whatever their kind.
    User,
}

impl PresetGroup {
    pub const ALL: [PresetGroup; 5] = [
        PresetGroup::Start,
        PresetGroup::Edited,
        PresetGroup::Raw,
        PresetGroup::File3F,
        PresetGroup::User,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PresetGroup::Start => "Start from",
            PresetGroup::Edited => "Edited image",
            PresetGroup::Raw => "Raw",
            PresetGroup::File3F => "3F file",
            PresetGroup::User => "Your presets",
        }
    }

    fn of(p: &ExportPreset, user: &[ExportPreset]) -> PresetGroup {
        if p.name == SETTINGS {
            PresetGroup::Start
        } else if user.iter().any(|u| u.name.eq_ignore_ascii_case(&p.name)) {
            PresetGroup::User
        } else {
            match p.kind {
                OutputKind::Edited => PresetGroup::Edited,
                OutputKind::Raw | OutputKind::RawNegative => PresetGroup::Raw,
                OutputKind::File3F { .. } => PresetGroup::File3F,
            }
        }
    }
}

/// `list` under the sheet's headings, in list order within each; empty headings are left out.
/// `user` is the user's presets, which get a heading of their own.
pub fn grouped(
    list: &[ExportPreset],
    user: &[ExportPreset],
) -> Vec<(PresetGroup, Vec<ExportPreset>)> {
    PresetGroup::ALL
        .into_iter()
        .map(|g| {
            let items: Vec<ExportPreset> = list
                .iter()
                .filter(|p| PresetGroup::of(p, user) == g)
                .cloned()
                .collect();
            (g, items)
        })
        .filter(|(_, items)| !items.is_empty())
        .collect()
}

/// The presets the sheet lists: Settings' own choices first, then the built-ins, then the user's.
pub fn listed(settings: &ExportSettings, user: &[ExportPreset]) -> Vec<ExportPreset> {
    let mut all = vec![ExportPreset::from_settings(SETTINGS, settings)];
    all.extend(ExportPreset::builtins());
    all.extend(user.iter().cloned());
    all
}

/// Why `name` cannot name a new user preset, if it cannot.
pub fn name_problem(name: &str) -> Option<&'static str> {
    let n = name.trim();
    if n.is_empty() {
        Some("Type a name.")
    } else if n.eq_ignore_ascii_case(SETTINGS) || ExportPreset::is_builtin(n) {
        Some("A built-in preset has this name. Type a different name.")
    } else {
        None
    }
}

/// Saves `preset` as `name` among the user's presets, replacing one of the same name.
pub fn save_user(
    user: &mut Vec<ExportPreset>,
    preset: &ExportPreset,
    name: &str,
) -> Result<(), String> {
    if let Some(e) = name_problem(name) {
        return Err(e.into());
    }
    let p = ExportPreset {
        name: name.trim().into(),
        ..preset.clone()
    };
    match user
        .iter_mut()
        .find(|q| q.name.eq_ignore_ascii_case(&p.name))
    {
        Some(q) => *q = p,
        None => user.push(p),
    }
    Ok(())
}

/// Removes the user's preset `name`; false when there is none.
pub fn delete_user(user: &mut Vec<ExportPreset>, name: &str) -> bool {
    let before = user.len();
    user.retain(|p| !p.name.eq_ignore_ascii_case(name));
    user.len() != before
}

#[cfg(test)]
mod tests {
    use super::*;
    use flexdrum_imaging::icc::OutputSpace;

    fn draft(name: &str) -> (Vec<ExportPreset>, ExportDraft) {
        let list = listed(&ExportSettings::default(), &[]);
        let d = ExportDraft::of(presets::find(&list, name).unwrap());
        (list, d)
    }

    #[test]
    fn settings_come_first_and_name_the_kind() {
        let list = listed(&ExportSettings::default(), &[]);
        assert_eq!(list[0].name, SETTINGS);
        assert_eq!(list[0].kind, OutputKind::Edited);
        assert_eq!(list[0].space, Some(OutputSpace::AdobeRgb));
        assert_eq!(list.len(), 1 + ExportPreset::builtins().len());
    }

    #[test]
    fn a_draft_knows_when_it_was_changed() {
        let (list, mut d) = draft("Web JPEG");
        assert!(!d.changed(&list));
        assert!(d.set_quality("70"));
        assert!(d.changed(&list));
        assert!(!d.set_quality("0") && !d.set_quality("101") && !d.set_quality("high"));
        assert_eq!(d.spec().quality, 70);
    }

    #[test]
    fn size_modes_start_from_the_current_size_and_take_typed_values() {
        let (_, mut d) = draft("Web JPEG");
        assert_eq!(d.size_by(), SizeBy::LongEdge);
        // 6000 x 4000 at a 2048 long edge is 2048 x 1365.
        d.set_size_by(SizeBy::ShortEdge, 6000, 4000);
        assert_eq!(d.spec().short_edge, Some(1365));
        assert_eq!(d.spec().long_edge, None);
        d.set_size_by(SizeBy::Fit, 6000, 4000);
        assert_eq!(d.spec().fit, Some((2048, 1365)));
        assert!(d.set_size_value("1080", false));
        assert!(d.set_size_value("1350", true));
        assert_eq!(d.size_text(), ("1080".into(), "1350".into()));
        assert_eq!(
            d.summary(6000, 4000),
            "1080 x 720 px, JPEG 8-bit, quality 85"
        );
        d.set_size_by(SizeBy::Percent, 6000, 4000);
        assert_eq!(d.spec().scale_percent, Some(18));
        assert!(d.set_size_value("250", false));
        assert_eq!(d.spec().scale_percent, Some(99));
        d.set_size_by(SizeBy::Full, 6000, 4000);
        assert_eq!(d.size_by(), SizeBy::Full);
        assert!(!d.set_size_value("100", false));
        // Percent from full size starts at half.
        d.set_size_by(SizeBy::Percent, 6000, 4000);
        assert_eq!(d.spec().scale_percent, Some(50));
    }

    #[test]
    fn kinds_switch_formats_and_suffixes() {
        let (_, mut d) = draft("Raw DNG");
        assert_eq!(d.extension(), "dng");
        d.set_kind(OutputKind::RawNegative);
        assert_eq!(d.preset.suffix, "-negative");
        d.set_raw_tiff(true);
        assert_eq!(d.extension(), "tif");
        assert_eq!(d.summary(100, 80), "100 x 80 px, linear TIFF 16-bit");
        d.set_kind(OutputKind::Raw);
        assert!(d.raw_tiff() && d.preset.spec().unwrap().linear);
        d.set_raw_tiff(false);
        d.set_kind(OutputKind::Edited);
        assert_eq!(d.spec().format, Format::Tiff);
        assert_eq!(d.extension(), "tif");
        d.set_kind(OutputKind::File3F { flexcolor: true });
        assert_eq!(d.extension(), "fff");
        assert_eq!(d.summary(100, 80), "100 x 80 px, FlexColor 3F");
        // A JPEG has 8-bit samples only.
        let (_, mut d) = draft("Print TIFF");
        d.set_format(Format::Jpeg);
        assert_eq!(d.spec().bits, 8);
    }

    #[test]
    fn a_too_large_webp_is_named() {
        let (_, mut d) = draft("Print TIFF");
        d.set_format(Format::WebP);
        assert!(d.problem(20000, 10000).is_some());
        d.set_size_by(SizeBy::LongEdge, 20000, 10000);
        assert!(d.set_size_value("8000", false));
        assert_eq!(d.problem(20000, 10000), None);
    }

    #[test]
    fn user_presets_save_replace_and_delete() {
        let (_, d) = draft("Web JPEG");
        let mut user = Vec::new();
        assert!(save_user(&mut user, &d.preset, " ").is_err());
        assert!(save_user(&mut user, &d.preset, "web jpeg").is_err());
        assert!(save_user(&mut user, &d.preset, "settings").is_err());
        save_user(&mut user, &d.preset, " Instagram ").unwrap();
        let mut q = d.preset.clone();
        q.spec.quality = 60;
        save_user(&mut user, &q, "instagram").unwrap();
        assert_eq!(user.len(), 1);
        assert_eq!(
            (user[0].name.as_str(), user[0].spec.quality),
            ("instagram", 60)
        );
        assert!(delete_user(&mut user, "INSTAGRAM"));
        assert!(!delete_user(&mut user, "Instagram"));
    }

    #[test]
    fn presets_group_by_kind_with_the_users_last() {
        let mine = ExportPreset {
            name: "Small web".into(),
            ..ExportPreset::builtins()[0].clone()
        };
        let list = listed(&ExportSettings::default(), std::slice::from_ref(&mine));
        let groups = grouped(&list, std::slice::from_ref(&mine));
        let names = |g: PresetGroup| -> Vec<String> {
            groups
                .iter()
                .find(|(h, _)| *h == g)
                .map(|(_, v)| v.iter().map(|p| p.name.clone()).collect())
                .unwrap_or_default()
        };
        let heads: Vec<PresetGroup> = groups.iter().map(|(g, _)| *g).collect();
        assert_eq!(heads, PresetGroup::ALL.to_vec());
        assert_eq!(names(PresetGroup::Start), [SETTINGS]);
        assert_eq!(
            names(PresetGroup::Raw),
            ["Raw DNG", "Raw negative DNG", "Raw negative TIFF"]
        );
        assert_eq!(names(PresetGroup::File3F), ["3F", "FlexColor 3F"]);
        assert_eq!(names(PresetGroup::User), ["Small web"]);
        assert!(!names(PresetGroup::Edited).contains(&"Small web".to_string()));
        // No user presets: no empty heading.
        let groups = grouped(&listed(&ExportSettings::default(), &[]), &[]);
        assert!(groups.iter().all(|(g, _)| *g != PresetGroup::User));
    }

    #[test]
    fn the_recipe_reads_as_a_sentence() {
        let (_, d) = draft("Archive JPEG XL");
        assert_eq!(
            d.recipe(1998, 3591),
            "An edited image: JPEG XL 16-bit, lossless, 1998 x 3591 px, in ProPhoto, \
             no sharpening."
        );
        let (_, d) = draft("Web JPEG");
        assert!(d.recipe(1998, 3591).ends_with(", in sRGB, low sharpening."));
        let (_, d) = draft("Raw negative TIFF");
        assert_eq!(
            d.recipe(1998, 3591),
            "The raw negative: 1998 x 3591 px, linear TIFF 16-bit."
        );
        let (_, d) = draft("FlexColor 3F");
        assert!(
            d.recipe(10, 20)
                .starts_with("A FlexColor 3F file: 10 x 20 px")
        );
    }
}
