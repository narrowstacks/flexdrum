//! Round-trip editing in the library: finding an export's source scan (by id, hash, then path)
//! and telling an export Flexdrum wrote from one retouched elsewhere.

use std::path::PathBuf;

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::document::{ExportOptions, Flavor};
use flexdrum_imaging::export::{ExportSpec, Format};
use flexdrum_imaging::roundtrip::{Render, SourceRef, export_with_origin, read_origin};
use flexdrum_library::{
    ExportState, Filter, Library, SourceLookup, find_source, fixtures, same_scan, source_ref_of,
};

fn temp_dir(tag: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("flexdrum-library-rt-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn setup(tag: &str) -> (PathBuf, Library, PathBuf) {
    let dir = temp_dir(tag);
    let scans = dir.join("scans");
    fixtures::write_folder(&scans).unwrap();
    let lib = Library::open(&dir.join("library.sqlite")).unwrap();
    lib.import_paths(
        std::slice::from_ref(&scans),
        1_796_600_000,
        &mut |_, _, _| {},
    )
    .unwrap();
    (dir, lib, scans)
}

#[test]
fn a_source_is_found_by_id_then_hash_then_path() {
    let (dir, lib, scans) = setup("find");
    let row = lib.scans(&Filter::default()).unwrap().remove(0);
    let src = lib.source_ref(row.id).unwrap().unwrap();
    assert_eq!(src.scan, Some(row.id));
    assert_eq!(src.hash.as_ref().map(String::len), Some(64));
    let found = |s: &SourceRef| match lib.find_source(s).unwrap() {
        SourceLookup::Found(r) => Some(r.id),
        _ => None,
    };
    assert_eq!(found(&src), Some(row.id));

    // Another library's ids: the id points at a different file, so the hash decides.
    let other = lib.scans(&Filter::default()).unwrap().remove(1);
    let stale_id = SourceRef {
        scan: Some(other.id),
        ..src.clone()
    };
    assert_eq!(found(&stale_id), Some(row.id));
    // No id: the hash alone, even with the path gone.
    let by_hash = SourceRef {
        scan: None,
        path: dir.join("nowhere.fff"),
        ..src.clone()
    };
    assert_eq!(found(&by_hash), Some(row.id));
    // No id, nothing recorded: the path.
    let by_path = SourceRef {
        scan: None,
        hash: None,
        data: None,
        ..src.clone()
    };
    assert_eq!(found(&by_path), Some(row.id));
    // Unknown to the library but on disk, then gone altogether.
    let loose = dir.join("loose.fff");
    std::fs::copy(&row.path, &loose).unwrap();
    let nothing = SourceRef {
        scan: None,
        hash: Some("00".repeat(32)),
        data: None,
        encoding: None,
        path: loose.clone(),
    };
    assert_eq!(
        lib.find_source(&nothing).unwrap(),
        SourceLookup::Unregistered(loose.clone())
    );
    std::fs::remove_file(&loose).unwrap();
    assert_eq!(lib.find_source(&nothing).unwrap(), SourceLookup::Missing);
    let _ = scans;
}

#[test]
fn a_located_file_is_the_source_only_with_the_same_picture() {
    let (dir, lib, _) = setup("located");
    let mut rows = lib.scans(&Filter::default()).unwrap();
    let (row, other) = (rows.remove(0), rows.remove(0));
    let src = lib.source_ref(row.id).unwrap().unwrap();
    // The source moved: the same file at another path, with and without a library.
    let moved = dir.join("moved.fff");
    std::fs::rename(&row.path, &moved).unwrap();
    lib.verify().unwrap();
    assert_eq!(same_scan(Some(&lib), &src, &moved).unwrap(), Some(true));
    assert_eq!(same_scan(None, &src, &moved).unwrap(), Some(true));
    // Another scan is not the source.
    assert_ne!(
        same_scan(Some(&lib), &src, &other.path).unwrap(),
        Some(true)
    );
    assert_ne!(same_scan(None, &src, &other.path).unwrap(), Some(true));
    // The same scan with a setting saved since. An older export has no hash of the scan data, so
    // only the library can tell.
    let older = SourceRef {
        data: None,
        ..src.clone()
    };
    let saved = dir.join("saved.fff");
    let mut doc = flexdrum_imaging::workflow::open_scan_file(&moved).unwrap();
    doc.settings.current_mut().unwrap().name = Some("Saved later".into());
    doc.save(&saved, Flavor::Flexdrum).unwrap();
    assert_eq!(same_scan(Some(&lib), &src, &saved).unwrap(), Some(true));
    assert_eq!(same_scan(None, &src, &saved).unwrap(), Some(true));
    assert_eq!(same_scan(Some(&lib), &older, &saved).unwrap(), Some(true));
    assert_ne!(same_scan(None, &older, &saved).unwrap(), Some(true));
    // Saved in FlexColor's flavor, its pixels are encoded in another way: nobody can tell.
    let strict = dir.join("strict.fff");
    doc.save(&strict, Flavor::FlexColor).unwrap();
    assert_eq!(same_scan(None, &src, &strict).unwrap(), None);
    let there = SourceRef {
        path: strict.clone(),
        ..src.clone()
    };
    let known = SourceLookup::Unregistered(strict);
    assert_eq!(find_source(None, &there).unwrap(), known);
    assert_eq!(same_scan(None, &src, &other.path).unwrap(), Some(false));
    // Another picture was scanned over the source, so the library's record of that path is of the
    // new picture: it does not vouch for a copy of it.
    std::fs::copy(&other.path, &row.path).unwrap();
    lib.refresh_file(&row.path, 1_796_600_100, None).unwrap();
    assert_ne!(same_scan(Some(&lib), &src, &row.path).unwrap(), Some(true));
    assert_ne!(
        same_scan(Some(&lib), &older, &row.path).unwrap(),
        Some(true)
    );
    // Nothing recorded, nothing to compare; a file that is not there is an error, not a "no".
    let bare = SourceRef {
        hash: None,
        data: None,
        ..src.clone()
    };
    assert_eq!(
        same_scan(Some(&lib), &bare, &other.path).unwrap(),
        Some(true)
    );
    assert!(same_scan(Some(&lib), &src, &dir.join("nowhere.fff")).is_err());
}

/// Issue 903: a file at the recorded path is not the source when it holds another scan.
#[test]
fn another_scan_saved_over_the_source_is_not_taken_for_it() {
    let (dir, lib, _) = setup("saved-over");
    let mut rows = lib.scans(&Filter::default()).unwrap();
    let (row, other) = (rows.remove(0), rows.remove(0));
    let src = lib.source_ref(row.id).unwrap().unwrap();
    let older = SourceRef {
        data: None,
        ..src.clone()
    };
    let found = |s: &SourceRef| match lib.find_source(s).unwrap() {
        SourceLookup::Found(r) => r.id,
        l => panic!("{l:?}"),
    };
    // New settings saved into the source by another program: the same scan, so no question.
    let mut doc = flexdrum_imaging::workflow::open_scan_file(&row.path).unwrap();
    doc.settings.current_mut().unwrap().name = Some("Saved later".into());
    doc.save(&row.path, Flavor::Flexdrum).unwrap();
    assert_eq!(found(&src), row.id);
    lib.refresh_file(&row.path, 1_796_600_100, None).unwrap();
    assert_eq!(found(&src), row.id);
    // Another scan, before and after the library reads it. The fixtures have equal sizes, so the
    // time says that the file is new.
    let kept = dir.join("kept.fff");
    std::fs::rename(&row.path, &kept).unwrap();
    std::fs::copy(&other.path, &row.path).unwrap();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    let file = std::fs::File::options()
        .write(true)
        .open(&row.path)
        .unwrap();
    file.set_modified(later).unwrap();
    drop(file);
    let different = SourceLookup::Different(row.path.clone());
    assert_eq!(lib.find_source(&src).unwrap(), different);
    // The recorded path comes first when it holds the scan, also if the library does not know it.
    let moved = SourceRef {
        path: kept.clone(),
        ..src.clone()
    };
    let there = SourceLookup::Unregistered(kept.clone());
    assert_eq!(lib.find_source(&moved).unwrap(), there);
    // An export made from it now records it as it is, not as the library last read it.
    let made = source_ref_of(Some(&lib), &row.path);
    assert_eq!((made.scan, made.data != src.data), (Some(row.id), true));
    assert_eq!(same_scan(None, &made, &row.path).unwrap(), Some(true));
    lib.refresh_file(&row.path, 1_796_600_200, None).unwrap();
    assert_eq!(lib.find_source(&src).unwrap(), different);
    assert_eq!(find_source(None, &src).unwrap(), different);
    // An older export cannot tell: the path decides, as before.
    assert_eq!(found(&older), row.id);
    // The scan itself, in the library again under another name, comes first.
    let id = lib.register_file(&kept, 1_796_600_300, None).unwrap();
    assert_eq!(found(&src), id);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_export_is_unchanged_until_its_pixels_change() {
    let (dir, lib, _) = setup("state");
    let row = lib.scans(&Filter::default()).unwrap().remove(0);
    let src = lib.source_ref(row.id).unwrap().unwrap();
    let doc = flexdrum_imaging::workflow::open_scan_file(&row.path).unwrap();
    let out = dir.join("export.jpg");
    assert_eq!(lib.export_state(&out).unwrap(), ExportState::Missing);

    let spec = ExportSpec {
        format: Format::Jpeg,
        long_edge: Some(200),
        ..ExportSpec::default()
    };
    let opts = ExportOptions::default();
    let done = export_with_origin(&doc, &out, &spec, &opts, &src, &mut |_| Ok(())).unwrap();
    assert_eq!(lib.export_state(&out).unwrap(), ExportState::Unknown);
    lib.record_export(
        &out,
        Some(row.id),
        &done.pixel_hash,
        &Render::of(&spec, &opts),
    )
    .unwrap();
    assert_eq!(lib.export_state(&out).unwrap(), ExportState::Unchanged);
    assert_eq!(lib.exports_of(row.id).unwrap().len(), 1);

    // A metadata-only rewrite (the XMP changes, the scan data does not) is still unchanged.
    let o = read_origin(&out).unwrap();
    assert_eq!(o.source, src);
    let mut bytes = std::fs::read(&out).unwrap();
    let at = bytes
        .windows(10)
        .position(|w| w == b"Flexdrum 0")
        .expect("Software text in the packet");
    bytes[at] = b'f';
    std::fs::write(&out, &bytes).unwrap();
    assert_eq!(lib.export_state(&out).unwrap(), ExportState::Unchanged);

    // A retouch changes the entropy-coded data.
    let n = bytes.len();
    bytes[n - 20] ^= 0x55;
    std::fs::write(&out, &bytes).unwrap();
    assert_eq!(lib.export_state(&out).unwrap(), ExportState::EditedOutside);
}

#[test]
fn run_replaces_an_export_only_after_it_checks_out() {
    use flexdrum_library::export::{ExportJob, Source, Write, run};
    let (dir, lib, _) = setup("verify-first");
    let row = lib.scans(&Filter::default()).unwrap().remove(0);
    let doc = flexdrum_imaging::workflow::open_scan_file(&row.path).unwrap();
    let out = dir.join("export.jpg");
    let spec = ExportSpec {
        format: Format::Jpeg,
        long_edge: Some(200),
        ..ExportSpec::default()
    };
    let opts = ExportOptions::default();
    let job = |source| ExportJob {
        doc: &doc,
        path: &out,
        write: Write::New {
            spec: &spec,
            opts: &opts,
        },
        source,
    };
    let src = Some(Source {
        path: &row.path,
        scan: Some(row.id),
    });

    // Overwriting a good export with a good one, linked and plain.
    let first = run(&job(src), Some(&lib)).unwrap();
    assert!(first.link.is_some());
    let plain = run(&job(None), None).unwrap();
    assert_eq!(plain.size, first.size);

    // A bad file where the export goes is replaced, never read as the new export.
    std::fs::write(&out, b"not a jpeg").unwrap();
    run(&job(src), Some(&lib)).unwrap();
    assert!(std::fs::read(&out).unwrap().starts_with(&[0xFF, 0xD8]));
    let leftovers = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains("flexdrum-tmp"))
        .count();
    assert_eq!(leftovers, 0);
}
