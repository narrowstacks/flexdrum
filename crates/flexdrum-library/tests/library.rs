//! Library integration tests: import a folder of synthetic 3F files, search and filter, move
//! files and relink them, edit history across reopening, virtual copies, and (ignored) a
//! 20 000-scan benchmark.

use std::path::{Path, PathBuf};
use std::time::Instant;

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::develop::Film;
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::workflow;
use flexdrum_library::{Filter, Library, fixtures};

fn temp_dir(tag: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("flexdrum-library-it-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn brightness(s: &ImageSetting, v: i64) -> ImageSetting {
    let mut s = s.clone();
    s.correction.brightness = Some(v);
    s
}

fn import(lib: &Library, dir: &Path) -> flexdrum_library::ImportReport {
    lib.import_paths(&[dir.to_path_buf()], &mut |_, _, _| {})
        .unwrap()
}

#[test]
fn imports_a_folder_with_rolls_frames_and_thumbnails() {
    let dir = temp_dir("import");
    let scans = dir.join("scans");
    let files = fixtures::write_folder(&scans).unwrap();
    // Not scans: skipped with a reason.
    std::fs::write(scans.join("notes.tif"), b"not a tiff").unwrap();
    let lib = Library::open(&dir.join("library.sqlite")).unwrap();
    let rep = import(&lib, &scans);
    assert_eq!(rep.added, files.len(), "{rep:?}");
    assert_eq!(rep.skipped.len(), 1);
    // Importing again finds everything unchanged.
    let again = import(&lib, &scans);
    assert_eq!(again.unchanged, files.len());
    assert_eq!(again.added, 0);

    let all = lib.scans(&Filter::default()).unwrap();
    assert_eq!(all.len(), 6);
    // Newest roll first, by frame number; the loose scan last.
    let titles: Vec<String> = all.iter().map(|s| s.title()).collect();
    assert_eq!(
        titles,
        [
            "2026-042 #1",
            "2026-042 #2",
            "2026-041 #1",
            "2026-041 #2",
            "2026-041 #3",
            "loose"
        ]
    );
    let f2 = &all[3];
    assert_eq!(f2.stock.as_deref(), Some("Portra 400"));
    assert_eq!(f2.caption.as_deref(), Some("Tram 28 at dusk"));
    assert_eq!(f2.rating, Some(4));
    assert_eq!(f2.film, "ColorNegative");
    assert_eq!(f2.dpi, 1600.0);
    assert_eq!((f2.width, f2.height), (240, 160));
    assert_eq!(f2.captured.as_deref(), Some("2026-04-12"));
    assert!(lib.thumbnail(f2.id).unwrap().is_some());
    // The rolls came in from the files, counting on past their frames.
    let rolls = lib.rolls().unwrap();
    assert_eq!(rolls.len(), 2);
    let r41 = rolls.iter().find(|r| r.roll.label == "2026-041").unwrap();
    assert_eq!(r41.next_frame, "4");

    // Search and filters.
    let count = |f: Filter| lib.count(&f).unwrap();
    let text = |t: &str| Filter {
        text: t.into(),
        ..Default::default()
    };
    // Frame 2 of each roll has the caption.
    assert_eq!(count(text("tram")), 2);
    assert_eq!(count(text("tram leica")), 1);
    assert_eq!(count(text("portr")), 3);
    assert_eq!(count(text("leica")), 2);
    assert_eq!(count(text("2026 042")), 2);
    assert_eq!(count(text("nothing-like-this")), 0);
    assert_eq!(
        count(Filter {
            stock: Some("hp5 plus".into()),
            ..Default::default()
        }),
        2
    );
    assert_eq!(
        count(Filter {
            roll: Some("R0000A041".into()),
            ..Default::default()
        }),
        3
    );
    assert_eq!(
        count(Filter {
            film: Some("BwNegative".into()),
            ..Default::default()
        }),
        2
    );
    assert_eq!(
        count(Filter {
            min_rating: Some(3),
            ..Default::default()
        }),
        2
    );
    assert_eq!(
        count(Filter {
            from: Some("2026-05-01".into()),
            to: Some("2026-05-31".into()),
            ..Default::default()
        }),
        2
    );
    assert_eq!(lib.stocks().unwrap(), ["HP5 Plus", "Portra 400"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn moved_files_are_relinked_by_content_hash() {
    let dir = temp_dir("relink");
    let scans = dir.join("scans");
    fixtures::write_folder(&scans).unwrap();
    let lib = Library::open(&dir.join("library.sqlite")).unwrap();
    import(&lib, &scans);
    let before = lib.scans(&Filter::default()).unwrap();

    // Rename a roll folder and move the loose scan somewhere else.
    std::fs::rename(scans.join("2026-041"), scans.join("Portra roll")).unwrap();
    let elsewhere = dir.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::rename(scans.join("loose.fff"), elsewhere.join("renamed.fff")).unwrap();
    assert_eq!(lib.verify().unwrap(), 4);
    assert_eq!(
        lib.count(&Filter {
            missing_only: true,
            ..Default::default()
        })
        .unwrap(),
        4
    );

    // Without being told where: the renamed folder is next to the imported one.
    let rep = lib.relink_nearby().unwrap();
    assert_eq!(rep.relinked.len(), 4, "{rep:?}");
    assert_eq!(rep.still_missing, 0);
    let after = lib.scans(&Filter::default()).unwrap();
    // Same scans (ids, history), new paths.
    assert_eq!(
        before.iter().map(|s| s.id).collect::<Vec<_>>(),
        after.iter().map(|s| s.id).collect::<Vec<_>>()
    );
    let loose = after.iter().find(|s| s.name == "loose").unwrap();
    assert!(loose.path.ends_with("elsewhere/renamed.fff"), "{loose:?}");
    assert!(after.iter().all(|s| !s.missing));

    // A save rewrites a file: after refresh_file its new content is what relinking looks for.
    let resaved = elsewhere.join("renamed.fff");
    let mut doc = flexdrum_imaging::document::ScanDocument::open(&resaved).unwrap();
    doc.settings.current_mut().unwrap().correction.brightness = Some(7);
    doc.save(&resaved, flexdrum_imaging::document::Flavor::Flexdrum)
        .unwrap();
    lib.refresh_file(&resaved).unwrap();
    std::fs::rename(&resaved, scans.join("back.fff")).unwrap();
    let rep = lib.relink(std::slice::from_ref(&scans)).unwrap();
    assert_eq!(rep.relinked.len(), 1, "{rep:?}");

    // Moving again and importing the new folder relinks too, instead of adding.
    std::fs::rename(scans.join("Portra roll"), dir.join("Portra again")).unwrap();
    let rep = import(&lib, &dir.join("Portra again"));
    assert_eq!((rep.relinked, rep.added), (3, 0));
    assert_eq!(lib.scans(&Filter::default()).unwrap().len(), 6);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn edit_history_survives_reopening_and_copies_are_independent() {
    let dir = temp_dir("history");
    let scans = dir.join("scans");
    let files = fixtures::write_folder(&scans).unwrap();
    let db = dir.join("library.sqlite");
    let (id, as_scanned) = {
        let lib = Library::open(&db).unwrap();
        let id = lib.register_file(&files[0]).unwrap();
        let s0 = lib.current_setting(id).unwrap().unwrap();
        lib.commit(id, &brightness(&s0, 3), "Brightness +3")
            .unwrap();
        lib.commit(id, &brightness(&s0, 6), "Brightness +6")
            .unwrap();
        // Undo once, then a new edit drops the undone step.
        let h = lib.history(id).unwrap();
        assert_eq!(h.steps.len(), 3);
        lib.set_current_step(id, h.steps[1].seq).unwrap();
        lib.commit(id, &brightness(&s0, -2), "Brightness -2")
            .unwrap();
        lib.add_snapshot(id, "Print version", &brightness(&s0, -2))
            .unwrap();
        (id, s0)
    };
    // The pixels on disk were never touched.
    let reopened = Library::open(&db).unwrap();
    let h = reopened.history(id).unwrap();
    let labels: Vec<&str> = h.steps.iter().map(|s| s.label.as_str()).collect();
    assert_eq!(labels, ["As scanned", "Brightness +3", "Brightness -2"]);
    assert_eq!(h.current, 2);
    assert_eq!(h.steps[0].setting, as_scanned);
    assert_eq!(
        reopened.current_setting(id).unwrap().unwrap(),
        brightness(&as_scanned, -2)
    );
    let snaps = reopened.snapshots(id).unwrap();
    assert_eq!(snaps.len(), 1);
    assert_eq!(snaps[0].name, "Print version");
    // Restoring the first step is itself a step.
    reopened
        .commit(id, &h.steps[0].setting, "Restore As scanned")
        .unwrap();
    assert_eq!(reopened.history(id).unwrap().steps.len(), 4);

    // A virtual copy starts from the current setting and has its own history.
    let copy = reopened.virtual_copy(id, "B&W").unwrap();
    let bw = workflow::default_setting(Film::BwNegative);
    reopened.commit(copy, &bw, "Film: B&W negative").unwrap();
    assert_eq!(reopened.history(copy).unwrap().steps.len(), 2);
    assert_eq!(reopened.history(id).unwrap().steps.len(), 4);
    assert_eq!(reopened.current_setting(id).unwrap().unwrap(), as_scanned);
    let c = reopened.scan(copy).unwrap().unwrap();
    assert_eq!(c.copy_of, Some(id));
    assert_eq!(c.film, "BwNegative");
    assert_eq!(c.title(), "2026-041 #1 (B&W)");
    assert_eq!(reopened.copies(id).unwrap().len(), 1);
    // A copy without its own thumbnail shows its scan's.
    assert!(reopened.thumbnail(copy).unwrap().is_some());
    // Listing keeps the copy right after its scan.
    let all = reopened.scans(&Filter::default()).unwrap();
    let i = all.iter().position(|s| s.id == id).unwrap();
    assert_eq!(all[i + 1].id, copy);
    // Removing the scan removes its copy, not the file.
    reopened.remove_scan(id).unwrap();
    assert!(reopened.scan(copy).unwrap().is_none());
    assert!(files[0].is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Opening and filtering a library of 20 000 scans (the roadmap's target: under 200 ms).
/// `cargo test -p flexdrum-library --release -- --ignored --nocapture`
#[test]
#[ignore]
fn benchmark_20000_scans() {
    let dir = temp_dir("bench");
    let db = dir.join("library.sqlite");
    let n = 20_000;
    let t = Instant::now();
    {
        let lib = Library::open(&db).unwrap();
        lib.bench_fill(n, 200).unwrap();
    }
    println!("filled {n} scans in {:?}", t.elapsed());

    let t = Instant::now();
    let lib = Library::open(&db).unwrap();
    let opened = t.elapsed();
    let time = |what: &str, f: Filter| {
        let t = Instant::now();
        let rows = lib.scans(&f).unwrap();
        let e = t.elapsed();
        println!("{what}: {} rows in {e:?}", rows.len());
        assert!(e.as_millis() < 200, "{what} took {e:?}");
        rows.len()
    };
    println!("open: {opened:?}");
    assert!(opened.as_millis() < 200);
    assert_eq!(time("all", Filter::default()), n);
    time(
        "first 500",
        Filter {
            limit: Some(500),
            ..Default::default()
        },
    );
    time(
        "text 'tram'",
        Filter {
            text: "tram".into(),
            ..Default::default()
        },
    );
    time(
        "roll",
        Filter {
            roll: Some("R00000064".into()),
            ..Default::default()
        },
    );
    time(
        "stock",
        Filter {
            stock: Some("Portra 400".into()),
            limit: Some(500),
            ..Default::default()
        },
    );
    time(
        "rating >= 4, 2026",
        Filter {
            min_rating: Some(4),
            from: Some("2026-01-01".into()),
            ..Default::default()
        },
    );
    let t = Instant::now();
    let c = lib.count(&Filter::default()).unwrap();
    println!("count {c} in {:?}", t.elapsed());
    let t = Instant::now();
    let s = lib.rolls().unwrap();
    println!("{} rolls in {:?}", s.len(), t.elapsed());
    let _ = std::fs::remove_dir_all(&dir);
}
