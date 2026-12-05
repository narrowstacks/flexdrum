//! Live scan display: rows of a running preview or batch scan fill in on screen as they arrive,
//! like FlexColor's progressive display.
//!
//! The scanner thread sends throttled row bands. The window only queues them; a background task
//! folds them into a small linear buffer, develops the rows received so far with the scan's
//! setting (without sharpening or the color noise filter) and uploads the result. The finished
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
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::workflow;
use gpui_kit::*;

use super::Workspace;
use crate::batch::Crop;
use crate::render;
use crate::session::{LiveTarget, RowBand};
use crate::theme::palette;

/// Long side of the live buffer. The viewer stretches it; the final render replaces it.
pub const LIVE_SIDE: usize = 1024;
/// Shimmer frame interval (about 30 fps), only while a scan runs.
const TICK: Duration = Duration::from_millis(33);
/// Dark noise level used for live development (the documents' default).
const LIVE_DARK: f32 = 2.0;
/// Shimmer grid: at most this many boxes along the scan line and rows ahead of it (960 quads).
const SHIMMER_COLS: usize = 80;
const SHIMMER_ROWS: usize = 12;
/// Smallest shimmer box, points.
const SHIMMER_CELL: f32 = 8.0;

/// A cheap integer hash (a few multiplies and shifts), for per-box randomness.
fn hash(a: u32, b: u32, c: u32) -> u32 {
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
}

impl LiveEffect {
    pub const ALL: [LiveEffect; 3] = [LiveEffect::None, LiveEffect::Blur, LiveEffect::Shimmer];

    pub fn label(self) -> &'static str {
        match self {
            LiveEffect::None => "None",
            LiveEffect::Blur => "Blur",
            LiveEffect::Shimmer => "Shimmer",
        }
    }
}

/// The box a live job fills inside `crop` (x, y, w, h): the output's aspect (sides swapped for a
/// quarter turn), scaled to fit within the crop and centered. Turns of 0 and 2 fill it.
pub fn fit_live_box(crop: (f32, f32, f32, f32), o: Orientation) -> (f32, f32, f32, f32) {
    let (x, y, w, h) = crop;
    let (sw, sh) = o.size((w, h));
    let k = (w / sw.max(f32::EPSILON)).min(h / sh.max(f32::EPSILON));
    let (bw, bh) = (sw * k, sh * k);
    (x + (w - bw) / 2.0, y + (h - bh) / 2.0, bw, bh)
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

impl Orientation {
    /// A scanner-space rectangle in viewer space.
    pub fn rect(self, r: NRect) -> NRect {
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
    pub fn to_view(self, img: Image) -> Image {
        self.image(img)
    }

    /// Where rows `0..f` (a fraction of the scan) appear.
    pub fn scanned(self, f: f32) -> NRect {
        self.rect(NRect {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: f,
        })
    }

    /// Where the rows still to come appear.
    pub fn unscanned(self, f: f32) -> NRect {
        self.rect(NRect {
            x: 0.0,
            y: f,
            w: 1.0,
            h: 1.0 - f,
        })
    }

    /// The direction the scan advances in the viewer, as a CSS-style gradient angle (180 is
    /// downwards).
    pub fn advance_angle(self) -> f32 {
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

    /// The rows filled so far.
    pub fn filled(&self) -> Image {
        let n = self.view.width * 3 * self.rows;
        Image {
            width: self.view.width,
            height: self.rows,
            data: self.view.data[..n].to_vec(),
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

/// The developed rows so far (14-bit display-encoded, in viewer space), a one-row smear of
/// the newest rows for the Blur effect (turned the same way) and the newest row's colors for
/// the Shimmer effect (scanner order).
pub fn develop_live(
    filled: &Image,
    look: &LiveLook,
    orient: Orientation,
) -> (Image, Image, Vec<[f32; 3]>) {
    let base = match &look.setting {
        Some(s) => s.clone(),
        None => develop::fit(
            workflow::default_setting(look.film),
            look.engine,
            filled,
            true,
        )
        .unwrap_or_else(|_| workflow::default_setting(look.film)),
    };
    let mut s = base;
    // Sharpening and the color noise filter are the slow stages; the live view skips them.
    s.correction.apply_usm = Some(false);
    s.correction.apply_color_noise = Some(false);
    let out = develop::develop_scaled(filled, &s, LIVE_DARK, false, 1.0).image;
    let last = out.height.saturating_sub(1);
    let smear = Image {
        width: out.width,
        height: 1,
        data: out.row(last).to_vec(),
    }
    .downscale(48);
    let tint = row_tint(&out, SHIMMER_COLS);
    (orient.to_view(out), orient.to_view(smear), tint)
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
    buffer: Arc<Mutex<LiveBuffer>>,
    pending: Vec<RowBand>,
    pub frame: Option<LiveFrame>,
    /// Scanner rows the current frame shows.
    pub shown: u32,
    rendering: bool,
    look: LiveLook,
    pub orientation: Orientation,
    /// Tiny render of the frame's previous preview, for the Blur effect on previews.
    pub backdrop: Option<Arc<RenderImage>>,
    pub started: Instant,
    /// When the last band arrived: the shimmer sparkles more just after.
    pub last_band: Instant,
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
    /// Queues a band of a running scan for display, starting the live view on the first one.
    pub(super) fn on_rows(&mut self, band: RowBand, cx: &mut Context<Self>) {
        if self.live.as_ref().is_none_or(|l| l.target != band.target) {
            self.start_live(&band, cx);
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
            LiveTarget::Preview => (
                LiveLook {
                    setting: None,
                    film: self.film,
                    engine: self.engine,
                },
                None,
                self.preview_display(self.frame.id),
            ),
            LiveTarget::Job(job) => (
                LiveLook {
                    setting: self.batch_setting.clone(),
                    film: self.batch_film,
                    engine: self.batch_engine,
                },
                self.job_crops.get(&job).copied(),
                self.job_orients.get(&job).copied().unwrap_or_default(),
            ),
        };
        self.live = Some(LiveScan {
            target: band.target,
            total: band.total,
            received: 0,
            bands: 0,
            size,
            buffer: Arc::new(Mutex::new(buffer)),
            pending: Vec::new(),
            frame: None,
            shown: 0,
            rendering: false,
            look,
            orientation,
            backdrop: None,
            started: Instant::now(),
            last_band: Instant::now(),
            on_preview,
        });
        if band.target == LiveTarget::Preview {
            self.live_backdrop(cx);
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
        let (view, setting) = (d.view().clone(), d.render_setting());
        cx.spawn(async move |this, cx| {
            let tiny = cx
                .background_executor()
                .spawn(async move {
                    let small = view.downscale(40);
                    render::to_render_image(
                        &develop::develop(&small, &setting, LIVE_DARK, true).image,
                    )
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

    /// Develops what has arrived, one render at a time; bands that come in meanwhile wait for
    /// the next one.
    fn ensure_live_render(&mut self, cx: &mut Context<Self>) {
        let Some(l) = self.live.as_mut() else { return };
        if l.rendering || l.pending.is_empty() {
            return;
        }
        l.rendering = true;
        let bands = std::mem::take(&mut l.pending);
        let rows = l.received;
        let (buffer, look, orient, target) =
            (l.buffer.clone(), l.look.clone(), l.orientation, l.target);
        cx.spawn(async move |this, cx| {
            let (image, smear, tint) = cx
                .background_executor()
                .spawn(async move {
                    let filled = {
                        let mut b = buffer.lock().unwrap();
                        for band in &bands {
                            b.push(band);
                        }
                        b.filled()
                    };
                    let (img, smear, tint) = develop_live(&filled, &look, orient);
                    (
                        render::to_render_image(&img),
                        render::to_render_image(&smear),
                        tint,
                    )
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                if let Some(l) = w.live.as_mut().filter(|l| l.target == target) {
                    l.rendering = false;
                    l.frame = Some(LiveFrame { image, smear, tint });
                    l.shown = rows;
                    w.ensure_live_render(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Redraws about 30 times a second while a shimmering scan runs (not with reduced motion).
    pub(super) fn ensure_live_ticker(&mut self, cx: &mut Context<Self>) {
        if self.live_ticking
            || self.live.is_none()
            || self.settings.live_effect != LiveEffect::Shimmer
            || cx.reduce_motion()
        {
            return;
        }
        self.live_ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let go = this
                    .update(cx, |w, cx| {
                        let on = w.live.is_some()
                            && w.settings.live_effect == LiveEffect::Shimmer
                            && !cx.reduce_motion();
                        if on {
                            cx.notify();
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
        let p = palette(cx);
        let (ax, ay, aw, ah) = area;
        let o = l.orientation;
        let f = l.fraction();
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
        let effect = self.settings.live_effect;
        // Previews have nothing under them and get an opaque placeholder; a batch crop dims
        // its preview so the new rows stand out.
        let preview = l.target == LiveTarget::Preview;
        let placeholder = Hsla {
            l: p.viewer.l * 0.45,
            ..p.viewer
        };
        out.push(
            place(rest)
                .bg(if preview {
                    placeholder
                } else {
                    gpui_kit::black().opacity(0.4)
                })
                .into_any_element(),
        );
        match effect {
            LiveEffect::None => {}
            LiveEffect::Blur => {
                let angle = o.advance_angle();
                if let (true, Some(b)) = (preview, l.backdrop.clone()) {
                    // The previous preview, blurred by stretching, under the rows to come.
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
                } else if let Some(fr) = &l.frame {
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
                            .opacity(if preview { 0.8 } else { 0.5 })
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
                    if preview {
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
            }
            LiveEffect::Shimmer => {
                // Up to 80 x 12 boxes ahead of the line, each twinkling on its own; only the
                // lit ones are drawn (at most 960 quads). Near the line they take the colors
                // of the newest rows, further out the accent, and they fade with distance.
                let (t, boost) = if cx.reduce_motion() {
                    (0.0, 0.0)
                } else {
                    (
                        l.started.elapsed().as_secs_f32(),
                        (-l.last_band.elapsed().as_secs_f32() / 0.3).exp(),
                    )
                };
                let (span_w, span_h) = {
                    let r = o.rect(NRect {
                        x: 0.0,
                        y: 0.0,
                        w: 1.0,
                        h: 1.0,
                    });
                    (r.w * aw, r.h * ah)
                };
                let along = if o.swaps() { span_h } else { span_w };
                let down = if o.swaps() { span_w } else { span_h };
                let cols = ((along / SHIMMER_CELL).floor() as usize).clamp(1, SHIMMER_COLS);
                let cell = along / cols as f32;
                let accent = Rgba::from(p.accent);
                let tint = l.frame.as_ref().map(|fr| fr.tint.as_slice()).unwrap_or(&[]);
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
        }
        if let Some(fr) = &l.frame {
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
        if l.received < l.total {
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
            let mut layers = vec![(2.0, 0.95)];
            if self.settings.glow_line {
                layers = vec![(22.0, 0.06), (12.0, 0.12), (6.0, 0.25), (2.0, 1.0)];
            }
            for (t, a) in layers {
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
}

#[cfg(test)]
mod tests {
    use super::{LiveBuffer, LiveLook, NRect, Orientation, develop_live, fit_live_box};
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
        assert_eq!(b.filled().height, 6); // rows 0, 3, .. 15
        b.push(&band(16, 10, 3000, 2000));
        let f = b.filled();
        assert_eq!(f.height, 9); // through row 24
        // Row 24 lands in buffer row 8; pixel 1 averages source x 3..6.
        assert_eq!(f.pixel(1, 8), [240, 4, 7]);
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
    fn live_box_stays_inside_the_crop_for_every_orientation() {
        // A narrow crop at the image edge, and a wide one.
        for crop in [
            (0.0, 40.0, 30.0, 90.0),
            (50.0, 10.0, 200.0, 40.0),
            (5.0, 5.0, 60.0, 60.0),
        ] {
            for k in 0..8u8 {
                let o = Orientation {
                    turns: k % 4,
                    mirror: k >= 4,
                };
                let (x, y, w, h) = fit_live_box(crop, o);
                let eps = 1e-3;
                assert!(x >= crop.0 - eps && y >= crop.1 - eps, "{o:?} {crop:?}");
                assert!(x + w <= crop.0 + crop.2 + eps, "{o:?} {crop:?}");
                assert!(y + h <= crop.1 + crop.3 + eps, "{o:?} {crop:?}");
                // The output's aspect, centered, touching the crop on at least one axis.
                let (sw, sh) = o.size((crop.2, crop.3));
                assert!((w / h - sw / sh).abs() < 1e-3, "{o:?}");
                assert!(
                    (w - crop.2).abs() < eps || (h - crop.3).abs() < eps,
                    "{o:?}"
                );
                assert!(((x + w / 2.0) - (crop.0 + crop.2 / 2.0)).abs() < eps);
                if !o.swaps() {
                    assert_eq!((x, y, w, h), crop, "{o:?}");
                }
            }
        }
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

    #[test]
    fn live_develop_skips_sharpening_and_keeps_the_rows() {
        let mut b = LiveBuffer::new(200, 100);
        b.push(&band(0, 40, 200, 100));
        let look = LiveLook {
            setting: None,
            film: Film::ColorNegative,
            engine: EngineKind::Print,
        };
        let (img, smear, tint) = develop_live(&b.filled(), &look, Orientation::default());
        assert_eq!((img.width, img.height), (200, 40));
        assert_eq!((smear.width, smear.height), (48, 1));
        assert_eq!(tint.len(), super::SHIMMER_COLS);
        assert!(tint.iter().flatten().all(|v| (0.0..=1.0).contains(v)));
        // Turned a quarter, the smear runs down the side of the scan.
        let q = Orientation {
            turns: 1,
            mirror: false,
        };
        let (img, smear, _) = develop_live(&b.filled(), &look, q);
        assert_eq!((img.width, img.height), (40, 200));
        assert_eq!((smear.width, smear.height), (1, 48));
    }
}
