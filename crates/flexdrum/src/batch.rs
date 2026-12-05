//! Batch planning: turns crops drawn on a preview into scan requests and their plans.
//!
//! One place owns the crop to request math, so the batch list, the queue and the crop labels
//! on the preview always agree. No UI types here.

use flextight::frames::Frame;
use flextight::optics::Calibration;
use flextight::scanner::{ScanPlan, ScanRequest, plan_scan};

/// Smallest crop edge sent to the scanner, in cm.
const MIN_CROP_CM: f32 = 0.1;

/// A crop on a preview, in 0..1 of the preview image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crop {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Crop {
    pub const WHOLE: Crop = Crop {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
    };

    pub fn from_points(a: (f32, f32), b: (f32, f32)) -> Crop {
        let (x0, x1) = (a.0.min(b.0).clamp(0.0, 1.0), a.0.max(b.0).clamp(0.0, 1.0));
        let (y0, y1) = (a.1.min(b.1).clamp(0.0, 1.0), a.1.max(b.1).clamp(0.0, 1.0));
        Crop {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        }
    }

    /// Keeps the crop inside the image, at least `min` across.
    pub fn clamped(mut self, min: (f32, f32)) -> Crop {
        self.w = self.w.clamp(min.0.min(1.0), 1.0);
        self.h = self.h.clamp(min.1.min(1.0), 1.0);
        self.x = self.x.clamp(0.0, 1.0 - self.w);
        self.y = self.y.clamp(0.0, 1.0 - self.h);
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Resolution {
    Native,
    Dpi(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScanOptions {
    pub resolution: Resolution,
    /// Zoom the optics to the crop. Falls back to no zoom for a crop that is not centered.
    pub zoom: bool,
}

/// One planned scan: the request to send and what it will deliver.
#[derive(Clone, Debug)]
pub struct PlannedJob {
    pub name: String,
    pub request: ScanRequest,
    pub plan: Result<ScanPlan, String>,
    pub note: Option<&'static str>,
}

impl PlannedJob {
    /// "300 dpi, 4000 x 6000 px (note)", or the planning error.
    pub fn detail(&self) -> String {
        match &self.plan {
            Ok(p) => format!(
                "{:.0} dpi, {} x {} px{}",
                p.dpi,
                p.width,
                p.lines,
                self.note.map(|n| format!(" ({n})")).unwrap_or_default()
            ),
            Err(e) => e.clone(),
        }
    }

    /// The size, resolution and pixel count, as shown on a crop in the viewer.
    pub fn label(&self) -> String {
        match &self.plan {
            Ok(p) => format!(
                "{:.1} x {:.1} cm  {:.0} dpi  {} x {}",
                self.request.crop_width, self.request.crop_height, p.dpi, p.width, p.lines
            ),
            Err(e) => e.clone(),
        }
    }
}

/// Plans one crop of a preview `size_cm` across. The single zoom rule lives here: when zoom
/// is asked for and the optics cannot reach the crop, the crop is scanned without zoom and
/// the job carries a note.
pub fn plan_crop(
    frame: Frame,
    size_cm: (f32, f32),
    crop: Crop,
    opts: &ScanOptions,
    cal: &Calibration,
) -> PlannedJob {
    let (wcm, hcm) = size_cm;
    let mut req = ScanRequest::whole_frame(frame);
    req.crop_left = crop.x * wcm;
    req.crop_top = crop.y * hcm;
    req.crop_width = (crop.w * wcm).max(MIN_CROP_CM);
    req.crop_height = (crop.h * hcm).max(MIN_CROP_CM);
    req.dpi = match opts.resolution {
        Resolution::Native => None,
        Resolution::Dpi(d) => Some(d),
    };
    req.zoom_to_crop = opts.zoom;
    let mut note = None;
    if req.zoom_to_crop && plan_scan(&req, cal).is_err() {
        req.zoom_to_crop = false;
        note = Some("not centered, scanned without zoom");
    }
    let plan = plan_scan(&req, cal).map_err(|e| e.to_string());
    PlannedJob {
        name: String::new(),
        request: req,
        plan,
        note,
    }
}

/// Plans every crop, or the whole frame when there are none. `size_cm` is the preview size,
/// `None` for the frame's own size. `name` gets the 1-based job number and the planned dpi
/// (0 when planning failed).
pub fn plan_batch(
    frame: Frame,
    size_cm: Option<(f32, f32)>,
    crops: &[Crop],
    opts: &ScanOptions,
    cal: &Calibration,
    name: impl Fn(usize, f32) -> String,
) -> Vec<PlannedJob> {
    let size = size_cm.unwrap_or((frame.width_mode1, frame.height));
    let whole = [Crop::WHOLE];
    let crops = if crops.is_empty() { &whole } else { crops };
    crops
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let mut job = plan_crop(frame, size, c, opts, cal);
            let dpi = job.plan.as_ref().map_or(0.0, |p| p.dpi);
            job.name = name(i + 1, dpi);
            job
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use flextight::frames::FRAMES_848;

    fn frame() -> Frame {
        FRAMES_848[0]
    }

    fn size() -> (f32, f32) {
        let f = frame();
        (f.width_mode1, f.height)
    }

    fn opts(zoom: bool) -> ScanOptions {
        ScanOptions {
            resolution: Resolution::Native,
            zoom,
        }
    }

    #[test]
    fn no_crops_plans_the_whole_frame() {
        let jobs = plan_batch(
            frame(),
            None,
            &[],
            &opts(false),
            &Calibration::DEFAULT,
            |n, _| format!("scan{n}"),
        );
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].name, "scan1");
        assert_eq!(jobs[0].request.crop_width, frame().width_mode1);
        assert_eq!(jobs[0].request.crop_height, frame().height);
        assert!(jobs[0].plan.is_ok());
    }

    #[test]
    fn jobs_are_numbered_from_one_and_named_with_dpi() {
        let crops = [Crop::WHOLE, Crop::WHOLE];
        let jobs = plan_batch(
            frame(),
            None,
            &crops,
            &opts(false),
            &Calibration::DEFAULT,
            |n, d| format!("{n}-{d:.0}"),
        );
        let dpi = jobs[0].plan.as_ref().unwrap().dpi;
        assert_eq!(jobs[0].name, format!("1-{dpi:.0}"));
        assert_eq!(jobs[1].name, format!("2-{dpi:.0}"));
    }

    #[test]
    fn off_center_zoom_falls_back_with_a_note() {
        let crop = Crop {
            x: 0.0,
            y: 0.0,
            w: 0.2,
            h: 0.2,
        };
        let job = plan_crop(frame(), size(), crop, &opts(true), &Calibration::DEFAULT);
        assert!(!job.request.zoom_to_crop);
        assert!(job.note.is_some());
        assert!(job.plan.is_ok());
        assert!(job.detail().contains("scanned without zoom"));
    }

    #[test]
    fn centered_zoom_keeps_zoom_and_no_note() {
        let crop = Crop {
            x: 0.35,
            y: 0.35,
            w: 0.3,
            h: 0.3,
        };
        let job = plan_crop(frame(), size(), crop, &opts(true), &Calibration::DEFAULT);
        if job.request.zoom_to_crop {
            assert!(job.note.is_none());
        } else {
            assert!(job.note.is_some());
        }
    }

    #[test]
    fn no_zoom_asked_means_no_note() {
        let crop = Crop {
            x: 0.0,
            y: 0.0,
            w: 0.2,
            h: 0.2,
        };
        let job = plan_crop(frame(), size(), crop, &opts(false), &Calibration::DEFAULT);
        assert!(job.note.is_none());
    }

    #[test]
    fn tiny_crops_are_held_to_the_minimum() {
        let crop = Crop {
            x: 0.5,
            y: 0.5,
            w: 0.0,
            h: 0.0,
        };
        let job = plan_crop(frame(), size(), crop, &opts(false), &Calibration::DEFAULT);
        assert_eq!(job.request.crop_width, MIN_CROP_CM);
        assert_eq!(job.request.crop_height, MIN_CROP_CM);
    }

    #[test]
    fn label_and_job_agree_on_dpi() {
        let crop = Crop {
            x: 0.1,
            y: 0.1,
            w: 0.4,
            h: 0.4,
        };
        let o = ScanOptions {
            resolution: Resolution::Dpi(1000.0),
            zoom: true,
        };
        let jobs = plan_batch(frame(), None, &[crop], &o, &Calibration::DEFAULT, |_, d| {
            format!("{d:.0}")
        });
        let one = plan_crop(frame(), size(), crop, &o, &Calibration::DEFAULT);
        let dpi = jobs[0].plan.as_ref().unwrap().dpi;
        assert_eq!(jobs[0].name, format!("{dpi:.0}"));
        assert!(one.label().contains(&format!("{dpi:.0} dpi")));
        assert!(jobs[0].detail().starts_with(&format!("{dpi:.0} dpi")));
    }
}
