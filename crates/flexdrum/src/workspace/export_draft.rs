//! The export sheet's rules, without GPUI: the preset being edited (the draft), how its size is
//! set, and the user's preset list. The sheet (`export_sheet.rs`) only draws these and calls them.

use std::path::Path;

use flexdrum_imaging::export::{ExportSpec, Format};
use flexdrum_library::presets::{self, ExportPreset, OutputKind};
use flexdrum_library::settings::ExportSettings;

use crate::t;

/// The first preset in the list: the export choices in Settings > Export as they are.
pub const SETTINGS: &str = "Settings";

/// The settings of the last export that used no saved preset as it is. Not a preset: it is
/// kept on its own in the app settings, listed under "Start from", and cannot be deleted.
pub const LAST_USED: &str = "Last used";

/// A preset's name as shown: the Settings and Last used entries are named in the app's
/// language; other names are the presets' own (they are also the presets' ids).
pub fn shown_name(name: &str) -> String {
    if name == SETTINGS {
        t!("export-preset-settings")
    } else if name == LAST_USED {
        t!("export-preset-last-used")
    } else {
        name.to_string()
    }
}

/// The file name `d` writes for a document named `stem`: its suffix and extension added.
pub fn file_name(stem: &str, d: &ExportDraft) -> String {
    format!("{stem}{}.{}", d.preset.suffix, d.extension())
}

/// A folder as the sheet shows it: the home folder as `~`.
pub fn short_dir(dir: &Path, home: Option<&Path>) -> String {
    // Components drop a trailing separator ("Flexdrum/" when the name has no folder).
    let dir: std::path::PathBuf = dir.components().collect();
    let dir = dir.as_path();
    match home.and_then(|h| dir.strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
        None => dir.display().to_string(),
    }
}

/// What the sheet keeps after an export of `d`: the name to open on next time
/// (`export_last`), and the last used settings, when they are not a listed preset as it is.
/// An unchanged preset needs no copy: the sheet opens on it, and the old copy goes.
pub fn remember(d: &ExportDraft, list: &[ExportPreset]) -> (String, Option<ExportPreset>) {
    if d.changed(list) {
        let last = ExportPreset {
            name: LAST_USED.into(),
            ..d.preset.clone()
        };
        (LAST_USED.into(), Some(last))
    } else if d.from == LAST_USED {
        (LAST_USED.into(), presets::find(list, LAST_USED).cloned())
    } else {
        (d.from.clone(), None)
    }
}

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

    pub fn label(self) -> String {
        match self {
            SizeBy::Full => t!("export-size-full"),
            SizeBy::LongEdge => t!("export-size-long"),
            SizeBy::ShortEdge => t!("export-size-short"),
            SizeBy::Percent => t!("export-size-percent"),
            SizeBy::Fit => t!("export-size-fit"),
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

    pub fn tooltip(self) -> String {
        match self {
            SizeBy::Full => t!("export-size-full-tip"),
            SizeBy::LongEdge => t!("export-size-long-tip"),
            SizeBy::ShortEdge => t!("export-size-short-tip"),
            SizeBy::Percent => t!("export-size-percent-tip"),
            SizeBy::Fit => t!("export-size-fit-tip"),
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
                    t!("export-summary-flexcolor", width = w, height = h)
                }
                _ => t!("export-summary-flexdrum", width = w, height = h),
            },
            Some(spec) if spec.format == Format::Dng => {
                t!("export-summary-dng", width = w, height = h)
            }
            Some(spec) if spec.linear => t!("export-summary-linear-tiff", width = w, height = h),
            Some(spec) => {
                let (ow, oh) = spec.output_size(w, h);
                let (format, bits) = (spec.format.label(), spec.bits());
                if spec.format == Format::Jxl && spec.quality() >= 100 {
                    t!(
                        "export-summary-lossless",
                        width = ow,
                        height = oh,
                        format = format,
                        bits = bits
                    )
                } else if spec.format.has_quality() {
                    t!(
                        "export-summary-quality",
                        width = ow,
                        height = oh,
                        format = format,
                        bits = bits,
                        quality = spec.quality()
                    )
                } else {
                    t!(
                        "export-summary",
                        width = ow,
                        height = oh,
                        format = format,
                        bits = bits
                    )
                }
            }
        }
    }

    /// About how many bytes the export of a `w` x `h` scan takes without compression: its
    /// pixels as RGB. Headers, profiles and a DNG's preview add a little; compression or a gray
    /// scan takes much off, so the sheet calls it "about" and "without compression". `None` for lossy formats, whose size
    /// depends on the picture, and for a 3F, which keeps the scan's own channels.
    pub fn size_uncompressed(&self, w: usize, h: usize) -> Option<u64> {
        let spec = self.preset.spec()?;
        if spec.format.has_quality() && !(spec.format == Format::Jxl && spec.quality() >= 100) {
            return None;
        }
        let (ow, oh) = spec.output_size(w, h);
        Some(ow as u64 * oh as u64 * 3 * u64::from(spec.bits() / 8))
    }

    /// Why the export of a `w` x `h` scan cannot be written as set, if it cannot.
    pub fn problem(&self, w: usize, h: usize) -> Option<String> {
        let spec = self.preset.spec()?;
        let (ow, oh) = spec.output_size(w, h);
        let max = spec.format.max_side();
        (ow.max(oh) > max).then(|| t!("export-too-large", format = spec.format.label(), max = max))
    }

    /// The export settings with the draft applied: what the export writes.
    pub fn settings(&self, base: &ExportSettings) -> ExportSettings {
        base.with_preset(&self.preset)
    }
}

/// The presets one export writes, in list order: one, or several at once. One of them is the
/// current one, whose settings the sheet shows; each keeps its own changes.
#[derive(Clone, Debug, PartialEq)]
pub struct Picks {
    drafts: Vec<ExportDraft>,
    at: usize,
}

/// Whether `kind` can be exported together with others: a 3F is saved, not exported.
pub fn combines(kind: OutputKind) -> bool {
    !matches!(kind, OutputKind::File3F { .. })
}

impl Picks {
    pub fn one(d: ExportDraft) -> Picks {
        Picks {
            drafts: vec![d],
            at: 0,
        }
    }

    /// The preset named `last` as the current one, with the presets named `also` ticked too.
    /// Names that are gone, and presets that cannot be combined, are left out; when none is
    /// left, the first in the list.
    pub fn restore(last: &str, also: &[String], list: &[ExportPreset]) -> Picks {
        let last = std::iter::once(last)
            .chain(also.iter().map(String::as_str))
            .find_map(|n| presets::find(list, n))
            .unwrap_or(&list[0]);
        let mut picks = Picks::one(ExportDraft::of(last));
        if combines(last.kind) {
            for p in also.iter().filter_map(|n| presets::find(list, n)) {
                if combines(p.kind) && !picks.has(&p.name) {
                    picks.add(p, list);
                }
            }
            picks.at = picks.position(&last.name).unwrap_or(0);
        }
        picks
    }

    pub fn current(&self) -> &ExportDraft {
        &self.drafts[self.at]
    }

    pub fn current_mut(&mut self) -> &mut ExportDraft {
        &mut self.drafts[self.at]
    }

    pub fn drafts(&self) -> &[ExportDraft] {
        &self.drafts
    }

    /// More than one preset is ticked.
    pub fn several(&self) -> bool {
        self.drafts.len() > 1
    }

    fn position(&self, name: &str) -> Option<usize> {
        self.drafts
            .iter()
            .position(|d| d.from.eq_ignore_ascii_case(name))
    }

    pub fn has(&self, name: &str) -> bool {
        self.position(name).is_some()
    }

    /// The draft that started from the preset `name`, when it is ticked.
    pub fn get(&self, name: &str) -> Option<&ExportDraft> {
        self.position(name).map(|k| &self.drafts[k])
    }

    /// Whether the row of `p` has a checkbox: not for a 3F, unless its draft is no 3F now.
    pub fn can_tick(&self, p: &ExportPreset) -> bool {
        combines(self.get(&p.name).map_or(p.kind, ExportDraft::kind))
    }

    /// Adds a copy of `p` in list order and makes it the current one.
    fn add(&mut self, p: &ExportPreset, list: &[ExportPreset]) {
        let rank = |name: &str| list.iter().position(|q| q.name.eq_ignore_ascii_case(name));
        self.at = self
            .drafts
            .iter()
            .position(|d| rank(&d.from) > rank(&p.name))
            .unwrap_or(self.drafts.len());
        self.drafts.insert(self.at, ExportDraft::of(p));
    }

    /// A click on the row of `p`. With one preset ticked, `p` replaces it. With several, `p`
    /// becomes the current one with its changes kept, ticked now if it was not. A 3F always
    /// goes alone.
    pub fn show(&mut self, p: &ExportPreset, list: &[ExportPreset]) {
        if let Some(k) = self.position(&p.name).filter(|_| self.several()) {
            self.at = k;
        } else if !self.several() || !combines(p.kind) {
            *self = Picks::one(ExportDraft::of(p));
        } else {
            self.add(p, list);
        }
    }

    /// A click on the checkbox of `p`. The last tick stays: an export writes something.
    pub fn toggle(&mut self, p: &ExportPreset, list: &[ExportPreset]) {
        match self.position(&p.name) {
            Some(k) => self.remove(k),
            None if combines(p.kind) && combines(self.current().kind()) => self.add(p, list),
            None => *self = Picks::one(ExportDraft::of(p)),
        }
    }

    fn remove(&mut self, k: usize) {
        if self.several() {
            self.drafts.remove(k);
            if self.at > k || self.at == self.drafts.len() {
                self.at -= 1;
            }
        }
    }

    /// Puts the current draft back to `p`, the preset it came from (alone, when that is a 3F).
    pub fn revert(&mut self, p: &ExportPreset) {
        if !combines(p.kind) {
            *self = Picks::one(ExportDraft::of(p));
            return;
        }
        *self.current_mut() = ExportDraft::of(p);
    }

    /// The current draft was saved as `p`: it is that preset now, and a second tick of the same
    /// name goes.
    pub fn saved(&mut self, p: &ExportPreset) {
        self.revert(p);
        if let Some(k) = (0..self.drafts.len())
            .find(|&k| k != self.at && self.drafts[k].from.eq_ignore_ascii_case(&p.name))
        {
            self.remove(k);
        }
    }

    /// The current draft's preset was deleted: its tick goes, or `fallback` takes its place.
    pub fn deleted(&mut self, fallback: &ExportPreset) {
        if self.several() {
            self.remove(self.at);
        } else {
            *self = Picks::one(ExportDraft::of(fallback));
        }
    }

    /// What each ticked preset writes, with file name suffixes that keep the files apart.
    pub fn to_write(&self) -> Vec<ExportPreset> {
        distinct(self.drafts.iter().map(|d| d.preset.clone()).collect())
    }

    /// The names to tick again next time beside the current preset. A changed preset is left
    /// out, because only the current one's changes are kept ("Last used").
    pub fn also(&self, list: &[ExportPreset]) -> Vec<String> {
        let replaced = self.current().changed(list);
        self.drafts
            .iter()
            .enumerate()
            .filter(|(k, d)| {
                *k != self.at && !d.changed(list) && !(replaced && d.from == LAST_USED)
            })
            .map(|(_, d)| d.from.clone())
            .collect()
    }

    /// What the sheet keeps after an export: see [`remember`]. The "Last used" copy also stays
    /// while it is ticked.
    pub fn remember(&self, list: &[ExportPreset]) -> (String, Option<ExportPreset>) {
        let (last, kept) = remember(self.current(), list);
        let ticked = || {
            self.has(LAST_USED)
                .then(|| presets::find(list, LAST_USED).cloned())
                .flatten()
        };
        (last, kept.or_else(ticked))
    }
}

/// `presets` with file name suffixes that keep their files apart in one folder.
pub fn distinct(mut all: Vec<ExportPreset>) -> Vec<ExportPreset> {
    let suffixes = presets::distinct_suffixes(&all);
    for (p, s) in all.iter_mut().zip(suffixes) {
        p.suffix = s;
    }
    all
}

/// A heading in the sheet's preset list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetGroup {
    /// Settings > Export as it is.
    Start,
    Edited,
    /// Both raw kinds: positive and negative.
    Raw,
    File3F,
    /// The user's own presets, whatever their kind.
    User,
}

impl PresetGroup {
    /// In list order: the user's own first, where they are quickest to reach.
    pub const ALL: [PresetGroup; 5] = [
        PresetGroup::User,
        PresetGroup::Start,
        PresetGroup::Edited,
        PresetGroup::Raw,
        PresetGroup::File3F,
    ];

    pub fn label(self) -> String {
        match self {
            PresetGroup::Start => t!("export-group-start"),
            PresetGroup::Edited => t!("export-group-edited"),
            PresetGroup::Raw => t!("export-group-raw"),
            PresetGroup::File3F => t!("export-group-3f"),
            PresetGroup::User => t!("export-group-user"),
        }
    }

    fn of(p: &ExportPreset, user: &[ExportPreset]) -> PresetGroup {
        if p.name == SETTINGS || p.name == LAST_USED {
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

/// The presets the sheet lists: the last used settings (when kept) and Settings' own choices
/// first, then the built-ins, then the user's.
pub fn listed(
    settings: &ExportSettings,
    user: &[ExportPreset],
    last: Option<&ExportPreset>,
) -> Vec<ExportPreset> {
    let mut all: Vec<ExportPreset> = last
        .map(|l| ExportPreset {
            name: LAST_USED.into(),
            ..l.clone()
        })
        .into_iter()
        .collect();
    all.push(ExportPreset::from_settings(SETTINGS, settings));
    all.extend(ExportPreset::builtins());
    all.extend(user.iter().cloned());
    all
}

/// Why `name` cannot name a new user preset, if it cannot.
pub fn name_problem(name: &str) -> Option<String> {
    let n = name.trim();
    if n.is_empty() {
        Some(t!("export-name-empty"))
    } else if n.eq_ignore_ascii_case(SETTINGS)
        || n.eq_ignore_ascii_case(LAST_USED)
        || ExportPreset::is_builtin(n)
    {
        Some(t!("export-name-builtin"))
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
        return Err(e);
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
        let list = listed(&ExportSettings::default(), &[], None);
        let d = ExportDraft::of(presets::find(&list, name).unwrap());
        (list, d)
    }

    #[test]
    fn lossless_outputs_have_a_size_uncompressed_and_lossy_ones_none() {
        let (_, mut d) = draft(SETTINGS);
        d.set_kind(OutputKind::Edited);
        d.set_format(Format::Tiff);
        d.preset.spec.bits = 16;
        d.set_size_by(SizeBy::Full, 3000, 2000);
        assert_eq!(d.size_uncompressed(3000, 2000), Some(3000 * 2000 * 3 * 2));
        d.set_format(Format::Jpeg);
        assert_eq!(d.size_uncompressed(3000, 2000), None);
        d.set_kind(OutputKind::File3F { flexcolor: false });
        assert_eq!(d.size_uncompressed(3000, 2000), None);
    }

    #[test]
    fn folders_under_home_start_with_a_tilde() {
        let home = Path::new("/home/a");
        assert_eq!(short_dir(home, Some(home)), "~");
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(
            short_dir(&home.join("Scans"), Some(home)),
            format!("~{sep}Scans")
        );
        // Outside home the path shows as it is, with the platform's separators.
        let other = Path::new("/mnt/x");
        let shown: std::path::PathBuf = other.components().collect();
        assert_eq!(short_dir(other, Some(home)), shown.display().to_string());
    }

    #[test]
    fn settings_come_first_and_name_the_kind() {
        let list = listed(&ExportSettings::default(), &[], None);
        assert_eq!(list[0].name, SETTINGS);
        assert_eq!(list[0].kind, OutputKind::Edited);
        assert_eq!(list[0].space, Some(OutputSpace::AdobeRgb));
        assert_eq!(list.len(), 1 + ExportPreset::builtins().len());
    }

    fn preset(list: &[ExportPreset], name: &str) -> ExportPreset {
        presets::find(list, name).unwrap().clone()
    }

    fn names(p: &Picks) -> Vec<&str> {
        p.drafts().iter().map(|d| d.from.as_str()).collect()
    }

    #[test]
    fn one_tick_moves_with_a_click_and_a_checkbox_adds_more() {
        let (list, d) = draft("Web JPEG");
        let mut p = Picks::one(d);
        p.show(&preset(&list, "Print TIFF"), &list);
        assert_eq!(names(&p), ["Print TIFF"]);
        p.toggle(&preset(&list, "Web JPEG"), &list);
        // List order, and the new one is current.
        assert_eq!(names(&p), ["Web JPEG", "Print TIFF"]);
        assert_eq!(p.current().from, "Web JPEG");
        // Each keeps its own changes while the other shows.
        p.current_mut().set_quality("60");
        p.show(&preset(&list, "Print TIFF"), &list);
        assert_eq!(p.current().from, "Print TIFF");
        p.show(&preset(&list, "Web JPEG"), &list);
        assert_eq!(p.current().spec().quality, 60);
        p.toggle(&preset(&list, "Web JPEG"), &list);
        assert_eq!(names(&p), ["Print TIFF"]);
        // The last tick stays.
        p.toggle(&preset(&list, "Print TIFF"), &list);
        assert_eq!(names(&p), ["Print TIFF"]);
    }

    #[test]
    fn a_3f_goes_alone() {
        let (list, d) = draft("Web JPEG");
        let mut p = Picks::one(d);
        p.toggle(&preset(&list, "Print TIFF"), &list);
        p.show(&preset(&list, "3F"), &list);
        assert_eq!(names(&p), ["3F"]);
        p.toggle(&preset(&list, "Web JPEG"), &list);
        assert_eq!(names(&p), ["Web JPEG"]);
        // A 3F preset changed to another kind is like any other, until it is put back.
        p.show(&preset(&list, "3F"), &list);
        assert!(!p.can_tick(&preset(&list, "3F")));
        p.current_mut().set_kind(OutputKind::Edited);
        p.toggle(&preset(&list, "Web JPEG"), &list);
        assert!(p.can_tick(&preset(&list, "3F")));
        p.show(&preset(&list, "3F"), &list);
        assert_eq!(names(&p), ["Web JPEG", "3F"]);
        p.revert(&preset(&list, "3F"));
        assert_eq!(names(&p), ["3F"]);
    }

    #[test]
    fn the_ticks_come_back_next_time_without_what_was_not_kept() {
        let list = listed(
            &ExportSettings::default(),
            &[],
            Some(&ExportPreset::default()),
        );
        let also: Vec<String> = ["Web JPEG", "Gone", "3F", LAST_USED]
            .map(String::from)
            .into();
        let mut p = Picks::restore("Print TIFF", &also, &list);
        assert_eq!(names(&p), [LAST_USED, "Web JPEG", "Print TIFF"]);
        assert_eq!(p.current().from, "Print TIFF");
        assert_eq!(p.also(&list), [LAST_USED, "Web JPEG"]);
        // A deleted last preset leaves the other ticks.
        let q = Picks::restore("Gone", &also, &list);
        assert_eq!(names(&q), [LAST_USED, "Web JPEG"]);
        // Last used is ticked, so its copy stays.
        let (last, kept) = p.remember(&list);
        assert_eq!((last.as_str(), kept.is_some()), ("Print TIFF", true));
        // A changed current preset becomes the new Last used, in place of the ticked one.
        p.current_mut().preset.spec.bits = 8;
        assert_eq!(p.also(&list), ["Web JPEG"]);
        let (last, kept) = p.remember(&list);
        assert_eq!((last.as_str(), kept.unwrap().spec.bits), (LAST_USED, 8));
    }

    #[test]
    fn saving_and_deleting_keep_one_tick_for_each_preset() {
        let mut list = listed(&ExportSettings::default(), &[], None);
        let own = ExportPreset {
            name: "Small web".into(),
            ..preset(&list, "Web JPEG")
        };
        list.push(own.clone());
        let mut p = Picks::one(ExportDraft::of(&own));
        p.toggle(&preset(&list, "Web JPEG"), &list);
        // Web JPEG saved over Small web, which is ticked too.
        p.saved(&own);
        assert_eq!(names(&p), ["Small web"]);
        p.toggle(&preset(&list, "Print TIFF"), &list);
        p.show(&own, &list);
        p.deleted(&list[0]);
        assert_eq!(names(&p), ["Print TIFF"]);
        p.deleted(&list[0]);
        assert_eq!(names(&p), [SETTINGS]);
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
        assert!(save_user(&mut user, &d.preset, "LAST USED").is_err());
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
    fn presets_group_by_kind_with_the_users_first() {
        let mine = ExportPreset {
            name: "Small web".into(),
            ..ExportPreset::builtins()[0].clone()
        };
        let list = listed(
            &ExportSettings::default(),
            std::slice::from_ref(&mine),
            None,
        );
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
        assert_eq!(heads[0], PresetGroup::User);
        assert_eq!(names(PresetGroup::Start), [SETTINGS]);
        assert_eq!(
            names(PresetGroup::Raw),
            ["Raw DNG", "Raw negative DNG", "Raw negative TIFF"]
        );
        assert_eq!(names(PresetGroup::File3F), ["3F", "FlexColor 3F"]);
        assert_eq!(names(PresetGroup::User), ["Small web"]);
        assert!(!names(PresetGroup::Edited).contains(&"Small web".to_string()));
        // No user presets: no empty heading.
        let groups = grouped(&listed(&ExportSettings::default(), &[], None), &[]);
        assert!(groups.iter().all(|(g, _)| *g != PresetGroup::User));
    }

    #[test]
    fn a_changed_export_is_kept_as_last_used_and_an_unchanged_one_is_not() {
        let settings = ExportSettings::default();
        // Web JPEG as it is: the sheet opens on Web JPEG, and keeps no copy.
        let (list, mut d) = draft("Web JPEG");
        assert_eq!(remember(&d, &list), ("Web JPEG".to_string(), None));
        // Changed: the sheet keeps the settings as Last used and opens on them.
        assert!(d.set_quality("70"));
        let (name, last) = remember(&d, &list);
        assert_eq!(name, LAST_USED);
        let last = last.unwrap();
        assert_eq!((last.name.as_str(), last.spec.quality), (LAST_USED, 70));
        // Next time it is listed first, under Start from, and opens unchanged.
        let list = listed(&settings, &[], Some(&last));
        assert_eq!(list[0].name, LAST_USED);
        assert_eq!(list[1].name, SETTINGS);
        let groups = grouped(&list, &[]);
        let start = groups.iter().find(|(g, _)| *g == PresetGroup::Start);
        let start: Vec<&str> = start.unwrap().1.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(start, [LAST_USED, SETTINGS]);
        let mut d = ExportDraft::of(presets::find(&list, LAST_USED).unwrap());
        assert!(!d.changed(&list));
        assert_eq!(d.spec().quality, 70);
        // Exported again as it is: still Last used.
        assert_eq!(remember(&d, &list), (LAST_USED.to_string(), Some(last)));
        // Changed again: the new settings replace the old.
        assert!(d.set_quality("60"));
        assert_eq!(remember(&d, &list).1.unwrap().spec.quality, 60);
        // A preset as it is again: the copy goes.
        let d = ExportDraft::of(presets::find(&list, "Web JPEG").unwrap());
        assert_eq!(remember(&d, &list), ("Web JPEG".to_string(), None));
    }
}
