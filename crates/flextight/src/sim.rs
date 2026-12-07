//! A simulated Flextight 848 speaking the protocol-2 command set. It exists to exercise the
//! driver and the app without hardware; its behavior mirrors what the driver expects, so it
//! cannot prove the driver matches a real scanner.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use flextight_transport::{DataPhase, Result, ScsiDevice, Sense, TransportError};

use crate::cdb::Window;
use crate::model::f848;
use crate::pages;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Idle,
    White,
    Dark,
    Image,
    /// Frame-id read: the CCD sees the holder's code strip (`ScanMode(2,0,1)`).
    FrameId,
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
}

impl SimStrip {
    /// A strip by name, with the code of the holder it goes in: `35mm` (six 24x36 on the
    /// 24x36x6 holder), `120` (three 6x6 on the 60x60x3 holder) or `single` (one 6x7 on the
    /// 60x70 holder). Options follow after commas: `positive`, `bw`, `bwpos`, `skew=DEGREES`,
    /// `blank=INDEX`, `pitch=CM` (frame spacing), e.g. `35mm,positive,skew=1.5`.
    pub fn parse(spec: &str) -> Option<(SimStrip, u16)> {
        let mut parts = spec.split(',').map(str::trim);
        let (frame, holder, film_w, size, count, pitch) = match parts.next()? {
            "35mm" => ("24x36x6", 0x770c, 3.5, (2.4, 3.6), 6, 3.8),
            "120" => ("60x60x3", 0x770b, 6.15, (5.6, 5.6), 3, 6.0),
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

/// "instant"/"0" = 0, otherwise a positive multiplier with an optional trailing "x".
pub fn parse_speed(v: &str) -> Option<f32> {
    let v = v.trim().to_ascii_lowercase();
    if v == "instant" {
        return Some(0.0);
    }
    let n: f32 = v.trim_end_matches('x').parse().ok()?;
    (n.is_finite() && n >= 0.0).then_some(n)
}

/// What the simulated 848 has loaded: everything [`SimSource`](crate::discovery::SimSource)
/// needs to build a fresh [`Sim848`] for each connection.
#[derive(Clone, Debug)]
pub struct SimConfig {
    /// A real image on the film in place of the test chart (see [`Sim848::with_image`]). The
    /// caller decodes it; [`SimConfig::image_path_from_env`] names the file.
    pub image: Option<SimImage>,
    /// A synthetic strip in place of the film model.
    pub strip: Option<SimStrip>,
    /// Code of the inserted holder; None = empty drum.
    pub holder: Option<u16>,
    pub speed: SimSpeed,
    /// Film tilted against the focal plane (see [`Sim848::focus_tilt`]), blur radius in mm at
    /// the right edge of the field.
    pub focus_tilt_mm: f32,
}

impl Default for SimConfig {
    fn default() -> SimConfig {
        SimConfig {
            image: None,
            strip: None,
            holder: Sim848::DEFAULT_HOLDER,
            speed: SimSpeed::default(),
            focus_tilt_mm: 0.0,
        }
    }
}

impl SimConfig {
    /// The default config changed by the simulator's environment variables:
    /// - `FLEXDRUM_SIM_STRIP=35mm,skew=1.5` scans a synthetic strip in its own holder
    ///   ([`SimStrip::parse`]).
    /// - `FLEXDRUM_SIM_HOLDER=7707` (hex code) or `none` picks the inserted holder.
    /// - `FLEXDRUM_SIM_FOCUS_TILT=0.3` tilts the film: sharp at the left edge of the field,
    ///   blurred by 0.3 mm at the right.
    ///
    /// Speed (`FLEXDRUM_SIM_SPEED`, [`SimSpeed::from_env`]) and the image
    /// ([`SimConfig::image_path_from_env`]) are left to the caller.
    pub fn from_env() -> SimConfig {
        let mut c = SimConfig::default();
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
        c
    }

    /// `FLEXDRUM_SIM_IMAGE`: a scan file (3F or TIFF) for the simulator to scan instead of its
    /// test chart. Decoding it is up to the caller.
    pub fn image_path_from_env() -> Option<std::path::PathBuf> {
        std::env::var_os("FLEXDRUM_SIM_IMAGE").map(Into::into)
    }

    /// A simulator in this state, as it is after power-on.
    pub fn build(&self) -> Sim848 {
        let mut sim = Sim848::new(test_chart);
        if let Some(image) = &self.image {
            sim = sim.with_image(image.clone());
        }
        if let Some(strip) = &self.strip {
            sim = sim.with_strip(strip.clone());
        }
        sim.holder = self.holder;
        sim.speed = self.speed.clone();
        sim.focus_tilt = self.focus_tilt_mm / 10.0;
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

pub struct Sim848 {
    film: Film,
    /// Real image on the film in place of the film model inside its area.
    image: Option<PlacedImage>,
    /// Synthetic strip in place of the film model everywhere.
    strip: Option<SimStrip>,
    window: Window,
    mode: Mode,
    line: u32,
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
    /// When the modeled scanner finishes its current work, in wall-clock time.
    busy_until: Option<Instant>,
}

impl Sim848 {
    /// The holder a new simulator has inserted: the 60x60 / 60x45 holder.
    pub const DEFAULT_HOLDER: Option<u16> = Some(0x760a);

    pub fn new(film: Film) -> Sim848 {
        Sim848 {
            film,
            image: None,
            strip: None,
            window: Window::default(),
            mode: Mode::Idle,
            line: 0,
            dark_level: 120,
            white_level: 15200,
            holder: Self::DEFAULT_HOLDER,
            log: Vec::new(),
            vendor: *b"Imacon  ",
            speed: SimSpeed::default(),
            focus_tilt: 0.0,
            busy_until: None,
        }
    }

    /// Puts `image` on the film, fitted and centered in the 60x60 frame; the film model shows
    /// around it. Scans see it at the film position the scan plan addresses.
    pub fn with_image(self, image: SimImage) -> Sim848 {
        let f = crate::frames::FRAMES_848
            .iter()
            .find(|f| f.name == "60x60")
            .expect("60x60 frame");
        let area = FilmRect {
            left: 0.0,
            top: 0.0,
            width: f.width_mode1,
            height: f.height,
        };
        self.with_image_in(image, area)
    }

    /// Like [`Sim848::with_image`] with an explicit frame area.
    pub fn with_image_in(mut self, image: SimImage, area: FilmRect) -> Sim848 {
        self.image = Some(PlacedImage::fit(image, area));
        self
    }

    /// Scans `strip` in place of the film model (see [`SimStrip::parse`] for the holder it
    /// needs).
    pub fn with_strip(mut self, strip: SimStrip) -> Sim848 {
        self.strip = Some(strip);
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

    /// Sleeps until the modeled scanner would have finished `cost`, counting the time already
    /// spent producing the data since `start`.
    fn pace(&mut self, start: Instant, cost: Duration) {
        self.speed.add(cost);
        let wall = self.speed.wall(cost);
        if wall.is_zero() {
            self.busy_until = None;
            return;
        }
        let from = self.busy_until.map_or(start, |b| b.max(start));
        let until = from + wall;
        self.busy_until = Some(until);
        let now = Instant::now();
        if until > now {
            std::thread::sleep(until - now);
        }
    }

    fn page(&self, page: u8) -> Vec<u8> {
        let len = pages::fixed_len(page)
            .map(usize::from)
            .unwrap_or(match page {
                pages::FOCUS => 12 * 4 + 12,
                pages::CCD => 0x23,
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
            }
            pages::EXT_CONF => {
                b[0x0F] = 10;
                b[0x10] = 3;
                b[0x13] = 12;
            }
            pages::CONF => {
                b[0x0B..0x15].copy_from_slice(b"IMACON    ");
                b[0x16..0x20].copy_from_slice(b"SIM0000848");
            }
            pages::FOCUS => {
                b[0x0B] = 4;
                let pts = crate::optics::Calibration::DEFAULT.points;
                let dpis = [576000u32, 280000, 144000, 96000];
                for (i, ((c, o), d)) in pts.iter().zip(dpis).enumerate() {
                    put32(&mut b, 0x0C + 12 * i, *c);
                    put32(&mut b, 0x10 + 12 * i, *o);
                    put32(&mut b, 0x14 + 12 * i, d);
                }
            }
            pages::CCD => {
                b[0x0B..0x0D].copy_from_slice(&4000u16.to_le_bytes());
            }
            _ => {}
        }
        b
    }

    /// Light through the holder's code strip at `x_cm` across the field: a dark holder body with
    /// bright cells, or open light when no holder is inserted.
    fn strip_transmission(&self, x_cm: f32, take: u32, dpi: f32) -> f32 {
        let Some(code) = self.holder else { return 1.0 };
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

    /// Transmission of the film at a point, before focus.
    fn film_at(&self, x_cm: f32, y_cm: f32, c: usize) -> f32 {
        match (&self.strip, &self.image) {
            (Some(s), _) => s.transmission(x_cm, y_cm, c),
            // Around a real image the film is plain base, like a rebate.
            (None, Some(i)) => i.transmission(x_cm, y_cm, c).unwrap_or(i.base[c]),
            (None, None) => (self.film)(x_cm, y_cm, c),
        }
    }

    /// Film transmission of channel `c` along `n` pixels of a CCD line from pixel `x0`, at
    /// `y_cm`, as the lens sees it: with a tilt, each pixel is a box average over the blur
    /// there (columns averaged down, then across), a pixel apart so no stepping shows.
    fn focused_line(&self, x0: u32, n: u32, y_cm: f32, c: usize, take: u32, dpi: f32) -> Vec<f32> {
        const MAX_BLUR_PX: i64 = 16;
        let pitch = 2.54 / dpi;
        let x_cm = |px: i64| px as f32 * pitch;
        let (x0, n) = (i64::from(x0), i64::from(n));
        if self.focus_tilt <= 0.0 {
            return (x0..x0 + n)
                .map(|px| self.film_at(x_cm(px), y_cm, c))
                .collect();
        }
        let field = (f848::CCD_PIXELS / take) as f32 * pitch;
        let radius = |px: i64| {
            let r = self.focus_tilt * (x_cm(px) / field).clamp(0.0, 1.0) / pitch;
            (r.round() as i64).min(MAX_BLUR_PX)
        };
        let lo = x0 - MAX_BLUR_PX;
        let mut prefix = vec![0.0f64];
        for px in lo..x0 + n + MAX_BLUR_PX {
            let r = radius(px);
            let col: f32 = (-r..=r)
                .map(|j| self.film_at(x_cm(px), y_cm + j as f32 * pitch, c))
                .sum();
            prefix.push(prefix[prefix.len() - 1] + f64::from(col / (2 * r + 1) as f32));
        }
        (x0..x0 + n)
            .map(|px| {
                let r = radius(px);
                let (a, b) = ((px - r - lo) as usize, (px + r + 1 - lo) as usize);
                ((prefix[b] - prefix[a]) / (2 * r + 1) as f64) as f32
            })
            .collect()
    }

    fn raw_line(&self, out: &mut Vec<u8>) {
        let w = &self.window;
        let take = u32::from(w.take.max(1));
        let special = f848::special_pixels(w.take.max(1));
        let gap = f848::line_gap(w.take.max(1));
        let dpi = w.resolution as f32 / 10000.0;
        // The film under each channel's row: B row sees film line i, G line i - g, R line i - 2g.
        let film: Vec<Vec<f32>> = if self.mode == Mode::Image {
            (0..3)
                .map(|c| {
                    let film_line = (w.y + self.line) as f32 - (2 - c as u32) as f32 * gap as f32;
                    let y_cm = film_line.max(0.0) * 2.54 / dpi;
                    self.focused_line(w.x, w.width, y_cm, c, take, dpi)
                })
                .collect()
        } else {
            Vec::new()
        };
        for px in 0..(w.width + special) {
            for c in 0..3 {
                let v = if px < special || self.mode == Mode::Dark {
                    f32::from(self.dark_level)
                } else {
                    let trans = match self.mode {
                        Mode::FrameId => self.strip_transmission(
                            (w.x + px - special) as f32 * 2.54 / dpi,
                            take,
                            dpi,
                        ),
                        Mode::Image => film.get(c).map_or(1.0, |f| f[(px - special) as usize]),
                        _ => 1.0,
                    };
                    // Mild vignetting so flat-field correction matters.
                    let pos =
                        (w.x + px - special) as f32 * take as f32 / f848::CCD_PIXELS as f32 - 0.5;
                    let white = f32::from(self.white_level) * (1.0 - 0.3 * pos * pos);
                    f32::from(self.dark_level) + (white - f32::from(self.dark_level)) * trans
                };
                let sample = ((v.clamp(0.0, 16383.0) as u16) << 2).to_le_bytes();
                out.extend_from_slice(&sample);
            }
        }
    }
}

impl ScsiDevice for Sim848 {
    fn execute(&mut self, cdb: &[u8], data: DataPhase<'_>, _timeout: Duration) -> Result<usize> {
        let start = Instant::now();
        let cost = self.cost(cdb);
        let r = self.respond(cdb, data);
        self.pace(start, cost);
        r
    }
}

impl Sim848 {
    fn respond(&mut self, cdb: &[u8], data: DataPhase<'_>) -> Result<usize> {
        self.log.push(cdb[0]);
        match (cdb[0], data) {
            (0x12, DataPhase::In(buf)) => {
                let mut inq = [0u8; 96];
                inq[0] = 6;
                inq[8..16].copy_from_slice(&self.vendor);
                inq[16..32].copy_from_slice(b"Flextight 848   ");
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
            (0x24, DataPhase::Out(d)) => {
                self.window = Window::decode(d).ok_or(TransportError::Status(2))?;
                Ok(d.len())
            }
            (0xF0, _) => {
                self.mode = match (cdb[3], cdb[2], cdb[4]) {
                    (1, 1, 0) => Mode::White, // sub 2
                    (0, 1, 0) | (0, 1, 1) => Mode::Dark,
                    (2, _, _) => Mode::FrameId,
                    _ => Mode::Idle,
                };
                Ok(0)
            }
            (0x1B, DataPhase::In(buf)) => {
                self.mode = Mode::Image;
                self.line = 0;
                buf.fill(0);
                Ok(buf.len())
            }
            (0x28, DataPhase::In(buf)) => {
                let lines = u16::from_be_bytes([cdb[3], cdb[4]]);
                let mut out = Vec::with_capacity(buf.len());
                for _ in 0..lines {
                    self.raw_line(&mut out);
                    if self.mode == Mode::Image {
                        self.line += 1;
                    }
                }
                let n = buf.len().min(out.len());
                buf[..n].copy_from_slice(&out[..n]);
                Ok(n)
            }
            (0xDB, _) => {
                self.mode = Mode::Idle;
                Ok(0)
            }
            (0xE4 | 0x2A | 0xD0 | 0xE0, DataPhase::Out(d)) => Ok(d.len()),
            (0xD0 | 0x00, _) => Ok(0),
            (op, _) => Err(TransportError::CheckCondition(Sense {
                raw: vec![
                    0x70, 0, 0x05, 0, 0, 0, 0, 10, 0, 0, 0, 0, 0x20, 0, 0, 0, 0, 0,
                ],
            }))
            .inspect_err(|_| log::warn!("sim: unsupported opcode {op:#04x}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::FRAMES_848;
    use crate::scanner::{CropCm, ScanRequest, Scanner};
    use std::time::Duration;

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
        let flat = sim.focused_line(0, n, 0.0, 0, 1, dpi);
        assert_eq!(between(&flat), 0);
        sim.focus_tilt = 0.03;
        let tilted = sim.focused_line(0, n, 0.0, 0, 1, dpi);
        let third = n as usize / 3;
        let (left, right) = (between(&tilted[..third]), between(&tilted[2 * third..]));
        assert!(right > 4 * left.max(1), "left {left}, right {right}");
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
}
