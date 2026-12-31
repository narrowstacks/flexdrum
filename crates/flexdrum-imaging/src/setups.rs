//! Setups: named settings to start new previews from or to apply to pictures (FlexColor's
//! "setups", `TSetupWindow` and `CSetupHandler`).
//!
//! - A **full** setup is a whole setting. Applying it pastes its groups of adjustments
//!   ([`crate::paste`]), as a selective paste of a copied picture would.
//! - A **tool** setup holds the keys of one tool (sharpening, a curve, slider values). Applying it
//!   overlays only those keys, so tool setups stack.
//!
//! Flexdrum's own setups are built in ([`builtins`]); the user's, made from pictures or imported,
//! live in [`USER_FILE`] in the config folder ([`SetupStore`]). FlexColor's setups are never
//! shipped: [`flexcolor_dirs`] finds them in the user's own FlexColor install, and
//! [`read_path`] reads any folder or file of them (Mac `.xml`, Windows `.xml_2`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::develop::{self, EngineKind, Film, ModernSharpening, NoiseReduction};
use crate::knobs::{KnobId, knob};
use crate::paste::{self, PasteGroup, PasteGroups};
use crate::settings::{
    CurvePoint, Extra, FromPlist, Gradation, ImageCorrection, ImageSetting, ToPlist,
};
use crate::stocks::{self, Stock};
use crate::tone;
use crate::workflow;

/// File name of the user's setups in the config folder.
pub const USER_FILE: &str = "setups.json";

/// Points FlexColor setup discovery at one folder instead of the install's (tests, the UI
/// harness).
pub const FLEXCOLOR_ENV: &str = "FLEXDRUM_FLEXCOLOR_SETTINGS";

/// The groups an exported full setup carries, kept next to FlexColor's keys (which FlexColor
/// ignores) so a re-import pastes the same groups.
const GROUPS_KEY: &str = "FlexdrumSetupGroups";

/// FlexColor's tool presets order themselves by this key; Flexdrum sorts by name.
const SORT_KEY: &str = "SortKey";

/// Deepest folder level a setup import walks.
const MAX_DEPTH: usize = 6;

/// Where a setup came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Origin {
    /// Flexdrum's own, built in: cannot be renamed or deleted.
    BuiltIn,
    /// Saved from a picture.
    Mine,
    /// Read from FlexColor setup files.
    FlexColor,
}

/// How a setup applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SetupKind {
    /// A whole setting: its groups are pasted (keys it lacks are cleared in those groups).
    Full,
    /// The keys of one tool: only those are overlaid.
    Tool,
}

/// A named setting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Setup {
    /// Stable for the setup's life: `flexdrum/...` built in, `mine/<n>`, `flexcolor/<folder>/<name>`.
    pub id: String,
    pub name: String,
    /// Where it is listed, `/` between levels ("Standard/Sharpness"); empty for the user's own.
    #[serde(default)]
    pub folder: String,
    pub origin: Origin,
    pub kind: SetupKind,
    /// What a full setup pastes.
    #[serde(with = "groups_serde")]
    pub groups: PasteGroups,
    #[serde(with = "setting_xml")]
    pub setting: ImageSetting,
}

impl Setup {
    /// `onto` with this setup applied.
    pub fn apply(&self, onto: &ImageSetting) -> ImageSetting {
        self.apply_groups(onto, self.groups)
    }

    /// `base`, a new picture's starting setting, with this setup applied without its film type
    /// and conversion: those stay as the user picked them for the scan. A setup made on the same
    /// Print or Flat engine still gives its adjustments; the film base and density ranges stay
    /// the picture's own. One made on the FlexColor engine gives Print and Flat its contrast,
    /// saturation, sharpening and curves, as a tool setup does.
    pub fn apply_as_default(&self, base: &ImageSetting) -> ImageSetting {
        let mut s = self.apply_groups(base, self.groups.with(PasteGroup::Engine, false));
        if self.kind == SetupKind::Full && self.groups.contains(PasteGroup::Engine) {
            if develop::engine(&self.setting) != EngineKind::Classic {
                develop::copy_modern_adjustments(&self.setting, &mut s);
            } else if develop::engine(base) != EngineKind::Classic {
                for_modern(&self.setting.correction, base, &mut s);
            }
        }
        s
    }

    /// The conversion a full setup sets with its film type; None for a setup that sets none.
    pub fn engine(&self) -> Option<EngineKind> {
        (self.kind == SetupKind::Full && self.groups.contains(PasteGroup::Engine))
            .then(|| develop::engine(&self.setting))
    }

    fn apply_groups(&self, onto: &ImageSetting, groups: PasteGroups) -> ImageSetting {
        match self.kind {
            SetupKind::Full => paste::paste_groups(&self.setting, onto, groups),
            SetupKind::Tool => {
                let mut s = onto.clone();
                if s.correction.merge(&self.setting.correction).is_err() {
                    return onto.clone();
                }
                for (k, v) in &self.setting.extra {
                    s.extra.insert(k.clone(), v.clone());
                }
                if develop::engine(onto) != EngineKind::Classic {
                    for_modern(&self.setting.correction, onto, &mut s);
                }
                s
            }
        }
    }

    /// The parts of this setup that change nothing on `onto`'s engine. A tool setup holds
    /// FlexColor's keys: on the Print and Flat engines its contrast, sharpening and color noise
    /// filter become theirs, and the rest only the FlexColor engine reads. A full setup sets its own engine,
    /// so all of it applies.
    pub fn ignored_parts(&self, onto: &ImageSetting) -> Vec<SummaryPart> {
        let engine = develop::engine(onto);
        if self.kind == SetupKind::Full || engine == EngineKind::Classic {
            return Vec::new();
        }
        self.summary_parts()
            .into_iter()
            .filter(|p| match p {
                // A slider set to 0 resets it: nothing to do where the slider does not exist.
                SummaryPart::Slider(_, 0) => false,
                SummaryPart::Slider(Slider::Contrast, _) => engine != EngineKind::Print,
                SummaryPart::Slider(Slider::Saturation, _) => false,
                SummaryPart::Slider(..) | SummaryPart::Levels | SummaryPart::ColorCorrection => {
                    true
                }
                _ => false,
            })
            .collect()
    }

    /// The film a full setup is for; None for a tool setup, which suits any.
    pub fn film(&self) -> Option<Film> {
        (self.kind == SetupKind::Full).then(|| develop::film(&self.setting))
    }

    pub fn is_built_in(&self) -> bool {
        self.origin == Origin::BuiltIn
    }

    /// Whether every word of `query` is in the name or the folder, any letter case.
    pub fn matches(&self, query: &str) -> bool {
        let hay = format!("{} {}", self.folder, self.name).to_lowercase();
        query
            .split_whitespace()
            .all(|w| hay.contains(&w.to_lowercase()))
    }

    /// What applying the setup sets, part by part. The app words each part in the UI language;
    /// [`Setup::summary`] is the English.
    pub fn summary_parts(&self) -> Vec<SummaryPart> {
        let c = &self.setting.correction;
        let mut parts = Vec::new();
        if let Some(f) = self.film() {
            parts.push(SummaryPart::Film(f));
            if self.setting.extra.contains_key(develop::ENGINE_KEY) {
                parts.push(SummaryPart::Engine(develop::engine(&self.setting)));
            } else if self.groups.contains(PasteGroup::Engine) {
                parts.push(SummaryPart::Engine(develop::EngineKind::Classic));
            }
        }
        for (slider, v) in [
            (Slider::Brightness, c.brightness),
            (Slider::Contrast, c.contrast),
            (Slider::Saturation, c.saturation),
        ] {
            // A tool setup that sets a slider to 0 resets it, which is worth saying.
            match v {
                Some(0) if self.kind == SetupKind::Tool => {
                    parts.push(SummaryPart::Slider(slider, 0));
                }
                Some(v) if v != 0 => parts.push(SummaryPart::Slider(slider, v)),
                _ => {}
            }
        }
        if c.highlight.is_some()
            || c.shadow.is_some()
            || self.setting.extra.contains_key(develop::LEVELS_KEY)
        {
            parts.push(SummaryPart::Levels);
        }
        if let Some(g) = &c.gradations {
            let curved = g
                .iter()
                .any(|g| g.points.iter().any(|p| p.x != p.y) || g.points.len() > 2);
            parts.push(SummaryPart::Curves { curved });
        }
        if c.color_corr
            .as_ref()
            .is_some_and(|v| v.iter().any(|x| *x != 0))
        {
            parts.push(SummaryPart::ColorCorrection);
        }
        match (c.apply_usm, c.usm_amount) {
            (Some(false), _) | (_, Some(0)) => parts.push(SummaryPart::NoSharpening),
            (_, Some(amount)) => parts.push(SummaryPart::Sharpening {
                amount,
                radius_px: c.usm_radius.unwrap_or(10) as f32 / 10.0,
            }),
            _ => {}
        }
        if c.apply_color_noise == Some(true) {
            parts.push(SummaryPart::ColorNoise);
        }
        if let Some(m) = develop::modern_sharpening(&self.setting).filter(|m| m.amount > 0.0) {
            parts.push(SummaryPart::ModernSharpening {
                amount: m.amount,
                radius_um: m.radius_um,
            });
        }
        if let Some(n) = develop::noise_reduction(&self.setting).filter(NoiseReduction::active) {
            parts.push(SummaryPart::NoiseReduction {
                grain: n.grain,
                color: n.color,
            });
        }
        if let Some(l) = develop::creative_lut(&self.setting).filter(|l| l.amount > 0.0) {
            parts.push(SummaryPart::Lut {
                amount: l.amount * 100.0,
            });
        }
        parts
    }

    /// What applying the setup sets, in an English line, for logs and `flexctl`.
    pub fn summary(&self) -> String {
        let parts = self.summary_parts();
        if parts.is_empty() {
            return "Changes nothing".into();
        }
        let mut s = parts
            .iter()
            .map(SummaryPart::english)
            .collect::<Vec<_>>()
            .join(", ");
        if let Some(first) = s.get(..1) {
            s = first.to_uppercase() + &s[1..];
        }
        s
    }

    /// The setup as a FlexColor setup file: `{ImageSetting: ...}` for a full setup (with the
    /// groups it pastes in a Flexdrum key FlexColor ignores), the bare keys for a tool setup.
    pub fn to_file(&self) -> crate::Result<Vec<u8>> {
        let value = match self.kind {
            SetupKind::Full => {
                let mut s = self.setting.clone();
                s.name = Some(self.name.clone());
                s.extra.insert(GROUPS_KEY.into(), groups_value(self.groups));
                let mut d = plist::Dictionary::new();
                d.insert("ImageSetting".into(), s.to_plist());
                plist::Value::Dictionary(d)
            }
            SetupKind::Tool => self.setting.correction.to_plist(),
        };
        let mut out = Vec::new();
        value.to_writer_xml(&mut out)?;
        Ok(out)
    }

    /// A file name for [`Setup::to_file`]: the name without path separators, `.xml`.
    pub fn file_name(&self) -> String {
        let clean: String = self
            .name
            .chars()
            .map(|c| {
                if matches!(c, '/' | '\\' | ':') {
                    '-'
                } else {
                    c
                }
            })
            .collect();
        format!("{}.xml", clean.trim())
    }
}

/// A slider a setup can set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slider {
    Brightness,
    Contrast,
    Saturation,
}

/// One thing applying a setup sets, from [`Setup::summary_parts`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SummaryPart {
    Film(Film),
    /// The negative engine; Classic is the FlexColor engine.
    Engine(develop::EngineKind),
    /// The slider and its value; 0 (a tool setup) resets it.
    Slider(Slider, i64),
    Levels,
    /// Curves; `curved` is false when every curve is straight.
    Curves {
        curved: bool,
    },
    ColorCorrection,
    NoSharpening,
    /// Unsharp mask: `amount` percent at `radius_px` pixels.
    Sharpening {
        amount: i64,
        radius_px: f32,
    },
    ColorNoise,
    /// A `.cube` LUT over the picture, at `amount` percent.
    Lut {
        amount: f32,
    },
    /// Modern sharpening: `amount` percent at `radius_um` microns.
    ModernSharpening {
        amount: f32,
        radius_um: f32,
    },
    /// The Print and Flat engines' noise reduction, in percent of the grain and color noise.
    NoiseReduction {
        grain: f32,
        color: f32,
    },
}

impl SummaryPart {
    /// The part in English.
    pub fn english(&self) -> String {
        match *self {
            SummaryPart::Film(f) => film_label(f).into(),
            SummaryPart::Engine(develop::EngineKind::Classic) => "FlexColor conversion".into(),
            SummaryPart::Engine(e) => format!("{e:?} conversion"),
            SummaryPart::Slider(slider, v) => {
                let label = match slider {
                    Slider::Brightness => "brightness",
                    Slider::Contrast => "contrast",
                    Slider::Saturation => "saturation",
                };
                if v == 0 {
                    format!("{label} 0")
                } else {
                    format!("{label} {v:+}")
                }
            }
            SummaryPart::Levels => "levels".into(),
            SummaryPart::Curves { curved: true } => "curves".into(),
            SummaryPart::Curves { curved: false } => "straight curves".into(),
            SummaryPart::ColorCorrection => "color correction".into(),
            SummaryPart::NoSharpening => "no sharpening".into(),
            SummaryPart::Sharpening { amount, radius_px } => {
                format!("sharpening {amount}% at {radius_px:.1} px")
            }
            SummaryPart::ColorNoise => "color noise filter".into(),
            SummaryPart::ModernSharpening { amount, radius_um } => {
                format!("modern sharpening {amount:.0}% at {radius_um:.0} \u{b5}m")
            }
            SummaryPart::Lut { amount } => format!("LUT {amount:.0}%"),
            SummaryPart::NoiseReduction { grain, color } => {
                format!("noise reduction (grain {grain:.0}%, color {color:.0}%)")
            }
        }
    }
}

fn film_label(f: Film) -> &'static str {
    match f {
        Film::Positive => "positive",
        Film::ColorNegative => "color negative",
        Film::BwNegative => "B&W negative",
        Film::BwPositive => "B&W positive",
    }
}

/// The user's setups and which ones new previews start from.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SetupStore {
    /// Saved and imported setups (the built-in ones are not stored).
    pub setups: Vec<Setup>,
    /// The setup new positive previews start from (FlexColor's "Positive Setup").
    pub default_positive: Option<String>,
    /// The setup new negative previews start from (FlexColor's "Negative Setup").
    pub default_negative: Option<String>,
    /// The setup new pictures of a film stock start from, by the stock's normalized name
    /// ([`stocks::normalize`]). None: no setup, though `stocks.toml` names one ([`Stock::setup`]).
    pub by_stock: BTreeMap<String, Option<String>>,
}

/// The setting a new picture of `film` on `engine` starts with: the film's defaults with `setup`,
/// fitted with `fit`. On the FlexColor engine the fit comes last, because it sets the levels. On
/// Print and Flat the setup comes last, because its values become adjustments of the fit.
pub fn start(
    setup: Option<&Setup>,
    film: Film,
    engine: EngineKind,
    fit: impl FnOnce(ImageSetting) -> ImageSetting,
) -> ImageSetting {
    let base = workflow::default_setting(film);
    match setup {
        None => fit(base),
        Some(s) if engine == EngineKind::Classic => fit(s.apply_as_default(&base)),
        Some(s) => s.apply_as_default(&fit(base)),
    }
}

/// What a setup import found.
#[derive(Debug, Default)]
pub struct Imported {
    pub setups: Vec<Setup>,
    /// Files that looked like setups but could not be read, with why.
    pub skipped: Vec<(PathBuf, String)>,
}

impl SetupStore {
    /// The store in `path`; an empty one when the file is missing, with the error when it
    /// exists but cannot be read.
    pub fn load(path: &Path) -> (SetupStore, Option<String>) {
        match std::fs::read(path) {
            Ok(b) => match serde_json::from_slice(&b) {
                Ok(s) => (s, None),
                Err(e) => (
                    SetupStore::default(),
                    Some(format!("{}: {e}", path.display())),
                ),
            },
            Err(_) => (SetupStore::default(), None),
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).unwrap_or_default())?;
        std::fs::rename(tmp, path)
    }

    /// Every setup: the built-in ones, then the user's, each sorted by folder and name.
    pub fn all(&self) -> Vec<&Setup> {
        let mut mine: Vec<&Setup> = self.setups.iter().collect();
        mine.sort_by_cached_key(|s| (s.origin != Origin::Mine, sort_key(s)));
        builtins().iter().chain(mine).collect()
    }

    /// The setups whose name or folder hold every word of `query`.
    pub fn search(&self, query: &str) -> Vec<&Setup> {
        self.all()
            .into_iter()
            .filter(|s| s.matches(query))
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<&Setup> {
        builtins().iter().chain(&self.setups).find(|s| s.id == id)
    }

    /// Saves `setting` as a new setup of the user's, pasting `groups`, named `name` (made unique
    /// with a number). Returns its id.
    pub fn add(&mut self, name: &str, setting: ImageSetting, groups: PasteGroups) -> String {
        self.add_kind(name, setting, groups, SetupKind::Full)
    }

    /// Saves the gradation curves of `setting` alone as a new setup of the user's, as the files
    /// in FlexColor's Gradation Curves folder hold them. Returns its id.
    pub fn add_curves(&mut self, name: &str, setting: &ImageSetting) -> String {
        let c = &setting.correction;
        let curves = ImageCorrection {
            apply_curves: Some(true),
            gradations: Some((0..tone::CURVES).map(|i| c.gradation(i)).collect()),
            ..Default::default()
        };
        self.add_kind(
            name,
            ImageSetting::new(name, curves),
            PasteGroups::NONE,
            SetupKind::Tool,
        )
    }

    fn add_kind(
        &mut self,
        name: &str,
        setting: ImageSetting,
        groups: PasteGroups,
        kind: SetupKind,
    ) -> String {
        let n = self
            .setups
            .iter()
            .filter_map(|s| s.id.strip_prefix("mine/")?.parse::<u64>().ok())
            .max()
            .map_or(1, |n| n + 1);
        let id = format!("mine/{n}");
        let name = self.unique_name(name.trim(), "");
        let mut setting = setting;
        setting.name = Some(name.clone());
        self.setups.push(Setup {
            id: id.clone(),
            name,
            folder: String::new(),
            origin: Origin::Mine,
            kind,
            groups,
            setting,
        });
        id
    }

    /// Renames a stored setup. Built-in setups keep their names; a name another setup in the
    /// same folder has is refused.
    pub fn rename(&mut self, id: &str, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("A setup needs a name".into());
        }
        let Some(i) = self.setups.iter().position(|s| s.id == id) else {
            return Err("Built-in setups cannot be renamed".into());
        };
        let folder = self.setups[i].folder.clone();
        if self
            .setups
            .iter()
            .any(|s| s.id != id && s.folder == folder && s.name == name)
        {
            return Err(format!("There is already a setup named \"{name}\""));
        }
        self.setups[i].name = name.to_string();
        self.setups[i].setting.name = Some(name.to_string());
        Ok(())
    }

    /// Removes a stored setup (and its default role). False for a built-in or unknown id.
    pub fn delete(&mut self, id: &str) -> bool {
        let before = self.setups.len();
        self.setups.retain(|s| s.id != id);
        for d in [&mut self.default_positive, &mut self.default_negative] {
            if d.as_deref() == Some(id) {
                *d = None;
            }
        }
        self.by_stock.retain(|_, s| s.as_deref() != Some(id));
        self.setups.len() != before
    }

    /// Makes `id` (or nothing) the setup new previews of positive or negative film start from.
    pub fn set_default(&mut self, negative: bool, id: Option<&str>) {
        let slot = if negative {
            &mut self.default_negative
        } else {
            &mut self.default_positive
        };
        *slot = id.map(str::to_string);
    }

    /// The setup new previews of `film` start from, if one is set and still exists.
    pub fn default_for(&self, film: Film) -> Option<&Setup> {
        let id = if film.is_positive() {
            &self.default_positive
        } else {
            &self.default_negative
        };
        self.get(id.as_deref()?)
    }

    /// Makes `id` the setup new pictures of `stock` start from, or none.
    pub fn set_for_stock(&mut self, stock: &Stock, id: Option<&str>) {
        let key = stocks::normalize(&stock.name);
        if id.is_none() && stock.setup.is_none() {
            self.by_stock.remove(&key);
        } else {
            self.by_stock.insert(key, id.map(str::to_string));
        }
    }

    /// The setup new pictures of `stock` start from: the one chosen in the app, else the one
    /// `stocks.toml` names.
    pub fn for_stock(&self, stock: &Stock) -> Option<&Setup> {
        match self.by_stock.get(&stocks::normalize(&stock.name)) {
            Some(id) => self.get(id.as_deref()?),
            None => self.find(stock.setup.as_deref()?),
        }
    }

    /// The setup a new picture of `film` starts from: that of its film stock, when it is a stock
    /// of this film type with a setup, else the default for the film.
    pub fn start_for(&self, film: Film, stock: Option<&Stock>) -> Option<&Setup> {
        stock
            .filter(|s| s.film() == film)
            .and_then(|s| self.for_stock(s))
            .or_else(|| self.default_for(film))
    }

    /// The setup a typed name means: its id, its folder and name ("Film Specific/KODAK/Gold
    /// 100") or its name, any letter case. The user's own come first, then FlexColor's.
    pub fn find(&self, name: &str) -> Option<&Setup> {
        let q = name.trim().to_lowercase();
        let all = || self.all().into_iter();
        let rank = |s: &&Setup| match s.origin {
            Origin::Mine => 0,
            Origin::FlexColor => 1,
            Origin::BuiltIn => 2,
        };
        all()
            .find(|s| s.id == name.trim())
            .or_else(|| {
                all().find(|s| {
                    !s.folder.is_empty() && format!("{}/{}", s.folder, s.name).to_lowercase() == q
                })
            })
            .or_else(|| {
                all()
                    .filter(|s| s.name.to_lowercase() == q)
                    .min_by_key(rank)
            })
    }

    /// Adds imported setups; one with the id of a stored setup replaces it, so importing the
    /// same folder again updates rather than duplicates. Returns how many are new.
    pub fn import(&mut self, found: Vec<Setup>) -> usize {
        let mut new = 0;
        for s in found {
            match self.setups.iter_mut().find(|o| o.id == s.id) {
                Some(o) => *o = s,
                None => {
                    self.setups.push(s);
                    new += 1;
                }
            }
        }
        new
    }

    fn unique_name(&self, name: &str, folder: &str) -> String {
        let name = if name.is_empty() { "Setup" } else { name };
        let taken = |n: &str| {
            self.setups
                .iter()
                .any(|s| s.folder == folder && s.name == n)
        };
        if !taken(name) {
            return name.to_string();
        }
        (2..)
            .map(|k| format!("{name} {k}"))
            .find(|n| !taken(n))
            .expect("an unused number")
    }
}

fn sort_key(s: &Setup) -> (String, String) {
    (s.folder.to_lowercase(), s.name.to_lowercase())
}

/// Reads a FlexColor setup file, or every setup in a folder and its subfolders. A folder's
/// setups are listed under its own name and their subfolders ("Film Specific/KODAK").
pub fn read_path(path: &Path) -> Imported {
    let mut out = Imported::default();
    if path.is_dir() {
        let label = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        walk(path, &label, 0, &mut out);
    } else {
        match read_file(path, "Imported") {
            Ok(Some(s)) => out.setups.push(s),
            Ok(None) => out
                .skipped
                .push((path.to_path_buf(), "not a FlexColor setup".into())),
            Err(e) => out.skipped.push((path.to_path_buf(), e)),
        }
    }
    out
}

/// Every setup in the FlexColor installs [`flexcolor_dirs`] finds. Their folders are listed
/// as FlexColor lists them ("Standard", "Film Specific/KODAK").
pub fn read_flexcolor() -> Imported {
    read_installs(&flexcolor_dirs())
}

fn read_installs(dirs: &[PathBuf]) -> Imported {
    let mut out = Imported::default();
    for dir in dirs {
        walk(dir, "", 0, &mut out);
    }
    out
}

/// FlexColor's Flextight setup folders that exist: `$FLEXDRUM_FLEXCOLOR_SETTINGS` when set,
/// else the install's shipped setups and the user's own ([`crate::host::flexcolor_settings_dirs`]).
pub fn flexcolor_dirs() -> Vec<PathBuf> {
    match std::env::var_os(FLEXCOLOR_ENV) {
        Some(d) => vec![PathBuf::from(d)],
        None => crate::host::flexcolor_settings_dirs(),
    }
    .into_iter()
    .filter(|d| d.is_dir())
    .collect()
}

fn walk(dir: &Path, folder: &str, depth: usize, out: &mut Imported) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name.starts_with('.') {
            continue;
        }
        if p.is_dir() {
            if depth < MAX_DEPTH {
                let sub = if folder.is_empty() {
                    name
                } else {
                    format!("{folder}/{name}")
                };
                walk(&p, &sub, depth + 1, out);
            }
        } else if is_setup_file(&p) {
            match read_file(&p, folder) {
                Ok(Some(s)) => out.setups.push(s),
                // Other plists in an install folder (messages, preferences) are not setups.
                Ok(None) => {}
                Err(e) => out.skipped.push((p, e)),
            }
        }
    }
}

fn is_setup_file(p: &Path) -> bool {
    p.extension()
        .and_then(|x| x.to_str())
        .is_some_and(|x| x.eq_ignore_ascii_case("xml") || x.eq_ignore_ascii_case("xml_2"))
}

/// One FlexColor setup file; None when it is a plist but holds no setting keys.
fn read_file(path: &Path, folder: &str) -> Result<Option<Setup>, String> {
    let (mut setting, full) = ImageSetting::read_preset(path).map_err(|e| e.to_string())?;
    setting.correction.extra.remove(SORT_KEY);
    if !full && !has_known_keys(&setting.correction) {
        return Ok(None);
    }
    let groups = match setting.extra.remove(GROUPS_KEY) {
        Some(v) => groups_from_value(&v),
        None => flexcolor_groups(),
    };
    // Windows installs name files with underscores ("Kodak_Gold_100.xml_2").
    let name = setting
        .name
        .clone()
        .unwrap_or_default()
        .replace('_', " ")
        .trim()
        .to_string();
    let name = if name.is_empty() {
        "Setup".to_string()
    } else {
        name
    };
    setting.name = Some(name.clone());
    let folder = if folder.is_empty() {
        "FlexColor".to_string()
    } else {
        folder.to_string()
    };
    Ok(Some(Setup {
        id: format!("flexcolor/{folder}/{name}"),
        name,
        folder,
        origin: Origin::FlexColor,
        kind: if full {
            SetupKind::Full
        } else {
            SetupKind::Tool
        },
        groups,
        setting,
    }))
}

/// A tool setup applied to a picture on the Print or Flat engine (`s` is `onto` with the
/// setup's keys overlaid). Those engines do not read FlexColor's sliders, levels, color
/// correction, unsharp mask or color noise filter, so they keep `onto`'s values, and what has an equivalent
/// becomes it: contrast is the Print engine's contrast, saturation the engines' saturation,
/// the unsharp mask the modern sharpening, and the color noise filter the noise reduction of
/// color. Brightness has no equivalent.
fn for_modern(tool: &ImageCorrection, onto: &ImageSetting, s: &mut ImageSetting) {
    let o = &onto.correction;
    let c = &mut s.correction;
    c.apply_sliders = o.apply_sliders;
    c.brightness = o.brightness;
    c.contrast = o.contrast;
    c.saturation = o.saturation;
    c.lightness = o.lightness;
    c.apply_histogram = o.apply_histogram;
    c.highlight = o.highlight.clone();
    c.shadow = o.shadow.clone();
    c.gray = o.gray.clone();
    c.dot_color = o.dot_color.clone();
    c.end_points = o.end_points.clone();
    c.auto_highlight = o.auto_highlight;
    c.auto_shadow = o.auto_shadow;
    c.apply_cc = o.apply_cc;
    c.color_corr = o.color_corr.clone();
    c.apply_usm = o.apply_usm;
    c.usm_amount = o.usm_amount;
    c.usm_radius = o.usm_radius;
    c.usm_noise_limit = o.usm_noise_limit;
    c.usm_dark_limit = o.usm_dark_limit;
    c.usm_col_factor = o.usm_col_factor.clone();
    c.apply_color_noise = o.apply_color_noise;
    c.color_noise_radius = o.color_noise_radius;

    // Contrast -50..50 is a factor of 0.5..1.5 on the Print engine's contrast (1 keeps it).
    if let Some(v) = tool.contrast
        && let develop::Adjustments::Negative {
            exposure,
            balance,
            print_contrast: Some(_),
        } = develop::adjustments(s)
    {
        let contrast = (1.0 + v as f32 / 100.0).clamp(PRINT_CONTRAST.0, PRINT_CONTRAST.1);
        develop::set_adjustments(
            s,
            &develop::Adjustments::Negative {
                exposure,
                balance,
                print_contrast: Some(contrast),
            },
        );
    }

    // Saturation -50..50 is a factor of 0.5..1.5 on the engines' saturation (1 keeps the film's
    // colors).
    if let Some(v) = tool.saturation {
        develop::set_saturation(s, 1.0 + v as f32 / 100.0);
    }

    if let Some(m) = develop::modern_sharpening(s).and_then(|m| modern_from_usm(tool, m)) {
        develop::set_modern_sharpening(s, &m);
    }
    if let Some(n) = develop::noise_reduction(s).and_then(|n| modern_from_cnf(tool, n)) {
        develop::set_noise_reduction(s, &n);
    }
}

/// The noise reduction that matches a tool setup's color noise filter, from `current`; None when
/// the setup does not set the filter. FlexColor's filter blurs the color by a Gaussian of
/// `ColorNoiseRadius`, which fades specks up to about twice that size.
fn modern_from_cnf(tool: &ImageCorrection, current: NoiseReduction) -> Option<NoiseReduction> {
    let radius = match (tool.apply_color_noise, tool.color_noise_radius) {
        (Some(false), _) => 0,
        (_, radius) => radius?,
    };
    if radius <= 0 {
        return Some(NoiseReduction {
            color: 0.0,
            ..current
        });
    }
    let size = knob(KnobId::NoiseColorSize);
    Some(NoiseReduction {
        color: 100.0,
        color_size: size.fit(2.0 * radius as f32 / 10.0 * UM_PER_PX),
        ..current
    })
}

/// The Print engine's contrast range, as its slider has it.
const PRINT_CONTRAST: (f32, f32) = (0.4, 2.5);

/// Microns on the film for each pixel of a FlexColor radius, at the resolution the modern filters
/// assume for an unknown scan.
const UM_PER_PX: f32 = (25_400.0 / crate::sharpen::modern::ASSUMED_DPI) as f32;

/// The modern sharpening that matches a tool setup's unsharp mask, from `current`; None when
/// the setup sets no sharpening. The amount is the same percent. The radius is in pixels at
/// the resolution the modern sharpener assumes for an unknown scan, so about 8 µm on the film
/// for each pixel. The grain limit (0..255 in 8 bits) becomes a percent of the brightness.
fn modern_from_usm(tool: &ImageCorrection, current: ModernSharpening) -> Option<ModernSharpening> {
    if tool.apply_usm == Some(false) || tool.usm_amount == Some(0) {
        return Some(ModernSharpening {
            amount: 0.0,
            ..current
        });
    }
    let amount = tool.usm_amount?;
    let radius_um = tool
        .usm_radius
        .map_or(current.radius_um, |r| r as f32 / 10.0 * UM_PER_PX);
    let grain_limit = tool
        .usm_noise_limit
        .map_or(current.grain_limit, |t| t as f32 / 255.0 * 100.0);
    Some(ModernSharpening {
        amount: (amount as f32).clamp(0.0, 300.0),
        radius_um: radius_um.clamp(2.0, 40.0),
        grain_limit: grain_limit.clamp(0.0, 20.0),
    })
}

/// What a FlexColor setup pastes: everything a FlexColor setup chooses (its film type with
/// the FlexColor engine, tone, color and sharpening), not Flexdrum's dust and grain.
fn flexcolor_groups() -> PasteGroups {
    PasteGroups::look().with(PasteGroup::Dust, false)
}

/// Whether a tool preset sets any key Flexdrum knows (a plist of other keys is not a preset).
fn has_known_keys(c: &ImageCorrection) -> bool {
    let bare = ImageCorrection {
        extra: c.extra.clone(),
        ..Default::default()
    };
    *c != bare
}

/// Flexdrum's own setups: starting looks and tool presets with Flexdrum's values. FlexColor's
/// shipped setups are not among them; they are imported from the user's install.
pub fn builtins() -> &'static [Setup] {
    static BUILT_IN: OnceLock<Vec<Setup>> = OnceLock::new();
    BUILT_IN.get_or_init(|| {
        let sliders = |b: i64, c: i64, s: i64| ImageCorrection {
            apply_sliders: Some(true),
            brightness: Some(b),
            contrast: Some(c),
            saturation: Some(s),
            ..Default::default()
        };
        let sharpen = |amount: i64, radius: i64, threshold: i64| ImageCorrection {
            apply_usm: Some(true),
            usm_amount: Some(amount),
            usm_radius: Some(radius),
            usm_noise_limit: Some(threshold),
            ..Default::default()
        };
        let curve = |points: &[(i64, i64)]| {
            let mut all = vec![Gradation::identity(); 7];
            all[0] = Gradation {
                points: points
                    .iter()
                    .map(|&(x, y)| CurvePoint {
                        x,
                        y,
                        dy: 1.0,
                        extra: Extra::new(),
                    })
                    .collect(),
                extra: Extra::new(),
            };
            ImageCorrection {
                apply_curves: Some(true),
                gradations: Some(all),
                ..Default::default()
            }
        };
        let tool = |slug: &str, folder: &str, name: &str, correction: ImageCorrection| Setup {
            id: format!("flexdrum/{slug}"),
            name: name.into(),
            folder: folder.into(),
            origin: Origin::BuiltIn,
            kind: SetupKind::Tool,
            groups: PasteGroups::NONE,
            setting: ImageSetting::new(name, correction),
        };
        const LOOKS: &str = "Flexdrum";
        const SHARP: &str = "Flexdrum/Sharpening";
        const CURVES: &str = "Flexdrum/Curves";
        vec![
            tool("neutral", LOOKS, "Neutral", sliders(0, 0, 0)),
            tool("vivid", LOOKS, "Vivid", sliders(0, 12, 25)),
            tool("soft", LOOKS, "Soft", sliders(4, -12, -5)),
            tool("muted", LOOKS, "Muted color", sliders(0, 0, -25)),
            tool("bw-punch", LOOKS, "B&W punch", sliders(0, 25, 0)),
            tool("sharp-off", SHARP, "None", sharpen(0, 10, 0)),
            tool("sharp-light", SHARP, "Light", sharpen(60, 8, 6)),
            tool("sharp-medium", SHARP, "Medium", sharpen(140, 10, 4)),
            tool("sharp-strong", SHARP, "Strong", sharpen(240, 14, 3)),
            tool(
                "curve-lighten",
                CURVES,
                "Lighten midtones",
                curve(&[(0, 0), (128, 150), (255, 255)]),
            ),
            tool(
                "curve-darken",
                CURVES,
                "Darken midtones",
                curve(&[(0, 0), (128, 108), (255, 255)]),
            ),
            tool(
                "curve-s",
                CURVES,
                "More contrast",
                curve(&[(0, 0), (64, 54), (192, 202), (255, 255)]),
            ),
            tool(
                "curve-linear",
                CURVES,
                "Straight",
                curve(&[(0, 0), (255, 255)]),
            ),
        ]
    })
}

fn groups_value(g: PasteGroups) -> plist::Value {
    plist::Value::Array(
        g.iter()
            .map(|g| plist::Value::String(g.slug().into()))
            .collect(),
    )
}

fn groups_from_value(v: &plist::Value) -> PasteGroups {
    let slugs: Vec<String> = Vec::<String>::from_plist(v).unwrap_or_default();
    groups_from_slugs(&slugs)
}

fn groups_from_slugs(slugs: &[String]) -> PasteGroups {
    PasteGroup::ALL
        .into_iter()
        .fold(PasteGroups::NONE, |acc, g| {
            acc.with(g, slugs.iter().any(|s| s == g.slug()))
        })
}

/// Paste groups as their slugs.
mod groups_serde {
    use super::*;

    pub fn serialize<S: serde::Serializer>(g: &PasteGroups, s: S) -> Result<S::Ok, S::Error> {
        let slugs: Vec<&str> = g.iter().map(|g| g.slug()).collect();
        slugs.serialize(s)
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<PasteGroups, D::Error> {
        Ok(groups_from_slugs(&Vec::<String>::deserialize(d)?))
    }
}

/// A setting as the XML plist FlexColor writes, inside the JSON store.
mod setting_xml {
    use super::*;

    pub fn serialize<S: serde::Serializer>(v: &ImageSetting, s: S) -> Result<S::Ok, S::Error> {
        let mut out = Vec::new();
        v.to_plist()
            .to_writer_xml(&mut out)
            .map_err(serde::ser::Error::custom)?;
        String::from_utf8(out)
            .map_err(serde::ser::Error::custom)?
            .serialize(s)
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<ImageSetting, D::Error> {
        let xml = String::deserialize(d)?;
        let v = plist::Value::from_reader(std::io::Cursor::new(xml.as_bytes()))
            .map_err(serde::de::Error::custom)?;
        ImageSetting::from_plist(&v).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflow::default_setting;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fd-setups-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A FlexColor-style full setup file (synthetic values).
    fn full_file(film: i64, saturation: i64, highlight: i64) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
             <key>ImageSetting</key><dict>\
             <key>Flags</key><integer>0</integer>\
             <key>Name</key><string></string>\
             <key>ImageCorrection</key><dict>\
             <key>FilmType</key><integer>{film}</integer>\
             <key>Saturation</key><integer>{saturation}</integer>\
             <key>Highlight</key><array><integer>{highlight}</integer><integer>{highlight}</integer>\
             <integer>{highlight}</integer><integer>{highlight}</integer></array>\
             <key>RGBProfile</key><dict><key>Name</key><string>x</string></dict>\
             </dict></dict></dict></plist>"
        )
    }

    /// A FlexColor-style tool preset file (synthetic values).
    fn tool_file(amount: i64) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
             <key>SortKey</key><integer>2</integer>\
             <key>USMAmount</key><integer>{amount}</integer>\
             <key>USMRadius</key><integer>12</integer></dict></plist>"
        )
    }

    /// A folder laid out like FlexColor's `Settings/Flextight`.
    fn flexcolor_tree(name: &str) -> PathBuf {
        let root = temp(name).join("Flextight");
        let put = |rel: &str, body: String| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        };
        put("Standard/Positive test.xml", full_file(0, 5, 15000));
        put("Standard/Sharpness/Test sharp.xml", tool_file(77));
        put(
            "Film Specific/MAKER/Maker Test 400.xml",
            full_file(1, 12, 14000),
        );
        put(
            "Film Specific/MAKER/Maker_Win_200.xml_2",
            full_file(1, 3, 13000),
        );
        put(
            "Standard/messages.xml",
            tool_file(1).replace("USM", "Other"),
        );
        put("Standard/broken.xml", "<plist><dict>".into());
        put("Standard/readme.txt", "not a setup".into());
        root
    }

    #[test]
    fn saved_curves_change_only_the_curves_and_survive_a_file() {
        let mut from = ImageSetting::new("a", ImageCorrection::positive());
        from.correction.contrast = Some(30);
        tone::set_curve(&mut from.correction, 0, &[(20, 0), (255, 240)]);
        tone::set_curve(&mut from.correction, 2, &[(0, 0), (90, 120), (255, 255)]);
        let mut store = SetupStore::default();
        let id = store.add_curves("Soft print", &from);
        let setup = store.get(&id).unwrap().clone();
        let path = std::env::temp_dir().join(format!("curves-{}.xml", std::process::id()));
        std::fs::write(&path, setup.to_file().unwrap()).unwrap();
        let read = read_path(&path).setups.remove(0);
        let _ = std::fs::remove_file(&path);
        for setup in [setup, read] {
            assert_eq!(setup.kind, SetupKind::Tool);
            let mut onto = ImageSetting::new("b", ImageCorrection::positive());
            onto.correction.contrast = Some(-5);
            let got = setup.apply(&onto);
            assert_eq!(got.correction.contrast, Some(-5));
            for k in 0..tone::CURVES {
                let want = tone::curve(&from.correction, k);
                assert_eq!(tone::curve(&got.correction, k), want, "curve {k}");
            }
        }
    }

    #[test]
    fn reads_a_flexcolor_folder_with_folders_kinds_and_names() {
        let root = flexcolor_tree("t1");
        let found = read_path(&root);
        let by_name = |n: &str| found.setups.iter().find(|s| s.name == n).unwrap();
        assert_eq!(found.setups.len(), 4, "{:?}", found.setups);
        assert_eq!(found.skipped.len(), 1);
        let pos = by_name("Positive test");
        assert_eq!(pos.folder, "Flextight/Standard");
        assert_eq!(pos.kind, SetupKind::Full);
        assert_eq!(pos.film(), Some(Film::Positive));
        assert_eq!(pos.origin, Origin::FlexColor);
        let sharp = by_name("Test sharp");
        assert_eq!(sharp.kind, SetupKind::Tool);
        assert_eq!(sharp.folder, "Flextight/Standard/Sharpness");
        assert!(!sharp.setting.correction.extra.contains_key(SORT_KEY));
        let win = by_name("Maker Win 200");
        assert_eq!(win.folder, "Flextight/Film Specific/MAKER");
        assert_eq!(win.film(), Some(Film::ColorNegative));
        assert_eq!(
            by_name("Maker Test 400").summary(),
            "Color negative, FlexColor conversion, saturation +12, levels"
        );
    }

    #[test]
    fn discovery_reads_the_install_folder_by_its_own_folders() {
        let root = flexcolor_tree("install");
        let found = read_installs(&[root, PathBuf::from("/no/such/folder")]);
        let s = found
            .setups
            .iter()
            .find(|s| s.name == "Positive test")
            .unwrap();
        assert_eq!(s.folder, "Standard");
        assert_eq!(s.id, "flexcolor/Standard/Positive test");
    }

    #[test]
    fn a_full_setup_pastes_its_groups_and_a_tool_setup_only_its_keys() {
        let root = flexcolor_tree("t2");
        let found = read_path(&root);
        let neg = found
            .setups
            .iter()
            .find(|s| s.name == "Maker Test 400")
            .unwrap();
        let mut onto = default_setting(Film::Positive);
        onto.correction.usm_amount = Some(50);
        onto.correction.dust_level = Some(3);
        let s = neg.apply(&onto);
        assert_eq!(develop::film(&s), Film::ColorNegative);
        assert_eq!(s.correction.saturation, Some(12));
        assert_eq!(s.correction.highlight4(), [14000; 4]);
        // Sharpening is a pasted group the setup lacks: back to FlexColor's default.
        assert_eq!(s.correction.usm_amount, None);
        // Dust is not pasted from a FlexColor setup.
        assert_eq!(s.correction.dust_level, Some(3));

        let sharp = found
            .setups
            .iter()
            .find(|s| s.name == "Test sharp")
            .unwrap();
        let t = sharp.apply(&s);
        assert_eq!(t.correction.usm_amount, Some(77));
        assert_eq!(t.correction.usm_radius, Some(12));
        assert_eq!(t.correction.saturation, Some(12));
        assert_eq!(sharp.film(), None);
    }

    /// FlexColor's Histogram tool presets carry a scan's neutral point, output levels and
    /// endpoints: importing one sets them and leaves the other tools.
    #[test]
    fn a_histogram_tool_setup_brings_the_neutral_point_and_output_levels() {
        let ints = |v: &[i64]| -> String {
            v.iter()
                .map(|n| format!("<integer>{n}</integer>"))
                .collect()
        };
        let dots = [5, 6, 7, 0, 0, 0, 0, 250, 251, 252, 255, 255, 255, 255];
        let root = temp("histogram-tool").join("Histogram");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("Test histogram.xml"),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
                 <key>Gray</key><array>{}</array><key>DotColor</key><array>{}</array>\
                 <key>EndPoints</key><array>{}</array></dict></plist>",
                ints(&[128, 120, 130, 140]),
                ints(&dots),
                ints(&[0, 2]),
            ),
        )
        .unwrap();
        let found = read_path(&root);
        assert_eq!(found.setups.len(), 1, "{:?}", found.skipped);
        let mut onto = default_setting(Film::Positive);
        onto.correction.contrast = Some(9);
        let c = found.setups[0].apply(&onto).correction;
        assert_eq!(crate::tone::neutral(&c), [120, 130, 140]);
        assert_eq!(c.dot_color(), dots);
        assert_eq!(c.end_points(), [0, 2]);
        assert_eq!(c.contrast, Some(9));

        // Print does not read them, so its pictures keep their own.
        let onto = on_engine(Film::ColorNegative, EngineKind::Print);
        let c = found.setups[0].apply(&onto).correction;
        assert_eq!(c.gray, onto.correction.gray);
        assert_eq!(c.dot_color, onto.correction.dot_color);
        assert_eq!(c.end_points, onto.correction.end_points);
    }

    /// A setting on the Print or Flat engine, fitted to a small synthetic negative.
    fn on_engine(film: Film, e: EngineKind) -> ImageSetting {
        let mut img = crate::image::Image::new(64, 48);
        for (i, px) in img.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let t = 1.0 - 0.8 * i as f32 / (64.0 * 48.0);
            for (v, c) in px.iter_mut().zip([0.80, 0.55, 0.30]) {
                *v = (c * t * 16383.0) as u16;
            }
        }
        develop::fit(default_setting(film), e, &img, false).unwrap()
    }

    fn built_in(slug: &str) -> &'static Setup {
        let id = format!("flexdrum/{slug}");
        builtins().iter().find(|s| s.id == id).unwrap()
    }

    #[test]
    fn tool_setups_change_the_print_engine_and_not_flexcolor_keys() {
        for film in [Film::ColorNegative, Film::Positive] {
            let onto = on_engine(film, EngineKind::Print);
            // Sharpening becomes the modern sharpener: 140% at 1 px is 140% at about 8 µm.
            let s = built_in("sharp-medium").apply(&onto);
            let m = develop::modern_sharpening(&s).unwrap();
            assert_eq!(m.amount, 140.0);
            assert!((m.radius_um - 7.9).abs() < 0.1, "{}", m.radius_um);
            assert!((m.grain_limit - 4.0 / 2.55).abs() < 0.01);
            assert_eq!(s.correction.usm_amount, onto.correction.usm_amount);
            // None turns it off again.
            let off = built_in("sharp-off").apply(&s);
            assert_eq!(develop::modern_sharpening(&off).unwrap().amount, 0.0);

            // The color noise filter becomes the noise reduction of color: 1.5 px is specks up
            // to 3 px, 24 µm.
            let tool = |on, radius| Setup {
                setting: ImageSetting::new(
                    "Color noise",
                    ImageCorrection {
                        apply_color_noise: on,
                        color_noise_radius: radius,
                        ..Default::default()
                    },
                ),
                ..built_in("sharp-medium").clone()
            };
            let s = tool(Some(true), Some(15)).apply(&onto);
            let n = develop::noise_reduction(&s).unwrap();
            assert_eq!((n.grain, n.color, n.color_size), (0.0, 100.0, 24.0));
            assert_eq!(
                s.correction.color_noise_radius,
                onto.correction.color_noise_radius
            );
            for off in [tool(None, Some(0)), tool(Some(false), Some(15))] {
                assert!(!develop::noise_reduction(&off.apply(&s)).unwrap().active());
            }

            // Contrast becomes the Print engine's contrast; saturation has no equivalent.
            let v = built_in("vivid").apply(&onto);
            match develop::adjustments(&v) {
                develop::Adjustments::Negative {
                    print_contrast: Some(c),
                    ..
                } => assert!((c - 1.12).abs() < 1e-4, "{c}"),
                a => panic!("{a:?}"),
            }
            // Saturation becomes the engine's saturation.
            assert!((develop::saturation(&v).unwrap() - 1.25).abs() < 1e-4);
            assert_eq!(v.correction.saturation, onto.correction.saturation);
            assert_eq!(v.correction.contrast, onto.correction.contrast);
            assert!(built_in("vivid").ignored_parts(&onto).is_empty());
            let m = built_in("muted").apply(&onto);
            assert!((develop::saturation(&m).unwrap() - 0.75).abs() < 1e-4);
            // Brightness has no equivalent: a setup that sets it says so.
            let soft = built_in("soft");
            assert_eq!(
                soft.ignored_parts(&onto),
                [SummaryPart::Slider(Slider::Brightness, 4)]
            );
            // Curves work on every engine.
            let c = built_in("curve-s").apply(&onto);
            assert!(crate::tone::has_curves(&c.correction));
            assert!(built_in("curve-s").ignored_parts(&onto).is_empty());
        }
    }

    #[test]
    fn the_flat_engine_has_no_contrast_and_classic_reads_every_key() {
        let flat = on_engine(Film::ColorNegative, EngineKind::Flat);
        assert_eq!(
            built_in("vivid").ignored_parts(&flat),
            [SummaryPart::Slider(Slider::Contrast, 12)]
        );
        let classic = default_setting(Film::Positive);
        let v = built_in("vivid").apply(&classic);
        assert_eq!(
            (v.correction.contrast, v.correction.saturation),
            (Some(12), Some(25))
        );
        assert!(built_in("vivid").ignored_parts(&classic).is_empty());
    }

    #[test]
    fn a_default_keeps_the_film_and_engine_picked_for_the_scan() {
        let root = flexcolor_tree("t3");
        let found = read_path(&root);
        let mut store = SetupStore::default();
        store.import(found.setups);
        let id = "flexcolor/Flextight/Standard/Positive test";
        store.set_default(true, Some(id));
        let new = |film| {
            start(
                store.start_for(film, None),
                film,
                EngineKind::Classic,
                |s| s,
            )
        };
        let s = new(Film::BwNegative);
        assert_eq!(develop::film(&s), Film::BwNegative);
        assert_eq!(s.correction.saturation, Some(5));
        assert_eq!(new(Film::Positive), default_setting(Film::Positive));
        assert!(store.delete(id));
        assert_eq!(store.default_negative, None);
    }

    fn fitted(setup: Option<&Setup>, film: Film, e: EngineKind) -> ImageSetting {
        start(setup, film, e, |s| {
            assert_eq!(develop::film(&s), film);
            on_engine(film, e)
        })
    }

    #[test]
    fn a_new_print_picture_starts_with_a_tool_setups_values() {
        for film in [Film::ColorNegative, Film::Positive] {
            let plain = fitted(None, film, EngineKind::Print);
            let s = fitted(Some(built_in("vivid")), film, EngineKind::Print);
            assert_eq!(s, built_in("vivid").apply(&plain));
            assert!((develop::saturation(&s).unwrap() - 1.25).abs() < 1e-4);
        }
    }

    #[test]
    fn a_new_print_picture_takes_a_saved_looks_adjustments_and_keeps_its_own_fit() {
        let plain = on_engine(Film::ColorNegative, EngineKind::Print);
        let mut look = plain.clone();
        let mine = develop::Adjustments::Negative {
            exposure: 0.4,
            balance: [0.1, 0.0, -0.1],
            print_contrast: Some(1.3),
        };
        develop::set_adjustments(&mut look, &mine);
        develop::set_saturation(&mut look, 1.4);
        let tone = crate::print_tone::PrintTone {
            shadows: 0.5,
            ..Default::default()
        };
        assert!(develop::set_print_tone(&mut look, tone));
        let mut other_fit = develop::negative_params(&look).unwrap();
        other_fit.base = [0.9; 3];
        look.extra.insert(
            develop::ENGINE_KEY.into(),
            plist::to_value(&crate::pipeline::EngineChoice::Modern(other_fit)).unwrap(),
        );
        let mut store = SetupStore::default();
        let id = store.add("Look", look, PasteGroups::look());
        let setup = store.get(&id);

        let s = fitted(setup, Film::ColorNegative, EngineKind::Print);
        assert_eq!(develop::adjustments(&s), mine);
        assert_eq!(develop::saturation(&s), Some(1.4));
        assert_eq!(develop::print_tone(&s), Some(tone));
        let base = |s| develop::negative_params(s).unwrap().base;
        assert_eq!(base(&s), base(&plain));
        // Another engine or film keeps its own.
        let flat = fitted(setup, Film::ColorNegative, EngineKind::Flat);
        assert_eq!(develop::saturation(&flat), Some(1.0));
        let bw = fitted(setup, Film::BwNegative, EngineKind::Print);
        assert_ne!(develop::adjustments(&bw), mine);
    }

    #[test]
    fn a_flexcolor_film_setup_changes_a_new_print_picture() {
        let found = read_path(&flexcolor_tree("t4"));
        let setup = found
            .setups
            .iter()
            .find(|s| s.name == "Maker Test 400")
            .unwrap();
        let s = fitted(Some(setup), Film::ColorNegative, EngineKind::Print);
        assert_eq!(develop::engine(&s), EngineKind::Print);
        assert!((develop::saturation(&s).unwrap() - 1.12).abs() < 1e-4);
    }

    #[test]
    fn a_film_stocks_setup_wins_over_the_default() {
        let db = stocks::StockDb::built_in();
        let mut portra = db.find("Portra 400").unwrap().clone();
        let velvia = db.find("Velvia 50").unwrap();
        let mut store = SetupStore::default();
        let (vivid, soft, muted) = ("flexdrum/vivid", "flexdrum/soft", "flexdrum/muted");
        store.set_default(true, Some(vivid));
        let id = |store: &SetupStore, film, stock: &Stock| {
            store.start_for(film, Some(stock)).map(|s| s.id.clone())
        };
        let neg = Film::ColorNegative;
        assert_eq!(id(&store, neg, &portra).as_deref(), Some(vivid));
        // stocks.toml names one; the app's choice wins, and "none" does too.
        portra.setup = Some("soft".into());
        assert_eq!(id(&store, neg, &portra).as_deref(), Some(soft));
        store.set_for_stock(&portra, Some(muted));
        assert_eq!(id(&store, neg, &portra).as_deref(), Some(muted));
        let json = serde_json::to_vec(&store).unwrap();
        assert_eq!(serde_json::from_slice::<SetupStore>(&json).unwrap(), store);
        store.set_for_stock(&portra, None);
        assert!(store.for_stock(&portra).is_none());
        assert_eq!(id(&store, neg, &portra).as_deref(), Some(vivid));
        // A crop of another film type is not on this stock.
        store.set_for_stock(velvia, Some(soft));
        assert_eq!(id(&store, neg, velvia).as_deref(), Some(vivid));
        assert_eq!(id(&store, Film::Positive, velvia).as_deref(), Some(soft));
        store.set_for_stock(velvia, None);
        assert!(!store.by_stock.contains_key("fujifilmvelvia50"));
    }

    #[test]
    fn a_setup_is_found_by_id_folder_or_name_the_users_first() {
        let mut store = SetupStore::default();
        let id = |store: &SetupStore, n: &str| store.find(n).map(|s| s.id.clone());
        assert_eq!(id(&store, "VIVID").as_deref(), Some("flexdrum/vivid"));
        assert_eq!(
            id(&store, "flexdrum/soft").as_deref(),
            Some("flexdrum/soft")
        );
        assert_eq!(
            id(&store, "flexdrum/sharpening/medium").as_deref(),
            Some("flexdrum/sharp-medium")
        );
        assert_eq!(id(&store, "nothing"), None);
        let mine = store.add(
            "Vivid",
            default_setting(Film::Positive),
            PasteGroups::look(),
        );
        assert_eq!(id(&store, "vivid"), Some(mine));
    }

    #[test]
    fn store_adds_renames_deletes_and_round_trips() {
        let mut store = SetupStore::default();
        let mut s = default_setting(Film::ColorNegative);
        s.correction.contrast = Some(9);
        let a = store.add("Portra look", s.clone(), PasteGroups::look());
        let b = store.add("Portra look", s, PasteGroups::look());
        assert_eq!(store.get(&b).unwrap().name, "Portra look 2");
        assert!(store.rename(&b, "Portra look").is_err());
        assert!(store.rename(&b, "  ").is_err());
        store.rename(&b, "Gold look").unwrap();
        assert_eq!(
            store.get(&b).unwrap().setting.name.as_deref(),
            Some("Gold look")
        );
        assert!(store.rename("flexdrum/vivid", "x").is_err());
        assert!(!store.delete("flexdrum/vivid"));
        store.set_default(false, Some(&a));
        let path = temp("store").join(USER_FILE);
        store.save(&path).unwrap();
        let (back, err) = SetupStore::load(&path);
        assert!(err.is_none());
        assert_eq!(back, store);
        assert_eq!(back.default_for(Film::Positive).unwrap().id, a);
        assert!(store.delete(&a));
        assert_eq!(store.default_positive, None);
        std::fs::write(&path, b"{ nope").unwrap();
        assert!(SetupStore::load(&path).1.is_some());
    }

    #[test]
    fn search_matches_every_word_in_name_or_folder() {
        let store = SetupStore::default();
        let hits: Vec<_> = store
            .search("sharp med")
            .iter()
            .map(|s| s.id.clone())
            .collect();
        assert_eq!(hits, ["flexdrum/sharp-medium"]);
        assert_eq!(store.search("").len(), builtins().len());
        assert!(store.search("zzz").is_empty());
    }

    #[test]
    fn import_again_replaces_rather_than_duplicates() {
        let root = flexcolor_tree("t4");
        let mut store = SetupStore::default();
        assert_eq!(store.import(read_path(&root).setups), 4);
        assert_eq!(store.import(read_path(&root).setups), 0);
        assert_eq!(store.setups.len(), 4);
    }

    #[test]
    fn exported_files_import_with_their_groups() {
        let mut store = SetupStore::default();
        let groups = PasteGroups::NONE.with(PasteGroup::Color, true);
        let mut s = default_setting(Film::Positive);
        s.correction.saturation = Some(30);
        let id = store.add("Mine: one", s, groups);
        let setup = store.get(&id).unwrap();
        assert_eq!(setup.file_name(), "Mine- one.xml");
        let dir = temp("export");
        let p = dir.join(setup.file_name());
        std::fs::write(&p, setup.to_file().unwrap()).unwrap();
        let back = read_path(&p);
        let b = &back.setups[0];
        assert_eq!(
            (b.name.as_str(), b.folder.as_str()),
            ("Mine: one", "Imported")
        );
        assert_eq!(b.groups, groups);
        assert_eq!(b.setting.correction.saturation, Some(30));
        assert!(!b.setting.extra.contains_key(GROUPS_KEY));
        // A tool setup exports as bare keys and stays a tool setup.
        let t = &builtins()[1];
        let p = dir.join(t.file_name());
        std::fs::write(&p, t.to_file().unwrap()).unwrap();
        let back = read_path(&p);
        assert_eq!(back.setups[0].kind, SetupKind::Tool);
        assert_eq!(back.setups[0].setting.correction.saturation, Some(25));
    }

    /// Cast removal, enhanced shadow detail, selective color and the unsharp mask's limits go
    /// through a setup file and back, and a FlexColor tool preset of them applies only them.
    #[test]
    fn color_tool_keys_round_trip_through_setups() {
        let mut store = SetupStore::default();
        let mut s = default_setting(Film::Positive);
        let c = &mut s.correction;
        let mut cc = vec![0; 36];
        cc[3] = 20;
        cc[35] = -15;
        c.color_corr = Some(cc.clone());
        c.apply_cc = Some(true);
        c.enhanced_shadow = Some(true);
        c.remove_cast_shadow = Some(true);
        c.remove_cast_highlight = Some(true);
        c.usm_dark_limit = Some(40);
        c.usm_noise_limit = Some(12);
        let want = s.correction.clone();
        let id = store.add("Colors", s, PasteGroups::look());
        let dir = temp("color-tools");
        let p = dir.join("Colors.xml");
        std::fs::write(&p, store.get(&id).unwrap().to_file().unwrap()).unwrap();
        let back = read_path(&p);
        let got = back.setups[0]
            .apply(&default_setting(Film::Positive))
            .correction;
        assert_eq!(
            (
                got.color_corr(),
                got.enhanced_shadow,
                got.remove_cast_shadow,
                got.remove_cast_highlight,
                got.usm_dark_limit,
                got.usm_noise_limit
            ),
            (
                want.color_corr(),
                Some(true),
                Some(true),
                Some(true),
                Some(40),
                Some(12)
            )
        );
        // A FlexColor tool preset with only those keys.
        let tool = dir.join("Limits.xml");
        std::fs::write(
            &tool,
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
             <key>USMDarkLimit</key><integer>25</integer>\
             <key>EnhancedShadow</key><true/></dict></plist>",
        )
        .unwrap();
        let t = &read_path(&tool).setups[0];
        assert_eq!(t.kind, SetupKind::Tool);
        let mut onto = default_setting(Film::Positive);
        onto.correction.saturation = Some(7);
        let got = t.apply(&onto).correction;
        assert_eq!(
            (got.usm_dark_limit, got.enhanced_shadow, got.saturation),
            (Some(25), Some(true), Some(7))
        );
    }

    /// The Print and Flat engines' sharpening goes through a setup file and back, and applies
    /// as a default without changing the engine picked for the scan.
    #[test]
    fn modern_sharpening_round_trips_through_setups() {
        let mut scan = crate::image::Image::new(32, 24);
        for (i, px) in scan.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let t = 1.0 - 0.8 * i as f32 / (32.0 * 24.0);
            *px = [0.80 * t, 0.55 * t, 0.30 * t].map(|v| (v * 16383.0) as u16);
        }
        let fit = |e| develop::fit(default_setting(Film::ColorNegative), e, &scan, false).unwrap();
        let mut s = fit(develop::EngineKind::Print);
        let m = develop::ModernSharpening {
            amount: 120.0,
            radius_um: 11.0,
            grain_limit: 3.5,
        };
        assert!(develop::set_modern_sharpening(&mut s, &m));
        let mut store = SetupStore::default();
        let id = store.add("Crisp", s, PasteGroups::look());
        assert!(
            store
                .get(&id)
                .unwrap()
                .summary()
                .contains("modern sharpening 120% at 11")
        );
        let dir = temp("modern-sharpen");
        let p = dir.join("Crisp.xml");
        std::fs::write(&p, store.get(&id).unwrap().to_file().unwrap()).unwrap();
        let back = &read_path(&p).setups[0];
        let onto = fit(develop::EngineKind::Flat);
        let got = back.apply_as_default(&onto);
        assert_eq!(develop::engine(&got), develop::EngineKind::Flat);
        assert_eq!(develop::modern_sharpening(&got), Some(m));
        // A setup without it turns it off.
        let plain = store.add(
            "Plain",
            fit(develop::EngineKind::Print),
            PasteGroups::look(),
        );
        let off = store.get(&plain).unwrap().apply_as_default(&got);
        assert_eq!(
            develop::modern_sharpening(&off),
            Some(develop::ModernSharpening::DEFAULT)
        );
    }

    #[test]
    fn builtins_are_flexdrums_own_tool_setups() {
        for s in builtins() {
            assert_eq!((s.origin, s.kind), (Origin::BuiltIn, SetupKind::Tool));
            assert!(s.id.starts_with("flexdrum/"));
            assert_ne!(s.summary(), "Changes nothing", "{}", s.name);
        }
        let vivid = builtins()
            .iter()
            .find(|s| s.id == "flexdrum/vivid")
            .unwrap();
        let mut onto = default_setting(Film::Positive);
        onto.correction.usm_amount = Some(90);
        let s = vivid.apply(&onto);
        assert_eq!(
            (s.correction.saturation, s.correction.usm_amount),
            (Some(25), Some(90))
        );
    }
}
