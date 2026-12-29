//! `flexctl scan` as another program drives it (docs/cli.md, "Driving flexctl from another
//! program"), against the simulator: the JSON result, scanning without a 3F, leaving the app's
//! config folder alone, and stopping on a signal.

use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::Stdio;
use std::process::{Command, Output};

const FLEXCTL: &str = env!("CARGO_BIN_EXE_flexctl");

/// A fresh folder for one test, with a `cfg` config folder holding app settings that differ from
/// the defaults: a 32 px export size, and exports linked to their scan.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("flexctl-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("cfg")).unwrap();
    std::fs::write(
        dir.join("cfg/settings.json"),
        r#"{"export": {"long_edge": 32}, "link_exports": true}"#,
    )
    .unwrap();
    dir
}

fn flexctl(dir: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(FLEXCTL);
    c.current_dir(dir)
        .args(args)
        .env("FLEXDRUM_CONFIG_DIR", dir.join("cfg"))
        .env_remove("FLEXDRUM_NO_APP_SETTINGS")
        .env_remove("FLEXDRUM_SIM_IMAGE")
        .env_remove("FLEXDRUM_SIM_STRIP")
        .env_remove("FLEXDRUM_SIM_SPEED");
    c
}

/// A small, quick simulator scan with `args` added.
fn scan(dir: &Path, args: &[&str]) -> Output {
    let mut all = vec!["scan", "--sim", "--frame", "24x36", "--dpi", "400"];
    all.extend_from_slice(args);
    flexctl(dir, &all).output().unwrap()
}

fn json(out: &Output) -> serde_json::Value {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn scan_json_lists_the_files_written() {
    let dir = folder("json");
    let r = json(&scan(
        &dir,
        &[
            "-o", "a.fff", "--linear", "a.tif", "--export", "a.jpg", "--json",
        ],
    ));
    assert!(r["elapsed_ms"].as_u64().is_some());
    assert_eq!(r["film"], "positive");
    assert!(r["model"].as_str().unwrap().contains("848"));
    let files = r["files"].as_array().unwrap();
    let kinds: Vec<&str> = files.iter().map(|f| f["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["fff", "export", "linear"]);
    for f in files {
        assert!(dir.join(f["path"].as_str().unwrap()).is_file(), "{f}");
        assert!(f["width"].as_u64().unwrap() > 0 && f["height"].as_u64().unwrap() > 0);
        assert!(f["dpi"].as_f64().unwrap() > 0.0);
    }
    let linear = &files[2];
    assert_eq!(
        (&linear["format"], &linear["bits"]),
        (&"tiff".into(), &16.into())
    );
    assert_eq!(linear["width"], r["width"]);
    assert_eq!(
        (&files[1]["format"], &files[1]["bits"]),
        (&"jpeg".into(), &8.into())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn scan_without_output_writes_only_the_exports() {
    let dir = folder("no-output");
    let r = json(&scan(&dir, &["--linear", "lin.tif", "--json"]));
    assert_eq!(r["files"].as_array().unwrap().len(), 1);
    assert_eq!(files_in(&dir), ["cfg", "lin.tif"]);
    // With nothing to write, -o is still required (a usage error).
    let none = scan(&dir, &[]);
    assert_eq!(none.status.code(), Some(2));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn preview_reads_the_holder_and_scans_it_at_preview_resolution() {
    let dir = folder("preview");
    // No frame: the simulator's inserted 60x60 holder, previewed at take 4 (800 dpi native).
    let out = flexctl(&dir, &["preview", "--sim", "-o", "p.fff", "--json"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("frame 60x60"));
    let r = json(&out);
    assert_eq!(r["dpi"], 800.0);
    assert_eq!(r["files"][0]["kind"], "fff");
    assert!(dir.join("p.fff").is_file());
    // A named frame, and no outputs at all: the preview still runs and writes nothing.
    let r = json(
        &flexctl(&dir, &["preview", "--sim", "--frame", "24x36", "--json"])
            .output()
            .unwrap(),
    );
    assert_eq!(r["dpi"], 1575.0);
    assert_eq!(r["files"].as_array().unwrap().len(), 0);
    assert_eq!(files_in(&dir), ["cfg", "p.fff"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn no_app_settings_uses_the_defaults_and_leaves_the_config_folder_alone() {
    let dir = folder("no-app");
    let cfg = dir.join("cfg");
    let before = std::fs::read(cfg.join("settings.json")).unwrap();
    // Following the app: its 32 px export size.
    let follow = json(&scan(&dir, &["--export", "follow.jpg", "--json"]));
    assert_eq!(follow["files"][0]["width"].as_u64().unwrap().max(32), 32);
    // Leaving it alone, by flag and by environment: full size, and nothing in the folder
    // changes, even with a name template (no counters) and a 3F an export could link to.
    let args = [
        "-o",
        ".",
        "--export",
        ".",
        "--export-format",
        "jpeg",
        "--name-template",
        "{name}_x",
        "--json",
    ];
    let mut with_flag = vec!["--no-app-settings"];
    with_flag.extend_from_slice(&args);
    let flag = json(&scan(&dir, &with_flag));
    let mut env = flexctl(&dir, &[]);
    env.args(["scan", "--sim", "--frame", "24x36", "--dpi", "400"])
        .args(args)
        .env("FLEXDRUM_NO_APP_SETTINGS", "1");
    let by_env = json(&env.output().unwrap());
    for r in [&flag, &by_env] {
        let export = &r["files"][1];
        assert_eq!(export["kind"], "export");
        assert_eq!(export["width"], r["width"], "{r}");
    }
    assert_eq!(files_in(&cfg), ["settings.json"]);
    assert_eq!(std::fs::read(cfg.join("settings.json")).unwrap(), before);
    // --link would record the export in the library: refused before scanning.
    let link = scan(&dir, &["--no-app-settings", "--export", "l.jpg", "--link"]);
    assert_eq!(link.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&link.stderr).contains("--no-app-settings"));
    assert!(!dir.join("l.jpg").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn progress_json_is_one_object_per_line() {
    let dir = folder("progress");
    let out = scan(&dir, &["--linear", "p.tif", "--progress", "json"]);
    assert!(out.status.success());
    let lines: Vec<serde_json::Value> = String::from_utf8_lossy(&out.stderr)
        .lines()
        .filter(|l| l.starts_with('{'))
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines[0]["phase"], "calibrating");
    let last = lines.last().unwrap();
    assert_eq!(
        (&last["phase"], last["fraction"].as_f64()),
        (&"scanning".into(), Some(1.0))
    );
    assert!(
        lines
            .iter()
            .all(|l| (0.0..=1.0).contains(&l["fraction"].as_f64().unwrap()))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// SIGINT mid-scan: the driver stops, nothing is left behind, and the exit code is 130.
#[cfg(unix)]
#[test]
fn sigint_stops_the_scan_and_removes_its_files() {
    use std::io::{BufRead, BufReader};

    let dir = folder("cancel");
    let mut child = flexctl(
        &dir,
        &[
            "scan",
            "--sim",
            "--frame",
            "24x36",
            "--dpi",
            "400",
            "-o",
            "c.fff",
            "--linear",
            "c.tif",
            "--progress",
            "json",
        ],
    )
    // Realistic timing, so the scan is still running when the signal comes.
    .env("FLEXDRUM_SIM_SPEED", "1")
    .stderr(Stdio::piped())
    .stdout(Stdio::null())
    .spawn()
    .unwrap();
    let mut stderr = BufReader::new(child.stderr.take().unwrap());
    let mut line = String::new();
    while stderr.read_line(&mut line).unwrap() > 0 && !line.contains("\"scanning\"") {
        line.clear();
    }
    assert!(line.contains("\"scanning\""), "the scan never started");
    // SAFETY: signals our own child, which is still running (its stderr is open).
    unsafe {
        libc::kill(child.id() as libc::pid_t, libc::SIGINT);
    }
    let mut rest = String::new();
    std::io::Read::read_to_string(&mut stderr, &mut rest).unwrap();
    let status = child.wait().unwrap();
    assert_eq!(status.code(), Some(130), "{rest}");
    assert!(rest.contains("canceled"), "{rest}");
    assert_eq!(files_in(&dir), ["cfg"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn capabilities_json_lists_frames_and_films() {
    let dir = folder("capabilities");
    let v = json(
        &flexctl(&dir, &["capabilities", "--sim", "--json"])
            .output()
            .unwrap(),
    );
    assert_eq!(v["id"], "sim");
    assert_eq!(v["simulator"], true);
    assert!(v["max_width_cm"].as_f64().unwrap() > 20.0);
    let films: Vec<&str> = v["films"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap())
        .collect();
    assert_eq!(films, ["negative", "positive", "bw", "bw-positive"]);
    let frame = v["frames"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "24x36")
        .expect("the 24x36 frame");
    let dpis = frame["dpis"].as_array().unwrap();
    assert!(dpis[0].as_f64().unwrap() > dpis[1].as_f64().unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn white_level_is_checked_and_scans() {
    let dir = folder("white-level");
    let ok = scan(
        &dir,
        &[
            "--no-app-settings",
            "--white-level",
            "0.9",
            "--linear",
            "lin.tif",
        ],
    );
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert!(dir.join("lin.tif").is_file());
    let bad = scan(
        &dir,
        &[
            "--no-app-settings",
            "--white-level",
            "3",
            "--linear",
            "bad.tif",
        ],
    );
    assert_eq!(bad.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("white level"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The cable comes out mid-scan: `--keep-partial` writes the rows read to a 3F marked partial
/// (no exports) and still fails; without it nothing is written.
#[test]
fn keep_partial_writes_the_rows_read_and_still_fails() {
    let dir = folder("partial");
    let lost = ["--sim-fault", "unplug-after=3", "--export", "k.jpg"];
    let out = scan(
        &dir,
        &[&lost[..], &["-o", "k.fff", "--keep-partial", "--json"]].concat(),
    );
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("error: the scanner disconnected"),
        "{stderr}"
    );
    assert_eq!(files_in(&dir), ["cfg", "k.fff"], "the 3F alone");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let e = &v["error"];
    assert!(e["message"].as_str().unwrap().contains("disconnected"));
    let (rows, planned) = (
        e["partial"]["rows"].as_u64().unwrap(),
        e["partial"]["planned_rows"].as_u64().unwrap(),
    );
    assert!(rows > 0 && rows < planned, "{rows} of {planned}");
    let file = &e["partial"]["files"][0];
    assert_eq!(
        (&file["kind"], &file["path"]),
        (&"fff".into(), &"k.fff".into())
    );
    assert_eq!(file["height"].as_u64(), Some(rows));

    let inspected = json(
        &flexctl(&dir, &["inspect", "k.fff", "--json"])
            .output()
            .unwrap(),
    );
    assert_eq!(inspected["height"].as_u64(), Some(rows));
    let provenance = inspected["provenance"].to_string();
    assert!(
        provenance.contains(&format!("partial scan: {rows} of {planned} rows")),
        "{provenance}"
    );

    let out = scan(&dir, &[&lost[..], &["-o", "n.fff"]].concat());
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        files_in(&dir),
        ["cfg", "k.fff"],
        "nothing new without --keep-partial"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn export_json_reports_the_resolution_and_depth_in_the_file() {
    use flexdrum_imaging::tiff::{TiffFile, tag};
    let dir = folder("ppi");
    // A print size, and the app's 32 px resize at the scan's own 400 dpi scaled down.
    let cases: [(&[&str], Option<f64>); 2] = [
        (
            &["--export", "print.tif", "--ppi", "300", "--json"],
            Some(300.0),
        ),
        (&["--export", "resized.tif", "--json"], None),
    ];
    for (args, want) in cases {
        let r = json(&scan(&dir, args));
        let f = &r["files"][0];
        let t = TiffFile::open(&dir.join(f["path"].as_str().unwrap())).unwrap();
        let ifd = &t.ifds[0];
        let in_file = ifd.rational(t.order, tag::X_RESOLUTION).unwrap();
        let reported = f["dpi"].as_f64().unwrap();
        assert!(
            (reported - in_file).abs() < 0.01,
            "{args:?}: {reported} vs {in_file}"
        );
        match want {
            Some(ppi) => assert!((reported - ppi).abs() < 0.01, "{args:?}: {reported}"),
            None => assert!(reported > 0.0 && reported < 400.0, "{reported}"),
        }
        let bits = ifd.uint(t.order, tag::BITS_PER_SAMPLE).unwrap();
        assert_eq!(f["bits"].as_u64(), Some(u64::from(bits)), "{args:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn inspect_compares_previews_without_reading_the_full_scan() {
    use flexdrum_imaging::document::ScanDocument;
    use flexdrum_imaging::tiff::tag;

    let dir = folder("inspect-previews");
    let path = dir.join("a.fff");
    json(&scan(&dir, &["--flexcolor", "-o", "a.fff", "--json"]));
    let inspect = || {
        json(
            &flexctl(
                &dir,
                &["inspect", "a.fff", "--compare", "previews", "--json"],
            )
            .output()
            .unwrap(),
        )
    };
    let original = inspect();
    for key in ["mean_difference", "max_difference", "p99_difference"] {
        assert_eq!(original["compare"][key].as_array().unwrap().len(), 3);
    }

    // The strict writer makes a big-endian classic TIFF with one full-size strip.
    // Point only that strip past EOF. Both previews and all settings remain readable.
    let mut bytes = std::fs::read(&path).unwrap();
    assert_eq!(&bytes[..4], b"MM\0*");
    let ifd = u32::from_be_bytes(bytes[4..8].try_into().unwrap()) as usize;
    let count = u16::from_be_bytes(bytes[ifd..ifd + 2].try_into().unwrap()) as usize;
    let entry = bytes[ifd + 2..ifd + 2 + count * 12]
        .as_chunks_mut::<12>()
        .0
        .iter_mut()
        .find(|e| e[..2] == tag::STRIP_OFFSETS.to_be_bytes())
        .unwrap();
    entry[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
    std::fs::write(&path, bytes).unwrap();
    assert!(ScanDocument::open(&path).is_err());
    assert_eq!(inspect(), original);
    let _ = std::fs::remove_dir_all(dir);
}
