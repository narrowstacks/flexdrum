//! `flexctl capabilities`: what a connected Flextight can scan, from `flextight::api` without
//! sending the scanner any command beyond discovery's INQUIRY.

use flextight::api::{self, Capabilities, DeviceInfo, Film};
use flextight::discovery::SimSource;
use flextight::model::Model;

use crate::{Result, late_scanner_hint, num};

/// The `--film` value that asks for this film.
fn film_flag(f: Film) -> &'static str {
    match f {
        Film::Negative => "negative",
        Film::Positive => "positive",
        Film::BwNegative => "bw",
        Film::BwPositive => "bw-positive",
    }
}

/// The simulated `sim`, or the device `--device` names, else the first supported Flextight found.
pub fn find(sim: Option<Model>, device: Option<&str>) -> Result<(DeviceInfo, Capabilities)> {
    let hint = match sim {
        Some(_) => String::new(),
        None => late_scanner_hint(flextight::discover_rescanning().rescan),
    };
    let found = api::list_devices(sim.is_some())?;
    let sim_id = sim.map(SimSource::id);
    let pick = found.into_iter().find(|d| match device {
        _ if sim_id.is_some() => Some(&d.id) == sim_id.as_ref(),
        Some(id) => d.id == id,
        None => d.supported && !d.is_sim,
    });
    let Some(dev) = pick else {
        return Err(match device {
            Some(id) => {
                format!("no Flextight with id {id:?} found (see flexctl list){hint}").into()
            }
            None => {
                format!("no Flextight found (is the scanner on? use --sim for the simulator){hint}")
                    .into()
            }
        });
    };
    match dev.capabilities() {
        Some(caps) => Ok((dev, caps)),
        None => Err(format!("{}: this model is not supported yet", dev.model).into()),
    }
}

pub fn json(dev: &DeviceInfo, caps: &Capabilities) -> serde_json::Value {
    let cm = |mm: f32| num(mm / 10.0);
    serde_json::json!({
        "id": dev.id,
        "vendor": dev.vendor,
        "product": dev.product,
        "model": caps.model,
        "simulator": dev.is_sim,
        "max_width_cm": cm(caps.max_area_mm.0),
        "max_height_cm": cm(caps.max_area_mm.1),
        "max_zoom_dpi": num(caps.max_zoom_dpi),
        "prescan": caps.prescan,
        "films": caps.films.iter().map(|&f| film_flag(f)).collect::<Vec<_>>(),
        "frames": caps.frames.iter().map(|f| serde_json::json!({
            "name": f.name,
            "group": f.group,
            "width_cm": cm(f.width_mm),
            "height_cm": cm(f.height_mm),
            "reflective": f.reflective,
            "dpis": f.dpis.iter().map(|&d| num(d)).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

pub fn print(dev: &DeviceInfo, caps: &Capabilities) {
    let sim = if dev.is_sim { " (simulator)" } else { "" };
    println!("scanner   {} [{}]{sim}", caps.model, dev.id);
    println!(
        "area      {:.1} x {:.1} cm, zoom to {:.0} dpi",
        caps.max_area_mm.0 / 10.0,
        caps.max_area_mm.1 / 10.0,
        caps.max_zoom_dpi
    );
    let films: Vec<_> = caps.films.iter().map(|&f| film_flag(f)).collect();
    println!("films     {}", films.join(", "));
    println!("prescan   {}", if caps.prescan { "yes" } else { "no" });
    println!();
    println!(
        "{:<16} {:<14} {:>9} {:>9}  dpi",
        "frame", "group", "width cm", "height cm"
    );
    for f in &caps.frames {
        let dpis: Vec<_> = f.dpis.iter().map(|d| format!("{d:.0}")).collect();
        println!(
            "{:<16} {:<14} {:>9.2} {:>9.2}  {}",
            f.name,
            f.group,
            f.width_mm / 10.0,
            f.height_mm / 10.0,
            dpis.join(" ")
        );
    }
}
