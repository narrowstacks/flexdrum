//! The one export path (`flexdrum_library::export`): every export is read back, and a linked
//! one carries its source and is recorded in the library. One test per caller's behaviour.

use std::path::PathBuf;

use flexdrum_imaging::document::ExportOptions;
use flexdrum_imaging::export::{ExportSpec, Format};
use flexdrum_imaging::roundtrip::{pixel_hash, read_origin};
use flexdrum_library::export::{ExportJob, Source, Write, run};
use flexdrum_library::{Error, ExportState, Filter, Library, ScanRow, fixtures};

fn setup(tag: &str) -> (PathBuf, Library, ScanRow) {
    let dir = std::env::temp_dir().join(format!(
        "flexdrum-library-export-{tag}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let scans = dir.join("scans");
    fixtures::write_folder(&scans).unwrap();
    let lib = Library::open(&dir.join("library.sqlite")).unwrap();
    lib.import_paths(
        std::slice::from_ref(&scans),
        1_796_600_000,
        &mut |_, _, _| {},
    )
    .unwrap();
    let row = lib.scans(&Filter::default()).unwrap().remove(0);
    (dir, lib, row)
}

fn jpeg() -> ExportSpec {
    ExportSpec {
        format: Format::Jpeg,
        long_edge: Some(200),
        ..ExportSpec::default()
    }
}

/// Single and batch exports with "link exports" on, and `flexctl --export --link`: the file
/// names its source, is recorded, and its size is the one read back from it.
#[test]
fn a_linked_export_is_linked_recorded_and_read_back() {
    let (dir, lib, row) = setup("linked");
    let doc = flexdrum_imaging::workflow::open_scan_file(&row.path).unwrap();
    let out = dir.join("linked.jpg");
    let (spec, opts) = (jpeg(), ExportOptions::default());
    let done = run(
        &ExportJob {
            doc: &doc,
            path: &out,
            write: Write::New {
                spec: &spec,
                opts: &opts,
            },
            source: Some(Source {
                path: &row.path,
                scan: None,
            }),
        },
        Some(&lib),
    )
    .unwrap();
    assert_eq!(
        done.size,
        flexdrum_imaging::verify::check_written(&out, Format::Jpeg).unwrap()
    );
    assert!(done.notes.is_empty(), "{:?}", done.notes);
    let link = done.link.unwrap();
    assert_eq!(link.scan, Some(row.id));
    assert_eq!(link.pixel_hash, pixel_hash(&out).unwrap());
    assert_eq!(read_origin(&out).unwrap().source.scan, Some(row.id));
    let rec = lib.export_record(&out).unwrap().unwrap();
    assert_eq!(rec.scan, Some(row.id));
    assert_eq!(lib.export_state(&out).unwrap(), ExportState::Unchanged);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A virtual copy exports as itself: the caller's scan id wins over the file's.
#[test]
fn the_callers_scan_id_is_the_one_recorded() {
    let (dir, lib, row) = setup("copy");
    let doc = flexdrum_imaging::workflow::open_scan_file(&row.path).unwrap();
    let out = dir.join("copy.jpg");
    let (spec, opts) = (jpeg(), ExportOptions::default());
    let copy = row.id + 1000;
    let done = run(
        &ExportJob {
            doc: &doc,
            path: &out,
            write: Write::New {
                spec: &spec,
                opts: &opts,
            },
            source: Some(Source {
                path: &row.path,
                scan: Some(copy),
            }),
        },
        Some(&lib),
    )
    .unwrap();
    assert_eq!(done.link.unwrap().scan, Some(copy));
    assert_eq!(read_origin(&out).unwrap().source.scan, Some(copy));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Linking off: a plain file, nothing recorded, still read back.
#[test]
fn an_unlinked_export_is_plain_but_still_read_back() {
    let (dir, lib, row) = setup("plain");
    let doc = flexdrum_imaging::workflow::open_scan_file(&row.path).unwrap();
    let out = dir.join("plain.tif");
    let spec = ExportSpec::default();
    let opts = ExportOptions::default();
    let done = run(
        &ExportJob {
            doc: &doc,
            path: &out,
            write: Write::New {
                spec: &spec,
                opts: &opts,
            },
            source: None,
        },
        Some(&lib),
    )
    .unwrap();
    assert!(done.link.is_none());
    assert!(done.size.0 > 0 && done.size.1 > 0);
    assert!(read_origin(&out).is_none());
    assert_eq!(lib.export_record(&out).unwrap(), None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Without a library (flexctl with none yet) a linked export still names its source by hash.
#[test]
fn without_a_library_a_linked_export_names_its_source_by_hash() {
    let (dir, _lib, row) = setup("nolib");
    let doc = flexdrum_imaging::workflow::open_scan_file(&row.path).unwrap();
    let out = dir.join("nolib.jpg");
    let (spec, opts) = (jpeg(), ExportOptions::default());
    let done = run(
        &ExportJob {
            doc: &doc,
            path: &out,
            write: Write::New {
                spec: &spec,
                opts: &opts,
            },
            source: Some(Source {
                path: &row.path,
                scan: None,
            }),
        },
        None,
    )
    .unwrap();
    assert_eq!(done.link.unwrap().scan, None);
    let o = read_origin(&out).unwrap();
    assert_eq!(o.source.hash.map(|h| h.len()), Some(64));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A write that fails is an error, and nothing is recorded.
#[test]
fn a_failed_write_records_nothing() {
    let (dir, lib, row) = setup("fail");
    let doc = flexdrum_imaging::workflow::open_scan_file(&row.path).unwrap();
    // A folder where the file should go.
    let out = dir.join("taken.jpg");
    std::fs::create_dir_all(&out).unwrap();
    let (spec, opts) = (jpeg(), ExportOptions::default());
    let r = run(
        &ExportJob {
            doc: &doc,
            path: &out,
            write: Write::New {
                spec: &spec,
                opts: &opts,
            },
            source: Some(Source {
                path: &row.path,
                scan: None,
            }),
        },
        Some(&lib),
    );
    assert!(r.is_err());
    assert!(lib.exports_of(row.id).unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Update export (app and `flexctl update-export`): rewritten in place, read back, and the
/// record follows the new pixels so the next update sees the file as unchanged.
#[test]
fn an_update_is_read_back_and_recorded() {
    let (dir, lib, row) = setup("update");
    let mut doc = flexdrum_imaging::workflow::open_scan_file(&row.path).unwrap();
    let out = dir.join("update.jpg");
    let (spec, opts) = (jpeg(), ExportOptions::default());
    let first = run(
        &ExportJob {
            doc: &doc,
            path: &out,
            write: Write::New {
                spec: &spec,
                opts: &opts,
            },
            source: Some(Source {
                path: &row.path,
                scan: None,
            }),
        },
        Some(&lib),
    )
    .unwrap();
    let link = first.link.unwrap();
    doc.settings.current_mut().unwrap().correction.brightness = Some(40);
    let done = run(
        &ExportJob {
            doc: &doc,
            path: &out,
            write: Write::Update {
                render: &link.render,
                input: None,
            },
            source: Some(Source {
                path: &row.path,
                scan: None,
            }),
        },
        Some(&lib),
    )
    .unwrap();
    assert_eq!(done.size, first.size);
    let after = done.link.unwrap();
    assert_ne!(after.pixel_hash, link.pixel_hash);
    assert_eq!(
        lib.export_record(&out).unwrap().unwrap().pixel_hash,
        after.pixel_hash
    );
    assert_eq!(lib.export_state(&out).unwrap(), ExportState::Unchanged);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_update_needs_a_source() {
    let (dir, lib, row) = setup("nosource");
    let doc = flexdrum_imaging::workflow::open_scan_file(&row.path).unwrap();
    let out = dir.join("x.jpg");
    std::fs::write(&out, b"").unwrap();
    let render = flexdrum_imaging::roundtrip::Render::default();
    let r = run(
        &ExportJob {
            doc: &doc,
            path: &out,
            write: Write::Update {
                render: &render,
                input: None,
            },
            source: None,
        },
        Some(&lib),
    );
    assert!(matches!(r, Err(Error::Other(_))));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `flexctl --tiff`, `--linear`, `--log` and `--dng`: each is written, read back and put in
/// place by the one path, never linked or recorded, and no temporary file is left beside it.
#[test]
fn plain_outputs_are_checked_and_never_linked() {
    use flexdrum_imaging::dng::DngOptions;
    use flexdrum_library::export::ScanData;

    let (dir, lib, row) = setup("plain-outputs");
    let doc = flexdrum_imaging::workflow::open_scan_file(&row.path).unwrap();
    let (opts, dng) = (ExportOptions::default(), DngOptions::default());
    let kinds: [(&str, Write, Format, u16); 5] = [
        (
            "tiff8.tif",
            Write::Tiff {
                bits: 8,
                opts: &opts,
            },
            Format::Tiff,
            8,
        ),
        (
            "tiff16.tif",
            Write::Tiff {
                bits: 16,
                opts: &opts,
            },
            Format::Tiff,
            16,
        ),
        (
            "linear.tif",
            Write::ScanData(ScanData::Linear),
            Format::Tiff,
            16,
        ),
        ("log.tif", Write::ScanData(ScanData::Log), Format::Tiff, 16),
        ("raw.dng", Write::Dng(&dng), Format::Dng, 16),
    ];
    for (name, write, format, bits) in kinds {
        let out = dir.join(name);
        let is_dng = matches!(write, Write::Dng(_));
        let done = run(
            &ExportJob {
                doc: &doc,
                path: &out,
                write,
                source: None,
            },
            Some(&lib),
        )
        .unwrap();
        assert_eq!(
            done.size,
            flexdrum_imaging::verify::check_written(&out, format).unwrap(),
            "{name}"
        );
        assert_eq!(done.written.bits, bits, "{name}");
        assert_eq!(done.written.dpi, doc.dpi, "{name}");
        assert!(done.link.is_none(), "{name}");
        assert_eq!(done.dng.is_some(), is_dng, "{name}");
        assert!(lib.export_record(&out).unwrap().is_none(), "{name}");
        assert!(
            !dir.join(format!(".{name}.flexdrum-tmp")).exists(),
            "{name}: temporary file left"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A plain output asked for with a source is refused rather than written unlinked.
#[test]
fn a_plain_output_with_a_source_is_refused() {
    let (dir, lib, row) = setup("plain-source");
    let doc = flexdrum_imaging::workflow::open_scan_file(&row.path).unwrap();
    let opts = ExportOptions::default();
    let out = dir.join("linked.tif");
    let r = run(
        &ExportJob {
            doc: &doc,
            path: &out,
            write: Write::Tiff {
                bits: 16,
                opts: &opts,
            },
            source: Some(Source {
                path: &row.path,
                scan: None,
            }),
        },
        Some(&lib),
    );
    assert!(matches!(r, Err(Error::Other(_))), "{:?}", r.map(|d| d.size));
    assert!(!out.exists());
    let _ = std::fs::remove_dir_all(&dir);
}
