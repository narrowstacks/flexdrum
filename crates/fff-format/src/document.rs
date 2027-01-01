//! A scan document: linear scanner data plus a list of non-destructive settings, stored as a
//! 3F file (docs/re/3f-format.md).
//!
//! Two save flavors:
//! * `Flavor::FlexColor` writes what FlexColor 4.8 itself writes: IFD0 holds the gamma-2.0 14-bit
//!   values shifted left by 2, only FlexColor's own settings keys, and FlexColor's resolution tags.
//!   For opening in FlexColor on older machines.
//! * `Flavor::Flexdrum` uses the same layout (FlexColor still opens it) but stores IFD0 as
//!   `sqrt` encoded 16-bit, which inverts exactly to the linear 14-bit scan, and adds Flexdrum's
//!   metadata. Past FlexColor's limits (2 GiB, 65501 lines) it switches to strips of about 1 MB,
//!   and past 4 GiB to BigTIFF; FlexColor could not open those files anyway.
//!
//! A 3F also stores a corrected preview (IFD1 and the 0xC51A thumbnail). This crate does not
//! develop images: [`ScanDocument::write_3f`] takes a [`PreviewDeveloper`] that renders it.

use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::hash::FileHashes;
use crate::image::{Image, gamma2_lut, gamma2_to_linear, to16};
pub use crate::pixels::ScanPixels;
use crate::settings::{self, ImageCorrection, ImageSetting, ScanMetadata, SettingsList};
use crate::tiff::{self, ByteOrder, Entry, IfdSpec, tag, ty};
use crate::{Error, Result};

pub const ENCODING_SQRT16: &str = "sqrt16";
const THUMB_SIDE: usize = 300;
/// Preview IFD long side of the Flexdrum flavor. The strict flavor uses FlexColor's own size
/// (`flexcolor_preview_size`).
const PREVIEW_SIDE: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flavor {
    FlexColor,
    Flexdrum,
}

/// Choices for [`ScanDocument::write_3f`] beyond the flavor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SaveOptions {
    /// Maximum compatibility: the strict flavor also writes the binary settings tag 0xB4C5 that
    /// FlexColor writes next to the XML tag, for FlexColor versions older than 4.x that only read
    /// the binary form (docs/re/3f-format.md §7.3). FlexColor 4.8 reads the XML tag first, so this
    /// is off by default. Ignored for the Flexdrum flavor.
    pub binary_settings: bool,
    /// The program writing the file, for example "Flexdrum 0.1.0": the Flexdrum flavor's TIFF
    /// Software tag, and the metadata block's Software when the document has no block yet. None
    /// leaves the tag out.
    pub software: Option<String>,
}

/// Renders the corrected preview a 3F stores (IFD1 and the 0xC51A thumbnail).
///
/// FlexColor stores the scan developed with the current setting. This crate does not develop
/// images, so the writer asks the caller; [`Uncorrected`] stores the scan without correction.
pub trait PreviewDeveloper {
    /// `preview`: the linear 14-bit scan downscaled to preview size. `setting`: the current
    /// setting (FlexColor's keys only for the strict flavor). `dpi`: the preview's own
    /// resolution. Returns 14-bit RGB; its size is the stored preview's size.
    fn develop_preview(
        &self,
        preview: &Image,
        setting: &ImageSetting,
        dark_std_dev: f32,
        dpi: f64,
    ) -> Image;
}

impl<F: Fn(&Image, &ImageSetting, f32, f64) -> Image> PreviewDeveloper for F {
    fn develop_preview(
        &self,
        preview: &Image,
        setting: &ImageSetting,
        dark: f32,
        dpi: f64,
    ) -> Image {
        self(preview, setting, dark, dpi)
    }
}

/// A [`PreviewDeveloper`] that stores the scan uncorrected, in FlexColor's gamma 2.0. For tools
/// that do not develop; FlexColor and Flexdrum replace the preview when they render the file.
#[derive(Clone, Copy, Debug, Default)]
pub struct Uncorrected;

impl PreviewDeveloper for Uncorrected {
    fn develop_preview(&self, preview: &Image, _: &ImageSetting, _: f32, _: f64) -> Image {
        let g2 = gamma2_lut();
        Image {
            width: preview.width,
            height: preview.height,
            data: preview
                .data
                .iter()
                .map(|v| g2[usize::from((*v).min(16383))])
                .collect(),
        }
    }
}

/// IFD2 of a 3F, its uncorrected preview, as linear 14-bit.
fn linear_preview(t: &mut tiff::TiffFile) -> Result<Image> {
    let u = t.read_pixels(2)?;
    if u.samples != 3 || u.bits != 16 {
        return Err(Error::Format("unexpected preview layout".into()));
    }
    // IFD2 holds v*4 + (v >> 12) of the gamma-2 14-bit values, so v >> 2 recovers them.
    // FlexColor skips the shift when IFD2 carries SMinSampleValue (0x0154), but only camera
    // files (device type 1) write that tag; scanner 3F files never do (docs/re/3f-format.md
    // 5.3, and a real Flextight 848 file has no 0x0154 in IFD2), so no special case is needed.
    Ok(Image {
        width: u.width,
        height: u.height,
        data: u.data.iter().map(|&v| gamma2_to_linear(v >> 2)).collect(),
    })
}

/// FlexColor's preview IFD size for a scan of `width` x `height` (`CCaptureFlow::CalcPreviewResize`
/// 0x28cb74 and `PreviewWidth`/`PreviewHeight`): a divisor `max(w, h) / 800 + 1`, rounded
/// up to even, applied to both sides with integer division. 7153 x 8873 gives 596 x 739, as in the
/// real file (docs/re/3f-format.md §14).
pub fn flexcolor_preview_size(width: usize, height: usize) -> (usize, usize) {
    let mut d = width.max(height) / 800 + 1;
    if d % 2 == 1 {
        d += 1;
    }
    ((width / d).max(1), (height / d).max(1))
}

/// FlexColor refuses a scan with this many raw lines or more (docs/re/3f-format.md §5.1).
pub const FLEXCOLOR_MAX_LINES: usize = 65501;

/// Whether FlexColor could not open a 3F of this size: over 2 GiB of IFD0 data or too many lines.
/// Such scans are saved in the Flexdrum flavor only (BigTIFF above 4 GiB).
pub fn exceeds_flexcolor_limits(width: usize, height: usize) -> bool {
    (width as u64) * (height as u64) * 6 > i32::MAX as u64 || height >= FLEXCOLOR_MAX_LINES
}

/// Samples encoded and written at a time when a scan is saved.
const SAVE_CHUNK: usize = 1 << 22;

/// Linear 14-bit to the lossless 16-bit `sqrt` encoding.
pub fn encode_sqrt16(lin: u16) -> u16 {
    ((f64::from(lin.min(16383)) / 16383.0).sqrt() * 65535.0).round() as u16
}

pub fn decode_sqrt16(v: u16) -> u16 {
    let t = f64::from(v) / 65535.0;
    (t * t * 16383.0).round() as u16
}

/// How 16-bit file samples map to linear 14-bit scanner values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelEncoding {
    /// FlexColor 3F IFD0: gamma-2.0 14-bit values shifted left by 2. Rounds, so data that went
    /// through Photoshop's 15-bit round trip (low bits 0 or 3) decodes to the same values.
    FlexColorGamma2,
    /// Our lossless encoding.
    Sqrt16,
    /// Linear, full 16-bit range (our linear export).
    Linear16,
}

impl PixelEncoding {
    pub fn to_linear(self, v: u16) -> u16 {
        match self {
            PixelEncoding::FlexColorGamma2 => {
                gamma2_to_linear(((u32::from(v) + 2) >> 2).min(16383) as u16)
            }
            PixelEncoding::Sqrt16 => decode_sqrt16(v),
            PixelEncoding::Linear16 => v >> 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DateTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl DateTime {
    /// Current UTC time. Only for synthetic documents; real scans pass their event time down.
    pub fn now() -> DateTime {
        DateTime::from_system(SystemTime::now())
    }

    /// A system time as UTC.
    pub fn from_system(t: SystemTime) -> DateTime {
        let secs = t
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        DateTime::from_unix(secs as i64)
    }

    /// Seconds since 1970 as UTC (negative counts as 1970).
    pub fn from_unix(secs: i64) -> DateTime {
        let secs = secs.max(0) as u64;
        let days = (secs / 86400) as i64;
        let rem = secs % 86400;
        // Civil-from-days (Howard Hinnant).
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u8;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
        let year = (yoe + era * 400 + i64::from(month <= 2)) as u16;
        DateTime {
            year,
            month,
            day,
            hour: (rem / 3600) as u8,
            minute: (rem / 60 % 60) as u8,
            second: (rem % 60) as u8,
        }
    }

    fn to_plist(self) -> plist::Value {
        let mut d = plist::Dictionary::new();
        for (k, v) in [
            ("Year", i64::from(self.year)),
            ("Month", i64::from(self.month)),
            ("Day", i64::from(self.day)),
            ("Hour", i64::from(self.hour)),
            ("Minute", i64::from(self.minute)),
            ("Second", i64::from(self.second)),
        ] {
            d.insert(k.into(), plist::Value::Integer(v.into()));
        }
        plist::Value::Dictionary(d)
    }
}

/// `CSourceInfo` (tag 0xB4C7), version 4, scanner fields only.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceInfo {
    pub approved: bool,
    /// 0 scanner, 1 camera.
    pub device_type: i16,
    /// FlexColor's eScannerModel. 5 for the 848 (**inferred**: `CScanner+100`, set from CalcModel).
    pub scanner_model: i16,
    pub dark_std_dev: f32,
    pub created: DateTime,
    pub scan_ppi: u16,
    pub frame: i16,
    pub flag: bool,
    pub application: String,
    pub scanner: String,
    pub approval_level: i16,
}

impl SourceInfo {
    /// A scan from an 848 by `scanner` (its serial), made by `application` (the program and its
    /// version, for example "Flexdrum 0.1.0"; FlexColor writes its own here).
    pub fn scanner_848(
        dpi: f64,
        frame: i16,
        dark_std_dev: f32,
        scanner: &str,
        application: &str,
    ) -> SourceInfo {
        SourceInfo::scanner_848_at(
            dpi,
            frame,
            dark_std_dev,
            scanner,
            application,
            DateTime::now(),
        )
    }

    /// As [`SourceInfo::scanner_848`], created at `created`.
    pub fn scanner_848_at(
        dpi: f64,
        frame: i16,
        dark_std_dev: f32,
        scanner: &str,
        application: &str,
        created: DateTime,
    ) -> SourceInfo {
        SourceInfo {
            approved: true,
            device_type: 0,
            scanner_model: 5,
            dark_std_dev,
            created,
            scan_ppi: dpi.round().clamp(0.0, 65535.0) as u16,
            frame,
            flag: false,
            application: application.into(),
            scanner: scanner.into(),
            approval_level: 0,
        }
    }

    /// `WriteWithOffset` payload: u32 body length, then the body (`CSourceInfo::WriteTo` 0x3d997e).
    pub fn encode(&self, o: ByteOrder) -> Vec<u8> {
        let mut b = vec![4u8, u8::from(self.approved)];
        b.extend(o.u16(self.device_type as u16));
        b.extend(o.u16(self.scanner_model as u16));
        b.extend(o.u32(self.dark_std_dev.to_bits()));
        // WithOffset CDateTime: u32 len, u8 version 1, i16 year, month, day, hour, min, sec, 0.
        let c = self.created;
        b.extend(o.u32(9));
        b.push(1);
        b.extend(o.u16(c.year));
        b.extend([c.month, c.day, c.hour, c.minute, c.second, 0]);
        b.extend(o.u16(self.scan_ppi));
        b.extend(o.u16(self.frame as u16));
        b.push(u8::from(self.flag));
        for s in [&self.application, &self.scanner] {
            b.extend(s.bytes().filter(|&c| c != 0).take(254));
            b.push(0);
        }
        b.extend(o.u16(self.approval_level as u16));
        let mut out = o.u32(b.len() as u32).to_vec();
        out.extend(b);
        out
    }

    pub fn decode(o: ByteOrder, b: &[u8]) -> Option<SourceInfo> {
        let body = b.get(4..4 + o.read_u32(b.get(..4)?) as usize)?;
        let mut r = Reader { o, b: body, at: 0 };
        let version = r.u8()?;
        let approved = r.u8()? != 0;
        let device_type = r.u16()? as i16;
        let scanner_model = r.u16()? as i16;
        let dark_std_dev = f32::from_bits(r.u32()?);
        let dt_len = r.u32()? as usize;
        let dt_end = r.at + dt_len;
        r.u8()?;
        let created = DateTime {
            year: r.u16()?,
            month: r.u8()?,
            day: r.u8()?,
            hour: r.u8()?,
            minute: r.u8()?,
            second: r.u8()?,
        };
        r.at = dt_end;
        if device_type == 1 {
            let n = r.u32()? as usize;
            r.at += n;
        }
        let mut s = SourceInfo {
            approved,
            device_type,
            scanner_model,
            dark_std_dev,
            created,
            scan_ppi: 0,
            frame: 0,
            flag: false,
            application: String::new(),
            scanner: String::new(),
            approval_level: if approved { 0 } else { 1 },
        };
        if version >= 2 {
            s.scan_ppi = r.u16()?;
            s.frame = r.u16()? as i16;
        }
        if version >= 3 {
            s.flag = r.u8()? != 0;
            s.application = r.cstr()?;
            s.scanner = r.cstr()?;
        }
        if version >= 4 {
            s.approval_level = r.u16()? as i16;
        }
        Some(s)
    }
}

struct Reader<'a> {
    o: ByteOrder,
    b: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let s = self.b.get(self.at..self.at + n)?;
        self.at += n;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        let o = self.o;
        Some(o.read_u16(self.take(2)?))
    }
    fn u32(&mut self) -> Option<u32> {
        let o = self.o;
        Some(o.read_u32(self.take(4)?))
    }
    fn cstr(&mut self) -> Option<String> {
        let rest = self.b.get(self.at..)?;
        let n = rest.iter().position(|&c| c == 0)?;
        self.at += n + 1;
        Some(String::from_utf8_lossy(&rest[..n]).into_owned())
    }
}

/// An empty Flexdrum metadata block for a scan at `dpi`, written by `software` (the program and
/// its version, for example "Flexdrum 0.1.0").
pub fn flexdrum_metadata(dpi: f64, software: &str) -> ScanMetadata {
    ScanMetadata {
        format_version: 1,
        encoding: ENCODING_SQRT16.into(),
        dpi,
        software: software.into(),
        scanner: None,
        serial: None,
        frame_name: None,
        take: None,
        field_width_cm: None,
        integration_time: None,
        dark_std_dev: None,
        white_target: None,
        extra: Default::default(),
    }
}

/// IPTC record 2:00 (version 4), what FlexColor inserts when there is no IPTC data.
fn default_iptc() -> Vec<u8> {
    vec![0x1C, 0x02, 0x00, 0x00, 0x02, 0x00, 0x04]
}

#[derive(Clone)]
pub struct ScanDocument {
    /// Linear 14-bit RGB as calibrated by the scanner layer: in memory, or left in the file the
    /// document was opened from ([`ScanPixels`]). Shared, so a document (settings, metadata)
    /// clones cheaply while edits and saves overlap.
    pub image: ScanPixels,
    pub dpi: f64,
    pub settings: SettingsList,
    pub source: SourceInfo,
    /// IPTC-NAA bytes; carried through unchanged.
    pub iptc: Vec<u8>,
}

/// The resolution of a stored scan: Flexdrum's metadata, else FlexColor's source info, else the
/// current setting's. 0 when none has it.
pub fn stored_dpi(settings: &SettingsList, source: Option<&SourceInfo>) -> f64 {
    settings
        .metadata
        .as_ref()
        .map(|m| m.dpi)
        .filter(|d| *d > 0.0)
        .or_else(|| {
            let ppi = source?.scan_ppi;
            (ppi > 0).then_some(f64::from(ppi))
        })
        .or_else(|| {
            let r = settings.current()?.description.as_ref()?.resolution?;
            Some(r as f64)
        })
        .unwrap_or(0.0)
}

/// Reads the settings list of a 3F from its IFD0: the XML tag, else FlexColor's own fallbacks
/// (the binary list, then the legacy tag). A file with none gives an empty list. `path` names
/// the setting of a legacy file. The app, the library and Quick Look all read settings here.
pub fn read_settings(o: ByteOrder, ifd0: &tiff::Ifd, path: &Path) -> Result<SettingsList> {
    Ok(match ifd0.get(tag::SETTINGS_XML) {
        Some(e) if e.bytes.len() >= 4 => {
            let n = o.read_u32(&e.bytes[..4]) as usize;
            let xml = e
                .bytes
                .get(4..4 + n)
                .ok_or_else(|| Error::Format("settings length past tag".into()))?;
            SettingsList::from_xml(xml)?
        }
        // FlexColor's own fallbacks (`ReadSettings` 0x3874c0): binary list, then legacy.
        _ => match (
            ifd0.get(tag::SETTINGS_BINARY),
            ifd0.get(tag::SETTINGS_LEGACY),
        ) {
            (Some(e), _) => SettingsList::from_binary(o, &e.bytes).unwrap_or_else(|err| {
                log::warn!("binary settings (tag 0xB4C5) not usable: {err}");
                SettingsList::default()
            }),
            (None, Some(e)) => {
                let name = path
                    .file_stem()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let created = std::fs::metadata(path)
                    .and_then(|m| m.created())
                    .ok()
                    .map(|t| DateTime::from_system(t).to_plist());
                SettingsList::from_legacy(o, &e.bytes, &name, created).unwrap_or_else(|err| {
                    log::warn!("legacy settings (tag 0xB4C0) not usable: {err}");
                    SettingsList::default()
                })
            }
            (None, None) => {
                log::warn!("no settings tag (0xC519, 0xB4C5 or 0xB4C0)");
                SettingsList::default()
            }
        },
    })
}

impl ScanDocument {
    /// A document whose Created and Modified dates are the source's creation time.
    pub fn new(
        image: Image,
        dpi: f64,
        setting: ImageSetting,
        metadata: ScanMetadata,
        source: SourceInfo,
    ) -> ScanDocument {
        let now = source.created;
        ScanDocument::new_at(image, dpi, setting, metadata, source, now)
    }

    /// As [`ScanDocument::new`], with Created and Modified set to `now`.
    pub fn new_at(
        image: Image,
        dpi: f64,
        setting: ImageSetting,
        metadata: ScanMetadata,
        source: SourceInfo,
        now: DateTime,
    ) -> ScanDocument {
        let mut settings = SettingsList {
            current_ix: 0,
            settings: vec![setting],
            metadata: Some(metadata),
            extra: Default::default(),
        };
        let now = now.to_plist();
        if let Some(s) = settings.current_mut() {
            s.extra
                .entry("Created".into())
                .or_insert_with(|| now.clone());
            s.extra.entry("Modified".into()).or_insert(now);
            s.flags.get_or_insert(0);
            s.info.get_or_insert_with(String::new);
        }
        ScanDocument {
            image: image.into(),
            dpi,
            settings,
            source,
            iptc: default_iptc(),
        }
    }

    pub fn current(&self) -> ImageSetting {
        self.settings
            .current()
            .cloned()
            .unwrap_or_else(|| ImageSetting::new("Default", ImageCorrection::positive()))
    }

    /// The scan's dark noise level: the file's own value when it has one, else the source's.
    pub fn dark_std_dev(&self) -> f32 {
        self.settings
            .metadata
            .as_ref()
            .and_then(|m| m.dark_std_dev)
            .map(|v| v as f32)
            .unwrap_or(self.source.dark_std_dev)
    }

    /// The size and resolution of the stored scan, which its crop is measured in.
    pub fn scan_size(&self) -> crate::crop::ScanSize {
        crate::crop::ScanSize::new(self.image.width(), self.image.height(), self.dpi)
    }

    /// The resolution of this scan resized from `full` to `resized` pixels along one side: the
    /// dpi a preview develops at and a resized export writes.
    pub fn dpi_resized(&self, full: usize, resized: usize) -> f64 {
        self.dpi * resized as f64 / full.max(1) as f64
    }

    /// Writes the document as a 3F file. `developer` renders the corrected preview (IFD1 and the
    /// thumbnail) from the scan downscaled to preview size; see [`PreviewDeveloper`]. Returns
    /// the file's hashes, made as it is written ([`tiff::write_hashed`]), so the file need not
    /// be read back to hash it.
    pub fn write_3f(
        &self,
        path: &Path,
        flavor: Flavor,
        opts: SaveOptions,
        developer: &dyn PreviewDeveloper,
    ) -> Result<FileHashes> {
        let o = ByteOrder::Big;
        let classic = flavor == Flavor::FlexColor;
        let image = self.image.load()?;
        let (w, h) = (image.width as u32, image.height as u32);
        let over_flexcolor = exceeds_flexcolor_limits(image.width, image.height);
        if classic && over_flexcolor {
            return Err(Error::Format(format!(
                "FlexColor cannot open 3F files over 2 GiB or with {FLEXCOLOR_MAX_LINES} lines or \
                 more; save the Flexdrum flavor instead"
            )));
        }
        if over_flexcolor {
            log::warn!(
                "{}: over FlexColor's 3F limits; only Flexdrum (and TIFF readers) can open it",
                path.display()
            );
        }

        // Settings plist. FlexColor flavor: only FlexColor's keys.
        let mut list = self.settings.clone();
        for s in &mut list.settings {
            // FlexColor takes a missing key for on, Flexdrum for off (issue 830).
            s.correction.apply_dust.get_or_insert(false);
        }
        if classic {
            list.metadata = None;
            for s in &mut list.settings {
                *s = settings::flexcolor_setting(s);
            }
        } else {
            let m = list.metadata.get_or_insert_with(|| {
                flexdrum_metadata(self.dpi, opts.software.as_deref().unwrap_or_default())
            });
            m.encoding = ENCODING_SQRT16.into();
            m.dpi = self.dpi;
        }
        let xml = list.to_xml()?;
        let mut settings_tag = o.u32(xml.len() as u32).to_vec();
        settings_tag.extend(&xml);
        // FlexColor reserves the next multiple of 400000 bytes so it can rewrite in place.
        settings_tag.resize((settings_tag.len() / 400_000 + 1) * 400_000, 0);
        // FlexColor writes the same list in binary too (`WriteSettings` 0x38435a), padded the
        // same way to a 200000-byte multiple.
        let binary_tag = if classic && opts.binary_settings {
            let mut b = list.to_binary(o)?;
            b.resize(settings::binary_tag_size(b.len()), 0);
            Some(b)
        } else {
            None
        };

        // Previews: corrected (current setting, classic engine for FlexColor) and uncorrected.
        let current = if classic {
            settings::flexcolor_setting(&self.current())
        } else {
            self.current()
        };
        let small = if classic {
            let (pw, ph) = flexcolor_preview_size(image.width, image.height);
            image.downscale_to(pw, ph)
        } else {
            image.downscale(PREVIEW_SIDE)
        };
        // The dust repair runs at the preview's own resolution, as FlexColor's preview scan does.
        let small_dpi = self.dpi_resized(image.width, small.width);
        let corrected = developer.develop_preview(&small, &current, self.dark_std_dev(), small_dpi);
        let thumb = corrected.downscale(THUMB_SIDE);
        let mut thumb_tag = Vec::with_capacity(6 + thumb.data.len());
        thumb_tag.extend(o.u16(3));
        thumb_tag.extend(o.u16(thumb.width as u16));
        thumb_tag.extend(o.u16(thumb.height as u16));
        thumb_tag.extend(thumb.data.iter().map(|v| (v >> 6) as u8));

        let mut photoshop = b"8BIM".to_vec();
        photoshop.extend(o.u16(0x0404));
        photoshop.extend([0, 0]);
        photoshop.extend(o.u32(self.iptc.len() as u32));
        photoshop.extend(&self.iptc);
        if photoshop.len() % 2 == 1 {
            photoshop.push(0);
        }
        let mut iptc_longs = self.iptc.clone();
        iptc_longs.resize(self.iptc.len().div_ceil(4) * 4, 0);

        let mut source = self.source.clone();
        source.scan_ppi = self.dpi.round().clamp(0.0, 65535.0) as u16;
        let mut ifd0 = vec![
            Entry::longs(o, tag::NEW_SUBFILE_TYPE, &[0]),
            Entry::bytes(tag::IPTC, ty::LONG, iptc_longs.clone()),
            Entry::bytes(tag::IPTC_KODAK, ty::LONG, iptc_longs),
            Entry::bytes(tag::PHOTOSHOP, ty::BYTE, photoshop),
            Entry::bytes(tag::SOURCE_INFO, ty::BYTE, source.encode(o)),
            Entry::bytes(tag::SETTINGS_XML, ty::BYTE, settings_tag),
            Entry::bytes(tag::THUMBNAIL, ty::BYTE, thumb_tag),
        ];
        if let Some(b) = binary_tag {
            ifd0.push(Entry::bytes(tag::SETTINGS_BINARY, ty::BYTE, b));
        }
        if classic {
            ifd0.extend(flexcolor_dimensions(o, w, h));
            ifd0.push(Entry::rational(o, tag::X_RESOLUTION, 1_179_648, 16_384));
            ifd0.push(Entry::rational(o, tag::Y_RESOLUTION, 1_179_648, 16_384));
            ifd0.push(Entry::shorts(o, tag::RESOLUTION_UNIT, &[1]));
        } else {
            ifd0.extend(resolution(o, self.dpi));
            if let Some(software) = &opts.software {
                ifd0.push(Entry::ascii(tag::SOFTWARE, software));
            }
        }

        let g2 = gamma2_lut();
        let encode: Box<dyn Fn(u16) -> u16> = if classic {
            Box::new(move |v| g2[usize::from(v.min(16383))] << 2)
        } else {
            let sqrt: Vec<u16> = (0..16384).map(encode_sqrt16).collect();
            Box::new(move |v| sqrt[usize::from(v.min(16383))])
        };
        let data = &image.data;
        let ifd0_pixels: tiff::PixelWriter = Box::new(move |w: &mut dyn Write| {
            // Large pieces, so that the file's two hashes can run side by side.
            let mut buf = Vec::with_capacity(data.len().min(SAVE_CHUNK) * 2);
            for chunk in data.chunks(SAVE_CHUNK) {
                buf.clear();
                buf.extend(chunk.iter().flat_map(|v| o.u16(encode(*v))));
                w.write_all(&buf)?;
            }
            Ok(())
        });

        let pw = corrected.width as u32;
        let ph = corrected.height as u32;
        let preview8: Vec<u8> = corrected.data.iter().map(|v| (v >> 6) as u8).collect();
        let g2b = gamma2_lut();
        let preview16: Vec<u8> = small
            .data
            .iter()
            .flat_map(|v| o.u16(to16(g2b[usize::from(v.min(&16383).to_owned())])))
            .collect();
        let preview_res = || {
            vec![
                Entry::rational(o, tag::X_RESOLUTION, 72, 1),
                Entry::rational(o, tag::Y_RESOLUTION, 72, 1),
                Entry::shorts(o, tag::RESOLUTION_UNIT, &[1]),
            ]
        };
        let mut ifd1_entries = preview_res();
        ifd1_entries.push(Entry::longs(o, tag::NEW_SUBFILE_TYPE, &[1]));
        // FlexColor writes NewSubfileType 0 explicitly on the uncorrected preview too (§5.3, §14).
        let mut ifd2_entries = preview_res();
        ifd2_entries.push(Entry::longs(o, tag::NEW_SUBFILE_TYPE, &[0]));
        if classic {
            ifd1_entries.extend(flexcolor_dimensions(o, pw, ph));
            ifd2_entries.extend(flexcolor_dimensions(o, pw, ph));
        }

        tiff::write_hashed(
            path,
            o,
            vec![
                IfdSpec {
                    width: w,
                    height: h,
                    bits: 16,
                    samples: 3,
                    photometric: 2,
                    entries: ifd0,
                    pixels: ifd0_pixels,
                    // One strip, as FlexColor writes, while FlexColor can open the file at all.
                    // Past its limits nothing is lost by switching to readable strips.
                    rows_per_strip: over_flexcolor.then(|| tiff::strip_rows(w, 3, 16)),
                    planar_config: !classic,
                    deflate: false,
                    children: Vec::new(),
                },
                IfdSpec {
                    width: pw,
                    height: ph,
                    bits: 8,
                    samples: 3,
                    photometric: 2,
                    entries: ifd1_entries,
                    pixels: Box::new(move |wr: &mut dyn Write| wr.write_all(&preview8)),
                    rows_per_strip: None,
                    planar_config: !classic,
                    deflate: false,
                    children: Vec::new(),
                },
                IfdSpec {
                    width: pw,
                    height: ph,
                    bits: 16,
                    samples: 3,
                    photometric: 2,
                    entries: ifd2_entries,
                    pixels: Box::new(move |wr: &mut dyn Write| wr.write_all(&preview16)),
                    rows_per_strip: None,
                    planar_config: !classic,
                    deflate: false,
                    children: Vec::new(),
                },
            ],
        )
    }

    /// Opens a 3F file written by FlexColor or by us.
    pub fn open(path: &Path) -> Result<ScanDocument> {
        ScanDocument::open_with(path, true)
    }

    /// Opens a 3F file's settings and metadata and leaves its pixels in the file, to be read
    /// when [`ScanPixels::load`] asks (a few tags instead of the whole scan).
    pub fn open_unloaded(path: &Path) -> Result<ScanDocument> {
        ScanDocument::open_with(path, false)
    }

    fn open_with(path: &Path, pixels: bool) -> Result<ScanDocument> {
        let t = tiff::TiffFile::open(path)?;
        let o = t.order;
        let ifd0 = t.ifds[0].clone();
        if ifd0.get(tag::THUMBNAIL).is_none()
            && ifd0.get(tag::THUMBNAIL_LEGACY).is_none()
            && ifd0.get(tag::SETTINGS_XML).is_none()
        {
            return Err(Error::Format(
                "not a 3F scan file (no FlexColor thumbnail or settings); if it is a 3F re-saved by \
                 another program, import it with an explicit pixel encoding"
                    .into(),
            ));
        }
        let (samples, bits) = (
            ifd0.uint(o, tag::SAMPLES_PER_PIXEL).unwrap_or(1),
            ifd0.uint(o, tag::BITS_PER_SAMPLE).unwrap_or(1),
        );
        if samples != 3 || bits != 16 {
            return Err(Error::Format(format!(
                "unsupported 3F image: {samples} samples, {bits} bits"
            )));
        }
        let mut settings = read_settings(o, &ifd0, path)?;
        if settings.settings.is_empty() {
            settings
                .settings
                .push(ImageSetting::new("Default", ImageCorrection::positive()));
        }
        let ours = settings
            .metadata
            .as_ref()
            .is_some_and(|m| m.encoding == ENCODING_SQRT16);
        let enc = if ours {
            PixelEncoding::Sqrt16
        } else {
            PixelEncoding::FlexColorGamma2
        };
        let image = if pixels {
            ScanPixels::read(path, enc)?
        } else {
            let dim = |t: u16| {
                ifd0.uint(o, t)
                    .map(|v| v as usize)
                    .ok_or_else(|| Error::Format(format!("missing tag {t:#06x}")))
            };
            ScanPixels::in_file(path, enc, dim(tag::IMAGE_WIDTH)?, dim(tag::IMAGE_LENGTH)?)?
        };
        let source = ifd0
            .get(tag::SOURCE_INFO)
            .and_then(|e| SourceInfo::decode(o, &e.bytes))
            .unwrap_or_else(|| SourceInfo::scanner_848(0.0, 0, 2.0, "", ""));
        let dpi = stored_dpi(&settings, Some(&source));
        let iptc = ifd0.get(tag::IPTC).map(|e| {
            let mut b = e.bytes.clone();
            while b.last() == Some(&0) {
                b.pop();
            }
            b
        });
        Ok(ScanDocument {
            image,
            dpi,
            settings,
            source,
            iptc: iptc.filter(|b| !b.is_empty()).unwrap_or_else(default_iptc),
        })
    }

    /// FlexColor's stored previews: (corrected 8-bit IFD1 widened to 14-bit, uncorrected IFD2 as
    /// linear 14-bit). Same size, so a render of the second can be compared with the first.
    pub fn read_previews(path: &Path) -> Result<(Image, Image)> {
        let mut t = tiff::TiffFile::open(path)?;
        if t.ifds.len() < 3 {
            return Err(Error::Format("file has no FlexColor preview IFDs".into()));
        }
        let c = t.read_pixels(1)?;
        if c.samples != 3 || c.bits != 8 {
            return Err(Error::Format("unexpected preview layout".into()));
        }
        Ok((
            Image {
                width: c.width,
                height: c.height,
                data: c.data.iter().map(|&v| v << 6).collect(),
            },
            linear_preview(&mut t)?,
        ))
    }

    /// The uncorrected preview of [`ScanDocument::read_previews`] alone: a small linear copy of the
    /// whole scan (about 1000 pixels long), read without the scan's own pixels.
    pub fn read_linear_preview(path: &Path) -> Result<Image> {
        linear_preview(&mut tiff::TiffFile::open(path)?)
    }

    /// Imports a plain 16-bit RGB TIFF whose pixels are scan data in a known encoding, e.g. a 3F
    /// re-saved by Photoshop (the 3F plugin keeps IFD0's samples but drops FlexColor's tags).
    /// `software` is the program importing it, as [`flexdrum_metadata`] takes it.
    pub fn import_tiff(
        path: &Path,
        enc: PixelEncoding,
        setting: ImageSetting,
        software: &str,
    ) -> Result<ScanDocument> {
        let image = ScanPixels::read(path, enc)?;
        let t = tiff::TiffFile::open(path)?;
        let o = t.order;
        let ifd = &t.ifds[0];
        let dpi = match ifd.uint(o, tag::RESOLUTION_UNIT).unwrap_or(2) {
            2 => ifd.rational(o, tag::X_RESOLUTION).unwrap_or(0.0),
            3 => ifd.rational(o, tag::X_RESOLUTION).unwrap_or(0.0) * 2.54,
            _ => 0.0,
        };
        let meta = ScanMetadata {
            format_version: 1,
            encoding: ENCODING_SQRT16.into(),
            dpi,
            software: software.into(),
            ..Default::default()
        };
        let mut doc = ScanDocument::new(
            Image::new(0, 0),
            dpi,
            setting,
            meta,
            SourceInfo::scanner_848(dpi, 0, 2.0, "", software),
        );
        doc.image = image;
        Ok(doc)
    }
}

/// ImageWidth and ImageLength typed as FlexColor's `Verify4Writing` types them: SHORT below 16384,
/// else LONG (docs/re/3f-format.md §4.1). `tiff::write` keeps caller entries over its own LONGs.
fn flexcolor_dimensions(o: ByteOrder, w: u32, h: u32) -> Vec<Entry> {
    [(tag::IMAGE_WIDTH, w), (tag::IMAGE_LENGTH, h)]
        .into_iter()
        .map(|(t, v)| match u16::try_from(v) {
            Ok(s) if s < 16384 => Entry::shorts(o, t, &[s]),
            _ => Entry::longs(o, t, &[v]),
        })
        .collect()
}

/// XResolution, YResolution and ResolutionUnit (inch) for `dpi`, as Flexdrum writes them.
pub fn resolution(o: ByteOrder, dpi: f64) -> Vec<Entry> {
    let (n, d) = ((dpi * 1000.0).round().max(1.0) as u32, 1000);
    vec![
        Entry::rational(o, tag::X_RESOLUTION, n, d),
        Entry::rational(o, tag::Y_RESOLUTION, n, d),
        Entry::shorts(o, tag::RESOLUTION_UNIT, &[2]),
    ]
}

#[cfg(test)]
mod tests {
    const TEST_SOFTWARE: &str = "fff-format test";

    #[test]
    fn documents_are_created_at_the_time_given() {
        let t = DateTime::from_unix(1_796_600_000);
        assert_eq!(
            (t.year, t.month, t.day, t.hour, t.minute, t.second),
            (2026, 12, 6, 23, 33, 20)
        );
        let source = SourceInfo::scanner_848_at(1600.0, 3, 2.0, "SIM", TEST_SOFTWARE, t);
        assert_eq!(source.created, t);
        let doc = ScanDocument::new(
            Image::new(2, 2),
            1600.0,
            ImageSetting::new("Default", ImageCorrection::positive()),
            ScanMetadata::default(),
            source,
        );
        assert_eq!(doc.source.created, t);
        assert_eq!(
            doc.settings.current().unwrap().extra["Created"],
            t.to_plist()
        );
    }

    use super::*;

    /// Settings key of Flexdrum's engine choice, as the app writes it.
    const ENGINE_KEY: &str = "FlexdrumEngine";

    fn save(d: &ScanDocument, p: &Path, flavor: Flavor) {
        d.write_3f(p, flavor, SaveOptions::default(), &Uncorrected)
            .unwrap();
    }

    fn doc() -> ScanDocument {
        let mut img = Image::new(40, 30);
        for (i, v) in img.data.iter_mut().enumerate() {
            *v = ((i * 37) % 16384) as u16;
        }
        let meta = ScanMetadata {
            format_version: 1,
            encoding: ENCODING_SQRT16.into(),
            dpi: 3200.0,
            software: TEST_SOFTWARE.into(),
            scanner: Some("Flextight 848".into()),
            serial: None,
            frame_name: Some("60x60".into()),
            take: Some(1),
            field_width_cm: Some(6.344),
            integration_time: None,
            dark_std_dev: Some(2.0),
            white_target: Some(17406.0),
            extra: Default::default(),
        };
        ScanDocument::new(
            img,
            3200.0,
            ImageSetting::new("Scan", ImageCorrection::positive()),
            meta,
            SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM", TEST_SOFTWARE),
        )
    }

    /// FlexColor turns dust removal on when the key is not there (issue 830).
    #[test]
    fn a_file_always_says_whether_dust_removal_is_on() {
        let dir = std::env::temp_dir().join(format!("fff-dust-key-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for flavor in [Flavor::Flexdrum, Flavor::FlexColor] {
            for (set, want) in [(None, false), (Some(true), true)] {
                let mut d = doc();
                d.settings.current_mut().unwrap().correction.apply_dust = set;
                let p = dir.join("a.fff");
                save(&d, &p, flavor);
                let back = ScanDocument::open(&p).unwrap().current();
                assert_eq!(back.correction.apply_dust, Some(want), "{flavor:?}");
            }
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn sqrt16_is_lossless() {
        for v in 0..16384u16 {
            assert_eq!(decode_sqrt16(encode_sqrt16(v)), v);
        }
    }

    /// Every sample, also one above 14 bits, is saved as [`encode_sqrt16`] gives it, on both
    /// sides of a chunk's end, and the hashes made on the way are the file's.
    #[test]
    fn a_save_encodes_every_sample_and_hashes_the_file() {
        let path = std::env::temp_dir().join(format!("fff-encode-{}.fff", std::process::id()));
        let mut d = doc();
        let mut img = Image::new(1500, SAVE_CHUNK / 4500 + 40);
        assert!(img.data.len() > SAVE_CHUNK);
        for (i, v) in img.data.iter_mut().enumerate() {
            *v = (i % 16400) as u16;
        }
        d.image = img.clone().into();
        let hashes = d
            .write_3f(
                &path,
                Flavor::Flexdrum,
                SaveOptions::default(),
                &Uncorrected,
            )
            .unwrap();
        let mut t = tiff::TiffFile::open(&path).unwrap();
        let saved = t.read_pixels(0).unwrap().data;
        assert_eq!(saved.len(), img.data.len());
        assert!(
            saved
                .iter()
                .zip(&img.data)
                .all(|(s, v)| *s == encode_sqrt16(*v))
        );
        let (o, ifd) = (t.order, &t.ifds[0]);
        let offs = ifd.u64s(o, tag::STRIP_OFFSETS).unwrap();
        let lens = ifd.u64s(o, tag::STRIP_BYTE_COUNTS).unwrap();
        let mut h = crate::hash::FileHasher::new(Some(offs.into_iter().zip(lens).collect()));
        for piece in std::fs::read(&path).unwrap().chunks(1000) {
            h.update(piece);
        }
        assert_eq!(hashes, h.finish());
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn source_info_round_trip() {
        let s = SourceInfo::scanner_848(3200.0, 3, 1.5, "SIM0000848", TEST_SOFTWARE);
        for o in [ByteOrder::Big, ByteOrder::Little] {
            assert_eq!(SourceInfo::decode(o, &s.encode(o)), Some(s.clone()));
        }
    }

    #[test]
    fn reads_settings_saved_before_the_rename() {
        let mut list = doc().settings.clone();
        list.metadata = Some(ScanMetadata {
            format_version: 1,
            encoding: ENCODING_SQRT16.into(),
            dpi: 3200.0,
            software: "FlexColor Rebuild 0.1.0".into(),
            scanner: None,
            serial: None,
            frame_name: None,
            take: None,
            field_width_cm: None,
            integration_time: None,
            dark_std_dev: None,
            white_target: None,
            extra: Default::default(),
        });
        list.settings[0]
            .extra
            .insert(ENGINE_KEY.into(), plist::Value::String("x".into()));
        let xml = String::from_utf8(list.to_xml().unwrap()).unwrap();
        let old = xml.replace("<key>Flexdrum", "<key>FlexRebuild");
        assert!(old.contains("FlexRebuildEngine"));
        let back = SettingsList::from_xml(old.as_bytes()).unwrap();
        assert_eq!(back.metadata.unwrap().dpi, 3200.0);
        assert!(back.settings[0].extra.contains_key(ENGINE_KEY));
    }

    #[test]
    fn saved_pixels_unload_and_read_back_exactly_and_others_stay() {
        let dir = std::env::temp_dir().join(format!("fc-unload-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut d = doc();
        let pixels = d.image.load().unwrap();
        // Never written: nothing holds them, so they stay.
        assert!(!d.image.reloadable() && !d.image.unload());
        // Written in FlexColor's flavor (rounded): still the only exact copy.
        let fc = dir.join("fc.fff");
        save(&d, &fc, Flavor::FlexColor);
        d.image.written(&fc, Flavor::FlexColor).unwrap();
        assert!(!d.image.unload());
        // Written in Flexdrum's: unloads, and reads back identical.
        let p = dir.join("a.fff");
        save(&d, &p, Flavor::Flexdrum);
        d.image.written(&p, Flavor::Flexdrum).unwrap();
        assert!(d.image.unload());
        assert!(d.image.resident().is_none());
        let back = d.image.load().unwrap();
        assert_eq!(*back, *pixels);
        d.image.keep(back);
        // The file changed on disk: the pixels stay, and once gone would not be read.
        std::fs::OpenOptions::new()
            .append(true)
            .open(&p)
            .unwrap()
            .write_all(b"more")
            .unwrap();
        assert!(!d.image.unload());
        assert!(d.image.resident().is_some());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn flexdrum_flavor_round_trips_exactly() {
        let dir = std::env::temp_dir().join(format!("fc-doc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = doc();
        let p = dir.join("a.fff");
        save(&d, &p, Flavor::Flexdrum);
        let back = ScanDocument::open(&p).unwrap();
        assert_eq!(back.image.load().unwrap(), d.image.load().unwrap());
        assert_eq!(back.dpi, 3200.0);
        // Opened without its pixels, the same document reads them back exactly when asked.
        let lazy = ScanDocument::open_unloaded(&p).unwrap();
        assert!(lazy.image.resident().is_none());
        assert_eq!(
            (lazy.image.width(), lazy.image.height(), lazy.dpi),
            (40, 30, 3200.0)
        );
        assert_eq!(lazy.current(), back.current());
        assert_eq!(lazy.image.load().unwrap(), d.image.load().unwrap());
        // A file changed since it was opened is not read.
        std::fs::OpenOptions::new()
            .append(true)
            .open(&p)
            .unwrap()
            .write_all(b"more")
            .unwrap();
        assert!(matches!(lazy.image.load(), Err(Error::Changed(_))));
        assert!(
            back.image.resident().is_some(),
            "an open document keeps its pixels"
        );
        // Exact, but for the dust key that a file always has.
        let mut want = d.settings.current().unwrap().correction.clone();
        want.apply_dust = Some(false);
        assert_eq!(back.settings.current().unwrap().correction, want);
        assert_eq!(back.source.scan_ppi, 3200);

        // The FlexColor flavor stores FlexColor's own encoding: 14-bit gamma 2.0, low bits zero.
        let q = dir.join("b.fff");
        save(&d, &q, Flavor::FlexColor);
        let mut t = tiff::TiffFile::open(&q).unwrap();
        assert_eq!(t.order, ByteOrder::Big);
        assert_eq!(t.ifds.len(), 3);
        let px = t.read_pixels(0).unwrap();
        assert!(px.data.iter().all(|v| v & 3 == 0));
        let xml = &t.ifds[0].get(tag::SETTINGS_XML).unwrap().bytes;
        assert_eq!(xml.len() % 400_000, 0);
        assert!(!String::from_utf8_lossy(xml).contains("Flexdrum"));
        let reopened = ScanDocument::open(&q).unwrap();
        for (a, b) in reopened
            .image
            .load()
            .unwrap()
            .data
            .iter()
            .zip(&d.image.load().unwrap().data)
        {
            // gamma-2 14-bit loses precision in the highlights only.
            let tol = (f64::from(*b).sqrt() * 0.03).max(1.5) as i32 + 2;
            assert!((*a as i32 - *b as i32).abs() <= tol, "{a} vs {b}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn strict_tag_sets_follow_flexcolor() {
        let dir = std::env::temp_dir().join(format!("fc-tags-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = doc();
        for (flavor, name, planar) in [
            (Flavor::FlexColor, "s.fff", false),
            (Flavor::Flexdrum, "f.fff", true),
        ] {
            let p = dir.join(name);
            save(&d, &p, flavor);
            let t = tiff::TiffFile::open(&p).unwrap();
            assert_eq!(t.ifds.len(), 3);
            for (i, ifd) in t.ifds.iter().enumerate() {
                assert_eq!(
                    ifd.get(tag::PLANAR_CONFIG).is_some(),
                    planar,
                    "{name} IFD{i}"
                );
                let want = u32::from(i == 1);
                assert_eq!(
                    ifd.uint(t.order, tag::NEW_SUBFILE_TYPE),
                    Some(want),
                    "{name} IFD{i}"
                );
            }
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn opens_files_with_only_binary_settings() {
        let dir = std::env::temp_dir().join(format!("fc-binset-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("old.fff");
        let o = ByteOrder::Big;
        let data: Vec<u8> = (0..4 * 3 * 3u16).flat_map(|v| o.u16(v << 2)).collect();
        let entries = vec![
            Entry::bytes(tag::THUMBNAIL, ty::BYTE, vec![0, 3, 0, 0, 0, 0]),
            Entry::bytes(
                tag::SETTINGS_BINARY,
                ty::BYTE,
                crate::settings::tests::binary_fixture(),
            ),
        ];
        tiff::write(
            &p,
            o,
            vec![IfdSpec {
                width: 4,
                height: 3,
                bits: 16,
                samples: 3,
                photometric: 2,
                entries,
                pixels: Box::new(move |w| w.write_all(&data)),
                rows_per_strip: None,
                planar_config: false,
                deflate: false,
                children: Vec::new(),
            }],
        )
        .unwrap();
        let doc = ScanDocument::open(&p).unwrap();
        assert_eq!(doc.settings.settings.len(), 2);
        let cur = doc.current();
        assert_eq!(cur.name.as_deref(), Some("Second"));
        assert_eq!(cur.correction.film_type, Some(1));
        assert_eq!(doc.dpi, 3200.0);

        // A damaged binary block falls back to a default setting instead of failing the open.
        let q = dir.join("bad.fff");
        let mut bad = crate::settings::tests::binary_fixture();
        bad.truncate(30);
        let data: Vec<u8> = (0..4 * 3 * 3u16).flat_map(|v| o.u16(v << 2)).collect();
        tiff::write(
            &q,
            o,
            vec![IfdSpec {
                width: 4,
                height: 3,
                bits: 16,
                samples: 3,
                photometric: 2,
                entries: vec![
                    Entry::bytes(tag::THUMBNAIL, ty::BYTE, vec![0, 3, 0, 0, 0, 0]),
                    Entry::bytes(tag::SETTINGS_BINARY, ty::BYTE, bad),
                ],
                pixels: Box::new(move |w| w.write_all(&data)),
                rows_per_strip: None,
                planar_config: false,
                deflate: false,
                children: Vec::new(),
            }],
        )
        .unwrap();
        assert_eq!(ScanDocument::open(&q).unwrap().settings.settings.len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }
}
