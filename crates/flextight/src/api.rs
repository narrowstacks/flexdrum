//! The stable entry point for programs that drive a Flextight: find scanners, open one into a
//! [`Session`], read what it can do and scan into linear 16-bit RGB.
//!
//! ```no_run
//! use flextight::api::{self, Film, ScanSpec, Session, Window};
//!
//! let devices = api::list_devices(false)?;
//! let mut session = Session::open(&devices[0].id)?;
//! let caps = session.capabilities();
//! let spec = ScanSpec {
//!     window: Window::Normalized { left: 0.1, top: 0.1, right: 0.9, bottom: 0.9 },
//!     dpi: Some(caps.frames[0].dpis[1]),
//!     film: Film::Negative,
//!     ..ScanSpec::default()
//! };
//! let scan = session.scan(&spec, &mut ())?;
//! assert_eq!(scan.data.len(), scan.width as usize * scan.height as usize * 3);
//! # Ok::<(), flextight::Error>(())
//! ```
//!
//! Everything here is a thin layer over the driver's own steps (discovery, [`Scanner::open`],
//! [`Scanner::acquire_streaming`], holder detection, FPGA loading), the same ones Flexdrum's CLI
//! and app call, so a scan through this module is the scan they make. One default differs from
//! FlexColor's: negatives are calibrated so open light lands at 90 % of full scale
//! ([`NEGATIVE_WHITE_LEVEL`]) and a clear film base does not clip; positives keep FlexColor's
//! 106 % ([`FLEXCOLOR_WHITE_LEVEL`]). [`ScanSpec::white_level`] overrides either.
//!
//! A scan that fails after rows arrived (a lost cable, a cancel) hands them back with the
//! error: [`Session::scan`] fails with a [`ScanError`] whose [`ScanError::partial`] holds the
//! rows received and the rows planned. Keeping or dropping them is the caller's choice; `?`
//! into [`Result`] drops them.
//!
//! What is not here: ejecting the holder (the reverse-engineered protocol in docs/re/ has no
//! command for it, and FlexColor sends none), downloading scanner OS code (use `flexctl`),
//! custom holder profiles, and ICC profiles (color management lives in Flexdrum's GPL imaging
//! crate; the pixels are the scanner's device RGB).

use std::cell::RefCell;
use std::path::Path;

use crate::discovery::{Candidate, ScannerSource, ScsiSource, SimSource, discover};
use crate::firmware::{FirmwareSet, Kit};
use crate::frames::{self, Frame};
use crate::holders;
use crate::model::{Model, f848};
use crate::optics::Calibration;
use crate::scanner::{ScanRequest, Scanner, plan_scan, resolutions};
use crate::sim::{SimConfig, SimSpeed};

pub use crate::holders::Detection;
pub use crate::scanner::{FirmwareState, Observer, ScanInfo};
pub use crate::{Error, ErrorKind, Result};

/// The id of the simulated Flextight 848 in [`list_devices`] and [`Session::open`]. Other
/// simulated models add their key: "sim-photo".
pub const SIM_ID: &str = "sim";

/// Progress phases a scan reports to [`Observer::progress`], in order.
pub mod phase {
    /// Reading the holder's code strip (only when [`ScanSpec::frame`](super::ScanSpec::frame)
    /// is None).
    pub const READING_HOLDER: &str = "Reading holder";
    /// Dark and white calibration (skipped when the last one is reused).
    pub const CALIBRATING: &str = "Calibrating";
    /// Image lines arriving; the fraction is the share of lines read.
    pub const SCANNING: &str = "Scanning";
    /// The scan finished.
    pub const DONE: &str = "Done";
    /// Loading FPGA bitstreams ([`Session::load_firmware`](super::Session::load_firmware)).
    pub const DOWNLOADING_FIRMWARE: &str = "Downloading firmware";
}

/// A Flextight that [`list_devices`] found. Nothing is held open.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct DeviceInfo {
    /// Pass to [`Session::open`]. Opaque: the transport's device id, or [`SIM_ID`].
    pub id: String,
    /// As the scanner reports it, e.g. "Imacon".
    pub vendor: String,
    /// As the scanner reports it, e.g. "Flextight 848".
    pub product: String,
    /// The model this driver recognized, e.g. "Flextight 848".
    pub model: String,
    pub is_sim: bool,
    /// The driver can scan with this model, on hardware (the 848) or so far in its simulator
    /// only; opening another fails with [`Error::Unsupported`].
    pub supported: bool,
    kind: Model,
}

impl DeviceInfo {
    fn new(c: &Candidate) -> DeviceInfo {
        // The name is INQUIRY vendor then product; the vendor field has no spaces.
        let (vendor, product) = c.name.split_once(' ').unwrap_or(("", &c.name));
        DeviceInfo {
            id: c.id.clone(),
            vendor: vendor.to_owned(),
            product: product.to_owned(),
            model: c.model.name().to_owned(),
            is_sim: c.simulated,
            supported: c.model.is_supported(),
            kind: c.model,
        }
    }

    /// What the model can do, without opening it. None for a model the driver cannot scan with.
    pub fn capabilities(&self) -> Option<Capabilities> {
        Capabilities::of(self.kind)
    }
}

/// Every Flextight connected, plus a simulator of each supported model when `include_sim`. Probing a SCSI device sends
/// only INQUIRY. Fails only when nothing was found and a source could not be searched (no
/// transport driver, say); a failure next to found scanners is logged.
pub fn list_devices(include_sim: bool) -> Result<Vec<DeviceInfo>> {
    Ok(find(include_sim)?.iter().map(DeviceInfo::new).collect())
}

fn find(include_sim: bool) -> Result<Vec<Candidate>> {
    // Listing needs only the simulator's name, not its environment.
    // The 848's comes first: it was the only one, and callers take the first.
    let sims: Vec<SimSource> = std::iter::once(Model::F848)
        .chain(Model::ALL.into_iter().filter(|m| *m != Model::F848))
        .filter(|m| include_sim && m.is_supported())
        .map(SimSource::of_model)
        .collect();
    let mut sources: Vec<&dyn ScannerSource> = vec![&ScsiSource];
    sources.extend(sims.iter().map(|s| s as &dyn ScannerSource));
    let found = discover(&sources);
    for e in &found.errors {
        log::warn!("{e}");
    }
    match (found.candidates.is_empty(), found.errors.into_iter().next()) {
        (true, Some(e)) => Err(e.error),
        _ => Ok(found.candidates),
    }
}

/// Film in the holder. It picks the default white level ([`Film::white_level`]); otherwise the
/// 848 scans every transmissive film the same way, and the film is passed through to
/// [`LinearScan::film`] for the host's conversion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Film {
    #[default]
    Negative,
    Positive,
    BwNegative,
    BwPositive,
}

impl Film {
    pub const ALL: [Film; 4] = [
        Film::Negative,
        Film::Positive,
        Film::BwNegative,
        Film::BwPositive,
    ];

    /// The white level a scan of this film uses unless [`ScanSpec::white_level`] says
    /// otherwise: [`NEGATIVE_WHITE_LEVEL`] for negatives, [`FLEXCOLOR_WHITE_LEVEL`] for
    /// positives.
    pub fn white_level(self) -> f32 {
        match self {
            Film::Negative | Film::BwNegative => NEGATIVE_WHITE_LEVEL,
            Film::Positive | Film::BwPositive => FLEXCOLOR_WHITE_LEVEL,
        }
    }
}

/// Full scale of the scanner's 14-bit samples, which a white level is a fraction of.
const FULL_SCALE: f32 = 16383.0;

/// FlexColor's white level: open light lands at 17406 on the 14-bit scale, about 106 % of full
/// scale, so the clearest parts of the film clip. Kept for positives, whose clear areas are
/// highlights FlexColor users expect to look as FlexColor scans them.
pub const FLEXCOLOR_WHITE_LEVEL: f32 = f848::WHITE_TARGET / FULL_SCALE;

/// The default white level for negatives: open light at 90 % of full scale. A negative's
/// clearest part is its film base (and the open light through perforations and frame gaps),
/// which a host measures to invert the film; at FlexColor's level anything clearer than
/// density about 0.03 clips, and a clipped base skews the inversion. 90 % keeps open light
/// itself, plus some lamp and calibration drift, below full scale for the cost of 0.15 stop of
/// range.
pub const NEGATIVE_WHITE_LEVEL: f32 = 0.9;

/// The driver's 14-bit white target ([`ScanRequest::white_target`]) for a white level, a
/// fraction of full scale. Fails with [`Error::InvalidRequest`] outside (0, 2].
pub fn white_target(level: f32) -> Result<f32> {
    if !(level.is_finite() && level > 0.0 && level <= 2.0) {
        return Err(Error::InvalidRequest(format!(
            "white level {level} is not between 0 and 2"
        )));
    }
    // FlexColor's level exactly, not through a float round trip.
    Ok(if level == FLEXCOLOR_WHITE_LEVEL {
        f848::WHITE_TARGET
    } else {
        level * FULL_SCALE
    })
}

/// A frame (a holder's aperture) the model can scan. Lengths in mm: width across the drum, the
/// scanner's x; height along it, its y.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FrameInfo {
    /// Pass as [`ScanSpec::frame`]. Matched ignoring case.
    pub name: String,
    /// "35 mm", "Medium format", "Large format", "Slides", "Reflective" or "Other".
    pub group: String,
    pub width_mm: f32,
    pub height_mm: f32,
    /// Scanned in reflected light (the reflective holder).
    pub reflective: bool,
    /// The resolutions a scan of this whole frame delivers without zoom, highest first: the native
    /// optical resolution, unless the frame is too long for the scanner at it. A requested dpi is served by the lowest of these that reaches it.
    pub dpis: Vec<f32>,
}

impl FrameInfo {
    fn new(model: Model, f: &Frame) -> Option<FrameInfo> {
        let cal = Calibration::for_model(model);
        let mut req = ScanRequest::whole_frame(*f);
        // Without those at which the whole frame has too many lines for the scanner.
        let dpis: Vec<f32> = resolutions(&req, &cal)
            .ok()?
            .into_iter()
            .filter(|&dpi| {
                req.dpi = Some(dpi);
                plan_scan(&req, &cal).is_ok()
            })
            .collect();
        if dpis.is_empty() {
            return None;
        }
        Some(FrameInfo {
            name: f.name.to_owned(),
            group: frames::format_group(f).to_owned(),
            width_mm: f.width_mode1 * 10.0,
            height_mm: f.height * 10.0,
            reflective: f.reflective,
            dpis,
        })
    }
}

/// What a model can do.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Capabilities {
    pub model: String,
    /// The standard frames, in the driver's order.
    pub frames: Vec<FrameInfo>,
    /// Largest transmissive scan area, width x height in mm (the "Transmission" frame).
    pub max_area_mm: (f32, f32),
    /// Highest resolution with [`ScanSpec::zoom`]: the optics zoom to a narrow window centered
    /// across the frame.
    pub max_zoom_dpi: f32,
    pub films: Vec<Film>,
    /// A quick low-resolution pass over the whole frame ([`ScanSpec::preview`]) is supported.
    pub prescan: bool,
}

impl Capabilities {
    /// What the scanner called `name` can do: the vendor and product it reports (e.g.
    /// "Imacon Flextight 848", as a scanner host announces it). None for a name that is no
    /// Flextight this driver can scan with.
    pub fn for_scanner(name: &str) -> Option<Capabilities> {
        Capabilities::of(Model::from_name(name)?)
    }

    fn of(model: Model) -> Option<Capabilities> {
        if !model.is_supported() {
            return None;
        }
        let frames: Vec<FrameInfo> = frames::for_model(model)
            .iter()
            .filter_map(|f| FrameInfo::new(model, f))
            .collect();
        let max_area_mm = frames
            .iter()
            .filter(|f| !f.reflective)
            .fold((0.0f32, 0.0f32), |(w, h), f| {
                (w.max(f.width_mm), h.max(f.height_mm))
            });
        // Without zoom, no scan is finer than the best frame's.
        let max_zoom_dpi = if model.zooms_to_crop() {
            model.max_dpi()
        } else {
            let dpis = frames.iter().flat_map(|f| &f.dpis);
            dpis.copied().fold(0.0, f32::max)
        };
        Some(Capabilities {
            model: model.name().to_owned(),
            frames,
            max_area_mm,
            max_zoom_dpi,
            films: Film::ALL.to_vec(),
            prescan: true,
        })
    }
}

/// Part of a frame to scan.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Window {
    #[default]
    Whole,
    /// In mm from the frame's top-left corner.
    Mm {
        left: f32,
        top: f32,
        width: f32,
        height: f32,
    },
    /// Fractions 0..1 of the frame's width and height, e.g. a crop drawn on a preview.
    Normalized {
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
    },
}

/// What to scan. `ScanSpec::default()` is the whole frame of the inserted holder at the native
/// resolution.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScanSpec {
    /// A [`FrameInfo::name`]; None reads the holder's code strip and scans its frame (which
    /// moves the drum and takes a few seconds; [`Session::detect_holder`] does it once).
    pub frame: Option<String>,
    pub window: Window,
    /// Wanted resolution; None is the frame's native one. The scan is delivered at the lowest
    /// of [`FrameInfo::dpis`] that reaches it (with `zoom`, the optics can go higher), and
    /// [`LinearScan::dpi`] says which. Never upsampled.
    pub dpi: Option<f32>,
    pub film: Film,
    /// Where open light (no film) lands after calibration, as a fraction of full scale
    /// (1.0 = the top 16-bit value). None uses [`Film::white_level`]: headroom for negatives,
    /// FlexColor's 106 % for positives. Values above 1.0 clip the clearest film.
    pub white_level: Option<f32>,
    /// Zoom the optics to the window instead of the whole frame width, for more than the
    /// native resolution. The window must sit near the middle of the frame's width.
    pub zoom: bool,
    /// A quick low-resolution pass over the whole frame (the window and dpi are ignored).
    pub preview: bool,
    /// Sweep the focus before scanning ([`crate::focus`]); ignored for previews. Unverified on
    /// hardware.
    pub autofocus: bool,
}

impl ScanSpec {
    /// The `window` of `frame` at `dpi`.
    pub fn new(frame: &str, window: Window, dpi: Option<f32>, film: Film) -> ScanSpec {
        ScanSpec {
            frame: Some(frame.to_owned()),
            window,
            dpi,
            film,
            ..ScanSpec::default()
        }
    }

    /// The frame of `model` to scan and the driver's request for it: the one way from a spec to a
    /// [`ScanRequest`], for a [`Session`] and for a scanner on another machine alike.
    /// `read_holder` reads the holder's code strip when [`ScanSpec::frame`] is None (what it
    /// found and the standard frame that names); it is not called otherwise.
    pub fn request(
        &self,
        model: Model,
        read_holder: impl FnOnce() -> Result<(Detection, Option<Frame>)>,
    ) -> Result<(Frame, ScanRequest)> {
        let frame = match &self.frame {
            Some(name) => frames::by_name(model, name).ok_or_else(|| {
                Error::InvalidRequest(format!("unknown frame {name:?}; see the capabilities"))
            })?,
            None => {
                let (detection, frame) = read_holder()?;
                inserted_frame(detection, frame)?
            }
        };
        Ok((frame, self.request_for(frame)?))
    }

    /// The driver's request for `frame`.
    fn request_for(&self, frame: Frame) -> Result<ScanRequest> {
        let mut req = ScanRequest::whole_frame(frame);
        req.dpi = self.dpi;
        req.zoom_to_crop = self.zoom;
        req.preview = self.preview;
        req.autofocus = self.autofocus && !self.preview;
        req.white_target = white_target(self.white_level.unwrap_or(self.film.white_level()))?;
        if !self.preview {
            let [left, top, width, height] = window_cm(self.window, &frame)?;
            (req.crop_left, req.crop_top, req.crop_width, req.crop_height) =
                (left, top, width, height);
        }
        Ok(req)
    }
}

/// The frame a holder read names, or why it names none to scan.
fn inserted_frame(detection: Detection, frame: Option<Frame>) -> Result<Frame> {
    frame.ok_or_else(|| {
        Error::InvalidRequest(match detection {
            Detection::Empty => "no holder in the scanner".into(),
            Detection::Unreadable => {
                "the holder's code strip could not be read; name the frame".into()
            }
            Detection::Code(c) => {
                format!("holder code {c:04X} is not a standard holder; name the frame")
            }
        })
    })
}

/// The window in cm from the frame's corner, checked against the frame.
fn window_cm(w: Window, frame: &Frame) -> Result<[f32; 4]> {
    let (fw, fh) = (frame.width_mode1, frame.height);
    let cm = match w {
        Window::Whole => [0.0, 0.0, fw, fh],
        Window::Mm {
            left,
            top,
            width,
            height,
        } => [left / 10.0, top / 10.0, width / 10.0, height / 10.0],
        Window::Normalized {
            left,
            top,
            right,
            bottom,
        } => [
            left * fw,
            top * fh,
            (right - left) * fw,
            (bottom - top) * fh,
        ],
    };
    // A hundredth of a mm of slack for rounding in the caller's conversions.
    const SLACK: f32 = 0.001;
    let [l, t, wd, ht] = cm;
    let inside = cm.iter().all(|v| v.is_finite())
        && l >= -SLACK
        && t >= -SLACK
        && wd > 0.0
        && ht > 0.0
        && l + wd <= fw + SLACK
        && t + ht <= fh + SLACK;
    if !inside {
        return Err(Error::InvalidRequest(format!(
            "window {:.2}, {:.2} mm, {:.2} x {:.2} mm is not inside the {:.2} x {:.2} mm frame {}",
            l * 10.0,
            t * 10.0,
            wd * 10.0,
            ht * 10.0,
            fw * 10.0,
            fh * 10.0,
            frame.name
        )));
    }
    Ok([l.max(0.0), t.max(0.0), wd.min(fw), ht.min(fh)])
}

/// A finished scan.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct LinearScan {
    pub width: u32,
    pub height: u32,
    /// Resolution delivered, which can differ from the one asked for (see [`ScanSpec::dpi`]).
    pub dpi: f32,
    /// `height` rows of `width` pixels, interleaved R, G, B, linear in the light through the
    /// film. The scanner's 14-bit values shifted to 16 bits (`<< 2`, as FlexColor hands them to
    /// color management), so 0..=65532; open light lands at [`LinearScan::white_level`] of
    /// that and clips above it. Device RGB: no profile applied.
    pub data: Vec<u16>,
    pub model: String,
    pub film: Film,
    /// The frame scanned.
    pub frame: String,
    /// Where open light landed, as a fraction of full scale ([`ScanSpec::white_level`]); the
    /// 14-bit target itself is `info.white_target`.
    pub white_level: f32,
    /// Everything the driver recorded: plan, exposure, calibration reuse, serial, firmware.
    pub info: ScanInfo,
}

impl LinearScan {
    /// A scan from what the driver delivered: `width` pixels per row of interleaved 14-bit RGB
    /// (as [`Scanner::acquire`](crate::scanner::Scanner::acquire) gives it, here or on a scanner
    /// host), of `frame`, on `model`. The one place a driver scan becomes a [`LinearScan`].
    pub fn from_driver(
        width: u32,
        data: Vec<u16>,
        model: String,
        film: Film,
        frame: &Frame,
        info: ScanInfo,
    ) -> LinearScan {
        let mut data = data;
        data.iter_mut().for_each(|v| *v <<= 2);
        LinearScan {
            width,
            height: (data.len() / (width as usize * 3).max(1)) as u32,
            dpi: info.plan.dpi,
            data,
            model,
            film,
            frame: frame.name.to_owned(),
            white_level: info.white_target / FULL_SCALE,
            info,
        }
    }
}

/// The rows a scan read before it failed ([`ScanError::partial`]), with the rows it planned.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct PartialScan {
    /// The rows received: its `height` is their count, `info` the scan's as planned.
    pub scan: LinearScan,
    /// The rows the whole scan would have had (`info.plan.lines`).
    pub planned_rows: u32,
}

impl PartialScan {
    /// The rows a failed scan delivered, as [`LinearScan::from_driver`] takes them; `info` is
    /// the scan's as planned, so its `plan.lines` is the full height.
    pub fn from_driver(
        width: u32,
        data: Vec<u16>,
        model: String,
        film: Film,
        frame: &Frame,
        info: ScanInfo,
    ) -> PartialScan {
        let planned_rows = info.plan.lines;
        PartialScan {
            scan: LinearScan::from_driver(width, data, model, film, frame, info),
            planned_rows,
        }
    }
}

/// Why a scan failed, and the rows it read before that: [`Session::scan`]'s with the driver's
/// [`Error`], a remote session's with its own error type. The rows come back with any failure
/// once some had arrived, a cancel included; what to do with them is the caller's choice. `?`
/// turns it into an [`Error`], dropping the rows.
#[derive(Debug)]
pub struct ScanError<E = Error> {
    pub error: E,
    /// None when the scan failed before its first row. Boxed: it is rarely there.
    pub partial: Option<Box<PartialScan>>,
}

impl<E> ScanError<E> {
    /// A failure with no rows to hand back.
    pub fn new(error: impl Into<E>) -> ScanError<E> {
        ScanError {
            error: error.into(),
            partial: None,
        }
    }

    /// The same failure, rows included, with its error converted by `f`.
    pub fn map<F>(self, f: impl FnOnce(E) -> F) -> ScanError<F> {
        ScanError {
            error: f(self.error),
            partial: self.partial,
        }
    }
}

impl<E: std::fmt::Display> std::fmt::Display for ScanError<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.error.fmt(f)
    }
}

impl<E: std::error::Error> std::error::Error for ScanError<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.error.source()
    }
}

impl From<ScanError> for Error {
    fn from(e: ScanError) -> Error {
        e.error
    }
}

/// What reading the holder's code strip found.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct HolderDetection {
    pub detection: Detection,
    /// The standard frame the code names; None for an empty drum, an unreadable strip or a code
    /// this driver does not know (a custom holder, say).
    pub frame: Option<FrameInfo>,
}

impl HolderDetection {
    /// What a read found, and the standard frame its code names (holders::resolve).
    pub fn new(model: Model, detection: Detection, frame: Option<&Frame>) -> HolderDetection {
        HolderDetection {
            detection,
            frame: frame.and_then(|f| FrameInfo::new(model, f)),
        }
    }
}

/// An open connection to one scanner, kept for as many scans as the host wants. Calibration is
/// reused between scans as FlexColor does. Dropping it closes the connection.
pub struct Session {
    scanner: Scanner,
    device: DeviceInfo,
}

impl Session {
    /// Connects to the scanner [`list_devices`] reported as `id`. Fails with
    /// [`Error::Disconnected`] when no scanner has that id now. [`SIM_ID`] opens the simulator
    /// as [`SimConfig::from_env`] sets it up, instant unless `FLEXDRUM_SIM_SPEED` says otherwise
    /// and without a scan file loader (`FLEXDRUM_SIM_IMAGE` gets a warning and the test chart;
    /// [`Session::open_sim`] takes a config built with one).
    pub fn open(id: &str) -> Result<Session> {
        if let Some(model) = SimSource::model_of_id(id) {
            return Session::open_sim(SimConfig {
                model,
                ..SimConfig::from_env(SimSpeed::INSTANT, None)
            });
        }
        let found = find(false)?;
        let c = found.iter().find(|c| c.id == id).ok_or_else(|| {
            Error::Disconnected(format!("no Flextight with id {id:?} is connected"))
        })?;
        Session::from_candidate(c)
    }

    /// [`Session::open`], with every command the session sends recorded into `dir` (see
    /// [`crate::discovery::open_recorded`]); `note` heads the trace.
    pub fn open_recorded(id: &str, dir: &std::path::Path, note: &str) -> Result<Session> {
        let found = find(false)?;
        let c = found.iter().find(|c| c.id == id).ok_or_else(|| {
            Error::Disconnected(format!("no Flextight with id {id:?} is connected"))
        })?;
        Ok(Session {
            scanner: crate::discovery::open_recorded(id, dir, note)?,
            device: DeviceInfo::new(c),
        })
    }

    /// Connects to a simulated scanner set up as `config` (model, holder, image, speed, faults). The
    /// simulator is unstable API, like the config.
    pub fn open_sim(config: SimConfig) -> Result<Session> {
        Session::from_candidate(&SimSource::new(config).candidate())
    }

    /// Connects to a scanner a [`crate::discovery::ScannerSource`] found (a recorded session's
    /// [`crate::discovery::ReplaySource`], say).
    pub fn from_candidate(c: &Candidate) -> Result<Session> {
        Ok(Session {
            scanner: c.open()?,
            device: DeviceInfo::new(c),
        })
    }

    pub fn device(&self) -> &DeviceInfo {
        &self.device
    }

    /// The serial number, or "" when the scanner would not report one.
    pub fn serial(&self) -> &str {
        self.scanner.identity().1
    }

    /// The scanner's firmware revision, e.g. "R185".
    pub fn firmware_revision(&self) -> String {
        self.scanner.inquiry.revision()
    }

    /// What the scanner can do. A session only opens supported models, so this always has an
    /// answer.
    pub fn capabilities(&self) -> Capabilities {
        Capabilities::of(self.scanner.model).expect("sessions open supported models only")
    }

    /// The scanner was just turned on and cannot scan until [`Session::load_microcode`]. Only a
    /// Photo, Precision or Progression, which keep no firmware when they are off.
    pub fn needs_microcode(&self) -> bool {
        self.scanner.needs_code()
    }

    /// Sends such a scanner its firmware file from FlexColor (`microcod.dtp`, `MICROCOD.3XX` or
    /// `Microcod.a3`, which this project cannot ship) into its memory, and starts it. Does
    /// nothing when the firmware runs already.
    pub fn load_microcode(&mut self, code: &[u8], obs: &mut dyn Observer) -> Result<()> {
        self.scanner.load_code(code, obs)?;
        // Until now only the family was known.
        self.device.product = self.scanner.inquiry.product();
        self.device.kind = self.scanner.model;
        self.device.model = self.scanner.model.name().to_owned();
        Ok(())
    }

    /// Compares the scanner's FPGAs and OS code against the firmware files in `dir` (FlexColor's
    /// `OSCode.BIN`, `P3Main.bit`, `P3CCD.bit`, or the 949's and X5's own FPGA files, which this project cannot ship). When
    /// [`FirmwareState::up_to_date`] is false, call [`Session::load_firmware`] before scanning.
    pub fn firmware_state(&mut self, dir: &Path) -> Result<FirmwareState> {
        let set = FirmwareSet::load(dir, Kit::of(self.scanner.model))?;
        self.scanner.firmware_state(&set)
    }

    /// Loads the FPGA bitstreams from `dir` when the scanner's are older, as FlexColor does on
    /// connecting, and returns the state after. A newer OS code ([`FirmwareState::os_needed`])
    /// is not downloaded here: that reboots the scanner (`flexctl` does it).
    pub fn load_firmware(&mut self, dir: &Path, obs: &mut dyn Observer) -> Result<FirmwareState> {
        let set = FirmwareSet::load(dir, Kit::of(self.scanner.model))?;
        self.scanner.update_fpgas(&set, obs)?;
        self.scanner.firmware_state(&set)
    }

    /// Reads the code strip of the holder in the scanner. Moves the drum; takes a few seconds.
    pub fn detect_holder(&mut self, obs: &mut dyn Observer) -> Result<HolderDetection> {
        let (detection, frame) = self.read_holder(obs)?;
        Ok(HolderDetection::new(
            self.scanner.model,
            detection,
            frame.as_ref(),
        ))
    }

    /// The holder's code and the standard frame it names.
    fn read_holder(&mut self, obs: &mut dyn Observer) -> Result<(Detection, Option<Frame>)> {
        obs.progress(0.0, phase::READING_HOLDER);
        let detection = self.scanner.detect_holder(obs)?;
        let frame = holders::resolve_for(self.scanner.model, &detection, &[]);
        Ok((detection, frame))
    }

    /// Scans `spec`, reporting [`phase`]s to `obs` and stopping with [`Error::Canceled`] when
    /// [`Observer::canceled`] turns true. The scanner is stopped and the session stays usable
    /// after a cancel or a failure that is not [`Error::connection_lost`]. A scan that fails
    /// after rows arrived hands them back in [`ScanError::partial`].
    pub fn scan(
        &mut self,
        spec: &ScanSpec,
        obs: &mut dyn Observer,
    ) -> std::result::Result<LinearScan, ScanError> {
        let (frame, req) = spec
            .request(self.scanner.model, || self.read_holder(obs))
            .map_err(<ScanError>::new)?;
        let obs = RefCell::new(obs);
        let mut shared = Shared(&obs);
        let mut reported = None;
        let acquired = self
            .scanner
            .acquire_streaming(&req, &mut shared, |index, total, _| {
                // At most once per percent: a host's callback may be slow.
                let pct = (u64::from(index + 1) * 100 / u64::from(total.max(1))) as u32;
                if reported != Some(pct) {
                    reported = Some(pct);
                    let fraction = (index + 1) as f32 / total.max(1) as f32;
                    obs.borrow_mut().progress(fraction, phase::SCANNING);
                }
            })
            .map_err(|f| ScanError {
                error: f.error,
                partial: f.partial.map(|a| {
                    Box::new(PartialScan::from_driver(
                        a.width,
                        a.data,
                        self.device.model.clone(),
                        spec.film,
                        &frame,
                        a.info,
                    ))
                }),
            })?;
        Ok(LinearScan::from_driver(
            acquired.width,
            acquired.data,
            self.device.model.clone(),
            spec.film,
            &frame,
            acquired.info,
        ))
    }

    /// The driver's own connection, for what this module does not offer. Internal API: it may
    /// change in any release.
    pub fn scanner(&mut self) -> &mut Scanner {
        &mut self.scanner
    }
}

/// Lends one observer to both the driver and the row callback of a scan.
struct Shared<'a, 'o>(&'a RefCell<&'o mut dyn Observer>);

impl Observer for Shared<'_, '_> {
    fn progress(&mut self, fraction: f32, message: &str) {
        self.0.borrow_mut().progress(fraction, message);
    }

    fn canceled(&self) -> bool {
        self.0.borrow().canceled()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(name: &str) -> Frame {
        frames::by_name(Model::F848, name).unwrap()
    }

    #[test]
    fn a_frame_too_long_at_native_offers_the_coarser_resolutions() {
        for model in [Model::F646, Model::X1] {
            let caps = Capabilities::of(model).unwrap();
            let f = frames::by_name(model, "24x36x6").unwrap();
            let native = plan_scan(&ScanRequest::whole_frame(f), &Calibration::for_model(model));
            assert!(native.is_err(), "{model:?}");
            let long = caps.frames.iter().find(|i| i.name == "24x36x6").unwrap();
            assert!((3000.0..3300.0).contains(&long.dpis[0]), "{:?}", long.dpis);
        }
    }

    #[test]
    fn windows_convert_to_cm_and_must_fit_the_frame() {
        let f = frame("60x60");
        let mm = Window::Mm {
            left: 5.0,
            top: 10.0,
            width: 20.0,
            height: 30.0,
        };
        assert_eq!(window_cm(mm, &f).unwrap(), [0.5, 1.0, 2.0, 3.0]);
        let n = Window::Normalized {
            left: 0.0,
            top: 0.5,
            right: 0.5,
            bottom: 1.0,
        };
        let [l, t, w, h] = window_cm(n, &f).unwrap();
        assert_eq!([l, w], [0.0, f.width_mode1 / 2.0]);
        assert!((t - f.height / 2.0).abs() < 1e-6 && (h - f.height / 2.0).abs() < 1e-6);
        assert_eq!(
            window_cm(Window::Whole, &f).unwrap(),
            [0.0, 0.0, f.width_mode1, f.height]
        );
        for bad in [
            Window::Mm {
                left: 50.0,
                top: 0.0,
                width: 20.0,
                height: 10.0,
            },
            Window::Normalized {
                left: 0.6,
                top: 0.0,
                right: 0.4,
                bottom: 1.0,
            },
            Window::Mm {
                left: f32::NAN,
                top: 0.0,
                width: 1.0,
                height: 1.0,
            },
        ] {
            assert!(matches!(window_cm(bad, &f), Err(Error::InvalidRequest(_))));
        }
    }

    #[test]
    fn frame_dpis_are_the_plans_takes() {
        let caps = Capabilities::of(Model::F848).unwrap();
        let six = caps.frames.iter().find(|f| f.name == "60x60").unwrap();
        assert_eq!(six.dpis.len(), 4);
        assert_eq!(six.dpis[0], 3200.0);
        assert!(six.dpis.windows(2).all(|w| w[0] > w[1]));
        let (w, h) = caps.max_area_mm;
        assert!((w - 211.45).abs() < 0.01 && h == 250.0, "{w} x {h}");
        assert!(Capabilities::of(Model::RF).is_none());
        // A 949 has fewer takes for a frame as wide as 4x5 (2040 dpi).
        let caps = Capabilities::of(Model::F949).unwrap();
        let wide = caps.frames.iter().find(|f| f.name == "4\"x5\"").unwrap();
        assert_eq!(wide.dpis, [2040.0, 1020.0]);
    }

    #[test]
    fn a_scanner_name_gives_its_models_capabilities() {
        let caps = Capabilities::for_scanner("Imacon Flextight 848").unwrap();
        assert_eq!(caps, Capabilities::of(Model::F848).unwrap());
        let x5 = Capabilities::for_scanner("Imacon Flextight X5").unwrap();
        assert_eq!(
            (x5.model.as_str(), x5.max_zoom_dpi),
            ("Flextight X5", 8000.0)
        );
        assert!(Capabilities::for_scanner("Imacon Flextight RF").is_none());
        assert!(Capabilities::for_scanner("Epson V850").is_none());
    }

    #[test]
    fn a_spec_without_a_frame_reads_the_holder_for_one() {
        let spec = ScanSpec::default();
        let (frame, req) = spec
            .request(Model::F848, || {
                Ok((Detection::Code(0), Some(frame("60x60"))))
            })
            .unwrap();
        assert_eq!((frame.name, req.frame.name), ("60x60", "60x60"));
        let empty = spec
            .request(Model::F848, || Ok((Detection::Empty, None)))
            .unwrap_err();
        assert!(matches!(empty, Error::InvalidRequest(m) if m.contains("no holder")));
        let named = ScanSpec::new("60x60", Window::Whole, None, Film::Positive);
        let (_, req) = named
            .request(Model::F848, || panic!("a named frame needs no holder read"))
            .unwrap();
        assert_eq!(req.white_target, f848::WHITE_TARGET);
    }

    #[test]
    fn errors_are_classified_for_hosts() {
        use flextight_transport::TransportError;
        let busy = Error::Transport(TransportError::Busy);
        assert!(busy.is_retryable() && !busy.connection_lost());
        // White calibration over exposed: scan again.
        assert!(Error::Scanner { code: 0x0900 }.is_retryable());
        // FPGA hardware error: power cycle, not a retry.
        let fpga = Error::Scanner { code: 0x0400 };
        assert!(!fpga.is_retryable() && fpga.connection_lost());
        // Switch error: check the holder first.
        assert!(!Error::Scanner { code: 0x0931 }.is_retryable());
        // Stopped at the scanner: canceled, not retried.
        let button = Error::Scanner { code: 0x09F0 };
        assert!(button.is_canceled() && !button.is_retryable());
        assert!(Error::Canceled.is_canceled() && !Error::Canceled.is_retryable());
        let gone = Error::Disconnected("unplugged".into());
        assert!(gone.connection_lost() && gone.is_disconnect() && !gone.is_retryable());
        let stalled = Error::NotResponding("timed out".into());
        assert!(stalled.connection_lost() && !stalled.is_retryable());
        assert!(!Error::InvalidRequest("x".into()).is_retryable());
    }
}
