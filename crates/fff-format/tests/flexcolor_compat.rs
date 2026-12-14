//! Strict FlexColor 3F output: the writer checklist of docs/re/3f-format.md §12, checked rule by
//! rule on files we write, with a TIFF parser independent of `fff_format::tiff`. Plus checks
//! against a real FlexColor 3F when one is available:
//!
//!   FLEXDRUM_REAL_3F=/path/to/scan.fff cargo test -p fff-format --test flexcolor_compat
//!
//! The real file must be an untouched FlexColor 4.x scanner 3F (with tags 0xC519 and 0xB4C5).
//! Without the variable those tests return early.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use fff_format::document::{
    Flavor, SaveOptions, ScanDocument, SourceInfo, Uncorrected, flexcolor_preview_size,
};
use fff_format::image::Image;
use fff_format::settings::{
    self, ImageCorrection, ImageSetting, ScanMetadata, SettingsList, ToPlist,
};
use fff_format::tiff::ByteOrder;

const SHORT: u16 = 3;
const LONG: u16 = 4;
const RATIONAL: u16 = 5;
const BYTE: u16 = 1;

/// One IFD entry as stored: the value field holds the offset of out-of-line payloads.
#[derive(Clone, Debug)]
struct RawEntry {
    tag: u16,
    ty: u16,
    count: u32,
    field: [u8; 4],
}

impl RawEntry {
    fn size(&self) -> u64 {
        let unit = match self.ty {
            BYTE | 2 | 6 | 7 => 1,
            SHORT | 8 => 2,
            LONG | 9 | 11 => 4,
            _ => 8,
        };
        unit * u64::from(self.count)
    }
}

struct RawIfd {
    at: u64,
    entries: Vec<RawEntry>,
    next: u32,
}

/// A minimal big-endian classic TIFF reader for the contract checks.
struct Raw {
    f: File,
    len: u64,
    ifds: Vec<RawIfd>,
}

impl Raw {
    fn open(path: &Path) -> Raw {
        let mut f = File::open(path).unwrap();
        let len = f.metadata().unwrap().len();
        let mut head = [0u8; 8];
        f.read_exact(&mut head).unwrap();
        assert_eq!(&head[..4], b"MM\0\x2a", "rule 1: big-endian classic TIFF");
        let mut at = u32::from_be_bytes(head[4..8].try_into().unwrap());
        let mut raw = Raw {
            f,
            len,
            ifds: vec![],
        };
        while at != 0 {
            assert!(raw.ifds.len() < 8, "IFD chain loops");
            let b = raw.read(u64::from(at), 2);
            let n = u16::from_be_bytes([b[0], b[1]]) as usize;
            let b = raw.read(u64::from(at) + 2, n * 12 + 4);
            let entries = (0..n)
                .map(|i| {
                    let e = &b[i * 12..i * 12 + 12];
                    RawEntry {
                        tag: u16::from_be_bytes([e[0], e[1]]),
                        ty: u16::from_be_bytes([e[2], e[3]]),
                        count: u32::from_be_bytes(e[4..8].try_into().unwrap()),
                        field: e[8..12].try_into().unwrap(),
                    }
                })
                .collect();
            let next = u32::from_be_bytes(b[n * 12..n * 12 + 4].try_into().unwrap());
            raw.ifds.push(RawIfd {
                at: u64::from(at),
                entries,
                next,
            });
            at = next;
        }
        raw
    }

    fn read(&mut self, at: u64, n: usize) -> Vec<u8> {
        let mut b = vec![0; n];
        self.f.seek(SeekFrom::Start(at)).unwrap();
        self.f.read_exact(&mut b).unwrap();
        b
    }

    fn entry(&self, ifd: usize, tag: u16) -> RawEntry {
        self.ifds[ifd]
            .entries
            .iter()
            .find(|e| e.tag == tag)
            .unwrap_or_else(|| panic!("IFD{ifd} lacks tag {tag:#06x}"))
            .clone()
    }

    fn payload(&mut self, e: &RawEntry) -> Vec<u8> {
        let n = e.size() as usize;
        if n <= 4 {
            e.field[..n].to_vec()
        } else {
            self.read(u64::from(u32::from_be_bytes(e.field)), n)
        }
    }

    /// Numeric values of a SHORT or LONG entry.
    fn values(&mut self, ifd: usize, tag: u16) -> Vec<u32> {
        let e = self.entry(ifd, tag);
        let b = self.payload(&e);
        match e.ty {
            SHORT => b
                .chunks(2)
                .map(|c| u32::from(u16::from_be_bytes([c[0], c[1]])))
                .collect(),
            LONG => b
                .chunks(4)
                .map(|c| u32::from_be_bytes(c.try_into().unwrap()))
                .collect(),
            t => panic!("tag {tag:#06x} has type {t}"),
        }
    }

    fn value(&mut self, ifd: usize, tag: u16) -> u32 {
        let v = self.values(ifd, tag);
        assert_eq!(v.len(), 1, "tag {tag:#06x} count");
        v[0]
    }

    fn rational(&mut self, ifd: usize, tag: u16) -> (u32, u32) {
        let e = self.entry(ifd, tag);
        assert_eq!((e.ty, e.count), (RATIONAL, 1), "tag {tag:#06x}");
        let b = self.payload(&e);
        (
            u32::from_be_bytes(b[..4].try_into().unwrap()),
            u32::from_be_bytes(b[4..].try_into().unwrap()),
        )
    }
}

/// Tag and type of every IFD0 entry FlexColor 4.8.13 writes for a scan (real file, §14), in
/// order. 0xB4C5 only with maximum compatibility.
const IFD0_TAGS: [(u16, u16); 20] = [
    (0x00FE, LONG),
    (0x0100, SHORT),
    (0x0101, SHORT),
    (0x0102, SHORT),
    (0x0103, SHORT),
    (0x0106, SHORT),
    (0x0111, LONG),
    (0x0115, SHORT),
    (0x0116, LONG),
    (0x0117, LONG),
    (0x011A, RATIONAL),
    (0x011B, RATIONAL),
    (0x0128, SHORT),
    (0x83BB, LONG),
    (0x8568, LONG),
    (0x8649, BYTE),
    (0xB4C5, BYTE),
    (0xB4C7, BYTE),
    (0xC519, BYTE),
    (0xC51A, BYTE),
];

/// Tags of a FlexColor preview IFD (`WritePreviewImage` with mode RGB8 or RGB16).
const PREVIEW_TAGS: [(u16, u16); 13] = [
    (0x00FE, LONG),
    (0x0100, SHORT),
    (0x0101, SHORT),
    (0x0102, SHORT),
    (0x0103, SHORT),
    (0x0106, SHORT),
    (0x0111, LONG),
    (0x0115, SHORT),
    (0x0116, LONG),
    (0x0117, LONG),
    (0x011A, RATIONAL),
    (0x011B, RATIONAL),
    (0x0128, SHORT),
];

fn tag_types(ifd: &RawIfd) -> Vec<(u16, u16)> {
    ifd.entries.iter().map(|e| (e.tag, e.ty)).collect()
}

/// Checks every §12 rule on a strict file. `binary` says whether 0xB4C5 is expected.
fn check_contract(path: &Path, doc: &ScanDocument, binary: bool) {
    let mut f = Raw::open(path);
    let (w, h) = (doc.image.width() as u32, doc.image.height() as u32);

    // Rule 7 (chain): IFD0, IFD1, IFD2, then 0.
    assert_eq!(f.ifds.len(), 3, "three IFDs");
    assert_eq!(f.ifds[2].next, 0);

    // Rule 2: IFD0 entries sorted ascending, FlexColor's tag set and types, nothing else (no
    // PlanarConfiguration, Software or DateTime).
    let want: Vec<(u16, u16)> = IFD0_TAGS
        .iter()
        .copied()
        .filter(|(t, _)| binary || *t != 0xB4C5)
        .collect();
    assert_eq!(tag_types(&f.ifds[0]), want, "rule 2: IFD0 tags and types");
    for ifd in &f.ifds {
        assert!(ifd.entries.windows(2).all(|p| p[0].tag < p[1].tag));
    }
    assert_eq!(f.value(0, 0x00FE), 0);
    assert_eq!((f.value(0, 0x0100), f.value(0, 0x0101)), (w, h));
    assert_eq!(f.values(0, 0x0102), [16, 16, 16]);
    assert_eq!(f.value(0, 0x0103), 1);
    assert_eq!(f.value(0, 0x0106), 2);
    assert_eq!(f.value(0, 0x0115), 3);
    assert_eq!(f.value(0, 0x0116), h);
    assert_eq!(f.value(0, 0x0117), w * h * 6);
    assert_eq!(f.rational(0, 0x011A), (1_179_648, 16_384));
    assert_eq!(f.rational(0, 0x011B), (1_179_648, 16_384));
    assert_eq!(f.value(0, 0x0128), 1);

    // Rule 3: one strip of big-endian u16 samples with the two low bits zero.
    let strip = f.values(0, 0x0111);
    assert_eq!(strip.len(), 1, "one strip");
    let n = (w * h * 6).min(1 << 16) as usize;
    let px = f.read(u64::from(strip[0]), n);
    assert!(px.chunks(2).all(|s| s[1] & 3 == 0), "rule 3: 14-bit << 2");

    // Rule 4: XML settings, u32 length + plist, padded to a 400000-byte multiple, only
    // FlexColor's keys.
    let e = f.entry(0, 0xC519);
    assert_eq!(e.count % 400_000, 0, "rule 4: XML tag padding");
    let xml_tag = f.payload(&e);
    let len = u32::from_be_bytes(xml_tag[..4].try_into().unwrap()) as usize;
    assert!(len + 4 <= xml_tag.len());
    let list = SettingsList::from_xml(&xml_tag[4..4 + len]).unwrap();
    let plist::Value::Dictionary(top) = list.to_plist() else {
        unreachable!()
    };
    let keys: Vec<&str> = top.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        ["CurrentIx", "ImageSettings"],
        "rule 4: no Flexdrum keys"
    );
    assert!(xml_tag[4 + len..].iter().all(|b| *b == 0));

    // Optional 0xB4C5: the same list in binary, padded as FlexColor pads it.
    if binary {
        let e = f.entry(0, 0xB4C5);
        let bin_tag = f.payload(&e);
        let bytes = list.to_binary(ByteOrder::Big).unwrap();
        assert_eq!(e.count as usize, settings::binary_tag_size(bytes.len()));
        assert_eq!(&bin_tag[..bytes.len()], &bytes[..], "0xB4C5 matches 0xC519");
        assert!(bin_tag[bytes.len()..].iter().all(|b| *b == 0));
        let back = SettingsList::from_binary(ByteOrder::Big, &bin_tag).unwrap();
        assert_eq!(back.settings.len(), list.settings.len());
        assert_eq!(back.current_ix, list.current_ix);
    }

    // Rule 5: SourceInfo, u32 length then version 4 with device type 0 (scanner).
    let e = f.entry(0, 0xB4C7);
    let src = f.payload(&e);
    assert_eq!(
        u32::from_be_bytes(src[..4].try_into().unwrap()) as usize,
        src.len() - 4
    );
    assert_eq!(src[4], 4, "rule 5: SourceInfo version");
    assert_eq!(
        u16::from_be_bytes([src[6], src[7]]),
        0,
        "rule 5: device type"
    );

    // Rule 6: thumbnail, u16 3, w, h, RGB8, long side 300 (scans too small for a 300 px
    // preview keep the preview's size: we never upscale).
    let (pw, ph) = flexcolor_preview_size(w as usize, h as usize);
    let e = f.entry(0, 0xC51A);
    let th = f.payload(&e);
    let be16 = |i: usize| usize::from(u16::from_be_bytes([th[i], th[i + 1]]));
    let (tw, tht) = (be16(2), be16(4));
    assert_eq!(be16(0), 3);
    assert_eq!(
        tw.max(tht),
        pw.max(ph).min(300),
        "rule 6: thumbnail long side"
    );
    assert_eq!(th.len(), 6 + tw * tht * 3);

    // Rule 7: IFD1 RGB8 corrected preview (NewSubfileType 1), IFD2 RGB16 (NewSubfileType 0),
    // FlexColor's preview size, IFD2 samples `v*4 + (v >> 12)`.
    for (ifd, bits, nst) in [(1, 8, 1), (2, 16, 0)] {
        assert_eq!(
            tag_types(&f.ifds[ifd]),
            PREVIEW_TAGS,
            "IFD{ifd} tags and types"
        );
        assert_eq!(f.value(ifd, 0x00FE), nst);
        assert_eq!(
            (f.value(ifd, 0x0100), f.value(ifd, 0x0101)),
            (pw as u32, ph as u32),
            "IFD{ifd} size"
        );
        assert_eq!(f.values(ifd, 0x0102), [bits; 3]);
        assert_eq!(f.value(ifd, 0x0117), (pw * ph * 3) as u32 * bits / 8);
        assert_eq!(f.rational(ifd, 0x011A), (72, 1));
    }
    let at = f.value(2, 0x0111);
    let pv = f.read(u64::from(at), pw * ph * 6);
    assert!(
        pv.chunks(2)
            .map(|s| u16::from_be_bytes([s[0], s[1]]))
            .all(|v| v & 3 == v >> 14),
        "rule 7: IFD2 expands 14-bit to 16-bit"
    );

    // Rule 8: payloads and IFDs word aligned, inside the file, not overlapping.
    let mut spans = vec![];
    for i in 0..f.ifds.len() {
        let ifd = &f.ifds[i];
        spans.push((ifd.at, 2 + 12 * ifd.entries.len() as u64 + 4));
        for e in &ifd.entries {
            if e.size() > 4 {
                spans.push((u64::from(u32::from_be_bytes(e.field)), e.size()));
            }
        }
        let strip = (f.value(i, 0x0111), f.value(i, 0x0117));
        spans.push((u64::from(strip.0), u64::from(strip.1)));
    }
    spans.sort();
    for (at, n) in &spans {
        assert_eq!(at % 2, 0, "rule 8: offset {at} is odd");
        assert!(at + n <= f.len, "rule 8: data past the end");
    }
    for p in spans.windows(2) {
        assert!(p[0].0 + p[0].1 <= p[1].0, "rule 8: overlap at {}", p[1].0);
    }

    // FlexColor's size limits (§5.1): 32-bit offsets, under 2 GiB.
    assert!(f.len <= i32::MAX as u64);
}

fn out_dir(test: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("fd-compat-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A smooth synthetic scan with every channel different.
fn scan(w: usize, h: usize) -> Image {
    let mut img = Image::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 3;
            img.data[i] = (x * 16383 / w) as u16;
            img.data[i + 1] = (y * 16383 / h) as u16;
            img.data[i + 2] = ((x + y) * 8191 / (w + h)) as u16 + 4000;
        }
    }
    img
}

fn doc(w: usize, h: usize, c: ImageCorrection) -> ScanDocument {
    ScanDocument::new(
        scan(w, h),
        3200.0,
        ImageSetting::new("Scan", c),
        ScanMetadata {
            dpi: 3200.0,
            ..Default::default()
        },
        SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM", "fff-format test"),
    )
}

#[test]
fn strict_files_follow_the_writer_checklist() {
    let dir = out_dir("checklist");
    let cases = [
        ("pos", 1700, 900, ImageCorrection::positive()),
        ("neg", 640, 1210, ImageCorrection::color_negative()),
        ("bw", 301, 333, ImageCorrection::bw_negative()),
    ];
    for (name, w, h, c) in cases {
        let d = doc(w, h, c);
        for binary in [false, true] {
            let p = dir.join(format!("{name}-{binary}.fff"));
            d.write_3f(
                &p,
                Flavor::FlexColor,
                SaveOptions {
                    binary_settings: binary,
                    ..Default::default()
                },
                &Uncorrected,
            )
            .unwrap();
            check_contract(&p, &d, binary);
            // Both tags decode to the settings that were saved.
            let back = ScanDocument::open(&p).unwrap();
            assert_eq!(back.settings.settings[0].name.as_deref(), Some("Scan"));
            std::fs::remove_file(&p).unwrap();
        }
    }
    // The Flexdrum flavor never writes 0xB4C5.
    let p = dir.join("ours.fff");
    let d = doc(200, 100, ImageCorrection::positive());
    d.write_3f(
        &p,
        Flavor::Flexdrum,
        SaveOptions {
            binary_settings: true,
            ..Default::default()
        },
        &Uncorrected,
    )
    .unwrap();
    let f = Raw::open(&p);
    assert!(f.ifds[0].entries.iter().all(|e| e.tag != 0xB4C5));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn strict_binary_settings_decode() {
    let dir = out_dir("binary");
    let mut c = ImageCorrection::color_negative();
    c.shadow = Some(vec![448, 448, 4352, 8832]);
    c.usm_amount = Some(-60);
    let d = doc(400, 300, c);
    let p = dir.join("b.fff");
    d.write_3f(
        &p,
        Flavor::FlexColor,
        SaveOptions {
            binary_settings: true,
            ..Default::default()
        },
        &Uncorrected,
    )
    .unwrap();
    let t = fff_format::tiff::TiffFile::open(&p).unwrap();
    let bin = &t.ifds[0]
        .get(fff_format::tiff::tag::SETTINGS_BINARY)
        .unwrap()
        .bytes;
    let list = SettingsList::from_binary(ByteOrder::Big, bin).unwrap();
    let cb = &list.settings[0].correction;
    assert_eq!(cb.shadow4(), [448, 448, 4352, 8832]);
    assert_eq!((cb.usm_amount, cb.film_type), (Some(-60), Some(1)));
    std::fs::remove_dir_all(&dir).ok();
}

/// The owner's real FlexColor 3F, when `FLEXDRUM_REAL_3F` names one.
fn real_file() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("FLEXDRUM_REAL_3F")?);
    if p.is_file() {
        Some(p)
    } else {
        eprintln!("FLEXDRUM_REAL_3F does not name a file; skipping");
        None
    }
}

/// (XML settings list, raw 0xB4C5 tag) of the real file.
fn real_settings(f: &mut Raw) -> (SettingsList, Vec<u8>) {
    let e = f.entry(0, 0xC519);
    let xml = f.payload(&e);
    let len = u32::from_be_bytes(xml[..4].try_into().unwrap()) as usize;
    let list = SettingsList::from_xml(&xml[4..4 + len]).unwrap();
    let e = f.entry(0, 0xB4C5);
    (list, f.payload(&e))
}

/// Re-encoding the settings FlexColor stored as XML reproduces its binary tag byte for byte,
/// padding included; so does re-encoding the decoded binary tag.
#[test]
fn real_file_binary_settings_reencode_exactly() {
    let Some(p) = real_file() else { return };
    let mut f = Raw::open(&p);
    let (xml_list, bin) = real_settings(&mut f);
    let mut ours = xml_list.to_binary(ByteOrder::Big).unwrap();
    ours.resize(settings::binary_tag_size(ours.len()), 0);
    assert_eq!(ours.len(), bin.len());
    let first = ours.iter().zip(&bin).position(|(a, b)| a != b);
    assert_eq!(first, None, "first differing byte of 0xB4C5");

    let bin_list = SettingsList::from_binary(ByteOrder::Big, &bin).unwrap();
    let mut again = bin_list.to_binary(ByteOrder::Big).unwrap();
    again.resize(bin.len(), 0);
    assert!(again == bin, "binary decode and encode is exact");
}

/// Every key decoded from the binary tag has the value the XML tag has.
#[test]
fn real_file_binary_and_xml_settings_agree() {
    let Some(p) = real_file() else { return };
    let mut f = Raw::open(&p);
    let (xml_list, bin) = real_settings(&mut f);
    let bin_list = SettingsList::from_binary(ByteOrder::Big, &bin).unwrap();
    assert_eq!(bin_list.current_ix, xml_list.current_ix);
    assert_eq!(bin_list.settings.len(), xml_list.settings.len());
    fn subset(path: &str, a: &plist::Value, b: &plist::Value) {
        match (a, b) {
            (plist::Value::Dictionary(a), plist::Value::Dictionary(b)) => {
                for (k, v) in a {
                    let w = b.get(k).unwrap_or_else(|| panic!("XML lacks {path}/{k}"));
                    subset(&format!("{path}/{k}"), v, w);
                }
            }
            (plist::Value::Array(a), plist::Value::Array(b)) => {
                assert_eq!(a.len(), b.len(), "{path}");
                for (i, (v, w)) in a.iter().zip(b).enumerate() {
                    subset(&format!("{path}[{i}]"), v, w);
                }
            }
            _ => assert_eq!(a, b, "{path}"),
        }
    }
    for (a, b) in bin_list.settings.iter().zip(&xml_list.settings) {
        subset("", &a.to_plist(), &b.to_plist());
    }
}

/// FlexColor's preview size rule and our strict IFD0 layout against the real file.
#[test]
fn real_file_previews_and_tags_match_the_strict_rules() {
    let Some(p) = real_file() else { return };
    let mut f = Raw::open(&p);
    let (w, h) = (f.value(0, 0x0100), f.value(0, 0x0101));
    let (pw, ph) = flexcolor_preview_size(w as usize, h as usize);
    for ifd in [1, 2] {
        assert_eq!(
            (f.value(ifd, 0x0100), f.value(ifd, 0x0101)),
            (pw as u32, ph as u32),
            "IFD{ifd}"
        );
        assert_eq!(tag_types(&f.ifds[ifd]), PREVIEW_TAGS, "IFD{ifd}");
    }
    assert_eq!(tag_types(&f.ifds[0]), IFD0_TAGS);
    let (_, bin) = real_settings(&mut f);
    assert_eq!(bin.len(), 200_000);
}
