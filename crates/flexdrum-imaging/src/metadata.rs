//! Roll and frame metadata in exported files (docs/roadmap/roll-cataloging-and-metadata.md):
//! EXIF, XMP and IPTC-IIM, built from a scan's [`Catalog`] and placed by each format's writer.
//!
//! Where each value goes:
//! * EXIF: Make and Model are the camera that took the picture (Make is the first word of the
//!   camera name), LensModel, DateTimeOriginal, ISOSpeedRatings (the exposure index), FNumber,
//!   ExposureTime, ImageDescription (the caption), Artist, Copyright; GPS only when asked for.
//! * XMP: Dublin Core (description, subject, creator, rights), `xmp:Rating`, `photoshop:DateCreated`,
//!   the `tiff:`/`exif:`/`exifEX:` mirrors of the EXIF values, `Iptc4xmpCore:Location`, the
//!   AnalogExif namespace (`http://analogexif.sourceforge.net/ns#`, the one film-specific schema
//!   with any uptake: film, film maker, roll id, exposure number, developer, process, lab,
//!   scanner), and Flexdrum's own namespace for what has no other home (roll id and label, frame
//!   number, stock type, box speed, EI, push/pull, development temperature, dates, notes).
//! * IPTC-IIM for older readers: caption, keywords, by-line, copyright, date created.
//!
//! The scanner is never the camera: rendered exports name it in `AnalogExif:Scanner`. A DNG keeps
//! the scanner in Make, Model and UniqueCameraModel, because raw editors pick color profiles and
//! defaults by those tags; the film camera, lens and speed go to XMP only there (Flexdrum's
//! namespace), so an editor never mistakes a scan for a camera raw of a Nikon F3 at ISO 800.

use crate::ScanDocumentExt;
use crate::catalog::{Catalog, Resolved};
use crate::document::{SOFTWARE, ScanDocument, provenance_json};
use crate::provenance::ProfileUsed;
use crate::stocks::{self, StockDb};
use crate::tiff::{ByteOrder, Entry, tag, ty};

/// Flexdrum's XMP namespace and prefix.
pub const FLEXDRUM_NS: &str = "https://github.com/narrowstacks/flexdrum/ns/xmp/1.0/";
pub const ANALOGEXIF_NS: &str = "http://analogexif.sourceforge.net/ns#";

mod exif_tag {
    pub const EXPOSURE_TIME: u16 = 0x829A;
    pub const F_NUMBER: u16 = 0x829D;
    pub const ISO: u16 = 0x8827;
    pub const EXIF_VERSION: u16 = 0x9000;
    pub const DATE_TIME_ORIGINAL: u16 = 0x9003;
    pub const LENS_MODEL: u16 = 0xA434;
}

/// What every export is credited with, from Settings: the roll's own values win, these fill in
/// what it leaves out (FlexColor's "Default IPTC Info"), and the keywords are added to the
/// roll's and frame's.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Credit {
    pub byline: Option<String>,
    pub copyright: Option<String>,
    pub keywords: Vec<String>,
}

impl Credit {
    pub fn is_empty(&self) -> bool {
        self.byline.is_none() && self.copyright.is_none() && self.keywords.is_empty()
    }

    fn apply(&self, f: &mut Resolved) {
        let fill = |slot: &mut Option<String>, v: &Option<String>| {
            if slot.is_none() {
                slot.clone_from(v);
            }
        };
        fill(&mut f.photographer, &self.byline);
        fill(&mut f.copyright, &self.copyright);
        for k in &self.keywords {
            if !f.keywords.iter().any(|x| x.eq_ignore_ascii_case(k)) {
                f.keywords.push(k.clone());
            }
        }
    }
}

/// Splits typed keywords at commas, semicolons and line breaks, dropping blanks and repeats.
pub fn parse_keywords(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for k in text.split([',', ';', '\n']) {
        let k = k.trim();
        if !k.is_empty() && !out.iter().any(|x| x.eq_ignore_ascii_case(k)) {
            out.push(k.to_string());
        }
    }
    out
}

/// Everything an export writes about the picture besides pixels and color.
#[derive(Clone, Debug)]
pub struct ExportMeta {
    pub frame: Resolved,
    /// Write GPS coordinates (opt-in, off by default).
    pub gps: bool,
    /// The scanner's maker and model ("Hasselblad", "Flextight 848").
    pub scanner: (String, String),
    /// Provenance JSON, written to ImageDescription when there is no caption.
    pub provenance: Option<String>,
    /// The scanner profile the export's colors start from.
    pub input: Option<ProfileUsed>,
    /// Round-trip properties for Flexdrum's XMP namespace (source scan, setting, choices).
    pub round: Vec<(&'static str, String)>,
    /// An existing XMP packet to keep: only the `flexdrum:` properties of it are replaced.
    pub merge_into: Option<String>,
}

/// The scanner's maker and model from the scan's metadata, with any "Hasselblad "/"Imacon "
/// prefix moved out of the model.
pub fn scanner_make_model(doc: &ScanDocument) -> (String, String) {
    let model = doc
        .settings
        .metadata
        .as_ref()
        .and_then(|m| m.scanner.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Flextight 848".into());
    let model = ["Hasselblad ", "Imacon "]
        .iter()
        .fold(model.as_str(), |m, p| m.strip_prefix(p).unwrap_or(m))
        .to_string();
    ("Hasselblad".into(), model)
}

impl ExportMeta {
    /// The metadata of `doc`'s roll and frame, or `None` when the scan has no roll.
    pub fn of(doc: &ScanDocument, gps: bool) -> Option<ExportMeta> {
        let db = stocks::shared();
        ExportMeta::with_stocks(doc, gps, &db)
    }

    pub fn with_stocks(doc: &ScanDocument, gps: bool, db: &StockDb) -> Option<ExportMeta> {
        let c: Catalog = doc.catalog()?;
        Some(ExportMeta {
            frame: c.resolve(Some(db)),
            gps,
            scanner: scanner_make_model(doc),
            provenance: provenance_json(doc, None),
            input: None,
            round: Vec::new(),
            merge_into: None,
        })
    }

    /// `meta` with `credit` applied; a scan without a roll gets metadata when there is a credit.
    pub fn credited(
        meta: Option<ExportMeta>,
        doc: &ScanDocument,
        gps: bool,
        credit: &Credit,
    ) -> Option<ExportMeta> {
        if credit.is_empty() {
            return meta;
        }
        let mut m = meta.unwrap_or_else(|| ExportMeta {
            frame: Resolved::default(),
            gps,
            scanner: scanner_make_model(doc),
            provenance: provenance_json(doc, None),
            input: None,
            round: Vec::new(),
            merge_into: None,
        });
        credit.apply(&mut m.frame);
        Some(m)
    }

    /// [`ExportMeta::of`] for an export that may be linked to its source: a linked export has
    /// metadata (its XMP carries the link) even when the scan has no roll.
    pub(crate) fn for_export(
        doc: &ScanDocument,
        gps: bool,
        link: Option<&crate::roundtrip::Link>,
    ) -> Option<ExportMeta> {
        let mut m = ExportMeta::of(doc, gps);
        if let Some(l) = link {
            let m = m.get_or_insert_with(|| ExportMeta {
                frame: Resolved::default(),
                gps,
                scanner: scanner_make_model(doc),
                provenance: provenance_json(doc, None),
                input: None,
                round: Vec::new(),
                merge_into: None,
            });
            m.round = l.origin.props();
            m.merge_into = l.existing_xmp.clone();
        }
        m
    }

    /// Records the scanner profile that the export of `doc` uses. A scan with no provenance gets
    /// no ImageDescription for it, which photo apps show as the caption: XMP has the profile.
    pub(crate) fn with_input(mut self, doc: &ScanDocument, input: Option<&ProfileUsed>) -> Self {
        if self.provenance.is_some() {
            self.provenance = provenance_json(doc, input);
        }
        self.input = input.cloned();
        self
    }

    fn coordinates(&self) -> Option<(f64, f64)> {
        self.frame
            .location
            .as_ref()
            .and_then(|l| l.coordinates())
            .filter(|_| self.gps)
    }

    /// ImageDescription: the caption, else the provenance JSON as exports without a roll carry.
    pub fn description(&self) -> Option<String> {
        self.frame.caption.clone().or(self.provenance.clone())
    }

    /// IFD0 tags and the Exif and GPS child IFDs for a TIFF-structured file. `raw` (DNG) keeps
    /// the camera out of Make, Model and the Exif IFD. XMP and IPTC are included as tags 700 and
    /// 33723 when `embed` is set (TIFF and DNG files), left out for EXIF blobs (JPEG, PNG, WebP,
    /// AVIF carry them elsewhere).
    pub fn tiff_entries(
        &self,
        o: ByteOrder,
        raw: bool,
        embed: bool,
    ) -> (Vec<Entry>, Vec<(u16, Vec<Entry>)>) {
        let f = &self.frame;
        let mut ifd0 = Vec::new();
        if let Some(d) = self.description() {
            ifd0.push(Entry::ascii(tag::IMAGE_DESCRIPTION, &d));
        }
        if !raw && let Some((make, model)) = f.camera_make_model() {
            ifd0.push(Entry::ascii(tag::MAKE, &make));
            ifd0.push(Entry::ascii(tag::MODEL, &model));
        }
        if let Some(a) = &f.photographer {
            ifd0.push(Entry::ascii(tag::ARTIST, a));
        }
        if let Some(c) = &f.copyright {
            ifd0.push(Entry::ascii(tag::COPYRIGHT, c));
        }
        if embed {
            ifd0.push(Entry::bytes(tag::XMP, ty::BYTE, self.xmp(raw).into_bytes()));
            if !raw && let Some(iptc) = self.iptc() {
                let mut longs = iptc;
                longs.resize(longs.len().div_ceil(4) * 4, 0);
                ifd0.push(Entry::bytes(tag::IPTC, ty::LONG, longs));
            }
        }

        let mut exif = vec![Entry::bytes(
            exif_tag::EXIF_VERSION,
            ty::UNDEFINED,
            b"0232".to_vec(),
        )];
        if let Some(d) = &f.date {
            exif.push(Entry::ascii(exif_tag::DATE_TIME_ORIGINAL, &d.exif()));
        }
        if !raw {
            if let Some(ei) = f.ei {
                exif.push(Entry::shorts(o, exif_tag::ISO, &[ei.min(65535) as u16]));
            }
            if let Some(a) = f.aperture {
                exif.push(Entry::rational(
                    o,
                    exif_tag::F_NUMBER,
                    (a * 10.0).round() as u32,
                    10,
                ));
            }
            if let Some((n, d)) = f.shutter {
                exif.push(Entry::rational(o, exif_tag::EXPOSURE_TIME, n, d));
            }
            if let Some(l) = &f.lens {
                exif.push(Entry::ascii(exif_tag::LENS_MODEL, l));
            }
        }
        let mut children = vec![(tag::EXIF_IFD, exif)];
        if let Some((lat, lon)) = self.coordinates() {
            let dms = |v: f64| {
                let v = v.abs();
                let d = v.trunc();
                let m = ((v - d) * 60.0).trunc();
                let s = ((v - d) * 60.0 - m) * 60.0;
                [
                    (d as u32, 1),
                    (m as u32, 1),
                    ((s * 1000.0).round() as u32, 1000),
                ]
            };
            children.push((
                tag::GPS_IFD,
                vec![
                    Entry::bytes(0, ty::BYTE, vec![2, 3, 0, 0]),
                    Entry::ascii(1, if lat < 0.0 { "S" } else { "N" }),
                    Entry::rationals(o, 2, &dms(lat)),
                    Entry::ascii(3, if lon < 0.0 { "W" } else { "E" }),
                    Entry::rationals(o, 4, &dms(lon)),
                ],
            ));
        }
        (ifd0, children)
    }

    /// A standalone EXIF block (TIFF header, IFD0, Exif and GPS IFDs), little-endian: the payload
    /// of JPEG's APP1 after `Exif\0\0`, PNG's eXIf, WebP's EXIF chunk and AVIF's Exif item.
    pub fn exif_block(&self) -> Vec<u8> {
        let o = ByteOrder::Little;
        let (mut ifd0, children) = self.tiff_entries(o, false, false);
        ifd0.push(Entry::ascii(tag::SOFTWARE, SOFTWARE));
        serialize_tiff(o, ifd0, children)
    }

    /// The XMP packet (UTF-8). `raw`: DNG, where camera, lens and speeds stay out of the
    /// `tiff:`/`exif:` properties that raw editors read as the capture device's.
    pub fn xmp(&self, raw: bool) -> String {
        let f = &self.frame;
        let mut x = Xmp::default();
        if let Some(c) = &f.caption {
            x.alt("dc:description", c);
        }
        x.list("dc:subject", "Bag", &f.keywords);
        if let Some(p) = &f.photographer {
            x.list("dc:creator", "Seq", std::slice::from_ref(p));
        }
        if let Some(c) = &f.copyright {
            x.alt("dc:rights", c);
        }
        x.prop("xmp:CreatorTool", SOFTWARE);
        if let Some(r) = f.rating {
            x.prop("xmp:Rating", &r.to_string());
        }
        if let Some(d) = &f.date {
            x.prop("photoshop:DateCreated", &d.iso());
            x.prop("exif:DateTimeOriginal", &d.iso());
        }
        if !raw {
            if let Some((make, model)) = f.camera_make_model() {
                x.prop("tiff:Make", &make);
                x.prop("tiff:Model", &model);
            }
            if let Some(l) = &f.lens {
                x.prop("exifEX:LensModel", l);
            }
            if let Some(ei) = f.ei {
                x.list("exif:ISOSpeedRatings", "Seq", &[ei.to_string()]);
            }
            if let Some(a) = f.aperture {
                x.prop("exif:FNumber", &format!("{}/10", (a * 10.0).round() as u32));
            }
            if let Some((n, d)) = f.shutter {
                x.prop("exif:ExposureTime", &format!("{n}/{d}"));
            }
        }
        if let Some(name) = f.location.as_ref().and_then(|l| l.name.as_ref()) {
            x.prop("Iptc4xmpCore:Location", name);
        }
        if let Some((lat, lon)) = self.coordinates() {
            let coord = |v: f64, pos: char, neg: char| {
                let a = v.abs();
                let d = a.trunc();
                format!(
                    "{},{:.6}{}",
                    d as u32,
                    (a - d) * 60.0,
                    if v < 0.0 { neg } else { pos }
                )
            };
            x.prop("exif:GPSVersionID", "2.3.0.0");
            x.prop("exif:GPSLatitude", &coord(lat, 'N', 'S'));
            x.prop("exif:GPSLongitude", &coord(lon, 'E', 'W'));
        }

        // AnalogExif.
        if let Some(l) = &f.roll_label {
            x.prop("AnalogExif:RollId", l);
        }
        if let Some(n) = f.exposure_number() {
            x.prop("AnalogExif:ExposureNumber", &n.to_string());
        }
        if let Some(s) = &f.stock_name {
            x.prop("AnalogExif:Film", s);
        }
        if let Some(s) = &f.stock {
            x.prop("AnalogExif:FilmMaker", &s.maker);
            if !s.short.is_empty() {
                x.prop("AnalogExif:FilmAlias", &s.short);
            }
        }
        if let Some(fmt) = &f.format {
            x.prop("AnalogExif:FilmType", fmt);
        }
        let d = &f.development;
        for (k, v) in [
            ("AnalogExif:Developer", &d.developer),
            ("AnalogExif:DevelopProcess", &d.process),
            ("AnalogExif:DeveloperDilution", &d.dilution),
            ("AnalogExif:DevelopTime", &d.time),
            ("AnalogExif:Lab", &d.lab),
        ] {
            if let Some(v) = v {
                x.prop(k, v);
            }
        }
        x.prop("AnalogExif:ScannerMaker", &self.scanner.0);
        x.prop(
            "AnalogExif:Scanner",
            &format!("{} {}", self.scanner.0, self.scanner.1),
        );
        x.prop("AnalogExif:ScannerSoftware", SOFTWARE);

        // Flexdrum.
        x.prop("flexdrum:RollId", &f.roll_id);
        if let Some(l) = &f.roll_label {
            x.prop("flexdrum:RollLabel", l);
        }
        if let Some(n) = &f.frame_no {
            x.prop("flexdrum:FrameNumber", n);
        }
        if raw {
            if let Some(c) = &f.camera {
                x.prop("flexdrum:Camera", c);
            }
            if let Some(l) = &f.lens {
                x.prop("flexdrum:Lens", l);
            }
            if let Some(a) = f.aperture {
                x.prop("flexdrum:FNumber", &a.to_string());
            }
            if let Some((n, d)) = f.shutter {
                x.prop("flexdrum:ExposureTime", &format!("{n}/{d}"));
            }
        }
        if let Some(s) = &f.stock {
            x.prop("flexdrum:StockType", s.kind.label());
        }
        if let Some(v) = f.iso_box {
            x.prop("flexdrum:BoxISO", &v.to_string());
        }
        if let Some(v) = f.ei {
            x.prop("flexdrum:ExposureIndex", &v.to_string());
        }
        if let Some(p) = d.push_pull.filter(|p| *p != 0.0) {
            x.prop("flexdrum:PushPull", &format!("{p:+}"));
        }
        if let Some(t) = d.temp_c {
            x.prop("flexdrum:DevelopTemperature", &format!("{t} C"));
        }
        if let Some(w) = &f.developed {
            x.prop("flexdrum:Developed", &w.iso());
        }
        if let Some(w) = &f.shot_from {
            x.prop("flexdrum:ShotFrom", &w.iso());
        }
        if let Some(w) = &f.shot_to {
            x.prop("flexdrum:ShotTo", &w.iso());
        }
        if let Some(n) = &f.roll_notes {
            x.prop("flexdrum:RollNotes", n);
        }
        if let Some(n) = &f.frame_notes {
            x.prop("flexdrum:FrameNotes", n);
        }
        if f.caption.is_some()
            && let Some(p) = &self.provenance
        {
            x.prop("flexdrum:Provenance", p);
        }
        if let Some(i) = &self.input {
            x.prop("flexdrum:InputProfile", &i.name);
            x.prop("flexdrum:InputProfileHash", &i.sha256);
        }
        for (k, v) in &self.round {
            x.prop(&format!("flexdrum:{k}"), v);
        }
        let packet = x.packet();
        match &self.merge_into {
            Some(old) => crate::roundtrip::flexdrum_props(&packet)
                .and_then(|props| crate::roundtrip::merge_xmp(old, &props))
                .unwrap_or(packet),
            None => packet,
        }
    }

    /// IPTC-IIM records (UTF-8): caption, keywords, by-line, copyright, date created. `None`
    /// when there is nothing to write.
    pub fn iptc(&self) -> Option<Vec<u8>> {
        let f = &self.frame;
        let mut out = vec![0x1C, 1, 90, 0, 3, 0x1B, 0x25, 0x47];
        out.extend([0x1C, 2, 0, 0, 2, 0, 4]);
        let start = out.len();
        let mut put = |dataset: u8, value: &str, max: usize| {
            let v = truncate(value, max);
            out.extend([0x1C, 2, dataset]);
            out.extend((v.len() as u16).to_be_bytes());
            out.extend(v.as_bytes());
        };
        for k in &f.keywords {
            put(25, k, 64);
        }
        if let Some(d) = &f.date {
            put(55, &d.iptc_date(), 8);
        }
        if let Some(p) = &f.photographer {
            put(80, p, 32);
        }
        if let Some(c) = &f.copyright {
            put(116, c, 128);
        }
        if let Some(c) = &f.caption {
            put(120, c, 2000);
        }
        (out.len() > start).then_some(out)
    }
}

/// The longest prefix of `s` of at most `max` bytes that ends on a character boundary.
fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// A Photoshop image resource block (8BIM 0x0404) around IPTC data, for JPEG's APP13.
pub fn photoshop_iptc(iptc: &[u8]) -> Vec<u8> {
    let mut out = b"Photoshop 3.0\0".to_vec();
    out.extend(b"8BIM");
    out.extend(0x0404u16.to_be_bytes());
    out.extend([0, 0]);
    out.extend((iptc.len() as u32).to_be_bytes());
    out.extend(iptc);
    if iptc.len() % 2 == 1 {
        out.push(0);
    }
    out
}

/// An in-memory TIFF structure without pixels: header, child IFDs, then IFD0 with the pointers.
fn serialize_tiff(o: ByteOrder, mut ifd0: Vec<Entry>, children: Vec<(u16, Vec<Entry>)>) -> Vec<u8> {
    let mut buf: Vec<u8> = if o == ByteOrder::Little {
        b"II".to_vec()
    } else {
        b"MM".to_vec()
    };
    buf.extend(o.u16(42));
    buf.extend([0; 4]);
    for (pointer, entries) in children {
        let at = directory(&mut buf, o, entries);
        ifd0.push(Entry::longs(o, pointer, &[at]));
    }
    let at = directory(&mut buf, o, ifd0);
    buf[4..8].copy_from_slice(&o.u32(at));
    buf
}

fn directory(buf: &mut Vec<u8>, o: ByteOrder, mut entries: Vec<Entry>) -> u32 {
    entries.sort_by_key(|e| e.tag);
    entries.dedup_by_key(|e| e.tag);
    let align = |buf: &mut Vec<u8>| {
        if buf.len() % 2 == 1 {
            buf.push(0);
        }
    };
    let mut values = Vec::with_capacity(entries.len());
    for e in &entries {
        if e.bytes.len() <= 4 {
            let mut v = e.bytes.clone();
            v.resize(4, 0);
            values.push(v);
        } else {
            align(buf);
            values.push(o.u32(buf.len() as u32).to_vec());
            buf.extend(&e.bytes);
        }
    }
    align(buf);
    let at = buf.len() as u32;
    buf.extend(o.u16(entries.len() as u16));
    for (e, v) in entries.iter().zip(values) {
        buf.extend(o.u16(e.tag));
        buf.extend(o.u16(e.ty));
        buf.extend(o.u32(e.count));
        buf.extend(v);
    }
    buf.extend([0; 4]);
    at
}

/// Builds the properties of one `rdf:Description`.
#[derive(Default)]
struct Xmp {
    body: String,
}

impl Xmp {
    fn prop(&mut self, name: &str, value: &str) {
        self.body
            .push_str(&format!("   <{name}>{}</{name}>\n", escape(value)));
    }

    fn alt(&mut self, name: &str, value: &str) {
        self.body.push_str(&format!(
            "   <{name}><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></{name}>\n",
            escape(value)
        ));
    }

    fn list(&mut self, name: &str, kind: &str, values: &[String]) {
        if values.is_empty() {
            return;
        }
        let items: String = values
            .iter()
            .map(|v| format!("<rdf:li>{}</rdf:li>", escape(v)))
            .collect();
        self.body.push_str(&format!(
            "   <{name}><rdf:{kind}>{items}</rdf:{kind}></{name}>\n"
        ));
    }

    fn packet(self) -> String {
        let ns = [
            ("dc", "http://purl.org/dc/elements/1.1/"),
            ("xmp", "http://ns.adobe.com/xap/1.0/"),
            ("photoshop", "http://ns.adobe.com/photoshop/1.0/"),
            ("tiff", "http://ns.adobe.com/tiff/1.0/"),
            ("exif", "http://ns.adobe.com/exif/1.0/"),
            ("exifEX", "http://cipa.jp/exif/1.0/"),
            (
                "Iptc4xmpCore",
                "http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/",
            ),
            ("AnalogExif", ANALOGEXIF_NS),
            ("flexdrum", FLEXDRUM_NS),
        ];
        let decl: String = ns
            .iter()
            .map(|(p, u)| format!("\n    xmlns:{p}=\"{u}\""))
            .collect();
        format!(
            "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
             <x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"{SOFTWARE}\">\n \
             <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  \
             <rdf:Description rdf:about=\"\"{decl}>\n{}  </rdf:Description>\n \
             </rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>",
            self.body
        )
    }
}

pub(crate) fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            '\t' => out.push('\t'),
            // Control characters are not allowed in XML 1.0.
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::catalog::{Development, FrameMeta, Place, Roll};

    /// A scan on a roll with every field the writers use.
    pub(crate) fn cataloged_document() -> ScanDocument {
        let mut doc = crate::document::test_document();
        let roll = Roll {
            label: "2026-041".into(),
            camera: Some("Nikon F3".into()),
            lens: Some("Nikkor 50mm f/1.4".into()),
            format: Some("135".into()),
            stock: Some("Portra 400".into()),
            ei: Some(800),
            development: Development {
                lab: Some("Lab & Co <Lisbon>".into()),
                push_pull: Some(1.0),
                ..Default::default()
            },
            shot_from: Some("2026-04-12".into()),
            location: Some(Place {
                name: Some("Lisbon".into()),
                lat: Some(38.7223),
                lon: Some(-9.1393),
            }),
            photographer: Some("A. Photographer".into()),
            copyright: Some("(c) 2026 A. Photographer".into()),
            keywords: vec!["street".into(), "tram".into()],
            notes: "Rainy week".into(),
            ..Roll::new("")
        };
        let frame = FrameMeta {
            date: Some("2026-04-13 17:05:30".into()),
            caption: Some("Tram 28, Graça".into()),
            aperture: Some(5.6),
            shutter: Some("1/125".into()),
            rating: Some(4),
            ..FrameMeta::new(&roll, Some("12".into()))
        };
        doc.set_catalog(Some(&Catalog { roll, frame }));
        doc
    }

    pub(crate) fn meta(gps: bool) -> ExportMeta {
        ExportMeta::with_stocks(&cataloged_document(), gps, &StockDb::built_in()).unwrap()
    }

    #[test]
    fn xmp_is_well_formed_and_carries_the_roll() {
        let x = meta(false).xmp(false);
        for want in [
            "<tiff:Make>Nikon</tiff:Make>",
            "<tiff:Model>Nikon F3</tiff:Model>",
            "<exifEX:LensModel>Nikkor 50mm f/1.4</exifEX:LensModel>",
            "<exif:ISOSpeedRatings><rdf:Seq><rdf:li>800</rdf:li></rdf:Seq>",
            "<exif:DateTimeOriginal>2026-04-13T17:05:30</exif:DateTimeOriginal>",
            "<rdf:li xml:lang=\"x-default\">Tram 28, Graça</rdf:li>",
            "<rdf:Bag><rdf:li>street</rdf:li><rdf:li>tram</rdf:li></rdf:Bag>",
            "<AnalogExif:Film>Kodak Portra 400</AnalogExif:Film>",
            "<AnalogExif:RollId>2026-041</AnalogExif:RollId>",
            "<AnalogExif:ExposureNumber>12</AnalogExif:ExposureNumber>",
            "<AnalogExif:Lab>Lab &amp; Co &lt;Lisbon&gt;</AnalogExif:Lab>",
            "<AnalogExif:Scanner>Hasselblad Flextight 848</AnalogExif:Scanner>",
            "<flexdrum:FrameNumber>12</flexdrum:FrameNumber>",
            "<flexdrum:PushPull>+1</flexdrum:PushPull>",
            "<Iptc4xmpCore:Location>Lisbon</Iptc4xmpCore:Location>",
            "<xmp:Rating>4</xmp:Rating>",
        ] {
            assert!(x.contains(want), "missing {want} in\n{x}");
        }
        assert!(!x.contains("GPS"), "GPS is opt-in");
        assert_well_formed(&x);
        let raw = meta(true).xmp(true);
        assert!(!raw.contains("tiff:Make") && !raw.contains("ISOSpeedRatings"));
        assert!(raw.contains("<flexdrum:Camera>Nikon F3</flexdrum:Camera>"));
        assert!(raw.contains("<exif:GPSLatitude>38,43.338"));
        assert!(
            raw.contains("<exif:GPSLongitude>9,8.358") && raw.contains("W</exif:GPSLongitude>")
        );
        assert_well_formed(&raw);
    }

    /// Every element opened is closed in order (a tiny check, no XML crate needed).
    fn assert_well_formed(x: &str) {
        let mut stack: Vec<String> = Vec::new();
        let mut rest = x;
        while let Some(i) = rest.find('<') {
            rest = &rest[i + 1..];
            let end = rest.find('>').unwrap();
            let t = &rest[..end];
            rest = &rest[end + 1..];
            if t.starts_with('?') || t.ends_with('/') {
                continue;
            }
            let name = t.split_whitespace().next().unwrap();
            match name.strip_prefix('/') {
                Some(n) => assert_eq!(stack.pop().as_deref(), Some(n), "{x}"),
                None => stack.push(name.to_string()),
            }
        }
        assert!(stack.is_empty(), "{stack:?}");
    }

    #[test]
    fn iptc_records_are_well_formed() {
        let iptc = meta(false).iptc().unwrap();
        let mut at = 0;
        let mut seen = Vec::new();
        while at < iptc.len() {
            assert_eq!(iptc[at], 0x1C);
            let (rec, ds) = (iptc[at + 1], iptc[at + 2]);
            let n = u16::from_be_bytes([iptc[at + 3], iptc[at + 4]]) as usize;
            seen.push((
                rec,
                ds,
                String::from_utf8_lossy(&iptc[at + 5..at + 5 + n]).to_string(),
            ));
            at += 5 + n;
        }
        assert_eq!(at, iptc.len());
        let get = |d: u8| {
            seen.iter()
                .filter(|s| s.0 == 2 && s.1 == d)
                .map(|s| s.2.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(get(25), ["street", "tram"]);
        assert_eq!(get(55), ["20260413"]);
        assert_eq!(get(120), ["Tram 28, Graça"]);
        assert_eq!(truncate("aé", 2), "a");
    }
}
