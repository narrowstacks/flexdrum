//! Round-trip editing: exports remember their source and setting, and updating one in place
//! keeps what other apps added (docs/roadmap/round-trip-editing.md).

use std::path::PathBuf;
use std::sync::Arc;

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::develop;
use flexdrum_imaging::document::{ExportOptions, ScanDocument, SourceInfo};
use flexdrum_imaging::export::{ExportSpec, Format};
use flexdrum_imaging::icc::{ColorOptions, GrayOutput, InputProfile, OutputSpace};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::metadata::FLEXDRUM_NS;
use flexdrum_imaging::roundtrip::{
    self, Origin, Render, SourceRef, export_with_origin, flexdrum_props, merge_xmp, pixel_hash,
    read_origin, update_export,
};
use flexdrum_imaging::settings::{ImageCorrection, ImageSetting, ScanMetadata};
use flexdrum_imaging::workflow::EngineKind;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("fd-roundtrip-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn doc() -> ScanDocument {
    let mut img = Image::new(64, 48);
    for (i, v) in img.data.iter_mut().enumerate() {
        *v = 2000 + ((i * 37) % 9000) as u16;
    }
    let meta = ScanMetadata {
        dpi: 3200.0,
        scanner: Some("Imacon Flextight 848".into()),
        ..Default::default()
    };
    ScanDocument::new(
        img,
        3200.0,
        ImageSetting::new("Scan", ImageCorrection::color_negative()),
        meta,
        SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM", flexdrum_imaging::document::SOFTWARE),
    )
}

/// The same scan with another look.
fn brighter(mut d: ScanDocument) -> ScanDocument {
    d.settings.current_mut().unwrap().correction.brightness = Some(40);
    d
}

fn source() -> SourceRef {
    SourceRef {
        scan: Some(42),
        hash: Some("ab".repeat(32)),
        data: Some("cd".repeat(32)),
        encoding: Some("sqrt16".into()),
        path: PathBuf::from("/archive/2026-041/frame 12.fff"),
    }
}

fn opts() -> ExportOptions {
    ExportOptions {
        color: Some(ColorOptions {
            rgb: OutputSpace::Srgb,
            gray: GrayOutput::Gamma22,
            input: Some(Arc::new(InputProfile::approximate())),
        }),
        ..ExportOptions::default()
    }
}

fn spec(format: Format) -> ExportSpec {
    ExportSpec {
        format,
        ..ExportSpec::default()
    }
}

/// What Lightroom's "Write XMP to files" adds: a rating and keywords, in the attribute form
/// Adobe's toolkit uses, next to a packet of its own.
const FOREIGN: &str = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Adobe XMP Core 7.0">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmlns:lr="http://ns.adobe.com/lightroom/1.0/"
    xmlns:fd="https://github.com/narrowstacks/flexdrum/ns/xmp/1.0/"
    xmp:Rating="5" fd:Exported="2020-01-01T00:00:00Z">
   <dc:subject><rdf:Bag><rdf:li>tram</rdf:li><rdf:li>lisbon</rdf:li></rdf:Bag></dc:subject>
   <lr:hierarchicalSubject><rdf:Bag><rdf:li>places|Lisbon</rdf:li></rdf:Bag></lr:hierarchicalSubject>
   <fd:SourcePath>/old/place.fff</fd:SourcePath>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#;

fn props(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn merge_replaces_only_flexdrum_properties() {
    let merged = merge_xmp(
        FOREIGN,
        &props(&[("SourcePath", "/new/path & more.fff"), ("RoundTrip", "1")]),
    )
    .unwrap();
    // Foreign properties are byte for byte as written.
    for keep in [
        r#"xmp:Rating="5""#,
        "<rdf:li>tram</rdf:li><rdf:li>lisbon</rdf:li>",
        "<rdf:li>places|Lisbon</rdf:li>",
        r#"x:xmptk="Adobe XMP Core 7.0""#,
        r#"<?xpacket end="w"?>"#,
    ] {
        assert!(merged.contains(keep), "lost {keep}:\n{merged}");
    }
    assert!(!merged.contains("/old/place.fff") && !merged.contains("2020-01-01"));
    let p = flexdrum_props(&merged).unwrap();
    assert_eq!(
        p,
        props(&[("SourcePath", "/new/path & more.fff"), ("RoundTrip", "1")])
    );
    // The namespace prefix of the old packet is reused, not declared twice.
    assert_eq!(merged.matches(FLEXDRUM_NS).count(), 1, "{merged}");
    // Merging nothing removes Flexdrum's properties and keeps the rest.
    let bare = merge_xmp(FOREIGN, &[]).unwrap();
    assert!(flexdrum_props(&bare).unwrap().is_empty());
    assert!(bare.contains(r#"xmp:Rating="5""#));
    assert!(merge_xmp("not xml <", &[]).is_err());
    assert!(merge_xmp("<a/>", &[]).is_err());
}

#[test]
fn every_embedding_format_records_its_origin() {
    let d = dir("origin");
    let doc = doc();
    for (format, name) in [
        (Format::Tiff, "a.tif"),
        (Format::Jpeg, "a.jpg"),
        (Format::Png, "a.png"),
        (Format::WebP, "a.webp"),
        (Format::Avif, "a.avif"),
    ] {
        let path = d.join(name);
        let sp = ExportSpec {
            long_edge: Some(32),
            ..spec(format)
        };
        let out =
            export_with_origin(&doc, &path, &sp, &opts(), &source(), &mut |_| Ok(())).unwrap();
        assert_eq!(out.size, (32, 24));
        assert_eq!(out.pixel_hash, pixel_hash(&path).unwrap(), "{name}");
        let o = read_origin(&path).unwrap_or_else(|| panic!("{name}: no origin"));
        assert_eq!(o.source, source(), "{name}");
        assert_eq!(o.setting.as_ref(), Some(&doc.current()), "{name}");
        assert_eq!(o.render.spec, sp, "{name}");
        assert_eq!(o.size, Some((32, 24)), "{name}");
        assert_eq!(o.render.rgb, OutputSpace::Srgb);
    }
    // Only AVIF needs the sidecar.
    assert!(roundtrip::sidecar_path(&d.join("a.avif")).is_file());
    assert!(!roundtrip::sidecar_path(&d.join("a.tif")).exists());
    assert!(!roundtrip::sidecar_path(&d.join("a.jpg")).exists());
    // A plain export has no origin.
    let plain = d.join("plain.jpg");
    doc.export(&plain, &spec(Format::Jpeg), &opts()).unwrap();
    assert!(read_origin(&plain).is_none());
    assert!(Origin::from_xmp("<x/>").is_none());
}

#[test]
fn update_refuses_a_new_size_and_keeps_the_file() {
    let d = dir("size");
    let path = d.join("s.jpg");
    let before = doc();
    export_with_origin(
        &before,
        &path,
        &spec(Format::Jpeg),
        &opts(),
        &source(),
        &mut |_| Ok(()),
    )
    .unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let o = read_origin(&path).unwrap();
    // Rotating the image swaps its sides; the export's size must not change.
    let mut rotated = doc();
    let turned = flexdrum_imaging::orient::Orient::of_setting(&rotated.current())
        .rotated(1)
        .apply_to(rotated.current());
    *rotated.settings.current_mut().unwrap() = turned;
    let err = update_export(
        &rotated,
        &path,
        &source(),
        &o.render,
        Some(input()),
        &mut |_| Ok(()),
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("size"), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let missing = d.join("none.jpg");
    assert!(
        update_export(
            &before,
            &missing,
            &source(),
            &o.render,
            Some(input()),
            &mut |_| Ok(())
        )
        .is_err()
    );
}

#[test]
fn updating_a_file_without_xmp_still_links_it() {
    // A plain export (no link) has no packet to keep; the update writes a fresh one.
    let d = dir("plain");
    let path = d.join("p.png");
    doc().export(&path, &spec(Format::Png), &opts()).unwrap();
    let render = Render::of(&spec(Format::Png), &opts());
    update_export(
        &brighter(doc()),
        &path,
        &source(),
        &render,
        Some(input()),
        &mut |_| Ok(()),
    )
    .unwrap();
    let o = read_origin(&path).unwrap();
    assert_eq!(o.source, source());
}

#[test]
fn an_oversized_setting_is_left_out_not_the_link() {
    let mut d0 = doc();
    // A setting too big for a JPEG's XMP packet.
    d0.settings.current_mut().unwrap().extra.insert(
        "FlexdrumBig".into(),
        plist::Value::String("x".repeat(60_000)),
    );
    let d = dir("big");
    let path = d.join("big.jpg");
    export_with_origin(
        &d0,
        &path,
        &spec(Format::Jpeg),
        &opts(),
        &source(),
        &mut |_| Ok(()),
    )
    .unwrap();
    let o = read_origin(&path).unwrap();
    assert!(o.setting.is_none());
    assert_eq!(o.source, source());
}

/// An export names the scanner profile its colors start from, and an update names the new one.
/// Print does not use it on a negative, so nothing is recorded.
#[test]
fn an_export_records_the_scanner_profile_it_used() {
    let d = dir("input-profile");
    let used = input().used();
    assert_eq!(used.sha256.len(), 64);
    let recorded = |path: &std::path::Path| {
        let props = flexdrum_props(&roundtrip::read_xmp(path).unwrap()).unwrap();
        let get = |k: &str| {
            props
                .iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.to_string())
        };
        (get("InputProfile"), get("InputProfileHash"))
    };
    for format in [Format::Tiff, Format::Jpeg, Format::Avif] {
        let path = d.join(format!("classic.{}", format.extension()));
        let (spec, opts) = (spec(format), opts());
        export_with_origin(&doc(), &path, &spec, &opts, &source(), &mut |_| Ok(())).unwrap();
        let want = (Some(used.name.clone()), Some(used.sha256.clone()));
        assert_eq!(recorded(&path), want, "{format:?}");
    }

    // The flat positive of the same negative starts from sRGB, also in an AVIF's sidecar.
    for format in [Format::Tiff, Format::Avif] {
        let path = d.join(format!("flat.{}", format.extension()));
        let flat = ExportSpec {
            flat: true,
            ..spec(format)
        };
        export_with_origin(&doc(), &path, &flat, &opts(), &source(), &mut |_| Ok(())).unwrap();
        assert_eq!(recorded(&path), (None, None), "flat {format:?}");
    }

    // A profile made from a target takes its place in an update.
    let icc = flexdrum_imaging::it8::SYNTHETIC_SCANNER
        .icc("My 848")
        .unwrap();
    let file = d.join("my.icc");
    std::fs::write(&file, icc).unwrap();
    let mine = Arc::new(InputProfile::from_file(&file).unwrap());
    let path = d.join(format!("classic.{}", Format::Jpeg.extension()));
    let render = Render::of(&spec(Format::Jpeg), &opts());
    update_export(
        &brighter(doc()),
        &path,
        &source(),
        &render,
        Some(mine.clone()),
        &mut |_| Ok(()),
    )
    .unwrap();
    let want = (Some("My 848".into()), Some(mine.used().sha256));
    assert_eq!(recorded(&path), want);

    let mut print = doc();
    let setting = print.settings.current_mut().unwrap();
    let image = print.image.load().unwrap();
    *setting = develop::fit(setting.clone(), EngineKind::Print, &image, true).unwrap();
    let path = d.join("print.jpg");
    export_with_origin(
        &print,
        &path,
        &spec(Format::Jpeg),
        &opts(),
        &source(),
        &mut |_| Ok(()),
    )
    .unwrap();
    assert_eq!(recorded(&path), (None, None));
}

fn input() -> Arc<InputProfile> {
    Arc::new(InputProfile::approximate())
}

fn no_temp_left(d: &std::path::Path) -> bool {
    std::fs::read_dir(d)
        .unwrap()
        .flatten()
        .all(|e| !e.file_name().to_string_lossy().contains("flexdrum-tmp"))
}

#[test]
fn a_failing_check_leaves_the_old_file_and_no_temp_file() {
    let d = dir("check-fails");
    let path = d.join("e.jpg");
    export_with_origin(
        &doc(),
        &path,
        &spec(Format::Jpeg),
        &opts(),
        &source(),
        &mut |_| Ok(()),
    )
    .unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let o = read_origin(&path).unwrap();
    let mut seen = None;
    let mut reject = |tmp: &std::path::Path| {
        seen = Some(tmp.to_path_buf());
        Err("bad write".to_string())
    };

    // An update, and a new export overwriting the file.
    let e = update_export(
        &brighter(doc()),
        &path,
        &source(),
        &o.render,
        Some(input()),
        &mut reject,
    )
    .unwrap_err();
    assert!(e.to_string().contains("bad write"), "{e}");
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert!(no_temp_left(&d));
    let e = export_with_origin(
        &brighter(doc()),
        &path,
        &spec(Format::Jpeg),
        &opts(),
        &source(),
        &mut reject,
    )
    .unwrap_err();
    assert!(e.to_string().contains("bad write"), "{e}");
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert!(no_temp_left(&d));
    // The check saw the temporary file, not the target.
    assert_ne!(seen.unwrap(), path);
}

#[test]
fn a_passing_check_replaces_the_file() {
    let d = dir("check-passes");
    let path = d.join("e.jpg");
    export_with_origin(
        &doc(),
        &path,
        &spec(Format::Jpeg),
        &opts(),
        &source(),
        &mut |_| Ok(()),
    )
    .unwrap();
    let before = pixel_hash(&path).unwrap();
    let o = read_origin(&path).unwrap();
    let mut checked = 0;
    let mut pass = |tmp: &std::path::Path| {
        checked += 1;
        assert!(tmp.is_file());
        Ok(())
    };
    update_export(
        &brighter(doc()),
        &path,
        &source(),
        &o.render,
        Some(input()),
        &mut pass,
    )
    .unwrap();
    assert_ne!(pixel_hash(&path).unwrap(), before);
    export_with_origin(
        &doc(),
        &path,
        &spec(Format::Jpeg),
        &opts(),
        &source(),
        &mut pass,
    )
    .unwrap();
    assert_eq!(pixel_hash(&path).unwrap(), before);
    assert_eq!(checked, 2);
    assert!(no_temp_left(&d));
}
