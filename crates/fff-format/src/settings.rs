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

/// The key Flexdrum up to 0.1.2 wrote for the color noise filter's switch. FlexColor never knew
/// it: its own is `ApplyCNFilter`.
const OLD_COLOR_NOISE_KEY: &str = "ApplyColorNoise";

/// Moves [`OLD_COLOR_NOISE_KEY`] to FlexColor's key. It wins over FlexColor's when a file has
/// both, because Flexdrum rendered the picture by it and kept FlexColor's unread.
fn rename_old_keys(d: &mut plist::Dictionary) {
    if let Some(v) = d.remove(OLD_COLOR_NOISE_KEY) {
        d.insert("ApplyCNFilter".into(), v);
    }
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
                rename_old_keys(&mut d);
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
    /// The color noise filter's switch: FlexColor's `_kKeyApplyColorNoise`, whose string is
    /// this. Flexdrum 0.1 wrote [`OLD_COLOR_NOISE_KEY`]; the decoder still reads it.
    apply_color_noise: bool = "ApplyCNFilter",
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
    /// The input profile's name (e.g. "Flextight Input"), empty when the setting names none.
    pub fn input_profile(&self) -> String {
        profile_of(&self.extra, "InputProfile").0
    }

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
    /// Scan geometry and capture settings. Crop values are centimeters within the stored image (docs/re/3f-format.md §7.2).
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

/// Prefix of the setting keys Flexdrum adds next to FlexColor's (engine, gray mix, skew, ...).
/// FlexColor ignores them; the strict 3F flavor drops them.
pub const FLEXDRUM_KEY_PREFIX: &str = "Flexdrum";

/// The setting with only FlexColor's own keys: every `Flexdrum*` key is removed from `extra`.
pub fn flexcolor_setting(s: &ImageSetting) -> ImageSetting {
    let mut s = s.clone();
    s.extra.retain(|k, _| !k.starts_with(FLEXDRUM_KEY_PREFIX));
    s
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
        Ok(ImageSetting::read_preset(path)?.0)
    }

    /// [`ImageSetting::load_preset`], and whether the file holds a whole setting (false: the keys
    /// of one tool).
    pub fn read_preset(path: &Path) -> Result<(ImageSetting, bool)> {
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
            return Ok((s, true));
        }
        let correction = ImageCorrection::from_plist(&value).map_err(Error::Format)?;
        let s = ImageSetting {
            name,
            correction,
            ..Default::default()
        };
        Ok((s, false))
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
    if let Some(m) = d.remove("FlexRebuild")
        && !d.contains_key("Flexdrum")
    {
        d.insert("Flexdrum".into(), m);
    }
    if let Some(list) = d.get_mut("ImageSettings").and_then(|l| l.as_array_mut()) {
        for s in list.iter_mut().filter_map(|s| s.as_dictionary_mut()) {
            if let Some(e) = s.remove("FlexRebuildEngine")
                && !s.contains_key("FlexdrumEngine")
            {
                s.insert("FlexdrumEngine".into(), e);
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

// Binary settings: tag 0xB4C5 (a list of `CImageSetting` bodies) and the legacy tag 0xB4C0 (one
// bare correction and description), docs/re/3f-format.md §7.3 and §7.4. The layout follows
// FlexColor's `ReadFrom`/`WriteTo` methods field by field, including the version gates of older
// bodies. Fields that only exist in the binary form (film curve compensation, OptimizeBW, the
// description's unit and extended white flags, curve selection) are not kept: FlexColor 4.8 itself
// drops them when it reads the XML tag, and the writer emits FlexColor's defaults for them.

/// Current stream versions FlexColor 4.8 writes (`GetCurrentVersion`).
const CORRECTION_VERSION: u8 = 11;
const DESCRIPTION_VERSION: u8 = 11;
const SETTING_VERSION: u8 = 1;
const DATE_VERSION: u8 = 1;
const CURVE_VERSION: u8 = 1;
/// `CStream::WriteStreamable` class type of a `CPointCurve`.
const POINT_CURVE_CLASS: u16 = 3;
/// `CPointCurve` holds at most this many points.
const MAX_CURVE_POINTS: usize = 10;
/// FlexColor reads strings into 256-byte buffers.
const MAX_STRING: usize = 255;
/// DotColor holds 7 entries per tone (highlight, shadow); the binary form stores the first 3 of
/// each (`WriteTo` 0x2ea618 walks `this + 0x1f3` and `this + 0x1fa`, XML indices 0..3 and 7..10).
const DOT_COLOR_BINARY: [usize; 6] = [0, 1, 2, 7, 8, 9];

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
    fn i32(&mut self) -> Result<i64> {
        Ok(i64::from(self.u32()? as i32))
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

/// The mirror of `BinReader`: FlexColor's `CStream` writes in the file's byte order.
struct BinWriter {
    b: Vec<u8>,
    o: ByteOrder,
}

impl BinWriter {
    fn new(o: ByteOrder) -> BinWriter {
        BinWriter { b: Vec::new(), o }
    }
    fn u8(&mut self, v: i64) {
        self.b.push(v as u8);
    }
    fn flag(&mut self, v: bool) {
        self.b.push(u8::from(v));
    }
    fn i16(&mut self, v: i64) {
        self.b.extend(self.o.u16(v as u16));
    }
    fn u32(&mut self, v: i64) {
        self.b.extend(self.o.u32(v as u32));
    }
    fn f32(&mut self, v: f64) {
        self.b.extend(self.o.u32((v as f32).to_bits()));
    }
    /// A C string, cut to what FlexColor's 256-byte read buffers hold.
    fn cstr(&mut self, s: &str) {
        let mut n = s.len().min(MAX_STRING);
        while !s.is_char_boundary(n) {
            n -= 1;
        }
        self.b.extend(s[..n].bytes().filter(|c| *c != 0));
        self.b.push(0);
    }
    /// `WithOffset`: the body length, then the body.
    fn with_offset(&mut self, body: BinWriter) {
        self.u32(body.b.len() as i64);
        self.b.extend(body.b);
    }
}

fn extra_get<T: FromPlist>(extra: &Extra, key: &str) -> Option<T> {
    extra.get(key).and_then(|v| T::from_plist(v).ok())
}

/// A FlexColor `CFileSpec` as `EncodeTo` stores it in XML: only the name, volume and directory
/// carry information in a 3F.
fn profile_dict(name: &str, vref: i64, par_id: i64) -> plist::Value {
    let mut d = plist::Dictionary::new();
    d.insert("Creator".into(), 0i64.to_plist());
    d.insert("Name".into(), plist::Value::String(name.into()));
    d.insert("ParID".into(), par_id.to_plist());
    d.insert("Path".into(), plist::Value::String(String::new()));
    d.insert("ReadOnly".into(), false.to_plist());
    d.insert("Type".into(), 0i64.to_plist());
    d.insert("VRefNum".into(), vref.to_plist());
    d.insert("streamableVersion".into(), 1i64.to_plist());
    plist::Value::Dictionary(d)
}

/// `(Name, VRefNum, ParID)` of a profile dict in `extra`; empty and zero when absent.
fn profile_of(extra: &Extra, key: &str) -> (String, i64, i64) {
    let Some(d) = extra.get(key).and_then(|v| v.as_dictionary()) else {
        return (String::new(), 0, 0);
    };
    let get = |k: &str| d.get(k).and_then(|v| i64::from_plist(v).ok()).unwrap_or(0);
    let name = d
        .get("Name")
        .and_then(|v| v.as_string())
        .unwrap_or_default();
    (name.to_owned(), get("VRefNum"), get("ParID"))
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

/// `CDateTime::WriteTo` 0x2b9be0: version, u16 year, five bytes, a zero pad byte. An absent date
/// is all zeros, as FlexColor stores an unset Modified.
fn put_date(w: &mut BinWriter, date: Option<&plist::Value>) {
    let field = |k: &str| {
        date.and_then(|v| v.as_dictionary())
            .and_then(|d| d.get(k))
            .and_then(|v| i64::from_plist(v).ok())
            .unwrap_or(0)
    };
    let mut b = BinWriter::new(w.o);
    b.u8(i64::from(DATE_VERSION));
    b.i16(field("Year"));
    for key in ["Month", "Day", "Hour", "Minute", "Second"] {
        b.u8(field(key));
    }
    b.u8(0);
    w.with_offset(b);
}

/// `CStream::ReadStreamable` of a `CPointCurve` (`ReadFrom` 0x2b8042).
fn bin_curve(r: &mut BinReader) -> Result<Gradation> {
    if r.u16()? != POINT_CURVE_CLASS {
        return Err(Error::Format(
            "binary settings: expected a point curve".into(),
        ));
    }
    let _version = r.u8()?;
    let n = r.i16()?;
    if !(0..=MAX_CURVE_POINTS as i64).contains(&n) {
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
    r.i16()?; // selected point, UI state
    Ok(Gradation {
        points,
        extra: Extra::new(),
    })
}

fn put_curve(w: &mut BinWriter, g: &Gradation) -> Result<()> {
    if g.points.len() > MAX_CURVE_POINTS {
        return Err(Error::Format(format!(
            "FlexColor curves hold at most {MAX_CURVE_POINTS} points, this one has {}",
            g.points.len()
        )));
    }
    w.i16(i64::from(POINT_CURVE_CLASS));
    w.u8(i64::from(CURVE_VERSION));
    w.i16(g.points.len() as i64);
    for p in &g.points {
        w.u8(p.x);
        w.u8(p.y);
        w.f32(p.dy);
    }
    w.i16(-1); // no point selected (`CPointCurve::SetDefault`)
    Ok(())
}

/// `CImageCorrection::ReadFrom` 0x2e9842, every version FlexColor 4.8 reads. Fields a version lacks
/// get the values `ReadFrom` assigns. Shadow and highlight were stored as `value >> 6`, so they
/// come back on the 14-bit scale with the low 6 bits lost.
#[allow(clippy::field_reassign_with_default)]
fn bin_correction(r: &mut BinReader) -> Result<ImageCorrection> {
    let v = r.u8()?;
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
    let mut dot = c.dot_color().to_vec();
    let mut end_points = Vec::new();
    for group in DOT_COLOR_BINARY.chunks(3) {
        r.u8()?; // always 0
        for &i in group {
            dot[i] = i64::from(r.u8()?);
        }
        end_points.push(i64::from(r.u8()?));
    }
    c.dot_color = Some(dot);
    c.end_points = Some(end_points);
    c.convert = Some(r.flag()?);
    let mut input = r.cstr()?;
    // `ReadFrom` fixes the spelling of the old default input profile.
    if input == "FlexTight Input" {
        input = "Flextight Input".into();
    }
    let rgb = r.cstr()?;
    c.soft_proof = Some(r.flag()?);
    c.film_type = Some(i64::from(r.u8()?));
    c.apply_usm = Some(r.flag()?);
    // Fields a version lacks keep the constructor's values (`SetDefaultValues` 0x2ecb86).
    (c.mode, c.saturation, c.threshold) = (Some(0), Some(0), Some(128));
    if v >= 2 {
        c.mode = Some(i64::from(r.u8()?));
        c.saturation = Some(r.i16()?);
        c.threshold = Some(i64::from(r.u16()?));
    }
    c.usm_col_factor = Some(vec![100; 3]);
    if v >= 3 {
        c.usm_noise_limit = Some(i64::from(r.u8()?));
        c.usm_col_factor = Some((0..3).map(|_| r.i16()).collect::<Result<_>>()?);
    } else {
        c.usm_noise_limit = Some(0);
        c.usm_radius = Some(10);
    }
    c.enhanced_shadow = Some(if v >= 4 { r.flag()? } else { true });
    // Version 5 added the profile locations and a separate CMYK profile (before, CMYK = RGB).
    let mut specs = [(input, 0, 0), (rgb.clone(), 0, 0), (rgb, 0, 0)];
    if v >= 5 {
        c.embed_profile = Some(r.flag()?);
        for s in &mut specs {
            s.1 = r.i16()?;
            s.2 = r.i32()?;
        }
        specs[2].0 = r.cstr()?;
    } else {
        c.embed_profile = Some(false);
        c.convert = Some(c.mode() == 4);
    }
    c.lightness = Some(if v >= 6 { r.i16()? } else { 0 });
    let mut sliders = [0i64; 6];
    if v >= 7 {
        for s in &mut sliders {
            *s = r.i8()?;
        }
    }
    if v >= 8 {
        r.take(6)?; // FilmMidpoint, FilmShadowComp, FilmHighlightComp: binary only
    }
    if v >= 9 {
        r.u8()?; // OptimizeBW: binary only
    }
    if v >= 10 {
        c.apply_dust = Some(r.flag()?);
        c.dust_level = Some(i64::from(r.u16()? as u8));
    } else {
        c.apply_dust = Some(false);
        c.dust_level = Some(50);
    }
    let gray = if v >= 11 {
        (r.cstr()?, r.i16()?, r.i32()?)
    } else {
        (String::new(), 0, 0)
    };
    for (key, (name, vref, par)) in ["InputProfile", "RGBProfile", "CMYKProfile"]
        .into_iter()
        .zip(&specs)
        .chain(std::iter::once(("GrayProfile", &gray)))
    {
        c.extra.insert(key.into(), profile_dict(name, *vref, *par));
    }
    c.extra
        .insert("GradationSliders".into(), sliders[..3].to_vec().to_plist());
    c.extra.insert(
        "streamableVersion".into(),
        i64::from(CORRECTION_VERSION).to_plist(),
    );
    Ok(c)
}

/// `CImageCorrection::WriteTo` 0x2ea618, version 11. Absent keys take FlexColor's reset values
/// (`ResetSetup` 0x2ec924, `ResetCorrection` 0x2eca88).
fn put_correction(w: &mut BinWriter, c: &ImageCorrection) -> Result<()> {
    w.u8(i64::from(CORRECTION_VERSION));
    for i in 0..7 {
        put_curve(w, &c.gradation(i))?;
    }
    w.u8(c.contrast.unwrap_or(0));
    w.u8(c.brightness.unwrap_or(0));
    w.f32(c.gamma());
    let (shadow, gray, highlight) = (c.shadow4(), c.gray4(), c.highlight4());
    for i in 0..4 {
        w.u8(shadow[i].clamp(0, 16383) >> 6);
        w.u8(gray[i]);
        w.u8(highlight[i].clamp(0, 16383) >> 6);
    }
    for v in c.color_corr() {
        w.i16(v);
    }
    w.flag(c.apply_cc());
    w.i16(c.usm_amount.unwrap_or(0));
    w.i16(c.usm_dark_limit.unwrap_or(10));
    w.i16(c.usm_radius.unwrap_or(10));
    w.u8(c.auto_shadow.unwrap_or(0));
    w.u8(c.auto_highlight.unwrap_or(0));
    w.flag(c.remove_cast_shadow.unwrap_or(false));
    w.flag(c.remove_cast_highlight.unwrap_or(false));
    let (dot, end_points) = (c.dot_color(), c.end_points());
    for (group, end) in DOT_COLOR_BINARY.chunks(3).zip(end_points) {
        w.u8(0);
        for &i in group {
            w.u8(dot[i]);
        }
        w.u8(end);
    }
    let [input, rgb, cmyk, gray] = ["InputProfile", "RGBProfile", "CMYKProfile", "GrayProfile"]
        .map(|k| profile_of(&c.extra, k));
    w.flag(c.convert.unwrap_or(false));
    w.cstr(&input.0);
    w.cstr(&rgb.0);
    w.flag(c.soft_proof.unwrap_or(false));
    w.u8(c.film_type.unwrap_or(0));
    w.flag(c.apply_usm());
    w.u8(c.mode());
    w.i16(c.saturation.unwrap_or(0));
    w.i16(c.threshold.unwrap_or(128));
    w.u8(c.usm_noise_limit.unwrap_or(0));
    let col = c.usm_col_factor.as_deref().unwrap_or(&[]);
    for i in 0..3 {
        w.i16(col.get(i).copied().unwrap_or(100));
    }
    w.flag(c.enhanced_shadow.unwrap_or(false));
    w.flag(c.embed_profile.unwrap_or(false));
    for (_, vref, par) in [&input, &rgb, &cmyk] {
        w.i16(*vref);
        w.u32(*par);
    }
    w.cstr(&cmyk.0);
    w.i16(c.lightness.unwrap_or(0));
    let sliders: Vec<i64> = extra_get(&c.extra, "GradationSliders").unwrap_or_default();
    for i in 0..6 {
        // Only the first three are used; the other three are never set by FlexColor.
        w.u8(sliders.get(i).copied().filter(|_| i < 3).unwrap_or(0));
    }
    for _ in 0..3 {
        w.i16(50); // FilmMidpoint, FilmShadowComp, FilmHighlightComp (binary only)
    }
    w.flag(true); // OptimizeBW (binary only)
    w.flag(c.apply_dust.unwrap_or(false));
    w.i16(c.dust_level.unwrap_or(50) & 0xFF);
    w.cstr(&gray.0);
    w.i16(gray.1);
    w.u32(gray.2);
    Ok(())
}

/// `CImageDescription::ReadFrom` 0x2f7b22, every version. Keys our model has no field for go to
/// `extra` under FlexColor's XML names.
#[allow(clippy::field_reassign_with_default)]
fn bin_description(r: &mut BinReader) -> Result<ImageDescription> {
    let v = r.u8()?;
    let mut d = ImageDescription::default();
    let mut put = |k: &str, val: plist::Value| d.extra.insert(k.into(), val);
    put(
        "streamableVersion",
        i64::from(DESCRIPTION_VERSION).to_plist(),
    );
    let frame = i64::from(r.u8()?);
    if v < 4 {
        r.take(2)?;
    }
    let mirror = r.flag()?;
    let resolution = i64::from(r.u16()?);
    put("Descreen", r.i8()?.to_plist());
    r.take(2)?; // unit is cm (binary only), always false
    put("AdaptiveLight", i64::from(r.u8()?).to_plist());
    // Defaults from `SetDefaultValues` 0x2f7aa6 for fields older versions lack.
    let (mut zoom, mut crop) = (100.0, [0.0; 4]);
    let (mut rotation, mut capture, mut exposure, mut aperture) = (0, 0, 12, 9);
    let (mut resize, mut iso, mut auto_focus, mut feeder) = (1, 50.0, true, 1);
    if v >= 2 {
        zoom = r.f32()?;
        for c in &mut crop {
            *c = r.f32()?;
        }
        if v >= 3 {
            r.u8()?; // extended white (binary only)
        }
        if v >= 5 {
            rotation = r.i16()?;
        }
        if v >= 6 {
            capture = i64::from(r.u8()?);
        }
        if v >= 7 {
            exposure = r.i16()?;
            aperture = r.i16()?;
        }
        if v >= 8 {
            resize = r.i8()?;
        }
        if v >= 9 {
            iso = r.f32()?;
        }
        if v >= 10 {
            auto_focus = r.flag()?;
        }
        if v >= 11 {
            feeder = r.i16()?;
        }
    }
    put("CaptureType", capture.to_plist());
    put("Exposure", exposure.to_plist());
    put("Aperture", aperture.to_plist());
    put("ResizeLevel", resize.to_plist());
    put("ISO", iso.to_plist());
    put("FeederPosition", feeder.to_plist());
    d.frame = Some(frame);
    d.mirror = Some(mirror);
    d.resolution = Some(resolution);
    d.zoom = Some(zoom);
    [d.crop_left, d.crop_top, d.crop_right, d.crop_bottom] = crop.map(Some);
    d.rotation = Some(rotation);
    d.auto_focus = Some(auto_focus);
    Ok(d)
}

/// `CImageDescription::WriteTo` 0x2f6dd2, version 11. Absent keys take `SetDefaultValues`.
fn put_description(w: &mut BinWriter, d: Option<&ImageDescription>) {
    let fallback = ImageDescription::default();
    let d = d.unwrap_or(&fallback);
    let int = |k: &str, default: i64| extra_get::<i64>(&d.extra, k).unwrap_or(default);
    w.u8(i64::from(DESCRIPTION_VERSION));
    w.u8(d.frame.unwrap_or(1));
    w.flag(d.mirror.unwrap_or(false));
    w.i16(d.resolution.unwrap_or(300));
    w.u8(int("Descreen", 0));
    w.flag(true); // unit is cm (binary only, default true)
    w.flag(false);
    w.u8(int("AdaptiveLight", 0));
    w.f32(d.zoom.unwrap_or(100.0));
    for c in [d.crop_left, d.crop_top, d.crop_right, d.crop_bottom] {
        w.f32(c.unwrap_or(0.0));
    }
    w.flag(true); // extended white (binary only, default true)
    // `DecodeFrom` reads an XML Rotation of 1 as 0; store what FlexColor would hold.
    w.i16(d.rotation.filter(|r| *r != 1).unwrap_or(0));
    w.u8(int("CaptureType", 0));
    w.i16(int("Exposure", 12));
    w.i16(int("Aperture", 9));
    w.u8(int("ResizeLevel", 1));
    w.f32(extra_get::<f64>(&d.extra, "ISO").unwrap_or(50.0));
    w.flag(d.auto_focus.unwrap_or(true));
    w.i16(int("FeederPosition", 1));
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

/// `CImageSetting::WriteTo` 0x30111c: correction before description.
fn put_setting(w: &mut BinWriter, s: &ImageSetting) -> Result<()> {
    w.u8(i64::from(SETTING_VERSION));
    w.cstr(s.name.as_deref().unwrap_or_default());
    w.cstr(s.info.as_deref().unwrap_or_default());
    w.u32(s.flags.unwrap_or(0));
    put_date(w, s.extra.get("Created"));
    put_date(w, s.extra.get("Modified"));
    let mut c = BinWriter::new(w.o);
    put_correction(&mut c, &s.correction)?;
    w.with_offset(c);
    let mut d = BinWriter::new(w.o);
    put_description(&mut d, s.description.as_ref());
    w.with_offset(d);
    Ok(())
}

impl SettingsList {
    /// Decodes the binary settings of tag 0xB4C5 (§7.3), the fallback for files without the XML
    /// tag 0xC519. Reads every body version FlexColor 4.8 reads; the binary form lacks the newer
    /// switches (ApplyCurves and similar), which stay at their defaults.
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

    /// Decodes the legacy tag 0xB4C0 (§7.4): one correction body followed by one description
    /// body, no list and no lengths. FlexColor names the setting after the file and dates it with
    /// the file's creation time; the caller passes both.
    pub fn from_legacy(
        o: ByteOrder,
        bytes: &[u8],
        name: &str,
        created: Option<plist::Value>,
    ) -> Result<SettingsList> {
        let mut r = BinReader {
            b: bytes,
            pos: 0,
            o,
        };
        let mut s = ImageSetting {
            name: Some(name.into()),
            info: Some(String::new()),
            flags: Some(0),
            correction: bin_correction(&mut r)?,
            ..Default::default()
        };
        s.description = Some(bin_description(&mut r)?);
        if let Some(c) = created {
            s.extra.insert("Created".into(), c);
        }
        Ok(SettingsList {
            current_ix: 0,
            settings: vec![s],
            ..Default::default()
        })
    }

    /// Encodes the list as tag 0xB4C5 (`CRawImageFile::WriteSettings` 0x38435a), without the
    /// padding FlexColor reserves (`binary_tag_size`). Fails only on settings FlexColor cannot
    /// hold, such as a curve with more than 10 points.
    pub fn to_binary(&self, o: ByteOrder) -> Result<Vec<u8>> {
        let mut w = BinWriter::new(o);
        w.u32(self.current_ix);
        w.u32(self.settings.len() as i64);
        for s in &self.settings {
            let mut b = BinWriter::new(o);
            put_setting(&mut b, s)?;
            w.with_offset(b);
        }
        Ok(w.b)
    }
}

/// The tag count FlexColor allocates for binary settings of `len` bytes: its size estimate
/// (`6 + Σ(body + 4)`, two less than the payload) rounded up past the next 200000 bytes, so the
/// list can be rewritten in place.
pub fn binary_tag_size(len: usize) -> usize {
    (len.saturating_sub(2) / 200_000 + 1) * 200_000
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

    #[test]
    fn the_color_noise_switch_uses_flexcolors_key() {
        let decode = |keys: &[(&str, bool)]| {
            let mut d = plist::Dictionary::new();
            for (k, v) in keys {
                d.insert((*k).into(), plist::Value::Boolean(*v));
            }
            ImageCorrection::from_plist(&plist::Value::Dictionary(d)).unwrap()
        };
        let off = decode(&[("ApplyCNFilter", false)]);
        assert_eq!(off.apply_color_noise, Some(false));
        // Written back under FlexColor's key only, from an old Flexdrum file too.
        let old = decode(&[("ApplyCNFilter", true), ("ApplyColorNoise", false)]);
        assert_eq!(old, off);
        let d = old.to_plist().into_dictionary().unwrap();
        assert_eq!(d.get("ApplyCNFilter").unwrap().as_boolean(), Some(false));
        assert!(!d.contains_key("ApplyColorNoise"));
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
        // An older body reads only the fields its version has; the length skips the rest.
        old[at] = 5;
        let list = SettingsList::from_binary(ByteOrder::Big, &old).unwrap();
        assert_eq!(list.settings[0].correction.lightness, Some(0));
        assert_eq!(list.settings[0].correction.mode, Some(0));
    }

    #[test]
    fn binary_settings_round_trip() {
        let list = SettingsList::from_binary(ByteOrder::Big, &binary_fixture()).unwrap();
        let c = &list.settings[0].correction;
        assert_eq!(
            c.dot_color(),
            [1, 2, 3, 0, 0, 0, 0, 4, 5, 6, 255, 255, 255, 255]
        );
        let (name, ..) = profile_of(&c.extra, "RGBProfile");
        assert_eq!(name, "Adobe RGB");
        let bytes = list.to_binary(ByteOrder::Big).unwrap();
        let back = SettingsList::from_binary(ByteOrder::Big, &bytes).unwrap();
        assert_eq!(back, list);
        assert_eq!(back.to_binary(ByteOrder::Big).unwrap(), bytes);
        // Little-endian files (FlexColor on Windows) use the same layout.
        let le = list.to_binary(ByteOrder::Little).unwrap();
        assert_eq!(
            SettingsList::from_binary(ByteOrder::Little, &le).unwrap(),
            list
        );
    }

    /// Settings built in Flexdrum (no FlexColor-only keys) survive the binary form in every field
    /// it holds, and absent keys come back as FlexColor's defaults.
    #[test]
    fn model_settings_survive_the_binary_form() {
        let mut c = ImageCorrection::color_negative();
        c.shadow = Some(vec![448, 448, 4352, 8832]);
        c.highlight = Some(vec![15232, 11072, 14336, 15232]);
        c.gray = Some(vec![128, 94, 92, 90]);
        c.color_corr = Some((0..36).map(|i| i * 3 - 50).collect());
        c.usm_amount = Some(-60);
        c.mode = Some(5);
        c.dot_color = Some(vec![9, 8, 7, 0, 0, 0, 0, 250, 251, 252, 255, 255, 255, 255]);
        c.extra.insert(
            "InputProfile".into(),
            profile_dict("Flextight Input", -1, 17419),
        );
        let mut s = ImageSetting::new("Neg", c);
        s.description = Some(ImageDescription {
            frame: Some(11),
            resolution: Some(3200),
            crop_left: Some(1.5),
            rotation: Some(3),
            ..Default::default()
        });
        let list = SettingsList {
            current_ix: 0,
            settings: vec![s],
            ..Default::default()
        };
        let back =
            SettingsList::from_binary(ByteOrder::Big, &list.to_binary(ByteOrder::Big).unwrap())
                .unwrap();
        let (a, b) = (&list.settings[0], &back.settings[0]);
        assert_eq!(b.name, a.name);
        let (ca, cb) = (&a.correction, &b.correction);
        assert_eq!(cb.shadow4(), ca.shadow4());
        assert_eq!(cb.highlight4(), ca.highlight4());
        assert_eq!(cb.gray4(), ca.gray4());
        assert_eq!(cb.color_corr(), ca.color_corr());
        assert_eq!(cb.dot_color(), ca.dot_color());
        assert_eq!(
            (cb.usm_amount, cb.mode, cb.film_type),
            (Some(-60), Some(5), Some(1))
        );
        assert_eq!((cb.saturation, cb.threshold), (Some(15), Some(128)));
        assert_eq!(cb.end_points(), [1, 1]);
        assert_eq!(cb.usm_col_factor, Some(vec![100; 3]));
        assert_eq!(
            profile_of(&cb.extra, "InputProfile"),
            ("Flextight Input".into(), -1, 17419)
        );
        assert_eq!(cb.gradation(4), Gradation::identity());
        let d = b.description.as_ref().unwrap();
        assert_eq!(
            (d.frame, d.resolution, d.rotation),
            (Some(11), Some(3200), Some(3))
        );
        assert_eq!(
            (d.crop_left, d.zoom, d.auto_focus),
            (Some(1.5), Some(100.0), Some(true))
        );
        assert_eq!(extra_get::<f64>(&d.extra, "ISO"), Some(50.0));
    }

    #[test]
    fn binary_writer_refuses_what_flexcolor_cannot_hold() {
        let mut c = ImageCorrection::positive();
        let p = |x| CurvePoint {
            x,
            y: x,
            dy: 1.0,
            extra: Extra::new(),
        };
        c.gradations = Some(vec![Gradation {
            points: (0..11).map(|i| p(i * 20)).collect(),
            extra: Extra::new(),
        }]);
        let list = SettingsList {
            settings: vec![ImageSetting::new("x", c)],
            ..Default::default()
        };
        assert!(list.to_binary(ByteOrder::Big).is_err());
        assert_eq!(binary_tag_size(503), 200_000);
        assert_eq!(binary_tag_size(200_001), 200_000);
        assert_eq!(binary_tag_size(200_002), 400_000);
    }

    /// A version 1 correction and description, as the oldest FlexColor wrote them in tag 0xB4C0:
    /// everything after ApplyUSM, and everything after AdaptiveLight, is missing.
    fn legacy_fixture() -> Vec<u8> {
        let mut c = vec![1u8];
        for _ in 0..7 {
            c.extend(3u16.to_be_bytes());
            c.extend([1, 0, 0]); // version, no points
            c.extend((-1i16).to_be_bytes());
        }
        c.extend([5, 0]);
        c.extend(2.2f32.to_bits().to_be_bytes());
        for _ in 0..4 {
            c.extend([16, 128, 250]);
        }
        c.extend([0; 72]);
        c.push(1); // ApplyCC
        for v in [50i16, 10, 3] {
            c.extend(v.to_be_bytes());
        }
        c.extend([0, 0, 0, 0]);
        c.extend([0, 10, 10, 10, 1, 0, 255, 255, 255, 1]);
        c.push(1); // Convert, replaced by Mode == 4 for versions below 5
        c.extend(cstr("FlexTight Input"));
        c.extend(cstr("Apple RGB"));
        c.extend([0, 0, 1]); // SoftProof, FilmType, ApplyUSM
        c.extend([1, 2, 1, 0, 0]); // description v1: Frame 2, two old fields, Mirror
        c.extend(1200u16.to_be_bytes());
        c.extend([0, 1, 0, 0]);
        c
    }

    #[test]
    fn legacy_settings_decode_with_flexcolor_defaults() {
        let date = date_value(2005, 3, 4);
        let list = SettingsList::from_legacy(
            ByteOrder::Big,
            &legacy_fixture(),
            "Old scan",
            Some(date.clone()),
        )
        .unwrap();
        let s = list.current().unwrap();
        assert_eq!(s.name.as_deref(), Some("Old scan"));
        assert_eq!(s.extra.get("Created"), Some(&date));
        let c = &s.correction;
        assert_eq!((c.contrast, c.gamma()), (Some(5), f64::from(2.2f32)));
        assert_eq!(c.shadow4(), [1024; 4]);
        assert_eq!(c.usm_amount, Some(50));
        // Versions below 3 reset the radius and noise limit; below 4 EnhancedShadow is on; below 5
        // Convert follows Mode 4 and CMYK copies the RGB profile.
        assert_eq!((c.usm_radius, c.usm_noise_limit), (Some(10), Some(0)));
        assert_eq!(c.enhanced_shadow, Some(true));
        assert_eq!((c.convert, c.embed_profile), (Some(false), Some(false)));
        assert_eq!(profile_of(&c.extra, "InputProfile").0, "Flextight Input");
        assert_eq!(profile_of(&c.extra, "CMYKProfile").0, "Apple RGB");
        assert_eq!((c.dust_level, c.apply_dust), (Some(50), Some(false)));
        assert_eq!(c.gradation(0).points.len(), 0);
        let d = s.description.as_ref().unwrap();
        assert_eq!(
            (d.frame, d.mirror, d.resolution),
            (Some(2), Some(false), Some(1200))
        );
        assert_eq!(
            (d.zoom, d.rotation, d.auto_focus),
            (Some(100.0), Some(0), Some(true))
        );
        assert_eq!(extra_get::<i64>(&d.extra, "Exposure"), Some(12));
        // The decoded setting writes back as a current (version 11) binary list.
        let bytes = list.to_binary(ByteOrder::Big).unwrap();
        let mut back = SettingsList::from_binary(ByteOrder::Big, &bytes).unwrap();
        assert!(back.settings[0].extra.remove("Modified").is_some());
        assert_eq!(back, list);
        assert!(
            SettingsList::from_legacy(ByteOrder::Big, &legacy_fixture()[..60], "x", None).is_err()
        );
    }

    fn date_value(y: i64, m: i64, d: i64) -> plist::Value {
        let mut dict = plist::Dictionary::new();
        for (k, v) in [
            ("Year", y),
            ("Month", m),
            ("Day", d),
            ("Hour", 0),
            ("Minute", 0),
            ("Second", 0),
        ] {
            dict.insert(k.into(), v.to_plist());
        }
        plist::Value::Dictionary(dict)
    }
}
