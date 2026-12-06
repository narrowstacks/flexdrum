//! A scan document: linear scanner data plus a list of non-destructive settings, stored as a
//! 3F file (docs/re/3f-format.md). Also plain TIFF exports.
//!
//! Two save flavors:
//! * `Flavor::FlexColor` writes what FlexColor 4.8 itself writes: IFD0 holds the gamma-2.0 14-bit
//!   values shifted left by 2, only FlexColor's own settings keys, and FlexColor's resolution tags.
//!   For opening in FlexColor on older machines.
//! * `Flavor::Flexdrum` uses the same layout (FlexColor still opens it) but stores IFD0 as
//!   `sqrt` encoded 16-bit, which inverts exactly to the linear 14-bit scan, and adds our metadata.
//!   Past FlexColor's limits (2 GiB, 65501 lines) it switches to strips of about 1 MB, and past
//!   4 GiB to BigTIFF; FlexColor could not open those files anyway.

use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::develop;
use crate::icc::ColorOptions;
use crate::image::{Image, gamma2_lut, gamma2_to_linear, to16};
use crate::metadata::ExportMeta;
use crate::provenance::Provenance;
use crate::settings::{self, ImageCorrection, ImageSetting, ScanMetadata, SettingsList};
use crate::tiff::{self, ByteOrder, Entry, IfdSpec, tag, ty};
use crate::{Error, Result};

pub const SOFTWARE: &str = concat!("Flexdrum ", env!("CARGO_PKG_VERSION"));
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

/// Choices for `ScanDocument::save_with` beyond the flavor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SaveOptions {
    /// Maximum compatibility: the strict flavor also writes the binary settings tag 0xB4C5 that
    /// FlexColor writes next to the XML tag, for FlexColor versions older than 4.x that only read
    /// the binary form (docs/re/3f-format.md §7.3). FlexColor 4.8 reads the XML tag first, so this
    /// is off by default. Ignored for the Flexdrum flavor.
    pub binary_settings: bool,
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
    /// Current UTC time.
    pub fn now() -> DateTime {
        DateTime::from_system(SystemTime::now())
    }

    /// A system time as UTC.
    pub fn from_system(t: SystemTime) -> DateTime {
        let secs = t
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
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
    pub fn scanner_848(dpi: f64, frame: i16, dark_std_dev: f32, scanner: &str) -> SourceInfo {
        SourceInfo {
            approved: true,
            device_type: 0,
            scanner_model: 5,
            dark_std_dev,
            created: DateTime::now(),
            scan_ppi: dpi.round().clamp(0.0, 65535.0) as u16,
            frame,
            flag: false,
            application: SOFTWARE.into(),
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

/// An empty Flexdrum metadata block for a scan at `dpi`.
pub fn flexdrum_metadata(dpi: f64) -> ScanMetadata {
    ScanMetadata {
        format_version: 1,
        encoding: ENCODING_SQRT16.into(),
        dpi,
        software: SOFTWARE.into(),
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

/// A small positive scan for tests in other modules.
#[cfg(test)]
pub(crate) fn test_document() -> ScanDocument {
    let mut img = Image::new(40, 30);
    for (i, v) in img.data.iter_mut().enumerate() {
        *v = ((i * 37) % 16384) as u16;
    }
    let meta = ScanMetadata {
        scanner: Some("Flextight 848".into()),
        dark_std_dev: Some(2.0),
        ..flexdrum_metadata(3200.0)
    };
    ScanDocument::new(
        img,
        3200.0,
        ImageSetting::new("Scan", ImageCorrection::positive()),
        meta,
        SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM"),
    )
}

/// IPTC record 2:00 (version 4), what FlexColor inserts when there is no IPTC data.
fn default_iptc() -> Vec<u8> {
    vec![0x1C, 0x02, 0x00, 0x00, 0x02, 0x00, 0x04]
}

#[derive(Clone)]
pub struct ScanDocument {
    /// Linear 14-bit RGB as calibrated by the scanner layer.
    /// Shared so a document (settings, metadata) clones cheaply while edits and saves overlap.
    pub image: std::sync::Arc<Image>,
    pub dpi: f64,
    pub settings: SettingsList,
    pub source: SourceInfo,
    /// IPTC-NAA bytes; carried through unchanged.
    pub iptc: Vec<u8>,
}

impl ScanDocument {
    pub fn new(
        image: Image,
        dpi: f64,
        setting: ImageSetting,
        metadata: ScanMetadata,
        source: SourceInfo,
    ) -> ScanDocument {
        let mut settings = SettingsList {
            current_ix: 0,
            settings: vec![setting],
            metadata: Some(metadata),
            extra: Default::default(),
        };
        let now = DateTime::now().to_plist();
        if let Some(s) = settings.current_mut() {
            s.extra
                .entry("Created".into())
                .or_insert_with(|| now.clone());
            s.extra.entry("Modified".into()).or_insert(now);
            s.flags.get_or_insert(0);
            s.info.get_or_insert_with(String::new);
        }
        ScanDocument {
            image: std::sync::Arc::new(image),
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

    /// Full-resolution render of the current setting, oriented.
    pub fn render(&self) -> (Image, bool) {
        let d = develop::develop(
            &self.image,
            &self.current(),
            self.dark_std_dev(),
            self.dpi,
            true,
        );
        (d.image, d.gray)
    }

    pub fn save(&self, path: &Path, flavor: Flavor) -> Result<()> {
        self.save_with(path, flavor, SaveOptions::default())
    }

    pub fn save_with(&self, path: &Path, flavor: Flavor, opts: SaveOptions) -> Result<()> {
        let o = ByteOrder::Big;
        let classic = flavor == Flavor::FlexColor;
        let (w, h) = (self.image.width as u32, self.image.height as u32);
        let over_flexcolor = exceeds_flexcolor_limits(self.image.width, self.image.height);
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
        if classic {
            list.metadata = None;
            for s in &mut list.settings {
                *s = develop::flexcolor_setting(s);
            }
        } else {
            let m = list
                .metadata
                .get_or_insert_with(|| flexdrum_metadata(self.dpi));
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
            develop::flexcolor_setting(&self.current())
        } else {
            self.current()
        };
        let small = if classic {
            let (pw, ph) = flexcolor_preview_size(self.image.width, self.image.height);
            self.image.downscale_to(pw, ph)
        } else {
            self.image.downscale(PREVIEW_SIDE)
        };
        // The dust repair runs at the preview's own resolution, as FlexColor's preview scan does.
        let small_dpi = self.dpi * small.width as f64 / self.image.width.max(1) as f64;
        let corrected =
            develop::develop(&small, &current, self.dark_std_dev(), small_dpi, false).image;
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
            ifd0.push(Entry::ascii(tag::SOFTWARE, SOFTWARE));
        }

        let g2 = gamma2_lut();
        let encode: Box<dyn Fn(u16) -> u16> = if classic {
            Box::new(move |v| g2[usize::from(v.min(16383))] << 2)
        } else {
            Box::new(encode_sqrt16)
        };
        let data = &self.image.data;
        let ifd0_pixels: tiff::PixelWriter = Box::new(move |w: &mut dyn Write| {
            let mut buf = Vec::with_capacity(1 << 16);
            for chunk in data.chunks(1 << 15) {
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

        tiff::write(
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
        )?;
        Ok(())
    }

    /// Opens a 3F file written by FlexColor or by us.
    pub fn open(path: &Path) -> Result<ScanDocument> {
        let mut t = tiff::TiffFile::open(path)?;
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
        let px = t.read_pixels(0)?;
        if px.samples != 3 || px.bits != 16 {
            return Err(Error::Format(format!(
                "unsupported 3F image: {} samples, {} bits",
                px.samples, px.bits
            )));
        }
        let mut settings = match ifd0.get(tag::SETTINGS_XML) {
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
        };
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
        let mut data = px.data;
        for v in &mut data {
            *v = enc.to_linear(*v);
        }
        let source = ifd0
            .get(tag::SOURCE_INFO)
            .and_then(|e| SourceInfo::decode(o, &e.bytes))
            .unwrap_or_else(|| SourceInfo::scanner_848(0.0, 0, 2.0, ""));
        let dpi = settings
            .metadata
            .as_ref()
            .map(|m| m.dpi)
            .filter(|d| *d > 0.0)
            .or_else(|| (source.scan_ppi > 0).then_some(f64::from(source.scan_ppi)))
            .or_else(|| {
                settings
                    .current()
                    .and_then(|s| s.description.as_ref()?.resolution)
                    .map(|r| r as f64)
            })
            .unwrap_or(0.0);
        let iptc = ifd0.get(tag::IPTC).map(|e| {
            let mut b = e.bytes.clone();
            while b.last() == Some(&0) {
                b.pop();
            }
            b
        });
        Ok(ScanDocument {
            image: std::sync::Arc::new(Image {
                width: px.width,
                height: px.height,
                data,
            }),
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
        let u = t.read_pixels(2)?;
        if c.samples != 3 || u.samples != 3 || c.bits != 8 || u.bits != 16 {
            return Err(Error::Format("unexpected preview layout".into()));
        }
        // IFD2 holds v*4 + (v >> 12) of the gamma-2 14-bit values (no SMinSampleValue tag).
        let shifted = t.ifds[2].get(0x0154).is_none();
        let lin = u
            .data
            .iter()
            .map(|&v| gamma2_to_linear(if shifted { v >> 2 } else { v >> 2 }))
            .collect();
        Ok((
            Image {
                width: c.width,
                height: c.height,
                data: c.data.iter().map(|&v| v << 6).collect(),
            },
            Image {
                width: u.width,
                height: u.height,
                data: lin,
            },
        ))
    }

    /// Imports a plain 16-bit RGB TIFF whose pixels are scan data in a known encoding, e.g. a 3F
    /// re-saved by Photoshop (the 3F plugin keeps IFD0's samples but drops FlexColor's tags).
    pub fn import_tiff(
        path: &Path,
        enc: PixelEncoding,
        setting: ImageSetting,
    ) -> Result<ScanDocument> {
        let mut t = tiff::TiffFile::open(path)?;
        let o = t.order;
        let px = t.read_pixels(0)?;
        if px.samples != 3 || px.bits != 16 {
            return Err(Error::Format(format!(
                "need 16-bit RGB, got {} samples of {} bits",
                px.samples, px.bits
            )));
        }
        let ifd = &t.ifds[0];
        let dpi = match ifd.uint(o, tag::RESOLUTION_UNIT).unwrap_or(2) {
            2 => ifd.rational(o, tag::X_RESOLUTION).unwrap_or(0.0),
            3 => ifd.rational(o, tag::X_RESOLUTION).unwrap_or(0.0) * 2.54,
            _ => 0.0,
        };
        let mut data = px.data;
        for v in &mut data {
            *v = enc.to_linear(*v);
        }
        let image = Image {
            width: px.width,
            height: px.height,
            data,
        };
        let meta = ScanMetadata {
            format_version: 1,
            encoding: ENCODING_SQRT16.into(),
            dpi,
            software: SOFTWARE.into(),
            ..Default::default()
        };
        Ok(ScanDocument::new(
            image,
            dpi,
            setting,
            meta,
            SourceInfo::scanner_848(dpi, 0, 2.0, ""),
        ))
    }

    /// Linear 16-bit RGB TIFF (scene-referred scanner data, no correction), oriented. Written in
    /// bands, like [`ScanDocument::export_tiff_with`].
    pub fn export_linear_tiff(&self, path: &Path) -> Result<()> {
        let setting = self.current();
        let json = self.provenance_json();
        let plain = PlainTiff {
            dpi: self.dpi,
            enc16: to16,
            description: json.as_deref(),
            icc: None,
            opts: ExportOptions {
                color: None,
                ..ExportOptions::default()
            },
            meta: None,
        };
        let size = develop::oriented_size(self.image.width, self.image.height, &setting);
        let image = &self.image;
        let bands = Box::new(move |sink: &mut develop::BandSink<'_>| {
            develop::orient_bands(image, &setting, sink)
        });
        write_plain_with(path, size, false, 16, &plain, bands)
    }

    /// Linear DNG for raw editors (`dng` module docs): the scan, or a negative's linear positive.
    pub fn export_dng(
        &self,
        path: &Path,
        opts: &crate::dng::DngOptions,
    ) -> Result<crate::dng::DngReport> {
        crate::dng::export(self, path, opts)
    }

    /// The current setting rendered to an 8- or 16-bit TIFF (gray modes write one channel) with
    /// Flexdrum's default export options.
    pub fn export_tiff(&self, path: &Path, bits: u16) -> Result<()> {
        self.export_tiff_with(path, bits, &ExportOptions::default())
    }

    /// [`ScanDocument::export_tiff`] with explicit options. Renders and writes in bands of rows,
    /// so memory stays near the scan itself plus one band (plus one output-size image when the
    /// setting turns the image a quarter turn); the pixels equal [`ScanDocument::render`]'s.
    pub fn export_tiff_with(&self, path: &Path, bits: u16, opts: &ExportOptions) -> Result<()> {
        let meta = ExportMeta::of(self, false);
        self.export_tiff_meta(path, bits, opts, meta.as_ref())
    }

    /// [`ScanDocument::export_tiff_with`] with the roll metadata to write (or none).
    pub(crate) fn export_tiff_meta(
        &self,
        path: &Path,
        bits: u16,
        opts: &ExportOptions,
        meta: Option<&ExportMeta>,
    ) -> Result<()> {
        let setting = self.current();
        let gray = develop::is_gray(&setting);
        let json = self.provenance_json();
        let conversion = opts
            .color
            .as_ref()
            .map(|c| c.conversion(develop::color_source(&setting), gray))
            .transpose()?;
        let plain = PlainTiff {
            dpi: self.dpi,
            enc16: flexcolor16,
            description: json.as_deref(),
            icc: conversion.as_ref().map(|c| c.icc()),
            opts: opts.clone(),
            meta,
        };
        let size = develop::oriented_size(self.image.width, self.image.height, &setting);
        let (image, dark, dpi) = (&self.image, self.dark_std_dev(), self.dpi);
        let convert = conversion.clone();
        let bands = Box::new(move |sink: &mut develop::BandSink<'_>| match &convert {
            Some(c) if !c.is_identity() => {
                develop::develop_bands(image, &setting, dark, dpi, &mut |b| {
                    let mut b = b.clone();
                    c.apply(&mut b);
                    sink(&b)
                })
            }
            _ => develop::develop_bands(image, &setting, dark, dpi, sink),
        });
        write_plain_with(path, size, gray, bits, &plain, bands)
    }

    /// The scan's provenance block, when it has one (Flexdrum flavor scans do).
    pub fn provenance(&self) -> Option<Provenance> {
        Provenance::of(self.settings.metadata.as_ref()?)
    }

    /// Provenance as JSON for export descriptions (without the serial).
    pub(crate) fn provenance_json(&self) -> Option<String> {
        self.provenance().map(|p| p.export_json())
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

fn resolution(o: ByteOrder, dpi: f64) -> Vec<Entry> {
    let (n, d) = ((dpi * 1000.0).round().max(1.0) as u32, 1000);
    vec![
        Entry::rational(o, tag::X_RESOLUTION, n, d),
        Entry::rational(o, tag::Y_RESOLUTION, n, d),
        Entry::shorts(o, tag::RESOLUTION_UNIT, &[2]),
    ]
}

/// How a 14-bit sample becomes an 8-bit one in TIFF exports.
///
/// FlexColor truncates (`v >> 6`, docs/re/image-pipeline.md section I.6), which darkens every
/// channel by half a code on average. Flexdrum exports round by default. `Dither` adds an 8x8
/// Bayer threshold (0..63, one step is 64 levels of 14 bits) before the shift: the mean is exact
/// (the expected result of `(v + t) >> 6` over the matrix is `v / 64`), and smooth gradients get a
/// fixed, fine pattern instead of bands. It is ordered, not random, so exports are reproducible.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rounding8 {
    /// `v >> 6`, as FlexColor does. For strict FlexColor parity only.
    Truncate,
    /// Nearest code.
    #[default]
    Round,
    /// Ordered (Bayer 8x8) dither.
    Dither,
}

/// 8x8 Bayer matrix, values 0..63.
const BAYER8: [[u8; 8]; 8] = [
    [0, 32, 8, 40, 2, 34, 10, 42],
    [48, 16, 56, 24, 50, 18, 58, 26],
    [12, 44, 4, 36, 14, 46, 6, 38],
    [60, 28, 52, 20, 62, 30, 54, 22],
    [3, 35, 11, 43, 1, 33, 9, 41],
    [51, 19, 59, 27, 49, 17, 57, 25],
    [15, 47, 7, 39, 13, 45, 5, 37],
    [63, 31, 55, 23, 61, 29, 53, 21],
];

impl Rounding8 {
    /// The 8-bit code of a 14-bit sample at pixel (x, y).
    pub fn to8(self, v: u16, x: usize, y: usize) -> u8 {
        let v = u32::from(v.min(16383));
        let add = match self {
            Rounding8::Truncate => 0,
            Rounding8::Round => 32,
            Rounding8::Dither => u32::from(BAYER8[y & 7][x & 7]),
        };
        ((v + add) >> 6).min(255) as u8
    }
}

/// What a plain TIFF export does. 3F files are not affected by any of it (FlexColor never puts
/// a profile in a 3F's IFD0, and neither does Flexdrum).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportOptions {
    pub rounding: Rounding8,
    /// Deflate with the horizontal predictor (lossless). Off writes plain strips.
    pub compress: bool,
    /// Conversion to an output space and the embedded ICC profile; `None` writes the developed
    /// pixels with no profile at all.
    pub color: Option<ColorOptions>,
}

impl Default for ExportOptions {
    /// Flexdrum exports.
    fn default() -> Self {
        ExportOptions {
            rounding: Rounding8::Round,
            compress: true,
            color: Some(ColorOptions::default()),
        }
    }
}

impl ExportOptions {
    /// Bit-for-bit what FlexColor's output handlers write with ColorSync off: truncated,
    /// uncompressed, unconverted, tagged with the source profile.
    pub fn flexcolor() -> Self {
        ExportOptions {
            rounding: Rounding8::Truncate,
            compress: false,
            color: Some(ColorOptions::unconverted()),
        }
    }
}

/// FlexColor's 16-bit output samples: 14-bit `v << 2` for both RGB 16 and Gray 16
/// (`CRGB16LineHandler`, `CGray16LineHandler`, docs/re/image-pipeline.md §I.6). The top code is
/// 65532, not 65535.
pub fn flexcolor16(v: u16) -> u16 {
    v.min(16383) << 2
}

/// Plain little-endian TIFF from a 14-bit image, 16-bit samples encoded like FlexColor's output.
/// 8-bit samples truncate like FlexColor's, so this stays valid for parity comparisons.
pub fn write_plain(path: &Path, img: &Image, gray: bool, bits: u16, dpi: f64) -> Result<()> {
    let plain = PlainTiff {
        dpi,
        enc16: flexcolor16,
        description: None,
        icc: None,
        meta: None,
        opts: ExportOptions {
            color: None,
            ..ExportOptions::flexcolor()
        },
    };
    let bands = Box::new(move |sink: &mut develop::BandSink<'_>| sink(img));
    write_plain_with(path, (img.width, img.height), gray, bits, &plain, bands)
}

/// Hands an image to a [`develop::BandSink`] in bands of rows from the top.
pub(crate) type Bands<'a> = Box<dyn FnMut(&mut develop::BandSink<'_>) -> std::io::Result<()> + 'a>;

/// How a plain TIFF is written, beyond its pixels.
pub(crate) struct PlainTiff<'a> {
    pub dpi: f64,
    /// 14-bit to 16-bit mapping.
    pub enc16: fn(u16) -> u16,
    pub description: Option<&'a str>,
    /// ICC profile for tag 34675.
    pub icc: Option<&'a [u8]>,
    pub opts: ExportOptions,
    /// Roll and frame metadata (EXIF, XMP, IPTC); its description replaces `description`.
    pub meta: Option<&'a ExportMeta>,
}

pub(crate) fn write_plain_with(
    path: &Path,
    (width, height): (usize, usize),
    gray: bool,
    bits: u16,
    plain: &PlainTiff<'_>,
    mut bands: Bands<'_>,
) -> Result<()> {
    let PlainTiff {
        dpi,
        enc16,
        description,
        icc,
        opts,
        meta,
    } = plain;
    let (dpi, enc16, description) = (*dpi, *enc16, *description);
    if bits != 8 && bits != 16 {
        return Err(Error::Format("bit depth must be 8 or 16".into()));
    }
    let o = ByteOrder::Little;
    let mut entries = if dpi > 0.0 {
        resolution(o, dpi)
    } else {
        Vec::new()
    };
    entries.push(Entry::ascii(tag::SOFTWARE, SOFTWARE));
    let mut children = Vec::new();
    match meta {
        Some(m) => {
            let (ifd0, child) = m.tiff_entries(o, false, true);
            entries.extend(ifd0);
            children = child;
        }
        None => {
            if let Some(d) = description {
                entries.insert(0, Entry::ascii(tag::IMAGE_DESCRIPTION, d));
            }
        }
    }
    if let Some(icc) = icc {
        entries.push(Entry::bytes(tag::ICC_PROFILE, ty::UNDEFINED, icc.to_vec()));
    }
    let rounding = opts.rounding;
    let pixels: tiff::PixelWriter = Box::new(move |w: &mut dyn Write| {
        let step = if gray { 3 } else { 1 };
        let mut buf = Vec::with_capacity(width * 6);
        let mut y = 0usize;
        bands(&mut |band: &Image| {
            debug_assert_eq!(band.width, width, "band width");
            for r in 0..band.height {
                buf.clear();
                for (i, v) in band.row(r).iter().enumerate().step_by(step) {
                    if bits == 16 {
                        buf.extend(o.u16(enc16(*v)));
                    } else {
                        buf.push(rounding.to8(*v, i / 3, y));
                    }
                }
                w.write_all(&buf)?;
                y += 1;
            }
            Ok(())
        })
    });
    let samples = if gray { 1 } else { 3 };
    tiff::write(
        path,
        o,
        vec![IfdSpec {
            width: width as u32,
            height: height as u32,
            bits,
            samples,
            photometric: if gray { 1 } else { 2 },
            entries,
            pixels,
            rows_per_strip: Some(tiff::strip_rows(width as u32, samples, bits)),
            planar_config: true,
            deflate: opts.compress,
            children,
        }],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop::ENGINE_KEY;

    fn doc() -> ScanDocument {
        let mut img = Image::new(40, 30);
        for (i, v) in img.data.iter_mut().enumerate() {
            *v = ((i * 37) % 16384) as u16;
        }
        let meta = ScanMetadata {
            format_version: 1,
            encoding: ENCODING_SQRT16.into(),
            dpi: 3200.0,
            software: SOFTWARE.into(),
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
            SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM"),
        )
    }

    /// Flexdrum's export options without the output conversion.
    fn unconverted() -> ExportOptions {
        ExportOptions {
            color: Some(ColorOptions::unconverted()),
            ..ExportOptions::default()
        }
    }

    fn embedded_profile(path: &Path) -> Option<Vec<u8>> {
        let t = tiff::TiffFile::open(path).unwrap();
        t.ifds[0].get(tag::ICC_PROFILE).map(|e| e.bytes.clone())
    }

    #[test]
    fn exports_convert_and_embed_the_output_profile() {
        use crate::icc::{self, GrayOutput, InputProfile, OutputSpace};
        let dir = std::env::temp_dir().join(format!("fc-icc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut d = doc();
        let input = std::sync::Arc::new(InputProfile::approximate());
        let opts = |rgb, gray| ExportOptions {
            color: Some(ColorOptions {
                rgb,
                gray,
                input: Some(input.clone()),
            }),
            ..ExportOptions::default()
        };
        let (img, _) = d.render();
        for space in OutputSpace::ALL {
            let p = dir.join(format!("{space:?}.tif"));
            let o = opts(space, GrayOutput::Gamma22);
            d.export_tiff_with(&p, 16, &o).unwrap();
            let c = o
                .color
                .as_ref()
                .unwrap()
                .conversion(icc::Source::Scanner, false)
                .unwrap();
            let icc = embedded_profile(&p).expect("profile tag");
            assert_eq!(icc, c.icc());
            assert_eq!(
                icc::profile_description(&icc).as_deref(),
                Some(c.description())
            );
            let mut want = img.clone();
            c.apply(&mut want);
            let px = tiff::TiffFile::open(&p).unwrap().read_pixels(0).unwrap();
            let want: Vec<u16> = want.data.iter().map(|&v| flexcolor16(v)).collect();
            assert_eq!(px.data, want, "{space:?}");
        }
        // Unconverted: the pixels as rendered, tagged with the scanner profile.
        let p = dir.join("none.tif");
        d.export_tiff_with(&p, 16, &opts(OutputSpace::Unconverted, GrayOutput::Gamma22))
            .unwrap();
        assert_eq!(embedded_profile(&p).as_deref(), Some(input.icc()));
        // Gray documents carry a gray profile.
        *d.settings.current_mut().unwrap() =
            crate::workflow::default_setting(develop::Film::BwPositive);
        let p = dir.join("gray.tif");
        d.export_tiff_with(&p, 16, &opts(OutputSpace::AdobeRgb, GrayOutput::Gamma18))
            .unwrap();
        let icc = embedded_profile(&p).unwrap();
        assert_eq!(
            icc::profile_description(&icc).as_deref(),
            Some("Flexdrum Gray gamma 1.8")
        );
        // No color options, linear exports and 3F files carry no profile.
        let p = dir.join("plain.tif");
        d.export_tiff_with(
            &p,
            16,
            &ExportOptions {
                color: None,
                ..ExportOptions::default()
            },
        )
        .unwrap();
        assert!(embedded_profile(&p).is_none());
        let p = dir.join("linear.tif");
        d.export_linear_tiff(&p).unwrap();
        assert!(embedded_profile(&p).is_none());
        for flavor in [Flavor::FlexColor, Flavor::Flexdrum] {
            let p = dir.join(format!("{flavor:?}.fff"));
            d.save(&p, flavor).unwrap();
            let t = tiff::TiffFile::open(&p).unwrap();
            assert!(t.ifds.iter().all(|i| i.get(tag::ICC_PROFILE).is_none()));
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn sqrt16_is_lossless() {
        for v in 0..16384u16 {
            assert_eq!(decode_sqrt16(encode_sqrt16(v)), v);
        }
    }

    #[test]
    fn source_info_round_trip() {
        let s = SourceInfo::scanner_848(3200.0, 3, 1.5, "SIM0000848");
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
    fn gray_exports_one_sample_per_pixel() {
        let dir = std::env::temp_dir().join(format!("fc-gray-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut d = doc();
        *d.settings.current_mut().unwrap() =
            crate::workflow::default_setting(develop::Film::BwPositive);
        let (img, gray) = d.render();
        assert!(gray);
        for bits in [8u16, 16] {
            let p = dir.join(format!("g{bits}.tif"));
            d.export_tiff_with(&p, bits, &ExportOptions::flexcolor())
                .unwrap();
            let mut t = tiff::TiffFile::open(&p).unwrap();
            assert_eq!(t.ifds[0].uint(t.order, tag::PHOTOMETRIC), Some(1));
            let px = t.read_pixels(0).unwrap();
            assert_eq!((px.samples, px.bits), (1, bits));
            assert_eq!((px.width, px.height), (img.width, img.height));
            // Gray 8 truncates like FlexColor's CGrayLineHandler; Gray 16 is `v << 2` like RGB 16.
            let want: Vec<u16> = img
                .data
                .as_chunks::<3>()
                .0
                .iter()
                .map(|c| {
                    if bits == 8 {
                        c[0] >> 6
                    } else {
                        flexcolor16(c[0])
                    }
                })
                .collect();
            assert_eq!(px.data, want);
        }
        // A color setting still exports RGB.
        let p = dir.join("rgb.tif");
        doc().export_tiff(&p, 8).unwrap();
        let mut t = tiff::TiffFile::open(&p).unwrap();
        assert_eq!(t.read_pixels(0).unwrap().samples, 3);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn rounding_modes_map_14_to_8_bits() {
        // Truncation is FlexColor's `v >> 6`; rounding is nearest and tops out at 255.
        assert_eq!(Rounding8::Truncate.to8(63, 0, 0), 0);
        assert_eq!(Rounding8::Round.to8(31, 0, 0), 0);
        assert_eq!(Rounding8::Round.to8(32, 0, 0), 1);
        assert_eq!(Rounding8::Truncate.to8(16383, 0, 0), 255);
        assert_eq!(Rounding8::Round.to8(16383, 0, 0), 255);
        assert_eq!(Rounding8::Round.to8(u16::MAX, 0, 0), 255);
        // Over one 8x8 cell the dither is unbiased: the codes sum to exactly the 14-bit value.
        for v in 0..=16320u16 {
            let sum: u32 = (0..64)
                .map(|i| u32::from(Rounding8::Dither.to8(v, i % 8, i / 8)))
                .sum();
            assert_eq!(sum, u32::from(v), "v {v}");
        }
    }

    #[test]
    fn eight_bit_ramp_exports_have_no_missing_codes() {
        // A full-range 14-bit ramp, 16384 wide, so every pixel is a distinct input level.
        let mut img = Image::new(16384, 8);
        for (i, px) in img.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            px.fill((i % 16384) as u16);
        }
        let dir = std::env::temp_dir().join(format!("fc-ramp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (rounding, mean_error) in [
            (Rounding8::Truncate, -0.5),
            (Rounding8::Round, 0.0),
            (Rounding8::Dither, 0.0),
        ] {
            let p = dir.join(format!("{rounding:?}.tif"));
            let opts = ExportOptions {
                rounding,
                compress: false,
                color: None,
            };
            let plain = PlainTiff {
                dpi: 0.0,
                enc16: flexcolor16,
                description: None,
                icc: None,
                opts,
                meta: None,
            };
            let size = (img.width, img.height);
            let bands = Box::new(|sink: &mut develop::BandSink<'_>| sink(&img));
            write_plain_with(&p, size, false, 8, &plain, bands).unwrap();
            let px = tiff::TiffFile::open(&p).unwrap().read_pixels(0).unwrap();
            let mut seen = [false; 256];
            let mut err = 0.0f64;
            for (i, v) in px.data.iter().enumerate() {
                seen[*v as usize] = true;
                err += f64::from(*v) - f64::from(img.data[i]) / 64.0;
            }
            assert!(seen.iter().all(|s| *s), "{rounding:?} misses a code");
            let mean = err / px.data.len() as f64;
            assert!((mean - mean_error).abs() < 0.02, "{rounding:?} mean {mean}");
            // The first row is monotone for the deterministic modes (no banding is added).
            if rounding != Rounding8::Dither {
                let row = &px.data[..16384 * 3];
                assert!(
                    row.as_chunks::<3>()
                        .0
                        .windows(2)
                        .all(|w| w[0][0] <= w[1][0])
                );
            }
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn flexdrum_exports_round_and_strict_exports_truncate() {
        let dir = std::env::temp_dir().join(format!("fc-round-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = doc();
        let (img, _) = d.render();
        let read = |name: &str, opts: Option<ExportOptions>| {
            let p = dir.join(name);
            match opts {
                Some(o) => d.export_tiff_with(&p, 8, &o).unwrap(),
                None => d.export_tiff_with(&p, 8, &unconverted()).unwrap(),
            }
            tiff::TiffFile::open(&p)
                .unwrap()
                .read_pixels(0)
                .unwrap()
                .data
        };
        let strict = read("s.tif", Some(ExportOptions::flexcolor()));
        let flexdrum = read("f.tif", None);
        let trunc: Vec<u16> = img.data.iter().map(|v| v >> 6).collect();
        let round: Vec<u16> = img
            .data
            .iter()
            .map(|v| ((v.min(&16383) + 32) >> 6).min(255))
            .collect();
        assert_eq!(strict, trunc);
        assert_eq!(flexdrum, round);
        assert_ne!(strict, flexdrum);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn gray_settings_survive_both_save_flavors() {
        let dir = std::env::temp_dir().join(format!("fc-grayfff-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut d = doc();
        let mut s = crate::workflow::default_setting(develop::Film::BwPositive);
        develop::set_gray_mix(&mut s, crate::color::GrayMix::Green);
        *d.settings.current_mut().unwrap() = s;
        for (flavor, name) in [(Flavor::Flexdrum, "a.fff"), (Flavor::FlexColor, "b.fff")] {
            let p = dir.join(name);
            d.save(&p, flavor).unwrap();
            let back = ScanDocument::open(&p).unwrap().current();
            assert_eq!(develop::film(&back), develop::Film::BwPositive);
            assert_eq!(
                (back.correction.film_type, back.correction.mode),
                (Some(0), Some(2))
            );
            let mix = develop::gray_mix(&back);
            if flavor == Flavor::FlexColor {
                assert_eq!(mix, crate::color::GrayMix::Luminance);
            } else {
                assert_eq!(mix, crate::color::GrayMix::Green);
            }
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn flexdrum_flavor_round_trips_exactly() {
        let dir = std::env::temp_dir().join(format!("fc-doc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = doc();
        let p = dir.join("a.fff");
        d.save(&p, Flavor::Flexdrum).unwrap();
        let back = ScanDocument::open(&p).unwrap();
        assert_eq!(back.image, d.image);
        assert_eq!(back.dpi, 3200.0);
        assert_eq!(
            back.settings.current().unwrap().correction,
            d.settings.current().unwrap().correction
        );
        assert_eq!(back.source.scan_ppi, 3200);

        // The FlexColor flavor stores FlexColor's own encoding: 14-bit gamma 2.0, low bits zero.
        let q = dir.join("b.fff");
        d.save(&q, Flavor::FlexColor).unwrap();
        let mut t = tiff::TiffFile::open(&q).unwrap();
        assert_eq!(t.order, ByteOrder::Big);
        assert_eq!(t.ifds.len(), 3);
        let px = t.read_pixels(0).unwrap();
        assert!(px.data.iter().all(|v| v & 3 == 0));
        let xml = &t.ifds[0].get(tag::SETTINGS_XML).unwrap().bytes;
        assert_eq!(xml.len() % 400_000, 0);
        assert!(!String::from_utf8_lossy(xml).contains("Flexdrum"));
        let reopened = ScanDocument::open(&q).unwrap();
        for (a, b) in reopened.image.data.iter().zip(&d.image.data) {
            // gamma-2 14-bit loses precision in the highlights only.
            let tol = (f64::from(*b).sqrt() * 0.03).max(1.5) as i32 + 2;
            assert!((*a as i32 - *b as i32).abs() <= tol, "{a} vs {b}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn rgb16_exports_match_flexcolor_and_linear_keeps_full_range() {
        let dir = std::env::temp_dir().join(format!("fc-rgb16-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = doc();
        let (img, gray) = d.render();
        assert!(!gray);
        let p = dir.join("c.tif");
        d.export_tiff_with(&p, 16, &unconverted()).unwrap();
        let px = tiff::TiffFile::open(&p).unwrap().read_pixels(0).unwrap();
        let want: Vec<u16> = img.data.iter().map(|&v| flexcolor16(v)).collect();
        assert_eq!(px.data, want);
        assert!(px.data.iter().all(|v| v & 3 == 0));
        assert!(
            img.data.iter().any(|v| *v >= 4096),
            "fixture must reach the top bits"
        );

        // Linear scanner data is not FlexColor output and keeps the full 16-bit range.
        let q = dir.join("l.tif");
        d.export_linear_tiff(&q).unwrap();
        let lin = tiff::TiffFile::open(&q).unwrap().read_pixels(0).unwrap();
        assert!(lin.data.iter().any(|v| v & 3 != 0));
        assert_eq!(flexcolor16(16383), 65532);
        assert_eq!(flexcolor16(u16::MAX), 65532);
        std::fs::remove_dir_all(&dir).ok();
    }

    fn doc_with_provenance() -> ScanDocument {
        let mut d = doc();
        let mut p = Provenance::new(SOFTWARE, 3200.0);
        p.scan_time = Some(1_780_000_000);
        p.take = Some(1);
        p.integration_time = Some(1234);
        p.shutter = Some(3);
        p.serial = Some("SIM0000848".into());
        p.firmware = Some("R185".into());
        p.calibration_reused = Some(true);
        p.calibration_age_secs = Some(95);
        p.calibration_taken = Some(1_779_999_905);
        p.crop_cm = Some(crate::provenance::CropCm {
            left: 0.5,
            top: 1.0,
            width: 2.0,
            height: 3.5,
        });
        p.store(d.settings.metadata.as_mut().unwrap());
        d
    }

    #[test]
    fn provenance_round_trips_in_the_flexdrum_flavor() {
        let dir = std::env::temp_dir().join(format!("fc-prov-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = doc_with_provenance();
        let want = d.provenance().unwrap();
        let p = dir.join("a.fff");
        d.save(&p, Flavor::Flexdrum).unwrap();
        let back = ScanDocument::open(&p).unwrap();
        assert_eq!(back.provenance(), Some(want));
        // A file without the block (older Flexdrum files) opens with none.
        let plain = dir.join("plain.fff");
        doc().save(&plain, Flavor::Flexdrum).unwrap();
        assert_eq!(ScanDocument::open(&plain).unwrap().provenance(), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn strict_save_omits_provenance_and_changes_nothing_else() {
        let dir = std::env::temp_dir().join(format!("fc-prov-strict-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let with = dir.join("with.fff");
        let without = dir.join("without.fff");
        doc_with_provenance()
            .save(&with, Flavor::FlexColor)
            .unwrap();
        doc().save(&without, Flavor::FlexColor).unwrap();
        let (a, b) = (
            std::fs::read(&with).unwrap(),
            std::fs::read(&without).unwrap(),
        );
        assert!(!String::from_utf8_lossy(&a).contains("Provenance"));
        assert!(ScanDocument::open(&with).unwrap().provenance().is_none());
        assert_eq!(a, b, "strict files must not depend on provenance");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn tiff_exports_carry_software_and_provenance_without_the_serial() {
        let dir = std::env::temp_dir().join(format!("fc-prov-tif-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, with) in [("a.tif", true), ("b.tif", false)] {
            let d = if with { doc_with_provenance() } else { doc() };
            let p = dir.join(name);
            d.export_tiff(&p, 16).unwrap();
            let t = tiff::TiffFile::open(&p).unwrap();
            let text = |tag| {
                t.ifds[0].get(tag).map(|e| {
                    String::from_utf8_lossy(&e.bytes)
                        .trim_end_matches('\0')
                        .to_owned()
                })
            };
            assert_eq!(text(tag::SOFTWARE).as_deref(), Some(SOFTWARE));
            match text(tag::IMAGE_DESCRIPTION) {
                Some(j) => {
                    assert!(with);
                    let v: serde_json::Value = serde_json::from_str(&j).unwrap();
                    assert_eq!(v["flexdrum"]["integration_time"], 1234);
                    assert_eq!(v["flexdrum"]["calibration_reused"], true);
                    assert!(!j.contains("SIM0000848"), "serial must not be exported");
                }
                None => assert!(!with),
            }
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
            d.save(&p, flavor).unwrap();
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
