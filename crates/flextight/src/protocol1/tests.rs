use std::sync::{Arc, Mutex};

use flextight_transport::{DataPhase, ScsiDevice};

use super::*;
use crate::calib_cache::Clock;
use crate::frames;
use crate::scanner::{Acquired, plan_scan};
use crate::sim::{SimConfig, SimProtocol1, test_chart};

const MODELS: [Model; 6] = [
    Model::Photo,
    Model::Precision,
    Model::Precision2,
    Model::Precision3,
    Model::Progression,
    Model::Progression3,
];

/// A clock that only moves when slept on.
#[derive(Clone, Default)]
struct FakeClock(Arc<Mutex<Duration>>);

impl Clock for FakeClock {
    fn now(&self) -> Duration {
        *self.0.lock().unwrap()
    }
    fn sleep(&self, d: Duration) {
        *self.0.lock().unwrap() += d;
    }
}

/// The commands a scanner got, with what was sent along.
type Sent = Arc<Mutex<Vec<(Vec<u8>, Vec<u8>)>>>;

struct Recorded(SimProtocol1, Sent);

impl ScsiDevice for Recorded {
    fn execute(
        &mut self,
        cdb: &[u8],
        data: DataPhase<'_>,
        timeout: Duration,
    ) -> flextight_transport::Result<usize> {
        let out = match &data {
            DataPhase::Out(d) => d.to_vec(),
            _ => Vec::new(),
        };
        self.1.lock().unwrap().push((cdb.to_vec(), out));
        self.0.execute(cdb, data, timeout)
    }
}

fn open(sim: SimProtocol1) -> (Scanner, Sent) {
    let sent = Sent::default();
    let mut s = Scanner::open(Box::new(Recorded(sim, sent.clone()))).unwrap();
    s.set_clock(Box::new(FakeClock::default()));
    (s, sent)
}

fn small_scan(model: Model, frame: &str, take: u8) -> ScanRequest {
    let frame = frames::by_name(model, frame).unwrap();
    let mut req = ScanRequest::whole_frame(frame);
    let native = plan_scan(&req, &Calibration::for_model(model)).unwrap().dpi;
    req.dpi = Some(native / f32::from(take));
    (req.crop_left, req.crop_top) = (1.3, 0.8);
    (req.crop_width, req.crop_height) = (1.1, 0.4);
    req
}

/// Compares a scan with the chart at the film position its plan names.
fn check_chart(a: &Acquired, what: &str) {
    let p = &a.info.plan;
    assert_eq!((a.width, a.height() as u32), (p.width, p.lines), "{what}");
    let cm = 2.54 / p.dpi;
    let (mut off, mut n) = (0, 0);
    for y in (0..p.lines).step_by(7) {
        for x in (0..p.width).step_by(5) {
            for c in 0..3 {
                let film = test_chart((p.x + x) as f32 * cm, (p.y + y) as f32 * cm, c);
                let want = (17406.0 * film + 35.0).min(16383.0);
                let got = f32::from(a.data[((y * p.width + x) * 3) as usize + c]);
                n += 1;
                off += u32::from((got - want).abs() > 120.0);
            }
        }
    }
    // A pixel on the edge of a grid line may fall on either side.
    assert!(off * 100 < n, "{what}: {off} of {n} samples are wrong");
}

#[test]
fn a_window_is_laid_out_as_flexcolor_sends_it() {
    let model = Model::Photo;
    let cal = Calibration::for_model(model);
    let mut req = small_scan(model, "60x60", 4);
    let l = Layout::new(model, &plan_scan(&req, &cal).unwrap());
    // 800 dpi: the crop is 409..755 of 1998 pixels, seen from the other side, plus 6 reference
    // pixels.
    assert_eq!(
        (l.window.x, l.window.width, l.lead),
        (1998 - 755 + 6, 346, 0)
    );
    let b = l.window.encode();
    assert_eq!(b.len(), 0x54);
    assert_eq!(b[7], 0x4C);
    assert_eq!(b[0x0A..0x0E], 8_000_000u32.to_be_bytes());
    assert_eq!(b[0x16..0x1A], 346u32.to_be_bytes());
    assert_eq!(b[0x1A..0x1E], 126u32.to_be_bytes());
    assert_eq!(b[0x30..0x38], [0, 1, 0, 4, 0, 230, 0, 3]);
    assert_eq!(b[0x40..0x44], 21700u32.to_be_bytes());
    assert_eq!(
        b[0x44..0x54],
        [0, 0, 0, 2, 0, 0, 15, 0, 0, 1, 0, 0, 0, 0, 0, 180]
    );
    assert_eq!(Window::decode(&b), Some(l.window));

    // Takes 1 and 2 read from the start of the sensor's line.
    req.dpi = Some(3200.0);
    let l = Layout::new(model, &plan_scan(&req, &cal).unwrap());
    assert_eq!((l.window.x, l.lead), (0, 7992 - 1638 - 1386 + 24));

    // The other scanners see the film as it is; the long holder has its own drum start.
    let req = small_scan(Model::Precision2, "60x60", 4);
    let cal = Calibration::for_model(Model::Precision2);
    let l = Layout::new(Model::Precision2, &plan_scan(&req, &cal).unwrap());
    assert_eq!((l.window.x, l.window.kind), (409 + 6, 0));
    let long = small_scan(model, "60x180", 4);
    let plan = plan_scan(&long, &Calibration::for_model(model)).unwrap();
    assert_eq!(Layout::new(model, &plan).window.drum_pos, 12700);
}

#[test]
fn every_model_scans_its_film_at_every_take() {
    for model in MODELS {
        for &take in model.ccd().takes {
            let (mut s, _) = open(SimProtocol1::new(model));
            let a = s
                .acquire(&small_scan(model, "60x60", take), &mut ())
                .unwrap();
            assert_eq!(a.info.plan.take, take);
            check_chart(&a, &format!("{model:?} take {take}"));
        }
    }
}

#[test]
fn a_preview_shows_the_whole_frame() {
    for model in MODELS {
        let (mut s, _) = open(SimProtocol1::new(model));
        let mut req = ScanRequest::whole_frame(frames::by_name(model, "24x36").unwrap());
        req.preview = true;
        let a = s.acquire(&req, &mut ()).unwrap();
        assert_eq!(a.info.plan.take, 4);
        assert_eq!(a.width, model.ccd().pixels / 4);
        check_chart(&a, &format!("{model:?}"));
        assert_eq!(s.identity().1, SimProtocol1::SERIAL);
    }
}

#[test]
fn only_the_commands_of_the_firmware_are_sent() {
    let (mut s, sent) = open(SimProtocol1::new(Model::Photo));
    s.acquire(&small_scan(Model::Photo, "60x60", 6), &mut ())
        .unwrap();
    // Each of these uses protocol 2 commands on an 848.
    assert!(s.usage().is_err());
    assert!(s.ext_conf().is_err());
    assert!(s.detect_holder(&()).is_err());
    assert!(
        s.check_focus(&small_scan(Model::Photo, "60x60", 1), &mut ())
            .is_err()
    );
    let sent = sent.lock().unwrap();
    assert!(sent.iter().all(|(c, _)| COMMANDS.contains(&c[0])));
    // Nothing is written but windows, and the last two stop the scan.
    let written: Vec<_> = sent.iter().filter(|(_, d)| !d.is_empty()).collect();
    assert!(written.iter().all(|(c, _)| c[0] == 0x24));
    let lines: Vec<u32> = written
        .iter()
        .map(|(_, d)| Window::decode(d).unwrap().lines)
        .collect();
    assert_eq!(lines[1..], [0, 0]);
    assert!(lines[0] > 0);
}

/// A firmware file as far as the driver and the simulator look at it.
fn code(family: &[u8; 4]) -> Vec<u8> {
    let mut code = vec![0x90; firmware::MICROCODE_LEN];
    code[0x2D..0x49].copy_from_slice(b"Imacon  FlexTight test  M000");
    code[0x45..0x49].copy_from_slice(family);
    code
}

#[test]
fn a_cold_scanner_needs_its_firmware_and_then_scans() {
    for (model, family) in MODELS
        .into_iter()
        .zip([b"M414", b"M333", b"M333", b"M333", b"M532", b"M532"])
    {
        let (mut s, sent) = open(SimProtocol1::cold(model));
        assert!(s.needs_code());
        let req = small_scan(model, "60x60", 4);
        assert!(matches!(s.acquire(&req, &mut ()), Err(Error::Firmware(_))));
        // The wrong file never reaches the scanner.
        for bad in [code(b"M999"), vec![0; 100]] {
            assert!(matches!(
                s.load_code(&bad, &mut ()),
                Err(Error::Firmware(_))
            ));
        }
        assert_eq!(sent.lock().unwrap().len(), 1, "only INQUIRY");

        s.load_code(&code(family), &mut ()).unwrap();
        assert!(!s.needs_code());
        assert_eq!(s.model, model);
        assert_eq!(s.identity().1, SimProtocol1::SERIAL);
        check_chart(&s.acquire(&req, &mut ()).unwrap(), model.name());

        let sent = sent.lock().unwrap();
        let writes: Vec<_> = sent.iter().filter(|(c, _)| c[0] == 0x3B).collect();
        assert_eq!(writes.len(), 17);
        assert_eq!(writes[1].0, [0x3B, 1, 0, 0, 0, 0, 0, 0x10, 0x0A, 0]);
        assert_eq!(writes[1].1[..10], [1, 0x31, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(writes[16].1, [0, 0x30, 0x01, 0, 0x0E, 0, 0, 0, 0, 0]);
        // Loading again does nothing.
        drop(sent);
        s.load_code(&[], &mut ()).unwrap();
    }
}

#[test]
fn busy_answers_are_waited_out() {
    let sim = SimProtocol1::new(Model::Photo);
    let faults = sim.faults.clone();
    let (mut s, _) = open(sim);
    faults.busy_polls(5);
    faults.busy_reads(9);
    let req = small_scan(Model::Photo, "60x60", 4);
    check_chart(&s.acquire(&req, &mut ()).unwrap(), "busy");
    // The window that stops the scan is sent again too.
    faults.busy_status(Some(0x24), 0);
    faults.stall();
    assert!(matches!(
        s.acquire(&req, &mut ()),
        Err(Error::NotResponding(_))
    ));
}

struct CancelAfter(std::cell::Cell<u32>);

impl Observer for CancelAfter {
    fn canceled(&self) -> bool {
        let n = self.0.get();
        self.0.set(n.saturating_sub(1));
        n == 0
    }
}

#[test]
fn a_canceled_scan_stops_the_scanner_and_the_next_one_works() {
    let (mut s, sent) = open(SimProtocol1::new(Model::Photo));
    let req = small_scan(Model::Photo, "60x60", 4);
    for after in [2, 100, 500, 700] {
        let r = s.acquire(&req, &mut CancelAfter(std::cell::Cell::new(after)));
        assert!(matches!(r, Err(Error::Canceled)), "after {after}");
        let sent = sent.lock().unwrap();
        let last = sent.iter().rev().find(|(c, _)| c[0] != 0xDF).unwrap();
        // Canceled before the window: nothing to stop.
        if last.0[0] == 0x24 {
            assert_eq!(Window::decode(&last.1).unwrap().lines, 0);
        }
    }
    check_chart(&s.acquire(&req, &mut ()).unwrap(), "after cancels");
}

#[test]
fn a_rising_dark_level_is_followed_at_full_resolution() {
    let mut req = small_scan(Model::Photo, "60x60", 1);
    req.crop_width = 0.1;
    req.crop_height = 1.6;
    let dark_at_end = |drift: f32| {
        let mut sim = SimProtocol1::new(Model::Photo);
        sim.dark_drift = drift;
        let (mut s, _) = open(sim);
        let a = s.acquire(&req, &mut ()).unwrap();
        // The mean shows a level that the grid lines, the darkest film there is, share.
        let row = &a.data[a.data.len() - 300..];
        row.iter().copied().map(f32::from).sum::<f32>() / 300.0
    };
    // 60 % more dark at the end is 84 on the output scale. The mean of 200 lines, against that of
    // the first 200, lags about 200 lines behind: 8 of them stay.
    let shift = (dark_at_end(0.3) - dark_at_end(0.0)).abs();
    assert!(shift < 84.0 / 5.0, "shift {shift}");
}

#[test]
fn a_dark_or_unlit_scan_is_refused() {
    let mut sim = SimProtocol1::new(Model::Photo);
    sim.lamp_broken = true;
    let (mut s, _) = open(sim);
    let e = s
        .acquire(&small_scan(Model::Photo, "60x60", 4), &mut ())
        .unwrap_err();
    assert!(e.to_string().contains("lamp"), "{e}");
}

#[test]
fn the_calibration_comes_from_flash_with_fallbacks() {
    let photo = Calibration::for_model(Model::Photo);
    let read = |edit: fn(&mut SimProtocol1)| {
        let mut sim = SimProtocol1::new(Model::Photo);
        edit(&mut sim);
        let (mut s, _) = open(sim);
        let cal = s.load_calibration().unwrap();
        (
            cal.drum_start,
            cal.drum_start_long,
            s.identity().1.to_owned(),
        )
    };
    let good = (23100, 14100, SimProtocol1::SERIAL.to_owned());
    assert_eq!(read(|_| ()), good);
    assert_eq!(read(|s| s.flash[0].fill(0xFF)), good);
    let none = read(|s| s.flash.iter_mut().for_each(|f| f.fill(0xFF)));
    assert_eq!(
        none,
        (photo.drum_start, photo.drum_start_long, String::new())
    );
    // A drum position far off is not used.
    let wild = read(|s| s.flash[0][0x42 + 24 + 16..][..7].copy_from_slice(b"9999999"));
    assert_eq!((wild.0, wild.1), (photo.drum_start, 14100));
}

#[test]
fn a_photo_with_an_unknown_sensor_is_refused() {
    let mut raw = vec![0u8; 96];
    raw[48] = 0;
    assert!(check_sensor(Model::Photo, &Inquiry { raw: raw.clone() }).is_err());
    assert!(check_sensor(Model::Precision, &Inquiry { raw: raw.clone() }).is_ok());
    raw[48] = 1;
    assert!(check_sensor(Model::Photo, &Inquiry { raw }).is_ok());
}

#[test]
fn the_lens_goes_near_the_positions_flexcolor_starts_from() {
    let table: [(Model, [f32; 4]); 3] = [
        (Model::Precision, [4800.0, 2400.0, 1200.0, 687.0]),
        (Model::Precision2, [5760.0, 2800.0, 1440.0, 960.0]),
        (Model::Progression, [5760.0, 2800.0, 1800.0, 1440.0]),
    ];
    for (model, dpis) in table {
        let cal = Calibration::for_model(model);
        let k = cal.constants();
        for ((ccd, optic), dpi) in cal.points.into_iter().zip(dpis) {
            let dpi = dpi * model.ccd().pitch_cm / f848::PIXEL_PITCH_CM;
            let off = |a: u32, b: u32| (i64::from(a) - i64::from(b)).abs();
            assert!(
                off(k.ccd_pos(dpi), ccd) < 15000 && off(k.optic_pos(dpi), optic) < 15000,
                "{model:?} {dpi}: {} {} instead of {ccd} {optic}",
                k.ccd_pos(dpi),
                k.optic_pos(dpi)
            );
        }
    }
}

#[test]
fn a_config_builds_each_simulator() {
    for model in MODELS {
        let config = SimConfig {
            model,
            cold_start: true,
            ..SimConfig::default()
        };
        let s = Scanner::open(config.device().unwrap()).unwrap();
        assert!(s.needs_code());
        // The boot loader knows only the family.
        assert_eq!(Kit::of(s.model), Kit::of(model));
    }
}
