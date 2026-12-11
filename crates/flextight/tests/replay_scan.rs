//! A small scan recorded on a real Flextight 848 (firmware R185, Windows, FireWire, 2026-12-10),
//! found through discovery as a [`ReplaySource`] and scanned again with the same request. Made
//! with `flexctl --no-app-settings --record <dir> scan --frame 60x60x3 --dpi 200 --crop
//! 1,1,0.5,0.5 --export small.jpg` and `flexctl bringup fixture`, which replaced the serial
//! number (#74).
//!
//! The scan covers connect, calibration (dark, white, black offset), focus and exposure set-up,
//! the image reads and the end-of-scan waits. A driver change that sends anything else for this
//! scan, or reads the answers differently, fails here: check it against the scanner before
//! re-recording.

use std::path::{Path, PathBuf};

use flextight::api::{self, Film, ScanSpec, Session, Window};
use flextight::model::Model;
use flextight::{ReplaySource, discover};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/848-r185-scan")
}

/// What `flexctl scan` asked for: the 60x60x3 frame, a 5 mm square 10 mm in from its top-left,
/// 200 dpi, positive, FlexColor's white level, no zoom and no autofocus.
fn recorded_request() -> ScanSpec {
    ScanSpec {
        frame: Some("60x60x3".into()),
        window: Window::Mm {
            left: 10.0,
            top: 10.0,
            width: 5.0,
            height: 5.0,
        },
        dpi: Some(200.0),
        film: Film::Positive,
        white_level: Some(api::FLEXCOLOR_WHITE_LEVEL),
        zoom: false,
        preview: false,
        autofocus: false,
    }
}

#[test]
fn a_scan_recorded_on_an_848_replays_command_for_command() {
    let source = ReplaySource::new(fixture());
    let found = discover(&[&source]);
    assert!(found.errors.is_empty(), "{:?}", found.errors);
    let [candidate] = &found.candidates[..] else {
        panic!("{:?}", found.candidates);
    };
    assert_eq!(candidate.model, Model::F848);
    assert_eq!(candidate.name, "Imacon Flextight 848");
    assert!(candidate.simulated);

    let mut session = Session::from_candidate(candidate).unwrap();
    assert_eq!(session.firmware_revision(), "R185");
    assert_eq!(session.serial(), "FAKESN0000");
    let scan = session.scan(&recorded_request(), &mut ()).unwrap();

    let replay = source.replay().unwrap();
    assert_eq!(replay.mismatch(), None);
    let (served, total) = replay.progress();
    assert_eq!(served, total);
    assert!(total > 200, "{total}");
    // The optics deliver 800 dpi at this frame, so the 5 mm crop is 157 px square.
    assert_eq!((scan.width, scan.height), (157, 157));
    assert!((scan.dpi - 800.0).abs() < 1.0, "{}", scan.dpi);
    assert_eq!(scan.data.len(), 157 * 157 * 3);
}
