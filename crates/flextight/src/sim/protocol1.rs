//! A simulated Photo, Precision or Progression: the ten-command scanners
//! (docs/re/protocol-1-scanners.md). Like [`super::Sim848`] it mirrors what the driver expects
//! from the reverse engineering, so it cannot prove the driver matches a real scanner. It
//! refuses what the real firmware refuses, and everything that would change its flash.

use std::time::{Duration, Instant};

use flextight_transport::{DataPhase, Result, ScsiDevice, Sense, TransportError};

use super::{FilmModel, Injected, SimConfig, SimFaults, SimSpeed, pace, test_chart, timing};
use crate::calib_cache::{Clock, SystemClock};
use crate::firmware::{self, Kit, MICROCODE_LEN};
use crate::model::{Model, f848};
use crate::optics::Calibration;
use crate::protocol1::{CODE_ENTRY, CODE_SEGMENT, FLASH_COPIES, FLASH_LEN, SIMULATED, Window};

/// Lines the firmware scans past the window's and the color gap's.
const EXTRA_LINES: u32 = 4;

/// Bytes of line data a Photo delivers in a second, the same at takes 1, 2 and 4.
const THROUGHPUT: f64 = 506_000.0;

/// How the scanner moves on after the last dark line and the last white line (dtp 3051 to 34e1).
#[derive(Clone, Copy, Debug)]
pub struct Moves {
    /// Until the status says busy: the firmware has to notice that the line was read.
    pub notice: Duration,
    /// Until the move is done, counted from the last line. A READ gets an old line until then.
    pub done: Duration,
    /// The light is still weak this long after the move to the white position.
    pub settle: Duration,
    /// Until the drum is home and the status says ready again, counted from the end of a scan.
    pub stop: Duration,
}

impl Moves {
    /// For a simulator that runs without waits: just enough to see that the driver asks.
    const INSTANT: Moves = Moves {
        notice: Duration::from_millis(50),
        done: Duration::from_millis(300),
        settle: Duration::from_millis(100),
        stop: Duration::ZERO,
    };
}

impl Default for Moves {
    /// As a real Photo at 1600 dpi (#851). It took 1.0 to 4.0 s after the dark lines, 2.3 to
    /// 4.5 s after the white ones and 3 to 6 s to stop. `notice` and `settle` are guesses: the
    /// driver's pauses hide them.
    fn default() -> Moves {
        Moves {
            done: Duration::from_millis(2750),
            stop: Duration::from_millis(3000),
            ..Moves::INSTANT
        }
    }
}

pub struct SimProtocol1 {
    model: Model,
    film: FilmModel,
    /// The firmware runs; otherwise the boot loader waits for it.
    running: bool,
    /// The firmware file as far as it has arrived, and how many bytes did.
    code: Vec<u8>,
    received: usize,
    window: Option<Window>,
    /// Lines read since the window: dark, then white, then image.
    line: u32,
    dark_level: u16,
    white_level: u16,
    /// How the scanner moves between the kinds of lines, whatever the speed. None: as a real one,
    /// at the speed.
    pub moves: Option<Moves>,
    /// When the last such move began.
    moved: Option<Duration>,
    /// When the last scan was stopped.
    stopped: Option<Duration>,
    /// The time the moves go by.
    pub clock: Box<dyn Clock>,
    /// Somebody presses the scanner's button after this many lines.
    pub button_after: Option<u32>,
    /// The scanner loses power for a moment after this many lines.
    pub restart_after: Option<u32>,
    /// Looks like a real scanner to the driver.
    pub poses_as_real: bool,
    /// How much the dark level grows over 1000 lines, as a share of itself.
    pub dark_drift: f32,
    /// The white lines see no light.
    pub lamp_broken: bool,
    /// The user's and the factory's flash record.
    pub flash: [Vec<u8>; 2],
    /// Opcodes received, for tests.
    pub log: Vec<u8>,
    pub speed: SimSpeed,
    pub faults: SimFaults,
    busy_until: Option<Instant>,
}

impl SimProtocol1 {
    pub const SERIAL: &str = "SIM0000001";

    /// `model` with its firmware running and the test chart on the film.
    pub fn new(model: Model) -> SimProtocol1 {
        let record = flash_record(model);
        SimProtocol1 {
            model,
            film: FilmModel::new(test_chart),
            running: true,
            code: vec![0; MICROCODE_LEN],
            received: 0,
            window: None,
            line: 0,
            dark_level: 250,
            white_level: 15000,
            moves: None,
            moved: None,
            stopped: None,
            clock: Box::new(SystemClock::new()),
            button_after: None,
            restart_after: None,
            poses_as_real: false,
            dark_drift: 0.0,
            lamp_broken: false,
            flash: [record.clone(), record],
            log: Vec::new(),
            speed: SimSpeed::default(),
            faults: SimFaults::default(),
            busy_until: None,
        }
    }

    /// Just turned on: the boot loader waits for the firmware.
    pub fn cold(model: Model) -> SimProtocol1 {
        SimProtocol1 {
            running: false,
            ..SimProtocol1::new(model)
        }
    }

    pub(super) fn from_config(c: &SimConfig) -> SimProtocol1 {
        SimProtocol1 {
            film: c.film(),
            running: !c.cold_start,
            speed: c.speed.clone(),
            faults: c.faults.clone(),
            ..SimProtocol1::new(c.model)
        }
    }

    fn inquiry(&self) -> [u8; 96] {
        // The loader's revision is a real one for the Photo only.
        let (revision, loader, family) = match Kit::of(self.model) {
            Kit::Photo => (b"M414", b"L400", 1),
            Kit::Precision => (b"M333", b"L300", 0),
            _ => (b"M532", b"L300", 2),
        };
        let mut b = [0u8; 96];
        b[0] = 6;
        b[8..16].copy_from_slice(b"Imacon  ");
        b[16..32].fill(b' ');
        let product = if self.running {
            b[32..36].copy_from_slice(revision);
            b[48] = u8::from(self.model.ccd().pixels == f848::CCD_PIXELS);
            self.model.product()
        } else {
            b[32..36].copy_from_slice(loader);
            b[59] = family;
            "SCSI Loader"
        };
        b[16..16 + product.len()].copy_from_slice(product.as_bytes());
        if !self.poses_as_real {
            b[96 - SIMULATED.len()..].copy_from_slice(SIMULATED);
        }
        b
    }

    /// WRITE BUFFER: the download and its start.
    fn write_buffer(&mut self, d: &[u8]) -> Result<usize> {
        let Some((header, data)) = d.split_at_checked(10) else {
            return Err(refused());
        };
        let segment = u16::from_be_bytes([header[1], header[2]]);
        let offset = u16::from_be_bytes([header[3], header[4]]);
        match header[0] {
            0 if (segment, offset) == CODE_ENTRY && data.is_empty() => {
                // A scanner that jumps into half a program, or another scanner's, hangs.
                let complete = self.received == MICROCODE_LEN;
                if complete && firmware::check_microcode(Kit::of(self.model), &self.code).is_ok() {
                    self.running = true;
                } else {
                    self.faults.stall();
                }
            }
            1 if segment >= CODE_SEGMENT && !self.running => {
                let at = usize::from(segment - CODE_SEGMENT) * 16 + usize::from(offset);
                let into = self.code.get_mut(at..at + data.len()).ok_or_else(refused)?;
                into.copy_from_slice(data);
                self.received += data.len();
            }
            command => {
                log::error!("sim: WRITE BUFFER command {command:#04x} could change the scanner");
                return Err(refused());
            }
        }
        Ok(d.len())
    }

    /// How it moves at the speed of now, which can change while it runs.
    pub(crate) fn moves_now(&self) -> Moves {
        if let Some(moves) = self.moves {
            return moves;
        }
        if self.speed.get() <= 0.0 {
            return Moves::INSTANT;
        }
        let real = Moves::default();
        Moves {
            notice: self.speed.wall(real.notice),
            done: self.speed.wall(real.done),
            settle: self.speed.wall(real.settle),
            stop: self.speed.wall(real.stop),
        }
    }

    /// Time since the last move began, while it is not over yet.
    fn moving(&self) -> Option<Duration> {
        let since = self.clock.now().saturating_sub(self.moved?);
        (since < self.moves_now().done).then_some(since)
    }

    /// The drum still goes home after a scan.
    fn stopping(&self) -> bool {
        self.stopped
            .is_some_and(|t| self.clock.now().saturating_sub(t) < self.moves_now().stop)
    }

    /// The next line of the scan into `out`, or None when there is none to read yet, or any more.
    fn read_line(&mut self, w: Window, out: &mut [u8]) -> Result<Option<usize>> {
        let ccd = self.model.ccd();
        let take = u32::from(w.take);
        let (dark, white) = (u32::from(w.dark_lines), u32::from(w.white_lines));
        let (reference, full) = (ccd.reference / take, ccd.pixels / take);
        let pixels = (out.len() / 6) as u32;
        if !out.len().is_multiple_of(6) || w.x + pixels > reference + full {
            return Err(refused());
        }
        if self.restart_after.is_some_and(|n| self.line >= n) {
            self.running = false;
            self.window = None;
            return Err(refused());
        }
        if self.button_after.is_some_and(|n| self.line >= n) {
            return Err(refused());
        }
        // Until a move is done, the last line comes again.
        let old = self.moving().is_some();
        let line = self.line - u32::from(old);
        let gap = u32::from(w.gap);
        if line >= dark + white + w.lines + 2 * gap + EXTRA_LINES {
            return Ok(None);
        }
        let moves = self.moves_now();
        let weak = line >= dark
            && line < dark + white
            && self
                .moved
                .is_some_and(|t| self.clock.now().saturating_sub(t) < moves.done + moves.settle);
        if !old {
            self.line += 1;
            if self.line == dark || self.line == dark + white {
                self.moved = Some(self.clock.now());
            }
        }
        let image = line.checked_sub(dark + white);
        let dpi = w.resolution as f32 / 10000.0;
        let drift = 1.0 + self.dark_drift * line as f32 / 1000.0;
        let dark_level = f32::from(self.dark_level) * drift;
        let lit = line >= dark && !(self.lamp_broken && image.is_none());
        for (i, sample) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let (px, c) = (w.x + i as u32 / 3, i % 3);
            let v = match px.checked_sub(reference) {
                Some(px) if lit => {
                    let light = image.map_or(if weak { 0.3 } else { 1.0 }, |n| {
                        // The B row sees film line n, G line n - gap, R line n - 2 gap.
                        let y = (w.y + n) as f32 - (2 - c as u32) as f32 * gap as f32;
                        let x = if self.model.mirrored() {
                            full - 1 - px
                        } else {
                            px
                        };
                        let cm = 2.54 / dpi;
                        self.film.at(x as f32 * cm, y.max(0.0) * cm, c)
                    });
                    // Mild vignetting so flat-field correction matters.
                    let pos = px as f32 / full as f32 - 0.5;
                    let white = f32::from(self.white_level) * (1.0 - 0.3 * pos * pos);
                    dark_level + (white - f32::from(self.dark_level)) * light
                }
                _ => dark_level,
            };
            *sample = (v.round().clamp(0.0, 16383.0) as u16).to_le_bytes();
        }
        Ok(Some(out.len()))
    }

    fn respond(&mut self, cdb: &[u8], data: DataPhase<'_>) -> Result<usize> {
        match (cdb[0], data) {
            (0x12, DataPhase::In(buf)) => Ok(fill(buf, &self.inquiry())),
            (0x3B, DataPhase::Out(d)) => self.write_buffer(d),
            // The boot loader knows no more.
            _ if !self.running => Err(refused()),
            (0x00, _) => Ok(0),
            (0xDF, DataPhase::In(buf)) => {
                let busy =
                    self.stopping() || self.moving().is_some_and(|t| t >= self.moves_now().notice);
                Ok(fill(buf, &[u8::from(busy) * 8, 0]))
            }
            (0x24, DataPhase::Out(d)) => {
                let w = Window::decode(d).ok_or_else(refused)?;
                self.line = 0;
                self.moved = None;
                self.window = if w.lines == 0 {
                    if self.window.is_some() {
                        self.stopped = Some(self.clock.now());
                    }
                    None
                } else if self.model.ccd().takes.contains(&w.take) && w.width > 0 {
                    Some(w)
                } else {
                    return Err(refused());
                };
                Ok(d.len())
            }
            (0x28, DataPhase::In(buf)) => {
                let line = match self.window {
                    Some(w) => self.read_line(w, buf)?,
                    None => None,
                };
                match line {
                    Some(n) => Ok(n),
                    // How the firmware says so depends on the host system named in byte 4.
                    None if matches!(cdb[4], 30 | 40 | 50 | 95) => Ok(fill(buf, &[0xFF; 10])),
                    None => Err(TransportError::Busy),
                }
            }
            (0x3C, DataPhase::In(buf)) => {
                let segment = u16::from_be_bytes([cdb[2], cdb[3]]);
                let at = usize::from(u16::from_be_bytes([cdb[4], cdb[5]]));
                let copy = FLASH_COPIES.iter().position(|s| *s == segment);
                let record = copy
                    .and_then(|i| self.flash[i].get(at..))
                    .ok_or_else(refused)?;
                Ok(fill(buf, record))
            }
            (op, _) => {
                log::warn!("sim: the {} has no command {op:#04x}", self.model.name());
                Err(refused())
            }
        }
    }

    /// Modeled duration of a command, at 1x.
    fn cost(&self, cdb: &[u8]) -> Duration {
        match cdb[0] {
            0x24 => timing::SCAN_START,
            0x28 if self.window.is_some() => {
                let bytes = u32::from_be_bytes([0, cdb[6], cdb[7], cdb[8]]);
                Duration::from_secs_f64(f64::from(bytes) / THROUGHPUT)
            }
            _ => Duration::ZERO,
        }
    }
}

impl ScsiDevice for SimProtocol1 {
    fn execute(&mut self, cdb: &[u8], data: DataPhase<'_>, timeout: Duration) -> Result<usize> {
        let start = Instant::now();
        self.log.push(cdb[0]);
        let image = self
            .window
            .is_some_and(|w| self.line >= u32::from(w.dark_lines + w.white_lines));
        let (cost, answer) = match self.faults.inject(cdb[0], image) {
            None => (self.cost(cdb), self.respond(cdb, data)),
            Some(Injected::Disconnected) => {
                return Err(TransportError::Disconnected("simulated unplug".into()));
            }
            Some(Injected::Timeout) => (
                timeout,
                Err(TransportError::Timeout(format!(
                    "command {:02x} after {timeout:?} (simulated)",
                    cdb[0]
                ))),
            ),
            Some(Injected::BusyPoll) => match data {
                DataPhase::In(buf) => (Duration::ZERO, Ok(fill(buf, &[8, 0]))),
                _ => (Duration::ZERO, Err(TransportError::Busy)),
            },
            // It has no sense data to send.
            Some(Injected::Sense(_)) => (Duration::ZERO, Err(refused())),
            Some(Injected::Busy | Injected::NotReady) => {
                (timing::READ_OVERHEAD, Err(TransportError::Busy))
            }
        };
        pace(&self.speed, &mut self.busy_until, start, cost);
        answer
    }
}

/// Copies `from` into the start of `to`: the bytes moved.
fn fill(to: &mut [u8], from: &[u8]) -> usize {
    let n = to.len().min(from.len());
    to[..n].copy_from_slice(&from[..n]);
    n
}

/// A command the scanner does not take. Its REQUEST SENSE is always empty.
fn refused() -> TransportError {
    TransportError::CheckCondition(Sense { raw: vec![0; 18] })
}

/// The flash record of a calibrated `model`: FlexColor's defaults, the drum a little off them as
/// on a real scanner.
fn flash_record(model: Model) -> Vec<u8> {
    let cal = Calibration::for_model(model);
    let mut slots = [[0u32; 3]; 20];
    slots[0][2] = cal.drum_start_long + 100;
    slots[1][2] = cal.drum_start + 100;
    slots[15][2] = cal.x_center;
    for (slot, (ccd, optic)) in [3, 16, 7, 18].into_iter().zip(cal.points) {
        slots[slot] = [ccd, optic, 0];
    }
    for (slot, dpi) in [3, 16, 7, 18]
        .into_iter()
        .zip(Calibration::flash_dpi(model))
    {
        slots[slot][2] = dpi;
    }
    let mut b = vec![0; FLASH_LEN];
    b[0x2C..0x37].copy_from_slice(b"IMACON    \0");
    b[0x37..0x41].copy_from_slice(SimProtocol1::SERIAL.as_bytes());
    for (i, [ccd, optic, drum]) in slots.into_iter().enumerate() {
        let text = format!("{ccd:7},{optic:7},{drum:7},");
        b[0x42 + 24 * i..][..24].copy_from_slice(text.as_bytes());
    }
    b
}
