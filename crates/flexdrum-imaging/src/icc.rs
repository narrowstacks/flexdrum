//! ICC color management for exports: the scanner's input profile, the output spaces, and cached
//! conversions (docs/re/image-pipeline.md §II.5, docs/roadmap/icc-color-management.md).
//!
//! FlexColor treats the classic engine's corrected 14-bit RGB as device RGB of the scanner's
//! input profile, scales it to 16 bits (`<< 2`), converts it to the output profile with the
//! profile's default intent (perceptual for every shipped profile, no black point compensation)
//! and scales it back. Gray modes take `RGBToGray`, then convert from a synthesized gray profile
//! whose gamma is fitted to the input profile's L*. The file carries the output profile, or the
//! source profile when nothing is converted. Little CMS stands in for ColorSync here.
//!
//! The 848's input profile belongs to Hasselblad and is never shipped: [`InputProfile::locate`]
//! finds the user's copy from a FlexColor install, and without one the app uses
//! [`InputProfile::approximate`], a profile of our own that is clearly labeled as such.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use lcms2::{
    CIExyY, CIExyYTRIPLE, DisallowCache, Flags, InfoType, Intent, Locale, MLU, PixelFormat,
    Profile, ProfileClassSignature, Tag, TagSignature, ThreadContext, ToneCurve, Transform,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::helpers::to8_from16_lcms;
use crate::host;

use crate::image::Image;
use crate::provenance::ProfileUsed;
use crate::{Error, Result};

/// File names of the 848's input profile in FlexColor's Mac and Windows installs (the 848 is
/// FlexColor model 5, factory profile "Flextight X1 848 & 646").
pub const FLEXTIGHT_848_FILES: [&str; 2] =
    ["Flextight X1 848 & 646.icc", "Flextight_X1_848_646.icc"];

/// Environment variable naming an input profile file, ahead of every search folder.
pub const INPUT_PROFILE_ENV: &str = "FLEXDRUM_INPUT_PROFILE";

/// Description of [`InputProfile::approximate`], also shown in the app.
pub const APPROXIMATE_NAME: &str = "Flexdrum approximate scanner RGB (not a measured profile)";

const COPYRIGHT: &str = "No copyright, use freely";

/// Where an input profile came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProfileOrigin {
    /// Chosen: a file the user picked, `$FLEXDRUM_INPUT_PROFILE` or a command line flag. It
    /// overrides the profile a setting names.
    File(PathBuf),
    /// Found in the system profile folders a FlexColor install fills, or kept from a FlexColor
    /// download ([`set_kept_profiles`]), not chosen.
    Installed(PathBuf),
    /// Flexdrum's own stand-in, used when no scanner profile is found.
    Approximate,
}

/// The profile that describes the classic engine's output: the scanner's device RGB.
#[derive(Debug)]
pub struct InputProfile {
    name: String,
    origin: ProfileOrigin,
    icc: Arc<[u8]>,
    /// Hash of the profile bytes, keying cached conversions.
    id: u64,
}

impl PartialEq for InputProfile {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.icc == other.icc
    }
}

impl Eq for InputProfile {}

impl InputProfile {
    /// Reads an RGB profile that can serve as a source (device to PCS).
    pub fn from_file(path: &Path) -> Result<InputProfile> {
        let bytes = std::fs::read(path)?;
        let p = parse(&bytes)?;
        if p.color_space() != lcms2::ColorSpaceSignature::RgbData {
            return Err(Error::Format(format!(
                "{} is not an RGB profile",
                path.display()
            )));
        }
        // Direction 0 is LCMS_USED_AS_INPUT.
        if !p.is_intent_supported(p.header_rendering_intent(), 0) {
            return Err(Error::Format(format!(
                "{} cannot convert from device colors",
                path.display()
            )));
        }
        // Little CMS gives the ASCII text only, which has no other letters.
        let unicode = unicode_description(&bytes).filter(|n| !n.is_ascii());
        let name = unicode.or_else(|| describe(&p)).unwrap_or_else(|| {
            path.file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        });
        Ok(InputProfile::new(
            name,
            ProfileOrigin::File(path.into()),
            bytes,
        ))
    }

    /// Flexdrum's stand-in scanner profile: sRGB primaries, white and tone curve, tagged as a
    /// scanner (input) profile under its own name. Flexdrum's on-screen preview already shows the
    /// classic engine's output as sRGB, so exports through this profile match the screen; it says
    /// nothing true about a particular Flextight's colors.
    pub fn approximate() -> InputProfile {
        static ICC: OnceLock<Arc<[u8]>> = OnceLock::new();
        let icc = ICC.get_or_init(|| {
            let ctx = ThreadContext::new();
            let mut p = Profile::new_srgb_context(&ctx);
            p.set_device_class(ProfileClassSignature::InputClass);
            finish(&mut p, APPROXIMATE_NAME).expect("approximate scanner profile")
        });
        InputProfile::new(
            APPROXIMATE_NAME.into(),
            ProfileOrigin::Approximate,
            icc.to_vec(),
        )
    }

    /// The 848's profile from `$FLEXDRUM_INPUT_PROFILE`, else the first of [`FLEXTIGHT_848_FILES`]
    /// in `extra` folders, then where FlexColor's profiles can be ([`profile_dirs`]);
    /// [`InputProfile::approximate`] when none is found or readable.
    pub fn locate(extra: &[PathBuf]) -> InputProfile {
        if let Some(p) = std::env::var_os(INPUT_PROFILE_ENV) {
            match InputProfile::from_file(Path::new(&p)) {
                Ok(p) => return p,
                Err(e) => log::warn!("{INPUT_PROFILE_ENV}: {e}"),
            }
        }
        extra
            .iter()
            .cloned()
            .chain(profile_dirs())
            .find_map(|dir| {
                let path = find_848(&dir)?;
                InputProfile::installed(&path)
                    .map_err(|e| log::warn!("{e}"))
                    .ok()
            })
            .unwrap_or_else(InputProfile::approximate)
    }

    /// [`InputProfile::locate`] without extra folders, looked up once until the next
    /// [`set_kept_profiles`].
    pub fn default_848() -> Arc<InputProfile> {
        let mut found = DEFAULT_848.lock().unwrap();
        found
            .get_or_insert_with(|| Arc::new(InputProfile::locate(&[])))
            .clone()
    }

    fn new(name: String, origin: ProfileOrigin, icc: Vec<u8>) -> InputProfile {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        icc.hash(&mut h);
        InputProfile {
            name,
            origin,
            icc: icc.into(),
            id: h.finish(),
        }
    }

    /// The profile's description, e.g. "Flextight X1 848 & 646".
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn origin(&self) -> &ProfileOrigin {
        &self.origin
    }

    pub fn is_approximate(&self) -> bool {
        self.origin == ProfileOrigin::Approximate
    }

    /// Whether the profile was chosen (see [`ProfileOrigin::File`]) rather than found or made up.
    pub fn is_chosen(&self) -> bool {
        matches!(self.origin, ProfileOrigin::File(_))
    }

    /// [`InputProfile::from_file`] for a profile found, not chosen.
    fn installed(path: &Path) -> Result<InputProfile> {
        let mut p = InputProfile::from_file(path)?;
        p.origin = ProfileOrigin::Installed(path.into());
        Ok(p)
    }

    /// The profile's bytes, as embedded in unconverted exports.
    pub fn icc(&self) -> &[u8] {
        &self.icc
    }

    /// Hash of the profile's bytes: equal profiles have equal ids.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The profile's name and SHA-256, as exports record them.
    pub fn used(&self) -> ProfileUsed {
        let hash = Sha256::digest(&self.icc);
        ProfileUsed {
            name: self.name.clone(),
            sha256: hash.iter().map(|b| format!("{b:02x}")).collect(),
        }
    }
}

static DEFAULT_848: Mutex<Option<Arc<InputProfile>>> = Mutex::new(None);

/// The folder of [`set_kept_profiles`].
static KEPT: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Names the folder with the profiles that the firmware import kept from a FlexColor download.
/// Call it again after an import: what was looked up before is then looked up again.
pub fn set_kept_profiles(dir: PathBuf) {
    *KEPT.lock().unwrap() = Some(dir);
    *DEFAULT_848.lock().unwrap() = None;
    if let Some(named) = NAMED.get() {
        named.lock().unwrap().ids.clear();
    }
}

/// Where FlexColor's profiles can be: the system profile folders that a FlexColor install fills,
/// then the ones kept from a download.
pub(crate) fn profile_dirs() -> Vec<PathBuf> {
    let mut dirs = host::system_profile_dirs();
    dirs.extend(KEPT.lock().unwrap().clone());
    dirs
}

/// The 848 profile in `dir` (one level of subfolders too, as ColorSync allows), any letter case.
fn find_848(dir: &Path) -> Option<PathBuf> {
    find_profile(dir, &FLEXTIGHT_848_FILES)
}

/// The first file in `dir` named one of `names` (one level of subfolders too, as ColorSync
/// allows), any letter case.
fn find_profile<S: AsRef<str>>(dir: &Path, names: &[S]) -> Option<PathBuf> {
    let named = |n: &std::ffi::OsStr| {
        let n = n.to_string_lossy();
        names.iter().any(|f| n.eq_ignore_ascii_case(f.as_ref()))
    };
    let entries: Vec<_> = std::fs::read_dir(dir).ok()?.flatten().collect();
    if let Some(e) = entries.iter().find(|e| named(&e.file_name())) {
        return Some(e.path());
    }
    entries
        .iter()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .find_map(|e| {
            std::fs::read_dir(e.path())
                .ok()?
                .flatten()
                .find(|f| named(&f.file_name()))
                .map(|f| f.path())
        })
}

/// Input profiles that settings name: by name (None when not installed) and by id.
#[derive(Default)]
struct Named {
    ids: HashMap<String, Option<u64>>,
    profiles: HashMap<u64, Arc<InputProfile>>,
}

static NAMED: OnceLock<Mutex<Named>> = OnceLock::new();

/// The installed input profile a setting names (FlexColor's InputProfile, e.g. "Flextight
/// Input"), as an id for [`Source::Named`], looked up once per name in [`profile_dirs`]. None for an empty name, FlexColor's placeholders (".dp:")
/// and profiles not installed. FlexColor 4.8.9 for Windows converts from this profile.
pub fn named_input(name: &str) -> Option<u64> {
    named_in(name, &profile_dirs())
}

/// [`named_input`], searching `dirs`.
fn named_in(name: &str, dirs: &[PathBuf]) -> Option<u64> {
    let name = name.trim();
    if name.is_empty() || name.starts_with('.') {
        return None;
    }
    let reg = NAMED.get_or_init(Default::default);
    if let Some(id) = reg.lock().unwrap().ids.get(name) {
        return *id;
    }
    // FlexColor's Windows installs also spell "A & B" as "A_B" in file names.
    let files: Vec<String> = [name.to_owned(), name.replace(" & ", "_").replace(' ', "_")]
        .iter()
        .flat_map(|n| [format!("{n}.icc"), format!("{n}.icm")])
        .collect();
    let found = dirs.iter().find_map(|dir| {
        let path = find_profile(dir, &files)?;
        InputProfile::installed(&path)
            .map_err(|e| log::warn!("{e}"))
            .ok()
    });
    let mut reg = reg.lock().unwrap();
    let id = found.map(|p| {
        let id = p.id;
        reg.profiles.insert(id, Arc::new(p));
        id
    });
    reg.ids.insert(name.to_owned(), id);
    id
}

fn named_profile(id: u64) -> Option<Arc<InputProfile>> {
    NAMED.get()?.lock().unwrap().profiles.get(&id).cloned()
}

/// The RGB space of a color export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OutputSpace {
    /// Pixels as developed, tagged with the profile they are in (the scanner profile for the
    /// classic engine, sRGB for Print and Flat). FlexColor with ColorSync off.
    Unconverted,
    Srgb,
    #[default]
    AdobeRgb,
    ProPhoto,
    DisplayP3,
    /// A profile the user chose (see [`OutputSpace::custom`]); the number identifies it in the
    /// process's list of loaded output profiles.
    Custom(u64),
}

impl OutputSpace {
    pub const ALL: [OutputSpace; 5] = [
        OutputSpace::Srgb,
        OutputSpace::AdobeRgb,
        OutputSpace::ProPhoto,
        OutputSpace::DisplayP3,
        OutputSpace::Unconverted,
    ];

    /// The output profile's tone curve; `Unconverted` has its source's instead.
    fn tone(self) -> Tone {
        match self {
            OutputSpace::Srgb | OutputSpace::DisplayP3 | OutputSpace::Unconverted => Tone::Srgb,
            OutputSpace::AdobeRgb => Tone::Gamma(563.0 / 256.0),
            OutputSpace::ProPhoto => Tone::Gamma(1.8),
            OutputSpace::Custom(id) => custom(id).map_or(Tone::Srgb, |c| c.tone),
        }
    }

    /// Loads an RGB profile file as an output space.
    pub fn custom(path: &Path) -> Result<OutputSpace> {
        Ok(OutputSpace::Custom(CustomProfile::load(path, false)?.id))
    }

    pub fn label(self) -> &'static str {
        match self {
            OutputSpace::Custom(_) => "Custom profile",
            OutputSpace::Unconverted => "No conversion",
            OutputSpace::Srgb => "sRGB",
            OutputSpace::AdobeRgb => "Adobe RGB",
            OutputSpace::ProPhoto => "ProPhoto",
            OutputSpace::DisplayP3 => "Display P3",
        }
    }
}

/// The gray space of a gray export (B&W film).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GrayOutput {
    /// Gray as developed, tagged with its synthesized source profile (FlexColor's
    /// ".dGrayInput:" profile).
    Unconverted,
    Gamma18,
    #[default]
    Gamma22,
    /// Gray with sRGB's tone curve. Not offered as a gray space: formats that can only say
    /// "sRGB" (AVIF) use it for gray documents.
    Srgb,
    /// A gray profile the user chose (see [`GrayOutput::custom`]).
    Custom(u64),
}

impl GrayOutput {
    pub const ALL: [GrayOutput; 3] = [
        GrayOutput::Gamma22,
        GrayOutput::Gamma18,
        GrayOutput::Unconverted,
    ];

    /// Loads a gray profile file as a gray output space.
    pub fn custom(path: &Path) -> Result<GrayOutput> {
        Ok(GrayOutput::Custom(CustomProfile::load(path, true)?.id))
    }

    pub fn label(self) -> &'static str {
        match self {
            GrayOutput::Custom(_) => "Custom profile",
            GrayOutput::Unconverted => "No conversion",
            GrayOutput::Gamma18 => "Gray gamma 1.8",
            GrayOutput::Gamma22 => "Gray gamma 2.2",
            GrayOutput::Srgb => "Gray sRGB curve",
        }
    }

    fn tone(self) -> Option<Tone> {
        match self {
            GrayOutput::Unconverted => None,
            GrayOutput::Gamma18 => Some(Tone::Gamma(1.8)),
            GrayOutput::Gamma22 => Some(Tone::Gamma(2.2)),
            GrayOutput::Srgb => Some(Tone::Srgb),
            GrayOutput::Custom(id) => Some(custom(id).map_or(Tone::Srgb, |c| c.tone)),
        }
    }
}

/// An output profile the user chose: embedded as it is, converted to through Little CMS.
#[derive(Debug)]
pub struct CustomProfile {
    id: u64,
    name: String,
    icc: Arc<[u8]>,
    tone: Tone,
}

static CUSTOM: OnceLock<Mutex<HashMap<u64, Arc<CustomProfile>>>> = OnceLock::new();

/// The loaded custom profile `id`.
fn custom(id: u64) -> Option<Arc<CustomProfile>> {
    CUSTOM.get()?.lock().unwrap().get(&id).cloned()
}

impl CustomProfile {
    /// Reads an RGB (or, with `gray`, gray) profile that can convert to its colors, and keeps it
    /// for the process. The same bytes always give the same id.
    pub fn load(path: &Path, gray: bool) -> Result<Arc<CustomProfile>> {
        let bytes = std::fs::read(path)?;
        let p = parse(&bytes)?;
        let (want, kind) = if gray {
            (lcms2::ColorSpaceSignature::GrayData, "gray")
        } else {
            (lcms2::ColorSpaceSignature::RgbData, "RGB")
        };
        if p.color_space() != want {
            return Err(Error::Format(format!(
                "{} is not a {kind} profile",
                path.display()
            )));
        }
        if !matches!(
            p.device_class(),
            ProfileClassSignature::DisplayClass
                | ProfileClassSignature::OutputClass
                | ProfileClassSignature::ColorSpaceClass
                | ProfileClassSignature::InputClass
        ) {
            return Err(Error::Format(format!(
                "{} is a {:?} profile, not a color space profile",
                path.display(),
                p.device_class()
            )));
        }
        // Direction 1 is LCMS_USED_AS_OUTPUT.
        if !p.is_intent_supported(p.header_rendering_intent(), 1) {
            return Err(Error::Format(format!(
                "{} cannot convert to device colors",
                path.display()
            )));
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (bytes.as_slice(), gray).hash(&mut h);
        let id = h.finish();
        let c = Arc::new(CustomProfile {
            id,
            name: describe(&p).unwrap_or_else(|| {
                path.file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            }),
            tone: fit_tone(&bytes)?,
            icc: bytes.into(),
        });
        CUSTOM
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .insert(id, c.clone());
        Ok(c)
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn icc(&self) -> &[u8] {
        &self.icc
    }
}

/// The description of a loaded custom profile, by the id in [`OutputSpace::Custom`] or
/// [`GrayOutput::Custom`].
pub fn custom_profile_name(id: u64) -> Option<String> {
    custom(id).map(|c| c.name.clone())
}

/// The closest of sRGB's curve and a power law to a profile's neutral axis, for resizing in
/// linear light.
fn fit_tone(icc: &[u8]) -> Result<Tone> {
    const STEPS: [f64; 7] = [0.1, 0.2, 0.35, 0.5, 0.65, 0.8, 0.9];
    let px: Vec<[f64; 3]> = std::iter::once(1.0)
        .chain(STEPS)
        .map(|v| [v, v, v])
        .collect();
    let labs = lab(icc, &px)?;
    let luminance = |l: f64| {
        if l > 8.0 {
            ((l + 16.0) / 116.0).powi(3)
        } else {
            l * 27.0 / 24389.0
        }
    };
    let white = luminance(labs[0][0]).max(1e-6);
    let y: Vec<f64> = labs[1..].iter().map(|l| luminance(l[0]) / white).collect();
    let error = |t: Tone| {
        STEPS
            .iter()
            .zip(&y)
            .map(|(v, y)| (t.to_linear(*v) - y).powi(2))
            .sum::<f64>()
    };
    let mid = y[3].clamp(1e-4, 0.9999);
    let gamma = Tone::Gamma((mid.ln() / 0.5f64.ln()).clamp(1.0, 3.5));
    Ok(if error(Tone::Srgb) <= error(gamma) {
        Tone::Srgb
    } else {
        gamma
    })
}

/// The tone curve of an encoded image: how its samples map to linear light. Resizing works in
/// linear light through it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tone {
    /// sRGB's piecewise curve (sRGB, Display P3).
    Srgb,
    /// A pure power law (Adobe RGB 563/256, ProPhoto 1.8, gray gammas, the scanner profile's
    /// fitted gamma).
    Gamma(f64),
}

impl Tone {
    /// Linear light (0..1) of an encoded value (0..1).
    pub fn to_linear(self, v: f64) -> f64 {
        let v = v.clamp(0.0, 1.0);
        match self {
            Tone::Srgb if v <= 0.04045 => v / 12.92,
            Tone::Srgb => ((v + 0.055) / 1.055).powf(2.4),
            Tone::Gamma(g) => v.powf(g),
        }
    }

    /// The encoded value (0..1) of linear light (0..1).
    pub fn from_linear(self, l: f64) -> f64 {
        let l = l.clamp(0.0, 1.0);
        match self {
            Tone::Srgb if l <= 0.0031308 => l * 12.92,
            Tone::Srgb => 1.055 * l.powf(1.0 / 2.4) - 0.055,
            Tone::Gamma(g) => l.powf(1.0 / g),
        }
    }
}

/// Which profile describes a developed image's RGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// The scanner's input profile: the classic engine, as in FlexColor.
    Scanner,
    /// The installed input profile a classic setting names ([`named_input`]): taken as
    /// [`Source::Scanner`] with that profile, unless the options' own profile was chosen.
    Named(u64),
    /// sRGB: the Print and Flat engines, which were tuned on an sRGB screen and do not use the
    /// scanner profile (a linear working space for them is a follow-up).
    Srgb,
}

/// How exports are color managed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ColorOptions {
    pub rgb: OutputSpace,
    pub gray: GrayOutput,
    /// The scanner profile; `None` uses [`InputProfile::default_848`].
    pub input: Option<Arc<InputProfile>>,
}

impl ColorOptions {
    /// FlexColor with ColorSync off: nothing converted, the source profile embedded.
    pub fn unconverted() -> ColorOptions {
        ColorOptions {
            rgb: OutputSpace::Unconverted,
            gray: GrayOutput::Unconverted,
            input: None,
        }
    }

    pub fn input(&self) -> Arc<InputProfile> {
        self.input.clone().unwrap_or_else(InputProfile::default_848)
    }

    /// The scanner profile `source` stands for, and the source to convert from it.
    fn resolve(&self, source: Source) -> (Arc<InputProfile>, Source) {
        let input = self.input();
        match source {
            Source::Named(id) if !input.is_chosen() => {
                (named_profile(id).unwrap_or(input), Source::Scanner)
            }
            Source::Named(_) => (input, Source::Scanner),
            s => (input, s),
        }
    }

    /// The scanner profile that the colors of pixels developed with `s` start from. None for
    /// negatives with Print or Flat, which start from sRGB.
    pub fn input_used(&self, s: &crate::settings::ImageSetting) -> Option<ProfileUsed> {
        match self.resolve(crate::develop::color_source(s)) {
            (input, Source::Scanner) => Some(input.used()),
            _ => None,
        }
    }

    /// The conversion for a developed image from `source` (gray or RGB), cached.
    pub fn conversion(&self, source: Source, gray: bool) -> Result<Arc<Conversion>> {
        let (input, source) = self.resolve(source);
        let key = Key {
            input: input.id,
            source,
            out: if gray {
                Out::Gray(self.gray)
            } else {
                Out::Rgb(self.rgb)
            },
        };
        static CACHE: OnceLock<Mutex<HashMap<Key, Arc<Conversion>>>> = OnceLock::new();
        let cache = CACHE.get_or_init(Default::default);
        if let Some(c) = cache.lock().unwrap().get(&key) {
            return Ok(c.clone());
        }
        let c = Arc::new(Conversion::build(&input, key)?);
        cache.lock().unwrap().insert(key, c.clone());
        Ok(c)
    }

    /// [`conversion`](Self::conversion) for pixels developed with `s`: its source profile and
    /// whether it is gray come from the setting.
    pub fn conversion_for(&self, s: &crate::settings::ImageSetting) -> Result<Arc<Conversion>> {
        self.conversion(crate::develop::color_source(s), crate::develop::is_gray(s))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Out {
    Rgb(OutputSpace),
    Gray(GrayOutput),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Key {
    input: u64,
    source: Source,
    out: Out,
}

type RgbTransform = Transform<[u16; 3], [u16; 3], ThreadContext, DisallowCache>;

enum Op {
    None,
    Rgb {
        transform: RgbTransform,
        /// The source profile and intent, to join this conversion to a display's.
        src_icc: Arc<[u8]>,
        intent: Intent,
        /// Kept alive for the transform (Little CMS frees through it); never used directly.
        _ctx: Mutex<ThreadContext>,
    },
    /// 14-bit gray in, 14-bit gray out.
    Gray(Box<[u16]>),
}

/// A ready conversion from a developed image to an output space, and the profile to embed.
pub struct Conversion {
    key: Key,
    op: Op,
    icc: Arc<[u8]>,
    description: String,
    tone: Tone,
}

impl std::fmt::Debug for Conversion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Conversion")
            .field("description", &self.description)
            .field("identity", &matches!(self.op, Op::None))
            .finish()
    }
}

impl Conversion {
    fn build(input: &InputProfile, key: Key) -> Result<Conversion> {
        let (source, ctx) = (key.source, ThreadContext::new());
        match key.out {
            Out::Rgb(space) => {
                let (src, src_icc) = match source {
                    Source::Scanner | Source::Named(_) => (
                        Profile::new_icc_context(&ctx, input.icc()).map_err(cms)?,
                        input.icc.clone(),
                    ),
                    Source::Srgb => {
                        let icc = rgb_icc(OutputSpace::Srgb)?;
                        (Profile::new_icc_context(&ctx, &icc).map_err(cms)?, icc)
                    }
                };
                // Nothing to convert: the pixels stay, the source profile is embedded.
                if space == OutputSpace::Unconverted
                    || (source == Source::Srgb && space == OutputSpace::Srgb)
                {
                    return Ok(Conversion {
                        key,
                        op: Op::None,
                        description: describe(&src).unwrap_or_default(),
                        icc: src_icc,
                        tone: source_tone(input, source)?,
                    });
                }
                let icc = rgb_icc(space)?;
                let dst = Profile::new_icc_context(&ctx, &icc).map_err(cms)?;
                let intent = src.header_rendering_intent();
                let transform = Transform::new_flags_context(
                    &ctx,
                    &src,
                    PixelFormat::RGB_16,
                    &dst,
                    PixelFormat::RGB_16,
                    intent,
                    Flags::NO_CACHE,
                )
                .map_err(cms)?;
                Ok(Conversion {
                    key,
                    op: Op::Rgb {
                        transform,
                        src_icc,
                        intent,
                        _ctx: Mutex::new(ctx),
                    },
                    description: describe(&dst).unwrap_or_default(),
                    icc,
                    tone: space.tone(),
                })
            }
            Out::Gray(g) => {
                let src_icc = gray_source_icc(input, source)?;
                let src = Profile::new_icc_context(&ctx, &src_icc).map_err(cms)?;
                let source_tone = source_tone(input, source)?;
                let tone = match g.tone() {
                    Some(t)
                        if matches!(g, GrayOutput::Custom(_))
                            || !(source == Source::Srgb && t == Tone::Srgb) =>
                    {
                        t
                    }
                    // Nothing to convert: the source profile is embedded.
                    _ => {
                        return Ok(Conversion {
                            key,
                            op: Op::None,
                            description: describe(&src).unwrap_or_default(),
                            icc: src_icc,
                            tone: source_tone,
                        });
                    }
                };
                let icc = match (g, tone) {
                    (GrayOutput::Custom(id), _) => custom_icc(id)?,
                    (_, Tone::Gamma(gamma)) => gray_icc(gamma, g.label())?,
                    (_, Tone::Srgb) => {
                        gray_profile_icc(&srgb_curve(), &format!("Flexdrum {}", g.label()), false)?
                    }
                };
                let dst = Profile::new_icc_context(&ctx, &icc).map_err(cms)?;
                let t: Transform<u16, u16, ThreadContext, DisallowCache> =
                    Transform::new_flags_context(
                        &ctx,
                        &src,
                        PixelFormat::GRAY_16,
                        &dst,
                        PixelFormat::GRAY_16,
                        Intent::Perceptual,
                        Flags::NO_CACHE,
                    )
                    .map_err(cms)?;
                let src16: Vec<u16> = (0..=16383u16).map(|v| v << 2).collect();
                let mut out16 = vec![0u16; src16.len()];
                t.transform_pixels(&src16, &mut out16);
                drop(t);
                Ok(Conversion {
                    key,
                    op: Op::Gray(out16.iter().map(|&v| to14(v)).collect()),
                    description: describe(&dst).unwrap_or_default(),
                    icc,
                    tone,
                })
            }
        }
    }

    /// Converts a developed 14-bit image in place (gray images: all three channels).
    pub fn apply(&self, img: &mut Image) {
        match &self.op {
            Op::None => {}
            Op::Gray(lut) => {
                for v in &mut img.data {
                    *v = lut[usize::from((*v).min(16383))];
                }
            }
            Op::Rgb { transform, .. } => {
                // FlexColor's `<< 2` into the CMM and back, a row-sized chunk at a time, the
                // chunks shared out over the cores.
                let convert = |data: &mut [u16]| {
                    let mut buf = Vec::with_capacity(4096);
                    for chunk in data.chunks_mut(3 * 4096) {
                        buf.clear();
                        buf.extend(chunk.as_chunks::<3>().0.iter().map(|p| {
                            [
                                p[0].min(16383) << 2,
                                p[1].min(16383) << 2,
                                p[2].min(16383) << 2,
                            ]
                        }));
                        transform.transform_in_place(&mut buf);
                        for (d, s) in chunk.as_chunks_mut::<3>().0.iter_mut().zip(&buf) {
                            d[0] = to14(s[0]);
                            d[1] = to14(s[1]);
                            d[2] = to14(s[2]);
                        }
                    }
                };
                let per = 3 * per_thread(img.data.len() / 3);
                flexdrum_pool::map(img.data.chunks_mut(per), convert);
            }
        }
    }

    /// [`Conversion::apply`] on 16-bit samples (14-bit `<< 2`), in place, the results `<< 2`
    /// again.
    fn convert16(&self, px: &mut [[u16; 3]]) {
        match &self.op {
            Op::None => {}
            Op::Gray(lut) => {
                for p in px {
                    *p = p.map(|v| lut[usize::from(v >> 2)] << 2);
                }
            }
            Op::Rgb { transform, .. } => {
                transform.transform_in_place(px);
                for p in px {
                    *p = p.map(|v| to14(v) << 2);
                }
            }
        }
    }

    /// Whether [`Conversion::apply`] leaves pixels alone.
    pub fn is_identity(&self) -> bool {
        matches!(self.op, Op::None)
    }

    /// The ICC profile to embed in the export.
    pub fn icc(&self) -> &[u8] {
        &self.icc
    }

    /// The embedded profile's description.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// The tone curve of the converted pixels (the embedded profile's).
    pub fn tone(&self) -> Tone {
        self.tone
    }
}

/// Environment variable naming a display profile file (or `srgb`), ahead of the system's and the
/// one chosen in Settings. Tests and screenshots use it to fix the display.
pub const DISPLAY_PROFILE_ENV: &str = "FLEXDRUM_DISPLAY_PROFILE";

/// A monitor's RGB profile: what the viewer converts to.
#[derive(Debug)]
pub struct DisplayProfile {
    name: String,
    icc: Arc<[u8]>,
    id: u64,
}

impl DisplayProfile {
    /// An RGB profile that can serve as a destination (PCS to device), e.g. the ICC data of a
    /// macOS screen's color space or a monitor profile file.
    pub fn from_icc(icc: Vec<u8>) -> Result<DisplayProfile> {
        let p = parse(&icc)?;
        if p.color_space() != lcms2::ColorSpaceSignature::RgbData {
            return Err(Error::Format("not an RGB profile".into()));
        }
        // Direction 1 is LCMS_USED_AS_OUTPUT.
        if !p.is_intent_supported(Intent::RelativeColorimetric, 1) {
            return Err(Error::Format("cannot convert to device colors".into()));
        }
        let name = describe(&p).unwrap_or_else(|| "Display".into());
        let mut h = std::collections::hash_map::DefaultHasher::new();
        icc.hash(&mut h);
        Ok(DisplayProfile {
            name,
            id: h.finish(),
            icc: icc.into(),
        })
    }

    pub fn from_file(path: &Path) -> Result<DisplayProfile> {
        DisplayProfile::from_icc(std::fs::read(path)?)
            .map_err(|e| Error::Format(format!("{}: {e}", path.display())))
    }

    /// sRGB (Flexdrum's sRGB output profile): the display when the system says nothing.
    pub fn srgb() -> Arc<DisplayProfile> {
        static SRGB: OnceLock<Arc<DisplayProfile>> = OnceLock::new();
        SRGB.get_or_init(|| {
            let icc = rgb_icc(OutputSpace::Srgb).expect("sRGB profile");
            Arc::new(DisplayProfile::from_icc(icc.to_vec()).expect("sRGB display profile"))
        })
        .clone()
    }

    /// `$FLEXDRUM_DISPLAY_PROFILE` (a file, or `srgb`), when set and usable.
    pub fn from_env() -> Option<Arc<DisplayProfile>> {
        let v = std::env::var_os(DISPLAY_PROFILE_ENV)?;
        if v.eq_ignore_ascii_case("srgb") {
            return Some(DisplayProfile::srgb());
        }
        DisplayProfile::from_file(Path::new(&v))
            .map(Arc::new)
            .map_err(|e| log::warn!("{DISPLAY_PROFILE_ENV}: {e}"))
            .ok()
    }

    /// The profile's description, e.g. "Color LCD" or "Display P3".
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn icc(&self) -> &[u8] {
        &self.icc
    }

    /// Hash of the profile's bytes: equal profiles have equal ids.
    pub fn id(&self) -> u64 {
        self.id
    }
}

/// Converts an image in a known profile (an export's embedded profile) to a display's 8-bit RGB.
/// Relative colorimetric with black point compensation, as image editors show files on screen.
pub struct DisplayTransform {
    op: DisplayOp,
}

enum DisplayOp {
    /// The image is already in the display's profile.
    Identity,
    Rgb {
        transform: Transform<[u16; 3], [u8; 3], ThreadContext, DisallowCache>,
        /// Kept alive for the transform (Little CMS frees through it); never used directly.
        _ctx: Mutex<ThreadContext>,
    },
    /// Display RGB of each 14-bit gray level.
    Gray(Box<[[u8; 3]]>),
}

impl std::fmt::Debug for DisplayTransform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DisplayTransform")
            .field("identity", &self.is_identity())
            .finish()
    }
}

/// Pixels per part when `px` pixels go through the CMM on the worker pool: at least 16K, so
/// small images (and export bands of a few rows) are not worth many parts.
fn per_thread(px: usize) -> usize {
    px.div_ceil(flexdrum_pool::threads()).max(1 << 14)
}

impl DisplayTransform {
    /// From the RGB or gray profile `source` to `display`, cached per pair.
    pub fn new(source: &[u8], display: &DisplayProfile) -> Result<Arc<DisplayTransform>> {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        source.hash(&mut h);
        let key = (h.finish(), display.id);
        type Cache = Mutex<HashMap<(u64, u64), Arc<DisplayTransform>>>;
        static CACHE: OnceLock<Cache> = OnceLock::new();
        let cache = CACHE.get_or_init(Default::default);
        if let Some(t) = cache.lock().unwrap().get(&key) {
            return Ok(t.clone());
        }
        let t = Arc::new(DisplayTransform::build(source, display)?);
        cache.lock().unwrap().insert(key, t.clone());
        Ok(t)
    }

    fn build(source: &[u8], display: &DisplayProfile) -> Result<DisplayTransform> {
        if source == display.icc() {
            return Ok(DisplayTransform {
                op: DisplayOp::Identity,
            });
        }
        let ctx = ThreadContext::new();
        let src = Profile::new_icc_context(&ctx, source).map_err(cms)?;
        let dst = Profile::new_icc_context(&ctx, display.icc()).map_err(cms)?;
        let (intent, flags) = (
            Intent::RelativeColorimetric,
            Flags::NO_CACHE | Flags::BLACKPOINT_COMPENSATION,
        );
        let op = match src.color_space() {
            lcms2::ColorSpaceSignature::GrayData => {
                let t: Transform<u16, [u8; 3], ThreadContext, DisallowCache> =
                    Transform::new_flags_context(
                        &ctx,
                        &src,
                        PixelFormat::GRAY_16,
                        &dst,
                        PixelFormat::RGB_8,
                        intent,
                        flags,
                    )
                    .map_err(cms)?;
                let levels: Vec<u16> = (0..=16383u16).map(|v| v << 2).collect();
                let mut lut = vec![[0u8; 3]; levels.len()];
                t.transform_pixels(&levels, &mut lut);
                DisplayOp::Gray(lut.into())
            }
            _ => DisplayOp::Rgb {
                transform: Transform::new_flags_context(
                    &ctx,
                    &src,
                    PixelFormat::RGB_16,
                    &dst,
                    PixelFormat::RGB_8,
                    intent,
                    flags,
                )
                .map_err(cms)?,
                _ctx: Mutex::new(ctx),
            },
        };
        Ok(DisplayTransform { op })
    }

    /// Whether the source is the display's own profile (only rounding to 8 bits happens).
    pub fn is_identity(&self) -> bool {
        matches!(self.op, DisplayOp::Identity)
    }

    /// Display RGB of 16-bit samples as a 16-bit export stores them (14-bit `<< 2`).
    pub fn convert16(&self, src: &[[u16; 3]], dst: &mut [[u8; 3]]) {
        match &self.op {
            DisplayOp::Identity => {
                for (d, s) in dst.iter_mut().zip(src) {
                    *d = s.map(to8_from16_lcms);
                }
            }
            DisplayOp::Gray(lut) => {
                for (d, s) in dst.iter_mut().zip(src) {
                    *d = lut[usize::from(s[0] >> 2)];
                }
            }
            DisplayOp::Rgb { transform, .. } => transform.transform_pixels(src, dst),
        }
    }

    /// A 14-bit image (developed or converted to an output space) as display BGRA, opaque, in
    /// `out` (`4 * width * height` bytes). Rows are shared out over the worker pool.
    pub fn to_bgra(&self, img: &Image, out: &mut [u8]) {
        to_bgra(img, out, |src, dst| self.convert16(src, dst));
    }
}

/// `img`'s pixels as 16-bit samples (14-bit `<< 2`), 4096 at a time and shared out over the
/// worker pool, through `convert` (which may scribble on the samples) to opaque display BGRA in `out`.
fn to_bgra(img: &Image, out: &mut [u8], convert: impl Fn(&mut [[u16; 3]], &mut [[u8; 3]]) + Sync) {
    let px = img.width * img.height;
    assert_eq!(out.len(), px * 4);
    let per = per_thread(px);
    let src = img.data.as_chunks::<3>().0;
    flexdrum_pool::map(
        src.chunks(per).zip(out.chunks_mut(per * 4)),
        |(src, out)| {
            let mut buf16 = Vec::with_capacity(4096);
            let mut buf8 = vec![[0u8; 3]; 4096];
            for (src, out) in src.chunks(4096).zip(out.chunks_mut(4096 * 4)) {
                buf16.clear();
                buf16.extend(src.iter().map(|p| {
                    [
                        p[0].min(16383) << 2,
                        p[1].min(16383) << 2,
                        p[2].min(16383) << 2,
                    ]
                }));
                let rgb = &mut buf8[..src.len()];
                convert(&mut buf16, rgb);
                for (d, s) in out.as_chunks_mut::<4>().0.iter_mut().zip(rgb.iter()) {
                    *d = [s[2], s[1], s[0], 255];
                }
            }
        },
    );
}

/// `img` (14-bit, in the profile `source`) on `display` as [`DisplayTransform`] converts it, but
/// through Little CMS in floating point with no lookup-table approximation, rounded to 8-bit RGB.
/// Slow; a yardstick for the viewer's transforms.
pub fn exact_display_rgb(
    source: &[u8],
    display: &DisplayProfile,
    img: &Image,
) -> Result<Vec<[u8; 3]>> {
    let src = Profile::new_icc(source).map_err(cms)?;
    let dst = Profile::new_icc(display.icc()).map_err(cms)?;
    let (from, to) = match src.color_space() {
        lcms2::ColorSpaceSignature::GrayData => (PixelFormat::GRAY_DBL, PixelFormat::RGB_DBL),
        _ => (PixelFormat::RGB_DBL, PixelFormat::RGB_DBL),
    };
    let unit = |v: u16| f64::from(v.min(16383) << 2) / 65535.0;
    let mut out = vec![[0.0f64; 3]; img.width * img.height];
    let px = img.data.as_chunks::<3>().0;
    if from == PixelFormat::GRAY_DBL {
        let t: Transform<f64, [f64; 3]> = Transform::new_flags(
            &src,
            from,
            &dst,
            to,
            Intent::RelativeColorimetric,
            Flags::BLACKPOINT_COMPENSATION,
        )
        .map_err(cms)?;
        let gray: Vec<f64> = px.iter().map(|p| unit(p[0])).collect();
        t.transform_pixels(&gray, &mut out);
    } else {
        let t: Transform<[f64; 3], [f64; 3]> = Transform::new_flags(
            &src,
            from,
            &dst,
            to,
            Intent::RelativeColorimetric,
            Flags::BLACKPOINT_COMPENSATION,
        )
        .map_err(cms)?;
        let rgb: Vec<[f64; 3]> = px.iter().map(|p| p.map(unit)).collect();
        t.transform_pixels(&rgb, &mut out);
    }
    Ok(out
        .iter()
        .map(|p| p.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8))
        .collect())
}

/// 14-bit RGB pixels converted in place from the profile `src` to `dst` with Little CMS,
/// perceptual intent, each value `<< 2` in and `>> 2` out. For reproducing a conversion another
/// application made with its own CMM when that CMM is not at hand, so close but not exact.
pub fn convert_rgb14(src: &[u8], dst: &[u8], px: &mut [[u16; 3]]) -> Result<()> {
    let src = Profile::new_icc(src).map_err(cms)?;
    let dst = Profile::new_icc(dst).map_err(cms)?;
    let t: Transform<[u16; 3], [u16; 3]> = Transform::new_flags(
        &src,
        PixelFormat::RGB_16,
        &dst,
        PixelFormat::RGB_16,
        Intent::Perceptual,
        Flags::NO_CACHE,
    )
    .map_err(cms)?;
    let inp: Vec<[u16; 3]> = px.iter().map(|p| p.map(|v| v.min(16383) << 2)).collect();
    t.transform_pixels(&inp, px);
    for p in px.iter_mut() {
        *p = p.map(|v| v >> 2);
    }
    Ok(())
}

/// Developed pixels straight to a display: an export's [`Conversion`] and then the
/// [`DisplayTransform`] of its profile, in one Little CMS pass where they can be joined.
pub struct ViewTransform {
    op: ViewOp,
}

enum ViewOp {
    /// The two steps, a chunk at a time: exactly the 16-bit export's pixels on the display.
    Steps(Arc<Conversion>, Arc<DisplayTransform>),
    /// One transform from the source profile through the output space to the display. It skips
    /// the export's rounding to 14 bits between the two, so it is not bit for bit the steps'
    /// result; against an exact conversion of the export it is as close or closer
    /// (`joined_view_transforms_show_the_export`).
    Link {
        transform: Transform<[u16; 3], [u8; 3], ThreadContext, DisallowCache>,
        /// Grid points per side of its lookup table.
        grid: u32,
        /// Kept alive for the transform (Little CMS frees through it); never used directly.
        _ctx: Mutex<ThreadContext>,
    },
    /// Display RGB of each developed 14-bit gray level: both lookup tables in one.
    Gray(Box<[[u8; 3]]>),
}

impl std::fmt::Debug for ViewTransform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let op = match self.op {
            ViewOp::Steps(..) => "steps",
            ViewOp::Link { .. } => "link",
            ViewOp::Gray(_) => "gray",
        };
        f.debug_struct("ViewTransform").field("op", &op).finish()
    }
}

impl ViewTransform {
    /// From developed pixels through `conv` to `display`, cached per pair and accuracy.
    pub fn new(
        conv: &Arc<Conversion>,
        display: &DisplayProfile,
        accuracy: ViewAccuracy,
    ) -> Result<Arc<ViewTransform>> {
        type Cache = Mutex<HashMap<(Key, u64, ViewAccuracy), Arc<ViewTransform>>>;
        static CACHE: OnceLock<Cache> = OnceLock::new();
        let cache = CACHE.get_or_init(Default::default);
        let key = (conv.key, display.id, accuracy);
        if let Some(t) = cache.lock().unwrap().get(&key) {
            return Ok(t.clone());
        }
        let t = Arc::new(ViewTransform::build(conv, display, Some(accuracy.grid()))?);
        cache.lock().unwrap().insert(key, t.clone());
        Ok(t)
    }

    /// The two steps, never joined: what [`ViewTransform::new`] stands in for.
    pub fn steps(conv: &Arc<Conversion>, display: &DisplayProfile) -> Result<ViewTransform> {
        ViewTransform::build(conv, display, None)
    }

    /// Joined with a table of `grid` points per side, or the two steps when `grid` is None.
    fn build(
        conv: &Arc<Conversion>,
        display: &DisplayProfile,
        grid: Option<u32>,
    ) -> Result<ViewTransform> {
        if let Op::Rgb {
            src_icc, intent, ..
        } = &conv.op
            && let Some(grid) = grid
            && conv.icc() != display.icc()
        {
            return link(src_icc, *intent, conv.icc(), display, grid);
        }
        let shown = DisplayTransform::new(conv.icc(), display)?;
        let op = match (&conv.op, &shown.op) {
            (Op::Gray(lut), DisplayOp::Gray(rgb)) => {
                ViewOp::Gray(lut.iter().map(|&v| rgb[usize::from(v)]).collect())
            }
            _ => ViewOp::Steps(conv.clone(), shown),
        };
        Ok(ViewTransform { op })
    }

    /// Whether it does the work in one pass rather than two.
    pub fn is_joined(&self) -> bool {
        !matches!(self.op, ViewOp::Steps(..))
    }

    /// Grid points per side of the lookup table when joined through the CMM (None for the two
    /// steps and for gray, which are exact).
    pub fn grid_points(&self) -> Option<u32> {
        match self.op {
            ViewOp::Link { grid, .. } => Some(grid),
            _ => None,
        }
    }

    /// A developed 14-bit image as display BGRA, opaque, in `out` (`4 * width * height` bytes).
    pub fn to_bgra(&self, img: &Image, out: &mut [u8]) {
        to_bgra(img, out, |src, dst| self.convert16(src, dst));
    }

    /// Display RGB of developed 16-bit samples (14-bit `<< 2`); `src` is left converted.
    pub fn convert16(&self, src: &mut [[u16; 3]], dst: &mut [[u8; 3]]) {
        match &self.op {
            ViewOp::Steps(conv, shown) => {
                conv.convert16(src);
                shown.convert16(src, dst);
            }
            ViewOp::Link { transform, .. } => transform.transform_pixels(src, dst),
            ViewOp::Gray(lut) => {
                for (d, s) in dst.iter_mut().zip(src.iter()) {
                    *d = lut[usize::from(s[0] >> 2)];
                }
            }
        }
    }
}

/// How finely the viewer's joined transform samples the color path: grid points per side of its
/// lookup table. A finer table is closer to an exact conversion of the export but takes longer to
/// build, once per (profile, output space, display); showing pixels costs the same at every size.
/// At Little CMS's high-resolution size (49) a real negative through the 848 profile to Adobe RGB
/// and an sRGB display came out up to 8 levels off an exact conversion of the export, 3.4% of
/// pixels past one level (the two steps: 12 and 2.4%); see docs/perf/view-render-one-pass.md.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ViewAccuracy {
    /// 65 points: closer than the two steps it replaced.
    #[default]
    Standard,
    /// 97 points.
    High,
}

impl ViewAccuracy {
    pub const ALL: [ViewAccuracy; 2] = [ViewAccuracy::Standard, ViewAccuracy::High];

    pub fn label(self) -> &'static str {
        match self {
            ViewAccuracy::Standard => "Standard",
            ViewAccuracy::High => "High",
        }
    }

    /// Grid points per side of the lookup table.
    pub fn grid(self) -> u32 {
        match self {
            ViewAccuracy::Standard => 65,
            ViewAccuracy::High => 97,
        }
    }
}

/// One transform from `src_icc` to `out_icc` as an export converts (its intent, no black point
/// compensation) and on to `display` as [`DisplayTransform`] shows it.
fn link(
    src_icc: &[u8],
    intent: Intent,
    out_icc: &[u8],
    display: &DisplayProfile,
    grid: u32,
) -> Result<ViewTransform> {
    // The export's leg goes in as a device link, which keeps its own intent; Little CMS then
    // treats the output profile as the source of the display leg.
    let export: Transform<[u16; 3], [u16; 3]> = Transform::new(
        &Profile::new_icc(src_icc).map_err(cms)?,
        PixelFormat::RGB_16,
        &Profile::new_icc(out_icc).map_err(cms)?,
        PixelFormat::RGB_16,
        intent,
    )
    .map_err(cms)?;
    let device_link = Profile::new_device_link(&export, 4.3, Flags::default())
        .and_then(|p| p.icc())
        .map_err(cms)?;
    drop(export);
    let ctx = ThreadContext::new();
    let profiles = [
        Profile::new_icc_context(&ctx, &device_link).map_err(cms)?,
        Profile::new_icc_context(&ctx, out_icc).map_err(cms)?,
        Profile::new_icc_context(&ctx, display.icc()).map_err(cms)?,
    ];
    let mut flags = Flags::NO_CACHE | Flags::BLACKPOINT_COMPENSATION;
    flags.0 |= grid << 16; // cmsFLAGS_GRIDPOINTS
    let transform = Transform::new_multiprofile_context(
        &ctx,
        &profiles.each_ref(),
        PixelFormat::RGB_16,
        PixelFormat::RGB_8,
        Intent::RelativeColorimetric,
        flags,
    )
    .map_err(cms)?;
    Ok(ViewTransform {
        op: ViewOp::Link {
            transform,
            grid,
            _ctx: Mutex::new(ctx),
        },
    })
}

/// The tone curve of developed pixels from `source`: sRGB's, or for the scanner profile the
/// gamma FlexColor fits to it for gray (a close stand-in for its per-channel curves).
fn source_tone(input: &InputProfile, source: Source) -> Result<Tone> {
    Ok(match source {
        Source::Srgb => Tone::Srgb,
        Source::Scanner | Source::Named(_) => Tone::Gamma(fit_gray_gamma(input)?),
    })
}

/// 16-bit CMM output to 14 bits, rounded.
fn to14(v: u16) -> u16 {
    ((u32::from(v) + 2) >> 2).min(16383) as u16
}

fn cms(e: lcms2::Error) -> Error {
    Error::Format(format!("color management: {e}"))
}

fn parse(bytes: &[u8]) -> Result<Profile<ThreadContext>> {
    Profile::new_icc_context(ThreadContext::new(), bytes).map_err(cms)
}

/// The Unicode text of a v2 profile's description, which Little CMS keeps under a language code
/// that its Rust binding cannot ask for (ICC.1:2001-04, 6.5.17).
fn unicode_description(icc: &[u8]) -> Option<String> {
    let u32_at = |b: &[u8], at: usize| {
        let b = b.get(at..at.checked_add(4)?)?;
        Some(u32::from_be_bytes(b.try_into().ok()?) as usize)
    };
    let tags = u32_at(icc, 128)?.min(1024);
    let entry = (0..tags)
        .map(|n| 132 + n * 12)
        .find(|at| icc.get(*at..at + 4) == Some(b"desc"))?;
    let tag = icc.get(u32_at(icc, entry + 4)?..)?;
    if tag.get(..4) != Some(b"desc") {
        return None;
    }
    let count = 12usize.checked_add(u32_at(tag, 8)?)?.checked_add(4)?;
    let units = u32_at(tag, count)?;
    let start = count + 4;
    let text = tag.get(start..start.checked_add(units.checked_mul(2)?)?)?;
    let units: Vec<u16> = (text.as_chunks::<2>().0.iter())
        .map(|b| u16::from_be_bytes(*b))
        .take_while(|c| *c != 0)
        .collect();
    String::from_utf16(&units)
        .ok()
        .filter(|s| !s.is_empty() && !s.contains(char::is_control))
}

fn describe(p: &Profile<ThreadContext>) -> Option<String> {
    p.info(InfoType::Description, Locale::none())
        .filter(|s| !s.is_empty())
}

/// CIE Lab (D50, relative colorimetric) of encoded values 0..1 in an RGB or gray profile (gray
/// profiles read the first channel).
pub fn lab(icc: &[u8], px: &[[f64; 3]]) -> Result<Vec<[f64; 3]>> {
    let ctx = ThreadContext::new();
    let src = Profile::new_icc_context(&ctx, icc).map_err(cms)?;
    let lab = Profile::new_lab4_context(&ctx, &D50).map_err(cms)?;
    let mut out = vec![[0.0; 3]; px.len()];
    if src.color_space() == lcms2::ColorSpaceSignature::GrayData {
        let t: Transform<f64, [f64; 3], ThreadContext, DisallowCache> =
            Transform::new_flags_context(
                &ctx,
                &src,
                PixelFormat::GRAY_DBL,
                &lab,
                PixelFormat::Lab_DBL,
                Intent::RelativeColorimetric,
                Flags::NO_CACHE,
            )
            .map_err(cms)?;
        let gray: Vec<f64> = px.iter().map(|p| p[0]).collect();
        t.transform_pixels(&gray, &mut out);
    } else {
        let t: Transform<[f64; 3], [f64; 3], ThreadContext, DisallowCache> =
            Transform::new_flags_context(
                &ctx,
                &src,
                PixelFormat::RGB_DBL,
                &lab,
                PixelFormat::Lab_DBL,
                Intent::RelativeColorimetric,
                Flags::NO_CACHE,
            )
            .map_err(cms)?;
        t.transform_pixels(px, &mut out);
    }
    Ok(out)
}

/// The description of an ICC profile, e.g. one read back from a TIFF.
pub fn profile_description(icc: &[u8]) -> Option<String> {
    describe(&parse(icc).ok()?)
}

/// Names a built profile, marks it v2.1 (readable by every CMM FlexColor-era files meet), and
/// serializes it with a fixed creation date, so the same export gives the same bytes.
pub(crate) fn finish(p: &mut Profile<ThreadContext>, name: &str) -> Result<Arc<[u8]>> {
    for (sig, text) in [
        (TagSignature::ProfileDescriptionTag, name),
        (TagSignature::CopyrightTag, COPYRIGHT),
    ] {
        let mut mlu = MLU::new(1);
        mlu.set_text(text, Locale::none());
        p.write_tag(sig, Tag::MLU(&mlu));
    }
    p.remove_tag(TagSignature::DeviceMfgDescTag);
    p.remove_tag(TagSignature::DeviceModelDescTag);
    p.set_version(2.1);
    let mut icc = p.icc().map_err(cms)?;
    // Header dateTimeNumber (ICC.1 7.2.8): 2026-01-01 00:00:00. A v2 profile has no profile ID
    // checksum over the header to invalidate.
    icc[24..36].copy_from_slice(&[0x07, 0xea, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0]);
    Ok(icc.into())
}

const D65: CIExyY = CIExyY {
    x: 0.3127,
    y: 0.3290,
    Y: 1.0,
};
const D50: CIExyY = CIExyY {
    x: 0.3457,
    y: 0.3585,
    Y: 1.0,
};

fn xy(x: f64, y: f64) -> CIExyY {
    CIExyY { x, y, Y: 1.0 }
}

/// sRGB's piecewise tone curve (IEC 61966-2-1) as an ICC parametric curve of type 4.
fn srgb_curve() -> ToneCurve {
    ToneCurve::new_parametric(4, &[2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045])
        .expect("sRGB curve")
}

/// The profile Flexdrum embeds for an RGB output space (`Unconverted` gives sRGB).
pub fn output_profile(space: OutputSpace) -> Result<Arc<[u8]>> {
    rgb_icc(space)
}

/// The profile embedded for an RGB output space, built once.
fn rgb_icc(space: OutputSpace) -> Result<Arc<[u8]>> {
    if let OutputSpace::Custom(id) = space {
        return custom_icc(id);
    }
    static CACHE: OnceLock<Mutex<HashMap<OutputSpace, Arc<[u8]>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(b) = cache.lock().unwrap().get(&space) {
        return Ok(b.clone());
    }
    let ctx = ThreadContext::new();
    let matrix = |white: &CIExyY, prim: [(f64, f64); 3], curve: ToneCurve| {
        let (r, g, b) = (prim[0], prim[1], prim[2]);
        let primaries = CIExyYTRIPLE {
            Red: xy(r.0, r.1),
            Green: xy(g.0, g.1),
            Blue: xy(b.0, b.1),
        };
        Profile::new_rgb_context(&ctx, white, &primaries, &[&curve, &curve, &curve]).map_err(cms)
    };
    let (mut p, name) = match space {
        OutputSpace::Srgb | OutputSpace::Unconverted => {
            (Profile::new_srgb_context(&ctx), "Flexdrum sRGB")
        }
        OutputSpace::AdobeRgb => (
            matrix(
                &D65,
                [(0.64, 0.33), (0.21, 0.71), (0.15, 0.06)],
                ToneCurve::new(563.0 / 256.0),
            )?,
            "Flexdrum Adobe RGB (1998) compatible",
        ),
        OutputSpace::ProPhoto => (
            matrix(
                &D50,
                [(0.7347, 0.2653), (0.1596, 0.8404), (0.0366, 0.0001)],
                ToneCurve::new(1.8),
            )?,
            "Flexdrum ProPhoto RGB",
        ),
        OutputSpace::DisplayP3 => (
            matrix(
                &D65,
                [(0.680, 0.320), (0.265, 0.690), (0.150, 0.060)],
                srgb_curve(),
            )?,
            "Flexdrum Display P3",
        ),
        OutputSpace::Custom(_) => unreachable!("returned above"),
    };
    p.set_device_class(ProfileClassSignature::DisplayClass);
    let icc = finish(&mut p, name)?;
    cache.lock().unwrap().insert(space, icc.clone());
    Ok(icc)
}

/// A linear (gamma 1.0) RGB profile with sRGB's primaries and D65 white: the space of a
/// linear positive TIFF (`dng::export_linear_tiff`). Built once.
pub(crate) fn linear_srgb_icc() -> Result<Arc<[u8]>> {
    static CACHE: OnceLock<Arc<[u8]>> = OnceLock::new();
    if let Some(b) = CACHE.get() {
        return Ok(b.clone());
    }
    let ctx = ThreadContext::new();
    let primaries = CIExyYTRIPLE {
        Red: xy(0.64, 0.33),
        Green: xy(0.30, 0.60),
        Blue: xy(0.15, 0.06),
    };
    let curve = ToneCurve::new(1.0);
    let mut p =
        Profile::new_rgb_context(&ctx, &D65, &primaries, &[&curve, &curve, &curve]).map_err(cms)?;
    p.set_device_class(ProfileClassSignature::DisplayClass);
    let icc = finish(&mut p, "Flexdrum linear sRGB")?;
    Ok(CACHE.get_or_init(|| icc).clone())
}

fn custom_icc(id: u64) -> Result<Arc<[u8]>> {
    custom(id)
        .map(|c| c.icc.clone())
        .ok_or_else(|| Error::Format("the custom output profile is not loaded".into()))
}

/// A D50 gray profile with a single gamma, as display (output) or input class.
fn gray_profile_icc(curve: &ToneCurve, name: &str, input: bool) -> Result<Arc<[u8]>> {
    let ctx = ThreadContext::new();
    let mut p = Profile::new_gray_context(&ctx, &D50, curve).map_err(cms)?;
    p.set_device_class(if input {
        ProfileClassSignature::InputClass
    } else {
        ProfileClassSignature::DisplayClass
    });
    finish(&mut p, name)
}

fn gray_icc(gamma: f64, label: &str) -> Result<Arc<[u8]>> {
    gray_profile_icc(&ToneCurve::new(gamma), &format!("Flexdrum {label}"), false)
}

/// FlexColor's synthesized gray source profile (`BuildGrayProfile` 0x409d2): a scanner-class
/// gray profile with the gamma [`fit_gray_gamma`] finds for the input profile. The Print and
/// Flat engines' gray gets sRGB's tone curve instead, matching their RGB source.
fn gray_source_icc(input: &InputProfile, source: Source) -> Result<Arc<[u8]>> {
    match source {
        Source::Scanner | Source::Named(_) => {
            let g = fit_gray_gamma(input)?;
            gray_profile_icc(
                &ToneCurve::new(g),
                &format!("Flexdrum scanner gray (gamma {g:.2})"),
                true,
            )
        }
        Source::Srgb => gray_profile_icc(&srgb_curve(), "Flexdrum sRGB gray", true),
    }
}

/// CIE L* of relative luminance `y`.
fn lstar(y: f64) -> f64 {
    let f = if y > 216.0 / 24389.0 {
        y.cbrt()
    } else {
        (24389.0 / 27.0 * y + 16.0) / 116.0
    };
    116.0 * f - 16.0
}

/// The gamma of FlexColor's synthesized gray profile (`GrayProfile` 0x40c84, `GrayDiff` 0x3c868):
/// for g = 1.2, 1.25, ... 3.0, the sum over v = 0, 256, ... 65280 of the squared difference
/// between L* of the input profile at R=G=B=v (profile default intent) and L* of gamma g at v;
/// the g with the smallest sum wins (2.2 if nothing beats it).
pub fn fit_gray_gamma(input: &InputProfile) -> Result<f64> {
    static CACHE: OnceLock<Mutex<HashMap<u64, f64>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(g) = cache.lock().unwrap().get(&input.id) {
        return Ok(*g);
    }
    let ctx = ThreadContext::new();
    let src = Profile::new_icc_context(&ctx, input.icc()).map_err(cms)?;
    let lab = Profile::new_lab4_context(&ctx, &D50).map_err(cms)?;
    let t: Transform<[u16; 3], [f64; 3], ThreadContext, DisallowCache> =
        Transform::new_flags_context(
            &ctx,
            &src,
            PixelFormat::RGB_16,
            &lab,
            PixelFormat::Lab_DBL,
            src.header_rendering_intent(),
            Flags::NO_CACHE,
        )
        .map_err(cms)?;
    let grays: Vec<[u16; 3]> = (0..=65280u32).step_by(256).map(|v| [v as u16; 3]).collect();
    let mut l = vec![[0.0f64; 3]; grays.len()];
    t.transform_pixels(&grays, &mut l);
    drop(t);
    let mut best = (f64::INFINITY, 2.2);
    for k in 0..37 {
        let g = 1.2 + 0.05 * f64::from(k);
        let diff: f64 = grays
            .iter()
            .zip(&l)
            .map(|(v, lab)| {
                let d = lab[0] - lstar((f64::from(v[0]) / 65535.0).powf(g));
                d * d
            })
            .sum();
        if diff < best.0 {
            best = (diff, g);
        }
    }
    let g = (best.1 * 100.0).round() / 100.0;
    cache.lock().unwrap().insert(input.id, g);
    Ok(g)
}

pub use crate::cie::D50_XYZ;

/// Linear sRGB to XYZ D50 (Bradford adapted from D65), as in Little CMS's sRGB profile. Rows are
/// X, Y, Z; each row sums to [`D50_XYZ`], so R=G=B is D50 gray.
pub const SRGB_TO_XYZ_D50: [[f64; 3]; 3] = [
    [0.436_074_7, 0.385_064_9, 0.143_080_4],
    [0.222_504_5, 0.716_878_6, 0.060_616_9],
    [0.013_932_2, 0.097_104_5, 0.714_173_3],
];

/// A 3x3 from linear scanner RGB (each channel relative to open light, so R=G=B is the lamp's
/// own neutral) to XYZ D50. What DNG exports use for their color matrices.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinearMatrix {
    /// Rows X, Y, Z. `to_xyz * [1, 1, 1]` is [`D50_XYZ`].
    pub to_xyz: [[f64; 3]; 3],
    /// Fitted from a measured profile (true), or the approximate profile's sRGB primaries.
    pub fitted: bool,
    /// Mean CIE76 Delta E between the matrix and the profile over the fit samples (0 when not
    /// fitted).
    pub mean_delta_e: f64,
}

impl InputProfile {
    /// The scanner profile as a matrix on linear data. The profile describes the classic engine's
    /// output, which is the gamma-2.0 encoding of the linear scan (FlexColor's `CGammaCurve`
    /// with Gamma 2.0 is the identity on it; levels and curves of a default positive left out).
    /// So a grid of linear values is encoded with gamma 2.0, sent through the profile's
    /// colorimetric table (relative colorimetric, A2B1) to XYZ D50, and a matrix is fitted by
    /// least squares with open light (R=G=B=1) held at D50 white. The approximate profile is
    /// sRGB, so it gives [`SRGB_TO_XYZ_D50`].
    pub fn linear_matrix(&self) -> Result<LinearMatrix> {
        if self.is_approximate() {
            return Ok(LinearMatrix {
                to_xyz: SRGB_TO_XYZ_D50,
                fitted: false,
                mean_delta_e: 0.0,
            });
        }
        let ctx = ThreadContext::new();
        let src = Profile::new_icc_context(&ctx, self.icc()).map_err(cms)?;
        let xyz = Profile::new_xyz_context(&ctx);
        let t: Transform<[f64; 3], [f64; 3], ThreadContext, DisallowCache> =
            Transform::new_flags_context(
                &ctx,
                &src,
                PixelFormat::RGB_DBL,
                &xyz,
                PixelFormat::XYZ_DBL,
                Intent::RelativeColorimetric,
                Flags::NO_CACHE,
            )
            .map_err(cms)?;
        const LEVELS: [f64; 7] = [0.03, 0.08, 0.18, 0.35, 0.6, 0.85, 1.0];
        let mut lin = Vec::with_capacity(LEVELS.len().pow(3));
        for r in LEVELS {
            for g in LEVELS {
                for b in LEVELS {
                    lin.push([r, g, b]);
                }
            }
        }
        // Gamma 2.0 fits the 848 profile best (mean Delta E 7.4; 1.8 gives 8.2, 2.2 gives 8.0).
        let device: Vec<[f64; 3]> = lin.iter().map(|p| p.map(f64::sqrt)).collect();
        let mut target = vec![[0.0; 3]; device.len()];
        t.transform_pixels(&device, &mut target);
        let to_xyz = fit_matrix(&lin, &target, D50_XYZ);
        let mean_delta_e = lin
            .iter()
            .zip(&target)
            .map(|(l, want)| delta_e(mul3(&to_xyz, *l), *want))
            .sum::<f64>()
            / lin.len() as f64;
        Ok(LinearMatrix {
            to_xyz,
            fitted: true,
            mean_delta_e,
        })
    }
}

/// `m * v`.
pub fn mul3(m: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

/// Least-squares 3x3 with `m * [1, 1, 1] = white`: per row, the third coefficient is fixed by the
/// constraint and the other two solve a 2x2 normal system.
fn fit_matrix(src: &[[f64; 3]], dst: &[[f64; 3]], white: [f64; 3]) -> [[f64; 3]; 3] {
    std::array::from_fn(|row| {
        let w = white[row];
        let (mut a00, mut a01, mut a11, mut b0, mut b1) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for (s, d) in src.iter().zip(dst) {
            let (u, v) = (s[0] - s[2], s[1] - s[2]);
            let y = d[row] - w * s[2];
            a00 += u * u;
            a01 += u * v;
            a11 += v * v;
            b0 += u * y;
            b1 += v * y;
        }
        let det = a00 * a11 - a01 * a01;
        let m0 = (b0 * a11 - b1 * a01) / det;
        let m1 = (a00 * b1 - a01 * b0) / det;
        [m0, m1, w - m0 - m1]
    })
}

/// CIE76 Delta E between two D50 XYZ colors.
fn delta_e(a: [f64; 3], b: [f64; 3]) -> f64 {
    use crate::cie::{delta_e76, xyz_to_lab};
    delta_e76(xyz_to_lab(a, D50_XYZ), xyz_to_lab(b, D50_XYZ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_keeps_a_name_with_letters_outside_ascii() {
        let dir = std::env::temp_dir().join(format!("fd-icc-name-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in [
            "My 848",
            "F\u{f6}hn 848",
            "\u{65e5}\u{672c}\u{8a9e} 848",
            "Why? 848",
        ] {
            let icc = crate::it8::SYNTHETIC_SCANNER.icc(name).unwrap();
            let file = dir.join("p.icc");
            std::fs::write(&file, icc).unwrap();
            assert_eq!(InputProfile::from_file(&file).unwrap().name(), name);
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    fn lab_of(icc: &[u8], px: [u16; 3]) -> [f64; 3] {
        let ctx = ThreadContext::new();
        let p = Profile::new_icc_context(&ctx, icc).unwrap();
        let lab = Profile::new_lab4_context(&ctx, &D50).unwrap();
        let t: Transform<[u16; 3], [f64; 3], ThreadContext, DisallowCache> =
            Transform::new_flags_context(
                &ctx,
                &p,
                PixelFormat::RGB_16,
                &lab,
                PixelFormat::Lab_DBL,
                Intent::RelativeColorimetric,
                Flags::NO_CACHE,
            )
            .unwrap();
        let mut out = [[0.0; 3]];
        t.transform_pixels(&[px], &mut out);
        out[0]
    }

    fn ramp() -> Image {
        let mut img = Image::new(64, 4);
        for (i, v) in img.data.iter_mut().enumerate() {
            *v = ((i * 997) % 16384) as u16;
        }
        img
    }

    fn opts(rgb: OutputSpace, gray: GrayOutput) -> ColorOptions {
        ColorOptions {
            rgb,
            gray,
            input: Some(Arc::new(InputProfile::approximate())),
        }
    }

    #[test]
    fn srgb_to_srgb_is_identity() {
        let c = opts(OutputSpace::Srgb, GrayOutput::Gamma22)
            .conversion(Source::Srgb, false)
            .unwrap();
        assert!(c.is_identity());
        assert_eq!(c.description(), "Flexdrum sRGB");
        // Through the CMM: the approximate scanner profile is sRGB, so the round trip lands within
        // a level or two of 14 bits.
        let c = opts(OutputSpace::Srgb, GrayOutput::Gamma22)
            .conversion(Source::Scanner, false)
            .unwrap();
        assert!(!c.is_identity());
        let before = ramp();
        let mut after = before.clone();
        c.apply(&mut after);
        let worst = before
            .data
            .iter()
            .zip(&after.data)
            .map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs())
            .max()
            .unwrap();
        assert!(worst <= 8, "worst {worst}");
    }

    #[test]
    fn output_profiles_are_tagged_and_keep_white_and_neutrals() {
        for space in OutputSpace::ALL {
            let c = opts(space, GrayOutput::Gamma22)
                .conversion(Source::Scanner, false)
                .unwrap();
            assert!(!c.icc().is_empty());
            assert_eq!(
                profile_description(c.icc()).as_deref(),
                Some(c.description())
            );
            let mut img =
                Image::from_interleaved(3, vec![16383, 16383, 16383, 0, 0, 0, 8000, 8000, 8000]);
            c.apply(&mut img);
            assert!(
                img.data[..3].iter().all(|&v| v >= 16380),
                "{space:?} {img:?}"
            );
            assert!(img.data[3..6].iter().all(|&v| v <= 3), "{space:?} {img:?}");
            let mid = &img.data[6..9];
            let spread = mid.iter().max().unwrap() - mid.iter().min().unwrap();
            assert!(spread <= 8, "{space:?} gray not neutral: {mid:?}");
            // Neutrals stay neutral in L*a*b*.
            let lab = lab_of(c.icc(), [mid[0] << 2, mid[1] << 2, mid[2] << 2]);
            assert!(
                lab[1].abs() < 0.5 && lab[2].abs() < 0.5,
                "{space:?} {lab:?}"
            );
        }
        assert_eq!(
            opts(OutputSpace::AdobeRgb, GrayOutput::Gamma22)
                .conversion(Source::Srgb, false)
                .unwrap()
                .description(),
            "Flexdrum Adobe RGB (1998) compatible"
        );
    }

    #[test]
    fn wider_spaces_pull_saturated_srgb_inward() {
        let red = |space| {
            let c = opts(space, GrayOutput::Gamma22)
                .conversion(Source::Srgb, false)
                .unwrap();
            let mut img = Image::from_interleaved(1, vec![16383, 0, 0]);
            c.apply(&mut img);
            img.data
        };
        let srgb = red(OutputSpace::Srgb);
        let adobe = red(OutputSpace::AdobeRgb);
        let pro = red(OutputSpace::ProPhoto);
        assert_eq!(srgb, vec![16383, 0, 0]);
        assert!(adobe[0] < 16383 && adobe[1] > 0, "{adobe:?}");
        assert!(pro[0] < adobe[0], "{pro:?} vs {adobe:?}");
    }

    #[test]
    fn unconverted_embeds_the_source_profile() {
        let input = Arc::new(InputProfile::approximate());
        let o = ColorOptions {
            input: Some(input.clone()),
            ..ColorOptions::unconverted()
        };
        let c = o.conversion(Source::Scanner, false).unwrap();
        assert!(c.is_identity());
        assert_eq!(c.icc(), input.icc());
        assert_eq!(c.description(), APPROXIMATE_NAME);
        let c = o.conversion(Source::Srgb, false).unwrap();
        assert_eq!(c.description(), "Flexdrum sRGB");
        let c = o.conversion(Source::Scanner, true).unwrap();
        assert!(c.is_identity());
        assert!(c.description().starts_with("Flexdrum scanner gray (gamma"));
    }

    #[test]
    fn built_profiles_are_reproducible() {
        let build = || {
            let ctx = ThreadContext::new();
            finish(&mut Profile::new_srgb_context(&ctx), "x").unwrap()
        };
        let a = build();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        assert_eq!(a, build());
        assert!(a[84..100].iter().all(|&b| b == 0), "no profile ID");
        assert_eq!(&a[24..26], &[0x07, 0xea]);
    }

    #[test]
    fn approximate_profile_is_a_labeled_scanner_profile() {
        let a = InputProfile::approximate();
        assert!(a.is_approximate());
        let p = parse(a.icc()).unwrap();
        assert_eq!(p.device_class(), ProfileClassSignature::InputClass);
        assert_eq!(describe(&p).as_deref(), Some(APPROXIMATE_NAME));
        assert_eq!(a, InputProfile::approximate());
    }

    #[test]
    fn gray_fit_recovers_a_pure_gamma() {
        // An input profile that is exactly gamma 2.0 on its neutral axis fits 2.0; sRGB's curve
        // is closest to 2.2 in L*.
        let ctx = ThreadContext::new();
        let prim = CIExyYTRIPLE {
            Red: xy(0.64, 0.33),
            Green: xy(0.30, 0.60),
            Blue: xy(0.15, 0.06),
        };
        let c = ToneCurve::new(2.0);
        let mut p = Profile::new_rgb_context(&ctx, &D50, &prim, &[&c, &c, &c]).unwrap();
        let icc = finish(&mut p, "gamma 2").unwrap();
        let g2 = InputProfile::new("gamma 2".into(), ProfileOrigin::Approximate, icc.to_vec());
        assert!((fit_gray_gamma(&g2).unwrap() - 2.0).abs() < 1e-9);
        let srgb = fit_gray_gamma(&InputProfile::approximate()).unwrap();
        assert!((2.15..=2.3).contains(&srgb), "{srgb}");
    }

    #[test]
    fn gray_conversion_maps_ends_and_follows_the_gamma_ratio() {
        let c = opts(OutputSpace::AdobeRgb, GrayOutput::Gamma18)
            .conversion(Source::Srgb, true)
            .unwrap();
        let mut img =
            Image::from_interleaved(3, vec![0, 0, 0, 8192, 8192, 8192, 16383, 16383, 16383]);
        c.apply(&mut img);
        assert_eq!(&img.data[..3], &[0, 0, 0]);
        assert!(img.data[6] >= 16380);
        // sRGB 0.5 is Y 0.214; gamma 1.8 encodes that as 0.425.
        let mid = f64::from(img.data[3]) / 16383.0;
        assert!((mid - 0.425).abs() < 0.01, "{mid}");
    }

    #[test]
    fn a_setting_named_profile_is_used_unless_one_was_chosen() {
        let dir = std::env::temp_dir().join(format!("flexdrum-named-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let ctx = ThreadContext::new();
        let mut p = Profile::new_srgb_context(&ctx);
        p.set_device_class(ProfileClassSignature::InputClass);
        let icc = finish(&mut p, "named stand-in").unwrap();
        // One folder down, in the underscore spelling of FlexColor's Windows installs.
        std::fs::write(dir.join("sub").join("TEST_INPUT_A_B.ICM"), &icc).unwrap();
        let dirs = [dir.clone()];
        let id = named_in("Test Input A & B", &dirs).expect("found");
        assert_eq!(
            named_in("Test Input A & B", &[]),
            Some(id),
            "cached by name"
        );
        for none in ["", ".dp:", "Not Installed Here"] {
            assert_eq!(named_in(none, &dirs), None, "{none:?}");
        }
        let named = named_profile(id).unwrap();
        assert!(!named.is_chosen());

        let found = ColorOptions {
            input: Some(Arc::new(InputProfile::approximate())),
            ..ColorOptions::default()
        };
        let c = found.conversion(Source::Named(id), false).unwrap();
        assert_eq!(c.key.input, id);
        assert_eq!(c.key.source, Source::Scanner);
        let mut other = Profile::new_srgb_context(&ctx);
        other.set_device_class(ProfileClassSignature::InputClass);
        std::fs::write(
            dir.join("chosen.icc"),
            finish(&mut other, "chosen").unwrap(),
        )
        .unwrap();
        let chosen = ColorOptions {
            input: Some(Arc::new(
                InputProfile::from_file(&dir.join("chosen.icc")).unwrap(),
            )),
            ..ColorOptions::default()
        };
        let c = chosen.conversion(Source::Named(id), false).unwrap();
        assert_eq!(c.key.input, chosen.input().id(), "a chosen profile wins");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_profile_kept_from_a_download_is_found_after_the_import() {
        let dir = std::env::temp_dir().join(format!("flexdrum-kept-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let name = "Flextight Kept Test";
        set_kept_profiles(dir.clone());
        assert_eq!(named_input(name), None);
        let approximate = InputProfile::approximate();
        std::fs::write(dir.join(format!("{name}.icc")), approximate.icc()).unwrap();
        set_kept_profiles(dir.clone());
        assert_eq!(named_input(name), Some(approximate.id()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn locate_prefers_the_env_file_and_falls_back_to_approximate() {
        let dir = std::env::temp_dir().join(format!("flexdrum-icc-{}", std::process::id()));
        let sub = dir.join("Flextight Input");
        std::fs::create_dir_all(&sub).unwrap();
        // A stand-in written under the 848's Windows file name, one folder down.
        let ctx = ThreadContext::new();
        let mut p = Profile::new_srgb_context(&ctx);
        let icc = finish(&mut p, "stand-in").unwrap();
        std::fs::write(sub.join("FLEXTIGHT_X1_848_646.ICC"), &icc).unwrap();
        let found = InputProfile::locate(std::slice::from_ref(&dir));
        if std::env::var_os(INPUT_PROFILE_ENV).is_none() {
            assert_eq!(found.name(), "stand-in");
            assert!(matches!(found.origin(), ProfileOrigin::Installed(_)));
            assert!(!found.is_chosen());
        }
        let empty = dir.join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(find_848(&empty).is_none());
        std::fs::write(empty.join("x.icc"), b"not a profile").unwrap();
        assert!(InputProfile::from_file(&empty.join("x.icc")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Display BGRA of a 14-bit image.
    fn bgra(t: &DisplayTransform, img: &Image) -> Vec<u8> {
        let mut out = vec![0u8; img.width * img.height * 4];
        t.to_bgra(img, &mut out);
        out
    }

    #[test]
    fn srgb_output_on_an_srgb_display_is_identity() {
        let display = DisplayProfile::srgb();
        assert_eq!(display.name(), "Flexdrum sRGB");
        let srgb = rgb_icc(OutputSpace::Srgb).unwrap();
        let t = DisplayTransform::new(&srgb, &display).unwrap();
        assert!(t.is_identity());
        let img = ramp();
        let out = bgra(&t, &img);
        for (px, src) in out.chunks(4).zip(img.data.chunks(3)) {
            assert_eq!(px[3], 255);
            for (k, &v) in [px[2], px[1], px[0]].iter().enumerate() {
                // The old unmanaged viewer's `>> 6`, within the rounding.
                let old = (src[k] >> 6) as i32;
                assert!((i32::from(v) - old).abs() <= 1, "{src:?} -> {px:?}");
            }
        }
        // Through the CMM: another serialization of sRGB (Little CMS's own) as the display.
        let other = DisplayProfile::from_icc(Profile::new_srgb().icc().unwrap()).unwrap();
        assert_ne!(other.id(), display.id());
        let cmm = DisplayTransform::new(&srgb, &other).unwrap();
        assert!(!cmm.is_identity());
        let worst = out
            .iter()
            .zip(bgra(&cmm, &img))
            .map(|(a, b)| (i32::from(*a) - i32::from(b)).abs())
            .max()
            .unwrap();
        assert!(worst <= 1, "worst {worst}");
    }

    #[test]
    fn display_transforms_map_gray_to_neutral_and_narrow_wide_colors() {
        let srgb = DisplayProfile::srgb();
        // A gray export (gamma 2.2) on an sRGB display: neutral, ends kept.
        let gray = gray_icc(2.2, "Gray gamma 2.2").unwrap();
        let t = DisplayTransform::new(&gray, &srgb).unwrap();
        let mut img = Image::new(3, 1);
        img.data = vec![0, 0, 0, 8192, 8192, 8192, 16383, 16383, 16383];
        let out = bgra(&t, &img);
        assert_eq!(&out[0..3], &[0, 0, 0]);
        assert_eq!(&out[8..11], &[255, 255, 255]);
        let mid = &out[4..7];
        assert!(mid[0] == mid[1] && mid[1] == mid[2], "{mid:?}");
        // sRGB's red on a Display P3 screen is a less saturated P3 red.
        let p3 =
            DisplayProfile::from_icc(rgb_icc(OutputSpace::DisplayP3).unwrap().to_vec()).unwrap();
        let t = DisplayTransform::new(&rgb_icc(OutputSpace::Srgb).unwrap(), &p3).unwrap();
        let red = Image::from_interleaved(1, vec![16383, 0, 0]);
        let px = bgra(&t, &red);
        let (b, g, r) = (px[0], px[1], px[2]);
        assert!(r > 220 && g > 40 && b > 20 && g < 90 && b < 70, "{px:?}");
        // Not an RGB profile, or not a display one.
        assert!(DisplayProfile::from_icc(gray.to_vec()).is_err());
        assert!(DisplayProfile::from_icc(vec![1, 2, 3]).is_err());
    }

    /// How far display RGB `got` (BGRA) is from `want`, per pixel: the largest channel's
    /// difference in 8-bit levels.
    fn levels_off(got: &[u8], want: &[[u8; 3]]) -> Vec<u8> {
        got.chunks(4)
            .zip(want)
            .map(|(p, q)| {
                [p[2], p[1], p[0]]
                    .into_iter()
                    .zip(*q)
                    .map(|(a, b)| a.abs_diff(b))
                    .max()
                    .unwrap()
            })
            .collect()
    }

    /// The viewer's one-pass transform against an exact (floating point) conversion of the
    /// 16-bit export to the display, over a grid of 14-bit RGB and a finer one of the shadows, for
    /// every output space, both sources, two displays, the approximate scanner profile and (when
    /// present) the real 848's. From matrix profiles it is within one 8-bit level, where the two
    /// passes it replaces strayed up to 30 in saturated shadows; through the 848's lookup tables
    /// it is never further off than the two passes. Gray is joined exactly.
    #[test]
    fn joined_view_transforms_show_the_export() {
        let cube = |n: u32, top: u32| {
            (0..=n)
                .flat_map(move |r| (0..=n).flat_map(move |g| (0..=n).map(move |b| [r, g, b])))
                .map(move |p| p.map(|v| (v * top / n) as u16))
        };
        // 47 steps: off the nodes of Little CMS's tables, where the errors are.
        let grid: Vec<[u16; 3]> = cube(47, 16383).chain(cube(16, 2000)).collect();
        let img = Image::from_interleaved(grid.len(), grid.concat());
        let p3 =
            DisplayProfile::from_icc(rgb_icc(OutputSpace::DisplayP3).unwrap().to_vec()).unwrap();
        let displays = [DisplayProfile::srgb(), Arc::new(p3)];
        let inputs: Vec<_> = [Some(InputProfile::approximate()), vendor_848()]
            .into_iter()
            .flatten()
            .map(Arc::new)
            .collect();
        let shown = |t: &ViewTransform| {
            let mut out = vec![0u8; img.width * 4];
            t.to_bgra(&img, &mut out);
            out
        };
        let mut joined = 0;
        for input in &inputs {
            for source in [Source::Scanner, Source::Srgb] {
                for space in OutputSpace::ALL {
                    let c = ColorOptions {
                        rgb: space,
                        gray: GrayOutput::Gamma22,
                        input: Some(input.clone()),
                    }
                    .conversion(source, false)
                    .unwrap();
                    for display in &displays {
                        let t = ViewTransform::new(&c, display, ViewAccuracy::Standard).unwrap();
                        let steps = ViewTransform::steps(&c, display).unwrap();
                        assert!(!steps.is_joined());
                        if !t.is_joined() {
                            continue;
                        }
                        joined += 1;
                        let mut export = img.clone();
                        c.apply(&mut export);
                        let want = exact_display_rgb(c.icc(), display, &export).unwrap();
                        let (one, two) = (
                            levels_off(&shown(&t), &want),
                            levels_off(&shown(&steps), &want),
                        );
                        let stray = |e: &[u8]| e.iter().filter(|&&v| v > 1).count();
                        let worst = |e: &[u8]| *e.iter().max().unwrap();
                        let what = format!(
                            "{} {source:?} {space:?} {}: joined {} levels, {} past 1; steps {}, {}",
                            input.name(),
                            display.name(),
                            worst(&one),
                            stray(&one),
                            worst(&two),
                            stray(&two),
                        );
                        eprintln!("{what}");
                        if input.is_approximate() || source == Source::Srgb {
                            assert!(worst(&one) <= 1, "{what}");
                        } else {
                            assert!(worst(&one) <= worst(&two), "{what}");
                            assert!(stray(&one) <= stray(&two), "{what}");
                        }
                    }
                }
                let c = ColorOptions {
                    input: Some(input.clone()),
                    ..ColorOptions::default()
                }
                .conversion(source, true)
                .unwrap();
                let t = ViewTransform::new(&c, &displays[1], ViewAccuracy::Standard).unwrap();
                assert!(t.is_joined());
                let steps = ViewTransform::steps(&c, &displays[1]).unwrap();
                assert_eq!(shown(&t), shown(&steps));
            }
        }
        // Per input profile: 4 converting spaces from the scanner and 3 from sRGB on 2 displays,
        // less sRGB and P3 exports on their own displays (nothing for the CMM to do there).
        assert_eq!(joined, 11 * inputs.len());
    }

    /// The accuracy choice reaches the lookup table and is part of the cache key.
    #[test]
    fn view_accuracy_sets_the_grid_and_the_cache_key() {
        let c = ColorOptions {
            rgb: OutputSpace::AdobeRgb,
            input: Some(Arc::new(InputProfile::approximate())),
            ..ColorOptions::default()
        }
        .conversion(Source::Scanner, false)
        .unwrap();
        let display = DisplayProfile::srgb();
        let make = |a| ViewTransform::new(&c, &display, a).unwrap();
        let (std, high) = (make(ViewAccuracy::Standard), make(ViewAccuracy::High));
        assert_eq!(std.grid_points(), Some(65));
        assert_eq!(high.grid_points(), Some(97));
        assert!(!Arc::ptr_eq(&std, &high));
        // Each choice is served its own table, not the other's from the cache.
        assert_eq!(make(ViewAccuracy::Standard).grid_points(), Some(65));
        assert_eq!(make(ViewAccuracy::High).grid_points(), Some(97));
        assert_eq!(ViewAccuracy::default(), ViewAccuracy::Standard);
    }

    /// Build time and accuracy per table size, for docs/perf/view-render-one-pass.md:
    /// `cargo test --release -p flexdrum-imaging view_accuracy_cost -- --ignored --nocapture`
    /// (with `FLEXDRUM_VENDOR_DIR` for the real 848 profile).
    #[test]
    #[ignore = "timing and accuracy report"]
    fn view_accuracy_cost() {
        let cube = |n: u32, top: u32| {
            (0..=n)
                .flat_map(move |r| (0..=n).flat_map(move |g| (0..=n).map(move |b| [r, g, b])))
                .map(move |p| p.map(|v| (v * top / n) as u16))
        };
        let grid: Vec<[u16; 3]> = cube(47, 16383).chain(cube(16, 2000)).collect();
        let img = Image::from_interleaved(grid.len(), grid.concat());
        let display = DisplayProfile::srgb();
        let inputs: Vec<_> = [Some(InputProfile::approximate()), vendor_848()]
            .into_iter()
            .flatten()
            .map(Arc::new)
            .collect();
        for input in &inputs {
            for space in [OutputSpace::AdobeRgb, OutputSpace::ProPhoto] {
                let c = ColorOptions {
                    rgb: space,
                    gray: GrayOutput::Gamma22,
                    input: Some(input.clone()),
                }
                .conversion(Source::Scanner, false)
                .unwrap();
                let mut export = img.clone();
                c.apply(&mut export);
                let want = exact_display_rgb(c.icc(), &display, &export).unwrap();
                let steps = ViewTransform::steps(&c, &display).unwrap();
                let mut out = vec![0u8; img.width * 4];
                steps.to_bgra(&img, &mut out);
                let off = levels_off(&out, &want);
                eprintln!(
                    "{} {space:?} steps: worst {}, {} past 1 of {}",
                    input.name(),
                    off.iter().max().unwrap(),
                    off.iter().filter(|&&v| v > 1).count(),
                    off.len()
                );
                for points in [33, 49, 65, 97] {
                    let mut times: Vec<_> = (0..5)
                        .map(|_| {
                            let t0 = std::time::Instant::now();
                            let t = ViewTransform::build(&c, &display, Some(points)).unwrap();
                            (t0.elapsed(), t)
                        })
                        .collect();
                    times.sort_by_key(|t| t.0);
                    let (best, t) = &times[0];
                    t.to_bgra(&img, &mut out);
                    let off = levels_off(&out, &want);
                    eprintln!(
                        "{} {space:?} {points} points: build {best:?} (median {:?}), worst {}, {} past 1",
                        input.name(),
                        times[2].0,
                        off.iter().max().unwrap(),
                        off.iter().filter(|&&v| v > 1).count()
                    );
                }
            }
        }
    }

    /// The real 848 profile from a local vendor folder (`FLEXDRUM_VENDOR_DIR`, else the repo's
    /// git-ignored `vendor/`); these checks skip without it.
    fn vendor_848() -> Option<InputProfile> {
        let dir = std::env::var_os("FLEXDRUM_VENDOR_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor"));
        InputProfile::from_file(&dir.join("profiles").join(FLEXTIGHT_848_FILES[0])).ok()
    }

    /// Patches (14-bit scanner RGB) and what ColorSync made of them through the 848 profile,
    /// perceptual, as 8-bit sRGB and Adobe RGB (`sips --matchTo` on macOS 27 with our output
    /// profiles; numbers only, no profile data). R=G=B comes out green-yellow: the profile's
    /// neutral axis is not the scanner's R=G=B.
    const PATCHES: [[u16; 3]; 15] = [
        [0, 0, 0],
        [1024, 1024, 1024],
        [2048, 2048, 2048],
        [4096, 4096, 4096],
        [6000, 6000, 6000],
        [8192, 8192, 8192],
        [10000, 10000, 10000],
        [12288, 12288, 12288],
        [14000, 14000, 14000],
        [16383, 16383, 16383],
        [12000, 4000, 3000],
        [3000, 11000, 5000],
        [2000, 4000, 12000],
        [9000, 9000, 2000],
        [14000, 9000, 7000],
    ];
    const COLORSYNC_SRGB: [[u8; 3]; 15] = [
        [0, 0, 0],
        [19, 27, 17],
        [35, 47, 35],
        [68, 81, 66],
        [96, 110, 96],
        [130, 141, 128],
        [156, 166, 154],
        [190, 198, 189],
        [217, 221, 216],
        [255, 255, 255],
        [184, 57, 47],
        [3, 185, 34],
        [0, 77, 202],
        [160, 146, 0],
        [222, 143, 106],
    ];
    const COLORSYNC_ADOBE: [[u8; 3]; 15] = [
        [0, 0, 0],
        [28, 32, 25],
        [43, 50, 40],
        [73, 82, 68],
        [100, 109, 97],
        [132, 140, 128],
        [158, 165, 153],
        [191, 197, 188],
        [217, 220, 215],
        [255, 255, 255],
        [159, 60, 51],
        [104, 184, 56],
        [0, 78, 197],
        [154, 144, 0],
        [202, 141, 108],
    ];

    #[test]
    fn vendor_848_matches_colorsync() {
        let Some(p) = vendor_848() else {
            eprintln!("skipped: no vendor 848 profile");
            return;
        };
        let input = Arc::new(p);
        for (space, want) in [
            (OutputSpace::Srgb, COLORSYNC_SRGB),
            (OutputSpace::AdobeRgb, COLORSYNC_ADOBE),
        ] {
            let c = ColorOptions {
                rgb: space,
                gray: GrayOutput::Gamma22,
                input: Some(input.clone()),
            }
            .conversion(Source::Scanner, false)
            .unwrap();
            let mut img = Image::from_interleaved(PATCHES.len(), PATCHES.concat());
            c.apply(&mut img);
            for (i, (got, want)) in img.data.chunks(3).zip(want).enumerate() {
                for k in 0..3 {
                    let d = (i32::from(got[k] >> 6) - i32::from(want[k])).abs();
                    assert!(d <= 3, "{space:?} patch {i}: {got:?} vs ColorSync {want:?}");
                }
            }
        }
    }

    /// The viewer with the real profile on an sRGB display: the export's conversion (to Adobe
    /// RGB, the default) then Adobe RGB to the display shows what ColorSync makes of the scanner
    /// data in sRGB, R=G=B's green-yellow cast included.
    #[test]
    fn vendor_848_viewer_shows_what_colorsync_shows() {
        let Some(p) = vendor_848() else {
            eprintln!("skipped: no vendor 848 profile");
            return;
        };
        let c = ColorOptions {
            input: Some(Arc::new(p)),
            ..ColorOptions::default()
        }
        .conversion(Source::Scanner, false)
        .unwrap();
        let t = DisplayTransform::new(c.icc(), &DisplayProfile::srgb()).unwrap();
        let mut img = Image::from_interleaved(PATCHES.len(), PATCHES.concat());
        c.apply(&mut img);
        let out = bgra(&t, &img);
        for (i, (px, want)) in out.chunks(4).zip(COLORSYNC_SRGB).enumerate() {
            let got = [px[2], px[1], px[0]];
            for k in 0..3 {
                let d = (i32::from(got[k]) - i32::from(want[k])).abs();
                assert!(d <= 4, "patch {i}: {got:?} vs ColorSync {want:?}");
            }
        }
        // Scanner R=G=B midtones show green: what the export holds, no longer hidden.
        let mid = &out[5 * 4..5 * 4 + 4];
        assert!(mid[1] > mid[2] + 5 && mid[1] > mid[0] + 5, "{mid:?}");
    }

    #[test]
    fn vendor_848_profile_converts() {
        let Some(p) = vendor_848() else {
            eprintln!("skipped: no vendor 848 profile");
            return;
        };
        assert_eq!(p.name(), "Flextight X1 848 & 646");
        // FlexColor's fit for the 848 lands near the gamma-2 encoding of its scanner data.
        let g = fit_gray_gamma(&p).unwrap();
        assert!((1.8..=2.2).contains(&g), "{g}");
        let o = ColorOptions {
            input: Some(Arc::new(p)),
            ..ColorOptions::default()
        };
        let c = o.conversion(Source::Scanner, false).unwrap();
        assert_eq!(c.description(), "Flexdrum Adobe RGB (1998) compatible");
        let mut img = Image::from_interleaved(2, vec![16383, 16383, 16383, 0, 0, 0]);
        c.apply(&mut img);
        assert!(img.data[..3].iter().all(|&v| v > 16000), "{img:?}");
        assert!(img.data[3..].iter().all(|&v| v < 200), "{img:?}");
        let gray = o.conversion(Source::Scanner, true).unwrap();
        assert!(!gray.is_identity());
    }

    #[test]
    fn approximate_matrix_is_srgb_and_keeps_white() {
        let m = InputProfile::approximate().linear_matrix().unwrap();
        assert!(!m.fitted);
        let w = mul3(&m.to_xyz, [1.0; 3]);
        for c in 0..3 {
            assert!((w[c] - D50_XYZ[c]).abs() < 5e-4, "{w:?}");
        }
    }

    #[test]
    fn matrix_fit_recovers_a_known_matrix() {
        let src: Vec<[f64; 3]> = (0..27)
            .map(|i| {
                [
                    (i % 3) as f64 * 0.4 + 0.1,
                    (i / 3 % 3) as f64 * 0.4 + 0.1,
                    (i / 9) as f64 * 0.4 + 0.1,
                ]
            })
            .collect();
        let dst: Vec<[f64; 3]> = src.iter().map(|s| mul3(&SRGB_TO_XYZ_D50, *s)).collect();
        let white = mul3(&SRGB_TO_XYZ_D50, [1.0; 3]);
        let m = fit_matrix(&src, &dst, white);
        for r in 0..3 {
            for c in 0..3 {
                assert!((m[r][c] - SRGB_TO_XYZ_D50[r][c]).abs() < 1e-9, "{m:?}");
            }
        }
        assert!(delta_e(D50_XYZ, D50_XYZ) < 1e-9);
    }

    #[test]
    fn vendor_848_linear_matrix() {
        let Some(p) = vendor_848() else {
            eprintln!("skipped: no vendor 848 profile");
            return;
        };
        let m = p.linear_matrix().unwrap();
        eprintln!(
            "848 linear matrix {:?}, mean dE {:.2}",
            m.to_xyz, m.mean_delta_e
        );
        assert!(m.fitted);
        let w = mul3(&m.to_xyz, [1.0; 3]);
        for c in 0..3 {
            assert!((w[c] - D50_XYZ[c]).abs() < 1e-9, "{w:?}");
        }
        // Red, green and blue each push their own XYZ corner.
        assert!(m.to_xyz[0][0] > m.to_xyz[0][2] && m.to_xyz[1][1] > m.to_xyz[1][2]);
        assert!(m.to_xyz[2][2] > m.to_xyz[2][0]);
        assert!(m.mean_delta_e < 8.0, "{}", m.mean_delta_e);
    }
}
