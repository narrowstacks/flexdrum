//! Round-trip editing (docs/roadmap/round-trip-editing.md): an export remembers the scan and the
//! setting it was rendered from, so Flexdrum can open the source again ("Edit in Flexdrum") and
//! rewrite the export in place ("Update export").
//!
//! The memory is a block of properties in Flexdrum's XMP namespace ([`Origin`]): the source
//! scan's library id, hashes and path, the setting (a base64 binary plist, the same blob
//! the library keeps as a history step), and the export choices (format, depth, quality, size,
//! sharpening, output space) with the pixel size. TIFF, JPEG, PNG and WebP carry the packet
//! inside the file; AVIF has no XMP box in the encoder, so it gets a `name.flexdrum.xmp`
//! sidecar. DNG exports are not linked: a raw file is edited in a raw editor.
//!
//! Every export that replaces a file ([`write_then_replace`]) renders to a temporary file beside
//! the target, runs the caller's check on it, and renames it over the target only if the check
//! passes, so a failed or bad write leaves the original. The new file's XMP is the target's own packet with only the
//! `flexdrum:` properties replaced ([`merge_xmp`]): keywords, ratings and every other
//! namespace another app wrote stay as they are.
//!
//! "Edited outside Flexdrum" is judged by [`pixel_hash`], a hash of the encoded image data
//! alone, so a metadata edit (a Lightroom keyword) does not count but a retouch does.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use quick_xml::NsReader;
use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::ResolveResult;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::document::{ExportOptions, Rounding8, ScanDocument};
use crate::export::{self, ExportSpec, Format};
use crate::icc::{ColorOptions, GrayOutput, InputProfile, OutputSpace};
use crate::metadata::FLEXDRUM_NS;
use crate::provenance::ProfileUsed;
use crate::settings::{FromPlist, ImageSetting, ToPlist};
use crate::tiff::{TiffFile, tag};
use crate::{Error, Result};

const RDF_NS: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

/// The Setting property is left out above this many base64 characters (a JPEG's XMP packet
/// is limited to 64 KB); the library's history still has the setting.
const MAX_SETTING_B64: usize = 24_000;

/// The source scan an export was made from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceRef {
    /// The scan's id in the library that made the export. Ids differ between libraries, so it
    /// only counts when the file's hash or path agrees ([`Origin`] lookups in the library crate).
    pub scan: Option<i64>,
    /// SHA-256 of the whole source file when the export was made (the library's content hash).
    pub hash: Option<String>,
    /// The hash of the source's scan data, which a save of new settings leaves as it is
    /// (`crate::hash`). None in an export from Flexdrum up to 0.1.2.
    pub data: Option<String>,
    /// How the source stores its pixels (`sqrt16`, `gamma2`), None for a file that is no 3F. The
    /// same scan saved in the other flavor has other scan data, so `data` compares only files with
    /// the same encoding.
    pub encoding: Option<String>,
    pub path: PathBuf,
}

/// The export choices that "Update export" repeats.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Render {
    pub spec: ExportSpec,
    pub rgb: OutputSpace,
    pub gray: GrayOutput,
    pub rounding: Rounding8,
    pub compress: bool,
}

impl Default for Render {
    fn default() -> Self {
        Render::of(&ExportSpec::default(), &ExportOptions::default())
    }
}

impl Render {
    pub fn of(spec: &ExportSpec, opts: &ExportOptions) -> Render {
        let color = opts.color.clone().unwrap_or_default();
        Render {
            spec: spec.clone(),
            rgb: color.rgb,
            gray: color.gray,
            rounding: opts.rounding,
            compress: opts.compress,
        }
    }

    /// The options that reproduce this render; `input` is the scanner's input profile.
    pub fn options(&self, input: Option<std::sync::Arc<InputProfile>>) -> ExportOptions {
        ExportOptions {
            rounding: self.rounding,
            compress: self.compress,
            color: Some(ColorOptions {
                rgb: self.rgb,
                gray: self.gray,
                input,
            }),
            ..ExportOptions::default()
        }
    }
}

/// What an export file says about where it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Origin {
    pub source: SourceRef,
    /// The setting rendered; `None` when it was too large for the packet.
    pub setting: Option<ImageSetting>,
    pub render: Render,
    /// Pixel size of the export.
    pub size: Option<(usize, usize)>,
    /// When it was exported (UTC, ISO 8601).
    pub exported: String,
}

impl Origin {
    pub fn new(
        source: &SourceRef,
        setting: &ImageSetting,
        render: Render,
        size: (usize, usize),
    ) -> Origin {
        Origin {
            source: source.clone(),
            setting: Some(setting.clone()),
            render,
            size: Some(size),
            exported: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        }
    }

    /// The properties in Flexdrum's namespace, as (local name, text).
    pub fn props(&self) -> Vec<(&'static str, String)> {
        let mut p = vec![("RoundTrip", "1".to_string())];
        if let Some(id) = self.source.scan {
            p.push(("SourceScan", id.to_string()));
        }
        if let Some(h) = &self.source.hash {
            p.push(("SourceHash", h.clone()));
        }
        if let Some(h) = &self.source.data {
            p.push(("SourceDataHash", h.clone()));
        }
        if let Some(e) = &self.source.encoding {
            p.push(("SourceEncoding", e.clone()));
        }
        p.push((
            "SourcePath",
            self.source.path.to_string_lossy().into_owned(),
        ));
        if let Some(s) = &self.setting
            && let Ok(blob) = encode_setting(s)
        {
            let b64 = B64.encode(blob);
            if b64.len() <= MAX_SETTING_B64 {
                p.push(("Setting", b64));
            }
        }
        if let Ok(j) = serde_json::to_string(&self.render) {
            p.push(("ExportSettings", j));
        }
        if let Some((w, h)) = self.size {
            p.push(("ExportSize", format!("{w}x{h}")));
        }
        p.push(("Exported", self.exported.clone()));
        p
    }

    /// The origin recorded in an XMP packet; `None` when the packet is not a Flexdrum export's.
    pub fn from_xmp(xmp: &str) -> Option<Origin> {
        let props = flexdrum_props(xmp).ok()?;
        let get = |k: &str| props.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        get("RoundTrip")?;
        let path = PathBuf::from(get("SourcePath")?);
        let render: Render = get("ExportSettings")
            .and_then(|j| serde_json::from_str(j).ok())
            .unwrap_or_default();
        Some(Origin {
            source: SourceRef {
                scan: get("SourceScan").and_then(|s| s.parse().ok()),
                hash: get("SourceHash").map(str::to_string),
                data: get("SourceDataHash").map(str::to_string),
                encoding: get("SourceEncoding").map(str::to_string),
                path,
            },
            setting: get("Setting").and_then(decode_setting),
            render,
            size: get("ExportSize").and_then(|s| {
                let (w, h) = s.split_once('x')?;
                Some((w.parse().ok()?, h.parse().ok()?))
            }),
            exported: get("Exported").unwrap_or_default().to_string(),
        })
    }
}

fn encode_setting(s: &ImageSetting) -> std::result::Result<Vec<u8>, plist::Error> {
    let mut out = Vec::new();
    s.to_plist().to_writer_binary(&mut out)?;
    Ok(out)
}

fn decode_setting(b64: &str) -> Option<ImageSetting> {
    let bytes = B64.decode(b64.trim()).ok()?;
    let v = plist::Value::from_reader(std::io::Cursor::new(bytes)).ok()?;
    ImageSetting::from_plist(&v).ok()
}

// ---- reading and rewriting XMP ---------------------------------------------------------------

fn xml_err(e: impl std::fmt::Display) -> Error {
    Error::Format(format!("XMP: {e}"))
}

fn is_flexdrum(r: &ResolveResult<'_>) -> bool {
    matches!(r, ResolveResult::Bound(ns) if ns.0 == FLEXDRUM_NS)
}

fn is_rdf(r: &ResolveResult<'_>) -> bool {
    matches!(r, ResolveResult::Bound(ns) if ns.0 == RDF_NS)
}

/// What an element start means for the property scanners.
struct Tag {
    fx: bool,
    description: bool,
}

fn tag_of(ns: &ResolveResult<'_>, e: &BytesStart<'_>) -> Tag {
    Tag {
        fx: is_flexdrum(ns),
        description: is_rdf(ns) && e.local_name().as_ref() == "Description",
    }
}

/// The Flexdrum attributes of an `rdf:Description` start tag, as (local name, text).
fn flexdrum_attrs(r: &NsReader<&[u8]>, e: &BytesStart<'_>) -> Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    for a in e.attributes().flatten() {
        let (ns, local) = r.resolver().resolve_attribute(a.key);
        if is_flexdrum(&ns) {
            out.push((
                local.as_ref().to_string(),
                a.normalized_value(XmlVersion::Implicit1_0)
                    .map_err(xml_err)?
                    .into_owned(),
            ));
        }
    }
    Ok(out)
}

/// The properties in Flexdrum's namespace of an XMP packet, as (local name, text). Handles
/// both element and attribute forms (Adobe's toolkit rewrites simple properties as attributes).
pub fn flexdrum_props(xmp: &str) -> Result<Vec<(String, String)>> {
    let mut r = NsReader::from_str(xmp);
    let mut out = Vec::new();
    let mut in_description = false;
    loop {
        let (ns, ev) = r.read_resolved_event().map_err(xml_err)?;
        let ev = match ev {
            Event::Start(e) => Some((tag_of(&ns, &e), e, true)),
            Event::Empty(e) => Some((tag_of(&ns, &e), e, false)),
            Event::End(e) => {
                if is_rdf(&ns) && e.local_name().as_ref() == "Description" {
                    in_description = false;
                }
                None
            }
            Event::Eof => break,
            _ => None,
        };
        let Some((t, e, open)) = ev else { continue };
        if t.description {
            out.extend(flexdrum_attrs(&r, &e)?);
            in_description = open;
        } else if t.fx && in_description {
            let name = e.local_name().as_ref().to_string();
            let text = if open {
                let raw = r.read_text(e.name()).map_err(xml_err)?;
                quick_xml::escape::unescape(&raw.xml10_content())
                    .map_err(xml_err)?
                    .into_owned()
            } else {
                String::new()
            };
            out.push((name, text));
        }
    }
    Ok(out)
}

/// The start tag `<name attrs>` (or `<name attrs/>`), the attributes as raw (key, value).
fn start_tag(name: &str, attrs: &[(String, String)], empty: bool) -> String {
    let mut t = format!("<{name}");
    for (k, v) in attrs {
        let q = if v.contains('"') { '\'' } else { '"' };
        t.push_str(&format!(" {k}={q}{v}{q}"));
    }
    t.push_str(if empty { "/>" } else { ">" });
    t
}

/// `old` with every property in Flexdrum's namespace replaced by `props`, and everything else
/// (other namespaces, the packet wrapper, padding) left byte for byte as it was. The new
/// properties go into the first `rdf:Description`. Errors when `old` is not XML or has no
/// `rdf:Description` to hold them.
pub fn merge_xmp(old: &str, props: &[(String, String)]) -> Result<String> {
    let mut r = NsReader::from_str(old);
    let mut out = String::with_capacity(old.len() + 1024);
    let mut last = 0usize;
    let mut placed = false;
    let mut in_first = false;
    let mut in_description = false;
    let mut prefix = "flexdrum".to_string();
    loop {
        let before = r.buffer_position() as usize;
        let (ns, ev) = r.read_resolved_event().map_err(xml_err)?;
        let ev = match ev {
            Event::Start(e) => Some((tag_of(&ns, &e), e, true)),
            Event::Empty(e) => Some((tag_of(&ns, &e), e, false)),
            Event::End(e) => {
                if is_rdf(&ns) && e.local_name().as_ref() == "Description" {
                    if in_first {
                        out.push_str(&old[last..before]);
                        out.push_str(&props_text(&prefix, props));
                        last = before;
                        in_first = false;
                        placed = true;
                    }
                    in_description = false;
                }
                None
            }
            Event::Eof => break,
            _ => None,
        };
        let Some((t, e, open)) = ev else { continue };
        let after = r.buffer_position() as usize;
        if t.description {
            let first = !placed && !in_first;
            let has_fx = !flexdrum_attrs(&r, &e)?.is_empty();
            if first || has_fx {
                let name = e.name().as_ref().to_string();
                let mut attrs = Vec::new();
                let mut declared = false;
                for a in e.attributes().flatten() {
                    let key = a.key.as_ref().to_string();
                    let val = a.value.to_string();
                    let (ans, _) = r.resolver().resolve_attribute(a.key);
                    if is_flexdrum(&ans) {
                        continue;
                    }
                    if let Some(p) = key.strip_prefix("xmlns:") {
                        if val == FLEXDRUM_NS {
                            prefix = p.to_string();
                            declared = true;
                        } else if p == prefix {
                            prefix = "flexdrumrt".into();
                        }
                    }
                    attrs.push((key, val));
                }
                if first && !declared {
                    attrs.push((format!("xmlns:{prefix}"), FLEXDRUM_NS.into()));
                }
                out.push_str(&old[last..before]);
                if first && !open {
                    out.push_str(&start_tag(&name, &attrs, false));
                    out.push_str(&props_text(&prefix, props));
                    out.push_str(&format!("</{name}>"));
                    placed = true;
                } else {
                    out.push_str(&start_tag(&name, &attrs, !open));
                }
                last = after;
            }
            if first && open {
                in_first = true;
            }
            in_description = open;
        } else if t.fx && in_description {
            out.push_str(&old[last..before]);
            if open {
                r.read_to_end(e.name()).map_err(xml_err)?;
            }
            last = r.buffer_position() as usize;
        }
    }
    if !placed {
        return Err(Error::Format("XMP has no rdf:Description".into()));
    }
    out.push_str(&old[last..]);
    Ok(out)
}

fn props_text(prefix: &str, props: &[(String, String)]) -> String {
    props
        .iter()
        .map(|(k, v)| {
            format!(
                "   <{prefix}:{k}>{}</{prefix}:{k}>\n",
                crate::metadata::escape(v)
            )
        })
        .collect()
}

// ---- finding the XMP of an export ----------------------------------------------------------

/// The sidecar of an export whose format has no XMP: the file's name plus `.flexdrum.xmp`,
/// beside it (`frame.avif.flexdrum.xmp`, so exports of one frame in two formats do not share one).
pub fn sidecar_path(export: &Path) -> PathBuf {
    let mut name = export.file_name().unwrap_or_default().to_os_string();
    name.push(".flexdrum.xmp");
    export.with_file_name(name)
}

/// The XMP packet inside an export file (TIFF, JPEG, PNG, WebP) or, failing that, its sidecar.
pub fn read_xmp(path: &Path) -> Option<String> {
    let embedded = embedded_xmp(path);
    embedded.or_else(|| std::fs::read_to_string(sidecar_path(path)).ok())
}

fn embedded_xmp(path: &Path) -> Option<String> {
    let mut head = [0u8; 12];
    std::fs::File::open(path).ok()?.read_exact(&mut head).ok()?;
    match container(&head) {
        Container::Tiff => {
            let t = TiffFile::open(path).ok()?;
            let e = t.ifds.first()?.get(tag::XMP)?;
            Some(trim_nul(&e.bytes))
        }
        Container::Jpeg => jpeg_xmp(&std::fs::read(path).ok()?),
        Container::Png => png_xmp(&std::fs::read(path).ok()?),
        Container::WebP => webp_xmp(&std::fs::read(path).ok()?),
        Container::Other => None,
    }
}

fn trim_nul(b: &[u8]) -> String {
    String::from_utf8_lossy(b)
        .trim_end_matches('\0')
        .to_string()
}

#[derive(PartialEq)]
enum Container {
    Tiff,
    Jpeg,
    Png,
    WebP,
    Other,
}

fn container(head: &[u8]) -> Container {
    if head.starts_with(b"II*\0") || head.starts_with(b"MM\0*") || head.starts_with(b"II+\0") {
        Container::Tiff
    } else if head.starts_with(&[0xFF, 0xD8]) {
        Container::Jpeg
    } else if head.starts_with(b"\x89PNG") {
        Container::Png
    } else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP") {
        Container::WebP
    } else {
        Container::Other
    }
}

fn be16(b: &[u8]) -> usize {
    usize::from(u16::from_be_bytes([b[0], b[1]]))
}

fn be32(b: &[u8]) -> usize {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize
}

const JPEG_XMP_ID: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

/// The offset of the first scan's header (the SOS marker) of a JPEG, and the XMP before it.
fn jpeg_segments(b: &[u8]) -> (Option<usize>, Option<String>) {
    let mut i = 2;
    let mut xmp = None;
    while i + 4 <= b.len() && b[i] == 0xFF {
        let m = b[i + 1];
        if m == 0xDA {
            return (Some(i), xmp);
        }
        if m == 0xD9 {
            break;
        }
        if m == 0xFF {
            i += 1;
            continue;
        }
        if m == 0x01 || (0xD0..=0xD7).contains(&m) {
            i += 2;
            continue;
        }
        let len = be16(&b[i + 2..]);
        if len < 2 || i + 2 + len > b.len() {
            break;
        }
        let seg = &b[i + 4..i + 2 + len];
        if m == 0xE1 && xmp.is_none() && seg.starts_with(JPEG_XMP_ID) {
            xmp = Some(trim_nul(&seg[JPEG_XMP_ID.len()..]));
        }
        i += 2 + len;
    }
    (None, xmp)
}

fn jpeg_xmp(b: &[u8]) -> Option<String> {
    jpeg_segments(b).1
}

/// The chunks of a PNG as (type, data).
fn png_chunks(b: &[u8]) -> Vec<(&[u8], &[u8])> {
    let mut out = Vec::new();
    let mut i = 8;
    while i + 12 <= b.len() {
        let len = be32(&b[i..]);
        let end = i + 8 + len;
        if end + 4 > b.len() {
            break;
        }
        out.push((&b[i + 4..i + 8], &b[i + 8..end]));
        i = end + 4;
    }
    out
}

fn png_xmp(b: &[u8]) -> Option<String> {
    for (ty, data) in png_chunks(b) {
        if ty != b"iTXt" || !data.starts_with(b"XML:com.adobe.xmp\0") {
            continue;
        }
        let rest = &data[18..];
        let (compressed, rest) = (*rest.first()? == 1, rest.get(2..)?);
        // Language tag and translated keyword, each NUL-terminated.
        let rest = &rest[rest.iter().position(|&c| c == 0)? + 1..];
        let text = &rest[rest.iter().position(|&c| c == 0)? + 1..];
        if !compressed {
            return Some(String::from_utf8_lossy(text).into_owned());
        }
        let mut s = String::new();
        flate2::read::ZlibDecoder::new(text)
            .read_to_string(&mut s)
            .ok()?;
        return Some(s);
    }
    None
}

/// The RIFF chunks of a WebP as (fourcc, data).
fn webp_chunks(b: &[u8]) -> Vec<(&[u8], &[u8])> {
    let mut out = Vec::new();
    let mut i = 12;
    while i + 8 <= b.len() {
        let len = u32::from_le_bytes([b[i + 4], b[i + 5], b[i + 6], b[i + 7]]) as usize;
        let end = (i + 8 + len).min(b.len());
        out.push((&b[i..i + 4], &b[i + 8..end]));
        i = i + 8 + len + (len & 1);
    }
    out
}

fn webp_xmp(b: &[u8]) -> Option<String> {
    webp_chunks(b)
        .into_iter()
        .find(|(t, _)| *t == b"XMP ")
        .map(|(_, d)| trim_nul(d))
}

/// What the file at `path` records about its source, when it is a Flexdrum export.
pub fn read_origin(path: &Path) -> Option<Origin> {
    Origin::from_xmp(&read_xmp(path)?)
}

// ---- the encoded image data -------------------------------------------------------------------

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// SHA-256 of the image data alone as the file encodes it (a TIFF's strips, a JPEG's scan, a PNG's
/// IDAT chunks, a WebP's image chunks; the whole file for other formats). Metadata edits leave it
/// as it was; a retouch in another editor changes it. Not the scan data hash of [`crate::hash`],
/// which digests each strip on its own: stored round-trip links hold this value.
pub fn pixel_hash(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut head = [0u8; 12];
    let n = f.read(&mut head)?;
    let mut h = Sha256::new();
    match container(&head[..n]) {
        Container::Tiff => {
            let t = TiffFile::open(path)?;
            let ifd = t
                .ifds
                .first()
                .ok_or_else(|| Error::Format("TIFF without an image".into()))?;
            let offs = ifd.u64s(t.order, tag::STRIP_OFFSETS);
            let lens = ifd.u64s(t.order, tag::STRIP_BYTE_COUNTS);
            let (Some(offs), Some(lens)) = (offs, lens) else {
                return Err(Error::Format("TIFF without strips".into()));
            };
            let mut buf = Vec::new();
            for (o, l) in offs.into_iter().zip(lens) {
                f.seek(SeekFrom::Start(o))?;
                buf.resize(l as usize, 0);
                f.read_exact(&mut buf)?;
                h.update(&buf);
            }
        }
        Container::Jpeg => {
            let b = std::fs::read(path)?;
            let start = jpeg_segments(&b)
                .0
                .ok_or_else(|| Error::Format("JPEG without a scan".into()))?;
            let mut end = start + 2;
            while end + 1 < b.len() {
                if b[end] == 0xFF && b[end + 1] != 0 && !(0xD0..=0xD7).contains(&b[end + 1]) {
                    break;
                }
                end += 1;
            }
            h.update(&b[start..end]);
        }
        Container::Png => {
            let b = std::fs::read(path)?;
            for (ty, data) in png_chunks(&b) {
                if ty == b"IDAT" {
                    h.update(data);
                }
            }
        }
        Container::WebP => {
            let b = std::fs::read(path)?;
            for (ty, data) in webp_chunks(&b) {
                if matches!(ty, b"VP8 " | b"VP8L" | b"ALPH") {
                    h.update(data);
                }
            }
        }
        Container::Other => {
            f.seek(SeekFrom::Start(0))?;
            let mut buf = vec![0u8; 1 << 20];
            loop {
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
        }
    }
    Ok(hex(&h.finalize()))
}

// ---- exporting and updating --------------------------------------------------------------------

/// What a linked export needs on top of a plain one.
pub(crate) struct Link {
    pub origin: Origin,
    /// The target's current XMP packet, whose other properties are kept.
    pub existing_xmp: Option<String>,
}

/// What an export wrote.
#[derive(Clone, Debug, PartialEq)]
pub struct Exported {
    /// [`pixel_hash`] of the new file.
    pub pixel_hash: String,
    pub size: (usize, usize),
    pub written: export::Written,
}

fn output_size(doc: &ScanDocument, setting: &ImageSetting, spec: &ExportSpec) -> (usize, usize) {
    let (w, h) = crate::develop::oriented_size(doc.scan_size(), setting);
    spec.output_size(w, h)
}

/// The XMP an AVIF export keeps in its sidecar. `input` is the scanner profile it used.
fn write_sidecar(
    doc: &ScanDocument,
    spec: &ExportSpec,
    input: Option<&ProfileUsed>,
    link: &Link,
    target: &Path,
) -> Result<()> {
    if spec.format != Format::Avif {
        return Ok(());
    }
    let meta = crate::metadata::ExportMeta::credited(
        crate::metadata::ExportMeta::for_export(doc, spec.gps, Some(link)),
        doc,
        spec.gps,
        &spec.credit,
    )
    .ok_or_else(|| Error::Format("no metadata for the sidecar".into()))?
    .with_input(doc, input);
    std::fs::write(sidecar_path(target), meta.xmp(false))?;
    Ok(())
}

/// Checks the file `write_then_replace` just wrote, before it replaces anything.
pub type Check<'a> = &'a mut dyn FnMut(&Path) -> std::result::Result<(), String>;

/// The one place an export file is written and put in place: `write` renders to a temporary
/// file beside `target`, `check` reads it back, and only a pass renames it over `target`
/// (keeping the old file's permissions). On any failure the temporary file is removed and
/// `target` is untouched. A failed check is an [`Error::Format`] with the check's message.
/// Returns what `write` returned.
pub fn write_then_replace<T>(
    target: &Path,
    write: impl FnOnce(&Path) -> Result<T>,
    check: Check,
) -> Result<T> {
    let name = target.file_name().map_or_else(
        || "export".to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let tmp = target.with_file_name(format!(".{name}.flexdrum-tmp"));
    let result = write(&tmp)
        .and_then(|w| check(&tmp).map_err(Error::Format).map(|()| w))
        .and_then(|w| {
            if let Ok(m) = std::fs::metadata(target) {
                let _ = std::fs::set_permissions(&tmp, m.permissions());
            }
            std::fs::rename(&tmp, target).map_err(Error::from)?;
            Ok(w)
        });
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Exports `doc` like [`ScanDocumentExt::export`] and records `source` and the setting in the
/// file, so [`read_origin`] and [`update_export`] can find them again. DNG exports are not
/// linked. Written through [`write_then_replace`] with `check`.
pub fn export_with_origin(
    doc: &ScanDocument,
    path: &Path,
    spec: &ExportSpec,
    opts: &ExportOptions,
    source: &SourceRef,
    check: Check,
) -> Result<Exported> {
    let setting = doc.current();
    let size = output_size(doc, &setting, spec);
    if spec.format == Format::Dng {
        let written = write_then_replace(path, |p| export::export(doc, p, spec, opts), check)?;
        return Ok(Exported {
            pixel_hash: pixel_hash(path)?,
            size,
            written,
        });
    }
    let link = Link {
        origin: Origin::new(source, &setting, Render::of(spec, opts), size),
        existing_xmp: None,
    };
    let (written, input) = write_then_replace(
        path,
        |p| export::export_linked(doc, p, spec, opts, Some(&link)),
        check,
    )?;
    write_sidecar(doc, spec, input.as_ref(), &link, path)?;
    Ok(Exported {
        pixel_hash: pixel_hash(path)?,
        size,
        written,
    })
}

/// Rewrites the export at `target` from `doc`'s current setting with the choices in `render`.
/// The new file goes through [`write_then_replace`] with `check`, so a failure or a file that
/// does not check out keeps the original; its XMP is the old one with only Flexdrum's
/// properties replaced. Refuses when the pixel size would differ from the one the export
/// recorded.
pub fn update_export(
    doc: &ScanDocument,
    target: &Path,
    source: &SourceRef,
    render: &Render,
    input: Option<std::sync::Arc<InputProfile>>,
    check: Check,
) -> Result<Exported> {
    if !target.is_file() {
        return Err(Error::Format(format!("{} is missing", target.display())));
    }
    let setting = doc.current();
    let spec = &render.spec;
    let size = output_size(doc, &setting, spec);
    let existing = read_xmp(target);
    if let Some(prev) = existing
        .as_deref()
        .and_then(Origin::from_xmp)
        .and_then(|o| o.size)
        && prev != size
    {
        return Err(Error::Format(format!(
            "the new setting would change the size from {} x {} to {} x {}; \
             an update never resizes, so export it as a new file instead",
            prev.0, prev.1, size.0, size.1
        )));
    }
    if let Some(x) = &existing {
        merge_xmp(x, &[])?;
    }
    let link = Link {
        origin: Origin::new(source, &setting, render.clone(), size),
        existing_xmp: existing,
    };
    let opts = render.options(input);
    let (written, input) = write_then_replace(
        target,
        |p| export::export_linked(doc, p, spec, &opts, Some(&link)),
        check,
    )?;
    write_sidecar(doc, spec, input.as_ref(), &link, target)?;
    Ok(Exported {
        pixel_hash: pixel_hash(target)?,
        size,
        written,
    })
}

/// The path in a `file://` URL (macOS hands open-document events to apps as URLs).
pub fn file_url_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    // Skip an authority ("localhost").
    let path = &rest[rest.find('/')?..];
    let b = path.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(hex) = std::str::from_utf8(&b[i + 1..i + 3])
            && let Ok(v) = u8::from_str_radix(hex, 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok().map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::SourceInfo;
    use crate::icc::GrayOutput;
    use crate::image::Image;
    use crate::settings::{ImageCorrection, ScanMetadata};

    const FOREIGN: &str = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Adobe XMP Core 7.0">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmlns:lr="http://ns.adobe.com/lightroom/1.0/"
    xmp:Rating="5">
   <dc:subject><rdf:Bag><rdf:li>tram</rdf:li><rdf:li>lisbon</rdf:li></rdf:Bag></dc:subject>
   <lr:hierarchicalSubject><rdf:Bag><rdf:li>places|Lisbon</rdf:li></rdf:Bag></lr:hierarchicalSubject>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#;

    fn doc(brightness: Option<i64>) -> ScanDocument {
        let mut img = Image::new(64, 48);
        for (i, v) in img.data.iter_mut().enumerate() {
            *v = 2000 + ((i * 37) % 9000) as u16;
        }
        let meta = ScanMetadata {
            dpi: 3200.0,
            ..Default::default()
        };
        let mut c = ImageCorrection::color_negative();
        c.brightness = brightness;
        ScanDocument::new(
            img,
            3200.0,
            ImageSetting::new("Scan", c),
            meta,
            SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM", crate::document::SOFTWARE),
        )
    }

    fn opts() -> ExportOptions {
        ExportOptions {
            color: Some(ColorOptions {
                rgb: OutputSpace::Srgb,
                gray: GrayOutput::Gamma22,
                input: Some(std::sync::Arc::new(InputProfile::approximate())),
            }),
            ..ExportOptions::default()
        }
    }

    fn source() -> SourceRef {
        SourceRef {
            scan: Some(7),
            hash: Some("cd".repeat(32)),
            data: Some("ef".repeat(32)),
            encoding: Some("sqrt16".into()),
            path: PathBuf::from("/archive/frame.fff"),
        }
    }

    /// An export whose XMP another app has since rewritten: its own properties merged into the
    /// foreign packet (keywords and a rating from a catalog).
    fn export_edited_elsewhere(doc: &ScanDocument, path: &Path, spec: &ExportSpec) {
        let setting = doc.current();
        let size = output_size(doc, &setting, spec);
        let origin = Origin::new(&source(), &setting, Render::of(spec, &opts()), size);
        let link = Link {
            origin,
            existing_xmp: Some(FOREIGN.to_string()),
        };
        export::export_linked(doc, path, spec, &opts(), Some(&link)).unwrap();
    }

    #[test]
    fn update_gives_new_pixels_and_keeps_the_catalogs_metadata() {
        let d = std::env::temp_dir().join(format!("fd-roundtrip-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        // One document: building it stamps the Created/Modified dates at one-second resolution.
        let edited = doc(Some(40));
        for (format, name) in [
            (Format::Tiff, "u.tif"),
            (Format::Jpeg, "u.jpg"),
            (Format::Png, "u.png"),
            (Format::WebP, "u.webp"),
        ] {
            let path = d.join(name);
            let spec = ExportSpec {
                format,
                ..ExportSpec::default()
            };
            export_edited_elsewhere(&doc(None), &path, &spec);
            let planted = read_xmp(&path).unwrap();
            assert!(planted.contains("xmp:Rating=\"5\""), "{name}: {planted}");
            assert!(flexdrum_props(&planted).unwrap().len() >= 5, "{name}");
            let first = pixel_hash(&path).unwrap();

            let o = read_origin(&path).unwrap();
            let moved = SourceRef {
                path: PathBuf::from("/moved/frame.fff"),
                ..source()
            };
            let out = update_export(
                &edited,
                &path,
                &moved,
                &o.render,
                Some(std::sync::Arc::new(InputProfile::approximate())),
                &mut |_| Ok(()),
            )
            .unwrap();
            assert_ne!(out.pixel_hash, first, "{name}: pixels unchanged");
            assert_eq!(out.pixel_hash, pixel_hash(&path).unwrap());
            assert_eq!(out.size, (64, 48));

            let xmp = read_xmp(&path).unwrap();
            for keep in [
                "xmp:Rating=\"5\"",
                "<rdf:li>tram</rdf:li><rdf:li>lisbon</rdf:li>",
                "<rdf:li>places|Lisbon</rdf:li>",
            ] {
                assert!(xmp.contains(keep), "{name}: lost {keep}\n{xmp}");
            }
            let o2 = read_origin(&path).unwrap();
            assert_eq!(o2.source, moved, "{name}");
            assert_eq!(o2.setting, Some(edited.current()), "{name}");
            assert!(
                std::fs::read_dir(&d)
                    .unwrap()
                    .flatten()
                    .all(|e| !e.file_name().to_string_lossy().contains("flexdrum-tmp")),
                "{name}: temporary file left"
            );
        }
    }

    #[test]
    fn metadata_edits_keep_the_pixel_hash() {
        let d = std::env::temp_dir().join(format!("fd-roundtrip-hash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for (format, name) in [
            (Format::Tiff, "h.tif"),
            (Format::Jpeg, "h.jpg"),
            (Format::Png, "h.png"),
            (Format::WebP, "h.webp"),
        ] {
            let spec = ExportSpec {
                format,
                ..ExportSpec::default()
            };
            let (a, b) = (d.join(name), d.join(format!("2{name}")));
            export_with_origin(&doc(None), &a, &spec, &opts(), &source(), &mut |_| Ok(())).unwrap();
            export_edited_elsewhere(&doc(None), &b, &spec);
            assert_ne!(
                std::fs::read(&a).unwrap(),
                std::fs::read(&b).unwrap(),
                "{name}: files should differ in metadata"
            );
            assert_eq!(pixel_hash(&a).unwrap(), pixel_hash(&b).unwrap(), "{name}");
        }
    }

    #[test]
    fn file_urls_become_paths() {
        assert_eq!(
            file_url_path("file:///Users/a/My%20Pictures/frame%20%231.tif"),
            Some(PathBuf::from("/Users/a/My Pictures/frame #1.tif"))
        );
        assert_eq!(
            file_url_path("file://localhost/tmp/a.jpg"),
            Some(PathBuf::from("/tmp/a.jpg"))
        );
        assert_eq!(file_url_path("https://example.com/a.jpg"), None);
        assert_eq!(
            file_url_path("file:///tmp/100%"),
            Some(PathBuf::from("/tmp/100%"))
        );
    }
}
