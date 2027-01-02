//! Golden reference tests: how closely the classic engine reproduces FlexColor's own output, and
//! whether a strict re-save keeps a 3F file's structure.
//!
//! * `synthetic_*` run in a normal `cargo test` on a generated 3F set (nothing is committed).
//! * `real_files_*` read every 3F in `$FLEXDRUM_GOLDEN_DIR` and only run with `-- --ignored`:
//!
//!   FLEXDRUM_GOLDEN_DIR=~/scans cargo test -p flexdrum-imaging --test golden -- --ignored --nocapture
//!
//!   The report goes to `$FLEXDRUM_GOLDEN_OUT/golden.csv` (default: `out/golden/` in the repo,
//!   which is git-ignored). Real scans are private: never copy them into the repo.
//!
//! The comparison follows `flexctl inspect --compare`: render IFD2 (uncorrected preview) the way
//! the FlexColor that wrote the file made IFD1 (`flexcolor_preview::reproduce`: the classic engine
//! with the stored setting, as the closest of FlexColor's own previews) and compare with IFD1
//! (FlexColor's corrected preview) in 8-bit levels. A single-directory RGB16 file without
//! FlexColor tags gets a structure check only. It contributes no preview error samples.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::document::{Flavor, ScanDocument, SourceInfo};
use flexdrum_imaging::export::Format;
use flexdrum_imaging::flexcolor_preview;
use flexdrum_imaging::image::Image;
use flexdrum_imaging::settings::{ImageCorrection, ImageSetting, ScanMetadata};
use flexdrum_imaging::tiff::{TiffFile, tag};
use flexdrum_imaging::verify;

/// Fails the run when any file's mean error (8-bit levels) exceeds this. With unsharp mask ported
/// the owner's first real file (FlexColor for Mac) is at 0.02 to 0.04 (p99 1, max 1); the owner's
/// FlexColor for Windows files are at 0.07 to 0.09 through Windows ICM (docs/re/image-pipeline.md
/// §W).
const MAX_MEAN: f64 = 0.1;

/// An on-screen preview reproduced without the color management that made it (a Windows file
/// without Windows ICM, or a file edited in FlexColor for Mac) is only held to this: Little CMS
/// evaluates the input profile a level or two away. Unedited Mac files do not pass
/// as on-screen ones: on the 7 tried, that version is 5 levels or more away in some channel.
const MAX_MEAN_APPROXIMATE: f64 = 2.5;

/// Structural differences we know a strict re-save still has (see roadmap item
/// flexcolor-3f-compatibility). They are reported but do not fail the run; anything else does.
/// Remove entries as they are fixed.
const KNOWN_GAPS: &[&str] = &[
    // FlexColor's binary settings: the layout has unconfirmed fields (DotColor bytes, curve
    // trailers, profile references), so a byte-exact writer is not possible yet.
    "IFD0 lost tags 0xb4c5",
];

/// Tag numbers of every IFD (offsets and values are deliberately not compared).
fn tag_sets(t: &TiffFile) -> Vec<BTreeSet<u16>> {
    t.ifds
        .iter()
        .map(|i| i.entries.iter().map(|e| e.tag).collect())
        .collect()
}

/// Differences between a file and its strict re-save: tag sets per IFD and the stored settings.
/// Our own provenance (the `Flexdrum` metadata) is dropped by a strict save, so it is ignored.
fn structure_diff(
    original: &TiffFile,
    doc: &ScanDocument,
    resaved: &Path,
) -> Result<Vec<String>, String> {
    let mut diffs = Vec::new();
    let saved = TiffFile::open(resaved).map_err(|e| e.to_string())?;
    let (a, b) = (tag_sets(original), tag_sets(&saved));
    if a.len() != b.len() {
        diffs.push(format!("IFD count {} vs {}", a.len(), b.len()));
    }
    for (i, (x, y)) in a.iter().zip(&b).enumerate() {
        let lost: Vec<_> = x.difference(y).map(|t| format!("{t:#06x}")).collect();
        let added: Vec<_> = y.difference(x).map(|t| format!("{t:#06x}")).collect();
        if !lost.is_empty() {
            diffs.push(format!("IFD{i} lost tags {}", lost.join(",")));
        }
        if !added.is_empty() {
            diffs.push(format!("IFD{i} added tags {}", added.join(",")));
        }
    }
    let saved_doc = ScanDocument::open(resaved).map_err(|e| e.to_string())?;
    if doc.settings.current_ix != saved_doc.settings.current_ix {
        diffs.push("current setting index changed".into());
    }
    if doc.settings.settings != saved_doc.settings.settings {
        diffs.push("settings changed".into());
    }
    Ok(diffs)
}

struct Report {
    name: String,
    preview: Option<Preview>,
}

struct Preview {
    size: (usize, usize),
    stats: [flexcolor_preview::ChannelError; 3],
    structure: Vec<String>,
    /// How FlexColor's preview was reproduced: its flavor, and why not exactly when it is not.
    how: String,
    exact: bool,
}

fn is_candidate(p: &Path) -> bool {
    // macOS stores metadata in AppleDouble sidecars on some volumes.
    if p.file_name()
        .is_some_and(|name| name.as_encoded_bytes().starts_with(b"._"))
    {
        return false;
    }
    matches!(
        p.extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("3f" | "fff" | "tif" | "tiff")
    )
}

/// Re-saving a scan in Photoshop can leave only the full-size 16-bit RGB TIFF.
fn check_single_image(path: &Path, file: &TiffFile) -> Result<(), String> {
    let first = &file.ifds[0];
    if [
        tag::SETTINGS_XML,
        tag::SETTINGS_BINARY,
        tag::SETTINGS_LEGACY,
        tag::THUMBNAIL,
        tag::THUMBNAIL_LEGACY,
        tag::SOURCE_INFO,
    ]
    .iter()
    .any(|&tag| first.get(tag).is_some())
    {
        return Err("3F tags present but both preview directories are missing".into());
    }
    let order = file.order;
    if first.uint(order, tag::PHOTOMETRIC) != Some(2)
        || first.uint(order, tag::SAMPLES_PER_PIXEL) != Some(3)
        || first.uints(order, tag::BITS_PER_SAMPLE).as_deref() != Some(&[16, 16, 16])
    {
        return Err("expected a 16-bit RGB scan".into());
    }
    let (width, height) = verify::check_written(path, Format::Tiff)?;
    // The offsets may be in the file even if the byte counts cannot cover the image.
    const TILE_BYTE_COUNTS: u16 = 325;
    let counts = first
        .u64s(order, tag::STRIP_BYTE_COUNTS)
        .or_else(|| first.u64s(order, TILE_BYTE_COUNTS))
        .ok_or("missing TIFF byte counts")?;
    if counts.is_empty() || counts.contains(&0) {
        return Err("empty TIFF image data".into());
    }
    if first.uint(order, tag::COMPRESSION).unwrap_or(1) == 1 {
        let expected = (u64::from(width) * u64::from(height))
            .checked_mul(6)
            .ok_or("RGB16 image size overflow")?;
        let stored = counts
            .into_iter()
            .try_fold(0_u64, u64::checked_add)
            .ok_or("TIFF byte count overflow")?;
        if stored < expected {
            return Err("short uncompressed RGB16 image".into());
        }
    }
    Ok(())
}

/// A broken or incomplete pair of previews is a failure, never a structure-only result.
fn check_file(path: &Path, tmp: &Path) -> Result<Report, String> {
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    let original = TiffFile::open(path).map_err(|e| e.to_string())?;
    if original.ifds.len() == 1 {
        check_single_image(path, &original)?;
        return Ok(Report {
            name,
            preview: None,
        });
    }
    let (theirs, uncorrected) = ScanDocument::read_previews(path).map_err(|e| e.to_string())?;
    // The strict save loads the original pixels once. Comparing the previews and
    // checking the settings do not need to keep the full image in memory.
    let doc = ScanDocument::open_unloaded(path).map_err(|e| e.to_string())?;
    let ours =
        flexcolor_preview::reproduce(&doc, &uncorrected, &theirs).map_err(|e| e.to_string())?;
    let stats = ours.comparison.channels;
    let how = match &ours.note {
        Some(n) => format!("{}, {n}", ours.flavor.label()),
        None => ours.flavor.label().into(),
    };

    let resaved = tmp.join("resave.3f");
    doc.save(&resaved, Flavor::FlexColor)
        .map_err(|e| e.to_string())?;
    let structure = structure_diff(&original, &doc, &resaved);
    std::fs::remove_file(&resaved).ok();
    Ok(Report {
        name,
        preview: Some(Preview {
            size: (theirs.width, theirs.height),
            stats,
            structure: structure?,
            how,
            exact: ours.exact,
        }),
    })
}

fn csv(reports: &[Report]) -> String {
    let mut s = String::from(
        "file,preview_w,preview_h,mean_r,mean_g,mean_b,p99_r,p99_g,p99_b,max_r,max_g,max_b,structure\n",
    );
    for report in reports {
        let name = report.name.replace('"', "'");
        let Some(r) = &report.preview else {
            // Leave the two preview dimensions and nine error metrics empty.
            let _ = writeln!(
                s,
                "\"{name}\",{}\"structure only (no previews)\"",
                ",".repeat(11)
            );
            continue;
        };
        let st = &r.stats;
        let _ = writeln!(
            s,
            "\"{}\",{},{},{:.3},{:.3},{:.3},{},{},{},{},{},{},\"{}\"",
            name,
            r.size.0,
            r.size.1,
            st[0].mean,
            st[1].mean,
            st[2].mean,
            st[0].p99,
            st[1].p99,
            st[2].p99,
            st[0].max,
            st[1].max,
            st[2].max,
            if r.structure.is_empty() {
                "ok".into()
            } else {
                r.structure.join("; ")
            }
        );
    }
    s
}

fn print(reports: &[Report]) {
    for report in reports {
        let Some(r) = &report.preview else {
            println!("{} (structure only, no previews)", report.name);
            continue;
        };
        let st = &r.stats;
        println!(
            "{} ({}): {}x{}  mean R {:.2} G {:.2} B {:.2} | p99 {}/{}/{} | max {}/{}/{} | structure {}",
            report.name,
            r.how,
            r.size.0,
            r.size.1,
            st[0].mean,
            st[1].mean,
            st[2].mean,
            st[0].p99,
            st[1].p99,
            st[2].p99,
            st[0].max,
            st[1].max,
            st[2].max,
            if r.structure.is_empty() {
                "ok".into()
            } else {
                r.structure.join("; ")
            }
        );
    }
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("flexdrum-golden-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn write_report(dir: &Path, out: &Path, tmp: &Path) -> Result<Vec<Report>, String> {
    let mut errors = Vec::new();
    let mut files = Vec::new();
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in entries {
        let path = match entry {
            Ok(entry) => entry.path(),
            Err(e) => {
                errors.push(format!("{}: {e}", dir.display()));
                continue;
            }
        };
        if is_candidate(&path) {
            match path.metadata() {
                Ok(meta) if meta.is_file() => files.push(path),
                Ok(_) => {}
                Err(e) => errors.push(format!("{}: {e}", path.display())),
            }
        }
    }
    files.sort();

    let mut reports = Vec::new();
    for file in files {
        match check_file(&file, tmp) {
            Ok(report) => reports.push(report),
            Err(e) => errors.push(format!("{}: {e}", file.display())),
        }
    }

    print(&reports);
    let path = out.join("golden.csv");
    std::fs::create_dir_all(out)
        .and_then(|_| std::fs::write(&path, csv(&reports)))
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    println!("wrote {}", path.display());

    if errors.is_empty() {
        Ok(reports)
    } else {
        Err(errors.join("\n"))
    }
}

#[test]
#[ignore = "needs FLEXDRUM_GOLDEN_DIR with real 3F files"]
fn real_files_match_flexcolor() {
    let Some(dir) = std::env::var_os("FLEXDRUM_GOLDEN_DIR").map(PathBuf::from) else {
        eprintln!("FLEXDRUM_GOLDEN_DIR is not set; skipping");
        return;
    };
    let out = std::env::var_os("FLEXDRUM_GOLDEN_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out/golden"));
    let tmp = scratch("real");
    let result = write_report(&dir, &out, &tmp);
    std::fs::remove_dir_all(tmp).ok();
    let reports = result.unwrap_or_else(|errors| panic!("{errors}"));

    assert!(
        reports.iter().any(|report| report.preview.is_some()),
        "no comparable 3F previews in {}",
        dir.display()
    );
    for report in &reports {
        let Some(r) = &report.preview else { continue };
        for (c, s) in r.stats.iter().enumerate() {
            let max = if r.exact {
                MAX_MEAN
            } else {
                MAX_MEAN_APPROXIMATE
            };
            assert!(
                s.mean <= max,
                "{} ({}): channel {c} mean {:.2} exceeds {max}",
                report.name,
                r.how,
                s.mean
            );
        }
        let new: Vec<_> = r
            .structure
            .iter()
            .filter(|d| !KNOWN_GAPS.contains(&d.as_str()))
            .collect();
        assert!(new.is_empty(), "{}: {new:?}", report.name);
    }
}

/// A small gradient scan with colour variation, saved with the stored setting in FlexColor's layout.
fn synthetic(path: &Path, correction: ImageCorrection, w: usize, h: usize) {
    let mut img = Image::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let u = x as f64 / (w - 1) as f64;
            let v = y as f64 / (h - 1) as f64;
            let px = [
                600.0 + 14000.0 * u * u,
                500.0 + 13000.0 * v,
                800.0 + 9000.0 * (0.5 * u + 0.5 * v),
            ];
            for (c, p) in px.iter().enumerate() {
                img.row_mut(y)[x * 3 + c] = *p as u16;
            }
        }
    }
    let meta = ScanMetadata {
        format_version: 1,
        encoding: "sqrt16".into(),
        dpi: 3200.0,
        software: "golden-test".into(),
        ..Default::default()
    };
    let doc = ScanDocument::new(
        img,
        3200.0,
        ImageSetting::new("Golden", correction),
        meta,
        SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM", flexdrum_imaging::document::SOFTWARE),
    );
    doc.save(path, Flavor::FlexColor).unwrap();
}

#[test]
fn synthetic_report_skips_sidecars_and_keeps_readable_scans_on_error() {
    let tmp = scratch("mixed");
    let dir = tmp.join("scans");
    let out = tmp.join("out");
    std::fs::create_dir(&dir).unwrap();
    synthetic(&dir.join("scan.fff"), ImageCorrection::positive(), 96, 64);
    for name in ["._scan.fff", "a.3f", "z.tiff"] {
        std::fs::write(dir.join(name), b"not a TIFF").unwrap();
    }

    let errors = write_report(&dir, &out, &tmp)
        .err()
        .expect("unreadable scans must fail the run");
    assert!(!errors.contains("._scan.fff"), "{errors}");
    assert!(
        errors.contains("a.3f") && errors.contains("z.tiff"),
        "{errors}"
    );
    let text = std::fs::read_to_string(out.join("golden.csv")).unwrap();
    assert_eq!(text.lines().count(), 2);
    assert!(text.lines().nth(1).unwrap().starts_with("\"scan.fff\","));
    std::fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn synthetic_set_matches_and_round_trips() {
    let tmp = scratch("synthetic");
    let cases = [
        ("positive.3f", ImageCorrection::positive()),
        ("negative.3f", ImageCorrection::color_negative()),
        ("bw.3f", ImageCorrection::bw_negative()),
    ];
    let mut reports = Vec::new();
    for (name, c) in cases {
        let p = tmp.join(name);
        synthetic(&p, c, 96, 64);
        let r = check_file(&p, &tmp).unwrap_or_else(|e| panic!("{name}: {e}"));
        reports.push(r);
    }
    std::fs::remove_dir_all(&tmp).ok();

    // Our own writer produced both IFDs, so the classic engine must agree with itself, and the
    // report formatting must round-trip.
    for report in &reports {
        let r = report
            .preview
            .as_ref()
            .expect("synthetic scan has previews");
        for s in &r.stats {
            assert!(s.mean <= MAX_MEAN, "{}: mean {:.2}", report.name, s.mean);
        }
        assert!(r.structure.is_empty(), "{}: {:?}", report.name, r.structure);
    }
    let text = csv(&reports);
    assert_eq!(text.lines().count(), reports.len() + 1);
}

#[test]
fn error_stats_are_measured_in_8_bit_levels() {
    let a = Image::from_interleaved(2, vec![0, 0, 0, 64 * 5, 64 * 5, 64 * 5]);
    let b = Image::from_interleaved(2, vec![0; 6]);
    let s = flexcolor_preview::compare(&a, &b).unwrap().channels;
    assert_eq!(s[0].max, 5);
    assert!((s[1].mean - 2.5).abs() < 1e-9);
    assert_eq!(s[2].p99, 5);
}

#[test]
fn synthetic_resaved_scan_reports_structure_without_error_scores() {
    use flexdrum_imaging::document::write_plain;

    let tmp = scratch("resaved");
    let file = tmp.join("resaved.fff");
    let image = Image::new(48, 32);
    write_plain(&file, &image, false, 16, 3200.0).unwrap();
    let report = check_file(&file, &tmp).unwrap();
    assert!(report.preview.is_none());
    let text = csv(&[report]);
    let mut lines = text.lines();
    let columns = lines.next().unwrap().split(',').count();
    let fields: Vec<_> = lines.next().unwrap().split(',').collect();
    assert_eq!(fields.len(), columns);
    assert!(fields[1..12].iter().all(|s| s.is_empty()));
    assert_eq!(fields[12], "\"structure only (no previews)\"");

    // Even an in-bounds strip can be too short to contain all the RGB samples.
    let mut tiff = TiffFile::open(&file).unwrap();
    let order = tiff.order;
    for count in [0, 6] {
        let entry = tiff.ifds[0]
            .entries
            .iter_mut()
            .find(|e| e.tag == tag::STRIP_BYTE_COUNTS)
            .unwrap();
        *entry = flexdrum_imaging::tiff::Entry::longs(order, tag::STRIP_BYTE_COUNTS, &[count]);
        assert!(check_single_image(&file, &tiff).is_err());
    }

    // A truncated strip or a different sample depth is not a valid re-saved scan.
    let size = file.metadata().unwrap().len();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&file)
        .unwrap()
        .set_len(size / 2)
        .unwrap();
    assert!(check_file(&file, &tmp).is_err());
    write_plain(&file, &image, false, 8, 3200.0).unwrap();
    assert!(check_file(&file, &tmp).is_err());
    std::fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn synthetic_incomplete_and_invalid_previews_fail_the_check() {
    use flexdrum_imaging::tiff::{self, ByteOrder, Entry, IfdSpec};

    let tmp = scratch("bad-previews");
    let path = tmp.join("bad.fff");
    // The directories are readable, but the preview pair is absent, incomplete,
    // or has the wrong depth for the uncorrected preview.
    for count in 1..=3 {
        let ifds = (0..count)
            .map(|i| IfdSpec {
                width: 1,
                height: 1,
                bits: if i == 0 { 16 } else { 8 },
                samples: 3,
                photometric: 2,
                entries: if i == 0 {
                    vec![Entry::bytes(tag::THUMBNAIL, tiff::ty::BYTE, vec![0; 8])]
                } else {
                    Vec::new()
                },
                pixels: Box::new(move |w| w.write_all(if i == 0 { &[0; 6] } else { &[0; 3] })),
                rows_per_strip: None,
                planar_config: false,
                deflate: false,
                children: Vec::new(),
            })
            .collect();
        tiff::write(&path, ByteOrder::Big, ifds).unwrap();
        assert_eq!(TiffFile::open(&path).unwrap().ifds.len(), count);
        assert!(check_file(&path, &tmp).is_err(), "{count} directories");
    }
    std::fs::remove_dir_all(tmp).unwrap();
}
