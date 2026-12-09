//! The stable API end to end on the simulated 848: list, open, capabilities, scan, cancel.

use flextight::api::{self, Film, Observer, ScanSpec, Session, Window, phase};
use flextight::sim::{SimConfig, SimFaults};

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
    assert!(err.partial.is_none(), "canceled before the first row");
    let err = err.error;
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
    assert!(err.partial.is_none());
    let err = err.error;
    assert!(matches!(err, flextight::Error::InvalidRequest(_)), "{err}");
    assert!(!err.is_retryable() && !err.connection_lost());

    let unknown = ScanSpec::new("70x90", Window::Whole, None, Film::Negative);
    assert!(matches!(
        session
            .scan(&unknown, &mut ())
            .map_err(flextight::Error::from),
        Err(flextight::Error::InvalidRequest(_))
    ));

    assert!(matches!(
        Session::open("no-such-scanner"),
        Err(e) if e.is_disconnect()
    ));
}

/// Film whose base is very clear (density 0.01) everywhere, as a negative's rebate can be.
fn clear_base_session() -> Session {
    use flextight::sim::{SimConfig, SimImage};
    use std::sync::Arc;
    let image = SimImage::new(64, 64, Arc::new(vec![16000; 64 * 64 * 3])).unwrap();
    Session::open_sim(SimConfig {
        image: Some(image),
        ..SimConfig::default()
    })
    .unwrap()
}

fn median(data: &[u16]) -> u16 {
    let mut v = data.to_vec();
    v.sort_unstable();
    v[v.len() / 2]
}

#[test]
fn negatives_keep_clear_base_below_full_scale_and_flexcolors_level_still_clips() {
    let mut session = clear_base_session();
    let window = Window::Mm {
        left: 10.0,
        top: 10.0,
        width: 20.0,
        height: 20.0,
    };
    let low = *session.capabilities().frames[0].dpis.last().unwrap();
    let negative = ScanSpec::new("60x60", window, Some(low), Film::Negative);

    let scan = session.scan(&negative, &mut ()).unwrap();
    assert_eq!(scan.white_level, api::NEGATIVE_WHITE_LEVEL);
    assert!((scan.info.white_target - 0.9 * 16383.0).abs() < 0.01);
    let max = *scan.data.iter().max().unwrap();
    assert!(max < 65532, "clear base clipped: {max}");
    // Base at 16000 / 16383 of open light, open light at 90 % of full scale.
    let want = 0.9 * 16000.0 / 16383.0 * 65532.0;
    let got = f32::from(median(&scan.data));
    assert!(
        (got - want).abs() < want * 0.03,
        "base {got}, want about {want}"
    );

    // FlexColor's level, asked for: the same base clips, as it always did.
    let flexcolor = ScanSpec {
        white_level: Some(api::FLEXCOLOR_WHITE_LEVEL),
        ..negative.clone()
    };
    let scan = session.scan(&flexcolor, &mut ()).unwrap();
    assert_eq!(scan.info.white_target, 17406.0);
    assert_eq!(median(&scan.data), 65532);

    // Positives default to FlexColor's level.
    let positive = ScanSpec {
        film: Film::Positive,
        ..negative.clone()
    };
    let scan = session.scan(&positive, &mut ()).unwrap();
    assert_eq!(scan.info.white_target, 17406.0);
    assert_eq!(scan.white_level, api::FLEXCOLOR_WHITE_LEVEL);

    let nonsense = ScanSpec {
        white_level: Some(0.0),
        ..negative
    };
    assert!(matches!(
        session
            .scan(&nonsense, &mut ())
            .map_err(flextight::Error::from),
        Err(flextight::Error::InvalidRequest(_))
    ));
}

/// A simulator session whose faults the test plays, and a small scan of its 60x60 frame.
fn sim_session() -> (Session, SimFaults, ScanSpec) {
    let config = SimConfig::default();
    let faults = config.faults.clone();
    let window = Window::Mm {
        left: 20.0,
        top: 20.0,
        width: 10.0,
        height: 8.0,
    };
    let spec = ScanSpec::new("60x60", window, Some(800.0), Film::Negative);
    (Session::open_sim(config).unwrap(), faults, spec)
}

#[test]
fn a_scan_that_loses_its_scanner_hands_back_the_rows_read() {
    let (mut s, faults, spec) = sim_session();
    let whole = s.scan(&spec, &mut ()).unwrap();
    faults.unplug_after(3);
    let err = s.scan(&spec, &mut ()).unwrap_err();
    assert!(err.error.is_disconnect(), "{err:?}");
    // `?` into the crate's error keeps working.
    let plain: flextight::Error = s.scan(&spec, &mut ()).map_err(Into::into).unwrap_err();
    assert!(plain.connection_lost());
    // Another error type (a remote session's, say) takes the failure with its rows.
    let err = err.map(|e| e.to_string());
    assert_eq!(err.to_string(), err.error);
    let partial = err.partial.expect("rows were read");
    let p = &partial.scan;
    // Three READs carry a few lines each.
    assert!(p.height > 0 && p.height < whole.height, "{} rows", p.height);
    assert_eq!(partial.planned_rows, whole.height);
    assert_eq!(p.info.plan.lines, whole.height);
    assert_eq!(
        (p.width, p.dpi, &p.frame),
        (whole.width, whole.dpi, &whole.frame)
    );
    assert_eq!(p.data.len(), p.width as usize * 3 * p.height as usize);
    assert_eq!(
        p.data[..],
        whole.data[..p.data.len()],
        "the same rows, shifted alike"
    );

    // Lost before the first row: nothing to hand back.
    faults.replug();
    let (mut s, faults, spec) = sim_session();
    faults.unplug_after(0);
    let err = s.scan(&spec, &mut ()).unwrap_err();
    assert!(
        err.error.is_disconnect() && err.partial.is_none(),
        "{err:?}"
    );
}

/// Cancels once 4 of a scan's `rows` have been reported.
struct CancelAfter {
    rows: u32,
    seen: f32,
}

impl Observer for CancelAfter {
    fn progress(&mut self, fraction: f32, message: &str) {
        if message == phase::SCANNING {
            self.seen = fraction;
        }
    }

    fn canceled(&self) -> bool {
        self.seen * self.rows as f32 >= 4.0
    }
}

#[test]
fn a_canceled_scan_hands_back_the_rows_read() {
    let (mut s, _faults, spec) = sim_session();
    let rows = s.scan(&spec, &mut ()).unwrap().height;
    let mut obs = CancelAfter { rows, seen: 0.0 };
    let err = s.scan(&spec, &mut obs).unwrap_err();
    assert!(err.error.is_canceled(), "{err:?}");
    let partial = err.partial.expect("rows were read before the cancel");
    assert!(
        partial.scan.height >= 4 && partial.scan.height < rows,
        "{}",
        partial.scan.height
    );
    assert_eq!(partial.planned_rows, rows);
    // The session scans again.
    assert_eq!(s.scan(&spec, &mut ()).unwrap().height, rows);
}
