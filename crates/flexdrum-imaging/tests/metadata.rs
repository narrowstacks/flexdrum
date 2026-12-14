//! Roll metadata in every export format, read back with an independent EXIF reader
//! (`kamadak-exif`) and by finding the XMP packet and IPTC block in the file. macOS's ImageIO is
//! checked by hand with `tools/imageio-metadata.swift` (see the roadmap item).

use std::io::BufReader;
use std::path::PathBuf;

use exif::{In, Reader, Tag, Value};
use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::catalog::{Catalog, Development, FrameMeta, Place, Roll};
use flexdrum_imaging::document::{ExportOptions, Flavor, ScanDocument, SourceInfo};
use flexdrum_imaging::export::{ExportSpec, Format};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::settings::{ImageCorrection, ImageSetting, ScanMetadata};

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("fd-meta-it-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

fn catalog() -> Catalog {
    let roll = Roll {
        label: "2026-041".into(),
        camera: Some("Nikon F3".into()),
        lens: Some("Nikkor 50mm f/1.4".into()),
        format: Some("135".into()),
        stock: Some("Portra 400".into()),
        ei: Some(800),
        development: Development {
            lab: Some("Carmencita".into()),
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
        keywords: vec!["street".into()],
        ..Roll::new("")
    };
    let frame = FrameMeta {
        date: Some("2026-04-13 17:05:30".into()),
        caption: Some("Tram 28".into()),
        aperture: Some(5.6),
        shutter: Some("1/125".into()),
        ..FrameMeta::new(&roll, Some("12".into()))
    };
    Catalog { roll, frame }
}

fn doc(film_negative: bool) -> ScanDocument {
    let mut img = Image::new(64, 48);
    for (i, v) in img.data.iter_mut().enumerate() {
        *v = 2000 + ((i * 37) % 9000) as u16;
    }
    let meta = ScanMetadata {
        dpi: 3200.0,
        scanner: Some("Imacon Flextight 848".into()),
        ..Default::default()
    };
    let correction = if film_negative {
        ImageCorrection::color_negative()
    } else {
        ImageCorrection::positive()
    };
    let mut d = ScanDocument::new(
        img,
        3200.0,
        ImageSetting::new("Scan", correction),
        meta,
        SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM", flexdrum_imaging::document::SOFTWARE),
    );
    d.set_catalog(Some(&catalog()));
    d
}

fn read_exif(path: &PathBuf) -> exif::Exif {
    let f = std::fs::File::open(path).unwrap();
    Reader::new()
        .read_from_container(&mut BufReader::new(f))
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn text(e: &exif::Exif, tag: Tag) -> Option<String> {
    let f = e.get_field(tag, In::PRIMARY)?;
    match &f.value {
        Value::Ascii(v) => Some(String::from_utf8_lossy(v.first()?).into_owned()),
        _ => Some(f.display_value().to_string()),
    }
}

fn contains(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

#[test]
fn rendered_exports_carry_exif_xmp_and_iptc() {
    let d = doc(false);
    for (format, bits, name) in [
        (Format::Tiff, 16, "m.tif"),
        (Format::Jpeg, 8, "m.jpg"),
        (Format::Png, 16, "m.png"),
        (Format::WebP, 8, "m.webp"),
        (Format::Avif, 8, "m.avif"),
    ] {
        let path = temp(name);
        let spec = ExportSpec {
            format,
            bits,
            ..ExportSpec::default()
        };
        d.export(&path, &spec, &ExportOptions::default()).unwrap();
        let e = read_exif(&path);
        assert_eq!(text(&e, Tag::Make).as_deref(), Some("Nikon"), "{name}");
        assert_eq!(text(&e, Tag::Model).as_deref(), Some("Nikon F3"), "{name}");
        assert_eq!(
            text(&e, Tag::LensModel).as_deref(),
            Some("Nikkor 50mm f/1.4"),
            "{name}"
        );
        assert_eq!(
            text(&e, Tag::DateTimeOriginal).as_deref(),
            Some("2026:04:13 17:05:30"),
            "{name}"
        );
        assert_eq!(
            e.get_field(Tag::PhotographicSensitivity, In::PRIMARY)
                .and_then(|f| f.value.get_uint(0)),
            Some(800),
            "{name}"
        );
        assert_eq!(
            text(&e, Tag::ImageDescription).as_deref(),
            Some("Tram 28"),
            "{name}"
        );
        assert_eq!(
            text(&e, Tag::Artist).as_deref(),
            Some("A. Photographer"),
            "{name}"
        );
        assert!(
            text(&e, Tag::Copyright).is_some_and(|c| c.contains("2026")),
            "{name}"
        );
        assert_eq!(text(&e, Tag::FNumber).as_deref(), Some("5.6"), "{name}");
        assert_eq!(
            text(&e, Tag::ExposureTime).as_deref(),
            Some("1/125"),
            "{name}"
        );
        assert!(
            e.get_field(Tag::GPSLatitude, In::PRIMARY).is_none(),
            "{name}: GPS is opt-in"
        );
        let bytes = std::fs::read(&path).unwrap();
        // AVIF has EXIF only (ravif writes no XMP).
        if format != Format::Avif {
            for want in [
                "<AnalogExif:Film>Kodak Portra 400</AnalogExif:Film>",
                "<AnalogExif:ExposureNumber>12</AnalogExif:ExposureNumber>",
                "<AnalogExif:RollId>2026-041</AnalogExif:RollId>",
                "<flexdrum:FrameNumber>12</flexdrum:FrameNumber>",
                "<AnalogExif:Scanner>Hasselblad Flextight 848</AnalogExif:Scanner>",
            ] {
                assert!(contains(&bytes, want), "{name}: {want}");
            }
        }
        if matches!(format, Format::Tiff | Format::Jpeg) {
            // IPTC caption record 2:120.
            assert!(
                contains(&bytes, "\x1c\x02\x78\x00\x07Tram 28"),
                "{name}: IPTC"
            );
        }
        std::fs::remove_file(&path).ok();
    }
}

#[test]
fn gps_is_written_only_when_asked() {
    let d = doc(false);
    let path = temp("gps.jpg");
    let spec = ExportSpec {
        format: Format::Jpeg,
        gps: true,
        ..ExportSpec::default()
    };
    d.export(&path, &spec, &ExportOptions::default()).unwrap();
    let e = read_exif(&path);
    assert_eq!(
        text(&e, Tag::GPSLatitudeRef).as_deref(),
        Some("N"),
        "{:?}",
        e.fields().map(|f| f.tag).collect::<Vec<_>>()
    );
    assert_eq!(text(&e, Tag::GPSLongitudeRef).as_deref(), Some("W"));
    let lat = e.get_field(Tag::GPSLatitude, In::PRIMARY).unwrap();
    let Value::Rational(v) = &lat.value else {
        panic!("GPSLatitude {:?}", lat.value)
    };
    let deg = v[0].to_f64() + v[1].to_f64() / 60.0 + v[2].to_f64() / 3600.0;
    assert!((deg - 38.7223).abs() < 1e-5, "{deg}");
    assert!(contains(
        &std::fs::read(&path).unwrap(),
        "<exif:GPSLatitude>"
    ));
    std::fs::remove_file(&path).ok();
}

#[test]
fn dng_keeps_the_scanner_as_camera_and_the_roll_in_xmp() {
    let d = doc(true);
    let path = temp("m.dng");
    let spec = ExportSpec {
        format: Format::Dng,
        ..ExportSpec::default()
    };
    d.export(&path, &spec, &ExportOptions::default()).unwrap();
    let e = read_exif(&path);
    assert_eq!(text(&e, Tag::Make).as_deref(), Some("Hasselblad"));
    assert_eq!(text(&e, Tag::Model).as_deref(), Some("Flextight 848"));
    assert_eq!(
        text(&e, Tag::DateTimeOriginal).as_deref(),
        Some("2026:04:13 17:05:30")
    );
    assert!(
        e.get_field(Tag::PhotographicSensitivity, In::PRIMARY)
            .is_none()
    );
    assert!(e.get_field(Tag::LensModel, In::PRIMARY).is_none());
    let bytes = std::fs::read(&path).unwrap();
    for want in [
        "<flexdrum:Camera>Nikon F3</flexdrum:Camera>",
        "<flexdrum:Lens>Nikkor 50mm f/1.4</flexdrum:Lens>",
        "<flexdrum:ExposureIndex>800</flexdrum:ExposureIndex>",
        "<AnalogExif:Film>Kodak Portra 400</AnalogExif:Film>",
    ] {
        assert!(contains(&bytes, want), "{want}");
    }
    assert!(!contains(&bytes, "<tiff:Make>"));
    std::fs::remove_file(&path).ok();
}

#[test]
fn exports_without_a_roll_are_unchanged_and_strict_3f_drops_the_roll() {
    let mut d = doc(false);
    d.set_catalog(None);
    let path = temp("plain.jpg");
    d.export(
        &path,
        &ExportSpec {
            format: Format::Jpeg,
            ..ExportSpec::default()
        },
        &ExportOptions::default(),
    )
    .unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert!(!contains(&bytes, "Exif\0\0") && !contains(&bytes, "x:xmpmeta"));
    std::fs::remove_file(&path).ok();

    let d = doc(false);
    let (a, b) = (temp("roll.fff"), temp("strict.fff"));
    d.save(&a, Flavor::Flexdrum).unwrap();
    d.save(&b, Flavor::FlexColor).unwrap();
    assert_eq!(ScanDocument::open(&a).unwrap().catalog(), d.catalog());
    let strict = ScanDocument::open(&b).unwrap();
    assert_eq!(strict.catalog(), None);
    assert_eq!(
        strict.iptc, d.iptc,
        "the strict flavor keeps its IPTC as it was"
    );
    assert!(!contains(&std::fs::read(&b).unwrap(), "Nikon"));
    std::fs::remove_file(&a).ok();
    std::fs::remove_file(&b).ok();
}

fn bare_doc() -> ScanDocument {
    let mut d = doc(false);
    d.set_catalog(None);
    d
}

fn credit() -> flexdrum_imaging::metadata::Credit {
    flexdrum_imaging::metadata::Credit {
        byline: Some("D. Default".into()),
        copyright: Some("(c) Default".into()),
        keywords: vec!["scan".into(), "Street".into()],
    }
}

#[test]
fn the_default_credit_goes_into_exports_of_scans_without_a_roll() {
    let d = bare_doc();
    for (format, name) in [
        (Format::Tiff, "c.tif"),
        (Format::Jpeg, "c.jpg"),
        (Format::Png, "c.png"),
        (Format::WebP, "c.webp"),
    ] {
        let path = temp(name);
        let spec = ExportSpec {
            format,
            bits: 8,
            credit: credit(),
            ..ExportSpec::default()
        };
        d.export(&path, &spec, &ExportOptions::default()).unwrap();
        let e = read_exif(&path);
        assert_eq!(
            text(&e, Tag::Artist).as_deref(),
            Some("D. Default"),
            "{name}"
        );
        assert_eq!(
            text(&e, Tag::Copyright).as_deref(),
            Some("(c) Default"),
            "{name}"
        );
        let bytes = std::fs::read(&path).unwrap();
        for want in [
            "<rdf:li>D. Default</rdf:li>",
            "(c) Default</rdf:li>",
            "<rdf:li>scan</rdf:li>",
        ] {
            assert!(contains(&bytes, want), "{name}: {want}");
        }
        if matches!(format, Format::Tiff | Format::Jpeg) {
            // IPTC 2:80 by-line, 2:116 copyright, 2:25 keyword.
            assert!(contains(&bytes, "\x1c\x02\x50\x00\x0aD. Default"), "{name}");
            assert!(
                contains(&bytes, "\x1c\x02\x74\x00\x0b(c) Default"),
                "{name}"
            );
            assert!(contains(&bytes, "\x1c\x02\x19\x00\x04scan"), "{name}");
        }
        std::fs::remove_file(&path).ok();
    }
}

#[test]
fn the_roll_wins_over_the_default_credit_and_keywords_add_up() {
    let d = doc(false);
    let path = temp("w.jpg");
    let spec = ExportSpec {
        format: Format::Jpeg,
        credit: credit(),
        ..ExportSpec::default()
    };
    d.export(&path, &spec, &ExportOptions::default()).unwrap();
    let e = read_exif(&path);
    assert_eq!(text(&e, Tag::Artist).as_deref(), Some("A. Photographer"));
    let bytes = std::fs::read(&path).unwrap();
    assert!(!contains(&bytes, "D. Default"));
    // The roll's keyword stays, the defaults follow, a repeat in another case is dropped.
    assert!(contains(&bytes, "\x1c\x02\x19\x00\x06street"));
    assert!(contains(&bytes, "\x1c\x02\x19\x00\x04scan"));
    assert!(!contains(&bytes, "\x1c\x02\x19\x00\x06Street"));
    std::fs::remove_file(&path).ok();
}

#[test]
fn the_default_credit_goes_into_a_dng() {
    let d = bare_doc();
    let path = temp("c.dng");
    let spec = ExportSpec {
        format: Format::Dng,
        credit: credit(),
        ..ExportSpec::default()
    };
    d.export(&path, &spec, &ExportOptions::default()).unwrap();
    let e = read_exif(&path);
    assert_eq!(text(&e, Tag::Artist).as_deref(), Some("D. Default"));
    assert!(contains(
        &std::fs::read(&path).unwrap(),
        "<rdf:li>scan</rdf:li>"
    ));
    std::fs::remove_file(&path).ok();
}

#[test]
fn keywords_are_split_at_commas_and_deduplicated() {
    use flexdrum_imaging::metadata::parse_keywords;
    assert_eq!(
        parse_keywords(" street, Tram;night\n street ,, "),
        vec!["street", "Tram", "night"]
    );
    assert!(parse_keywords(" , ").is_empty());
}
