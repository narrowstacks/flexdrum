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
//! with the stored setting, as FlexColor for Mac or for Windows does it) and compare with IFD1
//! (FlexColor's corrected preview) in 8-bit levels.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::document::{Flavor, ScanDocument, SourceInfo};
use flexdrum_imaging::flexcolor_preview;
use flexdrum_imaging::image::Image;
use flexdrum_imaging::settings::{ImageCorrection, ImageSetting, ScanMetadata};
use flexdrum_imaging::tiff::TiffFile;

/// Fails the run when any file's mean error (8-bit levels) exceeds this. With unsharp mask ported
/// the owner's first real file (FlexColor for Mac) is at 0.02 to 0.04 (p99 1, max 1); the owner's
/// FlexColor for Windows files are at 0.07 to 0.09 through Windows ICM (docs/re/image-pipeline.md
/// §W).
const MAX_MEAN: f64 = 0.1;

/// A Windows file reproduced without Windows ICM (another OS, or its profiles not installed) is
/// only held to this: Little CMS evaluates the input profile a level or two away from ICM.
const MAX_MEAN_APPROXIMATE: f64 = 2.5;

/// Structural differences we know a strict re-save still has (see roadmap item
/// flexcolor-3f-compatibility). They are reported but do not fail the run; anything else does.
/// Remove entries as they are fixed.
const KNOWN_GAPS: &[&str] = &[
    // FlexColor's binary settings: the layout has unconfirmed fields (DotColor bytes, curve
    // trailers, profile references), so a byte-exact writer is not possible yet.
    "IFD0 lost tags 0xb4c5",
];

#[derive(Clone, Copy, Debug, Default)]
struct Stats {
    mean: f64,
    p99: u32,
    max: u32,
}

/// Per-channel |ours - theirs| in 8-bit levels, both images 14-bit.
fn compare(ours: &Image, theirs: &Image) -> [Stats; 3] {
    assert_eq!((ours.width, ours.height), (theirs.width, theirs.height));
    let mut hist = [[0u64; 256]; 3];
    let (pa, _) = ours.data.as_chunks::<3>();
    let (pb, _) = theirs.data.as_chunks::<3>();
    for (a, b) in pa.iter().zip(pb) {
        for c in 0..3 {
            let d = (i32::from(a[c] >> 6) - i32::from(b[c] >> 6)).unsigned_abs();
            hist[c][d.min(255) as usize] += 1;
        }
    }
    let mut out = [Stats::default(); 3];
    for c in 0..3 {
        let n: u64 = hist[c].iter().sum();
        let sum: u64 = hist[c].iter().enumerate().map(|(d, k)| d as u64 * k).sum();
        let mut seen = 0;
        let mut p99 = 0;
        for (d, k) in hist[c].iter().enumerate() {
            seen += k;
            if seen * 100 >= n * 99 {
                p99 = d as u32;
                break;
            }
        }
        out[c] = Stats {
            mean: sum as f64 / n.max(1) as f64,
            p99,
            max: hist[c].iter().rposition(|&k| k > 0).unwrap_or(0) as u32,
        };
    }
    out
}

/// Tag numbers of every IFD (offsets and values are deliberately not compared).
fn tag_sets(path: &Path) -> Vec<BTreeSet<u16>> {
    let t = TiffFile::open(path).unwrap();
    t.ifds
        .iter()
        .map(|i| i.entries.iter().map(|e| e.tag).collect())
        .collect()
}

/// Differences between a file and its strict re-save: tag sets per IFD and the stored settings.
/// Our own provenance (the `Flexdrum` metadata) is dropped by a strict save, so it is ignored.
fn structure_diff(original: &Path, resaved: &Path) -> Vec<String> {
    let mut diffs = Vec::new();
    let (a, b) = (tag_sets(original), tag_sets(resaved));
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
    let (da, db) = (
        ScanDocument::open(original).unwrap(),
        ScanDocument::open(resaved).unwrap(),
    );
    if da.settings.current_ix != db.settings.current_ix {
        diffs.push("current setting index changed".into());
    }
    if da.settings.settings != db.settings.settings {
        diffs.push("settings changed".into());
    }
    diffs
}

struct Report {
    name: String,
    size: (usize, usize),
    stats: [Stats; 3],
    structure: Vec<String>,
    /// How FlexColor's preview was reproduced: its flavor, and why not exactly when it is not.
    how: String,
    exact: bool,
}

fn is_candidate(p: &Path) -> bool {
    matches!(
        p.extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("3f" | "fff" | "tif" | "tiff")
    )
}

/// Compares one file and checks its strict re-save. `Ok(None)` when the file has no FlexColor
/// preview IFDs to compare against (for example a 3F re-saved by Photoshop).
fn check_file(path: &Path, tmp: &Path) -> Result<Option<Report>, String> {
    let (theirs, uncorrected) = match ScanDocument::read_previews(path) {
        Ok(p) => p,
        Err(_) => return Ok(None),
    };
    let doc = ScanDocument::open(path).map_err(|e| e.to_string())?;
    let ours = flexcolor_preview::reproduce(&doc, &uncorrected);
    let stats = compare(&ours.image, &theirs);
    let how = match &ours.note {
        Some(n) => format!("{:?}, {n}", ours.flavor),
        None => format!("{:?}", ours.flavor),
    };

    let resaved = tmp.join("resave.3f");
    doc.save(&resaved, Flavor::FlexColor)
        .map_err(|e| e.to_string())?;
    let structure = structure_diff(path, &resaved);
    std::fs::remove_file(&resaved).ok();
    Ok(Some(Report {
        name: path.file_name().unwrap().to_string_lossy().into_owned(),
        size: (theirs.width, theirs.height),
        stats,
        structure,
        how,
        exact: ours.exact,
    }))
}

fn csv(reports: &[Report]) -> String {
    let mut s = String::from(
        "file,preview_w,preview_h,mean_r,mean_g,mean_b,p99_r,p99_g,p99_b,max_r,max_g,max_b,structure\n",
    );
    for r in reports {
        let st = &r.stats;
        let _ = writeln!(
            s,
            "\"{}\",{},{},{:.3},{:.3},{:.3},{},{},{},{},{},{},\"{}\"",
            r.name.replace('"', "'"),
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
    for r in reports {
        let st = &r.stats;
        println!(
            "{} ({}): {}x{}  mean R {:.2} G {:.2} B {:.2} | p99 {}/{}/{} | max {}/{}/{} | structure {}",
            r.name,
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

#[test]
#[ignore = "needs FLEXDRUM_GOLDEN_DIR with real 3F files"]
fn real_files_match_flexcolor() {
    let Some(dir) = std::env::var_os("FLEXDRUM_GOLDEN_DIR").map(PathBuf::from) else {
        eprintln!("FLEXDRUM_GOLDEN_DIR is not set; skipping");
        return;
    };
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| is_candidate(p) && p.is_file())
        .collect();
    files.sort();

    let tmp = scratch("real");
    let mut reports = Vec::new();
    for f in &files {
        match check_file(f, &tmp) {
            Ok(Some(r)) => reports.push(r),
            Ok(None) => eprintln!("skipped {} (no FlexColor preview IFDs)", f.display()),
            Err(e) => panic!("{}: {e}", f.display()),
        }
    }
    std::fs::remove_dir_all(&tmp).ok();

    print(&reports);
    let out = std::env::var_os("FLEXDRUM_GOLDEN_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out/golden"));
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("golden.csv"), csv(&reports)).unwrap();
    println!("wrote {}", out.join("golden.csv").display());

    assert!(
        !reports.is_empty(),
        "no comparable 3F files in {}",
        dir.display()
    );
    for r in &reports {
        for (c, s) in r.stats.iter().enumerate() {
            let max = if r.exact {
                MAX_MEAN
            } else {
                MAX_MEAN_APPROXIMATE
            };
            assert!(
                s.mean <= max,
                "{} ({}): channel {c} mean {:.2} exceeds {max}",
                r.name,
                r.how,
                s.mean
            );
        }
        let new: Vec<_> = r
            .structure
            .iter()
            .filter(|d| !KNOWN_GAPS.contains(&d.as_str()))
            .collect();
        assert!(new.is_empty(), "{}: {new:?}", r.name);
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
        let r = check_file(&p, &tmp)
            .unwrap_or_else(|e| panic!("{name}: {e}"))
            .unwrap_or_else(|| panic!("{name}: no previews"));
        reports.push(r);
    }
    std::fs::remove_dir_all(&tmp).ok();

    // Our own writer produced both IFDs, so the classic engine must agree with itself, and the
    // report formatting must round-trip.
    for r in &reports {
        for s in &r.stats {
            assert!(s.mean <= MAX_MEAN, "{}: mean {:.2}", r.name, s.mean);
        }
        assert!(r.structure.is_empty(), "{}: {:?}", r.name, r.structure);
    }
    let text = csv(&reports);
    assert_eq!(text.lines().count(), reports.len() + 1);
}

#[test]
fn error_stats_are_measured_in_8_bit_levels() {
    let a = Image::from_interleaved(2, vec![0, 0, 0, 64 * 5, 64 * 5, 64 * 5]);
    let b = Image::from_interleaved(2, vec![0; 6]);
    let s = compare(&a, &b);
    assert_eq!(s[0].max, 5);
    assert!((s[1].mean - 2.5).abs() < 1e-9);
    assert_eq!(s[2].p99, 5);
}
