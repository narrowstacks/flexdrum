//! `flexctl focus`: the focus map of a scan as a grid of tiles, and whether one side of the frame
//! is softer than the rest (`flexdrum_imaging::sharpness`).

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;
use flexdrum_imaging::image::Image;
use flexdrum_imaging::orient::Orient;
use flexdrum_imaging::sharpness::FocusMap;
use flextight::SimSource;
use flextight::scanner::ScanRequest;
use flextight::sim::SimConfig;

use crate::Result;

#[derive(Args)]
pub struct FocusArgs {
    /// A 3F or TIFF to measure. Without it, the simulator's test chart is previewed.
    input: Option<PathBuf>,
    /// Preview the simulator's film tilted: blur radius in mm at the right edge of the field.
    #[arg(long, conflicts_with = "input")]
    sim_tilt: Option<f32>,
    /// Tile side in pixels (default: 64, smaller for small images).
    #[arg(long)]
    tile: Option<usize>,
    /// Print one JSON object instead of text.
    #[arg(long)]
    json: bool,
    /// Exit with code 3 when the scan gets a focus warning (otherwise the exit code is 0).
    #[arg(long)]
    fail_on_warning: bool,
}

fn load(a: &FocusArgs) -> Result<Image> {
    if let Some(path) = &a.input {
        let doc = crate::open_scan(path)?;
        return Ok(std::sync::Arc::try_unwrap(doc.image.load()?).unwrap_or_else(|i| (*i).clone()));
    }
    let config = SimConfig {
        focus_tilt_mm: a.sim_tilt.unwrap_or(0.0),
        ..SimConfig::default()
    };
    let frame = flextight::frames::FRAMES_848
        .iter()
        .find(|f| f.name == "60x60")
        .ok_or("no 60x60 frame")?;
    let mut scanner = SimSource::new(config).candidate().open()?;
    let mut req = ScanRequest::whole_frame(*frame);
    req.preview = true;
    let acq = scanner.acquire(&req, &mut ())?;
    Ok(Image::from_interleaved(acq.width as usize, acq.data))
}

pub fn run(a: FocusArgs) -> Result<ExitCode> {
    let image = load(&a)?;
    let start = std::time::Instant::now();
    let map = match a.tile {
        Some(t) => FocusMap::measure_with(&image, t),
        None => FocusMap::measure(&image),
    };
    let rows: Vec<String> = (0..map.rows)
        .map(|r| {
            (0..map.cols)
                .map(|c| match map.relative(c, r) {
                    // 0 (soft) to 9 (as sharp as the frame gets), '.' no texture.
                    Some(v) => char::from(b'0' + (v * 9.0).round().clamp(0.0, 9.0) as u8),
                    None => '.',
                })
                .collect()
        })
        .collect();
    let across = map.explained(flexdrum_imaging::sharpness::Axis::Across);
    let along = map.explained(flexdrum_imaging::sharpness::Axis::Along);
    let check = map.check();
    if a.json {
        crate::print_json(&serde_json::json!({
            "width_px": image.width,
            "height_px": image.height,
            "columns": map.cols,
            "rows": map.rows,
            "tile_px": map.tile,
            "judged": map.judged(),
            "elapsed_ms": start.elapsed().as_millis(),
            "map": rows,
            "explained_across": crate::num(across),
            "explained_along": crate::num(along),
            "warning": check.as_ref().map(|s| serde_json::json!({
                "message": s.message(Orient::IDENTITY),
                "ratio": crate::num(s.ratio),
            })),
        }))?;
    } else {
        println!(
            "image {} x {} px, {} x {} tiles of {} px, {} judged, {} ms",
            image.width,
            image.height,
            map.cols,
            map.rows,
            map.tile,
            map.judged(),
            start.elapsed().as_millis()
        );
        for line in &rows {
            println!("{line}");
        }
        println!("position explains {across:.2} of the spread across, {along:.2} along");
        match &check {
            Some(s) => println!(
                "warning: {} (ratio {:.2})",
                s.message(Orient::IDENTITY),
                s.ratio
            ),
            None => println!("uniform: no side of the frame is softer than the rest"),
        }
    }
    Ok(if a.fail_on_warning && check.is_some() {
        ExitCode::from(crate::EXIT_FINDING)
    } else {
        ExitCode::SUCCESS
    })
}
