//! The older SCSI scanners: Photo, Precision and Progression (docs/re/protocol-1-scanners.md).
//!
//! They accept ten commands. One SET WINDOW runs a whole scan, and the host then only reads
//! lines: dark, white, image. Their firmware is lost at power-off, so the host sends it each
//! time.
//!
//! UNVERIFIED ON HARDWARE. Every step follows FlexColor 4.0.3 and the firmware images. The
//! scanner's flash holds its factory calibration and its firmware has commands that erase it:
//! [`write_buffer`] cannot build them, and nothing else here writes to the scanner.

use std::collections::VecDeque;
use std::ops::Range;
use std::time::Duration;

use flextight_transport::TransportError;
use log::{debug, info, warn};

use crate::calibration::{DARK_BROKEN_MIN, DarkRange, Gains, central_peak};
use crate::calibration::{dark_average, white_average};
use crate::cdb::{self, Cdb, Dir};
use crate::firmware::{self, Kit};
use crate::focus::FocusUse;
use crate::lines::LineAssembler;
use crate::model::{Inquiry, Model, Protocol, f848};
use crate::optics::Calibration;
use crate::retry::{self, RetryPolicy};
use crate::scanner::{
    CalibrationUse, LAMP_WARM_UP, Observer, STOP_WAIT, ScanInfo, ScanPlan, ScanRequest, Scanner,
    TIMEOUT, unix_now,
};
use crate::{Error, Result};

/// Every command the firmware accepts.
const COMMANDS: [u8; 10] = [0x00, 0x03, 0x08, 0x12, 0x24, 0x25, 0x28, 0x3B, 0x3C, 0xDF];

pub(crate) const DARK_LINES: u16 = 180;
pub(crate) const WHITE_LINES: u16 = 50;
/// Lamp off after this many minutes, the firmware's own default.
const LAMP_OFF_MIN: u8 = 15;
/// The window's drum position is this far before the calibrated one.
const DRUM_LEAD: u32 = 1300;
/// How long the scanner may take for the next image line. It scans ahead into its own memory.
const LINE_WAIT: Duration = Duration::from_secs(30);
/// The brightest white sample is about 15000 in a working scanner. Below this, no light reached
/// the sensor.
const WHITE_BROKEN_MAX: u16 = 1000;

/// FlexColor waits 330 ticks of 17 ms after it starts the firmware.
const START_WAIT: Duration = Duration::from_millis(330 * 17);
const START_LIMIT: Duration = Duration::from_secs(30);
/// Where the firmware file goes in the scanner's memory, and its entry point.
pub(crate) const CODE_SEGMENT: u16 = 0x3000;
pub(crate) const CODE_ENTRY: (u16, u16) = (0x3001, 0x000E);

/// Real-mode segments of the two flash records, the user's and the factory's.
pub(crate) const FLASH_COPIES: [u16; 2] = [0xE000, 0xD800];
pub(crate) const FLASH_LEN: usize = 0x400;

/// Refuses a command that a protocol 1 scanner does not know, before it is sent.
pub(crate) fn check_command(model: Model, c: &Cdb) -> Result<()> {
    if model.protocol() == Protocol::One && !COMMANDS.contains(&c.bytes[0]) {
        return Err(Error::Unsupported(format!(
            "the {} has no command {:02x}",
            model.name(),
            c.bytes[0]
        )));
    }
    Ok(())
}

/// The Photo sees the film from the other side.
pub(crate) fn mirrored(model: Model) -> bool {
    model == Model::Photo
}

/// READ of one line. Byte 4 names the host system (0x51, as FlexColor on a Mac): with it the
/// scanner answers BUSY when no line is ready, instead of a short reply that could pass for data.
fn read_line(bytes: usize) -> Cdb {
    let n = (bytes as u32).to_be_bytes();
    Cdb {
        bytes: vec![0x28, 0, 0, 0, 0x51, 0, n[1], n[2], n[3], 0],
        dir: Dir::In(bytes),
    }
}

/// READ BUFFER of the scanner's memory.
fn read_memory(segment: u16, offset: u16, bytes: usize) -> Cdb {
    let (s, o) = (segment.to_be_bytes(), offset.to_be_bytes());
    let n = (bytes as u32).to_be_bytes();
    Cdb {
        bytes: vec![0x3C, 0, s[0], s[1], o[0], o[1], n[1], n[2], n[3], 0],
        dir: Dir::In(bytes),
    }
}

/// What a WRITE BUFFER may do. The firmware also has commands that write and erase flash
/// (0x10 to 0x50); they are left out so that they cannot be sent.
#[derive(Clone, Copy, Debug)]
enum Write<'a> {
    /// Copy into memory, which power-off clears.
    Memory(&'a [u8]),
    /// Jump to the address.
    Run,
}

/// WRITE BUFFER and its payload: a 10-byte header, then the data.
fn write_buffer(what: Write, segment: u16, offset: u16) -> (Cdb, Vec<u8>) {
    let (command, data) = match what {
        Write::Run => (0, &[][..]),
        Write::Memory(d) => (1, d),
    };
    let (s, o) = (segment.to_be_bytes(), offset.to_be_bytes());
    let mut payload = vec![command, s[0], s[1], o[0], o[1], 0, 0, 0, 0, 0];
    payload.extend_from_slice(data);
    let n = (payload.len() as u32).to_be_bytes();
    let cdb = Cdb {
        bytes: vec![0x3B, 1, 0, 0, 0, 0, n[1], n[2], n[3], 0],
        dir: Dir::Out(payload.len()),
    };
    (cdb, payload)
}

/// The SET WINDOW payload (`SendSCSISetWindow` 7027fd20), big-endian unlike protocol 2's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Window {
    /// Resolution in 1/10000 dpi.
    pub resolution: u32,
    /// First sensor pixel, dark reference pixels counted; 0 to read from the line's start.
    pub x: u32,
    pub y: u32,
    /// Image width in pixels, and image lines: the firmware adds the color gap's lines itself.
    pub width: u32,
    pub lines: u32,
    /// Byte 31: 1 on the Photo.
    pub kind: u8,
    pub take: u8,
    pub white_lines: u16,
    pub dark_lines: u16,
    pub gap: u16,
    pub ccd_pos: u32,
    pub optic_pos: u32,
    pub drum_pos: u32,
}

impl Window {
    pub const LEN: usize = 0x54;

    /// The window that stops a scan (`StopScan` sends it twice): zero lines.
    fn stop(model: Model) -> Window {
        Window {
            kind: u8::from(model == Model::Photo),
            ..Window::default()
        }
    }

    pub fn encode(&self) -> [u8; Window::LEN] {
        let mut b = [0u8; Window::LEN];
        b[7] = (Window::LEN - 8) as u8;
        for (at, v) in [
            (0x0A, self.resolution),
            (0x0E, self.x),
            (0x12, self.y),
            (0x16, self.width),
            (0x1A, self.lines),
            (0x38, self.ccd_pos),
            (0x3C, self.optic_pos),
            (0x40, self.drum_pos),
        ] {
            b[at..at + 4].copy_from_slice(&v.to_be_bytes());
        }
        for (at, v) in [
            (0x32, u16::from(self.take)),
            (0x34, self.white_lines + self.dark_lines),
            (0x36, self.gap),
            // Mode 2: the fields from 0x48 on count.
            (0x46, 2),
            (0x52, self.dark_lines),
        ] {
            b[at..at + 2].copy_from_slice(&v.to_be_bytes());
        }
        b[0x31] = self.kind;
        b[0x4A] = LAMP_OFF_MIN;
        // 0x4B, the power-off time, stays 0: never. 0x4C, a forced light level, stays automatic.
        b[0x4D] = 1;
        b
    }

    pub fn decode(b: &[u8]) -> Option<Window> {
        if b.len() != Window::LEN || usize::from(b[7]) != Window::LEN - 8 {
            return None;
        }
        let long = |at: usize| u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
        let short = |at: usize| u16::from_be_bytes([b[at], b[at + 1]]);
        let dark_lines = short(0x52);
        Some(Window {
            resolution: long(0x0A),
            x: long(0x0E),
            y: long(0x12),
            width: long(0x16),
            lines: long(0x1A),
            kind: b[0x31],
            take: b[0x33],
            white_lines: short(0x34).checked_sub(dark_lines)?,
            dark_lines,
            gap: short(0x36),
            ccd_pos: long(0x38),
            optic_pos: long(0x3C),
            drum_pos: long(0x40),
        })
    }
}

/// The lines of one scan: the window that asks for them and how they are laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layout {
    window: Window,
    /// Pixels before the image in every line that is read.
    lead: u32,
}

impl Layout {
    /// `StartScanSetup` (70282270). A `plan`'s x counts from the frame's left edge on the film.
    fn new(model: Model, plan: &ScanPlan) -> Layout {
        let ccd = model.ccd();
        let take = u32::from(plan.take);
        let x = if mirrored(model) {
            (ccd.pixels / take).saturating_sub(plan.x + plan.width)
        } else {
            plan.x
        } + ccd.reference / take;
        // At takes 1 and 2 lines are read from the sensor's start, for the reference pixels.
        let follows_dark = plan.take < 3;
        Layout {
            lead: if follows_dark { x } else { 0 },
            window: Window {
                resolution: (f64::from(plan.take_one_dpi) * 10000.0 / f64::from(take)) as u32,
                x: if follows_dark { 0 } else { x },
                y: plan.y,
                width: plan.width,
                lines: plan.lines,
                kind: u8::from(model == Model::Photo),
                take: plan.take,
                white_lines: WHITE_LINES,
                dark_lines: DARK_LINES,
                gap: (ccd.gap / take) as u16,
                ccd_pos: plan.ccd_pos,
                optic_pos: plan.optic_pos,
                drum_pos: plan.drum_pos.saturating_sub(DRUM_LEAD),
            },
        }
    }

    fn samples(&self) -> usize {
        ((self.lead + self.window.width) * 3) as usize
    }
}

/// Follows the dark level through a scan with the reference pixels (`CollectDarkAverage`
/// 70276620, `TempCompDarkFactor` 70283360): the mean of the last 200 lines against that of the
/// first 200, from line 300 on. Takes 1 and 2 only, whose lines include those pixels.
struct DarkDrift {
    reference: Range<usize>,
    sums: VecDeque<u32>,
    sum: u64,
    first: Option<u64>,
    seen: u32,
}

impl DarkDrift {
    const LINES: usize = 200;
    const FROM: u32 = 300;

    fn new(model: Model, take: u8) -> Option<DarkDrift> {
        let take = usize::from(take);
        if take > 2 {
            return None;
        }
        let from = if model.ccd().reference == 24 { 8 } else { 6 } / take * 3;
        Some(DarkDrift {
            reference: from..from + 8 / take * 3,
            sums: VecDeque::with_capacity(DarkDrift::LINES + 1),
            sum: 0,
            first: None,
            seen: 0,
        })
    }

    /// Takes in a raw line and gives the dark level's factor for it.
    fn push(&mut self, raw: &[u16]) -> f32 {
        let line: u32 = raw
            .get(self.reference.clone())
            .map_or(0, |r| r.iter().copied().map(u32::from).sum());
        self.sums.push_back(line);
        self.sum += u64::from(line);
        if self.sums.len() > DarkDrift::LINES {
            self.sum -= u64::from(self.sums.pop_front().unwrap_or(0));
        }
        self.seen += 1;
        if self.sums.len() == DarkDrift::LINES && self.first.is_none() {
            self.first = Some(self.sum);
        }
        match self.first {
            Some(first) if first > 0 && self.seen >= DarkDrift::FROM => {
                self.sum as f32 / first as f32
            }
            _ => 1.0,
        }
    }
}

/// The flash record (`ReadFlashPositions` 7027c440).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Flash {
    serial: String,
    /// CCD, optic and drum (or resolution) of the 20 slots.
    slots: [[u32; 3]; 20],
}

impl Flash {
    const SIGNATURE: Range<usize> = 0x2C..0x37;

    fn parse(b: &[u8]) -> Option<Flash> {
        if b.get(Flash::SIGNATURE)? != b"IMACON    \0" {
            return None;
        }
        let text = |r: Range<usize>| -> String {
            String::from_utf8_lossy(b.get(r).unwrap_or_default())
                .trim_matches(['\0', ' '])
                .to_owned()
        };
        let mut slots = [[0; 3]; 20];
        for (i, slot) in slots.iter_mut().enumerate() {
            let at = 0x42 + 24 * i;
            for (v, part) in slot.iter_mut().zip(text(at..at + 24).split(',')) {
                *v = part.trim().parse().unwrap_or(0);
            }
        }
        Some(Flash {
            serial: text(0x37..0x42),
            slots,
        })
    }

    /// The calibration of `model`. A value no such scanner could have is replaced by
    /// FlexColor's default, because the scanner drives its motors to these positions.
    fn calibration(&self, model: Model) -> Calibration {
        let default = Calibration::for_model(model);
        let drum = |slot: usize, default: u32| {
            let v = self.slots[slot][2];
            if (default / 2..=default * 2).contains(&v) {
                v
            } else {
                warn!("the drum position {v} in the scanner looks wrong; using {default}");
                default
            }
        };
        let mut cal = Calibration {
            points: [3, 16, 7, 18].map(|i: usize| (self.slots[i][0], self.slots[i][1])),
            drum_start: drum(1, default.drum_start),
            ..default
        };
        if model == Model::Photo {
            cal.points = default.points;
            cal.drum_start_long = drum(0, default.drum_start_long);
        } else if !cal.plausible() {
            warn!("the scanner's lens positions look wrong: {:?}", cal.points);
            cal.points = default.points;
        }
        cal
    }
}

/// Refuses a sensor other than the one the model is known to have (INQUIRY byte 48 bit 0).
pub(crate) fn check_sensor(model: Model, inquiry: &Inquiry) -> Result<()> {
    let nine_um = inquiry.raw.get(48).is_some_and(|b| b & 1 != 0);
    if nine_um != (model.ccd().pixels == f848::CCD_PIXELS) {
        return Err(Error::Unsupported(format!(
            "this {} has a sensor that Flexdrum does not know",
            model.name()
        )));
    }
    Ok(())
}

impl Scanner {
    /// The scanner's firmware is not running.
    fn code_missing(&self) -> Error {
        Error::Firmware(format!(
            "the {} needs its firmware from FlexColor each time it is turned on",
            self.model.name()
        ))
    }

    /// What has to be true before a protocol 1 scan starts.
    pub(crate) fn check_ready_one(&self) -> Result<()> {
        if self.needs_code() {
            return Err(self.code_missing());
        }
        Ok(())
    }

    /// Sends a protocol 1 scanner the firmware file of its [`firmware::Kit`] and starts it, in
    /// the scanner's memory only (`DownloadFirmware`, `WriteCodeNew`). The model can change:
    /// the boot loader knows only the family. Does nothing when the firmware runs already.
    pub fn load_code(&mut self, code: &[u8], obs: &mut dyn Observer) -> Result<()> {
        if !self.needs_code() {
            return Ok(());
        }
        firmware::check_microcode(Kit::of(self.model), code)?;
        info!("loading firmware into the {}", self.model.name());
        let total = code.len().div_ceil(firmware::CHUNK);
        for (i, chunk) in code.chunks(firmware::CHUNK).enumerate() {
            if obs.canceled() {
                return Err(Error::Canceled);
            }
            let segment = CODE_SEGMENT + (i * firmware::CHUNK / 16) as u16;
            let (cdb, payload) = write_buffer(Write::Memory(chunk), segment, 0);
            self.exec(&cdb, Some(&payload), TIMEOUT)?;
            obs.progress((i + 1) as f32 / total as f32, "Downloading firmware");
        }
        let (cdb, payload) = write_buffer(Write::Run, CODE_ENTRY.0, CODE_ENTRY.1);
        match self.exec(&cdb, Some(&payload), TIMEOUT) {
            // The boot loader is gone once the jump is made, so its answer may never come.
            Err(Error::NotResponding(e)) => debug!("no answer to the start command: {e}"),
            r => _ = r?,
        }
        let inquiry = self.with_clock(|s, clock| {
            clock.sleep(START_WAIT);
            RetryPolicy::poll(START_LIMIT).run(clock, obs, "starting the firmware", || {
                match s.exec(&cdb::inquiry(), None, TIMEOUT) {
                    Ok(raw) if raw.get(32).is_some_and(|&b| b != b'L') => Ok(Some(Inquiry { raw })),
                    // Still starting, or telling that it was reset.
                    Ok(_)
                    | Err(
                        Error::Transport(_) | Error::NotResponding(_) | Error::Scanner { .. },
                    ) => Ok(None),
                    Err(e) => Err(e),
                }
            })
        })?;
        self.identify(inquiry)?;
        info!("firmware {} runs", self.inquiry.revision());
        // It finds the drum's zero position first.
        self.wait_ready(obs, LAMP_WARM_UP)?;
        self.load_calibration()?;
        Ok(())
    }

    /// The serial number and calibration from the scanner's flash, the user's copy first.
    /// FlexColor's defaults when neither copy reads.
    pub(crate) fn load_calibration_one(&mut self) -> Result<Calibration> {
        self.check_ready_one()?;
        for segment in FLASH_COPIES {
            let record = self.exec_busy(
                &read_memory(segment, 0, FLASH_LEN),
                &(),
                retry::BUSY_FLOOR,
                "reading the scanner's calibration",
            )?;
            if let Some(flash) = Flash::parse(&record) {
                self.serial = flash.serial.clone();
                return Ok(flash.calibration(self.model));
            }
            warn!("no calibration in the scanner's flash at {segment:04x}");
        }
        warn!("using FlexColor's default calibration");
        Ok(Calibration::for_model(self.model))
    }

    /// Stops a scan: two windows of zero lines (`StopScan` 70283180). Sending one again after
    /// BUSY is safe, since it asks for nothing.
    pub(crate) fn stop_one(&mut self) -> Result<()> {
        let window = Window::stop(self.model).encode();
        for _ in 0..2 {
            self.with_clock(|s, clock| {
                RetryPolicy::busy(STOP_WAIT).run(clock, &(), "stopping the scan", || {
                    match s.exec(&set_window(), Some(&window), TIMEOUT) {
                        Ok(_) => Ok(Some(())),
                        Err(Error::Transport(TransportError::Busy)) => Ok(None),
                        Err(e) => Err(e),
                    }
                })
            })?;
        }
        Ok(())
    }

    /// Reads `count` lines one at a time, each `samples` long. The scanner may take
    /// [`LAMP_WARM_UP`] for the first, while it moves and sets the light.
    fn read_lines_one(
        &mut self,
        count: u32,
        samples: usize,
        obs: &dyn Observer,
        mut sink: impl FnMut(Vec<u16>) -> Result<()>,
    ) -> Result<()> {
        let cdb = read_line(samples * 2);
        for i in 0..count {
            if obs.canceled() {
                return Err(Error::Canceled);
            }
            let limit = if i == 0 { LAMP_WARM_UP } else { LINE_WAIT };
            let data = self.exec_busy(&cdb, obs, limit, "reading lines")?;
            if data.len() != samples * 2 {
                return Err(Error::Protocol(format!(
                    "a line of {} bytes instead of {}",
                    data.len(),
                    samples * 2
                )));
            }
            // 14-bit samples as they are: protocol 2 shifts them, this does not.
            let words = data.as_chunks::<2>().0;
            sink(words.iter().map(|b| u16::from_le_bytes(*b)).collect())?;
        }
        Ok(())
    }

    /// The scan from SET WINDOW to the last line. [`Scanner::settle`] stops the scanner after it.
    pub(crate) fn scan_started_one(
        &mut self,
        req: &ScanRequest,
        obs: &mut dyn Observer,
        plan: ScanPlan,
        started: &mut Option<ScanInfo>,
        on_line: &mut impl FnMut(&[u16]) -> Result<()>,
    ) -> Result<ScanInfo> {
        let layout = Layout::new(self.model, &plan);
        let samples = layout.samples();
        let scan_time = unix_now();
        obs.progress(0.0, "Calibrating");
        self.exec(&set_window(), Some(&layout.window.encode()), TIMEOUT)?;
        self.wait_ready(obs, LAMP_WARM_UP)?;

        let mut lines = Vec::new();
        self.read_lines_one(DARK_LINES.into(), samples, obs, |l| {
            lines.push(l);
            Ok(())
        })?;
        let dark = dark_average(&lines);
        // FlexColor does not check the dark level on these scanners; refuse only a broken one.
        let brightest = DarkRange::of(&dark, 0).max;
        if brightest >= DARK_BROKEN_MIN {
            return Err(Error::Protocol(format!(
                "dark calibration broken (max {brightest}): light reaches the CCD in the dark \
                 read, or the scanner has a fault"
            )));
        }
        lines.clear();
        self.read_lines_one(WHITE_LINES.into(), samples, obs, |l| {
            lines.push(l);
            Ok(())
        })?;
        let peak = lines.last().map_or(0, |l| central_peak(l));
        if peak < WHITE_BROKEN_MAX {
            return Err(Error::Protocol(format!(
                "white calibration broken (max {peak}): the lamp is off, or something blocks \
                 its light"
            )));
        }
        let white = white_average(&lines);
        let gains = Gains::new(dark, &white, req.white_target, f848::PEDESTAL);

        let info = self.scan_info(
            req,
            &plan,
            scan_time,
            FocusUse::Off,
            CalibrationUse {
                reused: false,
                age: Duration::ZERO,
                taken: scan_time,
            },
        );
        obs.started(&info);
        *started = Some(info.clone());

        let gap = u32::from(layout.window.gap);
        let mut asm = LineAssembler::new(gap, plan.width, 0, layout.lead, gains);
        let mut drift = DarkDrift::new(self.model, plan.take);
        let mirror = mirrored(self.model);
        self.read_lines_one(plan.lines + 2 * gap, samples, obs, |raw| {
            if let Some(d) = &mut drift {
                asm.set_dark_factor(d.push(&raw));
            }
            if let Some(mut line) = asm.push(&raw) {
                if mirror {
                    mirror_pixels(&mut line);
                }
                on_line(&line)?;
            }
            Ok(())
        })?;
        Ok(info)
    }
}

fn set_window() -> Cdb {
    Cdb {
        bytes: vec![0x24, 0, 0, 0, 0, 0, 0, 0, Window::LEN as u8, 0],
        dir: Dir::Out(Window::LEN),
    }
}

fn mirror_pixels(line: &mut [u16]) {
    line.as_chunks_mut::<3>().0.reverse();
}

#[cfg(test)]
#[path = "protocol1/tests.rs"]
mod tests;
