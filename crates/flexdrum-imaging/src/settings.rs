//! FlexColor image settings: the `ImageSetting` dictionaries stored in 3F tag 0xC519 and in the
//! preset files under `FlexColor.app/Contents/Resources/Settings` (docs/re/3f-format.md §7.2,
//! docs/re/image-pipeline.md §I.1).
//!
//! Every field is optional so files written by FlexColor, by us, or partial tool presets all
//! decode. Keys this model does not know are kept in `extra` and written back unchanged.

use std::collections::BTreeMap;
use std::path::Path;

use crate::{Error, Result};

pub type Extra = BTreeMap<String, plist::Value>;

/// Decoding from a parsed `plist::Value`. Serde is only used for writing: the plist crate's serde
/// path mangles integers inside nested or flattened structs.
pub trait FromPlist: Sized {
    fn from_plist(v: &plist::Value) -> std::result::Result<Self, String>;
}

impl FromPlist for i64 {
    fn from_plist(v: &plist::Value) -> std::result::Result<Self, String> {
        match v {
            plist::Value::Integer(i) => i
                .as_signed()
                .or(i.as_unsigned().map(|u| u as i64))
                .ok_or("integer out of range".into()),
            plist::Value::Real(r) => Ok(*r as i64),
            plist::Value::Boolean(b) => Ok(i64::from(*b)),
            other => Err(format!("expected an integer, got {other:?}")),
        }
    }
}

impl FromPlist for f64 {
    /// FlexColor writes some reals as `<integer>` (e.g. `Gamma` in FlexFrame presets).
    fn from_plist(v: &plist::Value) -> std::result::Result<Self, String> {
        match v {
            plist::Value::Real(r) => Ok(*r),
            plist::Value::Integer(_) => i64::from_plist(v).map(|i| i as f64),
            other => Err(format!("expected a number, got {other:?}")),
        }
    }
}

impl FromPlist for bool {
    fn from_plist(v: &plist::Value) -> std::result::Result<Self, String> {
        match v {
            plist::Value::Boolean(b) => Ok(*b),
            plist::Value::Integer(_) => i64::from_plist(v).map(|i| i != 0),
            other => Err(format!("expected a boolean, got {other:?}")),
        }
    }
}

impl FromPlist for String {
    fn from_plist(v: &plist::Value) -> std::result::Result<Self, String> {
        v.as_string()
            .map(str::to_owned)
            .ok_or_else(|| format!("expected a string, got {v:?}"))
    }
}

impl<T: FromPlist> FromPlist for Vec<T> {
    fn from_plist(v: &plist::Value) -> std::result::Result<Self, String> {
        v.as_array()
            .ok_or_else(|| format!("expected an array, got {v:?}"))?
            .iter()
            .map(T::from_plist)
            .collect()
    }
}

/// Encoding to a `plist::Value` (see `FromPlist` for why serde is not used).
pub trait ToPlist {
    fn to_plist(&self) -> plist::Value;
}

impl ToPlist for i64 {
    fn to_plist(&self) -> plist::Value {
        plist::Value::Integer((*self).into())
    }
}

impl ToPlist for f64 {
    fn to_plist(&self) -> plist::Value {
        plist::Value::Real(*self)
    }
}

impl ToPlist for bool {
    fn to_plist(&self) -> plist::Value {
        plist::Value::Boolean(*self)
    }
}

impl ToPlist for String {
    fn to_plist(&self) -> plist::Value {
        plist::Value::String(self.clone())
    }
}

impl<T: ToPlist> ToPlist for Vec<T> {
    fn to_plist(&self) -> plist::Value {
        plist::Value::Array(self.iter().map(T::to_plist).collect())
    }
}

fn take<T: FromPlist>(
    d: &mut plist::Dictionary,
    key: &str,
) -> std::result::Result<Option<T>, String> {
    d.remove(key)
        .map(|v| T::from_plist(&v).map_err(|e| format!("{key}: {e}")))
        .transpose()
}

/// A plist dictionary type: `req` keys default when absent, `opt` keys are `Option`s, unknown
/// keys land in `extra` and are written back.
macro_rules! plist_struct {
    ($(#[$sm:meta])* $name:ident {
        req { $($(#[$rm:meta])* $rf:ident : $rty:ty = $rk:literal),* $(,)? }
        opt { $($(#[$om:meta])* $of:ident : $oty:ty = $ok:literal),* $(,)? }
    }) => {
        $(#[$sm])*
        #[derive(Clone, Debug, Default, PartialEq)]
        pub struct $name {
            $( $(#[$rm])* pub $rf: $rty, )*
            $( $(#[$om])* pub $of: Option<$oty>, )*
            pub extra: Extra,
        }

        impl ToPlist for $name {
            fn to_plist(&self) -> plist::Value {
                let mut d = plist::Dictionary::new();
                for (k, v) in &self.extra {
                    d.insert(k.clone(), v.clone());
                }
                $( d.insert($rk.into(), self.$rf.to_plist()); )*
                $( if let Some(v) = &self.$of { d.insert($ok.into(), v.to_plist()); } )*
                d.sort_keys();
                plist::Value::Dictionary(d)
            }
        }

        impl FromPlist for $name {
            fn from_plist(v: &plist::Value) -> std::result::Result<Self, String> {
                let mut d = v.as_dictionary().ok_or(concat!(stringify!($name), " is not a dictionary"))?.clone();
                Ok($name {
                    $( $rf: take(&mut d, $rk)?.unwrap_or_default(), )*
                    $( $of: take(&mut d, $ok)?, )*
                    extra: d.into_iter().collect(),
                })
            }
        }
    };
}

plist_struct! {
    CurvePoint {
        req {
            x: i64 = "X",
            y: i64 = "Y",
            /// Stored but unused by FlexColor's evaluator.
            dy: f64 = "DY",
        }
        opt {}
    }
}

plist_struct! {
    Gradation {
        req { points: Vec<CurvePoint> = "Points" }
        opt {}
    }
}

impl Gradation {
    pub fn identity() -> Gradation {
        Gradation {
            points: vec![
                CurvePoint {
                    x: 0,
                    y: 0,
                    dy: 1.0,
                    extra: Extra::new(),
                },
                CurvePoint {
                    x: 255,
                    y: 255,
                    dy: 1.0,
                    extra: Extra::new(),
                },
            ],
            extra: Extra::new(),
        }
    }
}

/// Film type: 0 positive, 1 color negative, 2 B&W negative. FlexColor has no B&W positive film
/// type: a B&W slide is a positive (0) with a gray Mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilmType {
    Positive,
    ColorNegative,
    BwNegative,
}

plist_struct! {
    /// Correction parameters. Highlight/Shadow are on the 0..16383 scale, arrays of 4 are
    /// `[master, R, G, B]`. See docs/re/image-pipeline.md §I.1 for each key.
    ImageCorrection {
    req {}
    opt {
    apply_cc: bool = "ApplyCC",
    apply_curves: bool = "ApplyCurves",
    apply_dust: bool = "ApplyDust",
    apply_histogram: bool = "ApplyHistogram",
    apply_sliders: bool = "ApplySliders",
    apply_usm: bool = "ApplyUSM",
    apply_color_noise: bool = "ApplyColorNoise",
    auto_highlight: i64 = "AutoHighlight",
    auto_shadow: i64 = "AutoShadow",
    brightness: i64 = "Brightness",
    contrast: i64 = "Contrast",
    lightness: i64 = "Lightness",
    saturation: i64 = "Saturation",
    color_corr: Vec<i64> = "ColorCorr",
    convert: bool = "Convert",
    dot_color: Vec<i64> = "DotColor",
    dust_level: i64 = "DustLevel",
    embed_profile: bool = "EmbedProfile",
    end_points: Vec<i64> = "EndPoints",
    enhanced_shadow: bool = "EnhancedShadow",
    film_type: i64 = "FilmType",
    gamma: f64 = "Gamma",
    gradations: Vec<Gradation> = "Gradations",
    gray: Vec<i64> = "Gray",
    highlight: Vec<i64> = "Highlight",
    shadow: Vec<i64> = "Shadow",
    mode: i64 = "Mode",
    remove_cast_highlight: bool = "RemoveCastHighlight",
    remove_cast_shadow: bool = "RemoveCastShadow",
    soft_proof: bool = "SoftProof",
    threshold: i64 = "Threshold",
    usm_amount: i64 = "USMAmount",
    usm_col_factor: Vec<i64> = "USMColFactor",
    usm_dark_limit: i64 = "USMDarkLimit",
    usm_noise_limit: i64 = "USMNoiseLimit",
    usm_radius: i64 = "USMRadius",
    color_noise_radius: i64 = "ColorNoiseRadius",
    }
    }
}

fn arr4(v: &Option<Vec<i64>>, default: i64) -> [i64; 4] {
    let mut out = [default; 4];
    if let Some(v) = v {
        for (o, x) in out.iter_mut().zip(v) {
            *o = *x;
        }
    }
    out
}

impl ImageCorrection {
    /// Our default for positives: FlexColor's shipped "RGB standard" levels, no extras.
    pub fn positive() -> ImageCorrection {
        ImageCorrection {
            film_type: Some(0),
            gamma: Some(2.0),
            highlight: Some(vec![14400; 4]),
            shadow: Some(vec![960; 4]),
            ..Default::default()
        }
    }

    /// Color negative starting point; real levels come from auto levels on the preview.
    pub fn color_negative() -> ImageCorrection {
        ImageCorrection {
            film_type: Some(1),
            gamma: Some(2.0),
            saturation: Some(15),
            ..Default::default()
        }
    }

    pub fn bw_negative() -> ImageCorrection {
        ImageCorrection {
            film_type: Some(2),
            gamma: Some(2.0),
            mode: Some(2),
            ..Default::default()
        }
    }

    /// A B&W positive: FlexColor's positive with Mode 2 (Gray 8), as it would store one.
    pub fn bw_positive() -> ImageCorrection {
        ImageCorrection {
            mode: Some(2),
            ..ImageCorrection::positive()
        }
    }

    pub fn film(&self) -> FilmType {
        match self.film_type.unwrap_or(0) {
            1 => FilmType::ColorNegative,
            2 => FilmType::BwNegative,
            _ => FilmType::Positive,
        }
    }

    // Accessors with FlexColor's reset defaults (`ResetCorrection` 0x2eca88) for absent keys.
    pub fn apply_cc(&self) -> bool {
        self.apply_cc.unwrap_or(true)
    }
    pub fn apply_curves(&self) -> bool {
        self.apply_curves.unwrap_or(true)
    }
    pub fn apply_histogram(&self) -> bool {
        self.apply_histogram.unwrap_or(true)
    }
    pub fn apply_sliders(&self) -> bool {
        self.apply_sliders.unwrap_or(true)
    }
    pub fn apply_usm(&self) -> bool {
        self.apply_usm.unwrap_or(true)
    }
    pub fn gamma(&self) -> f64 {
        self.gamma.unwrap_or(2.0)
    }
    pub fn highlight4(&self) -> [i64; 4] {
        arr4(&self.highlight, 16383)
    }
    pub fn shadow4(&self) -> [i64; 4] {
        arr4(&self.shadow, 1024)
    }
    pub fn gray4(&self) -> [i64; 4] {
        arr4(&self.gray, 128)
    }
    pub fn mode(&self) -> i64 {
        self.mode.unwrap_or(0)
    }
    /// Whether the output Mode is single-channel: 2 Gray 8, 3 line art, 5 Gray 16.
    pub fn is_gray(&self) -> bool {
        matches!(self.mode(), 2 | 3 | 5)
    }

    pub fn dot_color(&self) -> [i64; 14] {
        let mut d = [0i64; 14];
        d[7..].fill(255);
        if let Some(v) = &self.dot_color {
            for (o, x) in d.iter_mut().zip(v) {
                *o = *x;
            }
        }
        d
    }

    pub fn end_points(&self) -> [i64; 2] {
        let v = self.end_points.as_deref().unwrap_or(&[1, 1]);
        [
            v.first().copied().unwrap_or(1),
            v.get(1).copied().unwrap_or(1),
        ]
    }

    pub fn color_corr(&self) -> [i64; 36] {
        let mut cc = [0i64; 36];
        if let Some(v) = &self.color_corr {
            for (o, x) in cc.iter_mut().zip(v) {
                *o = *x;
            }
        }
        cc
    }

    /// Gradation curve `i` (0 master, 1..3 RGB, 4..6 CMY), identity when absent.
    pub fn gradation(&self, i: usize) -> Gradation {
        self.gradations
            .as_ref()
            .and_then(|g| g.get(i))
            .cloned()
            .unwrap_or_else(Gradation::identity)
    }

    /// Overlays the keys present in a partial tool preset (Sharpness, Histogram, ...) onto self.
    pub fn merge(&mut self, preset: &ImageCorrection) -> Result<()> {
        let plist::Value::Dictionary(mut mine) = self.to_plist() else {
            unreachable!()
        };
        let plist::Value::Dictionary(theirs) = preset.to_plist() else {
            unreachable!()
        };
        for (k, v) in theirs {
            mine.insert(k, v);
        }
        *self =
            ImageCorrection::from_plist(&plist::Value::Dictionary(mine)).map_err(Error::Format)?;
        Ok(())
    }
}

plist_struct! {
    /// Scan geometry and capture settings. Crop values are millimeters (docs/re/3f-format.md §7.2).
    ImageDescription {
        req {

        }
        opt {
            frame: i64 = "Frame",
            resolution: i64 = "Resolution",
            zoom: f64 = "Zoom",
            mirror: bool = "Mirror",
            rotation: i64 = "Rotation",
            crop_left: f64 = "CropLeft",
            crop_top: f64 = "CropTop",
            crop_right: f64 = "CropRight",
            crop_bottom: f64 = "CropBottom",
            auto_focus: bool = "AutoFocus"
        }
    }
}

plist_struct! {
    ImageSetting {
        req {
            correction: ImageCorrection = "ImageCorrection"
        }
        opt {
            name: String = "Name",
            info: String = "Info",
            flags: i64 = "Flags",
            description: ImageDescription = "ImageDescription"
        }
    }
}

impl ImageSetting {
    pub fn new(name: &str, correction: ImageCorrection) -> ImageSetting {
        ImageSetting {
            name: Some(name.into()),
            correction,
            ..Default::default()
        }
    }

    /// Loads a FlexColor preset: a full `{ImageSetting: {...}}` file, or a partial tool preset
    /// whose keys are ImageCorrection keys.
    pub fn load_preset(path: &Path) -> Result<ImageSetting> {
        let value = plist::Value::from_file(path)?;
        let dict = value
            .as_dictionary()
            .ok_or_else(|| Error::Format("preset is not a dictionary".into()))?;
        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned());
        if let Some(inner) = dict.get("ImageSetting") {
            let mut s = ImageSetting::from_plist(inner).map_err(Error::Format)?;
            if s.name.as_deref().is_none_or(str::is_empty) {
                s.name = name;
            }
            return Ok(s);
        }
        let correction = ImageCorrection::from_plist(&value).map_err(Error::Format)?;
        Ok(ImageSetting {
            name,
            correction,
            ..Default::default()
        })
    }
}

plist_struct! {
    /// Our own block, stored next to FlexColor's keys in tag 0xC519.
    ScanMetadata {
        req {
            /// Bumped when the meaning of stored pixel data changes.
            format_version: i64 = "FormatVersion",
            /// How IFD0 samples relate to linear scanner values (`document::ENCODING_SQRT16`).
            encoding: String = "Encoding",
            /// True optical resolution of the stored pixels.
            dpi: f64 = "DPI",
            software: String = "Software"
        }
        opt {
            scanner: String = "Scanner",
            serial: String = "Serial",
            frame_name: String = "FrameName",
            take: i64 = "Take",
            field_width_cm: f64 = "FieldWidthCm",
            integration_time: i64 = "IntegrationTime",
            /// Scanner dark noise (14-bit units), used by EnhancedShadow and USM.
            dark_std_dev: f64 = "DarkStdDev",
            /// Value open film base was calibrated to; values above 16383 clipped at scan time.
            white_target: f64 = "WhiteTarget"
        }
    }
}

plist_struct! {
    /// The tag 0xC519 plist: `{CurrentIx, ImageSettings, [Flexdrum]}`.
    SettingsList {
        req {
            current_ix: i64 = "CurrentIx",
            settings: Vec<ImageSetting> = "ImageSettings"
        }
        opt {
            /// Our own block; FlexColor ignores it.
            metadata: ScanMetadata = "Flexdrum"
        }
    }
}

/// Files written before the project was named Flexdrum used `FlexRebuild` keys; read them as the
/// current ones.
fn rename_legacy_keys(v: &mut plist::Value) {
    let Some(d) = v.as_dictionary_mut() else {
        return;
    };
    if let Some(m) = d.remove("FlexRebuild") {
        if !d.contains_key("Flexdrum") {
            d.insert("Flexdrum".into(), m);
        }
    }
    if let Some(list) = d.get_mut("ImageSettings").and_then(|l| l.as_array_mut()) {
        for s in list.iter_mut().filter_map(|s| s.as_dictionary_mut()) {
            if let Some(e) = s.remove("FlexRebuildEngine") {
                if !s.contains_key("FlexdrumEngine") {
                    s.insert("FlexdrumEngine".into(), e);
                }
            }
        }
    }
}

impl SettingsList {
    pub fn current(&self) -> Option<&ImageSetting> {
        let n = self.settings.len();
        (n > 0).then(|| &self.settings[(self.current_ix.max(0) as usize).min(n - 1)])
    }

    pub fn current_mut(&mut self) -> Option<&mut ImageSetting> {
        let n = self.settings.len();
        (n > 0).then(|| &mut self.settings[(self.current_ix.max(0) as usize).min(n - 1)])
    }

    pub fn to_xml(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        self.to_plist().to_writer_xml(&mut out)?;
        Ok(out)
    }

    pub fn from_xml(bytes: &[u8]) -> Result<SettingsList> {
        let mut v = plist::Value::from_reader(std::io::Cursor::new(bytes))?;
        rename_legacy_keys(&mut v);
        SettingsList::from_plist(&v).map_err(Error::Format)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shipped_settings() -> Option<std::path::PathBuf> {
        let d = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/flexcolor48/FlexColor.app/Contents/Resources/Settings");
        d.is_dir().then_some(d)
    }

    fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "xml") {
                out.push(p);
            }
        }
    }

    #[test]
    fn round_trip_keeps_unknown_keys() {
        let mut c = ImageCorrection::positive();
        c.extra
            .insert("InputProfile".into(), plist::Value::String("x".into()));
        let list = SettingsList {
            settings: vec![ImageSetting::new("a", c)],
            ..Default::default()
        };
        let back = SettingsList::from_xml(&list.to_xml().unwrap()).unwrap();
        assert_eq!(back, list);
    }

    /// Every preset shipped with FlexColor 4.8.13 decodes (when the vendor bundle is extracted).
    #[test]
    fn shipped_presets_decode() {
        let Some(dir) = shipped_settings() else {
            return;
        };
        let mut files = Vec::new();
        walk(&dir, &mut files);
        assert!(files.len() > 100);
        for f in &files {
            let s = ImageSetting::load_preset(f).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
            let back = ImageSetting::from_plist(&s.to_plist()).unwrap();
            assert_eq!(back, s, "{}", f.display());
        }
        let neg = files
            .iter()
            .find(|f| f.ends_with("Standard Negative/Negative RGB standard.xml"))
            .unwrap();
        let s = ImageSetting::load_preset(neg).unwrap();
        assert_eq!(s.correction.film(), FilmType::ColorNegative);
        assert_eq!(s.correction.highlight4(), [15232, 11072, 14336, 15232]);
    }

    #[test]
    fn film_type_values_keep_their_meaning() {
        let parse = |film: i64, mode: i64| {
            let xml = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
                 <key>FilmType</key><integer>{film}</integer>\
                 <key>Mode</key><integer>{mode}</integer></dict></plist>"
            );
            let v = plist::Value::from_reader(std::io::Cursor::new(xml)).unwrap();
            let c = ImageCorrection::from_plist(&v).unwrap();
            assert_eq!(c.to_plist(), v);
            c
        };
        assert_eq!(parse(0, 0).film(), FilmType::Positive);
        assert_eq!(parse(1, 0).film(), FilmType::ColorNegative);
        assert_eq!(parse(2, 2).film(), FilmType::BwNegative);
        assert_eq!(parse(7, 0).film(), FilmType::Positive);
        assert!(!parse(0, 0).is_gray() && !parse(0, 1).is_gray() && !parse(0, 4).is_gray());
        assert!(parse(0, 2).is_gray() && parse(0, 5).is_gray() && parse(2, 2).is_gray());
        assert_eq!(ImageCorrection::bw_positive().film_type, Some(0));
    }

    #[test]
    fn merge_overlays_partial_preset() {
        let mut c = ImageCorrection::positive();
        let p = ImageCorrection {
            usm_amount: Some(100),
            ..Default::default()
        };
        c.merge(&p).unwrap();
        assert_eq!(c.usm_amount, Some(100));
        assert_eq!(c.highlight4(), [14400; 4]);
    }
}
