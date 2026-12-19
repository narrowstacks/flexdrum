//! A session recorded on a real Flextight 848 (firmware R185, Windows, FireWire, 2026-12-18),
//! replayed against the driver: connect, the usage log, the state backup's mode pages and a
//! holder strip read (60x60x3 holder), ended by the STOP that sends the holder back out. Made
//! with `flexctl bringup run --no-preview` and `flexctl bringup fixture`, which replaced the
//! serial number (#242). The 2026-12-10 recording had no STOP and left the holder in the drum.
//!
//! A driver change that sends anything else for these steps, or reads the answers differently,
//! fails here: check it against the scanner before re-recording.

use std::path::{Path, PathBuf};

use flextight::bringup::{self, Manifest, NoPreviewFiles};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/848-r185-holder")
}

#[test]
fn a_session_recorded_on_an_848_replays_command_for_command() {
    let m = Manifest::load(&fixture()).unwrap();
    assert!(!m.simulated);
    assert_eq!(m.firmware.as_deref(), Some("R185"));
    assert_eq!(m.serial.as_deref(), Some("FAKESN0000"));
    let names: Vec<_> = m.steps.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "connect",
            "usage-start",
            "state",
            "holder 01-60x60x3",
            "usage-end"
        ]
    );
    assert!(m.steps.iter().all(|s| s.ok), "{:#?}", m.steps);
    // The strip read as FlexColor's code for the 60x60x3 holder on the first try.
    assert!(
        m.steps[3].summary.contains("770b"),
        "{}",
        m.steps[3].summary
    );

    let out = std::env::temp_dir().join(format!("flextight-real-848-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let report = bringup::replay(&fixture(), &out, &mut NoPreviewFiles).unwrap();
    let _ = std::fs::remove_dir_all(&out);
    assert!(report.ok(), "{report:#?}");
    assert_eq!(report.served, report.total);
    assert!(report.total > 150, "{}", report.total);
}
