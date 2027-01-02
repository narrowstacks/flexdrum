//! Live scan display: rows of a running preview or batch scan fill in on screen as they arrive,
//! like FlexColor's progressive display.
//!
//! The scanner thread sends throttled row bands. The window only queues them; a background task
//! folds them into a small linear buffer, develops the rows that are new with the scan's setting
//! (its per-pixel stages: no sharpening, color noise filter or dust repair) and uploads the
//! result, redrawing the live view alone. A preview's setting is fitted to the rows received,
//! refitted as they double and frozen once half the frame is in ([`LiveDevelop`]). The finished
//! scan then goes through the normal render path, unchanged.
//!
//! Scanner rows reach the screen through [`Orientation`]: it turns the developed rows into
//! viewer space and says where the scanned part, the scan line and the area still to come lie.
//! A preview uses its display orientation, a batch job its crop's output orientation, so the
//! scan line sweeps the way the finished image will read.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use flexdrum_imaging::develop::{self, EngineKind, Film};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::pipeline::Engine;
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::setups::{self, Setup};
use flexdrum_imaging::workflow;
use gpui_kit::*;

use super::{Workspace, fx};
use crate::batch::Crop;
use crate::render;
use crate::session::{LiveTarget, RowBand, ScanHold};
use crate::theme::palette;

/// Long side of the live buffer. The viewer stretches it; the final render replaces it.
pub const LIVE_SIDE: usize = 1024;
/// Frame interval of the light effects (about 30 fps), only while a scan runs.
const TICK: Duration = Duration::from_millis(33);
/// Frame interval of the full effects (about 60 fps).
const TICK_FULL: Duration = Duration::from_millis(16);
/// Under Auto, full effects step down to light when frames come this late on average...
const LAG_LIMIT: Duration = Duration::from_millis(45);
/// ...for this many frames in a row.
const LAG_FRAMES: u32 = 90;
/// One frame of the Auto step-down: the new late count and whether to step down to light.
/// Frames only count as late while Auto runs full effects; on-time frames decay the count.
fn lag_step(late: u32, gap: Duration, interval: Duration, auto_full: bool) -> (u32, bool) {
    let late = if auto_full && gap > interval + LAG_LIMIT {
        late + 1
    } else {
        late.saturating_sub(2)
    };
    if late >= LAG_FRAMES {
        (0, true)
    } else {
        (late, false)
    }
}

/// Demo only: slows the effects' clock (FLEXDRUM_FX_RATE=0.25), so a slow capture can be sped up.
fn demo_rate() -> f32 {
    std::env::var("FLEXDRUM_FX_RATE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1.0)
}

/// Segments of the reactive scan line.
const LINE_SEGMENTS: usize = 24;
/// Dark noise level used for live development (the documents' default).
const LIVE_DARK: f32 = 2.0;
/// Shimmer grid: at most this many boxes along the scan line and rows ahead of it (960 quads).
const SHIMMER_COLS: usize = 80;
const SHIMMER_ROWS: usize = 12;
/// Smallest shimmer box, points.
const SHIMMER_CELL: f32 = 8.0;

/// A cheap integer hash (a few multiplies and shifts), for per-box randomness.
pub(super) fn hash(a: u32, b: u32, c: u32) -> u32 {
    let mut h =
        a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA77) ^ c.wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    h
}

/// A hash as a fraction in 0..1.
fn unit(h: u32) -> f32 {
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// Brightness (0..1) of shimmer box (`col`, `row`) at `t` seconds. Each box keeps its own
/// period (0.5 to 1.6 s) and phase, and in each of its cycles flashes or stays dark at random:
/// a fast rise, a slower fall, then dark. `boost` (0..1, just after rows arrive) makes flashes
/// likelier. Deterministic, so a frozen `t` is a still picture.
pub fn twinkle(col: u32, row: u32, t: f32, boost: f32) -> f32 {
    const ATTACK: f32 = 0.04;
    const DECAY: f32 = 0.3;
    let h = hash(col, row, 0x5EED);
    let period = 0.5 + 1.1 * unit(h);
    let phase = unit(hash(h, 1, 2));
    let x = t.max(0.0) / period + phase;
    let cycle = x.floor();
    let u = x - cycle;
    let rate = 0.3 + 0.45 * boost.clamp(0.0, 1.0);
    if unit(hash(col, row, cycle as u32 ^ 0xA5A5)) >= rate {
        return 0.0;
    }
    if u < ATTACK {
        u / ATTACK
    } else {
        let d = 1.0 - (u - ATTACK) / DECAY;
        if d <= 0.0 { 0.0 } else { d * d }
    }
}

/// What the area not scanned yet shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LiveEffect {
    /// A plain dark placeholder.
    None,
    /// A soft, stretched echo of the newest rows (or of the frame's previous preview), fading
    /// away from the scan line.
    #[default]
    Blur,
    /// A band of small boxes pulsing in a wave just ahead of the scan line.
    Shimmer,
    /// Curtains of soft light in the arriving rows' colors, rising from the scan line and
    /// flaring as rows land. Full effects only (Blur otherwise).
    Aurora,
    /// Sparks thrown off the scan line as rows land, cooling from white to the rows' colors.
    /// Full effects only (Shimmer otherwise).
    Embers,
    /// Curves shaped by the arriving rows, rolling out ahead of the scan line like hills.
    Ridgelines,
}

impl LiveEffect {
    pub const ALL: [LiveEffect; 6] = [
        LiveEffect::None,
        LiveEffect::Blur,
        LiveEffect::Shimmer,
        LiveEffect::Aurora,
        LiveEffect::Embers,
        LiveEffect::Ridgelines,
    ];

    pub fn label(self) -> &'static str {
        match self {
            LiveEffect::None => "None",
            LiveEffect::Blur => "Blur",
            LiveEffect::Shimmer => "Shimmer",
            LiveEffect::Aurora => "Aurora",
            LiveEffect::Embers => "Embers",
            LiveEffect::Ridgelines => "Ridgelines",
        }
    }

    /// Needs full effects (many blurred glows redrawn 60 times a second).
    pub fn is_full(self) -> bool {
        matches!(self, LiveEffect::Aurora | LiveEffect::Embers)
    }

    /// The light effect shown in its place on a machine without full effects.
    pub fn light(self) -> LiveEffect {
        match self {
            LiveEffect::Aurora => LiveEffect::Blur,
            LiveEffect::Embers => LiveEffect::Shimmer,
            e => e,
        }
    }

    /// Redrawn every frame while a scan runs.
    pub fn animates(self) -> bool {
        matches!(
            self,
            LiveEffect::Shimmer | LiveEffect::Aurora | LiveEffect::Embers | LiveEffect::Ridgelines
        )
    }
}

/// How much animation the live scan may spend.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EffectsQuality {
    /// Full on Apple silicon, light elsewhere; steps down to light when frames run late.
    #[default]
    Auto,
    /// Cheap effects only: no blurred glows, 30 fps.
    Light,
    /// Every effect at 60 fps.
    Full,
}

impl EffectsQuality {
    pub const ALL: [EffectsQuality; 3] = [
        EffectsQuality::Auto,
        EffectsQuality::Light,
        EffectsQuality::Full,
    ];

    pub fn label(self) -> &'static str {
        match self {
            EffectsQuality::Auto => "Auto",
            EffectsQuality::Light => "Light",
            EffectsQuality::Full => "Full",
        }
    }
}

/// How often the live scan effects redraw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EffectsRate {
    /// 60 fps with full effects, 30 with light ones.
    #[default]
    Auto,
    Fps24,
    Fps30,
    Fps60,
    Fps120,
    /// The refresh rate of the window's screen.
    Native,
}

impl EffectsRate {
    pub const ALL: [EffectsRate; 6] = [
        EffectsRate::Auto,
        EffectsRate::Fps24,
        EffectsRate::Fps30,
        EffectsRate::Fps60,
        EffectsRate::Fps120,
        EffectsRate::Native,
    ];

    pub fn label(self) -> &'static str {
        match self {
            EffectsRate::Auto => "Auto",
            EffectsRate::Fps24 => "24",
            EffectsRate::Fps30 => "30",
            EffectsRate::Fps60 => "60",
            EffectsRate::Fps120 => "120",
            EffectsRate::Native => "Native",
        }
    }

    /// Frame interval for this rate, given whether full effects run and the screen's rate.
    pub fn interval(self, full: bool, native_fps: u32) -> Duration {
        let fps = match self {
            EffectsRate::Auto => return if full { TICK_FULL } else { TICK },
            EffectsRate::Fps24 => 24,
            EffectsRate::Fps30 => 30,
            EffectsRate::Fps60 => 60,
            EffectsRate::Fps120 => 120,
            EffectsRate::Native => native_fps.clamp(1, 1000),
        };
        Duration::from_secs_f64(1.0 / fps as f64)
    }
}

/// A rectangle in normalized coordinates (0..1) of an area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// How scanner rows map to the viewer: mirror, then quarter turns clockwise (as
/// `develop::orient_image`). Scanner rows run top to bottom before the mapping.
pub type Orientation = crate::batch::Orient;

/// The live view's use of an [`Orientation`] (it is defined in `flexdrum_imaging`).
pub trait LiveOrient {
    fn rect(self, r: NRect) -> NRect;
    fn to_view(self, img: Image) -> Image;
    fn scanned(self, f: f32) -> NRect;
    fn unscanned(self, f: f32) -> NRect;
    fn advance_angle(self) -> f32;
}

impl LiveOrient for Orientation {
    /// A scanner-space rectangle in viewer space.
    fn rect(self, r: NRect) -> NRect {
        let (ax, ay) = self.point((r.x, r.y));
        let (bx, by) = self.point((r.x + r.w, r.y + r.h));
        NRect {
            x: ax.min(bx),
            y: ay.min(by),
            w: (ax - bx).abs(),
            h: (ay - by).abs(),
        }
    }

    /// The developed rows received so far, as the viewer shows them.
    fn to_view(self, img: Image) -> Image {
        self.image(img)
    }

    /// Where rows `0..f` (a fraction of the scan) appear.
    fn scanned(self, f: f32) -> NRect {
        self.rect(NRect {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: f,
        })
    }

    /// Where the rows still to come appear.
    fn unscanned(self, f: f32) -> NRect {
        self.rect(NRect {
            x: 0.0,
            y: f,
            w: 1.0,
            h: 1.0 - f,
        })
    }

    /// The direction the scan advances in the viewer, as a CSS-style gradient angle (180 is
    /// downwards).
    fn advance_angle(self) -> f32 {
        let (_, y0) = self.point((0.5, 0.0));
        let (x1, y1) = self.point((0.5, 1.0));
        let (x0, _) = self.point((0.5, 0.0));
        match ((x1 - x0).round() as i32, (y1 - y0).round() as i32) {
            (0, 1) => 180.0,
            (0, _) => 0.0,
            (1, _) => 90.0,
            _ => 270.0,
        }
    }
}

/// Rows folded down to the live buffer: every `k`-th row, each averaged over `k` pixels.
pub struct LiveBuffer {
    k: usize,
    width: usize,
    view: Image,
    /// Buffer rows filled.
    rows: usize,
}

impl LiveBuffer {
    pub fn new(width: u32, total: u32) -> LiveBuffer {
        let (w, h) = (width as usize, total as usize);
        let k = w.max(h).div_ceil(LIVE_SIDE).max(1);
        LiveBuffer {
            k,
            width: w,
            view: Image::new(w.div_ceil(k), h.div_ceil(k)),
            rows: 0,
        }
    }

    pub fn push(&mut self, band: &RowBand) {
        let row_len = self.width * 3;
        for (i, row) in band.data.chunks_exact(row_len).enumerate() {
            let y = band.first as usize + i;
            if !y.is_multiple_of(self.k) || y / self.k >= self.view.height {
                continue;
            }
            let k = self.k;
            let dst = self.view.row_mut(y / k);
            for (ox, px) in dst.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let (x0, x1) = (ox * k, ((ox + 1) * k).min(self.width));
                let mut acc = [0u32; 3];
                for s in row[x0 * 3..x1 * 3].as_chunks::<3>().0 {
                    for c in 0..3 {
                        acc[c] += u32::from(s[c]);
                    }
                }
                let n = (x1 - x0).max(1) as u32;
                for c in 0..3 {
                    px[c] = (acc[c] / n) as u16;
                }
            }
            self.rows = self.rows.max(y / k + 1);
        }
    }

    /// The rows filled so far from buffer row `first` on.
    fn filled_from(&self, first: usize) -> Image {
        let row = self.view.width * 3;
        Image {
            width: self.view.width,
            height: self.rows.saturating_sub(first),
            data: self.view.data[(first * row).min(self.rows * row)..self.rows * row].to_vec(),
        }
    }

    pub fn size(&self) -> (usize, usize) {
        (self.view.width, self.view.height)
    }
}

/// How a live scan is developed.
#[derive(Clone)]
pub struct LiveLook {
    /// The batch's shared setting; None fits the rows received (previews).
    pub setting: Option<ImageSetting>,
    pub film: Film,
    pub engine: EngineKind,
    /// The setup the fit starts from, as the finished picture's does.
    pub setup: Option<Arc<Setup>>,
}

/// Colors of the newest developed row, `n` samples along it (scanner order), 0..1.
fn row_tint(img: &Image, n: usize) -> Vec<[f32; 3]> {
    if img.height == 0 || img.width == 0 {
        return Vec::new();
    }
    let row = img.row(img.height - 1);
    (0..n)
        .map(|i| {
            let x = (i * img.width / n.max(1)).min(img.width - 1);
            let px = &row[x * 3..x * 3 + 3];
            [0, 1, 2].map(|c| f32::from(px[c].min(16383)) / 16383.0)
        })
        .collect()
}

/// Whether a preview's live fit is due again, `fitted` buffer rows having been fitted and
/// `rows` of `height` received: it is fitted afresh each time the rows have doubled since, until
/// a fit has seen half the frame, and is frozen from then on. Each fit develops the rows so far
/// again, so a whole scan develops about twice its rows in all, not all of them for every band.
fn refit_due(fitted: usize, rows: usize, height: usize) -> bool {
    fitted == 0 || (2 * fitted < height && rows >= 2 * fitted)
}

/// The live scan's development, kept from one frame to the next: the rows received, the setting
/// they are developed with and the rows developed so far, so a frame develops only the rows that
/// are new. A preview's fit is redone (and every row developed again) only when [`refit_due`].
struct LiveDevelop {
    buffer: LiveBuffer,
    look: LiveLook,
    /// The setting the developed rows used, its per-pixel engine, and the buffer rows it was
    /// fitted on.
    fit: Option<(ImageSetting, Box<dyn Engine>, usize)>,
    /// The developed rows, 14-bit display-encoded, in scanner order.
    developed: Image,
}

impl LiveDevelop {
    fn new(buffer: LiveBuffer, look: LiveLook) -> LiveDevelop {
        let width = buffer.size().0;
        LiveDevelop {
            buffer,
            look,
            fit: None,
            developed: Image::new(width, 0),
        }
    }

    fn push(&mut self, band: &RowBand) {
        self.buffer.push(band);
    }

    /// The developed rows so far (14-bit display-encoded, in viewer space), a one-row smear of
    /// the newest rows for the Blur effect (turned the same way) and the newest row's colors
    /// for the Shimmer effect (scanner order). Only rows new since the last frame are developed.
    fn frame(&mut self, orient: Orientation) -> (Image, Image, Vec<[f32; 3]>) {
        let (rows, height) = (self.buffer.rows, self.buffer.size().1);
        let refit = match (&self.fit, &self.look.setting) {
            (None, _) => true,
            (Some((_, _, fitted)), None) => refit_due(*fitted, rows, height),
            (Some(_), Some(_)) => false,
        };
        if refit {
            let look = &self.look;
            let s = match &look.setting {
                Some(s) => s.clone(),
                None => setups::start(look.setup.as_deref(), look.film, look.engine, |s| {
                    let rows = self.buffer.filled_from(0);
                    develop::fit(s.clone(), look.engine, &rows, true).unwrap_or(s)
                }),
            };
            // The per-pixel stages only: sharpening, the color noise filter and the dust repair
            // look at neighbors (and are the slow ones), so rows develop alone as in the whole.
            let engine = develop::look_engine(&s, LIVE_DARK);
            self.fit = Some((s, engine, rows));
            self.developed = Image::new(self.developed.width, 0);
        }
        if let Some((_, engine, _)) = &self.fit
            && self.developed.height < rows
        {
            let new = engine.render(&self.buffer.filled_from(self.developed.height));
            self.developed.data.extend_from_slice(&new.data);
            self.developed.height += new.height;
        }
        let out = &self.developed;
        let last = out.height.saturating_sub(1);
        let smear = Image {
            width: out.width,
            height: 1,
            data: out.row(last).to_vec(),
        }
        .downscale(48);
        let tint = row_tint(out, SHIMMER_COLS);
        (orient.to_view(out.clone()), orient.to_view(smear), tint)
    }
}

/// Which profile a live frame's developed pixels are in, and whether they are gray (as
/// `develop::fit` picks the engine).
fn live_color(look: &LiveLook) -> (flexdrum_imaging::icc::Source, bool) {
    match &look.setting {
        Some(s) => (develop::color_source(s), develop::is_gray(s)),
        None => {
            let gray = develop::is_gray(&workflow::default_setting(look.film));
            (develop::engine_source(look.film, look.engine), gray)
        }
    }
}

/// A developed live frame, uploaded.
pub struct LiveFrame {
    pub image: Arc<RenderImage>,
    pub smear: Arc<RenderImage>,
    /// The newest row's colors, for the Shimmer effect.
    pub tint: Vec<[f32; 3]>,
}

pub struct LiveScan {
    pub target: LiveTarget,
    pub total: u32,
    pub received: u32,
    pub bands: u32,
    /// Live buffer size (width, height), for the viewer's aspect.
    pub size: (usize, usize),
    develop: Arc<Mutex<LiveDevelop>>,
    pending: Vec<RowBand>,
    pub frame: Option<LiveFrame>,
    /// Scanner rows the current frame shows.
    pub shown: u32,
    rendering: bool,
    /// When the last frame began developing, for `Performance::live_refresh`.
    rendered_at: Option<Instant>,
    pub orientation: Orientation,
    /// Tiny render of the frame's previous preview (of the crop, for a batch job), for the Blur
    /// effect.
    pub backdrop: Option<Arc<RenderImage>>,
    pub started: Instant,
    /// When the last band arrived: the shimmer sparkles more just after.
    pub last_band: Instant,
    /// Recent jumps of the scan line, for the Embers effect.
    pub bursts: Vec<fx::Burst>,
    /// Recent rows' colors and when they came, for the Ridgelines effect.
    pub history: Vec<(f32, Vec<[f32; 3]>)>,
    /// Where a batch job sits on its preview: (document id, crop).
    pub on_preview: Option<(u64, Crop)>,
}

impl LiveScan {
    /// Live buffer size as the viewer shows it.
    pub fn view_size(&self) -> (f32, f32) {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        if self.orientation.turns % 2 == 1 {
            (h, w)
        } else {
            (w, h)
        }
    }

    pub fn fraction(&self) -> f32 {
        self.shown as f32 / self.total.max(1) as f32
    }

    pub fn summary(&self) -> String {
        let state = if self.received == 0 {
            "waiting"
        } else if self.received < self.total {
            "partial"
        } else {
            "complete"
        };
        format!(
            "live: {:?} {state} {} rows {}/{} shown {} bands {}",
            self.target,
            if self.frame.is_some() {
                "rendered"
            } else {
                "pending"
            },
            self.received,
            self.total,
            self.shown,
            self.bands
        )
    }
}

impl Workspace {
    /// Test hook to hold a running scan after a live band, so a test can check the window
    /// mid-scan without racing the scanner; see [`ScanHold`].
    pub fn scan_hold(&self) -> &ScanHold {
        self.session.hold()
    }

    /// Queues a band of a running scan for display, starting the live view on the first one.
    pub(super) fn on_rows(&mut self, band: RowBand, cx: &mut Context<Self>) {
        // A detail is small and quick: its progress shows, the preview stays in view.
        if band.target == LiveTarget::Detail {
            return;
        }
        if self.live.as_ref().is_none_or(|l| l.target != band.target) {
            self.start_live(&band, cx);
            // The viewer shows the live scan from now on; later bands redraw only the live view.
            cx.notify();
        }
        let Some(l) = self.live.as_mut() else { return };
        l.received = band.first + band.rows();
        l.bands += 1;
        l.last_band = Instant::now();
        l.pending.push(band);
        self.ensure_live_render(cx);
        self.ensure_live_ticker(cx);
    }

    fn start_live(&mut self, band: &RowBand, cx: &mut Context<Self>) {
        let buffer = LiveBuffer::new(band.width, band.total);
        let size = buffer.size();
        let (look, on_preview, orientation) = match band.target {
            // A detail is never shown live (`on_rows`).
            LiveTarget::Preview | LiveTarget::Detail => (
                LiveLook {
                    setting: None,
                    film: self.film,
                    engine: self.engine,
                    setup: self.start_setup(self.film, self.roll_ui.stock()),
                },
                None,
                {
                    let (display, view_turns) = self.preview_display(&self.frame);
                    display.rotated(i64::from(view_turns))
                },
            ),
            LiveTarget::Job(job) => (
                {
                    let (setting, film, engine) = self.job_look(job);
                    LiveLook {
                        setting,
                        film,
                        engine,
                        setup: self.job_setup(job),
                    }
                },
                self.job_crops.get(&job).copied(),
                self.job_plans.orient(job),
            ),
        };
        self.live = Some(LiveScan {
            target: band.target,
            total: band.total,
            received: 0,
            bands: 0,
            size,
            develop: Arc::new(Mutex::new(LiveDevelop::new(buffer, look))),
            pending: Vec::new(),
            frame: None,
            shown: 0,
            rendering: false,
            rendered_at: None,
            orientation,
            backdrop: None,
            started: Instant::now(),
            last_band: Instant::now(),
            bursts: Vec::new(),
            history: Vec::new(),
            on_preview,
        });
        match (band.target, on_preview) {
            (LiveTarget::Preview, _) => self.live_backdrop(cx),
            (LiveTarget::Job(_), Some((doc, crop))) => {
                // The crop as the preview shows it, turned as the scan comes out.
                let tiny = self.docs.iter().find(|d| d.id == doc).and_then(|d| {
                    let display = d.orientation();
                    let v = crop.to_view(display);
                    let r = d.rendered.as_ref()?;
                    render::crop_thumbnail(
                        r,
                        (v.x, v.y, v.w, v.h),
                        0.0,
                        crop.relative_to(display),
                        40,
                    )
                });
                if let Some(l) = self.live.as_mut() {
                    l.backdrop = tiny;
                }
            }
            _ => {}
        }
    }

    /// The Blur effect shows the frame's previous preview, shrunk to a few dozen pixels, where
    /// the new one has not arrived yet.
    fn live_backdrop(&mut self, cx: &mut Context<Self>) {
        let frame = self.frame.id;
        let Some(d) = self.docs.iter().find(
            |d| matches!(d.kind(), crate::doc::Kind::Preview { frame: f, .. } if f.id == frame),
        ) else {
            return;
        };
        // Turned as the new preview will be shown.
        let (view, setting, color) = (d.view().clone(), d.render_setting(), self.view_color());
        cx.spawn(async move |this, cx| {
            let tiny = cx
                .background_executor()
                .spawn(async move {
                    let small = view.downscale(40);
                    let d = develop::develop(&small, &setting, LIVE_DARK, 0.0, true);
                    color.to_screen(d.image, develop::color_source(&setting), d.gray)
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                if let Some(l) = w.live.as_mut().filter(|l| l.target == LiveTarget::Preview) {
                    l.backdrop = Some(tiny);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Develops what has arrived, one render at a time and at most one every
    /// `Performance::live_refresh` (as often as bands arrive under Full); bands that come in
    /// meanwhile wait for the next one. A frame redraws the live view alone,
    /// not the regions around it.
    fn ensure_live_render(&mut self, cx: &mut Context<Self>) {
        let Some(l) = self.live.as_mut() else { return };
        if l.rendering || l.pending.is_empty() {
            return;
        }
        l.rendering = true;
        let refresh = self.settings.performance.live_refresh();
        let wait = l
            .rendered_at
            .map_or(Duration::ZERO, |t| refresh.saturating_sub(t.elapsed()));
        let target = l.target;
        cx.spawn(async move |this, cx| {
            if !wait.is_zero() {
                cx.background_executor().timer(wait).await;
            }
            let Ok(Some((bands, rows, develop, orient, color))) = this.update(cx, |w, _| {
                let color = w.view_color();
                let l = w.live.as_mut().filter(|l| l.target == target)?;
                l.rendered_at = Some(Instant::now());
                let bands = std::mem::take(&mut l.pending);
                Some((bands, l.received, l.develop.clone(), l.orientation, color))
            }) else {
                return;
            };
            let (image, smear, tint) = cx
                .background_executor()
                .spawn(async move {
                    let mut d = develop.lock().unwrap();
                    for band in &bands {
                        d.push(band);
                    }
                    let (img, smear, tint) = d.frame(orient);
                    let (source, gray) = live_color(&d.look);
                    (
                        color.to_screen(img, source, gray),
                        color.to_screen(smear, source, gray),
                        tint,
                    )
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                if let Some(l) = w.live.as_mut().filter(|l| l.target == target) {
                    l.rendering = false;
                    let (at, t) = (
                        l.fraction(),
                        l.started.elapsed().as_secs_f32() * demo_rate(),
                    );
                    l.history.retain(|(b, _)| t - b < fx::RIDGE_LIFE + 1.0);
                    l.history.push((t, tint.clone()));
                    l.frame = Some(LiveFrame { image, smear, tint });
                    l.shown = rows;
                    l.bursts.retain(|b| t - b.t < fx::BURST_LIFE);
                    l.bursts.push(fx::Burst {
                        t,
                        at,
                        jump: l.fraction() - at,
                    });
                    w.notify_live(cx);
                    w.ensure_live_render(cx);
                }
            });
        })
        .detach();
    }

    /// Draws the live view again, not the regions around it (as `notify_viewer` does for a
    /// pan): for changes only the live scan shows.
    fn notify_live(&self, cx: &mut Context<Self>) {
        match &self.live_view {
            Some(view) => view.update(cx, |_, cx| cx.notify()),
            None => cx.notify(),
        }
    }

    /// Full effects are on: allowed by the setting, the machine and reduced motion.
    pub(super) fn full_effects(&self, cx: &App) -> bool {
        !cx.reduce_motion()
            && match self.settings.effects_quality {
                EffectsQuality::Light => false,
                EffectsQuality::Full => true,
                EffectsQuality::Auto => self.machine.arm && !self.fx_throttled,
            }
    }

    /// The effect the live scan shows: the chosen one, or its light stand-in.
    pub(super) fn shown_effect(&self, cx: &App) -> LiveEffect {
        let e = self.settings.live_effect;
        if self.full_effects(cx) { e } else { e.light() }
    }

    /// Whether decorative animation (the live effects) runs now: always while the window is
    /// key, and in the background too where the profile says
    /// (`Performance::animates_in_background`: Apple silicon under Full). Otherwise it pauses
    /// while another app is in front (new rows still show as they arrive): an Intel Mac's
    /// integrated GPU would redraw the whole window, 5K on an iMac, for effects nobody watches.
    fn decorating(&self, cx: &App) -> bool {
        self.settings
            .performance
            .animates_in_background(&self.machine)
            || cx.active_window().is_some()
    }

    /// The live scan needs redrawing every frame, and how often: not with reduced motion, nor
    /// while the effects pause in the background ([`Self::decorating`]).
    fn live_frame_interval(&self, cx: &App) -> Option<Duration> {
        if self.live.is_none() || cx.reduce_motion() || !self.decorating(cx) {
            return None;
        }
        let full = self.full_effects(cx);
        let e = self.shown_effect(cx);
        let on = if full {
            e.animates() || self.settings.glow_line
        } else {
            e.animates()
        };
        on.then(|| self.settings.effects_rate.interval(full, self.native_fps))
    }

    /// Redraws the live view while an animated scan runs (not with reduced motion, nor while the
    /// effects pause in the background: the window coming to the front restarts it), at the
    /// chosen rate (Auto: about 60 times a second with full effects, 30 with light ones). Only
    /// that view is notified per frame, not `Workspace`. Under Auto, frames that keep arriving
    /// late step the effects down to light for the rest of the session.
    pub(super) fn ensure_live_ticker(&mut self, cx: &mut Context<Self>) {
        if self.live_ticking || self.live_frame_interval(cx).is_none() {
            return;
        }
        self.live_ticking = true;
        cx.spawn(async move |this, cx| {
            let mut late = 0u32;
            let mut last = Instant::now();
            loop {
                let interval = this
                    .update(cx, |w, cx| w.live_frame_interval(cx))
                    .ok()
                    .flatten()
                    .unwrap_or(TICK);
                cx.background_executor().timer(interval).await;
                let gap = last.elapsed();
                last = Instant::now();
                let go = this
                    .update(cx, |w, cx| {
                        let auto_full = w.settings.effects_quality == EffectsQuality::Auto
                            && w.full_effects(cx);
                        let (next, step_down) = lag_step(late, gap, interval, auto_full);
                        late = next;
                        if step_down && !w.fx_lag_pinned {
                            log::info!("live effects: frames running late, stepping down to light");
                            w.fx_throttled = true;
                            cx.notify();
                        }
                        let on = w.live_frame_interval(cx).is_some();
                        if on {
                            w.notify_live(cx);
                        } else {
                            w.live_ticking = false;
                        }
                        on
                    })
                    .unwrap_or(false);
                if !go {
                    break;
                }
            }
        })
        .detach();
    }

    /// The live scan drawn over `area` (x, y, w, h in viewer points): rows so far, the effect on
    /// the rest, and the scan line.
    pub(super) fn live_layers(
        &self,
        l: &LiveScan,
        area: (f32, f32, f32, f32),
        cx: &App,
    ) -> Vec<AnyElement> {
        let (t, boost) = if cx.reduce_motion() {
            (0.0, 0.0)
        } else {
            (
                l.started.elapsed().as_secs_f32() * demo_rate(),
                (-l.last_band.elapsed().as_secs_f32() * demo_rate() / 0.3).exp(),
            )
        };
        let draw = LiveDraw {
            orientation: l.orientation,
            fraction: l.fraction(),
            scanning: l.received < l.total,
            effect: self.shown_effect(cx),
            full: self.full_effects(cx),
            glow: self.settings.glow_line,
            t,
            boost,
            backdrop: l.backdrop.clone(),
            frame: l.frame.as_ref(),
            tint: l.frame.as_ref().map(|fr| fr.tint.as_slice()).unwrap_or(&[]),
            bursts: &l.bursts,
            history: &l.history,
        };
        draw_live(&draw, &palette(cx), area)
    }
}

/// What one frame of a live scan draws from. The viewer fills it from the scan; the welcome
/// guide's appearance preview fills it from a made-up scan of its own picture.
pub(super) struct LiveDraw<'a> {
    pub orientation: Orientation,
    /// How far the scan line is (0..1).
    pub fraction: f32,
    /// Rows are still to come (the scan line shows).
    pub scanning: bool,
    /// The effect to draw: already its light stand-in when `full` is off.
    pub effect: LiveEffect,
    pub full: bool,
    /// The glow around the scan line.
    pub glow: bool,
    /// Seconds since the scan began (0 with reduced motion).
    pub t: f32,
    /// 1 just as a band lands, falling to 0 (0 with reduced motion).
    pub boost: f32,
    pub backdrop: Option<Arc<RenderImage>>,
    pub frame: Option<&'a LiveFrame>,
    /// The newest row's colors (scanner order), for the effects that take them.
    pub tint: &'a [[f32; 3]],
    pub bursts: &'a [fx::Burst],
    pub history: &'a [(f32, Vec<[f32; 3]>)],
}

/// The live scan drawn over `area` (x, y, w, h in points): rows so far, the effect on the rest,
/// and the scan line.
pub(super) fn draw_live(
    d: &LiveDraw,
    p: &crate::theme::Palette,
    area: (f32, f32, f32, f32),
) -> Vec<AnyElement> {
    let p = *p;
    let (ax, ay, aw, ah) = area;
    let o = d.orientation;
    let f = d.fraction;
    let place = |r: NRect| {
        div()
            .absolute()
            .left(px(ax + r.x * aw))
            .top(px(ay + r.y * ah))
            .w(px(r.w * aw))
            .h(px(r.h * ah))
    };
    let mut out: Vec<AnyElement> = Vec::new();
    let rest = o.unscanned(f);
    let (effect, full, t, boost) = (d.effect, d.full, d.t, d.boost);
    let accent = {
        let a = Rgba::from(p.accent);
        [a.r, a.g, a.b]
    };
    let tint = d.tint;
    let (along, down) = {
        let r = o.rect(NRect {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        });
        let (w, h) = (r.w * aw, r.h * ah);
        if o.swaps() { (h, w) } else { (w, h) }
    };
    // Nothing lies under the live scan (a batch crop is shown on its own too), so the rows
    // to come get an opaque placeholder.
    let placeholder = Hsla {
        l: p.surround.l * 0.45,
        ..p.surround
    };
    out.push(place(rest).bg(placeholder).into_any_element());
    match effect {
        LiveEffect::None => {}
        LiveEffect::Blur => {
            let angle = o.advance_angle();
            if let Some(b) = d.backdrop.clone() {
                // The previous preview (or the crop cut from it), blurred by stretching,
                // under the rows to come.
                let full = place(o.rect(NRect {
                    x: 0.0,
                    y: 0.0,
                    w: 1.0,
                    h: 1.0,
                }));
                out.push(
                    place(rest)
                        .overflow_hidden()
                        .opacity(0.45)
                        .child(
                            full.left(px(-(rest.x * aw))).top(px(-(rest.y * ah))).child(
                                img(ImageSource::Render(b))
                                    .size_full()
                                    .object_fit(ObjectFit::Fill),
                            ),
                        )
                        .into_any_element(),
                );
            } else if let Some(fr) = d.frame {
                // The newest rows smeared on ahead of the scan line, fading out.
                let reach = (1.0 - f).min(0.35);
                let band = o.rect(NRect {
                    x: 0.0,
                    y: f,
                    w: 1.0,
                    h: reach,
                });
                out.push(
                    place(band)
                        .opacity(0.8)
                        .overflow_hidden()
                        .child(
                            // Sized in points: a percentage size lets the image's own
                            // aspect (48 x 1) decide the other side.
                            img(ImageSource::Render(fr.smear.clone()))
                                .w(px(band.w * aw))
                                .h(px(band.h * ah))
                                .object_fit(ObjectFit::Fill),
                        )
                        .into_any_element(),
                );
                out.push(
                    place(band)
                        .bg(linear_gradient(
                            angle,
                            linear_color_stop(placeholder.opacity(0.0), 0.0),
                            linear_color_stop(placeholder, 1.0),
                        ))
                        .into_any_element(),
                );
            }
        }
        LiveEffect::Shimmer => {
            // Up to 80 x 12 boxes ahead of the line, each twinkling on its own; only the
            // lit ones are drawn (at most 960 quads). Near the line they take the colors
            // of the newest rows, further out the accent, and they fade with distance.
            let cols = ((along / SHIMMER_CELL).floor() as usize).clamp(1, SHIMMER_COLS);
            let cell = along / cols as f32;
            let accent = Rgba::from(p.accent);
            for r in 0..SHIMMER_ROWS {
                let y0 = f + r as f32 * cell / down.max(1.0);
                let hgt = (cell / down.max(1.0)).min(1.0 - y0);
                if hgt <= 0.0 {
                    break;
                }
                let away = r as f32 / (SHIMMER_ROWS - 1) as f32;
                let fade = (1.0 - away).powf(1.5);
                for c in 0..cols {
                    let lit = twinkle(c as u32, r as u32, t, boost);
                    let sample = tint.get(c * tint.len() / cols).copied();
                    let lum = sample.map_or(0.5, |[r, g, b]| 0.3 * r + 0.59 * g + 0.11 * b);
                    let a = fade * (0.06 + 0.94 * lit) * (0.75 + 0.25 * lum);
                    if a < 0.03 {
                        continue;
                    }
                    // The arriving hue at full strength (dark film still sparkles), lifted
                    // toward white at the peak of a flash.
                    let k = sample.map_or(0.0, |_| (1.0 - away) * 0.85);
                    let [pr, pg, pb] = sample.map_or([accent.r, accent.g, accent.b], |c| {
                        let m = c[0].max(c[1]).max(c[2]).max(0.2);
                        c.map(|v| v / m + (1.0 - v / m) * 0.5 * lit)
                    });
                    let color = Rgba {
                        r: accent.r + (pr - accent.r) * k,
                        g: accent.g + (pg - accent.g) * k,
                        b: accent.b + (pb - accent.b) * k,
                        a,
                    };
                    let cr = o.rect(NRect {
                        x: c as f32 / cols as f32,
                        y: y0,
                        w: 1.0 / cols as f32,
                        h: hgt,
                    });
                    let inset = 1.5;
                    out.push(
                        div()
                            .absolute()
                            .left(px(ax + cr.x * aw + inset))
                            .top(px(ay + cr.y * ah + inset))
                            .w(px((cr.w * aw - 2.0 * inset).max(1.0)))
                            .h(px((cr.h * ah - 2.0 * inset).max(1.0)))
                            .rounded(px(2.))
                            .bg(color)
                            .into_any_element(),
                    );
                }
            }
        }
        LiveEffect::Aurora => {
            let glows = fx::aurora(t, boost, d.bursts, f, along, down, tint, accent);
            out.push(glow_canvas(glows, o, area, Some(rest)));
        }
        LiveEffect::Embers => {}
        LiveEffect::Ridgelines => out.push(ridge_canvas(d, accent, placeholder, area, rest)),
    }
    if let Some(fr) = d.frame {
        out.push(
            place(o.scanned(f))
                .child(
                    img(ImageSource::Render(fr.image.clone()))
                        .size_full()
                        .object_fit(ObjectFit::Fill),
                )
                .into_any_element(),
        );
    }
    if effect == LiveEffect::Embers && d.scanning {
        let sparks = fx::embers(t, d.bursts, f, along, down, tint, accent);
        out.push(glow_canvas(sparks, o, area, None));
    }
    if d.scanning && full && d.glow {
        // The reactive line: segments glowing in the colors of the rows beneath them, a
        // read head sweeping along, and the rows just developed lit up behind it.
        let depth = f.min(0.02 + 0.015 * boost);
        let flash = fx::glow_color(fx::average(tint).unwrap_or(accent), accent);
        let mut glows = vec![fx::Glow {
            u: 0.0,
            y: f - depth,
            w: 1.0,
            h: depth,
            blur: 0.0,
            spread: 0.0,
            color: flash,
            alpha: fx::develop_flash(boost),
            fill: fx::Fill::FadeBack,
        }];
        let thick = 3.0 / down;
        for (u0, u1, color, alpha) in fx::line_segments(t, boost, LINE_SEGMENTS, tint, accent) {
            glows.push(fx::Glow {
                u: u0,
                y: f - thick / 2.0,
                w: u1 - u0,
                h: thick,
                blur: 10.0 + 10.0 * alpha,
                spread: 0.0,
                color,
                alpha,
                fill: fx::Fill::Flat,
            });
        }
        out.push(glow_canvas(glows, o, area, None));
    }
    if d.scanning {
        // The scan line, with a soft glow when asked for.
        let line = o.rect(NRect {
            x: 0.0,
            y: f,
            w: 1.0,
            h: 0.0,
        });
        let vertical_line = line.w < line.h || line.w == 0.0;
        let thick = |r: NRect, t: f32| {
            let (x, y, w, h) = (ax + r.x * aw, ay + r.y * ah, r.w * aw, r.h * ah);
            if vertical_line {
                (x - t / 2.0, y, t, h)
            } else {
                (x, y - t / 2.0, w, t)
            }
        };
        for &(t, a) in scan_line_layers(full, d.glow) {
            let (x, y, w, h) = thick(line, t);
            out.push(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
                    .rounded(px(t / 2.0))
                    .bg(p.accent.opacity(a))
                    .into_any_element(),
            );
        }
    }
    out
}

/// The scan line's layers, (thickness in px, accent opacity), widest first: a soft glow when
/// `glow` is on, drawn by the line segments instead in full effects. The welcome guide's
/// preview draws the same line.
pub(super) fn scan_line_layers(full: bool, glow: bool) -> &'static [(f32, f32)] {
    match (full, glow) {
        (true, true) => &[(1.5, 0.9)],
        (false, true) => &[(22.0, 0.06), (12.0, 0.12), (6.0, 0.25), (2.0, 1.0)],
        (_, false) => &[(2.0, 0.95)],
    }
}

/// The Ridgelines effect: each ridge is a filled curve that hides the ones behind it, with its
/// crest stroked in pieces so the color follows the row (a path takes two gradient stops).
fn ridge_canvas(
    d: &LiveDraw,
    accent: [f32; 3],
    ground: Hsla,
    area: (f32, f32, f32, f32),
    rest: NRect,
) -> AnyElement {
    const PIECES: usize = 10;
    let (ax, ay, aw, ah) = area;
    let o = d.orientation;
    let full = o.rect(NRect {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
    });
    let down = if o.swaps() { full.w * aw } else { full.h * ah };
    let ridges = fx::ridgelines(d.t, d.boost, d.history, d.fraction, down, accent);
    let ahead = o.advance_angle();
    // The gradient along the scan line, from u = 0 to u = 1.
    let (p0, p1) = (o.point((0.0, 0.5)), o.point((1.0, 0.5)));
    let across = match ((p1.0 - p0.0).round() as i32, (p1.1 - p0.1).round() as i32) {
        (1, _) => 90.0,
        (-1, _) => 270.0,
        (_, 1) => 180.0,
        _ => 0.0,
    };
    let f = d.fraction;
    let rgb = |c: [f32; 3], a: f32| {
        Hsla::from(Rgba {
            r: c[0],
            g: c[1],
            b: c[2],
            a,
        })
    };
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let started = Instant::now();
            let at = |u: f32, y: f32| {
                let (x, y) = o.point((u, y));
                bounds.origin + point(px(x * aw), px(y * ah))
            };
            let mask = Bounds::new(
                bounds.origin + point(px(rest.x * aw), px(rest.y * ah)),
                size(px(rest.w * aw), px(rest.h * ah)),
            );
            // A smooth curve through the crest's points: quadratics between their midpoints.
            let crest = |p: &mut PathBuilder, pts: &[Point<Pixels>]| {
                for w in pts.windows(2).skip(1) {
                    let mid = point((w[0].x + w[1].x) / 2.0, (w[0].y + w[1].y) / 2.0);
                    p.curve_to(mid, w[0]);
                }
                if let Some(&last) = pts.last() {
                    p.line_to(last);
                }
            };
            window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
                for r in &ridges {
                    let n = r.crest.len() - 1;
                    let pts: Vec<_> = r
                        .crest
                        .iter()
                        .enumerate()
                        .map(|(i, &y)| at(i as f32 / n as f32, y))
                        .collect();
                    // Deep enough to reach under the next ridge; its foot is the ground's color.
                    let low = r.crest.iter().copied().fold(f, f32::max);
                    let bottom = low + 46.0 / down;
                    let mut body = PathBuilder::fill();
                    body.move_to(pts[0]);
                    crest(&mut body, &pts);
                    body.line_to(at(1.0, bottom));
                    body.line_to(at(0.0, bottom));
                    body.close();
                    if let Ok(path) = body.build() {
                        let top = ground.blend(rgb(r.body, 0.3 * r.alpha));
                        window.paint_path(
                            path,
                            linear_gradient(
                                ahead,
                                linear_color_stop(top, 0.0),
                                linear_color_stop(ground, 1.0),
                            ),
                        );
                    }
                    for (wide, a) in [(r.width * 4.5, 0.16), (r.width, 1.0)] {
                        for k in 0..PIECES {
                            let (i0, i1) = (k * n / PIECES, (k + 1) * n / PIECES);
                            let piece = &pts[i0..=i1];
                            let mut line = PathBuilder::stroke(px(wide));
                            line.move_to(piece[0]);
                            crest(&mut line, piece);
                            if let Ok(path) = line.build() {
                                let a = a * r.alpha;
                                window.paint_path(
                                    path,
                                    linear_gradient(
                                        across,
                                        linear_color_stop(rgb(r.colors[i0], a), 0.0),
                                        linear_color_stop(rgb(r.colors[i1], a), 1.0),
                                    ),
                                );
                            }
                        }
                    }
                }
            });
            if std::env::var_os("FLEXDRUM_FX_TIMES").is_some() {
                eprintln!(
                    "ridges {} {} us",
                    ridges.len(),
                    started.elapsed().as_micros()
                );
            }
        },
    )
    .absolute()
    .left(px(ax))
    .top(px(ay))
    .w(px(aw))
    .h(px(ah))
    .into_any_element()
}

/// Soft glows painted straight onto the GPU (no layout): each a quad filled as its
/// [`fx::Fill`] says, with a blurred halo of its own color. `clip` (normalized to `area`) keeps
/// them inside part of it.
fn glow_canvas(
    glows: Vec<fx::Glow>,
    o: Orientation,
    area: (f32, f32, f32, f32),
    clip: Option<NRect>,
) -> AnyElement {
    let (ax, ay, aw, ah) = area;
    let ahead = o.advance_angle();
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let at = |r: NRect| {
                Bounds::new(
                    bounds.origin + point(px(r.x * aw), px(r.y * ah)),
                    size(px(r.w * aw), px(r.h * ah)),
                )
            };
            let mask = clip.map_or(bounds, at);
            window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
                for g in &glows {
                    let b = at(o.rect(NRect {
                        x: g.u,
                        y: g.y,
                        w: g.w,
                        h: g.h,
                    }));
                    let [r, gr, bl] = g.color;
                    let color = Hsla::from(Rgba {
                        r,
                        g: gr,
                        b: bl,
                        a: g.alpha,
                    });
                    let short = b.size.width.min(b.size.height) / px(1.0);
                    let radius = px(match g.fill {
                        fx::Fill::Halo => g.spread,
                        fx::Fill::FadeAhead | fx::Fill::FadeBack => short * 0.3,
                        fx::Fill::Flat => short / 2.0,
                    });
                    if g.blur > 0.0 || g.spread > 0.0 {
                        let a = match g.fill {
                            fx::Fill::Halo => 1.0,
                            fx::Fill::Flat => 0.75,
                            _ => 0.4,
                        };
                        window.paint_drop_shadows(
                            b,
                            radius.into(),
                            &[BoxShadow::new(px(0.), px(0.), color.opacity(g.alpha * a))
                                .blur_radius(px(g.blur))
                                .spread_radius(px(g.spread))],
                        );
                    }
                    let fill: Background = match g.fill {
                        fx::Fill::Halo => continue,
                        fx::Fill::Flat => color.into(),
                        fx::Fill::FadeAhead => linear_gradient(
                            ahead,
                            linear_color_stop(color, 0.0),
                            linear_color_stop(color.opacity(0.0), 1.0),
                        ),
                        fx::Fill::FadeBack => linear_gradient(
                            ahead,
                            linear_color_stop(color.opacity(0.0), 0.0),
                            linear_color_stop(color, 1.0),
                        ),
                    };
                    window.paint_quad(quad(
                        b,
                        radius,
                        fill,
                        px(0.),
                        transparent_black(),
                        BorderStyle::default(),
                    ));
                }
            });
        },
    )
    .absolute()
    .left(px(ax))
    .top(px(ay))
    .w(px(aw))
    .h(px(ah))
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        EffectsRate, LAG_FRAMES, LAG_LIMIT, LIVE_DARK, LiveBuffer, LiveDevelop, LiveLook,
        LiveOrient, NRect, Orientation, TICK, TICK_FULL, lag_step, refit_due,
    };
    use std::time::Duration;

    #[test]
    fn lag_step_down_needs_sustained_lateness() {
        let late_gap = TICK_FULL + LAG_LIMIT + Duration::from_millis(1);
        let mut late = 0;
        for i in 1..LAG_FRAMES {
            let (next, down) = lag_step(late, late_gap, TICK_FULL, true);
            assert!(!down, "stepped down early at frame {i}");
            late = next;
        }
        assert_eq!(lag_step(late, late_gap, TICK_FULL, true), (0, true));
    }

    #[test]
    fn lag_step_ignores_on_time_frames_and_non_auto() {
        let late_gap = TICK_FULL + LAG_LIMIT + Duration::from_millis(1);
        assert_eq!(lag_step(0, TICK_FULL, TICK_FULL, true), (0, false));
        assert_eq!(lag_step(10, TICK_FULL, TICK_FULL, true), (8, false));
        assert_eq!(lag_step(10, late_gap, TICK_FULL, false), (8, false));
        // Exactly at the limit is not late.
        assert_eq!(
            lag_step(0, TICK_FULL + LAG_LIMIT, TICK_FULL, true),
            (0, false)
        );
        // A sustained mix of late and on-time frames (1 late per 3) never accumulates.
        let mut late = 0;
        for i in 0..1000 {
            let gap = if i % 3 == 0 { late_gap } else { TICK_FULL };
            let (next, down) = lag_step(late, gap, TICK_FULL, true);
            assert!(!down);
            late = next;
        }
    }

    #[test]
    fn effects_rate_intervals() {
        assert_eq!(EffectsRate::Auto.interval(true, 120), TICK_FULL);
        assert_eq!(EffectsRate::Auto.interval(false, 120), TICK);
        let ms = |r: EffectsRate, native| r.interval(false, native).as_secs_f64() * 1000.0;
        assert!((ms(EffectsRate::Fps24, 60) - 41.67).abs() < 0.01);
        assert!((ms(EffectsRate::Fps120, 60) - 8.33).abs() < 0.01);
        assert!((ms(EffectsRate::Native, 144) - 6.94).abs() < 0.01);
        assert!(EffectsRate::Native.interval(true, 0) <= Duration::from_secs(1));
    }
    use crate::session::{LiveTarget, RowBand};
    use flexdrum_imaging::develop::{EngineKind, Film};

    fn band(first: u32, rows: u32, width: u32, total: u32) -> RowBand {
        let mut data = Vec::new();
        for y in first..first + rows {
            for x in 0..width {
                data.extend_from_slice(&[(y * 10) as u16, x as u16, 7]);
            }
        }
        RowBand {
            target: LiveTarget::Preview,
            width,
            total,
            first,
            data,
        }
    }

    #[test]
    fn buffer_folds_bands_into_a_small_image() {
        let mut b = LiveBuffer::new(3000, 2000);
        assert_eq!(b.k, 3);
        assert_eq!(b.size(), (1000, 667));
        b.push(&band(0, 16, 3000, 2000));
        assert_eq!(b.filled_from(0).height, 6); // rows 0, 3, .. 15
        b.push(&band(16, 10, 3000, 2000));
        let f = b.filled_from(0);
        assert_eq!(f.height, 9); // through row 24
        // Row 24 lands in buffer row 8; pixel 1 averages source x 3..6.
        assert_eq!(f.pixel(1, 8), [240, 4, 7]);
        let tail = b.filled_from(6);
        assert_eq!(tail.height, 3);
        assert_eq!(tail.pixel(1, 2), [240, 4, 7]);
        assert_eq!(b.filled_from(20).height, 0);
    }

    #[test]
    fn identity_orientation_fills_top_down_and_turns_map_the_direction() {
        let o = Orientation::default();
        assert_eq!(
            o.scanned(0.25),
            NRect {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 0.25
            }
        );
        assert_eq!(
            o.unscanned(0.25),
            NRect {
                x: 0.0,
                y: 0.25,
                w: 1.0,
                h: 0.75
            }
        );
        assert_eq!(o.advance_angle(), 180.0);
        // A quarter turn clockwise: the rows arrive from the right edge leftwards.
        let q = Orientation {
            turns: 1,
            mirror: false,
        };
        assert_eq!(
            q.scanned(0.25),
            NRect {
                x: 0.75,
                y: 0.0,
                w: 0.25,
                h: 1.0
            }
        );
        assert_eq!(q.advance_angle(), 270.0);
    }

    #[test]
    fn every_orientation_maps_the_scan_onto_the_view() {
        for k in 0..8u8 {
            let o = Orientation {
                turns: k % 4,
                mirror: k >= 4,
            };
            let f = 0.25;
            let (done, rest) = (o.scanned(f), o.unscanned(f));
            // The two parts tile the view.
            let area = |r: NRect| r.w * r.h;
            assert!((area(done) - f).abs() < 1e-6, "{o:?}");
            assert!((area(rest) - (1.0 - f)).abs() < 1e-6, "{o:?}");
            assert!((area(done) + area(rest) - 1.0).abs() < 1e-6);
            // The scan line sits between them and the advance points from done to rest.
            let mid = |r: NRect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
            let (d, r) = (mid(done), mid(rest));
            let want = match ((r.0 - d.0).abs() > 1e-3, r.0 > d.0, r.1 > d.1) {
                (true, true, _) => 90.0,
                (true, false, _) => 270.0,
                (false, _, true) => 180.0,
                (false, _, false) => 0.0,
            };
            assert_eq!(o.advance_angle(), want, "{o:?}");
            // Odd turns sweep across, even turns down or up.
            assert_eq!(done.w < 1.0, o.swaps(), "{o:?}");
            // The developed rows turn the same way.
            let img = flexdrum_imaging::image::Image::new(6, 2);
            let v = o.to_view(img);
            assert_eq!((v.width, v.height), o.size((6, 2)));
        }
    }

    #[test]
    fn twinkle_is_deterministic_sparse_and_flashes_fast_then_fades() {
        use super::twinkle;
        let mut lit = 0;
        let mut dark = 0;
        let mut peak: f32 = 0.0;
        let mut mean = [0.0f32; 2];
        for c in 0..80 {
            for r in 0..12 {
                for step in 0..30 {
                    let t = step as f32 * 0.033;
                    let v = twinkle(c, r, t, 0.0);
                    assert_eq!(v, twinkle(c, r, t, 0.0));
                    assert!((0.0..=1.0).contains(&v));
                    peak = peak.max(v);
                    if v < 0.1 {
                        dark += 1;
                    } else {
                        lit += 1;
                    }
                    mean[0] += v;
                    mean[1] += twinkle(c, r, t, 1.0);
                }
            }
        }
        // Most boxes are dim most of the time, some flash brightly, a boost lights more.
        assert!(dark > 3 * lit, "dark {dark} lit {lit}");
        assert!(peak > 0.9);
        assert!(mean[1] > mean[0] * 1.5);
        // Neighbours do not move together (no coherent wave).
        let a: Vec<f32> = (0..200)
            .map(|i| twinkle(3, 4, i as f32 * 0.05, 1.0))
            .collect();
        let b: Vec<f32> = (0..200)
            .map(|i| twinkle(4, 4, i as f32 * 0.05, 1.0))
            .collect();
        assert_ne!(a, b);
        // A flash rises in fewer frames than it falls.
        let (c, r) = (0..400u32)
            .map(|c| (c, 0u32))
            .find(|&(c, r)| twinkle(c, r, 0.0, 0.0) > 0.0)
            .expect("some box is lit at the start");
        let samples: Vec<f32> = (0..2000)
            .map(|i| twinkle(c, r, i as f32 * 0.001, 0.0))
            .collect();
        let top = samples
            .iter()
            .enumerate()
            .max_by(|x, y| x.1.total_cmp(y.1))
            .unwrap()
            .0;
        let rise = (0..top).rev().take_while(|&i| samples[i] > 0.0).count();
        let fall = (top + 1..samples.len())
            .take_while(|&i| samples[i] > 0.0)
            .count();
        assert!(fall > 3 * rise.max(1), "rise {rise} fall {fall}");
    }

    fn preview_look() -> LiveLook {
        LiveLook {
            setting: None,
            film: Film::ColorNegative,
            engine: EngineKind::Print,
            setup: None,
        }
    }

    #[test]
    fn live_develop_skips_sharpening_and_keeps_the_rows() {
        let mut b = LiveBuffer::new(200, 100);
        b.push(&band(0, 40, 200, 100));
        let (img, smear, tint) = LiveDevelop::new(b, preview_look()).frame(Orientation::default());
        assert_eq!((img.width, img.height), (200, 40));
        assert_eq!((smear.width, smear.height), (48, 1));
        assert_eq!(tint.len(), super::SHIMMER_COLS);
        assert!(tint.iter().flatten().all(|v| (0.0..=1.0).contains(v)));
        // Turned a quarter, the smear runs down the side of the scan.
        let q = Orientation {
            turns: 1,
            mirror: false,
        };
        let mut b = LiveBuffer::new(200, 100);
        b.push(&band(0, 40, 200, 100));
        let (img, smear, _) = LiveDevelop::new(b, preview_look()).frame(q);
        assert_eq!((img.width, img.height), (40, 200));
        assert_eq!((smear.width, smear.height), (1, 48));
    }

    #[test]
    fn the_fit_is_redone_as_rows_double_then_frozen_at_half() {
        let height = 700;
        let fits: Vec<usize> = (1..=height)
            .scan(0, |fitted, rows| {
                let due = refit_due(*fitted, rows, height);
                if due {
                    *fitted = rows;
                }
                Some(due.then_some(rows))
            })
            .flatten()
            .collect();
        assert_eq!(fits, [1, 2, 4, 8, 16, 32, 64, 128, 256, 512]);
        // Each fit develops every row so far again: about twice the frame in all.
        assert!(fits.iter().sum::<usize>() + height < 3 * height);
    }

    /// Bands of a simulated scan with a gradient, so a fit on the first rows differs from one on
    /// the whole.
    fn gradient_band(first: u32, rows: u32, width: u32, total: u32) -> RowBand {
        let mut data = Vec::new();
        for y in first..first + rows {
            for x in 0..width {
                let v = (2000 + y * 40 + x * 3) as u16;
                data.extend_from_slice(&[v, v / 2 + 800, v / 3 + 600]);
            }
        }
        RowBand {
            target: LiveTarget::Preview,
            width,
            total,
            first,
            data,
        }
    }

    #[test]
    fn the_last_live_frame_equals_a_whole_develop_with_the_frozen_fit() {
        use flexdrum_imaging::develop;
        let (width, total) = (300, 400);
        for o in [
            Orientation::default(),
            Orientation {
                turns: 1,
                mirror: true,
            },
        ] {
            let mut live = LiveDevelop::new(LiveBuffer::new(width, total), preview_look());
            let mut first = 0;
            while first < total {
                let rows = 23.min(total - first);
                live.push(&gradient_band(first, rows, width, total));
                live.frame(o);
                first += rows;
            }
            let (img, _, _) = live.frame(o);
            let (frozen, _, fitted) = live.fit.as_ref().unwrap();
            assert!(*fitted < total as usize, "frozen before the last band");
            let mut whole = frozen.clone();
            whole.correction.apply_usm = Some(false);
            whole.correction.apply_color_noise = Some(false);
            let want = develop::develop(&live.buffer.filled_from(0), &whole, LIVE_DARK, 0.0, false);
            assert_eq!(img.data, o.to_view(want.image).data, "{o:?}");
        }
    }

    #[test]
    fn a_batch_setting_develops_each_row_once() {
        let look = LiveLook {
            setting: Some(flexdrum_imaging::workflow::default_setting(
                Film::ColorNegative,
            )),
            ..preview_look()
        };
        let mut live = LiveDevelop::new(LiveBuffer::new(100, 100), look);
        live.push(&gradient_band(0, 50, 100, 100));
        live.frame(Orientation::default());
        let before = live.developed.data.clone();
        live.push(&gradient_band(50, 50, 100, 100));
        let (img, _, _) = live.frame(Orientation::default());
        assert_eq!(img.height, 100);
        // The rows developed first are kept, not developed again.
        assert_eq!(&live.developed.data[..before.len()], &before[..]);
        assert_eq!(live.fit.as_ref().unwrap().2, 50);
    }
}
