//! FlexColor image settings: the `ImageSetting` dictionaries stored in 3F tag 0xC519 and in the
//! preset files under `FlexColor.app/Contents/Resources/Settings` (docs/re/3f-format.md §7.2,
//! docs/re/image-pipeline.md §I.1).
//!
//! Every field is optional so files written by FlexColor, by us, or partial tool presets all
//! decode. Keys this model does not know are kept in `extra` and written back unchanged.

use std::collections::BTreeMap;
use std::path::Path;

use crate::tiff::ByteOrder;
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

/// Cursor over a binary settings body in the file's byte order (docs/re/3f-format.md §7.1).
struct BinReader<'a> {
    b: &'a [u8],
    pos: usize,
    o: ByteOrder,
}

impl<'a> BinReader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).filter(|e| *e <= self.b.len());
        let end = end.ok_or_else(|| Error::Format("binary settings are truncated".into()))?;
        let s = &self.b[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn i8(&mut self) -> Result<i64> {
        Ok(i64::from(self.u8()? as i8))
    }
    fn flag(&mut self) -> Result<bool> {
        Ok(self.u8()? != 0)
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(self.o.read_u16(self.take(2)?))
    }
    fn i16(&mut self) -> Result<i64> {
        Ok(i64::from(self.u16()? as i16))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(self.o.read_u32(self.take(4)?))
    }
    fn f32(&mut self) -> Result<f64> {
        Ok(f64::from(f32::from_bits(self.u32()?)))
    }
    fn cstr(&mut self) -> Result<String> {
        let rest = &self.b[self.pos..];
        let n = rest
            .iter()
            .position(|c| *c == 0)
            .ok_or_else(|| Error::Format("unterminated string in binary settings".into()))?;
        let s = String::from_utf8_lossy(&rest[..n]).into_owned();
        self.pos += n + 1;
        Ok(s)
    }
    /// `WithOffset`: a u32 body length, then the body.
    fn with_offset(&mut self) -> Result<BinReader<'a>> {
        let n = self.u32()? as usize;
        Ok(BinReader {
            b: self.take(n)?,
            pos: 0,
            o: self.o,
        })
    }
}

fn bin_date(r: &mut BinReader) -> Result<plist::Value> {
    let mut r = r.with_offset()?;
    let _version = r.u8()?;
    let year = i64::from(r.u16()?);
    let mut d = plist::Dictionary::new();
    d.insert("Year".into(), year.to_plist());
    for key in ["Month", "Day", "Hour", "Minute", "Second"] {
        d.insert(key.into(), i64::from(r.u8()?).to_plist());
    }
    Ok(plist::Value::Dictionary(d))
}

fn bin_curve(r: &mut BinReader) -> Result<Gradation> {
    if r.u16()? != 3 {
        return Err(Error::Format(
            "binary settings: expected a point curve".into(),
        ));
    }
    let _version = r.u8()?;
    let n = r.i16()?;
    if !(0..=10).contains(&n) {
        return Err(Error::Format(format!("binary settings: {n} curve points")));
    }
    let mut points = Vec::new();
    for _ in 0..n {
        points.push(CurvePoint {
            x: i64::from(r.u8()?),
            y: i64::from(r.u8()?),
            dy: r.f32()?,
            extra: Extra::new(),
        });
    }
    r.i16()?;
    Ok(Gradation {
        points,
        extra: Extra::new(),
    })
}

/// `CImageCorrection::WriteTo` version 11 (§7.3), up to the fields the model has. Shadow and
/// highlight were stored as `value >> 6`, so they come back on the 14-bit scale with the low 6 bits
/// lost. Stops after Lightness: later fields (film curve, dust) are not read.
#[allow(clippy::field_reassign_with_default)]
fn bin_correction(r: &mut BinReader) -> Result<ImageCorrection> {
    let version = r.u8()?;
    if version != 11 {
        return Err(Error::Format(format!(
            "binary settings: ImageCorrection version {version} is not supported"
        )));
    }
    let mut c = ImageCorrection::default();
    c.gradations = Some((0..7).map(|_| bin_curve(r)).collect::<Result<Vec<_>>>()?);
    c.contrast = Some(r.i8()?);
    c.brightness = Some(r.i8()?);
    c.gamma = Some(r.f32()?);
    let (mut shadow, mut gray, mut highlight) = (vec![], vec![], vec![]);
    for _ in 0..4 {
        shadow.push(i64::from(r.u8()?) << 6);
        gray.push(i64::from(r.u8()?));
        highlight.push(i64::from(r.u8()?) << 6);
    }
    (c.shadow, c.gray, c.highlight) = (Some(shadow), Some(gray), Some(highlight));
    c.color_corr = Some((0..36).map(|_| r.i16()).collect::<Result<_>>()?);
    c.apply_cc = Some(r.flag()?);
    c.usm_amount = Some(r.i16()?);
    c.usm_dark_limit = Some(r.i16()?);
    c.usm_radius = Some(r.i16()?);
    c.auto_shadow = Some(r.i8()?);
    c.auto_highlight = Some(r.i8()?);
    c.remove_cast_shadow = Some(r.flag()?);
    c.remove_cast_highlight = Some(r.flag()?);
    // Two groups of {0, 3 DotColor bytes, EndPoint}. DotColor's byte mapping is unconfirmed.
    let mut end_points = Vec::new();
    for _ in 0..2 {
        r.take(4)?;
        end_points.push(i64::from(r.u8()?));
    }
    c.end_points = Some(end_points);
    c.convert = Some(r.flag()?);
    r.cstr()?;
    r.cstr()?;
    c.soft_proof = Some(r.flag()?);
    c.film_type = Some(i64::from(r.u8()?));
    c.apply_usm = Some(r.flag()?);
    c.mode = Some(i64::from(r.u8()?));
    c.saturation = Some(r.i16()?);
    c.threshold = Some(r.i16()?);
    c.usm_noise_limit = Some(i64::from(r.u8()?));
    c.usm_col_factor = Some((0..3).map(|_| r.i16()).collect::<Result<_>>()?);
    c.enhanced_shadow = Some(r.flag()?);
    c.embed_profile = Some(r.flag()?);
    r.take(3 * 6)?; // vRef (i16) and parID (i32) of the input, RGB and CMYK profiles
    r.cstr()?;
    c.lightness = Some(r.i16()?);
    Ok(c)
}

/// `CImageDescription::WriteTo` version 11 (§7.3).
#[allow(clippy::field_reassign_with_default)]
fn bin_description(r: &mut BinReader) -> Result<ImageDescription> {
    let version = r.u8()?;
    if version != 11 {
        return Err(Error::Format(format!(
            "binary settings: ImageDescription version {version} is not supported"
        )));
    }
    let mut d = ImageDescription::default();
    d.frame = Some(i64::from(r.u8()?));
    d.mirror = Some(r.flag()?);
    d.resolution = Some(i64::from(r.u16()?));
    r.take(3)?; // Descreen, metric units flag, unused flag
    r.take(1)?; // AdaptiveLight
    d.zoom = Some(r.f32()?);
    d.crop_left = Some(r.f32()?);
    d.crop_top = Some(r.f32()?);
    d.crop_right = Some(r.f32()?);
    d.crop_bottom = Some(r.f32()?);
    r.take(1)?;
    d.rotation = Some(r.i16()?);
    r.take(1 + 2 + 2 + 1 + 4)?; // CaptureType, Exposure, Aperture, ResizeLevel, ISO
    d.auto_focus = Some(r.flag()?);
    Ok(d)
}

fn bin_setting(r: &mut BinReader) -> Result<ImageSetting> {
    let _version = r.u8()?;
    let mut s = ImageSetting {
        name: Some(r.cstr()?),
        info: Some(r.cstr()?),
        flags: Some(i64::from(r.u32()?)),
        ..Default::default()
    };
    s.extra.insert("Created".into(), bin_date(r)?);
    s.extra.insert("Modified".into(), bin_date(r)?);
    s.correction = bin_correction(&mut r.with_offset()?)?;
    s.description = Some(bin_description(&mut r.with_offset()?)?);
    Ok(s)
}

impl SettingsList {
    /// Decodes the binary settings of tag 0xB4C5 (§7.3), the fallback for files without the XML
    /// tag 0xC519. Only FlexColor 4.x layout (version 11 bodies) is understood; the binary form
    /// lacks the newer curve, histogram and slider switches, which stay at their defaults.
    pub fn from_binary(o: ByteOrder, bytes: &[u8]) -> Result<SettingsList> {
        let mut r = BinReader {
            b: bytes,
            pos: 0,
            o,
        };
        let current_ix = i64::from(r.u32()?);
        let count = r.u32()?;
        let mut settings = Vec::new();
        for _ in 0..count {
            settings.push(bin_setting(&mut r.with_offset()?)?);
        }
        Ok(SettingsList {
            current_ix,
            settings,
            ..Default::default()
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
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

    fn with_len(body: Vec<u8>) -> Vec<u8> {
        let mut v = (body.len() as u32).to_be_bytes().to_vec();
        v.extend(body);
        v
    }

    fn cstr(s: &str) -> Vec<u8> {
        let mut v = s.as_bytes().to_vec();
        v.push(0);
        v
    }

    /// One version 11 `CImageSetting` body, big-endian, following §7.3 field by field.
    fn binary_setting(name: &str, film: u8, mode: u8) -> Vec<u8> {
        let date = || with_len(vec![1, 0x07, 0xEA, 12, 5, 10, 30, 15, 0]);
        let mut c = vec![11u8];
        for _ in 0..7 {
            c.extend(3u16.to_be_bytes());
            c.push(1);
            c.extend(2i16.to_be_bytes());
            for (x, y) in [(0u8, 0u8), (255, 255)] {
                c.extend([x, y]);
                c.extend(1.0f32.to_bits().to_be_bytes());
            }
            c.extend(0xBAi16.to_be_bytes());
        }
        c.extend([(-3i8) as u8, 4]);
        c.extend(2.0f32.to_bits().to_be_bytes());
        for i in 0..4u8 {
            c.extend([15 + i, 128, 225]);
        }
        for i in 0..36i16 {
            c.extend((i - 5).to_be_bytes());
        }
        c.push(1); // ApplyCC
        for v in [120i16, 7, 3] {
            c.extend(v.to_be_bytes());
        }
        c.extend([(-2i8) as u8, 9, 1, 0]);
        c.extend([0, 1, 2, 3, 1, 0, 4, 5, 6, 0]); // two DotColor groups, EndPoints 1 and 0
        c.push(1); // Convert
        c.extend(cstr("Flextight Input"));
        c.extend(cstr("Adobe RGB"));
        c.extend([0, film, 1, mode]); // SoftProof, FilmType, ApplyUSM, Mode
        for v in [15i16, 77] {
            c.extend(v.to_be_bytes());
        }
        c.push(40); // USMNoiseLimit
        for v in [100i16, 90, 80] {
            c.extend(v.to_be_bytes());
        }
        c.extend([1, 0]); // EnhancedShadow, EmbedProfile
        c.extend([0; 18]); // profile vRef and parID
        c.extend(cstr("CMYK"));
        c.extend((-12i16).to_be_bytes()); // Lightness
        c.extend([0; 40]); // later fields this reader ignores

        let mut d = vec![11u8, 3, 1];
        d.extend(3200u16.to_be_bytes());
        d.extend([0, 1, 0, 0]);
        for v in [100.0f32, 1.5, 2.5, 30.0, 20.0] {
            d.extend(v.to_bits().to_be_bytes());
        }
        d.push(0);
        d.extend(2i16.to_be_bytes());
        d.push(5);
        d.extend([0; 4]);
        d.push(0);
        d.extend(0f32.to_bits().to_be_bytes());
        d.push(1); // AutoFocus
        d.extend(0i16.to_be_bytes());

        let mut body = vec![11u8];
        body.extend(cstr(name));
        body.extend(cstr("note"));
        body.extend(7u32.to_be_bytes());
        body.extend(date());
        body.extend(date());
        body.extend(with_len(c));
        body.extend(with_len(d));
        body
    }

    /// Tag 0xB4C5 payload with two settings and CurrentIx 1.
    pub(crate) fn binary_fixture() -> Vec<u8> {
        let mut out = 1u32.to_be_bytes().to_vec();
        out.extend(2u32.to_be_bytes());
        out.extend(with_len(binary_setting("First", 0, 0)));
        out.extend(with_len(binary_setting("Second", 1, 2)));
        out
    }

    #[test]
    fn binary_settings_decode() {
        let list = SettingsList::from_binary(ByteOrder::Big, &binary_fixture()).unwrap();
        assert_eq!((list.current_ix, list.settings.len()), (1, 2));
        assert_eq!(list.settings[0].name.as_deref(), Some("First"));
        let s = list.current().unwrap();
        assert_eq!(s.name.as_deref(), Some("Second"));
        assert_eq!(s.info.as_deref(), Some("note"));
        assert_eq!(s.flags, Some(7));
        let c = &s.correction;
        assert_eq!(c.film(), FilmType::ColorNegative);
        assert_eq!(c.mode, Some(2));
        assert_eq!(
            (c.contrast, c.brightness, c.gamma),
            (Some(-3), Some(4), Some(2.0))
        );
        assert_eq!(c.shadow4(), [960, 1024, 1088, 1152]);
        assert_eq!(c.highlight4(), [14400; 4]);
        assert_eq!(c.gray4(), [128; 4]);
        assert_eq!(c.color_corr()[0], -5);
        assert_eq!(c.color_corr()[35], 30);
        assert_eq!(
            (c.usm_amount, c.usm_dark_limit, c.usm_radius),
            (Some(120), Some(7), Some(3))
        );
        assert_eq!((c.auto_shadow, c.auto_highlight), (Some(-2), Some(9)));
        assert_eq!(c.end_points(), [1, 0]);
        assert_eq!(
            (c.saturation, c.threshold, c.lightness),
            (Some(15), Some(77), Some(-12))
        );
        assert_eq!(c.usm_col_factor, Some(vec![100, 90, 80]));
        assert_eq!(c.enhanced_shadow, Some(true));
        assert_eq!(c.gradation(3).points.len(), 2);
        let d = s.description.as_ref().unwrap();
        assert_eq!(
            (d.frame, d.resolution, d.rotation),
            (Some(3), Some(3200), Some(2))
        );
        assert_eq!(
            (d.crop_left, d.crop_bottom, d.zoom),
            (Some(1.5), Some(20.0), Some(100.0))
        );
        assert_eq!(d.mirror, Some(true));
        let year = s.extra["Created"].as_dictionary().unwrap()["Year"].clone();
        assert_eq!(year, 2026i64.to_plist());
        // The decoded list survives the XML round trip.
        let back = SettingsList::from_xml(&list.to_xml().unwrap()).unwrap();
        assert_eq!(back, list);
    }

    #[test]
    fn binary_settings_reject_damage() {
        let good = binary_fixture();
        for cut in [0, 7, 40, good.len() - 1] {
            assert!(SettingsList::from_binary(ByteOrder::Big, &good[..cut]).is_err());
        }
        let mut old = good.clone();
        // Correction version byte: header 8, setting length 4, setting version 1, two names 11,
        // flags 4, two dates 26, correction length 4.
        let at = 8 + 4 + 1 + 6 + 5 + 4 + 13 + 13 + 4;
        assert_eq!(old[at], 11);
        old[at] = 5;
        assert!(SettingsList::from_binary(ByteOrder::Big, &old).is_err());
    }
}
