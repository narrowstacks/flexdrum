//! Contact sheets of library rolls: a 36-frame roll as a PDF that parses (cross-reference table,
//! pages, embedded JPEGs, the font), JPEG pages at the right size, the thumbnail stand-in for a
//! missing file, and a golden 6-frame sheet.
//!
//! Rewrite the golden image after an intended change with
//! `FLEXDRUM_BLESS=1 cargo test -p flexdrum-library --test contact_sheet`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use flexdrum_imaging::contact_sheet::{Layout, Paper, SheetFormat, SheetOptions};
use flexdrum_library::{Filter, Library, ScanRow, fixtures};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("flexdrum-sheet-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A library holding a roll of `frames` frames.
fn roll_library(tag: &str, frames: u32) -> (PathBuf, Library, Vec<ScanRow>) {
    let dir = temp_dir(tag);
    let scans = dir.join("scans");
    fixtures::write_roll(&scans, frames).unwrap();
    let lib = Library::open(&dir.join("library.sqlite")).unwrap();
    lib.import_paths(&[scans], 1_796_600_000, &mut |_, _, _| {})
        .unwrap();
    let rows = lib
        .scans(&Filter {
            roll: Some("R0000A050".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(rows.len(), frames as usize);
    (dir, lib, rows)
}

/// The objects of a PDF by number, checked against its cross-reference table.
fn parse_pdf(pdf: &[u8]) -> BTreeMap<usize, Vec<u8>> {
    assert!(pdf.starts_with(b"%PDF-1.4\n"));
    // The tail (startxref, the table, the trailer) is ASCII.
    let sx = pdf.windows(10).rposition(|w| w == b"startxref\n").unwrap();
    let tail = std::str::from_utf8(&pdf[sx..]).unwrap();
    assert!(tail.trim_end().ends_with("%%EOF"));
    let xref: usize = tail[10..].lines().next().unwrap().parse().unwrap();
    let table = std::str::from_utf8(&pdf[xref..]).unwrap();
    assert!(
        table.starts_with("xref\n0 "),
        "startxref points at the table"
    );
    let mut lines = table.lines().skip(1);
    let count: usize = lines.next().unwrap()[2..].parse().unwrap();
    let entries: Vec<&str> = lines.by_ref().take(count).collect();
    assert!(entries[0].starts_with("0000000000 65535 f"));
    assert!(table.contains(&format!("/Size {count}")));
    let mut objects = BTreeMap::new();
    for (id, e) in entries.iter().enumerate().skip(1) {
        assert_eq!(e.len(), 19, "entry {id}: {e:?}");
        let at: usize = e[..10].parse().unwrap();
        let head = format!("{id} 0 obj\n");
        assert!(
            pdf[at..].starts_with(head.as_bytes()),
            "object {id} at {at}"
        );
        let end = at + find(&pdf[at..], b"endobj\n").unwrap();
        objects.insert(id, pdf[at + head.len()..end].to_vec());
    }
    objects
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// The stream of an object and its declared /Length.
fn stream(obj: &[u8]) -> &[u8] {
    let s = find(obj, b"stream\n").unwrap() + 7;
    let e = find(obj, b"\nendstream").unwrap();
    let dict = String::from_utf8_lossy(&obj[..s]);
    let len: usize = dict.split("/Length ").nth(1).unwrap()
        [..dict.split("/Length ").nth(1).unwrap().find(' ').unwrap()]
        .parse()
        .unwrap();
    assert_eq!(len, e - s, "stream length");
    &obj[s..e]
}

fn inflate(data: &[u8]) -> Vec<u8> {
    use std::io::Read;
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(data)
        .read_to_end(&mut out)
        .unwrap();
    out
}

#[test]
fn a_36_frame_roll_exports_as_a_pdf_with_every_frame() {
    let (dir, lib, rows) = roll_library("pdf36", 36);
    let out = dir.join("roll.pdf");
    let mut calls = Vec::new();
    let rep = lib
        .export_contact_sheet(
            &rows,
            &out,
            SheetFormat::Pdf,
            &SheetOptions::default(),
            None,
            &mut |d, t| calls.push((d, t)),
        )
        .unwrap();
    assert_eq!(rep.frames, 36);
    assert!(rep.skipped.is_empty() && rep.from_thumbnails.is_empty());
    assert_eq!(rep.files, std::slice::from_ref(&out));
    assert_eq!(calls.first(), Some(&(0, 36)));
    assert_eq!(calls.last(), Some(&(36, 36)));

    let pdf = std::fs::read(&out).unwrap();
    let objects = parse_pdf(&pdf);
    let dicts: Vec<String> = objects
        .values()
        .map(|o| String::from_utf8_lossy(&o[..find(o, b"stream\n").unwrap_or(o.len())]).into())
        .collect();
    // One A4 page (36 frames in six strips of six).
    let pages: Vec<&String> = dicts
        .iter()
        .filter(|d| d.contains("/Type /Page "))
        .collect();
    assert_eq!(pages.len(), 1);
    assert!(
        pages[0].contains("/MediaBox [0 0 595.276 841.89]"),
        "{}",
        pages[0]
    );
    assert!(dicts.iter().any(|d| d.contains("/Count 1")));
    // Every frame is a JPEG that decodes, in the sRGB ICC color space.
    let mut images = 0;
    for (id, o) in &objects {
        let d = &dicts[id - 1];
        if d.contains("/Subtype /Image") {
            images += 1;
            assert!(d.contains("/Filter /DCTDecode"));
            let img =
                image::load_from_memory_with_format(stream(o), image::ImageFormat::Jpeg).unwrap();
            assert!(d.contains(&format!("/Width {} ", img.width())), "{d}");
            assert!(d.contains("/ColorSpace [/ICCBased 6 0 R]"));
        }
    }
    assert_eq!(images, 36);
    let icc = inflate(stream(&objects[&6]));
    assert_eq!(&icc[36..40], b"acsp");
    // The font is embedded whole.
    let font = inflate(stream(&objects[&5]));
    assert!(dicts[4].contains(&format!("/Length1 {}", font.len())));
    assert!(dicts[2].contains("/Subtype /TrueType") && dicts[2].contains("/WinAnsiEncoding"));
    // The page shows every frame number and the roll's details.
    let page_id = objects
        .keys()
        .find(|id| dicts[*id - 1].contains("/Type /Page "))
        .unwrap();
    let content = String::from_utf8(inflate(stream(&objects[&(page_id + 1)]))).unwrap();
    assert_eq!(content.matches(" Do Q").count(), 36);
    for n in 1..=36 {
        assert!(content.contains(&format!("({n}) Tj")), "frame {n}");
    }
    assert!(content.contains("(2026-050) Tj"));
    assert!(content.contains("Portra 400 at EI 800"));
    assert!(content.contains("Tram 28 at dusk"));
    assert!(content.contains("(****) Tj"), "frame 3's rating");
    assert!(content.contains("(Page 1 of 1) Tj"));
}

#[test]
fn jpeg_pages_are_numbered_and_sized_for_the_paper() {
    let (dir, lib, rows) = roll_library("jpeg", 13);
    let opts = SheetOptions {
        paper: Paper::Letter,
        layout: Layout::Medium120,
        ppi: 100.0,
        ..SheetOptions::default()
    };
    let out = dir.join("sheet.jpg");
    let rep = lib
        .export_contact_sheet(&rows, &out, SheetFormat::Jpeg, &opts, None, &mut |_, _| {})
        .unwrap();
    // 12 frames a page: two pages.
    assert_eq!(
        rep.files,
        [dir.join("sheet-1.jpg"), dir.join("sheet-2.jpg")]
    );
    for f in &rep.files {
        let bytes = std::fs::read(f).unwrap();
        let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg).unwrap();
        // US Letter at 100 ppi.
        assert_eq!((img.width(), img.height()), (850, 1100));
        // The sRGB profile is embedded.
        assert!(find(&bytes, b"ICC_PROFILE\0").is_some());
    }
}

#[test]
fn a_missing_file_is_drawn_from_its_thumbnail() {
    let (dir, lib, rows) = roll_library("missing", 3);
    std::fs::remove_file(&rows[1].path).unwrap();
    lib.verify().unwrap();
    let rows = lib
        .scans(&Filter {
            roll: Some("R0000A050".into()),
            ..Default::default()
        })
        .unwrap();
    assert!(rows[1].missing);
    let rep = lib
        .export_contact_sheet(
            &rows,
            &dir.join("s.pdf"),
            SheetFormat::Pdf,
            &SheetOptions::default(),
            None,
            &mut |_, _| {},
        )
        .unwrap();
    assert_eq!(rep.frames, 3);
    assert_eq!(rep.from_thumbnails, ["2026-050 #2"]);
}

#[test]
fn a_selection_across_rolls_is_titled_by_its_rolls() {
    let dir = temp_dir("mixed");
    let scans = dir.join("scans");
    fixtures::write_folder(&scans).unwrap();
    let lib = Library::open(&dir.join("library.sqlite")).unwrap();
    lib.import_paths(&[scans], 1_796_600_000, &mut |_, _, _| {})
        .unwrap();
    let rows = lib.scans(&Filter::default()).unwrap();
    let h = lib.sheet_header(&rows).unwrap();
    assert_eq!(h.title, "Contact sheet");
    assert_eq!(h.lines[0], "6 scans from 2 rolls: 2026-042, 2026-041");
    let rep = lib
        .export_contact_sheet(
            &rows,
            &dir.join("all.pdf"),
            SheetFormat::Pdf,
            &SheetOptions::default(),
            None,
            &mut |_, _| {},
        )
        .unwrap();
    assert_eq!(rep.frames, 6);
}

/// Mean absolute difference per sample, in 8-bit levels.
fn mean_diff(a: &image::RgbImage, b: &image::RgbImage) -> f64 {
    assert_eq!(a.dimensions(), b.dimensions());
    let sum: u64 = a
        .as_raw()
        .iter()
        .zip(b.as_raw())
        .map(|(x, y)| u64::from(x.abs_diff(*y)))
        .sum();
    sum as f64 / a.as_raw().len() as f64
}

#[test]
fn a_six_frame_sheet_matches_the_golden_image() {
    let (dir, lib, rows) = roll_library("golden", 6);
    let opts = SheetOptions {
        paper: Paper::Fit,
        ppi: 100.0,
        ..SheetOptions::default()
    };
    let out = dir.join("golden.jpg");
    lib.export_contact_sheet(&rows, &out, SheetFormat::Jpeg, &opts, None, &mut |_, _| {})
        .unwrap();
    let ours = image::open(&out).unwrap().to_rgb8();
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/contact-sheet-6.jpg");
    if std::env::var_os("FLEXDRUM_BLESS").is_some() {
        std::fs::create_dir_all(golden.parent().unwrap()).unwrap();
        std::fs::copy(&out, &golden).unwrap();
    }
    let want = image::open(&golden)
        .expect("golden image (FLEXDRUM_BLESS=1 writes it)")
        .to_rgb8();
    // The footer's date changes daily; compare everything above it.
    let h = ours.height() - 40;
    let crop = |i: &image::RgbImage| image::imageops::crop_imm(i, 0, 0, i.width(), h).to_image();
    let d = mean_diff(&crop(&ours), &crop(&want));
    assert!(d < 1.0, "mean difference {d:.3} levels");
}
