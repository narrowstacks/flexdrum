//! Simulated scanners: the 848 and the other protocol 2 scanners here, the older SCSI scanners in
//! [`SimProtocol1`]. They exist to exercise the
//! driver and the app without hardware; their behavior mirrors what the driver expects, so they
//! cannot prove the driver matches a real scanner.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use flextight_transport::{DataPhase, Result, ScsiDevice, Sense, TransportError};

use crate::cdb::Window;
use crate::model::{Model, Protocol, f848};
use crate::optics::Calibration;
use crate::pages;
use crate::scanner::COUNTER_OVERRUN;
use crate::usage::{self, ServiceRecord, UsageLog};

mod protocol1;

pub use protocol1::{Moves, SimProtocol1};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Idle,
    White,
    Dark,
    Image,
    /// Frame-id read: the CCD sees the holder's code strip (`ScanMode(2,0,1)`).
    FrameId,
    /// Focus sweep (SCAN 6, 8): one film line, both carriages 50 steps back per line read.
    Focus,
}

/// Transmission of the simulated film at a point (cm) for channel c, 0..1.
pub type Film = fn(x_cm: f32, y_cm: f32, c: usize) -> f32;

/// A color test chart: gradients plus a grid, so misregistered channels show up as fringes.
pub fn test_chart(x: f32, y: f32, c: usize) -> f32 {
    let grid = if (x * 4.0).fract() < 0.05 || (y * 4.0).fract() < 0.05 {
        0.1
    } else {
        1.0
    };
    let base = match c {
        0 => 0.15 + 0.7 * (x / 6.5).clamp(0.0, 1.0),
        1 => 0.15 + 0.7 * (y / 6.5).clamp(0.0, 1.0),
        _ => 0.15 + 0.7 * (0.5 + 0.5 * ((x + y) * 1.3).sin()),
    };
    base * grid
}

/// A linear RGB image the simulator can "scan" in place of the synthetic film: interleaved
/// samples on the scanner's 0..16383 scale, where 16383 is full transmission. A color negative
/// scan stays a color negative; a positive stays a positive.
#[derive(Clone, Debug)]
pub struct SimImage {
    pub width: usize,
    pub height: usize,
    /// RGB interleaved, row-major, `width * height * 3` samples.
    pub data: Arc<Vec<u16>>,
    /// Positive (slide) film: its unexposed base is dense, so the film around the image is dark.
    /// Negatives (the default) have a clear base, so the film around the image is bright.
    pub positive: bool,
}

impl SimImage {
    /// None when the dimensions are zero or `data` is not `width * height * 3` samples.
    pub fn new(width: usize, height: usize, data: Arc<Vec<u16>>) -> Option<SimImage> {
        (width > 0 && height > 0 && data.len() == width * height * 3).then_some(SimImage {
            width,
            height,
            data,
            positive: false,
        })
    }

    /// Marks the image as positive (slide) film, see [`SimImage::positive`].
    pub fn with_positive(mut self, positive: bool) -> SimImage {
        self.positive = positive;
        self
    }

    /// Transmission 0..1 per channel of the film base: the clearest film for a negative (a high
    /// percentile, so the orange mask of a color negative comes through), the densest for a
    /// positive. Samples at most about 100 000 pixels.
    fn film_base(&self) -> [f32; 3] {
        let n = self.width * self.height;
        let step = (n / 100_000).max(1);
        let mut base = [0.0; 3];
        for (c, b) in base.iter_mut().enumerate() {
            let mut v: Vec<u16> = (0..n).step_by(step).map(|i| self.data[i * 3 + c]).collect();
            v.sort_unstable();
            let q = if self.positive { 0.005 } else { 0.995 };
            let i = ((v.len() - 1) as f32 * q).round() as usize;
            *b = f32::from(v[i]) / 16383.0;
        }
        base
    }

    fn at(&self, x: usize, y: usize, c: usize) -> f32 {
        f32::from(self.data[(y * self.width + x) * 3 + c])
    }
}

/// A rectangle on the film, in cm from the film origin (frame left, aperture top).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FilmRect {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

/// A [`SimImage`] fitted into a frame area: scaled to fit keeping its aspect, centered.
#[derive(Clone, Debug)]
struct PlacedImage {
    image: SimImage,
    /// Transmission of the film base, shown on the film around the image.
    base: [f32; 3],
    /// Image origin on the film, cm.
    x0: f32,
    y0: f32,
    cm_per_px: f32,
}

impl PlacedImage {
    fn fit(image: SimImage, area: FilmRect) -> PlacedImage {
        let cm_per_px = (area.width / image.width as f32).min(area.height / image.height as f32);
        let (w, h) = (
            image.width as f32 * cm_per_px,
            image.height as f32 * cm_per_px,
        );
        PlacedImage {
            base: image.film_base(),
            x0: area.left + (area.width - w) / 2.0,
            y0: area.top + (area.height - h) / 2.0,
            cm_per_px,
            image,
        }
    }

    /// Transmission 0..1 of channel `c` at a film point (bilinear), None outside the image.
    fn transmission(&self, x_cm: f32, y_cm: f32, c: usize) -> Option<f32> {
        let (fx, fy) = (
            (x_cm - self.x0) / self.cm_per_px,
            (y_cm - self.y0) / self.cm_per_px,
        );
        let (w, h) = (self.image.width, self.image.height);
        if fx < 0.0 || fy < 0.0 || fx >= w as f32 || fy >= h as f32 {
            return None;
        }
        // Pixel centers sit at +0.5.
        let (u, v) = ((fx - 0.5).max(0.0), (fy - 0.5).max(0.0));
        let (xi, yi) = (u as usize, v as usize);
        let (x1, y1) = ((xi + 1).min(w - 1), (yi + 1).min(h - 1));
        let (tx, ty) = (u - xi as f32, v - yi as f32);
        let top = self.image.at(xi, yi, c) * (1.0 - tx) + self.image.at(x1, yi, c) * tx;
        let bottom = self.image.at(xi, y1, c) * (1.0 - tx) + self.image.at(x1, y1, c) * tx;
        Some(((top * (1.0 - ty) + bottom * ty) / 16383.0).clamp(0.0, 1.0))
    }
}

/// What a simulated scanner sees: the film model, or what replaces it.
#[derive(Clone, Debug)]
struct FilmModel {
    film: Film,
    /// Real image on the film in place of the film model inside its area.
    image: Option<PlacedImage>,
    /// Synthetic strip in place of the film model everywhere.
    strip: Option<SimStrip>,
}

impl FilmModel {
    fn new(film: Film) -> FilmModel {
        FilmModel {
            film,
            image: None,
            strip: None,
        }
    }

    /// Where an image goes: the 60x60 frame.
    fn image_area() -> FilmRect {
        let f = crate::frames::FRAMES_848
            .iter()
            .find(|f| f.name == "60x60")
            .expect("60x60 frame");
        FilmRect {
            left: 0.0,
            top: 0.0,
            width: f.width_mode1,
            height: f.height,
        }
    }

    /// Transmission at a point (cm) for channel `c`, 0..1.
    fn at(&self, x_cm: f32, y_cm: f32, c: usize) -> f32 {
        match (&self.strip, &self.image) {
            (Some(s), _) => s.transmission(x_cm, y_cm, c),
            // Around a real image the film is plain base, like a rebate.
            (None, Some(i)) => i.transmission(x_cm, y_cm, c).unwrap_or(i.base[c]),
            (None, None) => (self.film)(x_cm, y_cm, c),
        }
    }
}

/// Synthetic film in a holder, for frame detection: pictures on a strip of film base, the film
/// inside the holder's aperture (open light around it), the holder mask outside the aperture,
/// and the whole strip turned by a small skew.
#[derive(Clone, Debug, PartialEq)]
pub struct SimStrip {
    /// Picture areas on the film before the skew, cm.
    pub frames: Vec<FilmRect>,
    /// The film before the skew; the rest of the aperture is open light.
    pub film: FilmRect,
    /// The holder's opening; outside it the mask is opaque.
    pub aperture: FilmRect,
    /// Rotation of the film about its center, degrees, clockwise as the preview shows it.
    pub skew_deg: f32,
    /// Slide film: its unexposed base is dense. Otherwise a negative with a clear base.
    pub positive: bool,
    /// B&W film: equal channels and a neutral base.
    pub gray: bool,
    /// Frames (by index) left unexposed.
    pub blank: Vec<usize>,
    /// 35 mm perforations, and a DX edge code (part 1, part 2) along the left edge with the
    /// first picture's frame number ([`SimDx`]).
    pub dx: Option<SimDx>,
}

/// The DX film edge code a simulated 35 mm strip carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SimDx {
    pub part1: u8,
    pub part2: u8,
    /// Edge number of the first picture.
    pub first_frame: u8,
}

/// 35 mm film geometry across from the coded edge, cm (docs/roadmap/dx-barcode-reading.md):
/// DX data and clock tracks, perforations (4.75 mm pitch, 1.98 mm long).
const DX_DATA_CM: (f32, f32) = (0.005, 0.1);
const DX_CLOCK_CM: (f32, f32) = (0.1, 0.237);
const PERF_CM: (f32, f32) = (0.201, 0.48);
const PERF_PITCH_CM: f32 = 0.475;
const PERF_LEN_CM: f32 = 0.198;
const DX_MODULE_CM: f32 = 0.041;
const DX_PITCH_CM: f32 = 1.9;

impl SimDx {
    /// Clock and data modules of the code with frame `frame` (half frame `half`), start first:
    /// ISO 1007's 31-module layout (the decoder is `flexdrum_imaging::dx`).
    fn modules(&self, frame: u8, half: bool) -> ([bool; 31], [bool; 31]) {
        let mut data = [false; 31];
        let mut put = |at: usize, v: u8, n: usize| {
            for i in 0..n {
                data[at + i] = v >> (n - 1 - i) & 1 == 1;
            }
        };
        put(0, 0b10_1010, 6);
        put(6, self.part1, 7);
        put(14, self.part2, 4);
        put(18, frame & 63, 6);
        put(24, u8::from(half), 1);
        let ones = data[6..25].iter().filter(|b| **b).count();
        data[26] = ones % 2 == 1;
        data[28] = true;
        data[30] = true;
        let clock = std::array::from_fn(|i| !(5..28).contains(&i) || (i - 5) % 2 == 1);
        (clock, data)
    }

    /// Whether the film at `u` across from the coded edge and `v` along from the first
    /// picture's middle (cm) is a bar: one code per half frame, centered on each picture.
    fn bar(&self, u: f32, v: f32) -> bool {
        let data = (DX_DATA_CM.0..DX_DATA_CM.1).contains(&u);
        if !data && !(DX_CLOCK_CM.0..DX_CLOCK_CM.1).contains(&u) {
            return false;
        }
        let len = 31.0 * DX_MODULE_CM;
        let k = ((v + len / 2.0) / DX_PITCH_CM).floor();
        let i = ((v + len / 2.0 - k * DX_PITCH_CM) / DX_MODULE_CM).floor();
        if !(0.0..31.0).contains(&i) {
            return false;
        }
        let idx = 2 * i32::from(self.first_frame) + k as i32;
        if idx < 0 {
            return false;
        }
        let (clock, bits) = self.modules((idx / 2) as u8, idx % 2 == 1);
        if data {
            bits[i as usize]
        } else {
            clock[i as usize]
        }
    }
}

impl SimStrip {
    /// A strip by name, with the code of the holder it goes in: `35mm` (six 24x36 on the
    /// 24x36x6 holder), `120` (three 6x6 on the 60x60x3 holder), `645` (four 6x4.5 on that same
    /// holder) or `single` (one 6x7 on the 60x70 holder). Options follow after commas: `positive`, `bw`, `bwpos`, `skew=DEGREES`,
    /// `blank=INDEX`, `pitch=CM` (frame spacing), e.g. `35mm,positive,skew=1.5`.
    ///
    /// `35mm-rebate` is four 35 mm frames on the 60x170 holder, so the whole width of the film
    /// shows: perforations and, with `dx=PART1-PART2` (and `dxframe=N`, the first picture's
    /// edge number, default 1), a DX edge code along the left edge.
    pub fn parse(spec: &str) -> Option<(SimStrip, u16)> {
        let mut parts = spec.split(',').map(str::trim);
        let (frame, holder, film_w, size, count, pitch) = match parts.next()? {
            "35mm" => ("24x36x6", 0x770c, 3.5, (2.4, 3.6), 6, 3.8),
            "35mm-rebate" => ("60x170", 0x7708, 3.5, (2.4, 3.6), 4, 3.8),
            "120" => ("60x60x3", 0x770b, 6.15, (5.6, 5.6), 3, 6.0),
            "645" => ("60x60x3", 0x770b, 6.15, (5.6, 4.15), 4, 4.6),
            "single" => ("60x70", 0x7603, 6.15, (5.6, 6.8), 1, 7.0),
            _ => return None,
        };
        let mut s = SimStrip::strip(frame, film_w, size, count, pitch)?;
        for p in parts {
            match p.split_once('=') {
                None if p == "positive" => s.positive = true,
                None if p == "bw" => s.gray = true,
                None if p == "bwpos" => (s.positive, s.gray) = (true, true),
                None if p == "negative" => {}
                Some(("skew", v)) => s.skew_deg = v.parse().ok()?,
                Some(("blank", v)) => s.blank.push(v.parse().ok()?),
                Some(("pitch", v)) => {
                    let new = SimStrip::strip(frame, film_w, size, count, v.parse().ok()?)?;
                    s.frames = new.frames;
                }
                Some(("dx", v)) => {
                    let (a, b) = v.split_once('-')?;
                    let first_frame = s.dx.map_or(1, |d| d.first_frame);
                    let (part1, part2) = (a.parse().ok()?, b.parse().ok()?);
                    if !(1..128).contains(&part1) || part2 > 15 {
                        return None;
                    }
                    s.dx = Some(SimDx {
                        part1,
                        part2,
                        first_frame,
                    });
                }
                Some(("dxframe", v)) => {
                    let d = s.dx.as_mut()?;
                    d.first_frame = v.parse().ok().filter(|f| *f < 64)?;
                }
                _ => return None,
            }
        }
        Some((s, holder))
    }

    /// `count` pictures of `size` (across, along; cm) every `pitch` cm, centered on a film
    /// `film_w` wide in the frame named `frame`.
    fn strip(
        frame: &str,
        film_w: f32,
        size: (f32, f32),
        count: usize,
        pitch: f32,
    ) -> Option<SimStrip> {
        let f = crate::frames::FRAMES_848.iter().find(|f| f.name == frame)?;
        let (fw, fh) = (f.width_mode1, f.height);
        let run = pitch * (count - 1) as f32 + size.1;
        let y0 = (fh - run) / 2.0;
        Some(SimStrip {
            frames: (0..count)
                .map(|i| FilmRect {
                    left: (fw - size.0) / 2.0,
                    top: y0 + pitch * i as f32,
                    width: size.0,
                    height: size.1,
                })
                .collect(),
            film: FilmRect {
                left: (fw - film_w) / 2.0,
                top: 0.05,
                width: film_w,
                height: fh - 0.1,
            },
            aperture: FilmRect {
                left: 0.06,
                top: 0.02,
                width: fw - 0.12,
                height: fh - 0.04,
            },
            skew_deg: 0.0,
            positive: false,
            gray: false,
            blank: Vec::new(),
            dx: None,
        })
    }

    /// Transmission 0..1 of channel `c` at a film point, cm.
    pub fn transmission(&self, x: f32, y: f32, c: usize) -> f32 {
        let inside = |r: &FilmRect, x: f32, y: f32| {
            x >= r.left && x < r.left + r.width && y >= r.top && y < r.top + r.height
        };
        if !inside(&self.aperture, x, y) {
            return 0.002;
        }
        // Undo the skew: the point on the unturned film.
        let (cx, cy) = (
            self.film.left + self.film.width / 2.0,
            self.film.top + self.film.height / 2.0,
        );
        let (s, co) = (-self.skew_deg).to_radians().sin_cos();
        let (dx, dy) = (x - cx, y - cy);
        let (u, v) = (cx + dx * co - dy * s, cy + dx * s + dy * co);
        if !inside(&self.film, u, v) {
            return 1.0;
        }
        let c = if self.gray { 1 } else { c };
        let grain = (hash2(u * 400.0, v * 400.0) - 0.5) * 0.04;
        let base: [f32; 3] = match (self.positive, self.gray) {
            (true, _) => [0.0016; 3],
            (false, true) => [0.72; 3],
            (false, false) => [0.70, 0.40, 0.22],
        };
        let picture = self
            .frames
            .iter()
            .enumerate()
            .find(|(i, r)| !self.blank.contains(i) && inside(r, u, v));
        let Some((i, r)) = picture else {
            if let (Some(dx), Some(first)) = (&self.dx, self.frames.first()) {
                let (a, b) = (u - self.film.left, self.film.left + self.film.width - u);
                let perf = (PERF_CM.0..PERF_CM.1).contains(&a.min(b));
                if perf && (v - self.film.top).rem_euclid(PERF_PITCH_CM) < PERF_LEN_CM {
                    return 1.0;
                }
                if dx.bar(a, v - (first.top + first.height / 2.0)) {
                    // Latent edge print: dense on a negative, clear on slide film.
                    return if self.positive {
                        0.25
                    } else {
                        base[c] * 0.1 * (1.0 + grain)
                    };
                }
            }
            return (base[c] * (1.0 + grain)).clamp(0.0, 1.0);
        };
        let b = scene(i, (u - r.left) / r.width, (v - r.top) / r.height, c) + grain;
        let b = b.clamp(0.0, 1.0);
        if self.positive {
            0.015 + 0.9 * b.powf(2.2)
        } else {
            // Brighter scene, denser negative: net density 0.15..1.9 over the base.
            base[c] * 10f32.powf(-(0.15 + 1.75 * b))
        }
    }
}

/// Deterministic noise 0..1 from a point.
fn hash2(x: f32, y: f32) -> f32 {
    let (xi, yi) = (x.floor() as i64 as u64, y.floor() as i64 as u64);
    let mut h = xi
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(yi.wrapping_mul(0xC2B2_AE3D_27D4_EB4F));
    h ^= h >> 29;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 32;
    (h & 0xFFFF) as f32 / 65535.0
}

/// Per-picture constants of `scene`: the disc centers and the channel tints.
struct SceneConsts {
    k: f32,
    discs: [(f32, f32); 3],
    tint: [f32; 3],
}

impl SceneConsts {
    fn new(i: usize) -> SceneConsts {
        let k = i as f32 * 1.7 + 0.3;
        SceneConsts {
            k,
            discs: std::array::from_fn(|j| {
                (
                    0.5 + 0.35 * (k * 2.1 + j as f32 * 2.3).sin(),
                    0.5 + 0.35 * (k * 1.3 + j as f32 * 1.9).cos(),
                )
            }),
            tint: std::array::from_fn(|c| 0.05 * (k + c as f32 * 1.1).sin()),
        }
    }
}

/// Scene brightness 0..1 of picture `i` at (u, v) in 0..1 of the picture: a sky-to-ground
/// gradient, a few soft discs and some stripes, different for every picture and channel.
fn scene(i: usize, u: f32, v: f32, c: usize) -> f32 {
    // Every pixel of every channel asks: compute the per-picture trig once.
    static CACHED: std::sync::LazyLock<Vec<SceneConsts>> =
        std::sync::LazyLock::new(|| (0..32).map(SceneConsts::new).collect());
    let owned;
    let sc = match CACHED.get(i) {
        Some(sc) => sc,
        None => {
            owned = SceneConsts::new(i);
            &owned
        }
    };
    let k = sc.k;
    let tau = std::f32::consts::TAU;
    let mut b = 0.65 - 0.35 * v + 0.08 * (tau * (u * 1.3 + k)).sin();
    for (j, &(px, py)) in sc.discs.iter().enumerate() {
        let d2 = (u - px).powi(2) + (v - py).powi(2);
        b += if j == 1 { -0.3 } else { 0.25 } * (-d2 / 0.02).exp();
    }
    if v > 0.7 {
        b += 0.06 * (tau * u * 12.0 + k).sin();
    }
    b + sc.tint[c]
}

/// Timing model of the simulated scanner. Every number here is **inferred, calibrate on hardware**:
/// the RE notes give the integration-time limits per take (`_kIntegrTime`), 20 lines per READ and
/// the raw line sizes, but no wall-clock figures. The sim reads the window's integration time as
/// microseconds per line, adds the time to move the raw line over FireWire, and charges fixed
/// costs for the mechanical steps. With the sim's auto-exposure (12000, capped at 25000/take) that
/// gives about 15 s for a 6x6 preview and about 2 minutes for a full 3200 dpi 6x6 scan.
pub mod timing {
    use std::time::Duration;

    /// Effective transfer rate for image data (FireWire 400 with SCSI overhead), bytes/s.
    pub const THROUGHPUT: f64 = 16_000_000.0;
    /// Command overhead per READ.
    pub const READ_OVERHEAD: Duration = Duration::from_micros(500);
    /// Drum spin-up and carriage positioning after SCAN (0x1B).
    pub const SCAN_START: Duration = Duration::from_millis(1500);
    /// Stopping the drum (0xDB).
    pub const SCAN_STOP: Duration = Duration::from_millis(400);
    /// A ScanMode (0xF0) step: lamp, exposure or offset adjustment.
    pub const SCAN_MODE: Duration = Duration::from_millis(250);

    /// Time for one raw line: integration (read as microseconds) plus the transfer of `samples`
    /// 16-bit samples.
    pub fn line(integration: u32, samples: u32) -> Duration {
        Duration::from_micros(u64::from(integration))
            + Duration::from_secs_f64(f64::from(samples) * 2.0 / THROUGHPUT)
    }

    /// Time for one READ of `lines` raw lines.
    pub fn read(lines: u32, integration: u32, samples: u32) -> Duration {
        READ_OVERHEAD + line(integration, samples) * lines
    }

    /// Time to stream `lines` image lines of `width` pixels at `take` (dark reference pixels
    /// included) in READs of 20 lines, plus the start and stop of the drum. Calibration and
    /// exposure come on top when they run.
    pub fn image(take: u8, width: u32, lines: u32, integration: u32) -> Duration {
        let samples = (width + crate::model::f848::special_pixels(take)) * 3;
        let reads = lines.div_ceil(20);
        SCAN_START + SCAN_STOP + READ_OVERHEAD * reads + line(integration, samples) * lines
    }
}

/// How fast the simulator runs against its timing model, shared between the app and the sim
/// so it can change mid-scan. 1 is realistic, 4 is four times faster, 0 is instant (no sleeping;
/// the default for `Sim848::new`, so tests never wait). Also accumulates the modeled time.
#[derive(Clone, Debug, Default)]
pub struct SimSpeed(Arc<SpeedInner>);

#[derive(Debug, Default)]
struct SpeedInner {
    /// f32 bits of the multiplier.
    speed: AtomicU32,
    /// Modeled scanner time so far at 1x, microseconds.
    modeled_us: AtomicU64,
}

impl SimSpeed {
    pub const REALISTIC: f32 = 1.0;
    pub const INSTANT: f32 = 0.0;

    pub fn new(speed: f32) -> SimSpeed {
        let s = SimSpeed::default();
        s.set(speed);
        s
    }

    /// `FLEXDRUM_SIM_SPEED` ("instant", "1", "4x", "16x", ...), or `default` when unset or bad.
    pub fn from_env(default: f32) -> SimSpeed {
        SimSpeed::new(
            std::env::var("FLEXDRUM_SIM_SPEED")
                .ok()
                .and_then(|v| parse_speed(&v))
                .unwrap_or(default),
        )
    }

    pub fn set(&self, speed: f32) {
        let v = if speed.is_finite() {
            speed.max(0.0)
        } else {
            0.0
        };
        self.0.speed.store(v.to_bits(), Ordering::Relaxed);
    }

    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.speed.load(Ordering::Relaxed))
    }

    /// Scanner time modeled so far, at realistic speed.
    pub fn modeled(&self) -> Duration {
        Duration::from_micros(self.0.modeled_us.load(Ordering::Relaxed))
    }

    /// Wall-clock time `modeled` takes at the current speed; zero when instant.
    pub fn wall(&self, modeled: Duration) -> Duration {
        let s = self.get();
        if s <= 0.0 {
            Duration::ZERO
        } else {
            modeled.div_f32(s)
        }
    }

    fn add(&self, d: Duration) {
        self.0
            .modeled_us
            .fetch_add(d.as_micros() as u64, Ordering::Relaxed);
    }
}

/// Sleeps until the modeled scanner would have finished `cost`, counting the time already spent
/// producing the data since `start`. `busy_until` is when it finishes its current work.
fn pace(speed: &SimSpeed, busy_until: &mut Option<Instant>, start: Instant, cost: Duration) {
    speed.add(cost);
    let wall = speed.wall(cost);
    if wall.is_zero() {
        *busy_until = None;
        return;
    }
    let from = busy_until.map_or(start, |b| b.max(start));
    let until = from + wall;
    *busy_until = Some(until);
    let now = Instant::now();
    if until > now {
        std::thread::sleep(until - now);
    }
}

/// "instant"/"0" = 0, otherwise a positive multiplier with an optional trailing "x".
pub fn parse_speed(v: &str) -> Option<f32> {
    let v = v.trim().to_ascii_lowercase();
    if v == "instant" {
        return Some(0.0);
    }
    let n: f32 = v.trim_end_matches('x').parse().ok()?;
    (n.is_finite() && n >= 0.0).then_some(n)
}

/// Faults the simulator plays on request, for testing how the driver and the app cope with a
/// scanner that misbehaves. One handle is shared by every simulator built from a [`SimConfig`],
/// so an unplug outlives the connection it broke and a replug lets the next one in.
#[derive(Clone, Debug, Default)]
pub struct SimFaults(Arc<Mutex<Faults>>);

#[derive(Debug, Default)]
struct Faults {
    /// DF status polls left that report busy (`08 01`).
    busy_polls: u32,
    /// READs left that answer "line not ready" (`FF FF FF FF`) without delivering a line.
    busy_reads: u32,
    /// Commands left that complete with SCSI status BUSY, and the opcode they hit (or any).
    busy_status: u32,
    busy_status_op: Option<u8>,
    /// Sense errors to return, in order: (opcode that triggers it, or any; FlexColor code).
    sense: VecDeque<(Option<u8>, u16)>,
    /// Image READs left before the scanner stops answering.
    stall_after: Option<u32>,
    /// Image READs left before the cable comes out.
    unplug_after: Option<u32>,
    /// The holder in the drum when it is not the one the simulator was built with (`Some(None)`
    /// is an empty drum), and a swap to play after N more image READs.
    holder: Option<Option<u16>>,
    swap_after: Option<(u32, Option<u16>)>,
    /// The scanner scans only this many lines per command it answers during a scan, so READs
    /// can get ahead of it; None scans the whole window at once.
    slow_lines: Option<u32>,
    /// The Mainboard page's buffer-lines counter stays 0.
    line_counter_off: bool,
    /// Dark reads see light until the drum has been moved home (`MoveMotor` option 5).
    lit_dark: bool,
    /// Every dark read sees this level, drum moved home or not.
    stuck_dark: Option<u16>,
    /// Frame-id (holder) reads left that see a third of the open light.
    dim_holder_reads: u32,
    stalled: bool,
    unplugged: bool,
    /// The drum holds the film holder: a holder read or a scan pulled it in, and no STOP sent it
    /// back yet. Kept here because it outlives the connection.
    pulled_in: bool,
    /// A focus sweep parked the drum on its film line: STOP leaves the holder in until an image
    /// scan has started (848, `Scanner::check_focus_from`).
    parked: bool,
}

/// What a fault does to one command.
enum Injected {
    Disconnected,
    Timeout,
    Busy,
    Sense(u16),
    /// DF reports busy.
    BusyPoll,
    /// READ answers "line not ready".
    NotReady,
}

/// A holder fault's holder: `none` for an empty drum, else a hex code. The outer `None` is a
/// parse failure.
fn parse_holder_fault(v: &str) -> Option<Option<u16>> {
    if v == "none" {
        Some(None)
    } else {
        u16::from_str_radix(v.trim_start_matches("0x"), 16)
            .ok()
            .map(Some)
    }
}

/// "forever" or a count.
fn parse_count(v: &str) -> Option<u32> {
    if v == "forever" {
        Some(u32::MAX)
    } else {
        v.parse().ok()
    }
}

impl SimFaults {
    /// The next `n` DF status polls report busy.
    pub fn busy_polls(&self, n: u32) {
        self.0.lock().unwrap().busy_polls = n;
    }

    /// The next `n` READs answer "line not ready" (FlexColor would resend them forever).
    pub fn busy_reads(&self, n: u32) {
        self.0.lock().unwrap().busy_reads = n;
    }

    /// The next `n` commands with opcode `op` (or any) complete with SCSI status BUSY.
    pub fn busy_status(&self, op: Option<u8>, n: u32) {
        let mut f = self.0.lock().unwrap();
        (f.busy_status, f.busy_status_op) = (n, op);
    }

    /// Queues sense errors (FlexColor codes, `key << 8 | ASC`), one per command, on commands
    /// with opcode `op` or on any command.
    pub fn sense(&self, op: Option<u8>, codes: &[u16]) {
        self.0
            .lock()
            .unwrap()
            .sense
            .extend(codes.iter().map(|&c| (op, c)));
    }

    /// The scanner stops answering after `reads` more image READs: every command then times
    /// out (after its timeout, scaled by the simulator's speed).
    pub fn stall_after(&self, reads: u32) {
        self.0.lock().unwrap().stall_after = Some(reads);
    }

    /// The cable comes out after `reads` more image READs.
    pub fn unplug_after(&self, reads: u32) {
        self.0.lock().unwrap().unplug_after = Some(reads);
    }

    /// Swaps the holder in the drum now: a code, or `None` for an empty drum.
    pub fn swap_holder(&self, holder: Option<u16>) {
        self.0.lock().unwrap().holder = Some(holder);
    }

    /// Swaps the holder after `reads` more image READs, so a swap lands inside a scan.
    pub fn swap_holder_after(&self, reads: u32, holder: Option<u16>) {
        self.0.lock().unwrap().swap_after = Some((reads, holder));
    }

    /// The swapped-in holder, when there was a swap.
    fn holder_override(&self) -> Option<Option<u16>> {
        self.0.lock().unwrap().holder
    }

    /// The scanner scans `n` lines per command during a scan, so a READ issued too early
    /// answers "line not ready" and the Mainboard page shows the lines scanned so far.
    pub fn slow_lines(&self, n: u32) {
        self.0.lock().unwrap().slow_lines = Some(n.max(1));
    }

    /// The Mainboard page's buffer-lines counter stays 0, as on a firmware that does not keep it.
    pub fn line_counter_off(&self) {
        self.0.lock().unwrap().line_counter_off = true;
    }

    /// Dark calibration reads see light ("too bright") until the drum is moved home.
    pub fn lit_dark(&self) {
        self.0.lock().unwrap().lit_dark = true;
    }

    /// Every dark calibration read sees `level`, even after the drum is moved home.
    pub fn stuck_dark(&self, level: u16) {
        self.0.lock().unwrap().stuck_dark = Some(level);
    }

    /// The next `n` holder reads (frame-id mode) see a third of the open light, as one did on
    /// the 848 (#321).
    pub fn dim_holder_reads(&self, n: u32) {
        self.0.lock().unwrap().dim_holder_reads = n;
    }

    pub fn stall(&self) {
        self.0.lock().unwrap().stalled = true;
    }

    pub fn unplug(&self) {
        self.0.lock().unwrap().unplugged = true;
    }

    /// Plugs the scanner back in, powered on afresh: every fault is cleared.
    pub fn replug(&self) {
        *self.0.lock().unwrap() = Faults::default();
    }

    pub fn unplugged(&self) -> bool {
        self.0.lock().unwrap().unplugged
    }

    /// Puts the cable back into a scanner that stayed on: the film holder is where it was.
    pub fn plug_in(&self) {
        self.0.lock().unwrap().unplugged = false;
    }

    /// The film holder is still pulled into the drum: no STOP came since the last holder read or
    /// scan, or a focus sweep was the last to move it, and the scanner was not powered on afresh
    /// ([`SimFaults::replug`]).
    pub fn pulled_in(&self) -> bool {
        self.0.lock().unwrap().pulled_in
    }

    /// Applies one fault by name: `busy=N`, `busy-reads=N`, `busy-status=[OP:]N` (N a count or
    /// `forever`), `sense=[OP:]CODE[,CODE...]` (OP and CODE in hex, e.g. `sense=f0:0900,0902`),
    /// `stall`, `stall-after=READS`, `unplug`, `unplug-after=READS`, `replug`,
    /// `holder=CODE|none` (swap the holder now; CODE in hex), `holder-after=READS:CODE|none`,
    /// `slow-lines=N`, `line-counter-off`, `lit-dark`, `dark=LEVEL` (every dark read sees LEVEL)
    /// and `dim-holder=N` (N holder reads see a third of the light).
    pub fn apply(&self, spec: &str) -> std::result::Result<(), String> {
        let bad = || format!("bad simulator fault {spec:?}");
        match spec.trim().split_once('=') {
            None => match spec.trim() {
                "stall" => self.stall(),
                "line-counter-off" => self.line_counter_off(),
                "lit-dark" => self.lit_dark(),
                "unplug" => self.unplug(),
                "replug" => self.replug(),
                _ => return Err(bad()),
            },
            Some((name, v)) => match name {
                "busy" => self.busy_polls(parse_count(v).ok_or_else(bad)?),
                "busy-reads" => self.busy_reads(parse_count(v).ok_or_else(bad)?),
                "busy-status" => {
                    let (op, n) = match v.split_once(':') {
                        Some((op, n)) => (Some(u8::from_str_radix(op, 16).map_err(|_| bad())?), n),
                        None => (None, v),
                    };
                    self.busy_status(op, parse_count(n).ok_or_else(bad)?);
                }
                "stall-after" => self.stall_after(v.parse().map_err(|_| bad())?),
                "slow-lines" => self.slow_lines(v.parse().map_err(|_| bad())?),
                "dark" => self.stuck_dark(v.parse().map_err(|_| bad())?),
                "dim-holder" => self.dim_holder_reads(parse_count(v).ok_or_else(bad)?),
                "unplug-after" => self.unplug_after(v.parse().map_err(|_| bad())?),
                "holder" => self.swap_holder(parse_holder_fault(v).ok_or_else(bad)?),
                "holder-after" => {
                    let (n, h) = v.split_once(':').ok_or_else(bad)?;
                    self.swap_holder_after(
                        n.parse().map_err(|_| bad())?,
                        parse_holder_fault(h).ok_or_else(bad)?,
                    );
                }
                "sense" => {
                    let (op, codes) = match v.split_once(':') {
                        Some((op, codes)) => {
                            (Some(u8::from_str_radix(op, 16).map_err(|_| bad())?), codes)
                        }
                        None => (None, v),
                    };
                    let codes = codes
                        .split(',')
                        .map(|c| u16::from_str_radix(c.trim(), 16))
                        .collect::<std::result::Result<Vec<u16>, _>>()
                        .map_err(|_| bad())?;
                    self.sense(op, &codes);
                }
                _ => return Err(bad()),
            },
        }
        Ok(())
    }

    /// What happens to a command with opcode `op`; `image` when the simulator is streaming an
    /// image (the READs the `*_after` triggers count).
    fn inject(&self, op: u8, image: bool) -> Option<Injected> {
        let mut f = self.0.lock().unwrap();
        if op == 0x28 && image {
            // Counts one image READ down; true when the trigger goes off on this one.
            let fires = |after: &mut Option<u32>| match after {
                Some(0) => {
                    *after = None;
                    true
                }
                Some(n) => {
                    *n -= 1;
                    false
                }
                None => false,
            };
            if fires(&mut f.unplug_after) {
                f.unplugged = true;
            }
            if fires(&mut f.stall_after) {
                f.stalled = true;
            }
            if let Some((n, h)) = f.swap_after {
                if n == 0 {
                    f.holder = Some(h);
                    f.swap_after = None;
                } else {
                    f.swap_after = Some((n - 1, h));
                }
            }
        }
        if f.unplugged {
            return Some(Injected::Disconnected);
        }
        if f.stalled {
            return Some(Injected::Timeout);
        }
        if f.busy_status > 0 && f.busy_status_op.is_none_or(|o| o == op) {
            f.busy_status -= 1;
            return Some(Injected::Busy);
        }
        if let Some(i) = f.sense.iter().position(|(o, _)| o.is_none_or(|o| o == op)) {
            return f.sense.remove(i).map(|(_, code)| Injected::Sense(code));
        }
        match op {
            0xDF if f.busy_polls > 0 => {
                f.busy_polls -= 1;
                Some(Injected::BusyPoll)
            }
            0x28 if f.busy_reads > 0 => {
                f.busy_reads -= 1;
                Some(Injected::NotReady)
            }
            _ => None,
        }
    }
}

/// What the simulated 848 has loaded: everything [`SimSource`](crate::discovery::SimSource)
/// needs to build a fresh [`Sim848`] for each connection.
#[derive(Clone, Debug)]
pub struct SimConfig {
    /// The scanner to simulate, `FLEXDRUM_SIM_MODEL` (a [`Model::key`]) in
    /// [`SimConfig::from_env`].
    pub model: Model,
    /// A real image on the film in place of the test chart (see [`Sim848::with_image`]),
    /// `FLEXDRUM_SIM_IMAGE` in [`SimConfig::from_env`].
    pub image: Option<SimImage>,
    /// A synthetic strip in place of the film model.
    pub strip: Option<SimStrip>,
    /// Code of the inserted holder; None = empty drum.
    pub holder: Option<u16>,
    pub speed: SimSpeed,
    /// Film tilted against the focal plane (see [`Sim848::focus_tilt`]), blur radius in mm at
    /// the right edge of the field.
    pub focus_tilt_mm: f32,
    /// Sharp focus this many carriage steps from the calibrated position (see
    /// [`Sim848::focus_error`]).
    pub focus_error: i32,
    pub faults: SimFaults,
    /// A protocol 1 scanner starts as it is just after power-on, without its firmware.
    /// `FLEXDRUM_SIM_COLD=1` in [`SimConfig::from_env`].
    pub cold_start: bool,
}

impl Default for SimConfig {
    fn default() -> SimConfig {
        SimConfig {
            model: Model::F848,
            image: None,
            strip: None,
            holder: Sim848::DEFAULT_HOLDER,
            speed: SimSpeed::default(),
            focus_tilt_mm: 0.0,
            focus_error: 0,
            faults: SimFaults::default(),
            cold_start: false,
        }
    }
}

/// Decodes the scan file `FLEXDRUM_SIM_IMAGE` names into a [`SimImage`], for
/// [`SimConfig::from_env`]. This crate has no 3F or TIFF decoder, so the caller supplies one.
pub type ImageLoader = fn(&std::path::Path) -> std::result::Result<SimImage, String>;

impl SimConfig {
    /// The simulator as the environment sets it up, the one reader of its variables:
    /// - `FLEXDRUM_SIM_MODEL=photo` picks the scanner ([`Model::key`]).
    /// - `FLEXDRUM_SIM_COLD=1` starts an older scanner without its firmware, as after power-on.
    /// - `FLEXDRUM_SIM_STRIP=35mm,skew=1.5` scans a synthetic strip in its own holder
    ///   ([`SimStrip::parse`]).
    /// - `FLEXDRUM_SIM_HOLDER=7707` (hex code) or `none` picks the inserted holder.
    /// - `FLEXDRUM_SIM_FOCUS_TILT=0.3` tilts the film: sharp at the left edge of the field,
    ///   blurred by 0.3 mm at the right.
    /// - `FLEXDRUM_SIM_FOCUS_ERROR=2000` puts sharp focus 2000 carriage steps past where the
    ///   calibration puts it, so scans are soft unless autofocus corrects it.
    /// - `FLEXDRUM_SIM_SPEED` ("instant", "1", "4x", "16x", ...) sets the speed, `default_speed`
    ///   when unset or unreadable ([`SimSpeed::from_env`]).
    /// - `FLEXDRUM_SIM_IMAGE` names a scan file (3F or TIFF) to scan in place of the test chart,
    ///   decoded by `load_image`. Without a loader, or when it fails, one warning is logged and
    ///   the test chart stays.
    pub fn from_env(default_speed: f32, load_image: Option<ImageLoader>) -> SimConfig {
        let mut c = SimConfig {
            speed: SimSpeed::from_env(default_speed),
            cold_start: std::env::var("FLEXDRUM_SIM_COLD").is_ok_and(|v| v == "1"),
            ..SimConfig::default()
        };
        if let Ok(v) = std::env::var("FLEXDRUM_SIM_MODEL") {
            match Model::from_key(&v) {
                Some(m) => c.model = m,
                None => log::warn!("FLEXDRUM_SIM_MODEL: no scanner {v:?}; simulating the 848"),
            }
        }
        if let Some((strip, holder)) = std::env::var("FLEXDRUM_SIM_STRIP")
            .ok()
            .and_then(|v| SimStrip::parse(&v))
        {
            c.strip = Some(strip);
            c.holder = Some(holder);
        }
        if let Ok(v) = std::env::var("FLEXDRUM_SIM_HOLDER") {
            c.holder = parse_holder(&v);
        }
        if let Some(mm) = std::env::var("FLEXDRUM_SIM_FOCUS_TILT")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|mm| mm.is_finite() && *mm >= 0.0)
        {
            c.focus_tilt_mm = mm;
        }
        if let Some(steps) = std::env::var("FLEXDRUM_SIM_FOCUS_ERROR")
            .ok()
            .and_then(|v| v.parse::<i32>().ok())
        {
            c.focus_error = steps;
        }
        if let Some(path) = std::env::var_os("FLEXDRUM_SIM_IMAGE") {
            let path = std::path::Path::new(&path);
            let loaded = match load_image {
                Some(load) => load(path),
                None => Err("this program cannot read scan files".into()),
            };
            match loaded {
                Ok(image) => c.image = Some(image),
                Err(e) => log::warn!(
                    "FLEXDRUM_SIM_IMAGE {}: {e}; using the test chart",
                    path.display()
                ),
            }
        }
        c
    }

    /// The simulated [`SimConfig::model`] in this state, as it is after power-on. Fails for a
    /// model that has no simulator yet.
    pub fn device(&self) -> crate::Result<Box<dyn ScsiDevice>> {
        match self.model {
            m if m.protocol() == Protocol::One => Ok(Box::new(SimProtocol1::from_config(self))),
            m if m.is_supported() => Ok(Box::new(self.build())),
            m => Err(crate::Error::Unsupported(format!(
                "there is no simulated {} yet",
                m.name()
            ))),
        }
    }

    /// What is on the film.
    fn film(&self) -> FilmModel {
        let mut film = FilmModel::new(test_chart);
        if let Some(image) = &self.image {
            film.image = Some(PlacedImage::fit(image.clone(), FilmModel::image_area()));
        }
        film.strip = self.strip.clone();
        film
    }

    /// A simulated protocol 2 scanner in this state.
    pub fn build(&self) -> Sim848 {
        let mut sim = Sim848::new(test_chart);
        sim.model = self.model;
        sim.film = self.film();
        sim.holder = self.holder;
        sim.speed = self.speed.clone();
        sim.focus_tilt = self.focus_tilt_mm / 10.0;
        sim.focus_error = self.focus_error;
        sim.faults = self.faults.clone();
        sim
    }
}

/// A holder code in hex (`7707`, `0x7707`), or `none` for an empty drum.
fn parse_holder(v: &str) -> Option<u16> {
    if v == "none" {
        None
    } else {
        u16::from_str_radix(v.trim_start_matches("0x"), 16).ok()
    }
}

/// The flatbed's focus points on a 2848's Focus page, after the film's: CCD and optic position
/// and dpi x 100 (FlexColor's defaults for slots 9, 17, 19 and 14, their order on the page
/// inferred). The driver skips them.
const FLATBED_POINTS: [(u32, u32, u32); 4] = [
    (847800, 1146300, 320000),
    (795700, 939100, 180000),
    (415500, 454700, 92800),
    (30000, 37700, 65000),
];

/// Most blur the simulated lens shows, in pixels either side.
const MAX_BLUR_PX: i64 = 16;

/// Film rows around a focus sweep's line: `rows[c][j + MAX_BLUR_PX + 1][px - lo]`.
struct FocusRows {
    lo: i64,
    rows: Vec<Vec<Vec<f32>>>,
}

/// The magnification (take-one dpi) and the CCD position of sharp focus the factory
/// calibration `cal` gives for carriages at `ccd` and `optic`. Moving both carriages together keeps
/// their difference, which fixes the magnification even off focus. None outside the zoom range,
/// and for optics that do not move.
fn nominal_focus(cal: &Calibration, ccd: u32, optic: u32) -> Option<(f32, u32)> {
    if cal.model.fixed_optics() {
        return None;
    }
    let k = cal.constants();
    let gap = |dpi: f32| i64::from(k.ccd_pos(dpi)) - i64::from(k.optic_pos(dpi));
    let want = i64::from(ccd) - i64::from(optic);
    let (mut lo, mut hi) = (cal.model.min_dpi(), cal.model.max_dpi());
    let (g_lo, g_hi) = (gap(lo), gap(hi));
    if want < g_lo.min(g_hi) || want > g_lo.max(g_hi) {
        return None;
    }
    let rising = g_hi > g_lo;
    for _ in 0..40 {
        let mid = (lo + hi) / 2.0;
        if (gap(mid) < want) == rising {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let dpi = (lo + hi) / 2.0;
    Some((dpi, k.ccd_pos(dpi)))
}

/// A line of `n` pixels from `x0`, each the average of `sample(px, j)` (column `px`, `j` rows
/// from the line) over a box of `radius(px)` pixels either side, at most [`MAX_BLUR_PX`]. The
/// radius's fraction weighs the box's outer ring, so blur grows smoothly with it.
fn blur_line(
    x0: u32,
    n: u32,
    radius: impl Fn(i64) -> f32,
    sample: impl Fn(i64, i64) -> f32,
) -> Vec<f32> {
    let (x0, n) = (i64::from(x0), i64::from(n));
    let r = |px: i64| {
        let r = radius(px).clamp(0.0, MAX_BLUR_PX as f32);
        (r.floor() as i64, r.fract())
    };
    let box_avg = |whole: i64, frac: f32, at: &dyn Fn(i64) -> f32| {
        let mut sum: f32 = (-whole..=whole).map(at).sum();
        if frac > 0.0 {
            sum += frac * (at(-whole - 1) + at(whole + 1));
        }
        sum / ((2 * whole + 1) as f32 + 2.0 * frac)
    };
    let lo = x0 - MAX_BLUR_PX - 1;
    let cols: Vec<f32> = (lo..x0 + n + MAX_BLUR_PX + 1)
        .map(|px| {
            let (whole, frac) = r(px);
            box_avg(whole, frac, &|j| sample(px, j))
        })
        .collect();
    (x0..x0 + n)
        .map(|px| {
            let (whole, frac) = r(px);
            box_avg(whole, frac, &|d| cols[(px + d - lo) as usize])
        })
        .collect()
}

/// A simulated protocol 2 scanner: an 848 unless [`Sim848::model`] says otherwise. The other
/// models differ where [`crate::traits`] and [`crate::frames`] say they do.
pub struct Sim848 {
    /// The scanner it is.
    pub model: Model,
    film: FilmModel,
    window: Window,
    mode: Mode,
    line: u32,
    /// Lines of the window scanned since SCAN (what the Mainboard page reports as buffer lines).
    /// Ends [`COUNTER_OVERRUN`] past the window's lines, as on the 848.
    scanned: u32,
    /// The drum was moved home since the last dark read (for the `lit_dark` fault).
    drum_homed: bool,
    /// Raw lines per CCD pixel along the drum in this image scan: the model's line factor, or 1.
    line_factor: f32,
    /// This frame-id read sees a third of the light (the `dim_holder_reads` fault).
    dim_light: bool,
    pub dark_level: u16,
    pub white_level: u16,
    /// Code of the inserted holder; None = empty drum. Defaults to the 60x60 / 60x45 holder.
    pub holder: Option<u16>,
    /// Log of opcodes received, for tests.
    pub log: Vec<u8>,
    /// INQUIRY vendor field (8 bytes, space padded). Real units report `Imacon`.
    pub vendor: [u8; 8],
    /// Pace against [`timing`]; instant unless set.
    pub speed: SimSpeed,
    /// Film tilted against the focal plane: in focus at the left edge of the field, blurred
    /// more and more toward the right, by this radius (cm) at the right edge. 0 = flat film.
    pub focus_tilt: f32,
    /// Film off the calibrated focal plane: sharp with both carriages this many steps past the
    /// positions the calibration gives (0 = in focus as planned). The farther the carriages are
    /// from sharp focus, the more every line blurs ([`Sim848::defocus_px`]).
    pub focus_error: i32,
    /// Film rows around the focus sweep's line, per channel, read once per sweep.
    focus_rows: Option<FocusRows>,
    /// Defective CCD columns per channel, as the CCD page lists them (take-1 line indices that
    /// count the dark reference pixels). Image reads see them [`Sim848::DEFECT`] too bright;
    /// the page reports them. None by default.
    pub bad_columns: [Vec<u16>; 3],
    /// Faults to play (none unless set).
    pub faults: SimFaults,
    /// When the modeled scanner finishes its current work, in wall-clock time.
    busy_until: Option<Instant>,
    /// The usage log (LOG SENSE page 0x30) it reports.
    pub usage_log: UsageLog,
    /// The service record in its NVRAM. Read-only: a write is refused.
    pub service: ServiceRecord,
}

impl Sim848 {
    /// How much brighter (14-bit raw) a defective CCD pixel reads film than its neighbours.
    /// White calibration does not hide it: the white rail reads it normally.
    pub const DEFECT: f32 = 3000.0;

    /// The holder a new simulator has inserted: the 60x60 / 60x45 holder.
    pub const DEFAULT_HOLDER: Option<u16> = Some(0x760a);

    /// A well-used 848: mostly film, a few reflective scans, no feeder. Times are in the
    /// scanner's raw unit, which is not confirmed yet.
    pub const USAGE_LOG: UsageLog = UsageLog {
        transmission_time: 96_500,
        reflective_time: 1_940,
        transmission_scans: 18_342,
        reflective_scans: 126,
        power_ups: 1_287,
        power_on_time: 412_800,
        flatbed_transmission_time: 0,
        flatbed_reflective_time: 0,
        flatbed_transmission_scans: 0,
        flatbed_reflective_scans: 0,
        frame_feeder_scans: 0,
        slide_feeder_scans: 0,
    };

    /// Serviced on 2025-03-14 at 9,218 scans: 9,250 scans since (37 % of the interval), and
    /// the year is up, so FlexColor would say "Service is recommended!".
    pub const SERVICE: ServiceRecord = ServiceRecord {
        transmission_scans: 9_120,
        reflective_scans: 98,
        frame_feeder_scans: 0,
        slide_feeder_scans: 0,
        day: 14,
        month: 3,
        year: 2025,
        postponed_days: 0,
    };

    fn calibration(&self) -> Calibration {
        Calibration::for_model(self.model)
    }

    pub fn new(film: Film) -> Sim848 {
        Sim848 {
            model: Model::F848,
            film: FilmModel::new(film),
            window: Window::default(),
            mode: Mode::Idle,
            line: 0,
            scanned: 0,
            drum_homed: false,
            line_factor: 1.0,
            dim_light: false,
            dark_level: 120,
            white_level: 15200,
            holder: Self::DEFAULT_HOLDER,
            log: Vec::new(),
            vendor: *b"Imacon  ",
            speed: SimSpeed::default(),
            focus_tilt: 0.0,
            focus_error: 0,
            focus_rows: None,
            bad_columns: Default::default(),
            faults: SimFaults::default(),
            busy_until: None,
            usage_log: Self::USAGE_LOG,
            service: Self::SERVICE,
        }
    }

    /// Puts `image` on the film, fitted and centered in the 60x60 frame; the film model shows
    /// around it. Scans see it at the film position the scan plan addresses.
    pub fn with_image(self, image: SimImage) -> Sim848 {
        self.with_image_in(image, FilmModel::image_area())
    }

    /// Like [`Sim848::with_image`] with an explicit frame area.
    pub fn with_image_in(mut self, image: SimImage, area: FilmRect) -> Sim848 {
        self.film.image = Some(PlacedImage::fit(image, area));
        self
    }

    /// Scans `strip` in place of the film model (see [`SimStrip::parse`] for the holder it
    /// needs).
    pub fn with_strip(mut self, strip: SimStrip) -> Sim848 {
        self.film.strip = Some(strip);
        self
    }

    /// Modeled duration of a command, at 1x.
    fn cost(&self, cdb: &[u8]) -> Duration {
        match cdb[0] {
            0x28 => {
                let w = &self.window;
                let take = w.take.max(1);
                let samples = (w.width + f848::special_pixels(take)) * 3;
                // Before exposure is set the sim's firmware runs at its default.
                let integration = if w.integration > 0 {
                    w.integration
                } else {
                    12000.min(25000 / u32::from(take))
                };
                timing::read(
                    u32::from(u16::from_be_bytes([cdb[3], cdb[4]])),
                    integration,
                    samples,
                )
            }
            0x1B => timing::SCAN_START,
            0xDB => timing::SCAN_STOP,
            0xF0 => timing::SCAN_MODE,
            _ => Duration::ZERO,
        }
    }

    /// [`pace`] for this scanner.
    fn pace(&mut self, start: Instant, cost: Duration) {
        pace(&self.speed, &mut self.busy_until, start, cost);
    }

    fn page(&self, page: u8) -> Vec<u8> {
        let len = pages::fixed_len(page)
            .map(usize::from)
            .unwrap_or(match page {
                pages::FOCUS => 12 * usize::from(self.model.scan_traits().focus_points) + 12,
                pages::CCD => 0x23 + 4 * self.bad_columns.iter().map(Vec::len).sum::<usize>(),
                _ => 0x10,
            });
        let mut b = vec![0u8; len + (len & 1)];
        b[0..2].copy_from_slice(&((len - 8) as u16).to_le_bytes());
        b[8] = page;
        b[9..11].copy_from_slice(&((len - 0x0B) as u16).to_le_bytes());
        let put32 =
            |b: &mut Vec<u8>, o: usize, v: u32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        match page {
            pages::MAINBOARD => {
                for o in [0x13, 0x15, 0x17] {
                    b[o..o + 2].copy_from_slice(&0x400u16.to_le_bytes());
                }
                put32(&mut b, 0x1B, 12000);
                if self.mode == Mode::Image && !self.faults.0.lock().unwrap().line_counter_off {
                    b[0x1F..0x21].copy_from_slice(&(self.scanned as u16).to_le_bytes());
                }
            }
            pages::MOTOR_CONV => {
                // As an 848 reports it: 1 mm per 1134 drum steps.
                b[0x0B..0x0D].copy_from_slice(&1u16.to_le_bytes());
                b[0x0D..0x0F].copy_from_slice(&(f848::DRUM_STEPS_PER_MM as u16).to_le_bytes());
            }
            pages::EXT_CONF => {
                (b[0x0F], b[0x10]) = self.model.scan_traits().fpga;
                b[0x13] = 12;
            }
            pages::CONF => {
                b[0x0B..0x15].copy_from_slice(b"IMACON    ");
                let serial = format!("SIM{:0>7}", self.model.key().to_uppercase());
                b[0x16..0x20].copy_from_slice(serial.as_bytes());
            }
            pages::FOCUS => {
                let t = self.model.scan_traits();
                b[0x0B] = t.focus_points;
                let film = t.default_points.iter().zip(t.default_points_dpi);
                let points = film.map(|(&(c, o), d)| (c, o, d)).chain(FLATBED_POINTS);
                for (i, (c, o, d)) in points.take(t.focus_points.into()).enumerate() {
                    put32(&mut b, 0x0C + 12 * i, c);
                    put32(&mut b, 0x10 + 12 * i, o);
                    put32(&mut b, 0x14 + 12 * i, d);
                }
            }
            // The 646 always looks set for slides, which FlexColor expects of it.
            pages::SCANNER_STATUS => {
                b[0x0C] = u8::from(self.model.scan_traits().slide_state == Some(true));
            }
            pages::CCD => {
                b[0x0B..0x0D].copy_from_slice(&4000u16.to_le_bytes());
                // Per channel a count at 0x0F, then from 0x15 a 4-byte header and the
                // (column, level) pairs, as an 848 writes them.
                let mut o = 0x15;
                for (c, cols) in self.bad_columns.iter().enumerate() {
                    b[0x0F + 2 * c..0x11 + 2 * c]
                        .copy_from_slice(&(cols.len() as u16).to_le_bytes());
                    o += 4;
                    for &col in cols {
                        b[o..o + 2].copy_from_slice(&col.to_le_bytes());
                        b[o + 2..o + 4].copy_from_slice(&(Self::DEFECT as i16).to_le_bytes());
                        o += 4;
                    }
                }
            }
            _ => {}
        }
        b
    }

    /// The holder in the drum, None when it is empty.
    fn held(&self) -> Option<u16> {
        self.faults.holder_override().unwrap_or(self.holder)
    }

    /// Steps closer that the film of the inserted holder is sharp
    /// ([`crate::scanner::closer_steps`]). It goes with the holder, not the frame asked for, so
    /// 24x36x4 planned with another holder in the drum is out of focus until autofocus.
    fn film_closer(&self) -> u32 {
        let code = self.held().map(crate::holders::Detection::Code);
        code.and_then(|d| crate::holders::resolve_for(self.model, &d, &[]))
            .map_or(0, |f| crate::scanner::closer_steps(self.model, &f))
    }

    /// Light through the holder's code strip at `x_cm` across the field: a dark holder body with
    /// bright cells, or open light when no holder is inserted.
    fn strip_transmission(&self, x_cm: f32, take: u32, dpi: f32) -> f32 {
        let Some(code) = self.held() else {
            return 1.0;
        };
        let field = (f848::CCD_PIXELS / take) as f32 * 2.54 / dpi;
        let left = (field - crate::holders::CELLS as f32 * crate::holders::CELL_CM) / 2.0;
        let k = ((x_cm - left) / crate::holders::CELL_CM).floor();
        let cells = crate::holders::strip_cells(code);
        if k >= 0.0 && (k as usize) < cells.len() && cells[k as usize] {
            1.0
        } else {
            0.01
        }
    }

    /// Where the center of CCD pixel `px` sees the film, `pitch` cm a pixel: from the left edge,
    /// or from the right edge of a full line where the model mirrors.
    fn film_x(&self, px: i64, pitch: f32, take: u32) -> f32 {
        if self.model.mirrored() {
            (i64::from(f848::CCD_PIXELS / take) - 1 - px) as f32 * pitch
        } else {
            px as f32 * pitch
        }
    }

    /// Transmission of the film at a point, before focus.
    fn film_at(&self, x_cm: f32, y_cm: f32, c: usize) -> f32 {
        self.film.at(x_cm, y_cm, c)
    }

    /// Film transmission of channel `c` along `n` pixels of a CCD line from pixel `x0`, at
    /// `y_cm`, as the lens sees it: blurred by `defocus` pixels everywhere plus the tilt's blur,
    /// each pixel a box average over the blur there (columns averaged down, then across).
    #[allow(clippy::too_many_arguments)] // the line's geometry, as `raw_line` has it
    fn focused_line(
        &self,
        x0: u32,
        n: u32,
        y_cm: f32,
        c: usize,
        take: u32,
        dpi: f32,
        defocus: f32,
    ) -> Vec<f32> {
        let pitch = 2.54 / dpi;
        let x_cm = |px: i64| self.film_x(px, pitch, take);
        if self.focus_tilt <= 0.0 && defocus <= 0.0 {
            return (i64::from(x0)..i64::from(x0 + n))
                .map(|px| self.film_at(x_cm(px), y_cm, c))
                .collect();
        }
        let field = (f848::CCD_PIXELS / take) as f32 * pitch;
        // The tilt's blur in whole pixels, so the near edge stays perfectly sharp.
        let radius = |px: i64| {
            defocus + (self.focus_tilt * (x_cm(px) / field).clamp(0.0, 1.0) / pitch).round()
        };
        blur_line(x0, n, radius, |px, j| {
            self.film_at(x_cm(px), y_cm + j as f32 * pitch, c)
        })
    }

    /// Blur in CCD pixels with the carriages at `ccd` and `optic`: none within 25 steps of
    /// sharp focus, then a pixel more for every 200 steps.
    fn defocus_px(&self, ccd: u32, optic: u32) -> f32 {
        let Some((_, nominal)) = nominal_focus(&self.calibration(), ccd, optic) else {
            return 0.0;
        };
        let off = i64::from(ccd) - i64::from(nominal) + i64::from(self.film_closer())
            - i64::from(self.focus_error);
        (off.abs() - 25).max(0) as f32 / 200.0
    }

    /// Line `self.line` of a focus sweep, channel `c`: the film line under the drum position of
    /// the window (its `y` does not move the drum in a sweep), with the carriages 50 steps back
    /// per line from the window's positions.
    fn sweep_line(&mut self, c: usize) -> Vec<f32> {
        let w = self.window;
        let take = w.take.max(1);
        let back = self.line.saturating_mul(crate::focus::STEP as u32);
        let defocus = self.defocus_px(
            w.ccd_pos.saturating_sub(back),
            w.optic_pos.saturating_sub(back),
        );
        if self.focus_rows.is_none() {
            // The pixels lie at the optics' magnification, not the window's resolution.
            let dpi = nominal_focus(&self.calibration(), w.ccd_pos, w.optic_pos)
                .map_or(3200.0, |(d, _)| d)
                / f32::from(take);
            let pitch = 2.54 / dpi;
            let y_cm = w.drum_pos.saturating_sub(self.calibration().drum_start) as f32
                / f848::DRUM_STEPS_PER_MM as f32
                / 10.0;
            let lo = i64::from(w.x) - MAX_BLUR_PX - 1;
            let hi = i64::from(w.x + w.width) + MAX_BLUR_PX + 1;
            let rows = (0..3)
                .map(|c| {
                    (-MAX_BLUR_PX - 1..=MAX_BLUR_PX + 1)
                        .map(|j| {
                            (lo..hi)
                                .map(|px| {
                                    self.film_at(px as f32 * pitch, y_cm + j as f32 * pitch, c)
                                })
                                .collect()
                        })
                        .collect()
                })
                .collect();
            self.focus_rows = Some(FocusRows { lo, rows });
        }
        let cache = self.focus_rows.as_ref().expect("filled above");
        let rows = &cache.rows[c];
        blur_line(
            w.x,
            w.width,
            |_| defocus,
            |px, j| rows[(j + MAX_BLUR_PX + 1) as usize][(px - cache.lo) as usize],
        )
    }

    /// Dark reads see light: the `lit_dark` fault before the drum has been moved home.
    fn dark_lit(&self) -> bool {
        self.faults.0.lock().unwrap().lit_dark && !self.drum_homed
    }

    /// The extra brightness of channel `c` in the binned pixel made of the `take` CCD pixels from
    /// `first` (counted after the dark reference pixels): [`Sim848::DEFECT`] for each
    /// defective one, averaged over the bin.
    fn defect(&self, c: usize, first: u32, take: u32) -> f32 {
        let dark = f848::special_pixels(1);
        let n = self.bad_columns[c]
            .iter()
            .filter_map(|&col| u32::from(col).checked_sub(dark))
            .filter(|px| (first..first + take).contains(px))
            .count();
        Self::DEFECT * n as f32 / take as f32
    }

    fn raw_line(&mut self, out: &mut Vec<u8>) {
        let w = self.window;
        let take = u32::from(w.take.max(1));
        let special = f848::special_pixels(w.take.max(1));
        let gap = f848::line_gap(w.take.max(1));
        // The window's resolution is the one along the drum; the CCD's comes from the optics.
        let line_dpi = w.resolution as f32 / 10000.0;
        let dpi = line_dpi / self.line_factor;
        let gap = gap as f32 * self.line_factor;
        // The film under each channel's row: B row sees film line i, G line i - g, R line i - 2g.
        let film: Vec<Vec<f32>> = match self.mode {
            Mode::Image => {
                let defocus = self.defocus_px(w.ccd_pos, w.optic_pos);
                (0..3)
                    .map(|c| {
                        let film_line = (w.y + self.line) as f32 - (2 - c as u32) as f32 * gap;
                        let y_cm = film_line.max(0.0) * 2.54 / line_dpi;
                        self.focused_line(w.x, w.width, y_cm, c, take, dpi, defocus)
                    })
                    .collect()
            }
            Mode::Focus => (0..3).map(|c| self.sweep_line(c)).collect(),
            _ => Vec::new(),
        };
        let stuck_dark = if self.mode == Mode::Dark {
            self.faults.0.lock().unwrap().stuck_dark
        } else {
            None
        };
        let white_level = if self.dim_light {
            self.white_level / 3
        } else {
            self.white_level
        };
        for px in 0..(w.width + special) {
            for c in 0..3 {
                let dark = self.mode == Mode::Dark && !self.dark_lit();
                let v = if let Some(level) = stuck_dark.filter(|_| px >= special) {
                    f32::from(level)
                } else if px < special || dark {
                    f32::from(self.dark_level)
                } else {
                    let trans = match self.mode {
                        Mode::FrameId => self.strip_transmission(
                            (w.x + px - special) as f32 * 2.54 / dpi,
                            take,
                            dpi,
                        ),
                        Mode::Image | Mode::Focus => {
                            film.get(c).map_or(1.0, |f| f[(px - special) as usize])
                        }
                        _ => 1.0,
                    };
                    // Mild vignetting so flat-field correction matters.
                    let pos =
                        (w.x + px - special) as f32 * take as f32 / f848::CCD_PIXELS as f32 - 0.5;
                    let white = f32::from(white_level) * (1.0 - 0.3 * pos * pos);
                    f32::from(self.dark_level) + (white - f32::from(self.dark_level)) * trans
                };
                let v = if self.mode == Mode::Image && px >= special && !dark {
                    v + self.defect(c, (w.x + px - special) * take, take)
                } else {
                    v
                };
                let sample = ((v.clamp(0.0, 16383.0) as u16) << 2).to_le_bytes();
                out.extend_from_slice(&sample);
            }
        }
    }
}

impl ScsiDevice for Sim848 {
    fn execute(&mut self, cdb: &[u8], data: DataPhase<'_>, timeout: Duration) -> Result<usize> {
        let start = Instant::now();
        self.log.push(cdb[0]);
        if let Some(fault) = self.faults.inject(cdb[0], self.mode == Mode::Image) {
            return self.fault(fault, cdb[0], data, start, timeout);
        }
        if self.mode == Mode::Image {
            let step = self.faults.0.lock().unwrap().slow_lines;
            if let Some(n) = step {
                self.scanned = (self.scanned + n).min(self.window.lines + COUNTER_OVERRUN);
            }
        }
        let cost = self.cost(cdb);
        let r = self.respond(cdb, data);
        self.pace(start, cost);
        r
    }
}

/// ILLEGAL REQUEST with this additional sense code.
fn illegal(asc: u8) -> TransportError {
    TransportError::CheckCondition(Sense {
        raw: vec![
            0x70, 0, 0x05, 0, 0, 0, 0, 10, 0, 0, 0, 0, asc, 0, 0, 0, 0, 0,
        ],
    })
}

impl Sim848 {
    /// The line factor of the image window: its resolution along the drum over the one its
    /// carriage positions give across it. None for a window this model does not scan: one
    /// outside its zoom range, wider than the CCD, or with any factor but 1 and the model's
    /// own. What a real scanner does with such a window is not known.
    fn image_line_factor(&self) -> Option<f32> {
        let w = &self.window;
        if w.x + w.width > f848::CCD_PIXELS / u32::from(w.take.max(1)) {
            return None;
        }
        let optical = if self.model.fixed_optics() {
            self.model.max_dpi()
        } else {
            let (ccd, optic) = (w.ccd_pos, w.optic_pos);
            nominal_focus(&self.calibration(), ccd, optic)?.0
        };
        let ratio = w.resolution as f32 / 10000.0 * f32::from(w.take) / optical;
        let own = self.model.scan_traits().line_factor as f32;
        [1.0, own]
            .into_iter()
            .find(|f| (ratio / f - 1.0).abs() < 0.02)
    }

    fn fault(
        &mut self,
        fault: Injected,
        op: u8,
        data: DataPhase<'_>,
        start: Instant,
        timeout: Duration,
    ) -> Result<usize> {
        match (fault, data) {
            (Injected::Disconnected, _) => {
                Err(TransportError::Disconnected("simulated unplug".into()))
            }
            (Injected::Timeout, _) => {
                self.pace(start, timeout);
                Err(TransportError::Timeout(format!(
                    "command {op:02x} after {timeout:?} (simulated)"
                )))
            }
            (Injected::Busy, _) => Err(TransportError::Busy),
            (Injected::Sense(code), _) => Err(TransportError::CheckCondition(Sense {
                raw: vec![
                    0x70,
                    0,
                    (code >> 8) as u8,
                    0,
                    0,
                    0,
                    0,
                    10,
                    0,
                    0,
                    0,
                    0,
                    code as u8,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            })),
            (Injected::BusyPoll, DataPhase::In(buf)) => {
                buf.fill(0);
                buf.iter_mut().zip([0x08, 0x01]).for_each(|(b, v)| *b = v);
                self.pace(start, Duration::ZERO);
                Ok(buf.len())
            }
            (Injected::NotReady, DataPhase::In(buf)) => {
                buf.fill(0xFF);
                self.pace(start, timing::READ_OVERHEAD);
                Ok(buf.len())
            }
            (_, _) => Ok(0),
        }
    }

    fn respond(&mut self, cdb: &[u8], data: DataPhase<'_>) -> Result<usize> {
        match (cdb[0], data) {
            (0x12, DataPhase::In(buf)) => {
                let mut inq = [0u8; 96];
                inq[0] = 6;
                inq[8..16].copy_from_slice(&self.vendor);
                inq[16..32].copy_from_slice(format!("{:<16}", self.model.product()).as_bytes());
                inq[32..36].copy_from_slice(b"R185");
                let n = buf.len().min(96);
                buf[..n].copy_from_slice(&inq[..n]);
                Ok(n)
            }
            (0xDF, DataPhase::In(buf)) => {
                buf.fill(0);
                Ok(buf.len())
            }
            (0x5A, DataPhase::In(buf)) => {
                let p = self.page(cdb[2]);
                let n = buf.len().min(p.len());
                buf[..n].copy_from_slice(&p[..n]);
                Ok(n)
            }
            (0x4D, DataPhase::In(buf)) if cdb[2] == usage::LOG_PAGE => {
                let p = self.usage_log.encode();
                let n = buf.len().min(p.len());
                buf[..n].copy_from_slice(&p[..n]);
                Ok(n)
            }
            // NVRAM read; the service record lives at addresses 4..25.
            (0xEE, DataPhase::In(buf)) if cdb[3] == 0 && !buf.is_empty() => {
                let rec = self.service.encode();
                let i = usize::from(cdb[5]).wrapping_sub(usize::from(usage::SERVICE_ADDR));
                buf[0] = rec.get(i).copied().unwrap_or(0);
                Ok(1)
            }
            (0x24, DataPhase::Out(d)) => {
                self.window = Window::decode(d).ok_or(TransportError::Status(2))?;
                Ok(d.len())
            }
            // Nothing to read a holder's code with, or no lens to sweep.
            (0xF0, _) if cdb[3] == 2 && !self.model.reads_holder_code() => Err(illegal(0x24)),
            (0x1B, _) if cdb[3] == 6 && !self.model.has_autofocus() => Err(illegal(0x24)),
            (0xF0, _) => {
                self.mode = match (cdb[3], cdb[2], cdb[4]) {
                    (1, 1, 0) => Mode::White, // sub 2
                    (0, 1, 0) | (0, 1, 1) => Mode::Dark,
                    (2, _, _) => Mode::FrameId,
                    _ => Mode::Idle,
                };
                self.dim_light = self.mode == Mode::FrameId && {
                    let mut f = self.faults.0.lock().unwrap();
                    f.pulled_in = true;
                    let dim = f.dim_holder_reads > 0;
                    f.dim_holder_reads = f.dim_holder_reads.saturating_sub(1);
                    dim
                };
                Ok(0)
            }
            // SCAN (6, 8): the focus sweep.
            (0x1B, DataPhase::In(buf)) if cdb[3] == 6 => {
                self.mode = Mode::Focus;
                self.line = 0;
                self.focus_rows = None;
                let mut f = self.faults.0.lock().unwrap();
                (f.pulled_in, f.parked) = (true, true);
                buf.fill(0);
                Ok(buf.len())
            }
            (0x1B, DataPhase::In(buf)) => {
                self.line_factor = self.image_line_factor().ok_or_else(|| illegal(0x26))?;
                self.mode = Mode::Image;
                self.line = 0;
                {
                    let mut f = self.faults.0.lock().unwrap();
                    (f.pulled_in, f.parked) = (true, false);
                }
                self.scanned = if self.faults.0.lock().unwrap().slow_lines.is_some() {
                    0
                } else {
                    self.window.lines + COUNTER_OVERRUN
                };
                buf.fill(0);
                Ok(buf.len())
            }
            // A READ past the lines scanned so far: "line not ready".
            (0x28, DataPhase::In(buf))
                if self.mode == Mode::Image
                    && self.line + u32::from(u16::from_be_bytes([cdb[3], cdb[4]]))
                        > self.scanned =>
            {
                buf.fill(0xFF);
                Ok(buf.len())
            }
            (0x28, DataPhase::In(buf)) => {
                let lines = u16::from_be_bytes([cdb[3], cdb[4]]);
                let mut out = Vec::with_capacity(buf.len());
                for _ in 0..lines {
                    self.raw_line(&mut out);
                    if matches!(self.mode, Mode::Image | Mode::Focus) {
                        self.line += 1;
                    }
                }
                let n = buf.len().min(out.len());
                buf[..n].copy_from_slice(&out[..n]);
                Ok(n)
            }
            (0xDB, _) => {
                self.mode = Mode::Idle;
                self.focus_rows = None;
                let mut f = self.faults.0.lock().unwrap();
                f.pulled_in = f.parked;
                Ok(0)
            }
            // MoveMotor with option 5 takes the drum home (`MoveMotor(1, 0, 5)`).
            (0xE0, DataPhase::Out(d)) => {
                if cdb[2] == 5 {
                    self.drum_homed = true;
                }
                Ok(d.len())
            }
            (0xE4 | 0x2A | 0xD0, DataPhase::Out(d)) => Ok(d.len()),
            (0xD0 | 0x00, _) => Ok(0),
            (op, _) => {
                Err(illegal(0x20)).inspect_err(|_| log::warn!("sim: unsupported opcode {op:#04x}"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::focus::FocusUse;
    use crate::frames::FRAMES_848;
    use crate::scanner::{CropCm, ScanInfo, ScanRequest, Scanner};
    use std::time::Duration;

    #[test]
    fn reads_the_usage_log_and_service_record_without_writing() {
        let mut scanner = Scanner::open(Box::new(Sim848::new(test_chart))).unwrap();
        let u = scanner.usage().unwrap();
        assert_eq!(u.log, Sim848::USAGE_LOG);
        assert_eq!(u.service, Some(Sim848::SERVICE));
        let m = u
            .maintenance(crate::usage::Date {
                year: 2026,
                month: 12,
                day: 7,
            })
            .unwrap();
        assert_eq!((m.scans_without_feeder, m.scans_with_feeder), (9_250, 0));
        assert_eq!(m.percent, 37);
        assert_eq!(m.state, crate::usage::ServiceState::Recommended);
        // The sim refuses NVRAM writes, so reading must not have sent one.
        let mut sim = Sim848::new(test_chart);
        let write = [0xEE, 0, 5, 1, 1, 4, 0, 0, 0, 0];
        assert!(
            sim.execute(&write, DataPhase::None, Duration::from_secs(1))
                .is_err()
        );
    }

    #[test]
    fn an_erased_service_record_gives_no_verdict() {
        let mut sim = Sim848::new(test_chart);
        sim.service = crate::usage::ServiceRecord::parse(&[0xFF; 22]).unwrap();
        let mut scanner = Scanner::open(Box::new(sim)).unwrap();
        let u = scanner.usage().unwrap();
        assert!(u.service.is_some_and(|s| !s.valid()));
        let today = crate::usage::Date {
            year: 2026,
            month: 1,
            day: 1,
        };
        assert_eq!(u.maintenance(today), None);
    }

    #[test]
    fn opens_a_unit_that_reports_the_hasselbl_vendor() {
        let mut sim = Sim848::new(test_chart);
        sim.vendor = *b"Hasselbl";
        let scanner = Scanner::open(Box::new(sim)).unwrap();
        assert_eq!(scanner.model, crate::model::Model::F848);
        let mut other = Sim848::new(test_chart);
        other.vendor = *b"Acme    ";
        assert!(Scanner::open(Box::new(other)).is_err());
    }

    /// Defective CCD columns the CCD page lists come out repaired at take 1 and take 4: a
    /// uniform film scans flat, where the defects alone would leave bright lines (a lone
    /// column, two adjacent ones, and one in each other channel).
    #[test]
    fn repairs_the_defective_columns_the_ccd_page_lists() {
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        for dpi in [800.0, 3200.0] {
            let mut sim = Sim848::new(|_, _, _| 0.5);
            sim.bad_columns = [vec![1521], vec![3000, 3001], vec![7829]];
            let mut scanner = Scanner::open(Box::new(sim)).unwrap();
            let mut req = ScanRequest::whole_frame(frame);
            req.dpi = Some(dpi);
            req.crop_top = 1.0;
            req.crop_height = 0.03;
            let acq = scanner.acquire(&req, &mut ()).unwrap();
            let plan = &acq.info.plan;
            assert_eq!(plan.take, if dpi == 800.0 { 4 } else { 1 });
            let width = plan.width as usize;
            let want = 17406.0 * 0.5 + 35.0;
            for (y, row) in acq.data.chunks(width * 3).enumerate() {
                for (i, &v) in row.iter().enumerate() {
                    assert!(
                        (f32::from(v) - want).abs() < 60.0,
                        "{dpi} dpi, row {y}, column {} channel {}: {v}, want {want}",
                        i / 3,
                        i % 3
                    );
                }
            }
        }
    }

    /// Scans 60x60 at 800 dpi with a crop and checks pixels against the chart at the film
    /// position the plan says it scanned.
    fn scan_and_check(crop_top: f32) {
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        let mut scanner = Scanner::open(Box::new(Sim848::new(test_chart))).unwrap();
        let mut req = ScanRequest::whole_frame(frame);
        req.dpi = Some(800.0); // take 4 at 3200 native, quick
        req.crop_top = crop_top;
        req.crop_height = 2.0;
        let mut lines: Vec<Vec<u16>> = Vec::new();
        let info = scanner
            .scan(&req, &mut (), |l| {
                lines.push(l.to_vec());
                Ok(())
            })
            .unwrap();
        assert_eq!(info.plan.take, 4);
        assert_eq!(lines.len() as u32, info.plan.lines);
        // Check a few pixels against the chart: out = 17406 * trans + 35.
        let dpi = info.plan.dpi;
        let y0 = info.plan.y as usize;
        for &(x, y) in &[(100usize, 50usize), (1000, 300), (1700, 500)] {
            for c in 0..3 {
                let (xc, yc) = (x as f32 * 2.54 / dpi, (y0 + y) as f32 * 2.54 / dpi);
                let want = (17406.0 * test_chart(xc, yc, c) + 35.0).min(16383.0);
                let got = f32::from(lines[y][x * 3 + c]);
                assert!(
                    (got - want).abs() < 120.0,
                    "crop_top {crop_top}: pixel ({x},{y}) c{c}: got {got}, want {want}"
                );
            }
        }
    }

    /// The sim's auto-exposure result per take (Mainboard 12000, capped at 25000/take).
    fn sim_integration(take: u8) -> u32 {
        12000.min(25000 / u32::from(take))
    }

    fn modeled(req: &ScanRequest) -> Duration {
        let p = crate::scanner::plan_scan(req, &crate::optics::Calibration::DEFAULT).unwrap();
        timing::image(p.take, p.width, p.lines, sim_integration(p.take))
    }

    #[test]
    fn timing_model_scales_with_lines_and_take() {
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        let mut preview = ScanRequest::whole_frame(frame);
        preview.preview = true;
        let full = ScanRequest::whole_frame(frame);
        let mut crop = ScanRequest::whole_frame(frame);
        crop.dpi = Some(800.0);
        crop.crop_width = 1.0;
        crop.crop_height = 1.0;
        let (p, f, c) = (modeled(&preview), modeled(&full), modeled(&crop));
        assert!(
            (Duration::from_secs(8)..Duration::from_secs(25)).contains(&p),
            "preview {p:?}"
        );
        assert!(
            (Duration::from_secs(60)..Duration::from_secs(300)).contains(&f),
            "full 3200 dpi {f:?}"
        );
        assert!(c < Duration::from_secs(5), "small crop {c:?}");
        assert!(f > p * 5);
    }

    #[test]
    fn speed_parses_and_divides_wall_time() {
        assert_eq!(parse_speed("instant"), Some(0.0));
        assert_eq!(parse_speed("16x"), Some(16.0));
        assert_eq!(parse_speed(" 4 "), Some(4.0));
        assert_eq!(parse_speed("fast"), None);
        assert_eq!(parse_speed("-2"), None);
        let s = SimSpeed::new(4.0);
        assert_eq!(s.wall(Duration::from_secs(10)), Duration::from_millis(2500));
        s.set(SimSpeed::INSTANT);
        assert_eq!(s.wall(Duration::from_secs(10)), Duration::ZERO);
        // New sims never sleep unless asked.
        assert_eq!(Sim848::new(test_chart).speed.get(), SimSpeed::INSTANT);
    }

    #[test]
    fn sim_accumulates_modeled_time_and_paces_to_the_speed() {
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        let mut req = ScanRequest::whole_frame(frame);
        req.dpi = Some(800.0);
        req.crop_width = 1.0;
        req.crop_height = 1.0;
        let run = |speed: f32| {
            let sim = Sim848::new(test_chart);
            sim.speed.set(speed);
            let handle = sim.speed.clone();
            let mut scanner = Scanner::open(Box::new(sim)).unwrap();
            let t = std::time::Instant::now();
            scanner.acquire(&req, &mut ()).unwrap();
            (handle.modeled(), t.elapsed())
        };
        let (modeled_instant, _) = run(SimSpeed::INSTANT);
        // The image stream plus calibration and exposure steps.
        assert!(modeled_instant > modeled(&req), "{modeled_instant:?}");
        let (modeled_fast, wall) = run(1000.0);
        assert_eq!(modeled_fast, modeled_instant);
        assert!(wall >= modeled_fast / 1000, "{wall:?} for {modeled_fast:?}");
    }

    #[test]
    fn end_to_end_scan_reconstructs_the_film() {
        scan_and_check(0.0);
    }

    #[test]
    fn crop_top_moves_down_the_film() {
        scan_and_check(3.0);
    }

    /// 64x48: R rises left to right, G top to bottom, B is constant.
    fn gradient_image() -> SimImage {
        let (w, h) = (64usize, 48usize);
        let mut d = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                d.push((x as f32 / (w - 1) as f32 * 16383.0) as u16);
                d.push((y as f32 / (h - 1) as f32 * 16383.0) as u16);
                d.push(8000);
            }
        }
        SimImage::new(w, h, Arc::new(d)).unwrap()
    }

    fn scan_with_image(image: SimImage, crop: Option<[f32; 4]>) -> crate::scanner::Acquired {
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        let sim = Sim848::new(test_chart).with_image(image);
        let mut scanner = Scanner::open(Box::new(sim)).unwrap();
        let mut req = ScanRequest::whole_frame(frame);
        req.dpi = Some(800.0);
        if let Some([l, t, w, h]) = crop {
            (req.crop_left, req.crop_top, req.crop_width, req.crop_height) = (l, t, w, h);
        }
        scanner.acquire(&req, &mut ()).unwrap()
    }

    /// Where the 64x48 image sits in the 60x60 frame: (x0, y0, cm per image pixel).
    fn image_placement() -> (f32, f32, f32) {
        let f = FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        let s = f.width_mode1 / 64.0;
        (0.0, (f.height - 48.0 * s) / 2.0, s)
    }

    /// Expected output of the gradient image at a film point: out = 17406 * trans + 35.
    fn gradient_want(x_cm: f32, y_cm: f32, c: usize) -> f32 {
        let (x0, y0, s) = image_placement();
        let t = match c {
            0 => ((x_cm - x0) / s - 0.5).clamp(0.0, 63.0) / 63.0,
            1 => ((y_cm - y0) / s - 0.5).clamp(0.0, 47.0) / 47.0,
            _ => 8000.0 / 16383.0,
        };
        (17406.0 * t + 35.0).min(16383.0)
    }

    #[test]
    fn scanning_an_image_reproduces_its_structure() {
        let a = scan_with_image(gradient_image(), None);
        let (w, h) = (a.width as usize, a.height());
        let dpi = a.info.plan.dpi;
        let (x0, y0, s) = image_placement();
        let px = |x: usize, y: usize, c: usize| f32::from(a.data[(y * w + x) * 3 + c]);
        let cm = |p: usize| p as f32 * 2.54 / dpi;
        // Pixels well inside the image match the gradient.
        for &(fx, fy) in &[(0.1f32, 0.1f32), (0.5, 0.5), (0.9, 0.2), (0.3, 0.8)] {
            let (x, y) = (
                ((x0 + 64.0 * s * fx) * dpi / 2.54) as usize,
                ((y0 + 48.0 * s * fy) * dpi / 2.54) as usize,
            );
            for c in 0..3 {
                let want = gradient_want(cm(x), cm(y), c);
                assert!(
                    (px(x, y, c) - want).abs() < 150.0,
                    "({x},{y}) c{c}: got {}, want {want}",
                    px(x, y, c)
                );
            }
        }
        // Monotonic: R along a row, G down a column, through the image.
        let (ya, xa) = (
            ((y0 + 24.0 * s) * dpi / 2.54) as usize,
            ((x0 + 32.0 * s) * dpi / 2.54) as usize,
        );
        let (xs, xe) = (
            (x0 * dpi / 2.54) as usize + 8,
            ((x0 + 64.0 * s) * dpi / 2.54) as usize - 8,
        );
        for x in xs..xe {
            assert!(
                px(x + 1, ya, 0) >= px(x, ya, 0) - 40.0,
                "R not rising at {x}"
            );
        }
        assert!(px(xe, ya, 0) > px(xs, ya, 0) + 10000.0);
        let (ys, ye) = (
            (y0 * dpi / 2.54) as usize + 8,
            ((y0 + 48.0 * s) * dpi / 2.54) as usize - 8,
        );
        for y in ys..ye {
            assert!(
                px(xa, y + 1, 1) >= px(xa, y, 1) - 40.0,
                "G not rising at {y}"
            );
        }
        assert!(px(xa, ye, 1) > px(xa, ys, 1) + 10000.0);
        assert_eq!(h as u32, a.info.plan.lines);
    }

    #[test]
    fn image_channels_stay_registered_across_the_line_gap() {
        // Top half dark, bottom half bright in all channels: the edge must land on the same
        // line in R, G and B once the driver has handled the trilinear gap.
        let (w, h) = (64usize, 48usize);
        let d: Vec<u16> = (0..w * h * 3)
            .map(|i| if i / 3 / w < h / 2 { 2000 } else { 14000 })
            .collect();
        let a = scan_with_image(SimImage::new(w, h, Arc::new(d)).unwrap(), None);
        let width = a.width as usize;
        let x = width / 2;
        let (_, y0, s) = image_placement();
        let start = (y0 * a.info.plan.dpi / 2.54) as usize + 5;
        let edge = |c: usize| {
            (start..a.height())
                .find(|&y| f32::from(a.data[(y * width + x) * 3 + c]) > 8000.0)
                .unwrap()
        };
        let (r, g, b) = (edge(0), edge(1), edge(2));
        assert!(
            r.abs_diff(g) <= 1 && g.abs_diff(b) <= 1,
            "edge lines {r} {g} {b}"
        );
        // And at the film position of the image's middle row.
        let want = ((y0 + 24.0 * s) * a.info.plan.dpi / 2.54) as usize;
        assert!(r.abs_diff(want) <= 3, "edge at {r}, want {want}");
    }

    #[test]
    fn a_crop_window_samples_its_own_region() {
        let a = scan_with_image(gradient_image(), Some([2.0, 1.5, 2.0, 2.0]));
        let (w, h) = (a.width as usize, a.height());
        let p = &a.info.plan;
        assert_eq!(h as u32, p.lines);
        for &(x, y) in &[(20usize, 20usize), (w / 2, h / 2), (w - 20, h - 20)] {
            let xc = (p.x as usize + x) as f32 * 2.54 / p.dpi;
            let yc = (p.y as usize + y) as f32 * 2.54 / p.dpi;
            for c in 0..3 {
                let want = gradient_want(xc, yc, c);
                let got = f32::from(a.data[(y * w + x) * 3 + c]);
                assert!(
                    (got - want).abs() < 150.0,
                    "({x},{y}) c{c}: {got} vs {want}"
                );
            }
        }
    }

    #[test]
    fn outside_the_image_the_film_is_plain_base() {
        let image = gradient_image();
        let base = image.film_base();
        let a = scan_with_image(image, None);
        let w = a.width as usize;
        let dpi = a.info.plan.dpi;
        // 0.3 cm from the top is above the 4:3 image (it starts about 0.8 cm down); the test
        // chart's grid lines would vary along the row, base does not.
        let y = (0.3 * dpi / 2.54) as usize;
        for x in [600usize, 1000, 1400] {
            for c in 0..3 {
                let want = (17406.0 * base[c] + 35.0).min(16383.0);
                let got = f32::from(a.data[(y * w + x) * 3 + c]);
                assert!((got - want).abs() < 200.0, "x{x} c{c}: {got} vs {want}");
            }
        }
    }

    #[test]
    fn film_base_is_clear_for_negatives_and_dense_for_positives() {
        let image = gradient_image();
        let neg = image.film_base();
        let pos = image.clone().with_positive(true).film_base();
        // R and G are ramps; B is flat, so its base is the same either way.
        for c in 0..2 {
            assert!(
                neg[c] > 0.95 && pos[c] < 0.05,
                "c{c}: {} vs {}",
                neg[c],
                pos[c]
            );
        }
        assert_eq!(neg[2], pos[2]);
    }

    #[test]
    fn focus_tilt_blurs_toward_the_right_edge() {
        // Stripes 1 mm wide: sharp steps between 0 and 1, so blur leaves values in between.
        let stripes: Film = |x, _, _| if (x * 5.0).fract() < 0.5 { 0.0 } else { 1.0 };
        let mut sim = Sim848::new(stripes);
        let dpi = 1000.0;
        let n = f848::CCD_PIXELS;
        let between = |line: &[f32]| line.iter().filter(|v| **v > 0.05 && **v < 0.95).count();
        let flat = sim.focused_line(0, n, 0.0, 0, 1, dpi, 0.0);
        assert_eq!(between(&flat), 0);
        sim.focus_tilt = 0.03;
        let tilted = sim.focused_line(0, n, 0.0, 0, 1, dpi, 0.0);
        let third = n as usize / 3;
        let (left, right) = (between(&tilted[..third]), between(&tilted[2 * third..]));
        assert!(right > 4 * left.max(1), "left {left}, right {right}");
    }

    #[test]
    fn nominal_focus_reads_the_magnification_through_a_shared_carriage_offset() {
        let k = crate::optics::Calibration::DEFAULT.constants();
        for dpi in [1000.0f32, 1575.0, 3200.0, 6300.0, 7900.0] {
            let (ccd, optic) = (k.ccd_pos(dpi), k.optic_pos(dpi));
            for shift in [0u32, 4000, 10000] {
                let (d, nominal) =
                    nominal_focus(&Calibration::DEFAULT, ccd + shift, optic + shift).unwrap();
                assert!((d - dpi).abs() < 2.0, "{dpi}: {d}");
                assert!((i64::from(nominal) - i64::from(ccd)).abs() <= 10, "{dpi}");
            }
        }
    }

    /// A 2 x 0.5 cm crop of the 60x60 frame at 800 dpi (take 4), the film's sharp focus
    /// `focus_error` steps off the calibration: the scan's info and its middle row. The crop's
    /// center line (where the sweep looks) runs between the chart's grid lines, not along one.
    fn focus_scan(film: Film, focus_error: i32, autofocus: bool) -> (ScanInfo, Vec<u16>) {
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        let mut sim = Sim848::new(film);
        sim.focus_error = focus_error;
        let mut scanner = Scanner::open(Box::new(sim)).unwrap();
        let mut req = ScanRequest::whole_frame(frame);
        req.dpi = Some(800.0);
        (req.crop_left, req.crop_top, req.crop_width, req.crop_height) = (2.0, 2.1, 2.0, 0.5);
        req.autofocus = autofocus;
        let a = scanner.acquire(&req, &mut ()).unwrap();
        let mid = a.height() / 2 * a.width as usize * 3;
        let row = a.data[mid..mid + a.width as usize * 3].to_vec();
        (a.info, row)
    }

    #[test]
    fn autofocus_finds_the_films_focus_and_sharpens_the_scan() {
        let sharpness = |row: &[u16]| crate::focus::focus_score(row, 1000.0);
        let (_, planned_sharp) = focus_scan(test_chart, 0, false);
        for error in [2000, -3500, 9000] {
            let (info, soft) = focus_scan(test_chart, error, false);
            assert_eq!(info.focus, FocusUse::Off);
            let (info, focused) = focus_scan(test_chart, error, true);
            let FocusUse::Corrected(by) = info.focus else {
                panic!("{error}: {:?}", info.focus);
            };
            assert!((by - error).abs() <= 25, "error {error}, corrected {by}");
            let (s_soft, s_focused) = (sharpness(&soft), sharpness(&focused));
            assert!(s_focused > 2.0 * s_soft, "{error}: {s_focused} vs {s_soft}");
            assert!(
                (s_focused - sharpness(&planned_sharp)).abs() < 0.05 * s_focused,
                "{error}: {s_focused}"
            );
        }
        // In focus as planned: the sweep leaves the carriages where they are.
        let (info, _) = focus_scan(test_chart, 0, true);
        assert!(
            matches!(info.focus, FocusUse::Corrected(by) if by.abs() <= 25),
            "{:?}",
            info.focus
        );
    }

    #[test]
    fn autofocus_keeps_the_plan_without_detail_or_beyond_the_sweep() {
        let (info, _) = focus_scan(|_, _, _| 0.5, 0, true);
        assert_eq!(info.focus, FocusUse::NoPeak);
        // Sharp focus 12000 steps off: the sweep's best line is at its edge.
        let (info, _) = focus_scan(test_chart, 12000, true);
        assert_eq!(info.focus, FocusUse::NoPeak);
    }

    #[test]
    fn the_sweep_reads_the_line_it_is_given_inside_the_crop() {
        // Detail only above 2.2 cm: the crop's middle line (2.25 cm) is plain.
        let film: Film = |x, y, c| if y < 2.2 { test_chart(x, y, c) } else { 0.5 };
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        let scan = |line: Option<f32>| {
            let mut sim = Sim848::new(film);
            sim.focus_error = 2000;
            let mut scanner = Scanner::open(Box::new(sim)).unwrap();
            let mut req = ScanRequest::whole_frame(frame);
            req.dpi = Some(800.0);
            (req.crop_left, req.crop_top, req.crop_width, req.crop_height) = (2.0, 2.0, 2.0, 0.5);
            req.autofocus = true;
            req.focus_line_cm = line;
            scanner.acquire(&req, &mut ()).unwrap().info.focus
        };
        assert_eq!(scan(None), FocusUse::NoPeak);
        // Outside the crop: ignored, the middle line again.
        assert_eq!(scan(Some(1.0)), FocusUse::NoPeak);
        assert!(matches!(scan(Some(2.1)), FocusUse::Corrected(by) if (by - 2000).abs() <= 25));
    }

    #[test]
    fn check_focus_sweeps_without_scanning() {
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        let mut sim = Sim848::new(test_chart);
        sim.focus_error = -1500;
        let mut scanner = Scanner::open(Box::new(sim)).unwrap();
        let mut req = ScanRequest::whole_frame(frame);
        req.dpi = Some(800.0);
        (req.crop_left, req.crop_top, req.crop_width, req.crop_height) = (2.0, 2.1, 2.0, 0.5);
        let sweep = scanner.check_focus(&req, &mut ()).unwrap();
        assert_eq!((sweep.range, sweep.scores.len()), (20000, 400));
        let by = sweep.offset.unwrap();
        assert!((by + 1500).abs() <= 25, "{by}");
        // The best line sits where the lens is `offset` from the plan.
        let best = crate::focus::best_line(&sweep.scores).unwrap();
        assert!((sweep.line_offset(best) - by).abs() <= 50);
        assert_eq!(
            (sweep.line_offset(0), sweep.line_offset(399)),
            (10000, -9950)
        );
        req.preview = true;
        assert!(scanner.check_focus(&req, &mut ()).is_err());
    }

    /// Forwards to a simulator and records each command, one ready poll standing for a wait.
    struct CdbTap {
        sim: Sim848,
        log: std::sync::Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
    }

    impl ScsiDevice for CdbTap {
        fn execute(&mut self, cdb: &[u8], data: DataPhase<'_>, t: Duration) -> Result<usize> {
            let mut log = self.log.lock().unwrap();
            if !(cdb[0] == 0xDF && log.last().is_some_and(|l| l[0] == 0xDF)) {
                log.push(cdb.to_vec());
            }
            drop(log);
            self.sim.execute(cdb, data, t)
        }
    }

    /// The sweep parks the drum on the film line and STOP leaves the holder pulled in there on
    /// the 848; neither a SET WINDOW back on the drum start nor drum home before STOP returned
    /// it. A check-focus starts the image scan as a scan does after its sweep, then stops it
    /// without reading a line.
    #[test]
    fn check_focus_starts_the_image_scan_and_stops_it() {
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        let log = std::sync::Arc::default();
        let tap = CdbTap {
            sim: Sim848::new(test_chart),
            log: std::sync::Arc::clone(&log),
        };
        let mut scanner = Scanner::open(Box::new(tap)).unwrap();
        let mut req = ScanRequest::whole_frame(frame);
        req.dpi = Some(800.0);
        (req.crop_left, req.crop_top, req.crop_width, req.crop_height) = (2.0, 2.1, 2.0, 0.5);
        scanner.check_focus(&req, &mut ()).unwrap();
        let log = log.lock().unwrap().clone();
        let ops: Vec<u8> = log.iter().map(|c| c[0]).collect();
        let n = ops.len();
        // The sweep's last READ and STOP, the image window and SCAN, then STOP and a ready poll.
        assert_eq!(
            ops[n - 9..],
            [0x28, 0xDB, 0xDF, 0x24, 0xDF, 0x1B, 0xDF, 0xDB, 0xDF],
            "{ops:02x?}"
        );
        assert_eq!(log[n - 4], crate::cdb::scan(1, 0).bytes);
        // The same SCAN a scan sends after its sweep, and no motor move.
        let mut scan = Vec::new();
        let tap = CdbTap {
            sim: Sim848::new(test_chart),
            log: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
        };
        let scan_log = std::sync::Arc::clone(&tap.log);
        let mut scanner = Scanner::open(Box::new(tap)).unwrap();
        req.autofocus = true;
        scanner.acquire(&req, &mut ()).unwrap();
        scan.extend(
            scan_log
                .lock()
                .unwrap()
                .iter()
                .filter(|c| c[0] == 0x1B)
                .cloned(),
        );
        assert_eq!(scan.last(), Some(&log[n - 4]));
        assert!(!ops.contains(&0xE0));
    }

    #[test]
    fn previews_never_focus() {
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        let mut sim = Sim848::new(test_chart);
        sim.focus_error = 2000;
        let mut scanner = Scanner::open(Box::new(sim)).unwrap();
        let mut req = ScanRequest::whole_frame(frame);
        req.preview = true;
        req.autofocus = true;
        assert_eq!(
            scanner.acquire(&req, &mut ()).unwrap().info.focus,
            FocusUse::Off
        );
    }

    #[test]
    fn bad_image_dimensions_are_rejected() {
        assert!(SimImage::new(0, 4, Arc::new(vec![])).is_none());
        assert!(SimImage::new(2, 2, Arc::new(vec![0; 11])).is_none());
    }

    #[test]
    fn holder_detection_reads_the_code_strip() {
        use crate::holders::Detection;
        let mut sim = Sim848::new(test_chart);
        sim.holder = Some(0x7707);
        let mut scanner = Scanner::open(Box::new(sim)).unwrap();
        assert_eq!(scanner.detect_holder(&()).unwrap(), Detection::Code(0x7707));
        let mut empty = Sim848::new(test_chart);
        empty.holder = None;
        let mut scanner = Scanner::open(Box::new(empty)).unwrap();
        assert_eq!(scanner.detect_holder(&()).unwrap(), Detection::Empty);
    }

    #[test]
    fn holder_swap_faults_change_what_the_strip_shows_and_replug_clears_them() {
        use crate::holders::Detection;
        let faults = SimFaults::default();
        let mut sim = Sim848::new(test_chart);
        sim.holder = Some(0x760a);
        sim.faults = faults.clone();
        let mut scanner = Scanner::open(Box::new(sim)).unwrap();
        assert_eq!(scanner.detect_holder(&()).unwrap(), Detection::Code(0x760a));
        faults.apply("holder=7707").unwrap();
        assert_eq!(scanner.detect_holder(&()).unwrap(), Detection::Code(0x7707));
        faults.apply("holder=none").unwrap();
        assert_eq!(scanner.detect_holder(&()).unwrap(), Detection::Empty);
        faults.apply("holder-after=3:760a").unwrap();
        assert!(faults.apply("holder-after=x").is_err());
        assert!(faults.apply("holder=zz").is_err());
        assert_eq!(scanner.detect_holder(&()).unwrap(), Detection::Empty);
        faults.replug();
        assert_eq!(scanner.detect_holder(&()).unwrap(), Detection::Code(0x760a));
    }

    #[test]
    fn acquire_reports_identity_target_and_frame_for_preview_and_scan() {
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        let mut scanner = Scanner::open(Box::new(Sim848::new(test_chart))).unwrap();
        let (name, serial) = scanner.identity();
        assert_eq!(serial, "SIM0000848");
        let name = name.to_owned();
        assert!(!name.trim().is_empty());

        let mut preview = ScanRequest::whole_frame(frame);
        preview.preview = true;
        preview.white_target = 16000.0;
        let a = scanner.acquire(&preview, &mut ()).unwrap();
        assert_eq!(a.data.len(), a.width as usize * a.height() * 3);
        assert_eq!(a.height() as u32, a.info.plan.lines);
        assert_eq!(a.info.serial, "SIM0000848");
        assert_eq!(a.info.scanner, name);
        assert!(a.info.integration_time > 0);
        assert_eq!(a.info.white_target, 16000.0);
        assert_eq!(a.info.frame, frame);

        let mut req = ScanRequest::whole_frame(frame);
        req.dpi = Some(800.0);
        req.crop_height = 1.0;
        let b = scanner.acquire(&req, &mut ()).unwrap();
        assert_eq!(b.info.white_target, req.white_target);
        assert_eq!(b.info.serial, a.info.serial);
        assert_eq!(b.data.len(), b.width as usize * b.height() * 3);
    }

    #[test]
    fn acquire_records_provenance_facts() {
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        let mut scanner = Scanner::open(Box::new(Sim848::new(test_chart))).unwrap();
        let mut req = ScanRequest::whole_frame(frame);
        req.dpi = Some(800.0);
        req.crop_left = 0.5;
        req.crop_top = 1.0;
        req.crop_width = 2.0;
        req.crop_height = 1.0;
        let a = scanner.acquire(&req, &mut ()).unwrap();
        assert_eq!(a.info.serial, "SIM0000848");
        assert!(a.info.integration_time > 0);
        assert!(a.info.firmware.starts_with('R'), "{}", a.info.firmware);
        assert_eq!(
            a.info.crop_cm,
            CropCm {
                left: 0.5,
                top: 1.0,
                width: 2.0,
                height: 1.0
            }
        );
        assert!(a.info.scan_time > 1_600_000_000);
        // The first scan measures its own calibration.
        assert!(!a.info.calibration.reused);
        assert_eq!(a.info.calibration.age, Duration::ZERO);
        assert_eq!(a.info.calibration.taken, a.info.scan_time);
        // The same plan again reuses it.
        let b = scanner.acquire(&req, &mut ()).unwrap();
        assert!(b.info.calibration.reused);
        assert!(b.info.calibration.taken <= b.info.scan_time);
    }

    /// Forwards to a `Sim848` and records the `ScanMode` commands (mode, sub) for opcode checks.
    struct Probe {
        sim: Sim848,
        modes: std::sync::Arc<std::sync::Mutex<Vec<(u8, u8)>>>,
    }

    impl ScsiDevice for Probe {
        fn execute(&mut self, cdb: &[u8], data: DataPhase<'_>, t: Duration) -> Result<usize> {
            if cdb[0] == 0xF0 {
                let sub = cdb[2] * 2 + cdb[4];
                self.modes.lock().unwrap().push((cdb[3], sub));
            }
            self.sim.execute(cdb, data, t)
        }
    }

    struct TestClock(std::sync::Arc<std::sync::atomic::AtomicU64>);

    impl crate::calib_cache::Clock for TestClock {
        fn now(&self) -> Duration {
            Duration::from_secs(self.0.load(std::sync::atomic::Ordering::SeqCst))
        }
    }

    /// A scanner on the simulator with a controllable clock (seconds) and a mode log.
    struct Rig {
        scanner: Scanner,
        modes: std::sync::Arc<std::sync::Mutex<Vec<(u8, u8)>>>,
        secs: std::sync::Arc<std::sync::atomic::AtomicU64>,
    }

    impl Rig {
        fn new() -> Rig {
            let modes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let secs = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
            let probe = Probe {
                sim: Sim848::new(test_chart),
                modes: modes.clone(),
            };
            let mut scanner = Scanner::open(Box::new(probe)).unwrap();
            scanner.set_clock(Box::new(TestClock(secs.clone())));
            Rig {
                scanner,
                modes,
                secs,
            }
        }

        fn advance(&self, s: u64) {
            self.secs.fetch_add(s, std::sync::atomic::Ordering::SeqCst);
        }

        fn scan(&mut self, dpi: f32) -> Vec<u16> {
            let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
            let mut req = ScanRequest::whole_frame(frame);
            req.dpi = Some(dpi);
            req.crop_height = 1.0;
            self.scanner.acquire(&req, &mut ()).unwrap().data
        }

        /// (black-offset refreshes, white reads, dark reads) so far.
        fn counts(&self) -> (usize, usize, usize) {
            let m = self.modes.lock().unwrap();
            let n = |want: (u8, u8)| m.iter().filter(|&&x| x == want).count();
            (n((0, 1)), n((1, 2)), n((0, 2)))
        }
    }

    #[test]
    fn identical_scans_calibrate_once_and_match_per_scan_calibration() {
        let mut reuse = Rig::new();
        let first = reuse.scan(800.0);
        for _ in 0..4 {
            reuse.advance(5);
            assert_eq!(reuse.scan(800.0), first);
        }
        assert_eq!(reuse.counts(), (1, 1, 1));

        let mut every = Rig::new();
        every.scanner.cal_policy.calibrate_every_scan = true;
        for _ in 0..3 {
            every.advance(5);
            assert_eq!(
                every.scan(800.0),
                first,
                "reuse must match calibrating each scan"
            );
        }
        // Black offset still follows its own timer; dark and white run every scan.
        assert_eq!(every.counts(), (1, 3, 3));
    }

    #[test]
    fn a_different_dpi_recalibrates() {
        let mut rig = Rig::new();
        rig.scan(800.0);
        rig.scan(1600.0);
        assert_eq!(rig.counts(), (1, 2, 2));
        rig.scan(1600.0);
        assert_eq!(rig.counts(), (1, 2, 2));
    }

    #[test]
    fn idle_gap_recalibrates_dark_and_white_only() {
        let mut rig = Rig::new();
        rig.scanner.cal_policy.idle_limit = Duration::from_secs(30);
        rig.scan(800.0);
        rig.advance(20);
        rig.scan(800.0);
        assert_eq!(rig.counts(), (1, 1, 1));
        rig.advance(35); // past the idle limit, before the 1 minute black-offset timer
        rig.scan(800.0);
        assert_eq!(rig.counts(), (1, 2, 2));
    }

    #[test]
    fn black_offset_refresh_follows_the_backoff_and_drops_the_cache() {
        let mut rig = Rig::new();
        rig.scan(800.0); // t=0, first refresh, next in 1 minute
        rig.advance(59);
        rig.scan(800.0);
        assert_eq!(rig.counts(), (1, 1, 1));
        rig.advance(1); // t=60
        rig.scan(800.0);
        assert_eq!(rig.counts(), (2, 2, 2), "refresh invalidates the cache");
        rig.advance(119); // next interval is 2 minutes
        rig.scan(800.0);
        assert_eq!(rig.counts(), (2, 2, 2));
        rig.advance(1);
        rig.scan(800.0);
        assert_eq!(rig.counts(), (3, 3, 3));
        // The following intervals are 4, 8 and 15 minutes, then 15 again.
        for (minutes, refreshes) in [(4u64, 4), (8, 5), (15, 6), (15, 7)] {
            rig.advance(minutes * 60);
            rig.scan(800.0);
            assert_eq!(rig.counts().0, refreshes);
            // Scans minutes apart stay within the 10 minute idle limit for the short intervals.
        }
    }

    // ---- faults -------------------------------------------------------------------------

    use crate::calib_cache::Clock;

    /// A clock that moves only when slept on, so deadlines pass instantly.
    #[derive(Clone, Default)]
    struct FastClock(std::sync::Arc<std::sync::Mutex<Duration>>);

    impl Clock for FastClock {
        fn now(&self) -> Duration {
            *self.0.lock().unwrap()
        }
        fn sleep(&self, d: Duration) {
            *self.0.lock().unwrap() += d;
        }
    }

    /// When a [`Tap`] cancels: on the first command matching it.
    #[derive(Clone, Copy, Debug)]
    enum CancelAt {
        Never,
        /// White calibration (`ScanMode(1, 2)`).
        Calibration,
        /// SCAN (0x1B).
        ScanStart,
        /// The Nth image READ after SCAN.
        Transfer(usize),
    }

    /// Forwards to a simulator, records every opcode and sets the cancel flag at a phase.
    struct Tap {
        sim: Sim848,
        log: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
        at: CancelAt,
        /// Index in the log where the cancel was set.
        canceled_at: std::sync::Arc<std::sync::Mutex<Option<usize>>>,
    }

    impl ScsiDevice for Tap {
        fn execute(&mut self, cdb: &[u8], data: DataPhase<'_>, t: Duration) -> Result<usize> {
            let mut log = self.log.lock().unwrap();
            log.push(cdb[0]);
            let started = log.iter().position(|&o| o == 0x1B);
            let hit = match self.at {
                CancelAt::Never => false,
                CancelAt::Calibration => cdb[0] == 0xF0 && cdb[2..5] == [1, 1, 0],
                CancelAt::ScanStart => cdb[0] == 0x1B,
                CancelAt::Transfer(n) => {
                    started.is_some_and(|s| log[s..].iter().filter(|&&o| o == 0x28).count() == n)
                }
            };
            let mut at = self.canceled_at.lock().unwrap();
            if hit && at.is_none() {
                *at = Some(log.len() - 1);
                self.cancel
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
            drop((log, at));
            self.sim.execute(cdb, data, t)
        }
    }

    struct Flag(std::sync::Arc<std::sync::atomic::AtomicBool>);

    impl crate::scanner::Observer for Flag {
        fn canceled(&self) -> bool {
            self.0.load(std::sync::atomic::Ordering::Relaxed)
        }
    }

    /// A scanner on a tapped simulator with `faults`, on a [`FastClock`].
    struct Bench {
        scanner: Scanner,
        log: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
        canceled_at: std::sync::Arc<std::sync::Mutex<Option<usize>>>,
        clock: FastClock,
    }

    impl Bench {
        fn new(faults: &SimFaults, at: CancelAt) -> Bench {
            let mut sim = Sim848::new(test_chart);
            sim.faults = faults.clone();
            let tap = Tap {
                sim,
                log: Default::default(),
                cancel: Default::default(),
                at,
                canceled_at: Default::default(),
            };
            let (log, cancel, canceled_at) =
                (tap.log.clone(), tap.cancel.clone(), tap.canceled_at.clone());
            let mut scanner = Scanner::open(Box::new(tap)).unwrap();
            let clock = FastClock::default();
            scanner.set_clock(Box::new(clock.clone()));
            Bench {
                scanner,
                log,
                cancel,
                canceled_at,
                clock,
            }
        }

        fn scan(&mut self, preview: bool) -> crate::Result<crate::scanner::Acquired> {
            let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
            let mut req = ScanRequest::whole_frame(frame);
            req.dpi = Some(800.0);
            req.crop_height = 1.0;
            req.preview = preview;
            self.log.lock().unwrap().clear();
            self.scanner.acquire(&req, &mut Flag(self.cancel.clone()))
        }

        fn log(&self) -> Vec<u8> {
            self.log.lock().unwrap().clone()
        }

        /// Opcodes from the one the fault or cancel hit to the end.
        fn after_cancel(&self) -> Vec<u8> {
            let at = self.canceled_at.lock().unwrap().expect("canceled");
            self.log()[at..].to_vec()
        }
    }

    /// The scan ended with STOP and a ready poll: the scanner is idle.
    fn ends_stopped(log: &[u8]) {
        let n = log.len();
        assert!(
            n >= 2 && log[n - 2] == 0xDB && log[n - 1] == 0xDF,
            "{log:02x?}"
        );
    }

    #[test]
    fn busy_reads_are_resent_and_the_scan_matches_a_clean_one() {
        let clean = Bench::new(&SimFaults::default(), CancelAt::Never)
            .scan(false)
            .unwrap();
        let faults = SimFaults::default();
        faults.busy_reads(7);
        let mut b = Bench::new(&faults, CancelAt::Never);
        let busy = b.scan(false).unwrap();
        assert_eq!(busy.data, clean.data);
        // 30+60+120+240+480+500+500 ms of backoff on the injected clock.
        assert_eq!(b.clock.now(), Duration::from_millis(1930));
    }

    #[test]
    fn a_read_that_stays_busy_fails_at_its_deadline_and_stops_the_scanner() {
        let faults = SimFaults::default();
        let mut b = Bench::new(&faults, CancelAt::Never);
        faults.busy_reads(u32::MAX);
        let err = b.scan(false).unwrap_err();
        let crate::Error::NotResponding(m) = &err else {
            panic!("{err:?}")
        };
        assert!(m.contains("reading lines"), "{m}");
        // The first READ is a calibration read of 10 lines before exposure is set: the floor.
        assert_eq!(b.clock.now(), crate::retry::BUSY_FLOOR);
        // STOP was sent, but no ready wait: after a timeout that would only add another.
        assert_eq!(b.log().last(), Some(&0xDB));
        faults.replug();
        b.scan(false).unwrap();
    }

    #[test]
    fn a_scanner_that_never_gets_ready_fails_before_changing_state() {
        let faults = SimFaults::default();
        let mut b = Bench::new(&faults, CancelAt::Never);
        faults.busy_polls(u32::MAX);
        let err = b.scan(false).unwrap_err();
        assert!(matches!(err, crate::Error::NotResponding(_)), "{err:?}");
        assert_eq!(b.clock.now(), Duration::from_secs(30));
        // Only reads: the calibration pages, then status polls.
        assert!(
            b.log().iter().all(|&o| o == 0x5A || o == 0xDF),
            "{:02x?}",
            b.log()
        );
    }

    #[test]
    fn busy_status_is_resent_only_for_read_only_commands() {
        let faults = SimFaults::default();
        let mut b = Bench::new(&faults, CancelAt::Never);
        // MODE SENSE only reads: resent until it gets through.
        let mode_senses = |b: &mut Bench| {
            b.log.lock().unwrap().clear();
            b.scanner.conf().unwrap();
            b.log().iter().filter(|&&o| o == 0x5A).count()
        };
        let clean = mode_senses(&mut b);
        faults.busy_status(Some(0x5A), 3);
        assert_eq!(mode_senses(&mut b), clean + 3);
        // SCAN MODE changes state: sent once, the error ends the scan, which is then stopped.
        faults.busy_status(Some(0xF0), 1);
        let err = b.scan(false).unwrap_err();
        assert!(
            matches!(
                err,
                crate::Error::Transport(flextight_transport::TransportError::Busy)
            ),
            "{err:?}"
        );
        assert_eq!(b.log().iter().filter(|&&o| o == 0xF0).count(), 1);
        ends_stopped(&b.log());
    }

    #[test]
    fn a_sense_error_fails_the_scan_with_its_code_and_stops() {
        let faults = SimFaults::default();
        let mut b = Bench::new(&faults, CancelAt::Never);
        // Black offset (the first SCAN MODE) is refused; an unknown code, not the exposure one.
        faults.sense(Some(0xF0), &[0x0931]);
        let err = b.scan(false).unwrap_err();
        assert!(
            matches!(err, crate::Error::Scanner { code: 0x0931 }),
            "{err:?}"
        );
        ends_stopped(&b.log());
        // A sequence on the auto-exposure step: saturation (0x0900) makes the driver fall back
        // to the CCD shutter loop, as FlexColor does, and the scan completes.
        let mut b = Bench::new(&faults, CancelAt::Never);
        b.scan(false).unwrap(); // black offset done, calibration cached
        b.scanner.cal_policy.calibrate_every_scan = true;
        faults.sense(Some(0xF0), &[0x0900]);
        let a = b.scan(false).unwrap();
        assert!(a.info.shutter > 0, "shutter loop used");
        // 0x09F0 on a READ is the scanner's own cancel.
        faults.sense(Some(0x28), &[0x09F0]);
        assert!(matches!(b.scan(false), Err(crate::Error::Canceled)));
        ends_stopped(&b.log());
    }

    #[test]
    fn cancel_works_in_every_phase_and_leaves_the_scanner_stopped() {
        for (at, preview) in [
            (CancelAt::Calibration, false),
            (CancelAt::ScanStart, false),
            (CancelAt::Transfer(2), true),
            (CancelAt::Transfer(5), false),
        ] {
            let mut b = Bench::new(&SimFaults::default(), at);
            let r = b.scan(preview);
            assert!(matches!(r, Err(crate::Error::Canceled)), "{at:?}: {r:?}");
            let after = b.after_cancel();
            ends_stopped(&after);
            // Nothing but the current step, STOP and the ready poll after the cancel.
            assert!(after.len() <= 4, "{at:?}: {after:02x?}");
        }
    }

    #[test]
    fn unplug_mid_transfer_fails_at_once_and_a_replug_scans_again() {
        let faults = SimFaults::default();
        let mut b = Bench::new(&faults, CancelAt::Never);
        faults.unplug_after(3);
        let err = b.scan(false).unwrap_err();
        assert!(err.is_disconnect(), "{err:?}");
        assert!(err.to_string().contains("disconnected"), "{err}");
        // Nothing is sent to a scanner that is gone.
        assert_eq!(b.log().last(), Some(&0x28));
        assert_eq!(b.clock.now(), Duration::ZERO);

        let source = crate::discovery::SimSource::new(SimConfig {
            faults: faults.clone(),
            ..SimConfig::default()
        });
        assert!(source.candidate().open().err().unwrap().is_disconnect());
        faults.replug();
        let mut again = source.candidate().open().unwrap();
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        let mut req = ScanRequest::whole_frame(frame);
        req.preview = true;
        again.acquire(&req, &mut ()).unwrap();
    }

    #[test]
    fn an_unplug_mid_transfer_keeps_the_rows_read() {
        let faults = SimFaults::default();
        let source = crate::discovery::SimSource::new(SimConfig {
            faults: faults.clone(),
            ..SimConfig::default()
        });
        let mut s = source.candidate().open().unwrap();
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        let mut req = ScanRequest::whole_frame(frame);
        req.preview = true;
        faults.unplug_after(3);
        let mut rows = 0;
        let f = s
            .acquire_streaming(&req, &mut (), |_, _, _| rows += 1)
            .unwrap_err();
        assert!(f.error.is_disconnect(), "{:?}", f.error);
        let partial = f.partial.expect("rows were read");
        assert!(rows > 0 && partial.height() == rows, "{rows} rows streamed");
        assert!(partial.height() < partial.info.plan.lines as usize);
        assert_eq!(partial.data.len(), rows * partial.width as usize * 3);
        assert_eq!(partial.data.capacity(), partial.data.len());

        // Before the first image READ there is nothing to keep.
        faults.replug();
        let mut s = source.candidate().open().unwrap();
        faults.unplug_after(0);
        let f = s
            .acquire_streaming(&req, &mut (), |_, _, _| {})
            .unwrap_err();
        assert!(f.error.is_disconnect() && f.partial.is_none(), "{f:?}");
    }

    #[test]
    fn a_stall_mid_transfer_times_out_and_tries_to_stop() {
        let faults = SimFaults::default();
        let mut b = Bench::new(&faults, CancelAt::Never);
        faults.stall_after(2);
        let err = b.scan(false).unwrap_err();
        assert!(matches!(err, crate::Error::NotResponding(_)), "{err:?}");
        assert!(err.to_string().contains("stopped responding"), "{err}");
        let log = b.log();
        assert_eq!(&log[log.len() - 2..], [0x28, 0xDB]);
    }

    #[test]
    fn a_scan_fills_a_buffer_reserved_from_its_plan() {
        let mut b = Bench::new(&SimFaults::default(), CancelAt::Never);
        let a = b.scan(false).unwrap();
        assert_eq!(
            a.data.len(),
            a.info.plan.width as usize * a.info.plan.lines as usize * 3
        );
        assert_eq!(a.data.capacity(), a.data.len());
    }

    #[test]
    fn a_scan_too_large_to_hold_fails_before_scan() {
        let mut b = Bench::new(&SimFaults::default(), CancelAt::Never);
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        let mut req = ScanRequest::whole_frame(frame);
        // u32::MAX lines of 7992 pixels: 206 TB, past any address space.
        req.crop_height = 1.0e9;
        let err = b.scanner.acquire(&req, &mut ()).unwrap_err();
        assert!(matches!(err, crate::Error::InvalidRequest(_)), "{err:?}");
        assert!(err.to_string().contains("MB of memory"), "{err}");
        assert!(!b.log().contains(&0x1B), "{:02x?}", b.log());
    }

    /// Opcodes of the image stream: from SCAN to the end.
    fn stream(log: &[u8]) -> &[u8] {
        let start = log.iter().position(|&o| o == 0x1B).expect("SCAN sent");
        &log[start..]
    }

    #[test]
    fn image_reads_wait_for_scanned_lines_after_reading_the_mainboard_page() {
        let mut clean = Bench::new(&SimFaults::default(), CancelAt::Never);
        let want = clean.scan(false).unwrap();
        let clean_reads = stream(&clean.log()).iter().filter(|&&o| o == 0x28).count();

        let faults = SimFaults::default();
        faults.slow_lines(3);
        let mut b = Bench::new(&faults, CancelAt::Never);
        let got = b.scan(false).unwrap();
        assert_eq!(got.data, want.data);
        let log = b.log();
        let s = stream(&log);
        // Every READ follows a Mainboard page read, as in FlexColor, and none was sent before
        // its lines were scanned (a "not ready" answer would have been resent).
        for (i, &o) in s.iter().enumerate() {
            if o == 0x28 {
                assert_eq!(s[i - 1], 0x5A, "{s:02x?}");
            }
        }
        assert_eq!(s.iter().filter(|&&o| o == 0x28).count(), clean_reads);
        assert!(!b.scanner.line_counter_ignored);
    }

    #[test]
    fn a_counter_one_past_the_window_keeps_the_next_scan_waiting() {
        // The 848's counter ends one line past the SET WINDOW lines; that is not a reason to
        // stop waiting on it for the rest of the connection.
        let faults = SimFaults::default();
        faults.slow_lines(1);
        let mut b = Bench::new(&faults, CancelAt::Never);
        b.scan(false).unwrap();
        assert!(!b.scanner.line_counter_ignored);
        b.scan(false).unwrap();
        assert!(!b.scanner.line_counter_ignored);
        let log = b.log();
        let second = &log[log.iter().rposition(|&o| o == 0x1B).unwrap()..];
        for (i, &o) in second.iter().enumerate() {
            if o == 0x28 {
                assert_eq!(second[i - 1], 0x5A, "{second:02x?}");
            }
        }
    }

    #[test]
    fn a_counter_that_never_moves_is_dropped_and_not_ready_reads_take_over() {
        let clean = Bench::new(&SimFaults::default(), CancelAt::Never)
            .scan(false)
            .unwrap();
        let faults = SimFaults::default();
        faults.slow_lines(3);
        faults.line_counter_off();
        let mut b = Bench::new(&faults, CancelAt::Never);
        assert_eq!(b.scan(false).unwrap().data, clean.data);
        assert!(b.scanner.line_counter_ignored);
        // The next scan does not wait on it again: no page read inside the stream.
        b.scan(false).unwrap();
        assert!(!stream(&b.log()).contains(&0x5A), "{:02x?}", b.log());
    }

    /// Forwards to a simulator but refuses MODE SENSE once SCAN has been sent.
    struct RefusePageInScan {
        sim: Sim848,
        scanning: bool,
    }

    impl ScsiDevice for RefusePageInScan {
        fn execute(&mut self, cdb: &[u8], data: DataPhase<'_>, t: Duration) -> Result<usize> {
            self.scanning |= cdb[0] == 0x1B;
            if self.scanning && cdb[0] == 0x5A {
                return Err(TransportError::CheckCondition(Sense {
                    raw: vec![
                        0x70, 0, 0x05, 0, 0, 0, 0, 10, 0, 0, 0, 0, 0x24, 0, 0, 0, 0, 0,
                    ],
                }));
            }
            self.sim.execute(cdb, data, t)
        }
    }

    #[test]
    fn a_refused_mainboard_page_falls_back_to_plain_reads() {
        let mut clean = Scanner::open(Box::new(Sim848::new(test_chart))).unwrap();
        let mut refused = Scanner::open(Box::new(RefusePageInScan {
            sim: Sim848::new(test_chart),
            scanning: false,
        }))
        .unwrap();
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        let mut req = ScanRequest::whole_frame(frame);
        req.preview = true;
        let want = clean.acquire(&req, &mut ()).unwrap();
        let got = refused.acquire(&req, &mut ()).unwrap();
        assert_eq!(got.data, want.data);
        assert!(refused.line_counter_ignored);
    }

    #[test]
    fn a_too_bright_dark_moves_the_drum_home_before_the_retry() {
        let mut c = Bench::new(&SimFaults::default(), CancelAt::Never);
        let clean = c.scan(false).unwrap();
        assert!(
            !c.log().contains(&0xE0),
            "no drum move without a bright dark"
        );
        let faults = SimFaults::default();
        faults.lit_dark();
        let mut b = Bench::new(&faults, CancelAt::Never);
        assert_eq!(b.scan(false).unwrap().data, clean.data);
        let log = b.log();
        let mv = log.iter().position(|&o| o == 0xE0).expect("drum moved");
        // Then a ready wait and the second dark mode switch, as FlexColor does.
        assert_eq!(log[mv + 1], 0xDF, "{log:02x?}");
        assert!(log[mv..].contains(&0xF0));
    }

    #[test]
    fn a_dark_still_out_of_range_after_the_retry_warns_and_scans() {
        let faults = SimFaults::default();
        faults.stuck_dark(1200);
        let mut b = Bench::new(&faults, CancelAt::Never);
        let first = b.scan(false).expect("FlexColor scans on with a bad dark");
        assert_eq!(first.info.warnings.len(), 1, "{:?}", first.info.warnings);
        assert!(first.info.warnings[0].contains("max 1200"));
        // Not cached: the next scan measures the dark again.
        let second = b.scan(false).unwrap();
        assert!(!second.info.calibration.reused);
        assert_eq!(second.info.warnings.len(), 1);
    }

    #[test]
    fn a_saturated_dark_fails_the_scan() {
        let faults = SimFaults::default();
        faults.stuck_dark(16383);
        let mut b = Bench::new(&faults, CancelAt::Never);
        let e = b.scan(false).unwrap_err();
        assert!(e.to_string().contains("dark calibration broken"), "{e}");
    }

    #[test]
    fn a_dim_holder_read_that_reads_fine_again_keeps_the_calibration() {
        let faults = SimFaults::default();
        let mut b = Bench::new(&faults, CancelAt::Never);
        b.scanner.detect_holder(&()).unwrap();
        assert!(!b.scan(true).unwrap().info.calibration.reused);
        faults.dim_holder_reads(1);
        let (_, reads) = b.scanner.detect_holder_reads(&()).unwrap();
        assert_eq!(reads.len(), 2, "one reread");
        assert!(reads[0].white * 2 < reads[1].white);
        let next = b.scan(true).unwrap();
        assert!(next.info.calibration.reused);
        assert!(next.info.warnings.is_empty());
    }

    #[test]
    fn a_holder_read_dim_twice_drops_the_cached_calibration_and_warns() {
        let faults = SimFaults::default();
        let mut b = Bench::new(&faults, CancelAt::Never);
        b.scanner.detect_holder(&()).unwrap();
        b.scan(true).unwrap();
        faults.dim_holder_reads(2);
        let (_, reads) = b.scanner.detect_holder_reads(&()).unwrap();
        assert_eq!(reads.len(), 2);
        let next = b.scan(true).unwrap();
        assert!(!next.info.calibration.reused, "calibrated afresh");
        let [w] = next.info.warnings.as_slice() else {
            panic!("{:?}", next.info.warnings);
        };
        assert!(w.contains(&format!("first {}", reads[0].white)), "{w}");
        // The warning goes with that scan only, and the fresh calibration is reused after.
        let after = b.scan(true).unwrap();
        assert!(after.info.calibration.reused && after.info.warnings.is_empty());
    }

    #[test]
    fn fault_specs_parse() {
        let f = SimFaults::default();
        for spec in [
            "busy=3",
            "busy-reads=forever",
            "busy-status=f0:2",
            "busy-status=1",
            "sense=f0:0900,0902",
            "sense=09f0",
            "stall-after=4",
            "unplug-after=0",
            "stall",
            "unplug",
            "replug",
            "slow-lines=5",
            "line-counter-off",
            "lit-dark",
            "dark=900",
            "dim-holder=2",
        ] {
            f.apply(spec).unwrap_or_else(|e| panic!("{e}"));
        }
        assert!(!f.unplugged());
        f.apply("unplug").unwrap();
        assert!(f.unplugged());
        for bad in [
            "",
            "busy=x",
            "sense=zz",
            "sense=f0:",
            "melt",
            "stall-after=-1",
        ] {
            assert!(f.apply(bad).is_err(), "{bad:?}");
        }
    }
}
