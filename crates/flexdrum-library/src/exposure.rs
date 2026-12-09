//! Roll exposure reports (`flexdrum_imaging::exposure`) for a library roll or a list of scan
//! files. Each frame is measured on the linear preview stored in its 3F (IFD2), which is quick to
//! read; files without one are read in full.

use std::path::Path;

use flexdrum_imaging::catalog::Roll;
use flexdrum_imaging::document::ScanDocument;
use flexdrum_imaging::exposure::{self, FrameMeasure, RollNotes, RollReport};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::{develop, stocks, workflow};

use crate::{Filter, Library, Result, ScanRow, scan_info};

/// A frame to measure: its label, file, size in pixels and dpi.
struct Job<'a> {
    label: String,
    path: &'a Path,
    width: usize,
    height: usize,
    dpi: f64,
}

/// The scan's linear pixels, small: the stored preview when there is one.
fn linear(path: &Path) -> Result<Image> {
    if let Ok((_, lin)) = ScanDocument::read_previews(path) {
        return Ok(lin);
    }
    let doc = workflow::open_scan_file(path)?;
    Ok(doc.image.load()?.downscale(1000))
}

/// Measures one scan file whose full image is `width` x `height` at `dpi`.
pub fn measure_file(path: &Path, width: usize, height: usize, dpi: f64) -> Result<FrameMeasure> {
    let img = linear(path)?;
    let cm = |px: usize| (px as f64 * 2.54 / dpi) as f32;
    let size = (dpi > 0.0 && width > 0 && height > 0).then(|| {
        let (a, b) = (cm(width), cm(height));
        // A preview stored turned from the image: the film's size turns with it.
        let turned = (width > height) != (img.width > img.height);
        if turned { (b, a) } else { (a, b) }
    });
    Ok(exposure::measure(&img, size))
}

/// Frames by label: measured, and left out with why.
type Measured = (Vec<(String, FrameMeasure)>, Vec<(String, String)>);

/// Measures the jobs on all cores, keeping their order; failures become skipped frames.
fn measure_all(jobs: &[Job]) -> Measured {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let chunk = jobs.len().div_ceil(threads).max(1);
    let results: Vec<Result<FrameMeasure>> = std::thread::scope(|s| {
        let handles: Vec<_> = jobs
            .chunks(chunk)
            .map(|part| {
                s.spawn(move || {
                    part.iter()
                        .map(|j| measure_file(j.path, j.width, j.height, j.dpi))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    });
    let mut ok = Vec::new();
    let mut skipped = Vec::new();
    for (j, r) in jobs.iter().zip(results) {
        match r {
            Ok(m) => ok.push((j.label.clone(), m)),
            Err(e) => skipped.push((j.label.clone(), e.to_string())),
        }
    }
    (ok, skipped)
}

/// Catalog notes for the verdict; the box ISO comes from the stock list when the roll has none.
fn notes(roll: Option<&Roll>) -> RollNotes {
    let Some(r) = roll else {
        return RollNotes::default();
    };
    let iso = r.iso_box.or_else(|| {
        let db = stocks::shared();
        r.stock.as_deref().and_then(|s| db.find(s)).map(|s| s.iso)
    });
    RollNotes {
        stock: r.stock.clone(),
        iso_box: iso,
        ei: r.ei,
        push_pull: r.development.push_pull,
    }
}

/// Why a frame is left out before measuring, if it is.
fn unsuitable(film: develop::Film, missing: bool) -> Option<String> {
    if missing {
        Some("file missing".into())
    } else if film.is_positive() {
        Some("positive film".into())
    } else {
        None
    }
}

fn film_of(name: &str) -> develop::Film {
    match name {
        "Positive" => develop::Film::Positive,
        "BwPositive" => develop::Film::BwPositive,
        "BwNegative" => develop::Film::BwNegative,
        _ => develop::Film::ColorNegative,
    }
}

impl Library {
    /// The exposure report of a roll (by id): its scans (not virtual copies) in frame order.
    pub fn exposure_report(&self, roll: &str) -> Result<RollReport> {
        let rows = self.scans(&Filter {
            roll: Some(roll.to_string()),
            masters_only: true,
            ..Filter::default()
        })?;
        let stored = self.roll(roll)?;
        Ok(report_rows(&rows, stored.as_ref().map(|s| &s.roll)))
    }
}

/// The report for library rows of one roll, in their order.
pub fn report_rows(rows: &[ScanRow], roll: Option<&Roll>) -> RollReport {
    let mut skipped = Vec::new();
    let mut jobs = Vec::new();
    for r in rows {
        let label = r.frame_no.clone().unwrap_or_else(|| r.name.clone());
        match unsuitable(film_of(&r.film), r.missing) {
            Some(why) => skipped.push((label, why)),
            None => jobs.push(Job {
                label,
                path: &r.path,
                width: r.width as usize,
                height: r.height as usize,
                dpi: r.dpi,
            }),
        }
    }
    let (frames, failed) = measure_all(&jobs);
    skipped.extend(failed);
    exposure::report(&frames, skipped, &notes(roll))
}

/// The report for scan files on one roll, ordered by their frame numbers (files without one
/// keep their place after them); the roll notes come from the first file that has a roll.
pub fn report_files(paths: &[std::path::PathBuf]) -> RollReport {
    let mut skipped = Vec::new();
    let mut infos = Vec::new();
    for p in paths {
        let name = p
            .file_stem()
            .map_or_else(|| p.display().to_string(), |s| s.to_string_lossy().into());
        match scan_info(p) {
            Ok(i) => infos.push((p, name, i)),
            Err(e) => skipped.push((name, e.to_string())),
        }
    }
    infos.sort_by_key(|(_, _, i)| {
        let f = i.catalog.as_ref().and_then(|c| c.frame.frame_no.clone());
        crate::scans::frame_sort(f.as_deref()).unwrap_or(i64::MAX)
    });
    let roll = infos
        .iter()
        .find_map(|(_, _, i)| i.catalog.as_ref().map(|c| c.roll.clone()));
    let mut jobs = Vec::new();
    for (p, name, i) in &infos {
        let label = i
            .catalog
            .as_ref()
            .and_then(|c| c.frame.frame_no.clone())
            .unwrap_or_else(|| name.clone());
        match unsuitable(develop::film(&i.setting), false) {
            Some(why) => skipped.push((label, why)),
            None => jobs.push(Job {
                label,
                path: p,
                width: i.width,
                height: i.height,
                dpi: i.dpi,
            }),
        }
    }
    let (frames, failed) = measure_all(&jobs);
    skipped.extend(failed);
    exposure::report(&frames, skipped, &notes(roll.as_ref()))
}

#[cfg(test)]
mod tests {
    use flexdrum_imaging::exposure::{Exposure, Warning};

    use super::*;
    use crate::test_util::temp_dir;

    #[test]
    fn a_library_roll_and_its_files_give_the_same_report() {
        let dir = temp_dir("exposure");
        let files = crate::fixtures::write_exposure_roll(&dir).unwrap();
        let lib = Library::open_in_memory().unwrap();
        lib.import_paths(std::slice::from_ref(&dir), 1_796_600_000, &mut |_, _, _| {})
            .unwrap();
        let t = std::time::Instant::now();
        let r = lib.exposure_report("R0000A050").unwrap();
        eprintln!(
            "8 frames measured in {:.0} ms",
            t.elapsed().as_secs_f64() * 1e3
        );
        assert_eq!(r.frames.len(), 8, "{:?}", r.skipped);
        assert_eq!(r.base_frames, 8);
        assert!(
            matches!(r.exposure, Exposure::Underexposed { stops, .. } if stops == 1.0),
            "{}",
            r.to_text()
        );
        let labels: Vec<&str> = r.frames.iter().map(|f| f.label.as_str()).collect();
        assert_eq!(labels, ["1", "2", "3", "4", "5", "6", "7", "8"]);
        assert!(
            r.warnings.iter().any(
                |w| matches!(w, Warning::BaseDrift { frames } if frames.len() == 1 && frames[0].0 == "1")
            ),
            "{:?}",
            r.warnings
        );
        assert!(
            r.warnings
                .iter()
                .any(|w| matches!(w, Warning::MeteringVaried { pairs } if pairs.len() == 2)),
            "{:?}",
            r.warnings
        );
        // EI 800 on Portra 400 (box speed from the stock list).
        assert!(r.lines.iter().any(|l| l.text.contains("EI 800 on ISO 400")));

        // The same files without the library, given out of order.
        let mut rev = files.clone();
        rev.reverse();
        let f = report_files(&rev);
        assert_eq!(f.frames, r.frames);
        assert_eq!(f.lines, r.lines);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn positives_and_missing_files_are_left_out() {
        let dir = temp_dir("exposure-skip");
        crate::fixtures::write_folder(&dir).unwrap();
        let lib = Library::open_in_memory().unwrap();
        lib.import_paths(std::slice::from_ref(&dir), 1_796_600_000, &mut |_, _, _| {})
            .unwrap();
        let rows = lib.scans(&Filter::default()).unwrap();
        let loose: Vec<ScanRow> = rows.into_iter().filter(|r| r.roll_id.is_none()).collect();
        let r = report_rows(&loose, None);
        assert_eq!(r.skipped, vec![("loose".into(), "positive film".into())]);
        assert!(matches!(r.exposure, Exposure::Unknown { .. }));
        let _ = std::fs::remove_dir_all(dir);
    }
}
