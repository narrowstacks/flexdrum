//! A connected scanner: discovery checks, firmware, calibration data and the scan sequence
//! (docs/re/scanner-lifecycle.md §2, docs/re/scan-flow.md §1).
//!
//! UNVERIFIED ON HARDWARE but for the 848. Every step follows FlexColor 4.8.13's protocol-2 path,
//! with what the models do differently in [`crate::traits`]; the older scanners branch off to
//! `protocol1`. Nothing in this
//! module writes scanner flash or mode pages; firmware downloads only happen when called explicitly.

use std::time::Duration;

use flextight_transport::{DataPhase, ScsiDevice, TransportError};
use log::{debug, info, warn};

use crate::calib_cache::{
    BlackOffsetTimer, CalCache, CalData, CalKey, CalPolicy, Clock, SystemClock,
};
use crate::calibration::{self, DarkRange, DarkVerdict, Gains, HolderLight, HolderVerdict};
use crate::cdb::{self, Cdb, Dir, Window};
use crate::firmware::{self, FirmwareSet, Kit, Target};
use crate::focus::{self, FocusUse};
use crate::frames::Frame;
use crate::holders::{Detection, decode_strip, open_light};
use crate::lines::{LineAssembler, LineResizer, decode_samples, mirror_pixels, window_bad_columns};
use crate::model::{Inquiry, Model, Protocol, f848};
use crate::optics::{self, Calibration};
use crate::pages::{self, Select};
use crate::retry::{self, RetryPolicy};
use crate::usage::{self, ServiceRecord, Usage, UsageLog};
use crate::{Error, Result};

/// Log target of the SCSI command trace: one line per command with its reply's length.
pub const SCSI_TARGET: &str = "flextight::scsi";

pub(crate) const TIMEOUT: Duration = Duration::from_secs(10);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the scanner may stay busy after STOP before the scan counts as failed.
pub(crate) const STOP_WAIT: Duration = Duration::from_secs(30);
/// How long the scanner may stay busy after a scan mode change: a cold lamp warming up.
pub(crate) const LAMP_WARM_UP: Duration = Duration::from_secs(90);

/// Progress and cancellation hooks for long operations.
pub trait Observer {
    fn progress(&mut self, _fraction: f32, _message: &str) {}
    /// The image read is about to begin, with what the finished scan's info will say. A caller
    /// that streams the scan elsewhere can keep it, so the rows that arrive can still be
    /// described if the scan never finishes.
    fn started(&mut self, _info: &ScanInfo) {}
    fn canceled(&self) -> bool {
        false
    }
}

impl Observer for () {}

/// What the scanner needs before it can scan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirmwareState {
    pub scanner_os: Option<u16>,
    pub file_os: Option<u16>,
    pub scanner_main_fpga: u8,
    pub scanner_ccd_fpga: u8,
    pub main_fpga_needed: bool,
    pub ccd_fpga_needed: bool,
    pub os_needed: bool,
}

impl FirmwareState {
    pub fn up_to_date(&self) -> bool {
        !(self.main_fpga_needed || self.ccd_fpga_needed || self.os_needed)
    }
}

/// What to scan. Lengths in cm, relative to the frame's top-left corner.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ScanRequest {
    pub frame: Frame,
    pub crop_left: f32,
    pub crop_top: f32,
    pub crop_width: f32,
    pub crop_height: f32,
    /// Requested output dpi. `None` = the native optical resolution at take 1.
    pub dpi: Option<f32>,
    /// Zoom the optics to the crop instead of the whole frame width (needs a crop near the
    /// optical center). FlexColor only does this in "true resolution" mode.
    pub zoom_to_crop: bool,
    /// Low-resolution preview over the whole frame (the coarsest take, 4 where the model can use
    /// it; no autofocus).
    pub preview: bool,
    /// Value open film base maps to on the 0..16383 scale. FlexColor: 17406 (clips
    /// highlights), which a scanner with a flatbed scans as 16383 ([`Model::white_target`]).
    pub white_target: f32,
    /// Sweep the focus before a final transmissive scan ([`crate::focus`]). Unverified on
    /// hardware, so off unless asked for.
    pub autofocus: bool,
    /// The film line the focus sweep reads, in cm from the frame's top like `crop_top`: one
    /// with detail, chosen from the preview. None, or a line outside the crop, reads the crop's
    /// middle line, as FlexColor does. Left out of the wire when None, so requests without it
    /// encode as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_line_cm: Option<f32>,
    /// The optical field's width in cm, instead of the frame's (or the crop's when zooming): a
    /// Detail view scans a small part of a crop with the optics of the crop's own scan, so it
    /// shows that scan's dpi and focus. Left out of the wire when None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field_cm: Option<f32>,
}

impl ScanRequest {
    pub fn whole_frame(frame: Frame) -> ScanRequest {
        ScanRequest {
            crop_left: 0.0,
            crop_top: 0.0,
            crop_width: frame.width_mode1,
            crop_height: frame.height,
            frame,
            dpi: None,
            zoom_to_crop: false,
            preview: false,
            white_target: f848::WHITE_TARGET,
            autofocus: false,
            focus_line_cm: None,
            field_cm: None,
        }
    }

    /// A small area of this scan, `(left, top, width, height)` in cm on the frame, scanned with
    /// the same optics, dpi and focus choice: what the Detail view scans. No focus line is
    /// carried over: the sweep, if on, reads the area's own middle line.
    pub fn detail(&self, area: (f32, f32, f32, f32), cal: &Calibration) -> Result<ScanRequest> {
        let plan = plan_scan(self, cal)?;
        let mut req = self.clone();
        (req.crop_left, req.crop_top, req.crop_width, req.crop_height) = area;
        req.field_cm = Some(plan.field_width_cm);
        req.dpi = Some(plan.dpi);
        req.preview = false;
        req.focus_line_cm = None;
        Ok(req)
    }
}

/// Geometry of a planned scan.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ScanPlan {
    pub field_width_cm: f32,
    pub take_one_dpi: f32,
    pub take: u8,
    /// True optical resolution of the delivered pixels.
    pub dpi: f32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub lines: u32,
    pub ccd_pos: u32,
    pub optic_pos: u32,
    pub drum_pos: u32,
}

impl ScanPlan {
    /// The first CCD pixel of the scan, at its take: `x`, or on a mirrored model counted from
    /// the film's right edge (`GetXOffset` 0x38e37a).
    pub(crate) fn sensor_x(&self, model: Model) -> u32 {
        if model.mirrored() {
            (model.ccd().pixels / u32::from(self.take)).saturating_sub(self.x + self.width)
        } else {
            self.x
        }
    }
}

/// Result of a scan: pixel geometry, the data needed to reproduce the correction, and where the
/// pixels came from.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ScanInfo {
    pub plan: ScanPlan,
    pub integration_time: u32,
    pub shutter: u8,
    /// The frame that was scanned.
    pub frame: Frame,
    /// What open film base mapped to on the 0..16383 scale (the request's, not a constant).
    pub white_target: f32,
    /// Vendor and product, e.g. "Hasselblad Flextight 848".
    pub scanner: String,
    pub serial: String,
    /// Scanner firmware revision from the inquiry, e.g. "R185".
    pub firmware: String,
    /// Crop that was requested, in cm from the frame's top-left corner.
    pub crop_cm: CropCm,
    /// Whether dark/white came from the cache, and how old they were.
    pub calibration: CalibrationUse,
    /// Wall-clock time the scan started, seconds since the Unix epoch.
    pub scan_time: i64,
    /// What autofocus did. `plan` keeps the carriage positions before its correction.
    #[serde(default)]
    pub focus: FocusUse,
    /// What the driver noticed and scanned past, for the user: a dark calibration out of range,
    /// a dim holder read that forced a fresh calibration.
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CropCm {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

/// Which dark/white calibration a scan used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CalibrationUse {
    pub reused: bool,
    /// Time since the calibration was measured (zero when measured for this scan).
    pub age: Duration,
    /// When it was measured, seconds since the Unix epoch.
    pub taken: i64,
}

/// A finished scan held in memory: `width` pixels per row, interleaved 14-bit linear RGB.
#[derive(Clone, Debug)]
pub struct Acquired {
    pub width: u32,
    pub data: Vec<u16>,
    pub info: ScanInfo,
}

impl Acquired {
    pub fn height(&self) -> usize {
        self.data.len() / (self.width as usize * 3)
    }
}

/// A scan that failed: why, and the rows it delivered before that (`partial`, its `info` the
/// scan's as planned, so `info.plan.lines` is the full height). None when it failed before the
/// first row.
#[derive(Debug)]
pub struct ScanFailure {
    pub error: Error,
    pub partial: Option<Box<Acquired>>,
}

/// One read of a holder's code strip: the green samples after the dark reference pixels, the
/// open light level used to decode them, and what they decoded to.
#[derive(Clone, Debug, PartialEq)]
pub struct HolderRead {
    pub green: Vec<u16>,
    pub white: u16,
    pub detection: Detection,
}

pub struct Scanner {
    dev: Box<dyn ScsiDevice>,
    pub inquiry: Inquiry,
    pub model: Model,
    calibration: Option<Calibration>,
    /// Defective CCD columns per channel from the CCD page ([`pages::CcdPage::bad_columns`]),
    /// repaired in every scan. Boxed: `Scanner` sits in enums beside smaller variants.
    bad_columns: Box<[Vec<u16>; 3]>,
    /// Dark/white reuse policy. Defaults to FlexColor's behavior (reuse).
    pub cal_policy: CalPolicy,
    cal_cache: CalCache,
    black_offset: BlackOffsetTimer,
    clock: Box<dyn Clock>,
    scanner_name: String,
    pub(crate) serial: String,
    /// The Mainboard page's buffer-lines counter did not behave as lines scanned since SCAN, so
    /// image READs no longer wait on it (for the rest of this connection).
    pub(crate) line_counter_ignored: bool,
    /// Open-light level of the last holder read that was not suspect, what the next one is
    /// judged against ([`calibration::HolderLight`]).
    holder_light: HolderLight,
    /// Warnings for the next scan's [`ScanInfo::warnings`], from a holder read before it.
    pending_warnings: Vec<String>,
}

/// READ's "line not ready" answer: a payload starting FF FF FF FF (`CheckCustomBusy`).
pub(crate) fn line_not_ready(d: &[u8]) -> bool {
    d.starts_with(&[0xFF; 4])
}

impl Scanner {
    /// Identifies the device. A model the driver cannot scan with yet is refused. A protocol 1
    /// scanner may need its firmware first: [`Scanner::needs_code`].
    pub fn open(mut dev: Box<dyn ScsiDevice>) -> Result<Scanner> {
        let c = cdb::inquiry();
        let mut buf = vec![0u8; 0x60];
        dev.execute(&c.bytes, DataPhase::In(&mut buf), TIMEOUT)?;
        let inquiry = Inquiry { raw: buf };
        let model = recognize(&inquiry)?;
        info!("connected {} firmware {}", model.name(), inquiry.revision());
        let scanner_name = reported_name(&inquiry);
        let mut s = Scanner {
            dev,
            inquiry,
            model,
            calibration: None,
            bad_columns: Default::default(),
            cal_policy: CalPolicy::default(),
            cal_cache: CalCache::default(),
            black_offset: BlackOffsetTimer::default(),
            clock: Box::new(SystemClock::new()),
            scanner_name,
            serial: String::new(),
            line_counter_ignored: false,
            holder_light: HolderLight::default(),
            pending_warnings: Vec::new(),
        };
        // The serial is optional metadata: a scanner that will not report it still scans.
        match model.protocol() {
            Protocol::Two => s.serial = s.conf().map(|c| c.scanner_id).unwrap_or_default(),
            // It comes with the calibration, once the firmware runs.
            Protocol::One if s.needs_code() => {}
            Protocol::One => {
                if let Err(e) = s.load_calibration() {
                    warn!("could not read the scanner's flash: {e}");
                }
            }
        }
        Ok(s)
    }

    /// Takes a new INQUIRY as what the scanner is now: its firmware has just started.
    pub(crate) fn identify(&mut self, inquiry: Inquiry) -> Result<()> {
        self.model = recognize(&inquiry)?;
        self.scanner_name = reported_name(&inquiry);
        self.inquiry = inquiry;
        Ok(())
    }

    /// Replaces the time source for the black-offset timer and calibration idle limit (tests).
    pub fn set_clock(&mut self, clock: Box<dyn Clock>) {
        self.clock = clock;
    }

    /// Scanner name and serial, read once when the connection was opened. The serial is empty
    /// when the scanner would not report one.
    pub fn identity(&self) -> (&str, &str) {
        (&self.scanner_name, &self.serial)
    }

    /// Scans into memory. The one place that turns streamed lines into a finished image, so every
    /// caller (CLI, preview, batch) gets the same metadata.
    pub fn acquire(&mut self, req: &ScanRequest, obs: &mut dyn Observer) -> Result<Acquired> {
        self.acquire_streaming(req, obs, |_, _, _| {})
            .map_err(|f| f.error)
    }

    /// [`Scanner::acquire`] that also hands each finished row (`width` pixels, interleaved RGB)
    /// to `on_row` with its index and the scan's row count as it arrives, for showing a scan
    /// while it runs. A scan that fails once rows have arrived keeps them in
    /// [`ScanFailure::partial`].
    pub fn acquire_streaming(
        &mut self,
        req: &ScanRequest,
        obs: &mut dyn Observer,
        mut on_row: impl FnMut(u32, u32, &[u16]),
    ) -> std::result::Result<Acquired, ScanFailure> {
        let fail = |error| ScanFailure {
            error,
            partial: None,
        };
        if self.calibration.is_none() {
            self.load_calibration().map_err(fail)?;
        }
        let plan = self.plan(req).map_err(fail)?;
        let (width, total) = (plan.width, plan.lines);
        let row = width as usize * 3;
        let mut data = scan_buffer(width, total).map_err(fail)?;
        let mut index = 0u32;
        let mut started = None;
        let result = self.scan_reporting(req, obs, &mut started, |line| {
            // Lines may carry padding past the delivered width.
            data.extend_from_slice(&line[..row]);
            on_row(index, total, &line[..row]);
            index += 1;
            Ok(())
        });
        match result {
            Ok(info) => Ok(Acquired { width, data, info }),
            Err(error) => Err(ScanFailure {
                error,
                partial: started.filter(|_| index > 0).map(|info| {
                    // The rows read, without the rest of the reservation.
                    data.shrink_to_fit();
                    Box::new(Acquired { width, data, info })
                }),
            }),
        }
    }

    pub(crate) fn exec(
        &mut self,
        c: &Cdb,
        out: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<Vec<u8>> {
        crate::protocol1::check_command(self.model, c, out)?;
        let r = self.exec_untraced(c, out, timeout);
        // The app's SCSI command trace (Settings > Developer). Short replies (status, small mode
        // pages) are shown; never image lines, what is sent (calibration, firmware) or the longer
        // pages, which hold the serial number.
        if log::log_enabled!(target: SCSI_TARGET, log::Level::Debug) {
            match &r {
                Ok(d) if c.bytes[0] != 0x28 && !d.is_empty() && d.len() <= 16 => {
                    debug!(target: SCSI_TARGET, "cdb {:02x?} -> {} bytes {:02x?}", c.bytes, d.len(), d)
                }
                Ok(d) => debug!(target: SCSI_TARGET, "cdb {:02x?} -> {} bytes", c.bytes, d.len()),
                Err(e) => debug!(target: SCSI_TARGET, "cdb {:02x?} -> {e}", c.bytes),
            }
        }
        r
    }

    fn exec_untraced(&mut self, c: &Cdb, out: Option<&[u8]>, timeout: Duration) -> Result<Vec<u8>> {
        let r = match c.dir {
            Dir::None => self
                .dev
                .execute(&c.bytes, DataPhase::None, timeout)
                .map(|_| Vec::new()),
            Dir::In(n) => {
                let mut buf = vec![0u8; n];
                self.dev
                    .execute(&c.bytes, DataPhase::In(&mut buf), timeout)
                    .map(|got| {
                        buf.truncate(got.min(n));
                        buf
                    })
            }
            Dir::Out(n) => {
                let zeros;
                let data = match out {
                    Some(d) => d,
                    None => {
                        zeros = vec![0u8; n];
                        &zeros
                    }
                };
                self.dev
                    .execute(&c.bytes, DataPhase::Out(data), timeout)
                    .map(|_| Vec::new())
            }
        };
        r.map_err(|e| match e {
            TransportError::CheckCondition(s) => Error::Scanner {
                code: s.flexcolor_code(),
            },
            e => e.into(),
        })
    }

    /// Runs `f` with the scanner's clock lent out, so a retry loop can sleep on it while `f`
    /// sends commands.
    pub(crate) fn with_clock<T>(&mut self, f: impl FnOnce(&mut Scanner, &dyn Clock) -> T) -> T {
        let clock = std::mem::replace(&mut self.clock, Box::new(SystemClock::new()));
        let r = f(self, &*clock);
        self.clock = clock;
        r
    }

    /// [`Scanner::exec`] for a read-only command ([`retry::resend_safe`]), resent while the
    /// scanner answers BUSY (or, for READ, "line not ready"), up to `deadline`.
    pub(crate) fn exec_busy(
        &mut self,
        c: &Cdb,
        obs: &dyn Observer,
        deadline: Duration,
        what: &str,
    ) -> Result<Vec<u8>> {
        debug_assert!(retry::resend_safe(c.bytes[0]), "{:02x}", c.bytes[0]);
        self.with_clock(|s, clock| {
            RetryPolicy::busy(deadline).run(clock, obs, what, || match s.exec(c, None, TIMEOUT) {
                Ok(d) if c.bytes[0] == 0x28 && line_not_ready(&d) => Ok(None),
                Ok(d) => Ok(Some(d)),
                Err(Error::Transport(TransportError::Busy)) => Ok(None),
                Err(e) => Err(e),
            })
        })
    }

    /// Vendor status (0xDF). Byte 0 == 0 means idle. A BUSY status is an error here;
    /// [`Scanner::wait_ready`] treats it as busy.
    pub fn status(&mut self) -> Result<[u8; 2]> {
        let r = self.exec(&cdb::status(), None, TIMEOUT)?;
        Ok([
            r.first().copied().unwrap_or(0xFF),
            r.get(1).copied().unwrap_or(0),
        ])
    }

    /// Polls 0xDF every 250 ms until idle (`WaitUnitReady` 0x392094), at most `limit`.
    pub fn wait_ready(&mut self, obs: &dyn Observer, limit: Duration) -> Result<()> {
        let mut last = None;
        self.with_clock(|s, clock| {
            RetryPolicy::poll(limit).run(clock, obs, "waiting for the scanner", || {
                match s.status() {
                    Ok([0, _]) => Ok(Some(())),
                    Ok(st) => {
                        if last != Some(st) {
                            debug!("busy, status {:02x} {:02x}", st[0], st[1]);
                            last = Some(st);
                        }
                        Ok(None)
                    }
                    Err(Error::Transport(TransportError::Busy)) => Ok(None),
                    Err(Error::Scanner { code: 0x09F0 }) => Err(Error::Canceled),
                    Err(e) => Err(e),
                }
            })
        })
    }

    /// MODE SENSE for a scanner page, handling variable-length pages (`CModePage::Read` 0x33529c).
    pub fn read_page(&mut self, page: u8, select: Select) -> Result<Vec<u8>> {
        let len = match pages::fixed_len(page) {
            Some(l) => l,
            None => {
                let head = self.exec_busy(
                    &cdb::mode_sense(page, select as u8, 0x0C),
                    &(),
                    retry::BUSY_FLOOR,
                    "reading a mode page",
                )?;
                if head.len() < 2 {
                    return Err(Error::Protocol(format!("page {page:#x}: short header")));
                }
                let n = u16::from_le_bytes([head[0], head[1]]) + 8;
                n + (n & 1)
            }
        };
        let buf = self.exec_busy(
            &cdb::mode_sense(page, select as u8, len),
            &(),
            retry::BUSY_FLOOR,
            "reading a mode page",
        )?;
        if buf.len() < 2 || u16::from_le_bytes([buf[0], buf[1]]) == 0 {
            return Err(Error::Protocol(format!(
                "page {page:#x} select {select:?} is empty"
            )));
        }
        Ok(buf)
    }

    pub fn ext_conf(&mut self) -> Result<pages::ExtConf> {
        pages::ExtConf::parse(&self.read_page(pages::EXT_CONF, Select::Live)?)
    }

    pub fn conf(&mut self) -> Result<pages::Conf> {
        pages::Conf::parse(&self.read_page(pages::CONF, Select::Live)?)
    }

    pub fn scanner_status(&mut self) -> Result<pages::ScannerStatus> {
        pages::ScannerStatus::parse(&self.read_page(pages::SCANNER_STATUS, Select::Live)?)
    }

    pub fn mainboard(&mut self) -> Result<pages::Mainboard> {
        pages::Mainboard::parse(&self.read_page(pages::MAINBOARD, Select::Live)?)
    }

    /// The scanner's usage counters, LOG SENSE page 0x30 (`CLogPage::Read`). Read-only.
    pub fn usage_log(&mut self) -> Result<UsageLog> {
        let buf = self.exec_busy(
            &cdb::log_sense(usage::LOG_PAGE, usage::LOG_LEN),
            &(),
            retry::BUSY_FLOOR,
            "reading the usage log",
        )?;
        UsageLog::parse(&buf)
    }

    /// The service record, one NVRAM byte per command. Like `PreventiveMaintenanceNeeded`, it
    /// reads the record three times and only trusts it when all three agree. Never written.
    pub fn service_record(&mut self) -> Result<ServiceRecord> {
        let mut last: Option<Vec<u8>> = None;
        for _ in 0..3 {
            let mut b = Vec::with_capacity(usage::SERVICE_LEN);
            for i in 0..usage::SERVICE_LEN as u8 {
                let r = self.exec(&cdb::nvram_read(usage::SERVICE_ADDR + i), None, TIMEOUT)?;
                b.push(
                    *r.first()
                        .ok_or_else(|| Error::Protocol("NVRAM read returned no data".into()))?,
                );
            }
            if last.as_ref().is_some_and(|l| *l != b) {
                return Err(Error::Protocol(
                    "the service record changed between reads".into(),
                ));
            }
            last = Some(b);
        }
        ServiceRecord::parse(&last.unwrap_or_default())
    }

    /// The usage log and, if it reads, the service record. Only for when the scanner is idle:
    /// the app reads it on connecting and when the Scanner pane opens, never during a scan.
    pub fn usage(&mut self) -> Result<Usage> {
        let log = self.usage_log()?;
        let service = match self.service_record() {
            Ok(s) => Some(s),
            Err(e) if e.is_disconnect() || matches!(e, Error::NotResponding(_)) => return Err(e),
            Err(e) => {
                warn!("service record: {e}");
                None
            }
        };
        Ok(Usage { log, service })
    }

    /// The scanner runs only its boot loader and cannot scan until [`Scanner::load_code`]: a
    /// protocol 1 scanner after power-on. Never true for protocol 2, which keeps its firmware.
    pub fn needs_code(&self) -> bool {
        self.model.protocol() == Protocol::One && self.inquiry.runs_boot_loader()
    }

    /// Refuses a set of another family of scanners: its FPGA files are not for this one.
    fn check_kit(&self, set: &FirmwareSet) -> Result<()> {
        if set.kit == Kit::of(self.model) {
            return Ok(());
        }
        Err(Error::Firmware(format!(
            "these firmware files are not for the {}",
            self.model.name()
        )))
    }

    /// Compares the scanner against the firmware files (`CheckFirmware` 0x3ac6f0, `CheckFPGA` 0x3a8232).
    pub fn firmware_state(&mut self, set: &FirmwareSet) -> Result<FirmwareState> {
        self.check_kit(set)?;
        // FlexColor reads ExtConf until two consecutive reads agree (at most 10).
        let mut prev = self.ext_conf()?;
        for _ in 0..9 {
            let next = self.ext_conf()?;
            if next.main_fpga_id == prev.main_fpga_id && next.ccd_fpga_id == prev.ccd_fpga_id {
                break;
            }
            prev = next;
        }
        let scanner_os = self.inquiry.firmware_version();
        let file_os = set.os_version();
        Ok(FirmwareState {
            scanner_os,
            file_os,
            scanner_main_fpga: prev.main_fpga_id,
            scanner_ccd_fpga: prev.ccd_fpga_id,
            main_fpga_needed: prev.main_fpga_id < set.main_fpga_version(),
            ccd_fpga_needed: prev.ccd_fpga_id < set.ccd_fpga_version(),
            os_needed: matches!((scanner_os, file_os), (Some(s), Some(f)) if f > 129 && s != f),
        })
    }

    fn download(&mut self, target: Target, data: &[u8], obs: &mut dyn Observer) -> Result<()> {
        let (hid, did) = target.ids();
        let header = firmware::transfer_header(data);
        self.exec(&cdb::write_buffer(hid, 8), Some(&header), DOWNLOAD_TIMEOUT)?;
        let chunks = data.chunks(firmware::CHUNK);
        let total = chunks.len().max(1);
        for (i, chunk) in data.chunks(firmware::CHUNK).enumerate() {
            if obs.canceled() {
                return Err(Error::Canceled);
            }
            self.exec(
                &cdb::write_buffer(did, chunk.len() as u32),
                Some(chunk),
                DOWNLOAD_TIMEOUT,
            )?;
            obs.progress((i + 1) as f32 / total as f32, "Downloading firmware");
        }
        Ok(())
    }

    /// Loads the FPGA bitstreams into the scanner when they are older than the files.
    pub fn update_fpgas(&mut self, set: &FirmwareSet, obs: &mut dyn Observer) -> Result<()> {
        let state = self.firmware_state(set)?;
        if state.main_fpga_needed {
            info!(
                "main FPGA {} < {}, downloading",
                state.scanner_main_fpga,
                set.main_fpga_version()
            );
            self.download(
                Target::MainFpga,
                firmware::fpga_payload(&set.main_fpga)?,
                obs,
            )?;
            self.wait_ready(obs, Duration::from_secs(60))?;
        }
        if state.ccd_fpga_needed {
            info!(
                "CCD FPGA {} < {}, downloading",
                state.scanner_ccd_fpga,
                set.ccd_fpga_version()
            );
            self.download(Target::CcdFpga, firmware::fpga_payload(&set.ccd_fpga)?, obs)?;
            self.wait_ready(obs, Duration::from_secs(60))?;
        }
        Ok(())
    }

    /// Sends the OS code and reboots the scanner (`DownloadFirmware` 0x3a8b48, R >= 130 path).
    /// The device disappears; reconnect after about 30 s and open a new `Scanner`.
    pub fn download_os(mut self, set: &FirmwareSet, obs: &mut dyn Observer) -> Result<()> {
        self.check_kit(set)?;
        match self.inquiry.firmware_version() {
            Some(v) if v >= 130 => {}
            other => {
                return Err(Error::Firmware(format!(
                    "scanner firmware {other:?} is older than R130; updating it needs osloader2.bin and raw flash writes, which are not supported"
                )));
            }
        }
        self.download(Target::OsCode, &set.os_code, obs)?;
        self.wait_ready(obs, Duration::from_secs(60))?;
        self.exec(&cdb::boot(6), None, TIMEOUT)?;
        Ok(())
    }

    /// Per-unit optical calibration from the Focus and CCD pages (`ReadFlashData` 0x3ac550).
    /// Falls back to FlexColor's defaults (with a warning) but never writes them to the scanner.
    pub fn load_calibration(&mut self) -> Result<Calibration> {
        if self.model.protocol() == Protocol::One {
            let cal = self.load_calibration_one()?;
            self.calibration = Some(cal);
            return Ok(cal);
        }
        // The defective CCD columns come from the same CCD page (`GetCCDImprint` reads the
        // user page, select 1).
        let read = |s: &mut Scanner, sel| -> Result<(Calibration, pages::CcdPage)> {
            let ccd = pages::parse_ccd(&s.read_page(pages::CCD, sel)?)?;
            let want = s.model.scan_traits().focus_points;
            let focus = if want == 0 {
                Vec::new()
            } else {
                pages::parse_focus(&s.read_page(pages::FOCUS, sel)?)?
            };
            let cal = Calibration::from_focus_page(s.model, &focus, ccd.x_center);
            let cal = cal.ok_or_else(|| {
                Error::Protocol(format!(
                    "focus page has {} points, expected {want}",
                    focus.len()
                ))
            })?;
            Ok((cal, ccd))
        };
        let read = read(self, Select::User).or_else(|_| read(self, Select::Factory));
        self.bad_columns = match &read {
            Ok((_, ccd)) => Box::new(ccd.bad_columns()),
            Err(_) => Default::default(),
        };
        let n: usize = self.bad_columns.iter().map(Vec::len).sum();
        if n > 0 {
            info!(
                "repairing {n} defective CCD columns: {:?}",
                self.bad_columns
            );
        }
        let cal = match read.map(|(c, _)| c) {
            Ok(c) if c.plausible() => c,
            Ok(c) => {
                warn!("scanner calibration points look implausible: {c:?}; using them anyway");
                c
            }
            Err(e) => {
                warn!("could not read scanner calibration ({e}); using FlexColor defaults");
                Calibration::for_model(self.model)
            }
        };
        self.calibration = Some(cal);
        Ok(cal)
    }

    /// The scanner's own calibration once read, until then its model's defaults.
    fn optics(&self) -> Calibration {
        self.calibration
            .unwrap_or_else(|| Calibration::for_model(self.model))
    }

    /// Works out take, window and motor positions (`StartScanPrepare`/`StartScanSetup`/`SetCurrentPositions`).
    pub fn plan(&self, req: &ScanRequest) -> Result<ScanPlan> {
        plan_scan(req, &self.optics())
    }

    fn set_window(&mut self, w: &Window) -> Result<()> {
        self.exec(&cdb::set_window(), Some(&w.encode()), TIMEOUT)
            .map(|_| ())
    }

    /// Switches scan mode and waits until the scanner has finished switching. Switching to dark
    /// (`0, 2`) keeps the scanner busy (DF `08 01`) for about 0.8 s while the lamp goes off;
    /// FlexColor waits for idle before reading, and lines read before that are lit (a dark
    /// average near 4000 instead of below 800). Seen in a trace of FlexColor 4.8.9.1 on an 848.
    fn scan_mode(&mut self, mode: u8, sub: u8, obs: &dyn Observer) -> Result<()> {
        self.wait_ready(obs, Duration::from_secs(30))?;
        self.exec(&cdb::scan_mode(mode, sub, true), Some(&[0, 0]), TIMEOUT)?;
        // Switching the light on waits for a cold lamp to warm up (status 08 80): 26 s on an 848
        // on 2026-12-10, close to 30. The scanner answers "busy" all along; one that stops
        // answering fails on the command timeout instead.
        self.wait_ready(obs, LAMP_WARM_UP)
    }

    /// Electronic shutter as a percentage, 0 = off (`SetCCDShutterTime` 0x392350).
    fn set_shutter(&mut self, pct: u8, integration: u32, take: u8) -> Result<()> {
        let f = self.model.scan_traits().shutter_divisors[usize::from(take.clamp(1, 4)) - 1];
        let v = (f32::from(pct) * ((integration as f32 / f) - 11.0) / 64.0 / 100.0).max(0.0) as u16;
        let mut payload = Vec::with_capacity(12);
        for ch in [0x10u8, 0x20, 0x30] {
            payload.extend_from_slice(&[0x05, 0x04, ch | (v >> 8) as u8, v as u8]);
        }
        self.exec(&cdb::write_registers(3), Some(&payload), TIMEOUT)
            .map(|_| ())
    }

    /// Reads `count` raw lines of `samples` 16-bit values each, in blocks. `line_us` is the
    /// expected time per line in microseconds, which scales how long a busy READ may wait.
    /// `stream` is the SET WINDOW line count for the image stream, whose READs first wait until
    /// the scanner has the lines ([`Scanner::wait_scanned`]); None for calibration reads.
    #[allow(clippy::too_many_arguments)] // one call per read kind; a struct would only rename them
    fn read_raw(
        &mut self,
        count: u32,
        samples: usize,
        per_read: u16,
        flag: u8,
        line_us: u32,
        stream: Option<u32>,
        obs: &dyn Observer,
        mut sink: impl FnMut(&mut Self, Vec<u16>) -> Result<()>,
    ) -> Result<()> {
        let mut left = count;
        let mut decoded = Vec::new();
        while left > 0 {
            if obs.canceled() {
                return Err(Error::Canceled);
            }
            let n = left.min(u32::from(per_read)) as u16;
            let bytes = u32::from(n) * samples as u32 * 2;
            let deadline = retry::read_deadline(u32::from(n), line_us, samples);
            if let Some(window) = stream {
                self.wait_scanned(count - left, u32::from(n), window, deadline, obs)?;
            }
            let data = match self.exec_busy(
                &cdb::read_lines(1, n, flag, bytes),
                obs,
                deadline,
                "reading lines",
            ) {
                // Canceled with the scanner's own button (sense 0x09F0).
                Err(Error::Scanner { code: 0x09F0 }) => return Err(Error::Canceled),
                r => r?,
            };
            for line in data.chunks_exact(samples * 2) {
                decode_samples(line, &mut decoded);
                sink(self, decoded.clone())?;
            }
            left -= u32::from(n);
        }
        Ok(())
    }

    /// Before each image READ FlexColor reads the Mainboard page (`ReadData` 0x390ca4), whose
    /// buffer lines (`BufferFreeSpace` 0x396ae8) count the lines scanned since SCAN. This reads
    /// it too and holds the READ until the scanner has the `want` lines after the `read`
    /// already transferred, so a READ is not left waiting on the scanner (on Windows scsiscan
    /// cannot cancel one that never completes). The counter's meaning is inferred: when it
    /// looks wrong, the page is refused, or it does not get there by `deadline`, the READ goes
    /// out anyway and its "line not ready" retry covers it, as before.
    fn wait_scanned(
        &mut self,
        read: u32,
        want: u32,
        window: u32,
        deadline: Duration,
        obs: &dyn Observer,
    ) -> Result<()> {
        if self.line_counter_ignored {
            return Ok(());
        }
        let policy = RetryPolicy::busy(deadline);
        let page = cdb::mode_sense(pages::MAINBOARD, Select::Live as u8, 0x21);
        self.with_clock(|s, clock| {
            let start = clock.now();
            let mut n = 0u32;
            loop {
                if obs.canceled() {
                    return Err(Error::Canceled);
                }
                let refused = |s: &mut Scanner, e: Error| {
                    warn!("Mainboard page before READ: {e}; reading without it");
                    s.line_counter_ignored = true;
                };
                // None: the scanner answered BUSY, so wait as for a short count.
                let lines = match s.exec(&page, None, TIMEOUT) {
                    Ok(b) => match pages::Mainboard::parse(&b) {
                        Ok(m) => Some(m.buffer_lines),
                        Err(e) => {
                            refused(s, e);
                            return Ok(());
                        }
                    },
                    Err(Error::Transport(TransportError::Busy)) => None,
                    // Gone, or not answering at all: a READ would not fare better.
                    Err(e) if e.is_disconnect() || matches!(e, Error::NotResponding(_)) => {
                        return Err(e);
                    }
                    Err(e) => {
                        refused(s, e);
                        return Ok(());
                    }
                };
                if let Some(lines) = lines {
                    debug!(target: SCSI_TARGET, "buffer lines {lines} (read {read}, want {want})");
                    match scanned(lines, read, want, window) {
                        Scanned::Ready => return Ok(()),
                        Scanned::Inconsistent => {
                            warn!(
                                "buffer lines {lines} do not fit {read} lines read of {window}; \
                                 not waiting on them"
                            );
                            s.line_counter_ignored = true;
                            return Ok(());
                        }
                        Scanned::Short => {}
                    }
                }
                let waited = clock.now().saturating_sub(start);
                if waited >= deadline {
                    warn!(
                        "buffer lines short of {} after {:.1} s (read {read}, want {want}); \
                         not waiting on them",
                        read + want,
                        waited.as_secs_f32()
                    );
                    s.line_counter_ignored = true;
                    return Ok(());
                }
                clock.sleep(policy.delay(n).min(deadline - waited));
                n = n.saturating_add(1);
            }
        })
    }

    /// Full scan: calibrate, scan and deliver corrected 14-bit linear RGB lines.
    pub fn scan(
        &mut self,
        req: &ScanRequest,
        obs: &mut dyn Observer,
        on_line: impl FnMut(&[u16]) -> Result<()>,
    ) -> Result<ScanInfo> {
        self.scan_reporting(req, obs, &mut None, on_line)
    }

    /// [`Scanner::scan`] that sets `started` to the scan's info once the image read begins, so a
    /// failure after that can still describe the lines delivered.
    fn scan_reporting(
        &mut self,
        req: &ScanRequest,
        obs: &mut dyn Observer,
        started: &mut Option<ScanInfo>,
        mut on_line: impl FnMut(&[u16]) -> Result<()>,
    ) -> Result<ScanInfo> {
        let req = &ScanRequest {
            white_target: self.model.white_target(req.white_target),
            ..req.clone()
        };
        let one = self.model.protocol() == Protocol::One;
        if one {
            self.check_ready_one()?;
        }
        if self.calibration.is_none() {
            self.load_calibration()?;
        }
        let plan = self.plan(req)?;
        info!("scan plan {plan:?}");
        self.wait_ready(obs, Duration::from_secs(30))?;
        self.check_slide_state()?;
        // From here the scanner changes state, so it is always stopped at the end, whether the
        // scan finished, failed or was canceled (FlexColor stops in `StartScanCalibrate` and
        // `StopScan` the same way).
        let result = if one {
            self.scan_started_one(req, obs, plan, started, &mut on_line)
        } else {
            self.scan_started(req, obs, plan, started, &mut on_line)
        };
        let settled = self.settle(result.as_ref().err());
        let info = result?;
        settled?;
        obs.progress(1.0, "Done");
        Ok(info)
    }

    /// Refuses a scan while the scanner is set up for slides, or for the 646 while it is not
    /// ([`crate::traits::ScanTraits::slide_state`]; `StartScanPrepare` 0x3a6d5c, error 0xC).
    fn check_slide_state(&mut self) -> Result<()> {
        let Some(want) = self.model.scan_traits().slide_state else {
            return Ok(());
        };
        let s = self.scanner_status()?;
        let slides = s.slide_mode && !s.table_down && s.feeder_type == 0;
        if slides == want {
            return Ok(());
        }
        debug!("scanner status {s:?}");
        Err(Error::InvalidRequest(
            "the scanner is not set up for this scan; check the position of its slide table".into(),
        ))
    }

    /// Ends whatever an earlier connection left running, for a scanner connected again after the
    /// connection was lost in the middle of a scan, a preview, a focus sweep or a holder read:
    /// STOP, then a wait for idle. A scanner that stayed on (a pulled cable) still holds the film
    /// holder, and STOP sends it back, as it does after a holder read on the 848 (2026-12-18).
    /// After a focus sweep STOP does not return it, and drum home does not either
    /// ([`Scanner::check_focus_from`]): then the end of the next preview or scan does. Protocol 1
    /// scanners get nothing.
    pub fn end_interrupted(&mut self) -> Result<()> {
        match self.model.protocol() {
            Protocol::One => Ok(()),
            Protocol::Two => self.settle(None),
        }
    }

    /// Sends STOP and waits for idle after a scan, unless the scanner is gone. After a timeout
    /// it only tries STOP: waiting on a scanner that does not answer would add another timeout.
    fn settle(&mut self, failed: Option<&Error>) -> Result<()> {
        if failed.is_some_and(Error::is_disconnect) {
            return Ok(());
        }
        let stopped = match self.model.protocol() {
            Protocol::One => self.stop_one(),
            Protocol::Two => self.exec(&cdb::stop(), None, TIMEOUT).map(|_| ()),
        };
        let r = stopped.and_then(|()| {
            if matches!(failed, Some(Error::NotResponding(_))) {
                Ok(())
            } else {
                self.wait_ready(&(), STOP_WAIT)
            }
        });
        if let (Err(e), Some(first)) = (&r, failed) {
            warn!("could not stop the scanner after \"{first}\": {e}");
        }
        r
    }

    /// The scan from the first command that changes scanner state up to the last line.
    fn scan_started(
        &mut self,
        req: &ScanRequest,
        obs: &mut dyn Observer,
        plan: ScanPlan,
        started: &mut Option<ScanInfo>,
        on_line: &mut impl FnMut(&[u16]) -> Result<()>,
    ) -> Result<ScanInfo> {
        let take = plan.take;
        let special = f848::special_pixels(take);
        let raw = RawLines::of(self.model, req, &plan);
        let sweep = req.autofocus && self.sweeps_focus(req);

        let Calibrated {
            mut win,
            cal,
            calibration,
            focus,
            scan_time,
            mut warnings,
        } = self.calibrated(req, &plan, sweep, obs)?;
        warnings.splice(0..0, std::mem::take(&mut self.pending_warnings));
        let (integration, shutter) = (cal.integration, cal.shutter);
        let gains = Gains::new(cal.dark, &cal.white, req.white_target, f848::PEDESTAL);

        // Autofocus after calibration (`StartScanCorrection`), unless it came before the white.
        let focus = match focus {
            Some(done) => done,
            None if sweep => self.autofocus(&mut win, &plan, req, integration, obs)?,
            None => FocusUse::Off,
        };

        self.start_image_scan(&mut win, &plan, obs)?;

        let info = ScanInfo {
            integration_time: integration,
            shutter,
            warnings,
            ..self.scan_info(req, &plan, scan_time, focus, calibration)
        };
        obs.started(&info);
        *started = Some(info.clone());

        let mut asm = LineAssembler::new(raw.gap, plan.width, win.x, special, gains);
        asm.set_bad_columns(window_bad_columns(
            &self.bad_columns,
            take,
            win.x,
            plan.width,
        ));
        let samples = ((plan.width + special) * 3) as usize;
        let total = plan.lines;
        let mut emitted = 0u32;
        let mirror = self.model.mirrored();
        let mut resize = LineResizer::new(raw.factor);
        self.read_raw(
            raw.lines + 2 * raw.gap + 1,
            samples,
            f848::MAX_LINES_PER_READ,
            0,
            line_us(integration, take),
            Some(win.lines),
            obs,
            |_, raw| {
                let line = asm.push(&raw).and_then(|l| match &mut resize {
                    Some(r) => r.push(&l),
                    None => Some(l),
                });
                if let Some(mut line) = line
                    && emitted < total
                {
                    if mirror {
                        mirror_pixels(&mut line);
                    }
                    on_line(&line)?;
                    emitted += 1;
                }
                Ok(())
            },
        )?;
        Ok(info)
    }

    /// Whether the focus can be swept for `req`: final film scans, on a model whose lens moves.
    fn sweeps_focus(&self, req: &ScanRequest) -> bool {
        self.model.has_autofocus() && !req.preview && !req.frame.reflective
    }

    /// Sweeps the focus and moves the carriages of `win` to the sharpest position.
    fn autofocus(
        &mut self,
        win: &mut Window,
        plan: &ScanPlan,
        req: &ScanRequest,
        integration: u32,
        obs: &mut dyn Observer,
    ) -> Result<FocusUse> {
        Ok(
            match self.focus_sweep(plan, req, integration, None, obs)?.offset {
                Some(by) => {
                    info!("autofocus: moving both carriages {by} steps");
                    win.ccd_pos = focus::shift(plan.ccd_pos, by);
                    win.optic_pos = focus::shift(plan.optic_pos, by);
                    FocusUse::Corrected(by)
                }
                None => {
                    warn!("autofocus found no clear peak; keeping the planned focus");
                    FocusUse::NoPeak
                }
            },
        )
    }

    /// What there is to say about a scan of `req`; the exposure and warnings stay empty.
    pub(crate) fn scan_info(
        &self,
        req: &ScanRequest,
        plan: &ScanPlan,
        scan_time: i64,
        focus: FocusUse,
        calibration: CalibrationUse,
    ) -> ScanInfo {
        ScanInfo {
            plan: plan.clone(),
            integration_time: 0,
            shutter: 0,
            frame: req.frame,
            white_target: req.white_target,
            scanner: self.scanner_name.clone(),
            serial: self.serial.clone(),
            firmware: self.inquiry.revision(),
            crop_cm: CropCm {
                left: req.crop_left,
                top: req.crop_top,
                width: req.crop_width,
                height: req.crop_height,
            },
            calibration,
            scan_time,
            focus,
            warnings: Vec::new(),
        }
    }

    /// Sets the image window (the calibration window `win` narrowed to the crop) and starts the
    /// image scan, `ScanCommand(1, 0)`. [`Scanner::check_focus_from`] also starts one and stops
    /// it at once: the 848 leaves the holder pulled in after a focus sweep until an image scan.
    fn start_image_scan(
        &mut self,
        win: &mut Window,
        plan: &ScanPlan,
        obs: &dyn Observer,
    ) -> Result<()> {
        win.x = plan.sensor_x(self.model);
        win.width = plan.width;
        self.set_window(win)?;
        self.wait_ready(obs, Duration::from_secs(30))?;
        self.exec(&cdb::scan(1, 0), None, TIMEOUT)?;
        self.wait_ready(obs, Duration::from_secs(60))
    }

    /// The black offset when due, then dark and white over the full CCD width at the plan's
    /// take (`StartScanCalibrate`), or the cached ones (`ReuseBlackAndWhite`). Leaves the
    /// window set for the calibration, its exposure filled in. With `sweep` the scan wants
    /// autofocus, which some models run in here, before the white ([`Calibrated::focus`]).
    fn calibrated(
        &mut self,
        req: &ScanRequest,
        plan: &ScanPlan,
        sweep: bool,
        obs: &mut dyn Observer,
    ) -> Result<Calibrated> {
        let take = plan.take;
        let special = f848::special_pixels(take);
        let raw = RawLines::of(self.model, req, plan);
        let traits = self.model.scan_traits();

        // Black offset (`UpdateBlackOffset`): the firmware recalibrates the ADC when the offsets
        // are unset, on the first scan and on FlexColor's back-off timer. That invalidates the
        // cached dark and white (`+0x6c8`).
        let now = self.clock.now();
        let mb = self.mainboard()?;
        if mb.offsets_uncalibrated() || self.black_offset.due(now) {
            self.scan_mode(0, 1, obs)?;
            self.black_offset.refreshed(now);
            self.cal_cache.invalidate();
        }

        // Calibration over the full CCD width at this take (`StartScanCalibrate`), skipped when
        // the cache matches (`ReuseBlackAndWhite`).
        obs.progress(0.0, "Calibrating");
        let full = f848::CCD_PIXELS / u32::from(take);
        let cal_samples = ((full + special) * 3) as usize;
        let mut win = Window {
            resolution: raw.resolution,
            x: 0,
            y: raw.y,
            width: full,
            lines: raw.lines + 1 + 2 * raw.gap + 1,
            transmissive: !req.frame.reflective,
            take,
            integration: 0,
            ccd_pos: plan.ccd_pos,
            optic_pos: plan.optic_pos,
            drum_pos: plan.drum_pos,
        };
        let key = CalKey {
            take,
            resolution: (plan.dpi * 10000.0) as u32,
            transmissive: win.transmissive,
            adaptive: 0,
        };
        let focus_first = sweep && plan.take_one_dpi < traits.focus_before_white_below;
        let cached = if focus_first || plan.take_one_dpi < traits.no_reuse_below {
            None
        } else {
            self.cal_cache.lookup(&key, now, &self.cal_policy).cloned()
        };
        let mut focus = None;
        let scan_time = unix_now();
        let reused = cached.is_some();
        let mut warnings = Vec::new();
        let cal = match cached {
            Some(c) => {
                info!("reusing dark/white calibration");
                win.integration = c.integration;
                self.set_shutter(c.shutter, c.integration, take)?;
                c
            }
            None => {
                let (mut c, dark_warning) = self.calibrate(
                    &mut win,
                    key,
                    cal_samples,
                    plan,
                    focus_first.then_some((req, &mut focus)),
                    obs,
                )?;
                c.taken = now;
                match dark_warning {
                    // Not cached: the next scan measures again rather than inherit a suspect dark.
                    Some(w) => warnings.push(w),
                    None => self.cal_cache.store(c.clone(), now),
                }
                c
            }
        };
        let age = now.saturating_sub(cal.taken);
        let calibration = CalibrationUse {
            reused,
            age,
            taken: scan_time - age.as_secs() as i64,
        };
        Ok(Calibrated {
            win,
            cal,
            calibration,
            focus,
            scan_time,
            warnings,
        })
    }

    /// Calibrates and sweeps the focus for `req` as a scan would, then stops without scanning:
    /// the "Check focus" of the app. The sweep's scores and the correction a scan would apply.
    /// Final transmissive scans only, as autofocus.
    pub fn check_focus(
        &mut self,
        req: &ScanRequest,
        obs: &mut dyn Observer,
    ) -> Result<focus::Sweep> {
        self.check_focus_from(req, None, obs)
    }

    /// [`Scanner::check_focus`] with the sweep's first line `start` carriage steps from the
    /// planned focus instead of `R/2` (`flexctl check-focus --start`): a diagnostic, to see on
    /// hardware whether and how the lens moves during a sweep.
    pub fn check_focus_from(
        &mut self,
        req: &ScanRequest,
        start: Option<i32>,
        obs: &mut dyn Observer,
    ) -> Result<focus::Sweep> {
        if !self.model.has_autofocus() {
            return Err(Error::InvalidRequest(format!(
                "the {} has no autofocus",
                self.model.name()
            )));
        }
        if req.preview || req.frame.reflective {
            return Err(Error::InvalidRequest(
                "focus is checked for film scans, not previews or prints".into(),
            ));
        }
        if self.calibration.is_none() {
            self.load_calibration()?;
        }
        let plan = self.plan(req)?;
        self.wait_ready(obs, Duration::from_secs(30))?;
        self.check_slide_state()?;
        let result = self.calibrated(req, &plan, false, obs).and_then(|mut c| {
            let sweep = self.focus_sweep(&plan, req, c.cal.integration, start, obs);
            // The sweep parks the drum on the film line and STOP leaves the holder pulled in
            // there; a scan's ending returns it. Neither the image window alone nor drum home
            // did on the 848, so start the image scan and let `settle` stop it at once. Also
            // after a failed or canceled sweep (not watching the cancel flag), unless the
            // scanner is gone.
            let gone = sweep
                .as_ref()
                .err()
                .is_some_and(|e| e.is_disconnect() || matches!(e, Error::NotResponding(_)));
            let started = if gone {
                Ok(())
            } else {
                self.start_image_scan(&mut c.win, &plan, &())
            };
            let sweep = sweep?;
            started.map(|()| sweep)
        });
        let settled = self.settle(result.as_ref().err());
        let sweep = result?;
        settled?;
        obs.progress(1.0, "Done");
        Ok(sweep)
    }

    /// The focus sweep (`FocusCorrection` 0x3a1cce): `n` lines of the crop's width at the scan's
    /// take, both carriages starting `R/2` steps past the plan and stepped back 50 steps a line
    /// by the firmware, with the drum parked on the film line through
    /// [`ScanRequest::focus_line_cm`] or the crop's center ([`focus::sweep_drum_pos`]). The
    /// scanner is stopped afterwards. A window narrower than [`focus::MIN_WIDTH`] or a zero range
    /// is not swept and gives no offset.
    fn focus_sweep(
        &mut self,
        plan: &ScanPlan,
        req: &ScanRequest,
        integration: u32,
        start: Option<i32>,
        obs: &mut dyn Observer,
    ) -> Result<focus::Sweep> {
        let range = focus::sweep_range(plan.dpi, plan.ccd_pos, plan.optic_pos);
        let start = start.unwrap_or((range / 2) as i32);
        let lines = focus::sweep_lines(range);
        if plan.width < focus::MIN_WIDTH || lines < 5 {
            return Ok(focus::Sweep::default());
        }
        obs.progress(0.0, "Optimizing focus");
        let take = plan.take;
        let special = f848::special_pixels(take);
        let line_cm = req
            .focus_line_cm
            .filter(|y| (req.crop_top..=req.crop_top + req.crop_height).contains(y))
            .unwrap_or(req.crop_top + req.crop_height / 2.0);
        let y_cm = req.frame.aux[1] + line_cm;
        let steps_per_mm = match self.read_page(pages::MOTOR_CONV, Select::Live) {
            Ok(b) => pages::drum_steps_per_mm(&b),
            Err(e) => {
                warn!("MotorConv page: {e}");
                None
            }
        }
        .unwrap_or(f848::DRUM_STEPS_PER_MM);
        // The drum stays put during a sweep: it looks where the drum field puts it, not at `y`.
        let win = Window {
            resolution: (focus::SWEEP_DPI * 10000.0).round() as u32,
            x: plan.x,
            y: 0,
            width: plan.width,
            lines,
            transmissive: true,
            take,
            integration: integration.max(focus::MIN_INTEGRATION),
            ccd_pos: focus::shift(plan.ccd_pos, start),
            optic_pos: focus::shift(plan.optic_pos, start),
            drum_pos: focus::sweep_drum_pos(plan.drum_pos, y_cm, steps_per_mm),
        };
        self.set_window(&win)?;
        self.wait_ready(obs, Duration::from_secs(30))?;
        self.exec(&cdb::scan(6, 8), None, TIMEOUT)?;
        self.wait_ready(obs, Duration::from_secs(60))?;
        let samples = ((plan.width + special) * 3) as usize;
        let ppc = focus::px_per_cm(plan.take_one_dpi, take);
        let mut scores = Vec::with_capacity(lines as usize);
        // The sweep's lines are read as image lines (READ flag 0), one per READ, as FlexColor
        // does (`ReadData(buf, width * 3, 0, 1, 1, 1)` in `FocusCorrection`, FlexColor.dll
        // 4.8.9.1 0x70355001).
        self.read_raw(
            lines,
            samples,
            1,
            0,
            line_us(win.integration, take),
            Some(win.lines),
            obs,
            |_, raw| {
                scores.push(focus::focus_score(&raw[special as usize * 3..], ppc));
                Ok(())
            },
        )?;
        // End of the sweep (0xDB, inferred), before the image window is set.
        self.exec(&cdb::stop(), None, TIMEOUT)?;
        self.wait_ready(obs, Duration::from_secs(30))?;
        let offset = focus::best_offset(&scores);
        debug!(
            "focus sweep of {lines} lines over {range} steps from {start:+}: offset {offset:?}; \
             scores {}",
            scores
                .iter()
                .map(|s| format!("{s:.1}"))
                .collect::<Vec<_>>()
                .join(" ")
        );
        Ok(focus::Sweep {
            scores,
            offset,
            range,
        })
    }

    /// Exposure, white and dark reads over the full CCD width (`StartScanCalibrate`), and a
    /// warning when the dark stayed out of range after the retry ([`calibration::dark_verdict`]).
    /// `focus_first` sweeps the focus between the exposure and the white, and gets the result.
    fn calibrate(
        &mut self,
        win: &mut Window,
        key: CalKey,
        cal_samples: usize,
        plan: &ScanPlan,
        focus_first: Option<(&ScanRequest, &mut Option<FocusUse>)>,
        obs: &mut dyn Observer,
    ) -> Result<(CalData, Option<String>)> {
        let take = key.take;
        let special = f848::special_pixels(take);
        self.set_shutter(0, 0, take)?;
        self.set_window(win)?;
        let (integration, shutter) =
            self.adjust_exposure(win, cal_samples, plan.take_one_dpi, obs)?;
        win.integration = integration;
        if let Some((req, done)) = focus_first {
            *done = Some(self.autofocus(win, plan, req, integration, obs)?);
        }
        self.set_window(win)?;

        self.scan_mode(1, 2, obs)?;
        let line = line_us(integration, take);
        let mut white = Vec::new();
        self.read_raw(
            u32::from(f848::WHITE_LINES),
            cal_samples,
            10,
            1,
            line,
            None,
            obs,
            |_, l| {
                white.push(l);
                Ok(())
            },
        )?;
        let white = calibration::white_average(&white);

        let mut dark_lines = Vec::new();
        self.scan_mode(0, 2, obs)?;
        self.read_raw(
            u32::from(f848::DARK_LINES),
            cal_samples,
            10,
            1,
            line,
            None,
            obs,
            |_, l| {
                dark_lines.push(l);
                Ok(())
            },
        )?;
        let mut dark = calibration::dark_average(&dark_lines);
        let range = DarkRange::of(&dark, special as usize * 3);
        let dark_flag = range.status();
        let mut warning = None;
        if dark_flag != 0 {
            warn!(
                "dark calibration out of range ({}: min {} max {}, want 3..=800), retrying",
                if dark_flag == 2 {
                    "too bright"
                } else {
                    "too dark"
                },
                range.min,
                range.max
            );
            if dark_flag == 2 {
                // Too bright: FlexColor first moves the drum home, `MoveMotor(1, 0, 5)` (motor
                // 1 is 8 on the 848), and waits for it (`StartScanCalibrate` 0x3b1bd6).
                self.exec(
                    &cdb::move_motor(8, 5, 0),
                    Some(&0u32.to_le_bytes()),
                    TIMEOUT,
                )?;
                self.wait_ready(obs, Duration::from_secs(30))?;
            }
            self.scan_mode(0, 3, obs)?;
            dark_lines.clear();
            self.read_raw(
                u32::from(f848::DARK_LINES),
                cal_samples,
                10,
                1,
                line,
                None,
                obs,
                |_, l| {
                    dark_lines.push(l);
                    Ok(())
                },
            )?;
            dark = calibration::dark_average(&dark_lines);
            // FlexColor only warns here (#246); a grossly broken dark still fails.
            match calibration::dark_verdict(DarkRange::of(&dark, special as usize * 3)) {
                DarkVerdict::Ok => {}
                DarkVerdict::Warn(w) => {
                    warn!("{w}; scanning with it");
                    warning = Some(w);
                }
                DarkVerdict::Fail(e) => return Err(Error::Protocol(e)),
            }
        }
        let cal = CalData {
            key,
            dark,
            white,
            integration,
            shutter,
            taken: Duration::ZERO,
        };
        Ok((cal, warning))
    }

    /// Reads the holder's code strip (`CScannerSCSI::ScanFrameID` 0x3a50ac): one full-width line
    /// in frame-id mode, decoded from the green channel. Up to four tries, moving the drum 2500
    /// steps between them. The drum moves use motor 8 with option 3 as FlexColor does for the
    /// 848; the absolute targets from the calibrated drum start are inferred, not hardware-verified.
    /// Ends with STOP, which sends the holder back to its loading position.
    pub fn detect_holder(&mut self, obs: &dyn Observer) -> Result<Detection> {
        Ok(self.detect_holder_reads(obs)?.0)
    }

    /// [`Scanner::detect_holder`] that also returns every line it read, for recording holder
    /// strips (`flexctl bringup`) and replaying them through [`decode_strip`].
    pub fn detect_holder_reads(
        &mut self,
        obs: &dyn Observer,
    ) -> Result<(Detection, Vec<HolderRead>)> {
        if !self.model.reads_holder_code() {
            return Err(Error::InvalidRequest(format!(
                "the {} cannot read which holder is in it; name the frame",
                self.model.name()
            )));
        }
        // Reading pulls the holder into the drum, and only STOP sends it back: without it a
        // read that no scan follows (no frame for the code, a batch's holder check that stops
        // the batch, the bring-up kit) leaves the holder stuck in the scanner (848, 2026-12-18).
        let result = self.read_holder_strip(obs);
        let settled = self.settle(result.as_ref().err());
        let found = result?;
        settled?;
        Ok(found)
    }

    fn read_holder_strip(&mut self, obs: &dyn Observer) -> Result<(Detection, Vec<HolderRead>)> {
        let mut reads = Vec::new();
        if self.calibration.is_none() {
            self.load_calibration()?;
        }
        let cal = self.optics();
        // Optics as for a full-width 6x6 field: the strip is centered across the CCD.
        let six = crate::frames::by_id(1).expect("60x60 frame");
        let mut req = ScanRequest::whole_frame(six);
        req.preview = true;
        let plan = self.plan(&req)?;
        let take = 2u8;
        let special = f848::special_pixels(take);
        let full = f848::CCD_PIXELS / u32::from(take);
        let samples = ((full + special) * 3) as usize;
        self.wait_ready(obs, Duration::from_secs(30))?;
        let win = Window {
            resolution: (plan.take_one_dpi / f32::from(take) * 10000.0) as u32,
            x: 0,
            y: 0,
            width: full,
            lines: 1,
            transmissive: true,
            take,
            integration: 0,
            ccd_pos: plan.ccd_pos,
            optic_pos: plan.optic_pos,
            drum_pos: plan.drum_pos,
        };
        let mut detection = Detection::Unreadable;
        for attempt in 0..4u32 {
            if attempt > 0 {
                let target = cal.drum_start + 2500 * attempt;
                self.exec(
                    &cdb::move_motor(8, 3, 0),
                    Some(&target.to_le_bytes()),
                    TIMEOUT,
                )?;
                self.wait_ready(obs, Duration::from_secs(30))?;
            }
            let read = self.read_holder_line(&win, samples, special, obs)?;
            debug!(
                "holder read {attempt}: {:?} (white {})",
                read.detection, read.white
            );
            detection = read.detection;
            reads.push(read);
            if detection != Detection::Unreadable {
                break;
            }
        }
        let white = reads.last().map_or(0, |r| r.white);
        if let Some(reference) = self.holder_light.first(white) {
            // A dim open light (#321): read once more where the drum is.
            warn!(
                "holder read white {white}, under half the last good read's {reference}; reading again"
            );
            let read = self.read_holder_line(&win, samples, special, obs)?;
            debug!("holder reread: {:?} (white {})", read.detection, read.white);
            if read.detection != Detection::Unreadable {
                detection = read.detection;
            }
            let again = read.white;
            reads.push(read);
            if let HolderVerdict::Suspect(w) = self.holder_light.reread(white, again) {
                warn!("{w}");
                self.cal_cache.invalidate();
                self.pending_warnings.push(w);
            }
        }
        Ok((detection, reads))
    }

    /// One full-width line in frame-id mode at the window `win` of [`Scanner::detect_holder_reads`],
    /// its green channel and open-light level, decoded.
    fn read_holder_line(
        &mut self,
        win: &Window,
        samples: usize,
        special: u32,
        obs: &dyn Observer,
    ) -> Result<HolderRead> {
        let take = win.take;
        self.set_window(win)?;
        self.set_shutter(0, 0, take)?;
        self.scan_mode(2, 0, obs)?;
        self.wait_ready(obs, Duration::from_secs(30))?;
        let mut line = Vec::new();
        self.read_raw(1, samples, 1, 1, line_us(0, take), None, obs, |_, l| {
            line = l;
            Ok(())
        })?;
        let green: Vec<u16> = line
            .as_chunks::<3>()
            .0
            .iter()
            .skip(special as usize)
            .map(|p| p[1])
            .collect();
        let white = open_light(&green);
        let detection = decode_strip(&green, white);
        Ok(HolderRead {
            green,
            white,
            detection,
        })
    }

    /// Integration time via firmware auto-exposure, falling back to the electronic shutter loop
    /// when the firmware reports saturation (`AdjustIntegrationTime` 0x39e2fe).
    fn adjust_exposure(
        &mut self,
        win: &mut Window,
        samples: usize,
        take_one_dpi: f32,
        obs: &dyn Observer,
    ) -> Result<(u32, u8)> {
        let take = win.take;
        let traits = self.model.scan_traits();
        let (min, max) = traits.integration_at(take);
        match self.scan_mode(1, 3, obs) {
            Ok(()) => {
                self.wait_ready(obs, Duration::from_secs(30))?;
                let t = self.mainboard()?.integration_time.clamp(min, max);
                return Ok((t, 0));
            }
            Err(Error::Scanner {
                code: 0x0900 | 0x0902,
            }) => info!("auto-exposure saturated, using CCD shutter"),
            Err(e) => return Err(e),
        }
        let min_int = f848::INTEGRATION[usize::from(take) - 1].0.clamp(min, max);
        let mut shutter = 0u8;
        loop {
            shutter += if shutter == 0 {
                traits.first_shutter(take_one_dpi)
            } else {
                5
            };
            if shutter > 69 {
                return Err(Error::Scanner { code: 0x11 });
            }
            win.integration = min_int;
            self.set_window(win)?;
            self.wait_ready(obs, Duration::from_secs(30))?;
            self.set_shutter(shutter, min_int, take)?;
            self.scan_mode(1, 2, obs)?;
            let mut peak = 0;
            self.read_raw(
                1,
                samples,
                1,
                0,
                line_us(min_int, take),
                None,
                obs,
                |_, l| {
                    peak = calibration::central_peak(&l);
                    Ok(())
                },
            )?;
            if let Some(s) = calibration::next_shutter(shutter, peak) {
                shutter = s;
                self.set_shutter(shutter, min_int, take)?;
                return Ok((min_int, shutter));
            }
        }
    }
}

/// A scan's calibration: the window it was measured in, its data, and how it was used.
struct Calibrated {
    win: Window,
    cal: CalData,
    calibration: CalibrationUse,
    /// What autofocus did, when it ran before the white.
    focus: Option<FocusUse>,
    /// Wall-clock time the scan started, seconds since the Unix epoch.
    scan_time: i64,
    /// For [`ScanInfo::warnings`].
    warnings: Vec<String>,
}

/// The raw lines a scan asks for: its plan's, times the model's line factor
/// ([`crate::traits::ScanTraits::line_factor`]).
struct RawLines {
    factor: f64,
    /// Window resolution in dpi x 10000 along the drum, first line and line count.
    resolution: u32,
    y: u32,
    lines: u32,
    /// Lines between the CCD's color rows (`SetLineGaps` 0x394b92).
    gap: u32,
}

impl RawLines {
    fn of(model: Model, req: &ScanRequest, plan: &ScanPlan) -> RawLines {
        let factor = model
            .scan_traits()
            .line_factor_for(req.preview, req.frame.reflective);
        let times = |v: u32| (f64::from(v) * factor) as u32;
        RawLines {
            factor,
            resolution: times((plan.dpi * 10000.0) as u32),
            y: times(plan.y),
            // Up, so the last delivered line has all its raw lines.
            lines: (f64::from(plan.lines) * factor).ceil() as u32,
            gap: (f64::from(f848::line_gap(plan.take)) * factor).round() as u32,
        }
    }
}

/// Most lines FlexColor asks for in one scan (`StartScan`, error 0x15). Only checked where the
/// line factor makes a scan of a long holder exceed it.
const MAX_RAW_LINES: u32 = 0xFFDC;

/// What the Mainboard page's buffer lines say about the next image READ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scanned {
    /// The scanner has the lines.
    Ready,
    /// Not yet.
    Short,
    /// The count cannot be lines scanned since SCAN (more than the window has left).
    Inconsistent,
}

/// How far past the SET WINDOW lines the buffer-lines counter goes. The 848 (R185) ends one line
/// past them: 5946, 4078 and 8153 for windows of 5945, 4077 and 8152 lines (Windows bring-up,
/// 2026-12-08; a preview and 60x60 scans at 1600 and 3200 dpi).
pub(crate) const COUNTER_OVERRUN: u32 = 1;

/// Reads `buffer_lines` as lines scanned since SCAN, kept in 16 bits, against `read` lines
/// already transferred, `want` more and a `window` of SET WINDOW lines.
fn scanned(buffer_lines: u16, read: u32, want: u32, window: u32) -> Scanned {
    let ahead = u32::from(buffer_lines.wrapping_sub(read as u16));
    if ahead > window.saturating_sub(read) + COUNTER_OVERRUN {
        Scanned::Inconsistent
    } else if ahead >= want {
        Scanned::Ready
    } else {
        Scanned::Short
    }
}

/// Expected time per raw line in microseconds: the integration time, or the take's longest
/// before exposure has set one.
fn line_us(integration: u32, take: u8) -> u32 {
    if integration > 0 {
        integration
    } else {
        f848::INTEGRATION[usize::from(take.clamp(1, 4)) - 1].1
    }
}

/// The model an INQUIRY names, if the driver can scan with it.
fn recognize(inquiry: &Inquiry) -> Result<Model> {
    let model = Model::from_inquiry(inquiry).ok_or_else(|| {
        Error::Unsupported(format!(
            "{} {} {} is not a Flextight that Flexdrum knows",
            inquiry.vendor(),
            inquiry.product(),
            inquiry.revision()
        ))
    })?;
    if !model.is_supported() {
        return Err(Error::Unsupported(format!(
            "{} is not supported yet",
            model.name()
        )));
    }
    // The boot loader does not tell the sensor.
    if model.protocol() == Protocol::One && !inquiry.runs_boot_loader() {
        crate::protocol1::check_sensor(model, inquiry)?;
    }
    Ok(model)
}

/// Vendor and product as the scanner reports them.
fn reported_name(inquiry: &Inquiry) -> String {
    format!("{} {}", inquiry.vendor(), inquiry.product())
}

pub(crate) fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// An empty buffer that holds a `width` by `lines` RGB image exactly, so filling it never
/// reallocates and leaves no slack. A scan whose image cannot be held is refused here, before
/// it starts, instead of swapping the machine as it grows.
pub fn scan_buffer(width: u32, lines: u32) -> Result<Vec<u16>> {
    let samples = (width as usize)
        .checked_mul(lines as usize)
        .and_then(|n| n.checked_mul(3));
    let mut data = Vec::new();
    match samples {
        Some(n) if data.try_reserve_exact(n).is_ok() => Ok(data),
        _ => Err(Error::InvalidRequest(format!(
            "this scan needs {} MB of memory, which is not available; scan a smaller area or \
             at a lower resolution",
            u128::from(width) * u128::from(lines) * 6 / 1_000_000
        ))),
    }
}

/// The width of the field `req` scans, in cm, and its resolution at take 1.
fn field(req: &ScanRequest, cal: &Calibration) -> Result<(f32, f32)> {
    let model = cal.model;
    let ccd = model.ccd();
    let frame = &req.frame;
    let frame_w = frame.width_mode1;
    if frame_w <= 0.0 {
        return Err(Error::Unsupported(format!(
            "frame {} has no width for the {}",
            frame.name,
            cal.model.name()
        )));
    }
    let field_w = match req.field_cm {
        _ if !model.zooms_to_crop() => frame_w,
        Some(f) if !req.preview => optics::clamp_field_width(cal.model, f.min(frame_w)),
        _ if req.zoom_to_crop && !req.preview => {
            optics::clamp_field_width(cal.model, req.crop_width.min(frame_w))
        }
        _ => frame_w,
    };
    let dpi1 = (ccd.pixels as f32 * 2.54 / field_w).round();
    // Never send carriages past the range FlexColor uses. Only the 848 is known to take more.
    if model != Model::F848 && !(model.min_dpi() - 0.5..=model.max_dpi() + 0.5).contains(&dpi1) {
        return Err(Error::Unsupported(format!(
            "frame {} needs {dpi1:.0} dpi optics, which the {} does not have",
            frame.name,
            model.name()
        )));
    }
    Ok((field_w, dpi1))
}

/// The resolutions the scanner has for the field of `req`, native first. A long scan may have
/// too many lines for the first ones; [`plan_scan`] refuses those.
pub fn resolutions(req: &ScanRequest, cal: &Calibration) -> Result<Vec<f32>> {
    let (_, dpi1) = field(req, cal)?;
    let takes = cal.model.takes_at(dpi1, req.frame.reflective);
    Ok(takes.iter().map(|&t| dpi1 / f32::from(t)).collect())
}

/// Steps both carriages sit closer for some 24x36 frames (`SetCurrentPositions`, Win 70285620 and
/// Mac 39f446): 24x36, 24x36x2 and 24x36x4. On protocol 2 only the X1 with 24x36x4 has it here,
/// because a recording of a real X1 shows it (`tests/recorded_x1.rs`). FlexColor's code has it for
/// the other two frames and the other models too, but no recording shows those.
pub(crate) fn closer_steps(model: Model, frame: &Frame) -> u32 {
    match (model.protocol(), frame.id) {
        (Protocol::One, 0 | 9 | 10) => 1000,
        _ if model == Model::X1 && frame.id == 10 => 1000,
        _ => 0,
    }
}

/// Scan geometry, separated from I/O for testing.
pub fn plan_scan(req: &ScanRequest, cal: &Calibration) -> Result<ScanPlan> {
    let model = cal.model;
    let ccd = model.ccd();
    let frame = &req.frame;
    let frame_w = frame.width_mode1;
    let (field_w, dpi1) = field(req, cal)?;
    let traits = model.scan_traits();
    let takes = model.takes_at(dpi1, frame.reflective);
    let take = if req.preview {
        takes.iter().copied().filter(|&t| t <= 4).max().unwrap_or(4)
    } else {
        optics::choose_take(takes, dpi1, req.dpi.unwrap_or(dpi1), 1.0)
    };
    let dpi = dpi1 / f32::from(take);
    let px_per_cm = dpi / 2.54;
    let full = ccd.pixels / u32::from(take);
    // The zoomed field stays centered on the optical axis (`MoveCropForTrueResolution` 0x399978).
    let center = cal.x_center as f32 / ccd.pixels as f32;
    let field_left = (frame_w - field_w) * center;
    let (left, top, w, h) = if req.preview {
        (0.0, 0.0, frame_w, frame.height)
    } else {
        (req.crop_left, req.crop_top, req.crop_width, req.crop_height)
    };
    // The 848 is the one scanner known to take whatever its frames ask for.
    if model != Model::F848 {
        crate::protocol1::check_frame(model, frame, top + h)?;
    }
    let x_cm = left - field_left;
    if x_cm < -0.01 || x_cm + w > field_w + 0.01 {
        return Err(Error::Unsupported(format!(
            "crop {left:.2}..{:.2} cm is outside the {field_w:.2} cm field centered in the frame",
            left + w
        )));
    }
    let x = (x_cm.max(0.0) * px_per_cm).round() as u32;
    let width = ((w * px_per_cm).round() as u32)
        .min(full.saturating_sub(x))
        .max(1);
    let lines = ((h * px_per_cm).round() as u32).max(1);
    // Frame Y offset: aux[1] holds the first aperture's offset (inferred, verify on hardware).
    let y = ((frame.aux[1] + top) * px_per_cm).round() as u32;
    let factor = traits.line_factor_for(req.preview, frame.reflective);
    if factor > 1.0 && f64::from(lines) * factor > f64::from(MAX_RAW_LINES) {
        return Err(Error::InvalidRequest(format!(
            "this scan is too long for the {} at {dpi:.0} dpi; scan a shorter area or at a lower \
             resolution",
            model.name()
        )));
    }
    let k = cal.constants();
    // The lens model sees the magnification, so a coarser sensor counts as more dpi.
    let lens_dpi = dpi1 * (ccd.pitch_cm / f848::PIXEL_PITCH_CM);
    let closer = closer_steps(model, frame);
    Ok(ScanPlan {
        field_width_cm: field_w,
        take_one_dpi: dpi1,
        take,
        dpi,
        x,
        y,
        width,
        lines,
        ccd_pos: k.ccd_pos(lens_dpi).saturating_sub(closer),
        optic_pos: k.optic_pos(lens_dpi).saturating_sub(closer),
        drum_pos: if frame.category == 1 {
            cal.drum_start_long
        } else {
            cal.drum_start
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::FRAMES_848;

    fn frame(name: &str) -> Frame {
        *FRAMES_848.iter().find(|f| f.name == name).unwrap()
    }

    #[test]
    fn firmware_files_of_another_scanner_are_never_sent() {
        let set = |kit| FirmwareSet {
            kit,
            os_code: Vec::new(),
            main_fpga: vec![0xFF; 64],
            ccd_fpga: vec![0xFF; 64],
        };
        let open = |model| {
            crate::SimSource::new(crate::sim::SimConfig {
                model,
                ..Default::default()
            })
            .candidate()
            .open()
            .unwrap()
        };
        for (model, own, other) in [
            (Model::X5, Kit::P949, Kit::P3),
            (Model::F848, Kit::P3, Kit::P949),
        ] {
            let mut s = open(model);
            assert!(s.firmware_state(&set(own)).is_ok(), "{model:?}");
            let e = s.update_fpgas(&set(other), &mut ()).unwrap_err();
            assert!(e.to_string().contains("are not for the"), "{e}");
            assert!(s.download_os(&set(other), &mut ()).is_err());
        }
    }

    #[test]
    fn buffer_lines_read_as_lines_scanned_since_scan() {
        // 20 lines wanted after 40 read, of a 200-line window.
        assert_eq!(scanned(60, 40, 20, 200), Scanned::Ready);
        assert_eq!(scanned(59, 40, 20, 200), Scanned::Short);
        assert_eq!(scanned(40, 40, 20, 200), Scanned::Short);
        // Fewer than already read, or more than the window holds: not that counter.
        assert_eq!(scanned(30, 40, 20, 200), Scanned::Inconsistent);
        assert_eq!(scanned(242, 40, 20, 200), Scanned::Inconsistent);
        // The 848 counts one line past the window at the end (hardware, 2026-12-08: 4078 of a
        // 4077-line window, after 4060 read).
        assert_eq!(scanned(201, 40, 20, 200), Scanned::Ready);
        assert_eq!(scanned(4078, 4060, 16, 4077), Scanned::Ready);
        assert_eq!(scanned(8153, 8140, 11, 8152), Scanned::Ready);
        // The 16-bit counter wraps on windows of more than 65535 lines.
        assert_eq!(scanned(4, 65530, 10, 70000), Scanned::Ready);
        assert_eq!(scanned(3, 65530, 10, 70000), Scanned::Short);
    }

    #[test]
    fn native_6x6_is_3200() {
        let p = plan_scan(
            &ScanRequest::whole_frame(frame("60x60")),
            &Calibration::DEFAULT,
        )
        .unwrap();
        assert_eq!(p.take, 1);
        assert_eq!(p.dpi, 3200.0);
        assert_eq!(p.width, 7992);
    }

    #[test]
    fn zoom_to_centered_6x6_image() {
        let f = frame("60x60");
        let mut r = ScanRequest::whole_frame(f);
        r.zoom_to_crop = true;
        r.crop_width = 5.7;
        r.crop_left = (f.width_mode1 - 5.7) / 2.0;
        r.crop_height = 5.7;
        let p = plan_scan(&r, &Calibration::DEFAULT).unwrap();
        assert!((p.dpi - 3561.0).abs() < 2.0, "{}", p.dpi);
        assert!(p.width >= 7980);
    }

    #[test]
    fn a_detail_keeps_its_scans_optics_and_lines_up_with_it() {
        let f = frame("60x60");
        let mut r = ScanRequest::whole_frame(f);
        r.zoom_to_crop = true;
        r.crop_width = 5.7;
        r.crop_left = (f.width_mode1 - 5.7) / 2.0;
        r.crop_height = 5.7;
        r.autofocus = true;
        r.focus_line_cm = Some(3.0);
        let cal = Calibration::DEFAULT;
        let job = plan_scan(&r, &cal).unwrap();
        // A small area off the optical axis: zoomed to itself it would be refused or zoom further.
        let area = (r.crop_left + 0.2, 1.0, 0.4, 0.3);
        let d = r.detail(area, &cal).unwrap();
        let p = plan_scan(&d, &cal).unwrap();
        assert_eq!(
            (p.field_width_cm, p.take, p.dpi, p.optic_pos, p.ccd_pos),
            (
                job.field_width_cm,
                job.take,
                job.dpi,
                job.optic_pos,
                job.ccd_pos
            )
        );
        // Its pixels are the scan's pixels: 0.2 cm in from the crop's left edge.
        let px_per_cm = job.dpi / 2.54;
        assert_eq!(p.x, job.x + (0.2 * px_per_cm).round() as u32);
        assert_eq!(p.width, (0.4 * px_per_cm).round() as u32);
        assert!(d.autofocus && d.focus_line_cm.is_none());
        // A preview of a frame ignores the field it is given.
        let mut pre = d.clone();
        pre.preview = true;
        assert_eq!(plan_scan(&pre, &cal).unwrap().field_width_cm, f.width_mode1);
    }

    #[test]
    fn off_center_zoom_is_rejected() {
        let f = frame("60x60");
        let mut r = ScanRequest::whole_frame(f);
        r.zoom_to_crop = true;
        r.crop_width = 3.0;
        r.crop_left = 0.0;
        assert!(plan_scan(&r, &Calibration::DEFAULT).is_err());
    }

    #[test]
    fn preview_uses_take_4() {
        let mut r = ScanRequest::whole_frame(frame("24x36"));
        r.preview = true;
        let p = plan_scan(&r, &Calibration::DEFAULT).unwrap();
        assert_eq!(p.take, 4);
        assert_eq!(p.dpi, 1575.0);
    }
}
