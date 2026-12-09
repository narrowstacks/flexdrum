//! The stable API end to end on the simulated 848: list, open, capabilities, scan, cancel.

use flextight::api::{self, Film, Observer, ScanSpec, Session, Window, phase};

/// Records progress; cancels once `cancel_after` calls have been seen.
#[derive(Default)]
struct Recorder {
    calls: Vec<(f32, String)>,
    cancel_after: Option<usize>,
}

impl Observer for Recorder {
    fn progress(&mut self, fraction: f32, message: &str) {
        self.calls.push((fraction, message.to_owned()));
    }

    fn canceled(&self) -> bool {
        self.cancel_after.is_some_and(|n| self.calls.len() >= n)
    }
}

#[test]
fn session_is_send() {
    fn send<T: Send>() {}
    send::<Session>();
}

#[test]
fn list_open_scan_and_cancel_on_the_simulator() {
    let devices = api::list_devices(true).unwrap();
    let sim = devices.iter().find(|d| d.is_sim).expect("the simulator");
    assert_eq!(sim.id, api::SIM_ID);
    assert_eq!(
        (
            sim.vendor.as_str(),
            sim.product.as_str(),
            sim.model.as_str()
        ),
        ("Imacon", "Flextight 848", "Flextight 848")
    );
    assert!(sim.supported);

    let mut session = Session::open(&sim.id).unwrap();
    let caps = session.capabilities();
    assert_eq!(Some(&caps), sim.capabilities().as_ref());
    assert!(caps.prescan);
    assert!(caps.films.contains(&Film::Negative) && caps.films.contains(&Film::Positive));
    assert!(caps.max_area_mm.0 > 200.0 && caps.max_area_mm.1 > 200.0);

    // The simulator holds the 60x60 / 60x45 holder.
    let holder = session.detect_holder(&mut ()).unwrap();
    let frame = holder.frame.expect("a standard holder");
    assert_eq!(frame.name, "60x60 / 60x45");
    let low = *frame.dpis.last().unwrap();

    // A 10 x 8 mm window at the lowest resolution, the frame read from the holder.
    let spec = ScanSpec {
        window: Window::Mm {
            left: 20.0,
            top: 20.0,
            width: 10.0,
            height: 8.0,
        },
        dpi: Some(low),
        film: Film::Positive,
        ..ScanSpec::default()
    };
    let mut rec = Recorder::default();
    let scan = session.scan(&spec, &mut rec).unwrap();
    assert_eq!(scan.dpi, low);
    let px = |mm: f32| (mm / 25.4 * low).round() as u32;
    assert_eq!((scan.width, scan.height), (px(10.0), px(8.0)));
    assert_eq!(
        scan.data.len(),
        scan.width as usize * scan.height as usize * 3
    );
    assert!(scan.data.iter().any(|&v| v > 0), "the scan has image data");
    assert!(
        scan.data.iter().all(|&v| v % 4 == 0),
        "14-bit values shifted to 16"
    );
    assert_eq!(
        (scan.model.as_str(), scan.film),
        ("Flextight 848", Film::Positive)
    );
    assert_eq!(scan.frame, "60x60 / 60x45");
    assert_eq!(scan.info.plan.width, scan.width);

    let phases: Vec<&str> = rec.calls.iter().map(|(_, m)| m.as_str()).collect();
    for p in [
        phase::READING_HOLDER,
        phase::CALIBRATING,
        phase::SCANNING,
        phase::DONE,
    ] {
        assert!(phases.contains(&p), "{p} in {phases:?}");
    }
    let scanning: Vec<f32> = rec
        .calls
        .iter()
        .filter(|(_, m)| m == phase::SCANNING)
        .map(|(f, _)| *f)
        .collect();
    assert!(scanning.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(scanning.last(), Some(&1.0));

    // Canceled once calibration has begun: the scan stops, the session stays usable.
    let named = ScanSpec::new("60x60", spec.window, spec.dpi, Film::Negative);
    let mut canceling = Recorder {
        cancel_after: Some(1),
        ..Recorder::default()
    };
    let err = session.scan(&named, &mut canceling).unwrap_err();
    assert!(err.is_canceled() && !err.is_retryable(), "{err}");
    assert!(
        !canceling
            .calls
            .iter()
            .any(|(_, m)| m == phase::SCANNING || m == phase::DONE)
    );

    // The same session scans again, here a preview of the whole named frame.
    let preview = ScanSpec {
        preview: true,
        ..named
    };
    let scan = session.scan(&preview, &mut ()).unwrap();
    assert_eq!(scan.frame, "60x60");
    assert!(scan.width > 0 && scan.height > 0);
}

#[test]
fn bad_requests_fail_without_touching_the_connection() {
    let mut session = Session::open(api::SIM_ID).unwrap();
    let outside = ScanSpec::new(
        "60x60",
        Window::Mm {
            left: 60.0,
            top: 0.0,
            width: 10.0,
            height: 10.0,
        },
        None,
        Film::Negative,
    );
    let err = session.scan(&outside, &mut ()).unwrap_err();
    assert!(matches!(err, flextight::Error::InvalidRequest(_)), "{err}");
    assert!(!err.is_retryable() && !err.connection_lost());

    let unknown = ScanSpec::new("70x90", Window::Whole, None, Film::Negative);
    assert!(matches!(
        session.scan(&unknown, &mut ()),
        Err(flextight::Error::InvalidRequest(_))
    ));

    assert!(matches!(
        Session::open("no-such-scanner"),
        Err(e) if e.is_disconnect()
    ));
}
