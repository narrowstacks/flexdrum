//! The performance overlay (Settings > Developer): frame rate, a frame time graph and the work
//! behind the viewer's frames, in the viewer's top left corner.
//!
//! It is a view of its own laid over the viewer region, not inside it, so refreshing it twice a
//! second does not draw the viewer again (and count as a viewer frame).

use std::time::{Duration, Instant};

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::Workspace;
use super::prefs::{PerfOverlay, config_dir};
use super::testid::tid;
use crate::perf::{self, KINDS, Work};
use crate::session::Command;
use crate::theme::{TextRole, TextRoleExt};

/// How often the overlay refreshes while shown.
const REFRESH: Duration = Duration::from_millis(500);
/// The graph's size, points, and the frame time at its top.
const GRAPH_W: f32 = 180.0;
const GRAPH_H: f32 = 36.0;
const GRAPH_TOP_MS: f32 = 50.0;

pub(super) struct PerfOverlayView {
    /// Counts at the last refresh, for per-second rates.
    mark: Option<(Instant, [u64; KINDS])>,
    rates: [f64; KINDS],
    /// What the overlay shows, taken at the last refresh. Rendering only draws it, so drawing the
    /// overlay again (a full redraw) shows the same numbers until the next refresh.
    sample: Option<Sample>,
}

/// What the workspace adds to the overlay's full detail.
pub(super) struct WorkspaceStats {
    level: PerfOverlay,
    tiles: Option<(usize, usize)>,
    renders: usize,
    tile_jobs: usize,
    saves: usize,
    scanning: bool,
}

/// One refresh's numbers.
struct Sample {
    stats: WorkspaceStats,
    fps: usize,
    intervals: Vec<Duration>,
    build: (Duration, Duration),
    slow: u64,
    rates: [f64; KINDS],
    tile_queue: u64,
    live_images: usize,
    memory: Option<u64>,
}

impl PerfOverlayView {
    fn new() -> Self {
        PerfOverlayView {
            mark: None,
            rates: [0.0; KINDS],
            sample: None,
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

    /// Takes the numbers to show until the next refresh.
    fn refresh(&mut self, stats: WorkspaceStats) {
        self.update_rates();
        let frames = perf::frames();
        self.sample = Some(Sample {
            stats,
            fps: frames.fps(Instant::now()),
            intervals: frames.intervals(),
            build: frames.build_times(),
            slow: frames.slow,
            rates: self.rates,
            tile_queue: perf::tile_queue(),
            live_images: crate::render::live_images(),
            memory: crate::platform::resident_memory(),
        });
    }
}

impl Render for PerfOverlayView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(s) = &self.sample else {
            return div().into_any_element();
        };
        let stats = &s.stats;
        if stats.level == PerfOverlay::Off {
            return div().into_any_element();
        }
        let last_ms = s.intervals.last().map_or(0.0, |d| ms(*d));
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
            .text_color(gpui_kit::white())
            .child(line(if s.fps == 0 {
                "viewer idle".to_string()
            } else {
                format!("{} fps  {last_ms:.1} ms", s.fps)
            }));
        if matches!(stats.level, PerfOverlay::Graph | PerfOverlay::Full) {
            panel = panel.child(tid("perf-graph", graph(s.intervals.clone())));
        }
        if stats.level == PerfOverlay::Full {
            let (build, build_max) = s.build;
            let rate = |w: Work| s.rates[w as usize];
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
                    s.tile_queue
                )))
                .child(line(format!(
                    "GPU images: {} live  {:.0}/s new",
                    s.live_images,
                    rate(Work::Image)
                )))
                .child(line(format!(
                    "memory: {}",
                    s.memory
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
                    s.slow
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
        let recordings = dev.record_scanner.then(|| config_dir().recordings());
        self.session.send(Command::SetRecordings(recordings));
        let shown = dev.perf_overlay != PerfOverlay::Off;
        perf::set_recording(shown, dev.warn_slow_frames);
        if !shown {
            self.perf_ticker = None;
            return;
        }
        if self.perf_view.is_none() {
            self.perf_view = Some(cx.new(|_| PerfOverlayView::new()));
        }
        if self.perf_ticker.is_none() {
            self.perf_ticker = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(REFRESH).await;
                    if this.update(cx, |w, cx| w.refresh_perf_overlay(cx)).is_err() {
                        break;
                    }
                }
            }));
        }
        self.refresh_perf_overlay(cx);
    }

    /// Takes the overlay's numbers now and draws it again.
    fn refresh_perf_overlay(&mut self, cx: &mut Context<Self>) {
        let stats = WorkspaceStats {
            level: self.settings.dev.perf_overlay,
            tiles: self.tile_counts(),
            renders: self
                .docs
                .iter()
                .filter(|d| d.rendering || d.rendering_before || d.rendering_curve_ref)
                .count(),
            tile_jobs: self
                .docs
                .iter()
                .map(|d| d.tiles.busy as usize + d.before_tiles.busy as usize)
                .sum(),
            saves: self
                .docs
                .iter()
                .filter(|d| d.save == super::SaveState::Saving)
                .count(),
            scanning: self.busy,
        };
        if let Some(v) = &self.perf_view {
            v.update(cx, |v, cx| {
                v.refresh(stats);
                cx.notify();
            });
        }
    }

    /// The overlay over the viewer's top left corner, when it is shown.
    pub(super) fn perf_overlay_layer(&self) -> Option<AnyElement> {
        if self.settings.dev.perf_overlay == PerfOverlay::Off
            || self.in_library()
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
