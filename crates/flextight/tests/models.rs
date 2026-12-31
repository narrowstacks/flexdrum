//! Every protocol 2 model the driver scans with, end to end against its simulator. None but the
//! 848 has been scanned with for real.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use flextight::calib_cache::Clock;
use flextight::cdb::Window;
use flextight::focus::FocusUse;
use flextight::frames;
use flextight::holders::{Detection, resolve_for};
use flextight::model::Model;
use flextight::scanner::{Acquired, ScanRequest, Scanner};
use flextight::sim::{SimConfig, test_chart};
use flextight::transport::{DataPhase, Result, ScsiDevice};
use flextight::{Error, SimSource};

const MODELS: [Model; 6] = [
    Model::F646,
    Model::X1,
    Model::F949,
    Model::X5,
    Model::F343,
    Model::F2848,
];

fn config(model: Model) -> SimConfig {
    SimConfig {
        model,
        ..SimConfig::default()
    }
}

fn open(model: Model) -> Scanner {
    Scanner::open(config(model).device().unwrap()).unwrap()
}

fn request(model: Model, frame: &str) -> ScanRequest {
    ScanRequest::whole_frame(frames::by_name(model, frame).unwrap())
}

/// The middle square centimeter of 60x60 but off center both ways, so a mirrored or shifted
/// scan does not match.
fn crop(model: Model, dpi: f32) -> ScanRequest {
    let mut r = request(model, "60x60");
    (r.crop_left, r.crop_top) = (1.0, 2.0);
    (r.crop_width, r.crop_height) = (1.5, 1.0);
    r.dpi = Some(dpi);
    r
}

/// Compares a grid of pixels with the film chart where the request says they lie.
fn matches_chart(model: Model, req: &ScanRequest, acq: &Acquired) {
    let plan = &acq.info.plan;
    let (w, h) = (acq.width as usize, acq.height());
    assert_eq!(h as u32, plan.lines, "{model:?}");
    let pitch = 2.54 / plan.dpi;
    let (left, top) = if req.preview {
        (0.0, 0.0)
    } else {
        (req.crop_left, req.crop_top)
    };
    let chart = |x: f32, y: f32, c| {
        let at = test_chart(left + x * pitch, top + y * pitch, c);
        (model.white_target(17406.0) * at + 35.0).min(16383.0)
    };
    let mut checked = 0;
    for i in 0..1600 {
        let (x, y) = (w * (i % 40) / 40, h * (i / 40) / 40);
        for c in 0..3 {
            // Skip the edges of the chart's grid lines, where a pixel's average is neither side.
            let (px, py) = (x as f32, y as f32);
            let want = chart(px, py, c);
            let near = [(-2.0, 0.0), (2.0, 0.0), (0.0, -2.0), (0.0, 2.0)];
            let flat = |&(dx, dy): &(f32, f32)| (chart(px + dx, py + dy, c) - want).abs() < 200.0;
            if !near.iter().all(flat) {
                continue;
            }
            checked += 1;
            let got = f32::from(acq.data[(y * w + x) * 3 + c]);
            assert!(
                (got - want).abs() < 150.0,
                "{model:?} at {} dpi, pixel ({x},{y}) channel {c}: {got}, want {want}",
                plan.dpi
            );
        }
    }
    assert!(checked > 2000, "{checked} pixels checked");
}

#[test]
fn a_preview_and_a_crop_reconstruct_the_film() {
    for model in MODELS {
        let mut s = open(model);
        assert_eq!(s.model, model);
        let mut preview = request(model, "60x60");
        preview.preview = true;
        let acq = s.acquire(&preview, &mut ()).unwrap();
        assert_eq!((acq.info.plan.take, acq.info.plan.dpi), (4, 800.0));
        assert_eq!(acq.width, 1998);
        matches_chart(model, &preview, &acq);
        for dpi in [1600.0, 3200.0] {
            let req = crop(model, dpi);
            let acq = s.acquire(&req, &mut ()).unwrap();
            assert_eq!(acq.info.plan.dpi, dpi, "{model:?}");
            matches_chart(model, &req, &acq);
        }
    }
}

#[test]
fn the_x1s_24x36x4_is_planned_in_focus() {
    let mut c = config(Model::X1);
    c.holder = Some(0x7707);
    let mut s = Scanner::open(c.device().unwrap()).unwrap();
    let mut r = request(Model::X1, "24x36x4");
    (r.crop_left, r.crop_top) = (0.5, 2.0);
    (r.crop_width, r.crop_height) = (2.0, 0.5);
    r.dpi = Some(1000.0);
    r.autofocus = true;
    let info = s.acquire(&r, &mut ()).unwrap().info;
    // The sweep has nothing to correct: the film is where the plan says.
    assert!(
        matches!(info.focus, FocusUse::Corrected(by) if by.abs() <= 25),
        "{:?}",
        info.focus
    );
}

#[test]
fn integration_stays_in_the_models_limits() {
    // The simulated auto-exposure always says 12000 µs.
    for (model, at_take_1) in [
        (Model::F646, 12000),
        (Model::X1, 12000),
        (Model::F949, 12000),
        (Model::X5, 8000),
        (Model::F343, 50000),
        (Model::F2848, 12000),
    ] {
        let acq = open(model).acquire(&crop(model, 3200.0), &mut ()).unwrap();
        assert_eq!(acq.info.integration_time, at_take_1, "{model:?}");
    }
}

#[test]
fn frames_scan_at_each_models_resolutions() {
    let dpi = |model, frame: &str, preview| {
        let mut r = request(model, frame);
        r.preview = preview;
        let p = open(model).plan(&r).unwrap();
        (p.take, p.dpi)
    };
    for (model, native) in [
        (Model::F646, 6300.0),
        (Model::X1, 6300.0),
        (Model::F949, 6300.0),
        (Model::X5, 6300.0),
        (Model::F343, 3200.0),
        (Model::F2848, 6800.0),
    ] {
        assert_eq!(dpi(model, "24x36", false), (1, native), "{model:?}");
    }
    assert_eq!(dpi(Model::X5, "24x36 HiRes", false), (1, 8000.0));
    // The bright lamps rule out the coarse takes of a wide field, previews included.
    assert_eq!(dpi(Model::F646, "4\"x5\"", true), (4, 510.0));
    assert_eq!(dpi(Model::F949, "4\"x5\"", true), (2, 1020.0));
    assert_eq!(dpi(Model::X5, "4\"x5\"", true), (1, 2040.0));
}

#[test]
fn holders_are_found_where_the_model_reads_them() {
    for model in MODELS {
        let r = open(model).detect_holder(&());
        if model == Model::F343 {
            assert!(matches!(r, Err(Error::InvalidRequest(_))), "{r:?}");
            continue;
        }
        let found = r.unwrap();
        assert_eq!(found, Detection::Code(0x760a), "{model:?}");
        assert_eq!(resolve_for(model, &found, &[]).unwrap().id, 55);
    }
}

/// Passes commands on and keeps them, with what was sent.
struct Tap(Box<dyn ScsiDevice>, Arc<Mutex<Vec<Sent>>>);
type Sent = (Vec<u8>, Vec<u8>);

impl ScsiDevice for Tap {
    fn execute(&mut self, cdb: &[u8], data: DataPhase<'_>, timeout: Duration) -> Result<usize> {
        let out = match &data {
            DataPhase::Out(d) => d.to_vec(),
            _ => Vec::new(),
        };
        self.1.lock().unwrap().push((cdb.to_vec(), out));
        self.0.execute(cdb, data, timeout)
    }
}

fn tapped(model: Model) -> (Scanner, Arc<Mutex<Vec<Sent>>>) {
    let sent = Arc::default();
    let tap = Tap(config(model).device().unwrap(), Arc::clone(&sent));
    (Scanner::open(Box::new(tap)).unwrap(), sent)
}

fn last_window(sent: &[Sent]) -> Window {
    let (_, d) = sent.iter().rfind(|(c, _)| c[0] == 0x24).unwrap();
    Window::decode(d).unwrap()
}

#[test]
fn the_646_and_x1_scan_more_lines_and_average_them_back() {
    for (model, factor, gap) in [
        (Model::F646, 2.0f64, 12),
        (Model::X1, 5.0 / 3.0, 10),
        (Model::F949, 1.0, 6),
    ] {
        let (mut s, sent) = tapped(model);
        let plan = s.acquire(&crop(model, 1600.0), &mut ()).unwrap().info.plan;
        let w = last_window(&sent.lock().unwrap());
        let raw = |v: u32| f64::from(v) * factor;
        assert_eq!(
            w.resolution,
            (1600.0 * 10000.0 * factor) as u32,
            "{model:?}"
        );
        assert_eq!(w.y, raw(plan.y) as u32);
        assert_eq!(w.lines, raw(plan.lines).ceil() as u32 + 2 * gap + 2);
        let mut preview = request(model, "60x60");
        preview.preview = true;
        s.acquire(&preview, &mut ()).unwrap();
        assert_eq!(last_window(&sent.lock().unwrap()).resolution, 8_000_000);
    }
}

/// A clock whose waits take no time: the simulator counts no lines during a focus sweep, and the
/// driver waits for them until its deadline.
#[derive(Default)]
struct Skip(Mutex<Duration>);

impl Clock for Skip {
    fn now(&self) -> Duration {
        *self.0.lock().unwrap()
    }
    fn sleep(&self, d: Duration) {
        *self.0.lock().unwrap() += d;
    }
}

/// Where the focus sweep comes, against the first white read, and how many times two equal
/// scans measured the white.
fn focus_order(model: Model, frame: &str) -> (bool, usize) {
    let (mut s, sent) = tapped(model);
    s.set_clock(Box::new(Skip::default()));
    let mut req = request(model, frame);
    (req.crop_left, req.crop_top) = (1.0, 1.0);
    (req.crop_width, req.crop_height) = (0.3, 0.1);
    req.dpi = Some(800.0);
    req.autofocus = true;
    let mut focus = Vec::new();
    for _ in 0..2 {
        focus.push(s.acquire(&req, &mut ()).unwrap().info.focus);
    }
    assert!(focus.iter().all(|f| *f != FocusUse::Off), "{model:?}");
    let sent = sent.lock().unwrap();
    // Scan mode 1, sub mode 2: the white.
    let white = |c: &[u8]| c[0] == 0xF0 && c[3] == 1 && c[2] == 1;
    let is_auto_exposure = |c: &[u8]| c[4] == 1;
    let whites: Vec<usize> = (0..sent.len())
        .filter(|&i| white(&sent[i].0) && !is_auto_exposure(&sent[i].0))
        .collect();
    let sweep = sent.iter().position(|(c, _)| c[0] == 0x1B && c[3] == 6);
    (sweep.unwrap() < whites[0], whites.len())
}

#[test]
fn wide_fields_focus_before_the_white_on_the_newer_models() {
    // 4x5 is 2040 dpi, below the 3000 the rule starts at; 60x60 is 3200.
    for model in [Model::X1, Model::F949, Model::X5] {
        assert_eq!(focus_order(model, "4\"x5\""), (true, 2), "{model:?}");
        assert_eq!(focus_order(model, "60x60"), (false, 1), "{model:?}");
    }
    for model in [Model::F646, Model::F2848] {
        assert_eq!(focus_order(model, "4\"x5\""), (false, 1), "{model:?}");
    }
}

#[test]
fn a_949_measures_a_wide_field_every_time() {
    for (model, whole, reused) in [
        (Model::F949, "4\"x5\"", false),
        (Model::X5, "4\"x5\"", false),
        (Model::F949, "60x60", true),
        (Model::X1, "4\"x5\"", true),
    ] {
        let mut s = open(model);
        let mut req = request(model, whole);
        req.crop_height = 0.1;
        s.acquire(&req, &mut ()).unwrap();
        let again = s.acquire(&req, &mut ()).unwrap();
        assert_eq!(again.info.calibration.reused, reused, "{model:?} {whole}");
    }
}

#[test]
fn what_a_model_cannot_do_is_refused_and_the_next_scan_works() {
    for model in MODELS {
        let mut s = open(model);
        match model {
            Model::F343 => {
                // Autofocus is skipped, as FlexColor does; asking to check it is refused.
                let mut req = crop(model, 1600.0);
                req.autofocus = true;
                assert_eq!(s.acquire(&req, &mut ()).unwrap().info.focus, FocusUse::Off);
                let r = s.check_focus(&req, &mut ());
                assert!(matches!(r, Err(Error::InvalidRequest(_))));
            }
            // Six 35 mm frames at full resolution: too many lines once doubled.
            Model::F646 | Model::X1 => {
                let r = s.plan(&request(model, "24x36x6"));
                assert!(matches!(r, Err(Error::InvalidRequest(_))), "{model:?}");
            }
            // The 848's 8000 dpi frame.
            Model::F2848 => {
                let r = s.acquire(&request(Model::F848, "24x36 HiRes"), &mut ());
                assert!(matches!(r, Err(Error::Unsupported(_))), "{r:?}");
            }
            _ => {
                let mut req = crop(model, 1600.0);
                req.crop_left = 6.0;
                assert!(s.acquire(&req, &mut ()).is_err());
            }
        }
        let req = crop(model, 1600.0);
        matches_chart(model, &req, &s.acquire(&req, &mut ()).unwrap());
    }
}

#[test]
fn the_simulator_answers_as_the_model_does() {
    for model in MODELS {
        let source = SimSource::new(config(model));
        let mut s = source.candidate().open().unwrap();
        assert_eq!(s.identity().0, format!("Imacon {}", model.product()));
        let conf = s.ext_conf().unwrap();
        let bright = matches!(model, Model::F949 | Model::X5);
        let fpga = if bright { (13, 5) } else { (10, 3) };
        assert_eq!((conf.main_fpga_id, conf.ccd_fpga_id), fpga, "{model:?}");
        assert_eq!(
            s.scanner_status().unwrap().slide_mode,
            model == Model::F646,
            "{model:?}"
        );
    }
    assert!(config(Model::RF).device().is_err());
}

#[test]
fn the_simulator_refuses_a_window_its_optics_cannot_give() {
    // Built with the 848's carriage positions and no line factor of its own.
    let (mut s, sent) = tapped(Model::F848);
    s.acquire(&crop(Model::F848, 1600.0), &mut ()).unwrap();
    let mut w = last_window(&sent.lock().unwrap());
    let mut sim = config(Model::F646).device().unwrap();
    let mut scan = |w: &Window| {
        let t = Duration::from_secs(1);
        let set = flextight::cdb::set_window();
        sim.execute(&set.bytes, DataPhase::Out(&w.encode()), t)
            .unwrap();
        let mut buf = [0u8; 8];
        sim.execute(
            &flextight::cdb::scan(1, 0).bytes,
            DataPhase::In(&mut buf),
            t,
        )
    };
    assert!(scan(&w).is_ok());
    let one = w.resolution;
    w.resolution = one * 2;
    assert!(scan(&w).is_ok());
    w.resolution = one * 3;
    assert!(scan(&w).is_err());
}
