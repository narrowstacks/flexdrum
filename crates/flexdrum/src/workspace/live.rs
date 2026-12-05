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
//! Everything is identity today; a rotated crop only needs a different `Orientation`.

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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Orientation {
    pub turns: u8,
    pub mirror: bool,
}

impl Orientation {
    /// A point in scanner space (x across a row, y down the rows) to viewer space.
    fn point(self, (mut x, y): (f32, f32)) -> (f32, f32) {
        if self.mirror {
            x = 1.0 - x;
        }
        match self.turns % 4 {
            0 => (x, y),
            1 => (1.0 - y, x),
            2 => (1.0 - x, 1.0 - y),
            _ => (y, 1.0 - x),
        }
    }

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
        let img = if self.mirror { img.mirror() } else { img };
        img.rotate(u32::from(self.turns % 4))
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

/// The developed rows so far (14-bit display-encoded, in viewer space) and a one-row smear of
/// the newest rows for the Blur effect.
pub fn develop_live(filled: &Image, look: &LiveLook, orient: Orientation) -> (Image, Image) {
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
    (orient.to_view(out), smear)
}

/// A developed live frame, uploaded.
pub struct LiveFrame {
    pub image: Arc<RenderImage>,
    pub smear: Arc<RenderImage>,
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
        l.pending.push(band);
        self.ensure_live_render(cx);
        self.ensure_live_ticker(cx);
    }

    fn start_live(&mut self, band: &RowBand, cx: &mut Context<Self>) {
        let buffer = LiveBuffer::new(band.width, band.total);
        let size = buffer.size();
        let (look, on_preview) = match band.target {
            LiveTarget::Preview => (
                LiveLook {
                    setting: None,
                    film: self.film,
                    engine: self.engine,
                },
                None,
            ),
            LiveTarget::Job(job) => (
                LiveLook {
                    setting: self.batch_setting.clone(),
                    film: self.batch_film,
                    engine: self.batch_engine,
                },
                self.job_crops.get(&job).copied(),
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
            orientation: Orientation::default(),
            backdrop: None,
            started: Instant::now(),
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
        let (view, setting) = (d.view().clone(), d.setting());
        cx.spawn(async move |this, cx| {
            let tiny = cx
                .background_executor()
                .spawn(async move {
                    let small = view.downscale(40);
                    render::to_render_image(
                        &develop::develop(&small, &setting, LIVE_DARK, false).image,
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
            let (image, smear) = cx
                .background_executor()
                .spawn(async move {
                    let filled = {
                        let mut b = buffer.lock().unwrap();
                        for band in &bands {
                            b.push(band);
                        }
                        b.filled()
                    };
                    let (img, smear) = develop_live(&filled, &look, orient);
                    (
                        render::to_render_image(&img),
                        render::to_render_image(&smear),
                    )
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                if let Some(l) = w.live.as_mut().filter(|l| l.target == target) {
                    l.rendering = false;
                    l.frame = Some(LiveFrame { image, smear });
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
                            .child(
                                img(ImageSource::Render(fr.smear.clone()))
                                    .size_full()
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
                // Up to 96 columns by 6 rows of boxes ahead of the line: at most 576 quads.
                let t = if cx.reduce_motion() {
                    0.0
                } else {
                    l.started.elapsed().as_secs_f32()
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
                let along = if o.turns % 2 == 1 { span_h } else { span_w };
                let down = if o.turns % 2 == 1 { span_w } else { span_h };
                let cell = (along / 96.0).max(10.0);
                let cols = (along / cell).ceil() as usize;
                let rows = 6usize;
                for r in 0..rows {
                    let y0 = f + r as f32 * cell / down.max(1.0);
                    let hgt = (cell / down.max(1.0)).min(1.0 - y0);
                    if hgt <= 0.0 {
                        break;
                    }
                    for c in 0..cols {
                        let phase = t * 5.0 - c as f32 * 0.35 + r as f32 * 0.8;
                        let a = (0.5 + 0.5 * phase.sin()) * (1.0 - r as f32 / rows as f32);
                        let x0 = c as f32 / cols as f32;
                        let cell_r = o.rect(NRect {
                            x: x0,
                            y: y0,
                            w: 1.0 / cols as f32,
                            h: hgt,
                        });
                        out.push(
                            place(cell_r)
                                .p(px(1.5))
                                .child(
                                    div()
                                        .size_full()
                                        .rounded(px(2.))
                                        .bg(p.accent.opacity(0.05 + 0.45 * a)),
                                )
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
    use super::{LiveBuffer, LiveLook, NRect, Orientation, develop_live};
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
    fn live_develop_skips_sharpening_and_keeps_the_rows() {
        let mut b = LiveBuffer::new(200, 100);
        b.push(&band(0, 40, 200, 100));
        let look = LiveLook {
            setting: None,
            film: Film::ColorNegative,
            engine: EngineKind::Print,
        };
        let (img, smear) = develop_live(&b.filled(), &look, Orientation::default());
        assert_eq!((img.width, img.height), (200, 40));
        assert_eq!((smear.width, smear.height), (48, 1));
    }
}
