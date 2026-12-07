//! `flexctl focus`: the focus map of a scan as a grid of tiles, and whether one side of the frame
//! is softer than the rest (`flexdrum_imaging::sharpness`).

use std::path::PathBuf;

use clap::Args;
use flexdrum_imaging::image::Image;
use flexdrum_imaging::orient::Orient;
use flexdrum_imaging::sharpness::FocusMap;
use flexdrum_imaging::workflow;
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
}

fn load(a: &FocusArgs) -> Result<Image> {
    if let Some(path) = &a.input {
        let doc = workflow::open_scan_file(path)?;
        return Ok(std::sync::Arc::try_unwrap(doc.image).unwrap_or_else(|i| (*i).clone()));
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

pub fn run(a: FocusArgs) -> Result<()> {
    let image = load(&a)?;
    let start = std::time::Instant::now();
    let map = match a.tile {
        Some(t) => FocusMap::measure_with(&image, t),
        None => FocusMap::measure(&image),
    };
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
    // One character per tile: 0 (soft) to 9 (as sharp as the frame gets), '.' no texture.
    for r in 0..map.rows {
        let line: String = (0..map.cols)
            .map(|c| match map.relative(c, r) {
                Some(v) => char::from(b'0' + (v * 9.0).round().clamp(0.0, 9.0) as u8),
                None => '.',
            })
            .collect();
        println!("{line}");
    }
    println!(
        "position explains {:.2} of the spread across, {:.2} along",
        map.explained(flexdrum_imaging::sharpness::Axis::Across),
        map.explained(flexdrum_imaging::sharpness::Axis::Along)
    );
    match map.check() {
        Some(s) => println!(
            "warning: {} (ratio {:.2})",
            s.message(Orient::IDENTITY),
            s.ratio
        ),
        None => println!("uniform: no side of the frame is softer than the rest"),
    }
    Ok(())
}
