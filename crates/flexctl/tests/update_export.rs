//! `flexctl update-export --source` takes only the scan the export was made from (issue 900).

use std::path::Path;
use std::process::{Command, Output};

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::document::Flavor;

fn flexctl(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_flexctl"))
        .current_dir(dir)
        .args(args)
        .env("FLEXDRUM_CONFIG_DIR", dir.join("cfg"))
        .env_remove("FLEXDRUM_NO_APP_SETTINGS")
        .output()
        .unwrap()
}

#[test]
fn a_different_source_scan_needs_any_source() {
    let dir = std::env::temp_dir().join(format!("flexctl-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("cfg")).unwrap();
    let scans = dir.join("scans");
    let files = flexdrum_library::fixtures::write_folder(&scans).unwrap();
    let (source, other) = (files[0].to_str().unwrap(), files[1].to_str().unwrap());
    let ok = |args: &[&str]| {
        let out = flexctl(&dir, args);
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "{args:?}: {err}");
        err
    };
    ok(&["library", "import", scans.to_str().unwrap()]);
    ok(&["convert", source, "--export", "a.jpg", "--link"]);
    let export = dir.join("a.jpg");
    let before = std::fs::read(&export).unwrap();

    let out = flexctl(&dir, &["update-export", "a.jpg", "--source", other]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("is not the file a.jpg was made from"), "{err}");
    assert_eq!(std::fs::read(&export).unwrap(), before, "left as it was");

    // The source itself, moved, needs no --any-source; the other scan does.
    let moved = dir.join("moved.fff");
    std::fs::copy(source, &moved).unwrap();
    let moved = moved.to_str().unwrap();
    assert!(ok(&["update-export", "a.jpg", "--source", moved]).contains("updated a.jpg"));
    // --force is for an export edited elsewhere: it does not cover the source.
    let out = flexctl(
        &dir,
        &["update-export", "a.jpg", "--source", other, "--force"],
    );
    assert_eq!(out.status.code(), Some(1));
    // Settings saved into the source where it is: still the scan that the lookup finds.
    let mut doc = flexdrum_imaging::workflow::open_scan_file(&files[0]).unwrap();
    doc.settings.current_mut().unwrap().name = Some("Saved later".into());
    doc.save(&files[0], Flavor::Flexdrum).unwrap();
    ok(&["update-export", "a.jpg", "--source", source]);
    ok(&["update-export", "a.jpg", "--source", other, "--any-source"]);
    let _ = std::fs::remove_dir_all(&dir);
}
