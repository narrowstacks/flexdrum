//! The performance overlay (Settings > Developer): frame rate, a frame time graph and the work
//! behind the viewer's frames, in the viewer's top left corner.
//!
//! It is a view of its own laid over the viewer region, not inside it, so refreshing it twice a
//! second does not draw the viewer again (and count as a viewer frame).

use std::time::{Duration, Instant};

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::Workspace;
use super::prefs::PerfOverlay;
use super::testid::tid;
use crate::perf::{self, KINDS, Work};
use crate::theme::{TextRole, TextRoleExt};

/// How often the overlay refreshes while shown.
const REFRESH: Duration = Duration::from_millis(500);
/// The graph's size, points, and the frame time at its top.
const GRAPH_W: f32 = 180.0;
const GRAPH_H: f32 = 36.0;
const GRAPH_TOP_MS: f32 = 50.0;

pub(super) struct PerfOverlayView {
    ws: WeakEntity<Workspace>,
    /// Counts at the last refresh, for per-second rates.
    mark: Option<(Instant, [u64; KINDS])>,
    rates: [f64; KINDS],
}

impl PerfOverlayView {
    fn new(ws: WeakEntity<Workspace>) -> Self {
        PerfOverlayView {
            ws,
            mark: None,
            rates: [0.0; KINDS],
        }
    }

    /// Per-second rates of the counters since the last refresh at least a quarter second ago.
    fn update_rates(&mut self) {
        let (now, counts) = (Instant::now(), perf::counts());
        match self.mark {
            Some((t, was)) if now - t >= Duration::from_millis(250) => {
                let dt = (now - t).as_secs_f64();
                for k in 0..KINDS {
                    self.rates[k] = (counts[k] - was[k]) as f64 / dt;
                }
                self.mark = Some((now, counts));
            }
            Some(_) => {}
            None => self.mark = Some((now, counts)),
        }
    }
}

/// What the workspace adds to the overlay's full detail.
struct WorkspaceStats {
    level: PerfOverlay,
    tiles: Option<(usize, usize)>,
    renders: usize,
    tile_jobs: usize,
    saves: usize,
    scanning: bool,
}

impl Render for PerfOverlayView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(ws) = self.ws.upgrade() else {
            return div().into_any_element();
        };
        let w = ws.read(cx);
        let stats = WorkspaceStats {
            level: w.settings.dev.perf_overlay,
            tiles: w.tile_counts(),
            renders: w
                .docs
                .iter()
                .filter(|d| d.rendering || d.rendering_before)
                .count(),
            tile_jobs: w
                .docs
                .iter()
                .map(|d| d.tiles.busy as usize + d.before_tiles.busy as usize)
                .sum(),
            saves: w
                .docs
                .iter()
                .filter(|d| d.save == super::SaveState::Saving)
                .count(),
            scanning: w.busy,
        };
        if stats.level == PerfOverlay::Off {
            return div().into_any_element();
        }
        self.update_rates();
        let frames = perf::frames();
        let now = Instant::now();
        let fps = frames.fps(now);
        let intervals = frames.intervals();
        let last_ms = intervals.last().map_or(0.0, |d| ms(*d));
        let white = gpui_kit::white();
        let line = |text: String| div().child(text);
        let mut panel = div()
            .v_flex()
            .gap_0p5()
            .px_2()
            .py_1()
            .rounded(px(5.))
            .bg(gpui_kit::black().opacity(0.72))
            .text_role(TextRole::Caption, cx)
            .numeric()
            .text_color(white)
            .child(line(if fps == 0 {
                "viewer idle".to_string()
            } else {
                format!("{fps} fps  {last_ms:.1} ms")
            }));
        if matches!(stats.level, PerfOverlay::Graph | PerfOverlay::Full) {
            panel = panel.child(tid("perf-graph", graph(intervals)));
        }
        if stats.level == PerfOverlay::Full {
            let (build, build_max) = frames.build_times();
            let r = &self.rates;
            let rate = |w: Work| r[w as usize];
            panel = panel
                .child(line(format!(
                    "viewer build {:.1} ms (max {:.1})",
                    ms(build),
                    ms(build_max)
                )))
                .child(line(format!(
                    "renders/s: viewer {:.0}  panels {:.0}  window {:.0}",
                    rate(Work::ViewerRender),
                    rate(Work::RegionRender),
                    rate(Work::WorkspaceRender)
                )))
                .child(line(format!(
                    "tiles: {} in view  {:.0}/s rendered  queue {}",
                    stats
                        .tiles
                        .map_or("none".into(), |(ready, all)| format!("{ready}/{all}")),
                    rate(Work::TileRendered),
                    perf::tile_queue()
                )))
                .child(line(format!(
                    "GPU images: {} live  {:.0}/s new",
                    crate::render::live_images(),
                    rate(Work::Image)
                )))
                .child(line(format!(
                    "memory: {}",
                    crate::platform::resident_memory()
                        .map_or("unknown".into(), |b| format!("{} MB", b / (1024 * 1024)))
                )))
                .child(line(format!(
                    "jobs: render {}  tiles {}  save {}  scan {}",
                    stats.renders,
                    stats.tile_jobs,
                    stats.saves,
                    if stats.scanning { "yes" } else { "no" }
                )))
                .child(line(format!(
                    "slow frames (> {} ms): {}",
                    perf::SLOW_FRAME.as_millis(),
                    frames.slow
                )));
        }
        tid("perf-overlay", panel).into_any_element()
    }
}

fn ms(d: Duration) -> f32 {
    d.as_secs_f32() * 1000.0
}

/// One bar per frame interval, newest on the right, with a line at 60 fps; green under 60 fps'
/// time, amber under 30's, red over.
fn graph(intervals: Vec<Duration>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let o = b.origin;
            window.paint_quad(fill(b, gpui_kit::white().opacity(0.08)));
            let bar_w = GRAPH_W / (perf::FRAME_HISTORY - 1) as f32;
            let n = intervals.len();
            for (i, d) in intervals.iter().enumerate() {
                let t = ms(*d);
                let h = (t / GRAPH_TOP_MS).min(1.0) * GRAPH_H;
                let color = if t <= 17.5 {
                    hsla(0.33, 0.7, 0.55, 1.0)
                } else if t <= 34.0 {
                    hsla(0.12, 0.9, 0.55, 1.0)
                } else {
                    hsla(0.0, 0.85, 0.6, 1.0)
                };
                let x = GRAPH_W - (n - i) as f32 * bar_w;
                window.paint_quad(fill(
                    Bounds::new(
                        o + point(px(x), px(GRAPH_H - h)),
                        size(px(bar_w.max(1.0)), px(h)),
                    ),
                    color,
                ));
            }
            let y60 = GRAPH_H - (1000.0 / 60.0 / GRAPH_TOP_MS) * GRAPH_H;
            window.paint_quad(fill(
                Bounds::new(o + point(px(0.), px(y60)), size(px(GRAPH_W), px(1.))),
                gpui_kit::white().opacity(0.5),
            ));
        },
    )
    .w(px(GRAPH_W))
    .h(px(GRAPH_H))
}

impl Workspace {
    /// Applies Settings > Developer: the log filter, frame timing, the overlay's refresh.
    pub(super) fn apply_dev_settings(&mut self, cx: &mut Context<Self>) {
        let dev = &self.settings.dev;
        crate::logging::configure(&dev.log);
        let shown = dev.perf_overlay != PerfOverlay::Off;
        perf::set_recording(shown, dev.warn_slow_frames);
        if !shown {
            self.perf_ticker = None;
            return;
        }
        if self.perf_view.is_none() {
            let ws = cx.weak_entity();
            self.perf_view = Some(cx.new(|_| PerfOverlayView::new(ws)));
        }
        if self.perf_ticker.is_none() {
            let view = self.perf_view.as_ref().expect("made above").downgrade();
            self.perf_ticker = Some(cx.spawn(async move |_, cx| {
                loop {
                    cx.background_executor().timer(REFRESH).await;
                    if view.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }));
        }
        if let Some(v) = &self.perf_view {
            v.update(cx, |_, cx| cx.notify());
        }
    }

    /// The overlay over the viewer's top left corner, when it is shown.
    pub(super) fn perf_overlay_layer(&self) -> Option<AnyElement> {
        if self.settings.dev.perf_overlay == PerfOverlay::Off
            || self.library.open
            || self.editor.is_some()
        {
            return None;
        }
        let view = self.perf_view.clone()?;
        let b = self.viewer_bounds.get();
        // Below the badges the viewer itself puts in that corner.
        let down = if self.past_preview_resolution() || self.live.is_some() {
            34.0
        } else {
            0.0
        };
        Some(
            div()
                .absolute()
                .left(b.origin.x + px(10.))
                .top(b.origin.y + px(10. + down))
                .child(view)
                .into_any_element(),
        )
    }
}
