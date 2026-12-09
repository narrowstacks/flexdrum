//! `SimConfig::from_env`: the simulator's environment in, its config out. One test, so nothing
//! else in this process reads the environment while it changes.

use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;

use flextight::sim::{SimConfig, SimImage, SimSpeed};

/// Warnings logged so far.
static WARNINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Warnings;

impl log::Log for Warnings {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Warn
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            WARNINGS.lock().unwrap().push(r.args().to_string());
        }
    }
    fn flush(&self) {}
}

fn take_warnings() -> Vec<String> {
    std::mem::take(&mut *WARNINGS.lock().unwrap())
}

/// Reads any file as a 2x1 positive image.
fn loads(_: &Path) -> Result<SimImage, String> {
    Ok(SimImage::new(2, 1, Arc::new(vec![100; 6]))
        .unwrap()
        .with_positive(true))
}

fn fails(path: &Path) -> Result<SimImage, String> {
    Err(format!("cannot read {}", path.display()))
}

fn set(name: &str, value: Option<&str>) {
    // SAFETY: this test is the only thread in the process touching the environment.
    unsafe {
        match value {
            Some(v) => std::env::set_var(name, v),
            None => std::env::remove_var(name),
        }
    }
}

#[test]
fn the_environment_sets_up_the_simulator() {
    log::set_logger(&Warnings).unwrap();
    log::set_max_level(log::LevelFilter::Warn);
    for name in ["STRIP", "HOLDER", "FOCUS_TILT", "SPEED", "IMAGE"] {
        set(&format!("FLEXDRUM_SIM_{name}"), None);
    }

    // Nothing set: the default simulator at the caller's default speed.
    let c = SimConfig::from_env(SimSpeed::REALISTIC, Some(loads));
    assert!(c.image.is_none() && c.strip.is_none());
    assert_eq!(c.holder, SimConfig::default().holder);
    assert_eq!(c.speed.get(), SimSpeed::REALISTIC);
    assert_eq!(c.focus_tilt_mm, 0.0);
    assert!(take_warnings().is_empty());

    // Every variable set, the image through the loader.
    set("FLEXDRUM_SIM_SPEED", Some("4x"));
    set("FLEXDRUM_SIM_HOLDER", Some("none"));
    set("FLEXDRUM_SIM_FOCUS_TILT", Some("0.3"));
    set("FLEXDRUM_SIM_IMAGE", Some("frame.fff"));
    let c = SimConfig::from_env(SimSpeed::INSTANT, Some(loads));
    let image = c.image.expect("the loader's image");
    assert_eq!((image.width, image.height, image.positive), (2, 1, true));
    assert_eq!(c.speed.get(), 4.0);
    assert_eq!(c.holder, None);
    assert_eq!(c.focus_tilt_mm, 0.3);
    assert!(take_warnings().is_empty());

    // An unreadable speed falls back to the default.
    set("FLEXDRUM_SIM_SPEED", Some("fast"));
    let c = SimConfig::from_env(SimSpeed::INSTANT, Some(loads));
    assert_eq!(c.speed.get(), SimSpeed::INSTANT);

    // An unreadable image: one warning naming the file and the loader's error, then the chart.
    let c = SimConfig::from_env(SimSpeed::INSTANT, Some(fails));
    assert!(c.image.is_none());
    let warnings = take_warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("frame.fff") && warnings[0].contains("cannot read"),
        "{warnings:?}"
    );

    // No loader (Python): one warning and the chart.
    let c = SimConfig::from_env(SimSpeed::INSTANT, None);
    assert!(c.image.is_none());
    assert_eq!(take_warnings().len(), 1);
}
