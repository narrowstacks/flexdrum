//! Batch planning: turns crops drawn on a preview into scan requests and their plans.
//!
//! One place owns the crop to request math, so the batch list, the queue and the crop labels
//! on the preview always agree. No UI types here.

pub use flexdrum_imaging::develop::{EngineKind, Film};
use flexdrum_imaging::image::Image;
pub use flexdrum_imaging::orient::Orient;
use flextight::frames::Frame;
use flextight::model::f848;
use flextight::optics::Calibration;
use flextight::scanner::{ScanPlan, ScanRequest, plan_scan, resolutions};

use crate::units::Units;

/// Smallest crop edge sent to the scanner, in cm.
const MIN_CROP_CM: f32 = 0.1;

/// A crop's edges on the film in millimeters from the frame's top left, as the scanner reads it:
/// the convention of FlexColor's `CropLeft`, `CropTop`, `CropRight`, `CropBottom` (right and
/// bottom are edges, not margins).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropMm {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl CropMm {
    pub fn width(&self) -> f32 {
        self.right - self.left
    }

    pub fn height(&self) -> f32 {
        self.bottom - self.top
    }
}

/// A crop on a preview, in 0..1 of the preview image in film orientation (as the scanner reads
/// it), plus the orientation of the scan it makes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crop {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// How the finished scan is turned, relative to the film.
    pub orient: Orient,
    /// Fine rotation of the picture inside the rectangle, degrees, clockwise on the film as
    /// the preview shows it (0 for none). The rectangle is the box around the turned picture:
    /// that is what is scanned, and the scan is straightened back by this (Flexdrum's own state,
    /// `develop::skew`).
    pub skew: f32,
    /// The film type and conversion its scan starts with, when not the batch's.
    pub look: CropLook,
}

/// A crop's own film type and conversion, for a batch whose frames differ (FlexColor's
/// individual settings per batch item). `None` takes the batch's (the preview's). The 3F's
/// pixels are the same either way: this only picks the setting saved with the scan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CropLook {
    pub film: Option<Film>,
    pub engine: Option<EngineKind>,
}

impl CropLook {
    /// The batch's film type and conversion.
    pub const BATCH: CropLook = CropLook {
        film: None,
        engine: None,
    };

    /// The film type and conversion a scan starts with, given the batch's.
    pub fn resolve(self, film: Film, engine: EngineKind) -> (Film, EngineKind) {
        (self.film.unwrap_or(film), self.engine.unwrap_or(engine))
    }
}

impl Crop {
    pub const WHOLE: Crop = Crop {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
        orient: Orient::IDENTITY,
        skew: 0.0,
        look: CropLook::BATCH,
    };

    pub fn from_points(a: (f32, f32), b: (f32, f32)) -> Crop {
        let (x0, x1) = (a.0.min(b.0).clamp(0.0, 1.0), a.0.max(b.0).clamp(0.0, 1.0));
        let (y0, y1) = (a.1.min(b.1).clamp(0.0, 1.0), a.1.max(b.1).clamp(0.0, 1.0));
        Crop {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
            orient: Orient::IDENTITY,
            skew: 0.0,
            look: CropLook::BATCH,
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

    /// The rectangle as a preview shown in orientation `o` has it (the crop's own orientation
    /// is kept).
    pub fn to_view(self, o: Orient) -> Crop {
        let (ax, ay) = o.point((self.x, self.y));
        let (bx, by) = o.point((self.x + self.w, self.y + self.h));
        Crop {
            x: ax.min(bx),
            y: ay.min(by),
            w: (ax - bx).abs(),
            h: (ay - by).abs(),
            orient: self.orient,
            // A flip turns the tilt the other way; quarter turns keep it.
            skew: if o.mirror { -self.skew } else { self.skew },
            look: self.look,
        }
    }

    /// A rectangle on a preview shown in orientation `o`, back in film space.
    pub fn from_view(self, o: Orient) -> Crop {
        self.to_view(o.inverse())
    }

    /// Size in cm of what the crop's scan holds on a preview `size_cm` across: the picture
    /// inside the box once straightened, turned for output.
    pub fn output_cm(&self, size_cm: (f32, f32)) -> (f32, f32) {
        let (w, h) = (self.w * size_cm.0, self.h * size_cm.1);
        self.orient.size(if self.skew == 0.0 {
            (w, h)
        } else {
            flexdrum_imaging::straighten::inner_size(w, h, self.skew)
        })
    }

    /// The crop on the film in mm, on a preview `size_cm` across (the frame geometry the preview
    /// was taken with). The one conversion from preview fractions to film mm: scan requests
    /// and the scan's recorded crop both come from it.
    pub fn to_mm(&self, size_cm: (f32, f32)) -> CropMm {
        let (wmm, hmm) = (size_cm.0 * 10.0, size_cm.1 * 10.0);
        CropMm {
            left: self.x * wmm,
            top: self.y * hmm,
            right: (self.x + self.w) * wmm,
            bottom: (self.y + self.h) * hmm,
        }
    }

    /// This crop moved to `mm` on a preview `size_cm` across (orientation and skew kept), the
    /// inverse of [`Crop::to_mm`].
    pub fn with_mm(self, mm: CropMm, size_cm: (f32, f32)) -> Crop {
        let (wmm, hmm) = (size_cm.0 * 10.0, size_cm.1 * 10.0);
        Crop {
            x: mm.left / wmm,
            y: mm.top / hmm,
            w: mm.width() / wmm,
            h: mm.height() / hmm,
            ..self
        }
    }

    /// The crop's orientation relative to a preview shown in orientation `display`: how the
    /// output is turned against what is on screen.
    pub fn relative_to(self, display: Orient) -> Orient {
        self.orient.after(display.inverse())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Resolution {
    Native,
    Dpi(f32),
    /// A share of what Native scans at, in percent: FlexColor's Scan 3F resolution
    /// (`TScan3fWindow::Calc3fResolution`: take-one dpi x pct / 100).
    Percent(u8),
}

impl Resolution {
    /// The dpi it asks for, `native` being what Native scans at.
    pub fn dpi(self, native: f32) -> f32 {
        match self {
            Resolution::Native => native,
            Resolution::Dpi(d) => d,
            Resolution::Percent(p) => native * f32::from(p) / 100.0,
        }
    }
}

/// The fixed resolutions offered next to Native, in dpi.
pub const DPI_STEPS: [f32; 6] = [1600.0, 2400.0, 3200.0, 4000.0, 6300.0, 8000.0];

/// The shares of native offered, in percent.
pub const PERCENT_STEPS: [u8; 3] = [75, 50, 25];

/// One choice of the resolution control.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolutionChoice {
    pub resolution: Resolution,
    /// The dpi it asks for (the frame's native dpi for Native).
    pub dpi: f32,
    /// False for values above native while the lens does not zoom: shown, but not selectable.
    pub enabled: bool,
}

/// Native first, then every step that is not native itself. Steps above `native` need the lens
/// to zoom in on a crop, so they are only enabled with `zoom`.
pub fn resolution_choices(native: f32, zoom: bool, max: f32) -> Vec<ResolutionChoice> {
    let mut out = vec![ResolutionChoice {
        resolution: Resolution::Native,
        dpi: native,
        enabled: true,
    }];
    for d in DPI_STEPS {
        // Native has its own row, and nothing is above what the lens reaches.
        if (d - native).abs() <= 1.0 || d > max {
            continue;
        }
        out.push(ResolutionChoice {
            resolution: Resolution::Dpi(d),
            dpi: d,
            enabled: d < native || zoom,
        });
    }
    for p in PERCENT_STEPS {
        out.push(ResolutionChoice {
            resolution: Resolution::Percent(p),
            dpi: Resolution::Percent(p).dpi(native),
            enabled: true,
        });
    }
    out
}

/// The resolution menu's rows, each group from the highest dpi to the lowest: the fixed
/// choices (Native in its place among them) and the percent choices. A percent row that gives the same dpi as a fixed row with this holder is left out,
/// unless it is the `current` choice, so no two rows show the same dpi (issue 715).
pub fn resolution_menu(
    native: f32,
    zoom: bool,
    max: f32,
    current: Resolution,
) -> (Vec<ResolutionChoice>, Vec<ResolutionChoice>) {
    let (mut fixed, percent): (Vec<_>, Vec<_>) = resolution_choices(native, zoom, max)
        .into_iter()
        .partition(|c| !matches!(c.resolution, Resolution::Percent(_)));
    fixed.sort_by(|a, b| b.dpi.total_cmp(&a.dpi));
    let mut percent: Vec<_> = percent
        .into_iter()
        .filter(|c| c.resolution == current || !fixed.iter().any(|f| (f.dpi - c.dpi).abs() <= 1.0))
        .collect();
    percent.sort_by(|a, b| b.dpi.total_cmp(&a.dpi));
    (fixed, percent)
}

/// `r` when the control offers it enabled for this frame and zoom setting, else Native: a
/// resolution the control cannot show as selected is never kept.
pub fn offered_resolution(r: Resolution, native: f32, zoom: bool, max: f32) -> Resolution {
    let ok = resolution_choices(native, zoom, max)
        .iter()
        .any(|c| c.enabled && c.resolution == r);
    if ok { r } else { Resolution::Native }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScanOptions {
    pub resolution: Resolution,
    /// Zoom the optics to the crop. Falls back to no zoom for a crop that is not centered.
    pub zoom: bool,
    /// Largest 3F a job may write, bytes: a job above it scans at a lower dpi (FlexColor's
    /// Scan 3F size limit).
    pub max_bytes: Option<u64>,
}

/// One planned scan: the request to send and what it will deliver.
#[derive(Clone, Debug)]
pub struct PlannedJob {
    pub name: String,
    pub request: ScanRequest,
    pub plan: Result<ScanPlan, String>,
    pub note: Option<&'static str>,
    /// How the finished scan is turned; the request is in film orientation either way.
    pub orient: Orient,
    /// Fine rotation the finished scan is straightened by (the crop's skew).
    pub skew: f32,
    /// The dpi was lowered so the 3F stays under the size limit.
    pub limited: bool,
}

/// The pieces of the label on a crop in the viewer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LabelParts {
    pub size: String,
    pub dpi: Option<String>,
    /// Width and height in pixels: only the selected crop shows them, so the other labels stay
    /// short (issue 719). None when `size` says them already.
    pub pixels: Option<String>,
    pub turn: Option<String>,
}

impl LabelParts {
    /// The sizes of a crop of `mm` that has (`w`, `h`) pixels.
    pub fn new(units: Units, mm: (f32, f32), (w, h): (usize, usize), px_per_mm: f32) -> Self {
        LabelParts {
            size: units.show_size(mm, Some(px_per_mm)),
            pixels: (units != Units::Pixels).then(|| format!("{w} × {h}")),
            ..Default::default()
        }
    }

    /// The pieces there are, in the order of the label.
    pub fn all(&self) -> Vec<String> {
        [
            Some(&self.size),
            self.dpi.as_ref(),
            self.pixels.as_ref(),
            self.turn.as_ref(),
        ]
        .into_iter()
        .flatten()
        .cloned()
        .collect()
    }
}

impl PlannedJob {
    /// Width and height in pixels of the finished file, after straightening and rotation.
    pub fn output_px(&self) -> Option<(u32, u32)> {
        let p = self.plan.as_ref().ok()?;
        Some(self.orient.size(self.straightened((p.width, p.lines))))
    }

    /// Bytes the scan takes in memory (16-bit RGB) while it arrives and once it is open, `None`
    /// when planning failed.
    pub fn scan_bytes(&self) -> Option<u64> {
        let p = self.plan.as_ref().ok()?;
        Some(u64::from(p.width) * u64::from(p.lines) * BYTES_3F_PER_PIXEL)
    }

    /// A size of the scanned box once the skew is taken out (the picture inside).
    fn straightened(&self, (w, h): (u32, u32)) -> (u32, u32) {
        let (w, h) =
            flexdrum_imaging::straighten::straightened_size(w as usize, h as usize, self.skew);
        (w as u32, h as u32)
    }

    /// "300 dpi, 4000 × 6000 px, 90° right (note)", or the planning error.
    pub fn detail(&self) -> String {
        match &self.plan {
            Ok(p) => {
                let (w, h) = self.orient.size((p.width, p.lines));
                let turn = crate::labels::orient(self.orient);
                format!(
                    "{:.0} dpi, {w} × {h} px{}{}",
                    p.dpi,
                    if turn.is_empty() {
                        String::new()
                    } else {
                        format!(", {turn}")
                    },
                    self.note.map(|n| format!(" ({n})")).unwrap_or_default()
                )
            }
            Err(e) => e.clone(),
        }
    }

    /// What the label on a crop in the viewer says, in the orientation of the finished scan.
    pub fn label_parts(&self, units: Units) -> LabelParts {
        match &self.plan {
            Ok(p) => {
                let (cw, ch) = (self.request.crop_width, self.request.crop_height);
                let (wcm, hcm) = self.orient.size(if self.skew == 0.0 {
                    (cw, ch)
                } else {
                    flexdrum_imaging::straighten::inner_size(cw, ch, self.skew)
                });
                let (w, h) = self.orient.size(self.straightened((p.width, p.lines)));
                let size = (w as usize, h as usize);
                let turn = crate::labels::orient(self.orient);
                LabelParts {
                    dpi: Some(format!("{:.0} dpi", p.dpi)),
                    turn: (!turn.is_empty()).then_some(turn),
                    ..LabelParts::new(units, (wcm * 10.0, hcm * 10.0), size, p.dpi / 25.4)
                }
            }
            // Why the crop cannot be scanned.
            Err(e) => LabelParts {
                size: e.clone(),
                ..LabelParts::default()
            },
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
    let mm = crop.to_mm(size_cm);
    let mut req = ScanRequest::whole_frame(frame);
    req.crop_left = mm.left / 10.0;
    req.crop_top = mm.top / 10.0;
    req.crop_width = (mm.width() / 10.0).max(MIN_CROP_CM);
    req.crop_height = (mm.height() / 10.0).max(MIN_CROP_CM);
    req.dpi = match opts.resolution {
        Resolution::Native | Resolution::Percent(_) => None,
        Resolution::Dpi(d) => Some(d),
    };
    req.zoom_to_crop = opts.zoom;
    // A share of native: of what this crop scans at natively, zoomed or not. Native itself may
    // have too many lines for the scanner.
    let share = |req: &mut ScanRequest| {
        if let Resolution::Percent(_) = opts.resolution
            && let Some(native) = resolutions(req, cal).ok().and_then(|r| r.first().copied())
        {
            req.dpi = Some(opts.resolution.dpi(native));
        }
    };
    share(&mut req);
    let mut note = None;
    if req.zoom_to_crop && plan_scan(&req, cal).is_err() {
        req.zoom_to_crop = false;
        note = Some("not centered, scanned without zoom");
        share(&mut req);
    }
    let mut limited = false;
    if let Some(max) = opts.max_bytes {
        // FlexColor scales the dpi by the square root of the overshoot and resamples; scans
        // here are taken at the scanner's own steps, so step to coarser ones until the file fits,
        // or the coarsest is reached. A step the scanner refuses as too long does not fit either.
        let wanted = req.dpi.unwrap_or(f32::INFINITY);
        let steps = resolutions(&req, cal).unwrap_or_default();
        for dpi in steps.into_iter().skip(1).filter(|d| *d < wanted - 0.5) {
            if plan_scan(&req, cal).is_ok_and(|p| bytes_3f(p.width, p.lines) <= max) {
                break;
            }
            req.dpi = Some(dpi);
            limited = true;
        }
    }
    let plan = plan_scan(&req, cal).map_err(|e| e.to_string());
    PlannedJob {
        name: String::new(),
        request: req,
        plan,
        note,
        orient: crop.orient,
        skew: crop.skew,
        limited,
    }
}

/// Turns on autofocus for every job, each sweeping its own crop. With the preview (its view
/// image, in film orientation, and its size in cm), each sweep reads the crop's most detailed
/// line instead of its middle one, which may run through sky or film base.
pub fn autofocus_jobs(jobs: &mut [PlannedJob], preview: Option<(&Image, (f32, f32))>) {
    for job in jobs {
        let req = &mut job.request;
        req.autofocus = true;
        req.focus_line_cm = preview.and_then(|(img, size)| focus_line(img, size, req));
    }
}

/// The focus lines [`autofocus_jobs`] found, kept for the preview they were read from: the
/// window plans its jobs on every redraw (the Scan footer, the estimate, the queue), and reading
/// each crop's rows again every time costs about a millisecond a crop.
#[derive(Default)]
pub struct FocusLines {
    /// The preview the lines were read from (held, so its address is not reused) and its size.
    preview: Option<(std::sync::Arc<Image>, (f32, f32))>,
    lines: std::collections::HashMap<[u32; 4], Option<f32>>,
}

impl FocusLines {
    /// Kept lines past this many are dropped (a long drag leaves one for each step).
    const MAX: usize = 256;

    /// [`autofocus_jobs`] for a preview kept as an `Arc`, with the lines already found reused.
    pub fn autofocus(
        &mut self,
        jobs: &mut [PlannedJob],
        preview: Option<(&std::sync::Arc<Image>, (f32, f32))>,
    ) {
        let same = match (&self.preview, preview) {
            (Some((a, sa)), Some((b, sb))) => std::sync::Arc::ptr_eq(a, b) && *sa == sb,
            _ => false,
        };
        if !same {
            self.lines.clear();
            self.preview = preview.map(|(img, size)| (img.clone(), size));
        }
        if self.lines.len() > Self::MAX {
            self.lines.clear();
        }
        for job in jobs {
            let req = &mut job.request;
            req.autofocus = true;
            req.focus_line_cm = preview.and_then(|(img, size)| {
                let key = [req.crop_left, req.crop_top, req.crop_width, req.crop_height]
                    .map(f32::to_bits);
                *self
                    .lines
                    .entry(key)
                    .or_insert_with(|| focus_line(img, size, req))
            });
        }
    }
}

/// The line of `req`'s crop with the most detail on a preview `size_cm` across, in cm from the
/// frame's top (as `crop_top`), away from the crop's top and bottom edges.
fn focus_line(img: &Image, size_cm: (f32, f32), req: &ScanRequest) -> Option<f32> {
    let (sx, sy) = (
        img.width as f32 / size_cm.0.max(0.01),
        img.height as f32 / size_cm.1.max(0.01),
    );
    let px = |cm: f32, s: f32| (cm * s).round().max(0.0) as usize;
    let cols = (
        px(req.crop_left, sx),
        px(req.crop_left + req.crop_width, sx),
    );
    // Not the crop's edge rows: the preview and the scan may not line up to the pixel.
    let inset = req.crop_height * 0.05;
    let rows = (
        px(req.crop_top + inset, sy),
        px(req.crop_top + req.crop_height - inset, sy),
    );
    let y = flexdrum_imaging::sharpness::most_detailed_row(img, cols, rows)?;
    Some((y as f32 + 0.5) / sy)
}

/// About how many bytes a 3F of `width` x `lines` scanner pixels takes on disk.
pub fn bytes_3f(width: u32, lines: u32) -> u64 {
    u64::from(width) * u64::from(lines) * BYTES_3F_PER_PIXEL + BYTES_3F_OVERHEAD
}

/// Plans every crop, or the whole frame when there are none. `size_cm` is the preview size,
/// `None` for the frame's own size. `name` gets the 1-based job number and the planned dpi
/// (0 when planning failed) and the crop's output orientation.
pub fn plan_batch(
    frame: Frame,
    size_cm: Option<(f32, f32)>,
    crops: &[Crop],
    opts: &ScanOptions,
    cal: &Calibration,
    name: impl Fn(usize, f32, Orient) -> String,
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
            job.name = name(i + 1, dpi, c.orient);
            job
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Size and time estimates
// ---------------------------------------------------------------------------------------------

/// FlexColor refuses 3F files whose pixel data exceeds this many bytes (`ScanDocument::save`).
pub const FLEXCOLOR_3F_MAX_BYTES: u64 = i32::MAX as u64;
/// FlexColor's line limit for a 3F file (`docs/roadmap/flexcolor-3f-compatibility.md`).
pub const FLEXCOLOR_3F_MAX_LINES: u32 = 65500;
/// A 3F stores 16-bit RGB: 3 samples of 2 bytes.
const BYTES_3F_PER_PIXEL: u64 = 6;
/// Settings XML reservation (FlexColor reserves a multiple of 400000 bytes), the thumbnail and the
/// two preview IFDs. A few hundred KB on top of the pixels; the size shown is "about".
const BYTES_3F_OVERHEAD: u64 = 600_000;

/// Time model constants, timed on an 848 (Windows, FireWire, 2026-12-10): a 60x60 preview (take
/// 4), a 3200 dpi scan and an 8000 dpi scan with autofocus (take 1), all of color negatives.
pub mod timing {
    /// Each line takes its CCD integration time plus this much transfer: 25.9 ms per line at
    /// take 1 (integration 25 ms) and 6.7 ms at take 4 (6.25 ms).
    pub const LINE_TRANSFER_S: f32 = 0.0007;
    /// Fixed cost per job besides its lines: moves to the frame and window setup (6 to 8 s
    /// before the first line), then the stop (4 s). Saving the file runs while the next job
    /// scans, so it is not counted.
    pub const JOB_OVERHEAD_S: f32 = 10.0;
    /// The focus sweep before a job that autofocuses.
    pub const AUTOFOCUS_S: f32 = 13.0;
    // A cold lamp warms up for about 25 s when it is first switched on; a batch normally
    // follows a preview, which leaves it warm, so no batch setup time is counted.
}

/// What the files from a job will contain, for size estimates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputFormat {
    /// One channel (B&W film) instead of three.
    pub gray: bool,
    /// TIFF sample depth, 8 or 16.
    pub bits: u16,
}

impl OutputFormat {
    pub const RGB16: OutputFormat = OutputFormat {
        gray: false,
        bits: 16,
    };

    pub fn samples(self) -> u64 {
        if self.gray { 1 } else { 3 }
    }

    /// "16-bit RGB" or "8-bit gray".
    pub fn label(self) -> String {
        format!(
            "{}-bit {}",
            self.bits,
            if self.gray { "gray" } else { "RGB" }
        )
    }

    /// Uncompressed TIFF pixel bytes for a `width` x `lines` image. Deflate (the default for
    /// Flexdrum exports) makes the file smaller by an amount that depends on the film.
    pub fn tiff_bytes(self, width: u32, lines: u32) -> u64 {
        u64::from(width) * u64::from(lines) * self.samples() * u64::from(self.bits / 8)
    }
}

/// Line period of a take, in seconds: the longest integration auto-exposure uses for it
/// (`f848::MAX_AUTO_INTEGRATION`, what color negatives and most slides get), within the take's
/// limits, plus the transfer. Thin film exposes for less and scans a little faster. Only the 848
/// was timed; for another model this is a first guess until its own scans are measured.
fn line_period_s(take: u8) -> f32 {
    let take = take.clamp(1, 4);
    let (min, max) = f848::INTEGRATION[usize::from(take - 1)];
    let us = (f848::MAX_AUTO_INTEGRATION / u32::from(take)).clamp(min, max);
    us as f32 / 1.0e6 + timing::LINE_TRANSFER_S
}

/// Seconds spent on dark and white calibration lines for a take, at that take's line period.
fn calibration_s(take: u8) -> f32 {
    f32::from(f848::DARK_LINES + f848::WHITE_LINES) * line_period_s(take)
}

/// File size limits a job runs into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitWarning {
    /// Pixel data over 2 GiB: no strict FlexColor 3F.
    TooBig,
    /// More lines than FlexColor reads: no strict FlexColor 3F.
    TooManyLines,
    /// The TIFF passes 4 GiB and is written as BigTIFF.
    BigTiff,
}

impl LimitWarning {
    pub fn text(self) -> String {
        match self {
            LimitWarning::TooBig => crate::t!("scan-warning-too-big"),
            LimitWarning::TooManyLines => crate::t!("scan-warning-too-many-lines"),
            LimitWarning::BigTiff => crate::t!("scan-warning-big-tiff"),
        }
    }
}

/// TIFF exports above about this size are written as BigTIFF (`flexdrum_imaging::tiff::write`).
const BIGTIFF_ABOVE: u64 = u32::MAX as u64;

/// What one planned job will cost.
#[derive(Clone, Debug, PartialEq)]
pub struct Estimate {
    /// Scanner pixels per line and lines, in film orientation.
    pub width: u32,
    pub lines: u32,
    /// Width and height of the finished file, after rotation.
    pub output: (u32, u32),
    pub take: u8,
    pub pixels: u64,
    /// Size of the 3F Flexdrum writes (16-bit RGB), about.
    pub bytes_3f: u64,
    /// Uncompressed TIFF size for the chosen format.
    pub bytes_tiff: u64,
    /// Drum scan time for the lines, without calibration or fixed overhead.
    pub scan_s: f32,
    /// Scan plus this job's fixed overhead; calibration is added once per batch.
    pub job_s: f32,
    pub warnings: Vec<LimitWarning>,
}

impl PlannedJob {
    /// Size and time of this job, `None` when planning failed.
    pub fn estimate(&self, out: OutputFormat) -> Option<Estimate> {
        let p = self.plan.as_ref().ok()?;
        let pixels = u64::from(p.width) * u64::from(p.lines);
        let pixel_bytes = pixels * BYTES_3F_PER_PIXEL;
        let mut warnings = Vec::new();
        if pixel_bytes > FLEXCOLOR_3F_MAX_BYTES {
            warnings.push(LimitWarning::TooBig);
        }
        if p.lines > FLEXCOLOR_3F_MAX_LINES {
            warnings.push(LimitWarning::TooManyLines);
        }
        let bytes_tiff = out.tiff_bytes(p.width, p.lines);
        if bytes_tiff > BIGTIFF_ABOVE {
            warnings.push(LimitWarning::BigTiff);
        }
        let scan_s = p.lines as f32 * line_period_s(p.take);
        Some(Estimate {
            width: p.width,
            lines: p.lines,
            output: self.orient.size(self.straightened((p.width, p.lines))),
            take: p.take,
            pixels,
            bytes_3f: pixel_bytes + BYTES_3F_OVERHEAD,
            bytes_tiff,
            scan_s,
            job_s: scan_s
                + timing::JOB_OVERHEAD_S
                + if self.request.autofocus {
                    timing::AUTOFOCUS_S
                } else {
                    0.0
                },
            warnings,
        })
    }
}

/// Totals for a whole batch.
#[derive(Clone, Debug, PartialEq)]
pub struct BatchEstimate {
    pub jobs: usize,
    pub bytes_3f: u64,
    pub bytes_tiff: u64,
    /// Calibration once per distinct take (the dark and white reference is reused between
    /// jobs of the same take), then every job.
    pub seconds: f32,
    pub warnings: Vec<LimitWarning>,
    /// Bytes of every scan in memory (16-bit RGB), and of the largest: what the memory budget
    /// weighs to warn.
    pub scan_bytes: u64,
    pub largest_scan: u64,
}

impl BatchEstimate {
    /// A warning when the batch needs more memory at its peak than `budget` allows a batch.
    pub(crate) fn memory_warning(&self, budget: crate::memory_budget::Budget) -> Option<String> {
        let (need, ram) = budget.batch_over(self.scan_bytes, self.largest_scan)?;
        Some(crate::t!(
            "scan-warning-memory",
            need = format_bytes(need),
            memory = format_bytes(ram)
        ))
    }
}

/// Adds up the jobs that planned; jobs that failed to plan are left out.
pub fn estimate_batch(jobs: &[PlannedJob], out: OutputFormat) -> BatchEstimate {
    estimate_batch_measured(jobs, out, |_| None)
}

/// Like [`estimate_batch`], but a job whose dpi `measured` knows the seconds for (from earlier
/// jobs at that dpi) counts those instead of the model's. Setup and calibration stay the
/// model's: they happen once per batch or take, not per job.
pub fn estimate_batch_measured(
    jobs: &[PlannedJob],
    out: OutputFormat,
    measured: impl Fn(f32) -> Option<f32>,
) -> BatchEstimate {
    let mut total = BatchEstimate {
        jobs: 0,
        bytes_3f: 0,
        bytes_tiff: 0,
        seconds: 0.0,
        warnings: Vec::new(),
        scan_bytes: 0,
        largest_scan: 0,
    };
    let mut takes = Vec::new();
    for (e, dpi, scan) in jobs
        .iter()
        .filter_map(|j| Some((j.estimate(out)?, j.plan.as_ref().ok()?.dpi, j.scan_bytes()?)))
    {
        total.scan_bytes += scan;
        total.largest_scan = total.largest_scan.max(scan);
        total.jobs += 1;
        total.bytes_3f += e.bytes_3f;
        total.bytes_tiff += e.bytes_tiff;
        total.seconds += measured(dpi).unwrap_or(e.job_s);
        if !takes.contains(&e.take) {
            takes.push(e.take);
            total.seconds += calibration_s(e.take);
        }
        for w in e.warnings {
            if !total.warnings.contains(&w) {
                total.warnings.push(w);
            }
        }
    }
    total
}

/// Room kept free beyond what a scan or save writes: a tenth of it, at least 1 GB (the system
/// and other programs need some too, and estimates are approximate).
pub fn disk_margin(need: u64) -> u64 {
    (need / 10).max(1_000_000_000)
}

/// Bytes `free` falls short of `need` plus the margin; None when it fits or `free` is unknown.
pub fn disk_short(need: u64, free: Option<u64>) -> Option<u64> {
    let want = need + disk_margin(need);
    free.filter(|&f| f < want).map(|f| want - f)
}

/// "340 MB", "1.2 GB" (decimal units, as file managers show them).
pub fn format_bytes(b: u64) -> String {
    let b = b as f64;
    if b >= 1.0e9 {
        format!("{:.1} GB", b / 1.0e9)
    } else if b >= 1.0e6 {
        format!("{:.0} MB", b / 1.0e6)
    } else {
        format!("{:.0} KB", (b / 1.0e3).max(1.0))
    }
}

/// "45 s", "4 min 20 s", "1 h 12 min": rounded, since the model is rough.
pub fn format_duration(s: f32) -> String {
    let s = s.max(0.0).round() as u64;
    match s {
        0..=59 => format!("{s} s"),
        60..=3599 => {
            let (m, r) = (s / 60, s % 60);
            if r == 0 {
                format!("{m} min")
            } else {
                format!("{m} min {r} s")
            }
        }
        _ => format!("{} h {} min", s / 3600, (s % 3600) / 60),
    }
}

impl Estimate {
    /// "3F 343 MB, TIFF 16-bit RGB 343 MB (before compression)".
    pub fn size_line(&self, out: OutputFormat) -> String {
        format!(
            "3F {}, TIFF {} {}",
            format_bytes(self.bytes_3f),
            out.label(),
            format_bytes(self.bytes_tiff)
        )
    }

    /// "about 4 min 20 s" for this job alone.
    pub fn time_line(&self) -> String {
        format!("about {}", format_duration(self.job_s))
    }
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
            max_bytes: None,
        }
    }

    #[test]
    fn autofocus_reads_each_crops_most_detailed_preview_line() {
        // A preview 100 px per cm, flat but for a textured row at 1.0 cm and one at 4.0 cm.
        let (w, h) = (634, 645);
        let mut img = Image::new(w, h);
        img.data.fill(6000);
        for y in [100, 400] {
            for x in 0..w {
                let v = if x % 2 == 0 { 2000 } else { 10000 };
                img.data[(y * w + x) * 3..(y * w + x) * 3 + 3].fill(v);
            }
        }
        let size = (w as f32 / 100.0, h as f32 / 100.0);
        let crop = |top: f32| Crop {
            y: top / size.1,
            h: 2.0 / size.1,
            ..Crop::WHOLE
        };
        let mut jobs = plan_batch(
            frame(),
            Some(size),
            &[crop(0.5), crop(3.0), crop(1.5)],
            &opts(false),
            &Calibration::DEFAULT,
            |_, _, _| String::new(),
        );
        assert!(jobs.iter().all(|j| !j.request.autofocus));
        autofocus_jobs(&mut jobs, Some((&img, size)));
        let lines: Vec<_> = jobs.iter().map(|j| j.request.focus_line_cm).collect();
        assert!(jobs.iter().all(|j| j.request.autofocus));
        assert!((lines[0].unwrap() - 1.005).abs() < 0.01, "{lines:?}");
        assert!((lines[1].unwrap() - 4.005).abs() < 0.01, "{lines:?}");
        // No detail inside the crop: the sweep reads its middle line.
        assert_eq!(lines[2], None);
        // Without a preview every crop is still focused, on its middle line.
        autofocus_jobs(&mut jobs, None);
        assert!(
            jobs.iter()
                .all(|j| j.request.autofocus && j.request.focus_line_cm.is_none())
        );
    }

    #[test]
    fn kept_focus_lines_match_a_fresh_read_and_follow_the_preview() {
        let mut img = Image::new(200, 200);
        for y in 0..200 {
            for x in 0..200 {
                let v = if y == 120 && x % 2 == 0 { 2000 } else { 9000 };
                img.data[(y * 200 + x) * 3..(y * 200 + x) * 3 + 3].fill(v);
            }
        }
        let img = std::sync::Arc::new(img);
        let crops = [Crop {
            x: 0.1,
            y: 0.1,
            w: 0.8,
            h: 0.8,
            ..Crop::WHOLE
        }];
        let size = size();
        let plan = || {
            plan_batch(
                frame(),
                Some(size),
                &crops,
                &opts(false),
                &Calibration::DEFAULT,
                |_, _, _| String::new(),
            )
        };
        let mut fresh = plan();
        autofocus_jobs(&mut fresh, Some((&img, size)));
        let mut kept = FocusLines::default();
        for _ in 0..2 {
            let mut jobs = plan();
            kept.autofocus(&mut jobs, Some((&img, size)));
            assert_eq!(
                jobs[0].request.focus_line_cm,
                fresh[0].request.focus_line_cm
            );
            assert!(jobs[0].request.focus_line_cm.is_some());
        }
        // A new preview is read again, not answered from the old one's lines.
        let flat = std::sync::Arc::new(Image::new(200, 200));
        let mut jobs = plan();
        kept.autofocus(&mut jobs, Some((&flat, size)));
        assert_eq!(jobs[0].request.focus_line_cm, None);
    }

    #[test]
    fn disk_space_keeps_a_margin() {
        const GB: u64 = 1_000_000_000;
        // Small writes still keep 1 GB free; big ones a tenth more.
        assert_eq!(disk_short(GB / 2, Some(2 * GB)), None);
        assert_eq!(disk_short(GB / 2, Some(GB)), Some(GB / 2));
        assert_eq!(disk_short(20 * GB, Some(22 * GB)), None);
        assert_eq!(disk_short(20 * GB, Some(21 * GB)), Some(GB));
        // Unknown free space never blocks.
        assert_eq!(disk_short(20 * GB, None), None);
    }

    #[test]
    fn a_crop_look_overrides_only_what_it_sets() {
        let (f, e) = (Film::ColorNegative, EngineKind::Print);
        assert_eq!(CropLook::BATCH.resolve(f, e), (f, e));
        let film = CropLook {
            film: Some(Film::BwNegative),
            ..CropLook::BATCH
        };
        assert_eq!(film.resolve(f, e), (Film::BwNegative, e));
        let engine = CropLook {
            engine: Some(EngineKind::Flat),
            ..CropLook::BATCH
        };
        assert_eq!(engine.resolve(f, e), (f, EngineKind::Flat));
    }

    #[test]
    fn preview_fractions_map_to_film_mm_for_every_frame() {
        for f in FRAMES_848 {
            let size = (f.width_mode1, f.height);
            // The whole frame is the frame's own size.
            let whole = Crop::WHOLE.to_mm(size);
            assert_eq!((whole.left, whole.top), (0.0, 0.0));
            assert!(
                (whole.right - f.width_mode1 * 10.0).abs() < 1e-3,
                "{}",
                f.name
            );
            assert!((whole.bottom - f.height * 10.0).abs() < 1e-3, "{}", f.name);
            let c = Crop {
                x: 0.125,
                y: 0.25,
                w: 0.5,
                h: 0.375,
                ..Crop::WHOLE
            };
            let mm = c.to_mm(size);
            assert!((mm.left - 0.125 * size.0 * 10.0).abs() < 1e-3);
            assert!((mm.height() - 0.375 * size.1 * 10.0).abs() < 1e-3);
            // And back.
            let back = Crop::WHOLE.with_mm(mm, size);
            for (a, b) in [(back.x, c.x), (back.y, c.y), (back.w, c.w), (back.h, c.h)] {
                assert!((a - b).abs() < 1e-5, "{}: {a} vs {b}", f.name);
            }
            // The scan request is the same rectangle in cm.
            let job = plan_crop(*f, size, c, &opts(false), &Calibration::DEFAULT);
            let q = &job.request;
            let got = [q.crop_left, q.crop_top, q.crop_width, q.crop_height];
            let want = [mm.left, mm.top, mm.width(), mm.height()].map(|v| v / 10.0);
            for (g, w) in got.iter().zip(want) {
                assert!(
                    (g - w.max(0.0)).abs() < 1e-4,
                    "{}: {got:?} vs {want:?}",
                    f.name
                );
            }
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
            |n, _, _| format!("scan{n}"),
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
            |n, d, _| format!("{n}-{d:.0}"),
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
            orient: Orient::IDENTITY,
            skew: 0.0,
            look: CropLook::BATCH,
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
            orient: Orient::IDENTITY,
            skew: 0.0,
            look: CropLook::BATCH,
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
            orient: Orient::IDENTITY,
            skew: 0.0,
            look: CropLook::BATCH,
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
            orient: Orient::IDENTITY,
            skew: 0.0,
            look: CropLook::BATCH,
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
            orient: Orient::IDENTITY,
            skew: 0.0,
            look: CropLook::BATCH,
        };
        let o = ScanOptions {
            resolution: Resolution::Dpi(1000.0),
            zoom: true,
            max_bytes: None,
        };
        let jobs = plan_batch(
            frame(),
            None,
            &[crop],
            &o,
            &Calibration::DEFAULT,
            |_, d, _| format!("{d:.0}"),
        );
        let one = plan_crop(frame(), size(), crop, &o, &Calibration::DEFAULT);
        let dpi = jobs[0].plan.as_ref().unwrap().dpi;
        assert_eq!(jobs[0].name, format!("{dpi:.0}"));
        assert_eq!(
            one.label_parts(Units::Mm).dpi,
            Some(format!("{dpi:.0} dpi"))
        );
        assert!(jobs[0].detail().starts_with(&format!("{dpi:.0} dpi")));
    }

    fn all_orients() -> Vec<Orient> {
        (0..8)
            .map(|k| Orient {
                turns: k % 4,
                mirror: k >= 4,
            })
            .collect()
    }

    fn rect() -> Crop {
        Crop {
            x: 0.1,
            y: 0.2,
            w: 0.3,
            h: 0.5,
            orient: Orient::IDENTITY,
            skew: 0.0,
            look: CropLook::BATCH,
        }
    }

    #[test]
    fn a_rotated_crop_requests_the_same_scan_and_swaps_the_output() {
        let o = ScanOptions {
            resolution: Resolution::Dpi(1000.0),
            zoom: false,
            max_bytes: None,
        };
        let flat = plan_crop(frame(), size(), rect(), &o, &Calibration::DEFAULT);
        let (fw, fh) = flat.output_px().unwrap();
        for orient in all_orients() {
            let c = Crop { orient, ..rect() };
            let job = plan_crop(frame(), size(), c, &o, &Calibration::DEFAULT);
            // ScanRequest has no PartialEq; its Debug form lists every field.
            assert_eq!(
                format!("{:?}", job.request),
                format!("{:?}", flat.request),
                "{orient:?}"
            );
            assert_eq!(job.orient, orient);
            let p = job.plan.as_ref().unwrap();
            assert_eq!((p.width, p.lines), (fw, fh));
            let want = if orient.swaps() { (fh, fw) } else { (fw, fh) };
            assert_eq!(job.output_px(), Some(want), "{orient:?}");
            let e = job.estimate(OutputFormat::RGB16).unwrap();
            assert_eq!(e.output, want);
            assert_eq!((e.width, e.lines), (fw, fh), "the scan itself is unchanged");
            let parts = job.label_parts(Units::Mm).all();
            assert_eq!(parts[2], format!("{} × {}", want.0, want.1));
            assert!(
                job.detail()
                    .contains(&format!("{} × {} px", want.0, want.1))
            );
            assert_eq!(parts.len() == 4, orient != Orient::IDENTITY);
        }
        let turned = Crop {
            orient: Orient::IDENTITY.rotated(1),
            ..rect()
        };
        let job = plan_crop(frame(), size(), turned, &o, &Calibration::DEFAULT);
        let (wcm, hcm) = (rect().w * size().0, rect().h * size().1);
        let parts = job.label_parts(Units::Cm).all();
        assert_eq!(parts[0], format!("{hcm:.2} × {wcm:.2} cm"));
        assert_eq!(parts[3], "90° right");
        assert_eq!(job.label_parts(Units::Pixels).pixels, None);
    }

    #[test]
    fn the_scan_setting_carries_the_crop_rotation_in_flexcolor_keys() {
        use flexdrum_imaging::develop::Film;
        use flexdrum_imaging::workflow::default_setting;
        let base = default_setting(Film::ColorNegative);
        // Upright crops leave the setting as it was.
        assert!(Orient::IDENTITY.apply_to(base.clone()) == base);
        for orient in all_orients() {
            let c = Crop { orient, ..rect() };
            let job = plan_crop(frame(), size(), c, &opts(false), &Calibration::DEFAULT);
            let s = job.orient.apply_to(base.clone());
            if orient != Orient::IDENTITY {
                let d = s.description.clone().unwrap();
                assert_eq!(d.rotation, Some(i64::from(orient.turns)));
                assert_eq!(d.mirror, Some(orient.mirror));
            }
            assert_eq!(Orient::of_setting(&s), orient);
            // The rest of the setting is the batch's.
            assert!(
                flexdrum_imaging::develop::adjustments(&s)
                    == flexdrum_imaging::develop::adjustments(&base)
            );
        }
    }

    #[test]
    fn crops_map_to_a_rotated_view_and_back() {
        for o in all_orients() {
            let c = Crop {
                orient: Orient::IDENTITY.rotated(3),
                ..rect()
            };
            let v = c.to_view(o);
            assert_eq!(v.orient, c.orient);
            let (vw, vh) = o.size((c.w, c.h));
            assert!((v.w - vw).abs() < 1e-6 && (v.h - vh).abs() < 1e-6, "{o:?}");
            let back = v.from_view(o);
            for (a, b) in [(back.x, c.x), (back.y, c.y), (back.w, c.w), (back.h, c.h)] {
                assert!((a - b).abs() < 1e-6, "{o:?}: {back:?} vs {c:?}");
            }
            assert_eq!(back.orient, c.orient);
            // A crop drawn upright on the view comes out upright.
            let drawn = Crop { orient: o, ..v }.from_view(o);
            assert_eq!(drawn.relative_to(o), Orient::IDENTITY);
        }
        // Binary fractions survive exactly.
        let exact = Crop {
            x: 0.25,
            y: 0.125,
            w: 0.5,
            h: 0.375,
            orient: Orient::IDENTITY,
            skew: 0.0,
            look: CropLook::BATCH,
        };
        for o in all_orients() {
            assert_eq!(exact.to_view(o).from_view(o), exact, "{o:?}");
        }
    }
}

#[cfg(test)]
mod resolution_tests {
    use super::*;

    #[test]
    fn native_first_and_never_twice() {
        let c = resolution_choices(3200.0, false, f848::MAX_DPI);
        assert_eq!(c[0].resolution, Resolution::Native);
        assert_eq!(c[0].dpi, 3200.0);
        assert!(!c.iter().any(|c| c.resolution == Resolution::Dpi(3200.0)));
        assert_eq!(c.len(), DPI_STEPS.len() + PERCENT_STEPS.len());
    }

    #[test]
    fn menu_never_shows_one_dpi_twice() {
        // 3200 native: 50 % is 1600 and 75 % is 2400, both fixed steps.
        let (fixed, percent) = resolution_menu(3200.0, false, f848::MAX_DPI, Resolution::Native);
        // Highest dpi first, Native in its place (8000 ... 3200 native ... 1600).
        assert!(fixed.windows(2).all(|w| w[0].dpi > w[1].dpi));
        assert_eq!(fixed[0].dpi, 8000.0);
        assert!(fixed.iter().any(|c| c.resolution == Resolution::Native));
        let left: Vec<_> = percent.iter().map(|c| c.resolution).collect();
        assert_eq!(left, vec![Resolution::Percent(25)]);
        // The current choice always stays, so the menu can show it as checked.
        let (_, percent) = resolution_menu(3200.0, false, f848::MAX_DPI, Resolution::Percent(50));
        assert!(
            percent
                .iter()
                .any(|c| c.resolution == Resolution::Percent(50))
        );
        // 4000 native (a smaller holder): 75 % is 3000, which no fixed step gives.
        let (_, percent) = resolution_menu(4000.0, false, f848::MAX_DPI, Resolution::Native);
        assert!(
            percent
                .iter()
                .any(|c| c.resolution == Resolution::Percent(75))
        );
    }

    #[test]
    fn steps_above_native_need_zoom() {
        let off = resolution_choices(3200.0, false, f848::MAX_DPI);
        let on = resolution_choices(3200.0, true, f848::MAX_DPI);
        for (a, b) in off.iter().zip(&on) {
            assert_eq!(a.enabled, a.dpi <= 3200.0, "{a:?}");
            assert!(b.enabled, "{b:?}");
        }
    }

    #[test]
    fn hidden_values_fall_back_to_native() {
        let r = Resolution::Dpi(8000.0);
        assert_eq!(offered_resolution(r, 3200.0, true, f848::MAX_DPI), r);
        assert_eq!(
            offered_resolution(r, 3200.0, false, f848::MAX_DPI),
            Resolution::Native
        );
        // A step equal to native is shown as Native.
        assert_eq!(
            offered_resolution(Resolution::Dpi(3200.0), 3200.0, false, f848::MAX_DPI),
            Resolution::Native
        );
        assert_eq!(
            offered_resolution(Resolution::Dpi(1600.0), 3200.0, false, f848::MAX_DPI),
            Resolution::Dpi(1600.0)
        );
    }

    /// FlexColor's `Calc3fResolution`: take-one dpi x pct / 100, always selectable.
    #[test]
    fn percent_is_a_share_of_native() {
        let c = resolution_choices(3200.0, false, f848::MAX_DPI);
        let half = c
            .iter()
            .find(|c| c.resolution == Resolution::Percent(50))
            .unwrap();
        assert_eq!((half.dpi, half.enabled), (1600.0, true));
        assert_eq!(Resolution::Percent(25).dpi(4000.0), 1000.0);
        let r = Resolution::Percent(75);
        assert_eq!(offered_resolution(r, 3200.0, false, f848::MAX_DPI), r);
    }
}

#[cfg(test)]
mod estimate_tests {
    use super::*;
    use flextight::frames::FRAMES_848;

    fn whole(film_dpi: Resolution) -> PlannedJob {
        let o = ScanOptions {
            resolution: film_dpi,
            zoom: false,
            max_bytes: None,
        };
        plan_crop(
            FRAMES_848[0],
            (FRAMES_848[0].width_mode1, FRAMES_848[0].height),
            Crop::WHOLE,
            &o,
            &Calibration::DEFAULT,
        )
    }

    #[test]
    fn percent_plans_a_share_of_the_native_dpi() {
        let native = whole(Resolution::Native);
        let half = whole(Resolution::Percent(50));
        let (n, h) = (native.plan.unwrap(), half.plan.unwrap());
        assert!((h.dpi - n.dpi / 2.0).abs() < 1.0, "{} vs {}", h.dpi, n.dpi);
        assert!(!half.limited);
    }

    /// FlexColor's size limit: a job over it scans at a lower dpi, and the 3F fits.
    #[test]
    fn a_size_limit_lowers_the_dpi_until_the_3f_fits() {
        let free = whole(Resolution::Native);
        let big = free.estimate(OutputFormat::RGB16).unwrap().bytes_3f;
        let max = big / 3;
        let o = ScanOptions {
            resolution: Resolution::Native,
            zoom: false,
            max_bytes: Some(max),
        };
        let job = plan_crop(
            FRAMES_848[0],
            (FRAMES_848[0].width_mode1, FRAMES_848[0].height),
            Crop::WHOLE,
            &o,
            &Calibration::DEFAULT,
        );
        assert!(job.limited);
        let e = job.estimate(OutputFormat::RGB16).unwrap();
        assert!(e.bytes_3f <= max, "{} > {max}", e.bytes_3f);
        // One take coarser is enough here: half the dpi, a quarter of the bytes.
        assert_eq!(job.plan.as_ref().unwrap().take, 2);
        // A limit the scan fits under changes nothing.
        let roomy = plan_crop(
            FRAMES_848[0],
            (FRAMES_848[0].width_mode1, FRAMES_848[0].height),
            Crop::WHOLE,
            &ScanOptions {
                max_bytes: Some(big * 2),
                ..o
            },
            &Calibration::DEFAULT,
        );
        assert!(!roomy.limited);
        assert_eq!(roomy.plan.unwrap().dpi, free.plan.unwrap().dpi);
    }

    #[test]
    fn a_size_limit_and_a_share_work_on_the_other_scanners() {
        use flextight::model::Model;
        let job = |model, name, resolution, max_bytes| {
            let f = flextight::frames::by_name(model, name).unwrap();
            let o = ScanOptions {
                resolution,
                zoom: false,
                max_bytes,
            };
            let cal = Calibration::for_model(model);
            plan_crop(f, (f.width_mode1, f.height), Crop::WHOLE, &o, &cal)
        };
        // The X5 has one step for a 4x5: a limit it cannot reach ends the search.
        for model in [Model::F949, Model::X5] {
            assert!(
                job(model, "4\"x5\"", Resolution::Native, Some(1))
                    .plan
                    .is_ok()
            );
        }
        // A strip is too long for the 646 at native resolution, and not at less.
        for model in [Model::F646, Model::X1] {
            assert!(
                job(model, "24x36x6", Resolution::Native, None)
                    .plan
                    .is_err()
            );
            let half = job(model, "24x36x6", Resolution::Percent(50), None);
            assert_eq!(half.plan.unwrap().take, 2);
            assert!(!half.limited);
            let lowered = job(model, "24x36x6", Resolution::Native, Some(u64::MAX));
            assert_eq!(lowered.plan.unwrap().take, 2);
            assert!(lowered.limited);
        }
    }

    /// A skewed crop scans its whole box (same request) and comes out the size of the
    /// straightened picture inside it.
    #[test]
    fn skewed_crop_scans_the_box_and_outputs_the_picture() {
        let o = ScanOptions {
            resolution: Resolution::Dpi(1000.0),
            zoom: false,
            max_bytes: None,
        };
        let size = (FRAMES_848[0].width_mode1, FRAMES_848[0].height);
        let crop = Crop {
            x: 0.1,
            y: 0.2,
            w: 0.5,
            h: 0.4,
            ..Crop::WHOLE
        };
        let straight = plan_crop(FRAMES_848[0], size, crop, &o, &Calibration::DEFAULT);
        let skewed = plan_crop(
            FRAMES_848[0],
            size,
            Crop { skew: 2.0, ..crop },
            &o,
            &Calibration::DEFAULT,
        );
        let r = |j: &PlannedJob| {
            let q = &j.request;
            (q.crop_left, q.crop_top, q.crop_width, q.crop_height, q.dpi)
        };
        assert_eq!(r(&skewed), r(&straight));
        assert_eq!(skewed.plan, straight.plan);
        assert_eq!(skewed.skew, 2.0);
        let (sw, sh) = straight.output_px().unwrap();
        let (kw, kh) = skewed.output_px().unwrap();
        assert!(kw < sw && kh < sh);
        let e = skewed.estimate(OutputFormat::RGB16).unwrap();
        assert_eq!(e.output, (kw, kh));
        // A mirrored view flips the tilt; quarter turns keep it.
        let c = Crop { skew: 2.0, ..crop };
        assert_eq!(c.to_view(Orient::IDENTITY.rotated(1)).skew, 2.0);
        assert_eq!(c.to_view(Orient::IDENTITY.flipped()).skew, -2.0);
        let o = Orient::IDENTITY.rotated(1).flipped();
        let back = c.to_view(o).from_view(o);
        assert!((back.x - c.x).abs() < 1e-6 && (back.y - c.y).abs() < 1e-6);
        assert_eq!((back.skew, back.orient), (c.skew, c.orient));
    }

    #[test]
    fn sizes_follow_the_plan_bit_depth_and_channels() {
        let job = whole(Resolution::Native);
        let p = job.plan.clone().unwrap();
        let e = job.estimate(OutputFormat::RGB16).unwrap();
        assert_eq!((e.width, e.lines), (p.width, p.lines));
        assert_eq!(e.pixels, u64::from(p.width) * u64::from(p.lines));
        assert_eq!(e.bytes_3f, e.pixels * 6 + BYTES_3F_OVERHEAD);
        assert_eq!(e.bytes_tiff, e.pixels * 6);
        let gray8 = job
            .estimate(OutputFormat {
                gray: true,
                bits: 8,
            })
            .unwrap();
        assert_eq!(gray8.bytes_tiff, e.pixels);
        let rgb8 = job
            .estimate(OutputFormat {
                gray: false,
                bits: 8,
            })
            .unwrap();
        assert_eq!(rgb8.bytes_tiff, e.pixels * 3);
        // A 3F is 16-bit RGB whatever the film.
        assert_eq!(gray8.bytes_3f, e.bytes_3f);
    }

    #[test]
    fn time_grows_with_lines_and_falls_with_take() {
        let fast = whole(Resolution::Dpi(800.0))
            .estimate(OutputFormat::RGB16)
            .unwrap();
        let slow = whole(Resolution::Native)
            .estimate(OutputFormat::RGB16)
            .unwrap();
        assert!(slow.lines > fast.lines);
        assert!(slow.scan_s > fast.scan_s);
        assert!(fast.take > slow.take);
        // Same take, double the lines, double the scan time.
        assert!(line_period_s(1) > line_period_s(4));
        let per_line = |e: &Estimate| e.scan_s / e.lines as f32;
        assert!((per_line(&slow) - line_period_s(slow.take)).abs() < 1e-6);
    }

    #[test]
    fn autofocus_adds_its_sweep_to_the_job() {
        let mut job = whole(Resolution::Native);
        let plain = job.estimate(OutputFormat::RGB16).unwrap();
        job.request.autofocus = true;
        let focused = job.estimate(OutputFormat::RGB16).unwrap();
        assert_eq!(focused.scan_s, plain.scan_s);
        assert!((focused.job_s - plain.job_s - timing::AUTOFOCUS_S).abs() < 1e-3);
    }

    #[test]
    fn measured_jobs_replace_the_models_time_but_not_setup_or_calibration() {
        let a = whole(Resolution::Native);
        let c = whole(Resolution::Dpi(800.0));
        let ea = a.estimate(OutputFormat::RGB16).unwrap();
        let ec = c.estimate(OutputFormat::RGB16).unwrap();
        let native = a.plan.as_ref().unwrap().dpi;
        // Only the native dpi is measured: the 800 dpi job keeps the model's time.
        let got = estimate_batch_measured(&[a.clone(), a.clone(), c], OutputFormat::RGB16, |d| {
            ((d - native).abs() < 0.5).then_some(20.0)
        });
        let want = 40.0 + ec.job_s + calibration_s(ea.take) + calibration_s(ec.take);
        assert!((got.seconds - want).abs() < 1e-3);
        let none = estimate_batch_measured(std::slice::from_ref(&a), OutputFormat::RGB16, |_| None);
        assert_eq!(none, estimate_batch(&[a], OutputFormat::RGB16));
    }

    #[test]
    fn line_period_matches_the_848_as_timed() {
        // 176 s for 6803 lines at take 1, 40 s for 5937 lines at take 4 (timed to the second).
        assert!((line_period_s(1) * 6803.0 - 176.0).abs() < 2.0);
        assert!((line_period_s(4) * 5937.0 - 40.0).abs() < 2.0);
        for take in 1..=4u8 {
            let (min, max) = f848::INTEGRATION[usize::from(take - 1)];
            let us = line_period_s(take) * 1.0e6;
            assert!(us >= min as f32 && us <= max as f32 + 1000.0, "take {take}");
        }
    }

    #[test]
    fn batch_calibrates_once_per_take_and_sets_up_once() {
        let a = whole(Resolution::Native);
        let b = whole(Resolution::Native);
        let c = whole(Resolution::Dpi(800.0));
        let ea = a.estimate(OutputFormat::RGB16).unwrap();
        let ec = c.estimate(OutputFormat::RGB16).unwrap();
        let one = estimate_batch(std::slice::from_ref(&a), OutputFormat::RGB16);
        assert_eq!(one.jobs, 1);
        let want = ea.job_s + calibration_s(ea.take);
        assert!((one.seconds - want).abs() < 1e-3);
        let two = estimate_batch(&[a.clone(), b], OutputFormat::RGB16);
        assert!(
            (two.seconds - (want + ea.job_s)).abs() < 1e-3,
            "same take shares calibration"
        );
        let mixed = estimate_batch(&[a, c], OutputFormat::RGB16);
        let want = ea.job_s + ec.job_s + calibration_s(ea.take) + calibration_s(ec.take);
        assert!((mixed.seconds - want).abs() < 1e-3);
        assert_eq!(mixed.bytes_3f, ea.bytes_3f + ec.bytes_3f);
    }

    #[test]
    fn failed_plans_are_skipped_and_an_empty_batch_costs_nothing() {
        let mut bad = whole(Resolution::Native);
        bad.plan = Err("no".into());
        assert!(bad.estimate(OutputFormat::RGB16).is_none());
        let e = estimate_batch(&[bad], OutputFormat::RGB16);
        assert_eq!((e.jobs, e.seconds, e.bytes_3f), (0, 0.0, 0));
    }

    #[test]
    fn strict_3f_limits_are_flagged() {
        let mut job = whole(Resolution::Native);
        let ok = job.estimate(OutputFormat::RGB16).unwrap();
        assert!(ok.warnings.is_empty());
        let mut p = job.plan.clone().unwrap();
        p.lines = FLEXCOLOR_3F_MAX_LINES + 1;
        job.plan = Ok(p.clone());
        let e = job.estimate(OutputFormat::RGB16).unwrap();
        assert!(e.warnings.contains(&LimitWarning::TooManyLines));
        p.lines = 60_000;
        p.width = 7_000; // 420 Mpx * 6 > 2 GiB
        job.plan = Ok(p);
        let e = job.estimate(OutputFormat::RGB16).unwrap();
        assert_eq!(e.warnings, vec![LimitWarning::TooBig]);
        let b = estimate_batch(&[job], OutputFormat::RGB16);
        assert_eq!(b.warnings, vec![LimitWarning::TooBig]);
    }

    #[test]
    fn bigtiff_and_memory_are_flagged() {
        let mut job = whole(Resolution::Native);
        let mut p = job.plan.clone().unwrap();
        p.width = 7992;
        p.lines = 53_500; // 2.6 GB of 16-bit RGB
        job.plan = Ok(p);
        let rgb16 = job.estimate(OutputFormat::RGB16).unwrap();
        assert!(!rgb16.warnings.contains(&LimitWarning::BigTiff));
        let three = estimate_batch(
            &[job.clone(), job.clone(), job.clone()],
            OutputFormat::RGB16,
        );
        assert_eq!(three.scan_bytes, 3 * rgb16.pixels * 6);
        assert_eq!(three.largest_scan, rgb16.pixels * 6);

        let mut p = job.plan.clone().unwrap();
        p.lines = 100_000; // 4.8 GB
        job.plan = Ok(p);
        let e = job.estimate(OutputFormat::RGB16).unwrap();
        assert!(e.warnings.contains(&LimitWarning::BigTiff));
        assert!(crate::platform::machine().ram.is_none_or(|m| m > 1 << 30));
    }

    #[test]
    fn formatting() {
        assert_eq!(format_bytes(340_000_000), "340 MB");
        assert_eq!(format_bytes(1_234_000_000), "1.2 GB");
        assert_eq!(format_bytes(10), "1 KB");
        assert_eq!(format_duration(45.2), "45 s");
        assert_eq!(format_duration(260.0), "4 min 20 s");
        assert_eq!(format_duration(120.0), "2 min");
        assert_eq!(format_duration(4320.0), "1 h 12 min");
    }
}
