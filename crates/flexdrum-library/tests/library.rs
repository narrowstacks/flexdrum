//! Library integration tests: import a folder of synthetic 3F files, search and filter, move
//! files and relink them, edit history across reopening, virtual copies, and (ignored) a
//! 20 000-scan benchmark.

use std::path::{Path, PathBuf};
use std::time::Instant;

/// A fixed event time (2026-12-07), so imports do not read the clock.
const NOW: i64 = 1_796_600_000;

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::develop::Film;
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::workflow;
use flexdrum_library::{Filter, Flag, Library, ScanRow, Sort, fixtures};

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
    lib.import_paths(&[dir.to_path_buf()], NOW, &mut |_, _, _| {})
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
fn flags_pick_reject_and_filter() {
    let dir = temp_dir("flags");
    let scans = dir.join("scans");
    fixtures::write_folder(&scans).unwrap();
    let lib = Library::open(&dir.join("library.sqlite")).unwrap();
    import(&lib, &scans);
    let all = lib.scans(&Filter::default()).unwrap();
    assert!(all.iter().all(|r| r.flag == Flag::None));
    lib.set_flag(&[all[0].id], Flag::Picked).unwrap();
    lib.set_flag(&[all[1].id], Flag::Rejected).unwrap();
    lib.set_flag(&[all[2].id], Flag::Picked).unwrap();
    lib.set_flag(&[all[2].id], Flag::None).unwrap();
    let with = |flag| {
        lib.scans(&Filter {
            flag: Some(flag),
            ..Default::default()
        })
        .unwrap()
        .iter()
        .map(|r| r.id)
        .collect::<Vec<_>>()
    };
    assert_eq!(with(Flag::Picked), [all[0].id]);
    assert_eq!(with(Flag::Rejected), [all[1].id]);
    assert_eq!(with(Flag::None).len(), all.len() - 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn scans_sort_by_rating_date_and_name() {
    let dir = temp_dir("sort");
    let scans = dir.join("scans");
    fixtures::write_folder(&scans).unwrap();
    let lib = Library::open(&dir.join("library.sqlite")).unwrap();
    import(&lib, &scans);
    let list = |sort| {
        lib.scans(&Filter {
            sort,
            ..Default::default()
        })
        .unwrap()
    };
    let ids = |rows: &[ScanRow]| rows.iter().map(|r| r.id).collect::<Vec<_>>();
    let by_roll = list(Sort::Roll);
    lib.set_rating(&[by_roll[4].id, by_roll[5].id], Some(5))
        .unwrap();
    // The best first; scans with the same rating stay in the order of their rolls.
    let rated = list(Sort::Rating);
    assert_eq!(ids(&rated[..2]), [by_roll[4].id, by_roll[5].id]);
    let stars: Vec<u8> = rated.iter().map(|r| r.rating.unwrap_or(0)).collect();
    assert!(stars.is_sorted_by(|a, b| a >= b), "{stars:?}");

    // A scan with no date comes last both ways.
    let dates = |sort| list(sort).iter().map(|r| r.scanned).collect::<Vec<_>>();
    let (new, old) = (dates(Sort::Newest), dates(Sort::Oldest));
    let dated = |d: &[Option<i64>]| d.iter().flatten().copied().collect::<Vec<_>>();
    assert!(dated(&new).is_sorted_by(|a, b| a >= b), "{new:?}");
    assert!(dated(&old).is_sorted(), "{old:?}");
    for d in [&new, &old] {
        assert!(d.iter().skip_while(|t| t.is_some()).all(Option::is_none));
    }

    let names: Vec<_> = list(Sort::Name).into_iter().map(|r| r.name).collect();
    assert!(names.is_sorted(), "{names:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn content_hash_is_the_sha256_of_the_whole_file() {
    // The values libraries already store: plain SHA-256 of the bytes, across read chunks too.
    let dir = temp_dir("content-hash");
    let (small, big) = (dir.join("abc"), dir.join("big"));
    std::fs::write(&small, b"abc").unwrap();
    let bytes: Vec<u8> = (0..3 * (1u32 << 20) + 5)
        .map(|i| (i * 7 % 251) as u8)
        .collect();
    std::fs::write(&big, bytes).unwrap();
    assert_eq!(
        flexdrum_library::content_hash(&small).unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        flexdrum_library::content_hash(&big).unwrap(),
        "ec2623f73dcc1952ac286d1a0e4b72f10904022864fa6db9558717a7e5a94ec4"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn moved_files_are_relinked_by_content_hash() {
    // One level down: relink_nearby skips search roots of 3 or fewer path components, and
    // /tmp/<name> is only 3, so its parent folder would not be searched on Linux (#440).
    let top = temp_dir("relink");
    let dir = top.join("lib");
    std::fs::create_dir_all(&dir).unwrap();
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
    let rep = lib.relink_nearby(NOW).unwrap();
    assert_eq!(rep.relinked.len(), 4, "{rep:?}");
    assert_eq!(rep.still_missing, 0);
    let after = lib.scans(&Filter::default()).unwrap();
    // Same scans (ids, history), new paths.
    assert_eq!(
        before.iter().map(|s| s.id).collect::<Vec<_>>(),
        after.iter().map(|s| s.id).collect::<Vec<_>>()
    );
    let loose = after.iter().find(|s| s.name == "renamed").unwrap();
    assert!(loose.path.ends_with("elsewhere/renamed.fff"), "{loose:?}");
    assert!(after.iter().all(|s| !s.missing));

    // A save rewrites a file: after refresh_file its new content is what relinking looks for.
    let resaved = elsewhere.join("renamed.fff");
    let mut doc = flexdrum_imaging::document::ScanDocument::open(&resaved).unwrap();
    doc.settings.current_mut().unwrap().correction.brightness = Some(7);
    doc.save(&resaved, flexdrum_imaging::document::Flavor::Flexdrum)
        .unwrap();
    lib.refresh_file(&resaved, NOW, None).unwrap();
    std::fs::rename(&resaved, scans.join("back.fff")).unwrap();
    let rep = lib.relink(std::slice::from_ref(&scans), NOW).unwrap();
    assert_eq!(rep.relinked.len(), 1, "{rep:?}");

    // Moving again and importing the new folder relinks too, instead of adding.
    std::fs::rename(scans.join("Portra roll"), dir.join("Portra again")).unwrap();
    let rep = import(&lib, &dir.join("Portra again"));
    assert_eq!((rep.relinked, rep.added), (3, 0));
    assert_eq!(lib.scans(&Filter::default()).unwrap().len(), 6);
    let _ = std::fs::remove_dir_all(&top);
}

#[test]
fn a_registered_file_carries_the_time_it_was_given() {
    let dir = temp_dir("stamp");
    let files = fixtures::write_folder(&dir.join("scans")).unwrap();
    let lib = Library::open_in_memory().unwrap();
    let id = lib.register_file(&files[0], NOW, None).unwrap();
    assert_eq!(lib.scan(id).unwrap().unwrap().imported, NOW);
}

#[test]
fn the_newest_scan_is_the_one_added_last() {
    let dir = temp_dir("newest");
    let files = fixtures::write_folder(&dir.join("scans")).unwrap();
    let lib = Library::open_in_memory().unwrap();
    assert_eq!(lib.newest_scan().unwrap(), 0);
    let first = lib.register_file(&files[0], NOW, None).unwrap();
    let second = lib.register_file(&files[1], NOW, None).unwrap();
    assert!(first < second);
    // Opening a file the library already has adds nothing.
    assert_eq!(lib.register_file(&files[0], NOW, None).unwrap(), first);
    assert_eq!(lib.newest_scan().unwrap(), second);
}

/// An export's source path is written plainly (`C:\...`, never `\\?\C:\...`), in the library
/// and outside it, so other programs can read it (#448).
#[test]
fn export_sources_and_library_rows_hold_plain_paths() {
    let dir = temp_dir("plain");
    let files = fixtures::write_folder(&dir.join("scans")).unwrap();
    let f = &files[0];
    let dotted = f.parent().unwrap().join(".").join(f.file_name().unwrap());
    let plain = |p: &Path| !p.to_string_lossy().starts_with(r"\\?\");
    let outside = flexdrum_library::source_ref_of(None, &dotted).path;
    assert!(
        plain(&outside) && outside.is_absolute(),
        "{}",
        outside.display()
    );
    let lib = Library::open_in_memory().unwrap();
    let id = lib.register_file(&dotted, NOW, None).unwrap();
    let row = lib.scan(id).unwrap().unwrap();
    assert!(plain(&row.path), "{}", row.path.display());
    assert_eq!(
        flexdrum_library::source_ref_of(Some(&lib), &dotted).scan,
        Some(id)
    );
}

#[test]
fn the_scan_data_hash_is_known_only_for_the_file_as_it_was_hashed() {
    let dir = temp_dir("data-hash");
    let files = fixtures::write_folder(&dir.join("scans")).unwrap();
    let lib = Library::open_in_memory().unwrap();
    assert_eq!(lib.scan_data_hash(&files[0]), None, "not in the library");
    lib.register_file(&files[0], NOW, None).unwrap();
    let hash = lib.scan_data_hash(&files[0]).expect("known");
    // A settings-only save keeps the scan data, so the hash, once the library has it again.
    let mut doc = workflow::open_scan_file(&files[0]).unwrap();
    let s = doc.current();
    doc.settings.settings[0] = brightness(&s, 4);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    doc.save(&files[0], flexdrum_imaging::document::Flavor::Flexdrum)
        .unwrap();
    assert_eq!(lib.scan_data_hash(&files[0]), None, "changed since hashed");
    lib.refresh_file(&files[0], NOW, None).unwrap();
    assert_eq!(lib.scan_data_hash(&files[0]), Some(hash.clone()));
    // Other pixels make another hash.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    fixtures::scan(7, Film::ColorNegative)
        .save(&files[0], flexdrum_imaging::document::Flavor::Flexdrum)
        .unwrap();
    assert_eq!(lib.scan_data_hash(&files[0]), None);
    lib.refresh_file(&files[0], NOW, None).unwrap();
    assert_ne!(lib.scan_data_hash(&files[0]), Some(hash));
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
        let id = lib.register_file(&files[0], NOW, None).unwrap();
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
    reopened.remove_scans(&[id]).unwrap();
    assert!(reopened.scan(copy).unwrap().is_none());
    assert!(files[0].is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Makes `f` look written a while ago, so the watcher does not wait for more.
fn settle(f: &Path) {
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(600);
    let file = std::fs::File::options().write(true).open(f).unwrap();
    file.set_modified(old).unwrap();
}

/// A folder of six scans, imported: (the test's folder, the scans' folder, the library).
fn synced(tag: &str) -> (PathBuf, PathBuf, Library) {
    let dir = temp_dir(tag);
    let scans = dir.join("scans");
    for f in fixtures::write_folder(&scans).unwrap() {
        settle(&f);
    }
    let scans = flexdrum_library::paths::canonical(&scans);
    let lib = Library::open(&dir.join("library.sqlite")).unwrap();
    import(&lib, &scans);
    (dir, scans, lib)
}

fn sync(lib: &Library, path: &Path) -> flexdrum_library::SyncReport {
    lib.sync_paths(&[path.to_path_buf()], NOW).unwrap()
}

fn new_scan(path: &Path, seed: u32) {
    use flexdrum_imaging::document::Flavor;
    fixtures::scan(seed, Film::ColorNegative)
        .save(path, Flavor::Flexdrum)
        .unwrap();
}

#[test]
fn folders_stay_in_step_with_new_renamed_and_deleted_files() {
    let (dir, scans, lib) = synced("sync");
    assert!(!sync(&lib, &scans).changed(), "nothing happened");

    // A new file waits until nobody writes it, then joins.
    let new = scans.join("new.fff");
    new_scan(&new, 40);
    assert_eq!(sync(&lib, &new).busy, std::slice::from_ref(&new));
    settle(&new);
    let rep = sync(&lib, &new);
    assert_eq!((rep.added.len(), rep.busy.len()), (1, 0), "{rep:?}");
    let id = rep.added[0];

    // Renamed: the same scan, under its new name.
    let renamed = scans.join("harbor.fff");
    std::fs::rename(&new, &renamed).unwrap();
    let rep = lib
        .sync_paths(&[new.clone(), renamed.clone()], NOW)
        .unwrap();
    assert_eq!(rep.relinked, [(new, renamed.clone())]);
    assert_eq!((rep.added.len(), rep.gone), (0, 0));
    let row = lib.scan(id).unwrap().unwrap();
    assert_eq!((row.name.as_str(), &row.path), ("harbor", &renamed));

    // Moved to another folder and saved there with other settings: still the same scan.
    let moved = scans.join("2026-041").join("harbor 2.fff");
    let mut doc = flexdrum_imaging::document::ScanDocument::open(&renamed).unwrap();
    doc.settings.current_mut().unwrap().correction.brightness = Some(7);
    doc.save(&moved, flexdrum_imaging::document::Flavor::Flexdrum)
        .unwrap();
    std::fs::remove_file(&renamed).unwrap();
    settle(&moved);
    let rep = sync(&lib, &scans);
    assert_eq!(rep.added, [0i64; 0]);
    let row = lib.scan(id).unwrap().unwrap();
    assert_eq!((&row.path, row.missing), (&moved, false));

    // Deleted, then back.
    let away = dir.join("away.fff");
    std::fs::rename(&moved, &away).unwrap();
    assert_eq!(sync(&lib, &moved).gone, 1);
    assert!(lib.scan(id).unwrap().unwrap().missing);
    std::fs::rename(&away, &moved).unwrap();
    assert_eq!(sync(&lib, &moved).back, 1);
    assert_eq!(lib.scans(&Filter::default()).unwrap().len(), 7);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn files_that_are_no_new_scans_are_not_added() {
    let (dir, scans, lib) = synced("sync-skip");
    let count = || lib.scans(&Filter::default()).unwrap().len();
    // A copy of a scan, a file that was cut off, a TIFF, a scan in a hidden folder and in a
    // backup folder, and one outside the imported folders.
    let first = scans.join("2026-041").join("2026-041 01.fff");
    std::fs::copy(&first, scans.join("copy.fff")).unwrap();
    let whole = std::fs::read(&first).unwrap();
    std::fs::write(scans.join("cut.fff"), &whole[..whole.len() / 2]).unwrap();
    std::fs::write(scans.join("export.tif"), b"II*").unwrap();
    for sub in [".hidden", "backup"] {
        std::fs::create_dir_all(scans.join(sub)).unwrap();
        new_scan(&scans.join(sub).join("a.fff"), 50);
    }
    lib.add_backup_folder(&scans.join("backup")).unwrap();
    new_scan(&dir.join("outside.fff"), 51);
    let made = [
        "copy.fff",
        "cut.fff",
        "export.tif",
        ".hidden/a.fff",
        "backup/a.fff",
        "../outside.fff",
    ];
    for f in made {
        settle(&scans.join(f));
    }
    let rep = lib
        .sync_paths(&[scans.clone(), dir.join("outside.fff")], NOW)
        .unwrap();
    assert_eq!(rep, Default::default());
    assert_eq!(count(), 6);

    // The original goes away: its copy takes its place.
    std::fs::remove_file(&first).unwrap();
    let rep = sync(&lib, &scans);
    assert_eq!(rep.relinked, [(first, scans.join("copy.fff"))]);
    assert_eq!(count(), 6);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_move_that_copies_first_and_a_second_file_of_a_scan() {
    let (dir, scans, lib) = synced("sync-copy");
    let (from, to) = (scans.join("loose.fff"), scans.join("other.fff"));
    std::fs::copy(&from, &to).unwrap();
    settle(&to);
    assert!(!sync(&lib, &to).changed(), "a copy so far");
    std::fs::remove_file(&from).unwrap();
    // The watcher hears of the deleted file only.
    assert_eq!(sync(&lib, &from).relinked, [(from, to)]);

    let second = scans.join("second.fff");
    new_scan(&second, 45);
    settle(&second);
    lib.leave_out(&second).unwrap();
    assert!(!sync(&lib, &scans).changed());
    assert_eq!(import(&lib, &second).added, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_backup_never_takes_the_place_of_a_scan_by_itself() {
    // One level down, as in moved_files_are_relinked_by_content_hash.
    let (dir, scans, lib) = synced("relink-backup/in");
    let backup = scans.with_file_name("backup");
    std::fs::rename(&scans, &backup).unwrap();
    lib.add_backup_folder(&backup).unwrap();
    assert_eq!(lib.relink_nearby(NOW).unwrap().still_missing, 6);
    assert_eq!(lib.folders(), [scans]);
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

#[test]
fn a_folder_in_another_one_goes_with_it() {
    let (dir, scans, lib) = synced("nested");
    import(&lib, &scans.join("2026-041"));
    assert_eq!(lib.folders(), std::slice::from_ref(&scans));
    lib.remove_folder(&scans).unwrap();
    assert!(lib.folders().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_removed_scan_stays_out_until_it_is_imported() {
    let (dir, scans, lib) = synced("sync-removed");
    let loose = scans.join("loose.fff");
    let id = lib.register_file(&loose, NOW, None).unwrap();
    lib.remove_scans(&[id]).unwrap();
    assert!(loose.is_file());
    assert!(!sync(&lib, &scans).changed());
    // Also after a move.
    let moved = scans.join("moved.fff");
    std::fs::rename(&loose, &moved).unwrap();
    assert!(!sync(&lib, &scans).changed());
    assert_eq!(lib.scans(&Filter::default()).unwrap().len(), 5);
    assert_eq!(import(&lib, &scans).added, 1);
    assert!(!sync(&lib, &scans).changed());
    // No longer left out: removed from the disk and put back, it stays the same scan.
    std::fs::remove_file(&moved).unwrap();
    assert_eq!(sync(&lib, &moved).gone, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_missing_file_is_located_with_those_that_moved_with_it() {
    use flexdrum_library::Located;
    let (dir, scans, lib) = synced("locate");
    let elsewhere = flexdrum_library::paths::canonical(&dir).join("archive");
    std::fs::rename(&scans, &elsewhere).unwrap();
    assert_eq!(lib.verify().unwrap(), 6);
    let all = lib.scans(&Filter::default()).unwrap();
    let of = |name: &str| all.iter().find(|s| s.name == name).unwrap();
    let first = of("2026-041 01");
    let wrong = elsewhere.join("2026-042").join("2026-042 01.fff");
    assert_eq!(
        lib.locate_file(first.id, &wrong, NOW).unwrap(),
        Located::Different
    );
    let right = elsewhere.join("2026-041").join("2026-041 01.fff");
    let Located::Found(found) = lib.locate_file(first.id, &right, NOW).unwrap() else {
        panic!("not found");
    };
    assert_eq!(found.len(), 6, "the other roll and the loose scan too");
    assert_eq!(found[0], (first.path.clone(), right.clone()));
    assert_eq!(lib.verify().unwrap(), 0);
    // The renamed folder is followed from now on.
    assert_eq!(lib.folders(), [elsewhere]);
    assert_eq!(
        lib.locate_file(of("loose").id, &right, NOW).unwrap(),
        Located::Taken
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Imports `<top>/<above>/scans`, moves the folder `above` to `<top>/<to>` and locates a scan
/// there. The database stays outside: Windows does not move a folder with an open file.
/// Returns the test's folder and the followed folders.
fn locate_after_moving_the_folder_above(
    tag: &str,
    above: &str,
    to: &str,
) -> (PathBuf, Vec<PathBuf>) {
    use flexdrum_library::Located;
    let dir = temp_dir(tag);
    let top = flexdrum_library::paths::canonical(&dir);
    let (above, to) = (top.join(above), top.join(to));
    fixtures::write_folder(&above.join("scans")).unwrap();
    let lib = Library::open(&top.join("library.sqlite")).unwrap();
    import(&lib, &above.join("scans"));
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    std::fs::rename(&above, &to).unwrap();
    let first = lib.scans(&Filter::default()).unwrap().remove(0);
    let at = to.join(first.path.strip_prefix(&above).unwrap());
    let Located::Found(found) = lib.locate_file(first.id, &at, NOW).unwrap() else {
        panic!("not found");
    };
    assert_eq!(found.len(), 6);
    (top, lib.folders())
}

#[test]
fn a_folder_that_went_with_the_folder_above_it_is_followed_once() {
    let (top, folders) =
        locate_after_moving_the_folder_above("locate-above", "disk/photos", "disk/archive");
    assert_eq!(folders, [top.join("disk/archive/scans")]);
    let _ = std::fs::remove_dir_all(&top);
}

#[test]
fn a_folder_on_a_disk_that_left_an_empty_mount_point_is_kept() {
    let (top, folders) =
        locate_after_moving_the_folder_above("locate-mount", "mnt/nas/film", "copy/film");
    assert_eq!(
        folders,
        [top.join("copy/film/scans"), top.join("mnt/nas/film/scans")]
    );
    let _ = std::fs::remove_dir_all(&top);
}

#[test]
fn the_folder_watch_reports_what_the_os_sees() {
    use flexdrum_library::watch::FolderWatch;
    // One level down, as in moved_files_are_relinked_by_content_hash.
    let (dir, scans, lib) = synced("watch/in");
    let lib = std::sync::Arc::new(lib);
    // Added while nobody watched.
    let early = scans.join("early.fff");
    new_scan(&early, 60);
    settle(&early);
    let (tx, rx) = std::sync::mpsc::channel();
    let watch = FolderWatch::start(lib.clone(), || NOW, move |r| drop(tx.send(r))).unwrap();
    let next = || {
        rx.recv_timeout(std::time::Duration::from_secs(60))
            .expect("a report")
    };
    assert_eq!(next().added.len(), 1);
    // Added in a new folder, then the folder is renamed.
    let roll = dir.join("roll");
    std::fs::create_dir_all(&roll).unwrap();
    new_scan(&roll.join("late.fff"), 61);
    settle(&roll.join("late.fff"));
    std::fs::rename(&roll, scans.join("roll")).unwrap();
    assert_eq!(next().added.len(), 1);
    std::fs::rename(scans.join("roll"), scans.join("Roll 7")).unwrap();
    let rep = next();
    assert_eq!(
        rep.relinked,
        [(
            scans.join("roll").join("late.fff"),
            scans.join("Roll 7").join("late.fff")
        )]
    );
    // The imported folder itself gets a new name: it is followed there.
    let renamed = scans.with_file_name("negatives");
    std::fs::rename(&scans, &renamed).unwrap();
    assert_eq!(next().relinked.len(), 8);
    assert_eq!(lib.folders(), std::slice::from_ref(&renamed));
    let last = renamed.join("last.fff");
    new_scan(&last, 62);
    settle(&last);
    assert_eq!(next().added.len(), 1);
    drop(watch);
    assert!(rx.recv().is_err(), "the watcher's thread ended");
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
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

mod fixity {
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, SystemTime};

    use flexdrum_library::{FixityOptions, FixityStatus};

    use super::*;

    fn check(lib: &Library) -> flexdrum_library::FixityReport {
        lib.verify_fixity(
            &FixityOptions {
                due_days: None,
                max_bytes: None,
            },
            &AtomicBool::new(false),
            &mut |_, _, _| {},
        )
        .unwrap()
    }

    fn set_mtime(p: &Path, t: SystemTime) {
        std::fs::OpenOptions::new()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    fn mtime(p: &Path) -> SystemTime {
        std::fs::metadata(p).unwrap().modified().unwrap()
    }

    /// An imported folder of synthetic scans, its library, and an hour of age on every file so
    /// a check does not leave them as "still being written".
    fn setup(tag: &str) -> (PathBuf, Library, Vec<PathBuf>) {
        let dir = temp_dir(tag);
        let scans = dir.join("scans");
        let files = fixtures::write_folder(&scans).unwrap();
        let old = SystemTime::now() - Duration::from_secs(3600);
        for f in &files {
            set_mtime(f, old);
        }
        let lib = Library::open(&dir.join("library.sqlite")).unwrap();
        import(&lib, &scans);
        (dir, lib, files)
    }

    #[test]
    fn untouched_files_verify_clean() {
        let (dir, lib, files) = setup("fx-clean");
        let rep = check(&lib);
        assert_eq!((rep.checked, rep.ok), (files.len(), files.len()), "{rep:?}");
        assert!(rep.problems.is_empty());
        let s = lib.fixity_summary().unwrap();
        assert_eq!((s.ok, s.damaged, s.missing, s.never_checked), (6, 0, 0, 0));
        assert!(lib.fixity_problems().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_flipped_byte_is_possibly_damaged_and_the_file_is_not_touched() {
        let (dir, lib, files) = setup("fx-flip");
        let f = &files[0];
        let mut bytes = std::fs::read(f).unwrap();
        let at = bytes.len() / 2;
        bytes[at] ^= 1;
        let t = mtime(f);
        std::fs::write(f, &bytes).unwrap();
        set_mtime(f, t);
        let flipped = std::fs::read(f).unwrap();

        let rep = check(&lib);
        assert_eq!(rep.problems.len(), 1, "{rep:?}");
        assert_eq!(rep.problems[0].status, FixityStatus::Damaged);
        assert_eq!(rep.problems[0].path, flexdrum_library::paths::canonical(f));
        // Reading only: bytes and time are as they were.
        assert_eq!(std::fs::read(f).unwrap(), flipped);
        assert_eq!(mtime(f), t);
        let rows = lib.scans(&Filter::default()).unwrap();
        assert_eq!(
            rows.iter()
                .filter(|r| r.fixity.as_deref() == Some("damaged"))
                .count(),
            1
        );
        assert_eq!(lib.fixity_summary().unwrap().damaged, 1);
        // It stays reported on the next run, until accepted.
        assert_eq!(check(&lib).problems.len(), 1);
        lib.accept_current(rep.problems[0].file_id).unwrap();
        assert!(check(&lib).problems.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_metadata_only_edit_is_not_damage() {
        let (dir, lib, files) = setup("fx-meta");
        // Another program rewrites the settings tags and leaves the image data alone.
        let f = &files[0];
        let mut doc = flexdrum_imaging::document::ScanDocument::open(f).unwrap();
        doc.settings.current_mut().unwrap().correction.brightness = Some(11);
        doc.save(f, flexdrum_imaging::document::Flavor::Flexdrum)
            .unwrap();
        set_mtime(f, SystemTime::now() - Duration::from_secs(1800));
        let rep = check(&lib);
        assert_eq!(rep.problems.len(), 1, "{rep:?}");
        assert_eq!(rep.problems[0].status, FixityStatus::MetadataChanged);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_rewritten_file_is_changed_outside_flexdrum() {
        let (dir, lib, files) = setup("fx-changed");
        let f = &files[0];
        let mut bytes = std::fs::read(f).unwrap();
        bytes[1000] ^= 0xff; // inside the scan data (IFD0)
        std::fs::write(f, &bytes).unwrap();
        set_mtime(f, SystemTime::now() - Duration::from_secs(1800));
        let rep = check(&lib);
        assert_eq!(rep.problems.len(), 1, "{rep:?}");
        assert_eq!(rep.problems[0].status, FixityStatus::ChangedOutside);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn flexdrum_saves_raise_no_alarm() {
        let (dir, lib, files) = setup("fx-save");
        let f = flexdrum_library::paths::canonical(&files[0]);
        let mut doc = flexdrum_imaging::document::ScanDocument::open(&f).unwrap();
        doc.settings.current_mut().unwrap().correction.brightness = Some(5);
        doc.save(&f, flexdrum_imaging::document::Flavor::Flexdrum)
            .unwrap();
        lib.refresh_file(&f, NOW, None).unwrap();
        // Checked right after the save and again once the file has settled.
        let rep = check(&lib);
        assert!(rep.problems.is_empty(), "{rep:?}");
        assert_eq!(lib.fixity_summary().unwrap().ok, 6);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_files_and_the_due_interval() {
        let (dir, lib, files) = setup("fx-missing");
        std::fs::remove_file(&files[1]).unwrap();
        let rep = lib
            .verify_fixity(
                &FixityOptions::default(),
                &AtomicBool::new(false),
                &mut |_, _, _| {},
            )
            .unwrap();
        // Everything was verified at import, so nothing is due yet.
        assert_eq!(rep.checked, 0);
        let rep = check(&lib);
        assert_eq!(rep.problems.len(), 1);
        assert_eq!(rep.problems[0].status, FixityStatus::Missing);
        assert_eq!(lib.fixity_summary().unwrap().missing, 1);
        assert_eq!(lib.fixity_problems().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_byte_budget_spreads_the_work_and_cancel_stops_it() {
        let (dir, lib, files) = setup("fx-budget");
        let rep = lib
            .verify_fixity(
                &FixityOptions {
                    due_days: None,
                    max_bytes: Some(1),
                },
                &AtomicBool::new(false),
                &mut |_, _, _| {},
            )
            .unwrap();
        assert_eq!(rep.checked, 1);
        assert_eq!(rep.remaining, files.len() - 1);
        let rep = lib
            .verify_fixity(
                &FixityOptions {
                    due_days: None,
                    max_bytes: None,
                },
                &AtomicBool::new(true),
                &mut |_, _, _| {},
            )
            .unwrap();
        assert!(rep.cancelled);
        assert_eq!(rep.checked, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_copies_are_counted_by_content() {
        let (dir, lib, files) = setup("fx-backup");
        let backup = dir.join("backup");
        let other = dir.join("backup2");
        std::fs::create_dir_all(&backup).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        // A good copy of the first scan in both folders, a damaged one of the second.
        std::fs::copy(&files[0], backup.join("a.fff")).unwrap();
        std::fs::copy(&files[0], other.join("a-again.fff")).unwrap();
        let mut bad = std::fs::read(&files[1]).unwrap();
        let at = bad.len() / 2;
        bad[at] ^= 1;
        std::fs::write(backup.join("b.fff"), bad).unwrap();
        lib.add_backup_folder(&backup).unwrap();
        lib.add_backup_folder(&other).unwrap();
        let rep = lib
            .scan_backups(&AtomicBool::new(false), &mut |_, _, _| {})
            .unwrap();
        assert_eq!(rep.hashed, 3, "{rep:?}");
        let rows = lib.scans(&Filter::default()).unwrap();
        let copies = |p: &PathBuf| {
            rows.iter()
                .find(|r| r.path == flexdrum_library::paths::canonical(p))
                .unwrap()
                .backup_copies
        };
        assert_eq!(copies(&files[0]), 2);
        assert_eq!(copies(&files[1]), 0, "a damaged copy does not count");
        let s = lib.fixity_summary().unwrap();
        assert_eq!((s.no_backup, s.one_backup, s.many_backups), (5, 0, 1));
        // A second scan reuses the hashes; removing a folder forgets its copies.
        let rep = lib
            .scan_backups(&AtomicBool::new(false), &mut |_, _, _| {})
            .unwrap();
        assert_eq!((rep.hashed, rep.cached), (0, 3));
        // A folder that is not there, or a search that was stopped, is reported, and the copies
        // that are already known stay.
        let away = dir.join("unplugged");
        std::fs::rename(&other, &away).unwrap();
        let rep = lib
            .scan_backups(&AtomicBool::new(false), &mut |_, _, _| {})
            .unwrap();
        assert_eq!(rep.unavailable.len(), 1, "{rep:?}");
        assert!(rep.unavailable[0].ends_with("backup2") && !rep.cancelled);
        assert_eq!(lib.fixity_summary().unwrap().many_backups, 1);
        std::fs::rename(&away, &other).unwrap();
        let rep = lib
            .scan_backups(&AtomicBool::new(true), &mut |_, _, _| {})
            .unwrap();
        assert!(rep.cancelled && rep.unavailable.is_empty(), "{rep:?}");
        // One that goes away during the search is reported too.
        let rep = lib
            .scan_backups(&AtomicBool::new(false), &mut |i, _, _| {
                if i == 0 {
                    std::fs::rename(&other, &away).unwrap();
                }
            })
            .unwrap();
        assert_eq!(rep.unavailable.len(), 1, "{rep:?}");
        std::fs::rename(&away, &other).unwrap();
        lib.remove_backup_folder(&other).unwrap();
        assert_eq!(lib.fixity_summary().unwrap().many_backups, 0);
        assert_eq!(lib.fixity_summary().unwrap().one_backup, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
