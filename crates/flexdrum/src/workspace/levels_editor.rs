//! The histogram over the Levels rows: the picture before its levels, with FlexColor's three
//! handles under it (shadow, midtone or the channel's neutral point, highlight). It edits the
//! same values as the rows, on the FlexColor and Print conversions.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use flexdrum_imaging::curves;
use flexdrum_imaging::develop;
use flexdrum_imaging::image::Image;
use flexdrum_imaging::settings::{ImageCorrection, ImageSetting};
use flexdrum_imaging::tone::{self, End, LEVEL_MAX};
use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use super::tone::{CHANNEL_INK, Region, curve_histogram};
use crate::doc::Step;
use crate::render::Histogram;
use crate::theme::palette;

/// Height of the histogram, and of the strip under it that the handles are in.
const PLOT_H: f32 = 72.0;
const STRIP_H: f32 = 14.0;
/// Width of a handle, and the room at each side of the plot for half of one.
const HANDLE_W: f32 = 12.0;
/// Pointer distance (points) that grabs a handle.
const GRAB: f32 = 12.0;
/// The fewest levels a drag leaves between Shadow and Highlight.
const GAP: i64 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Handle {
    Shadow,
    Middle,
    Highlight,
}

impl Handle {
    const ALL: [Handle; 3] = [Handle::Shadow, Handle::Middle, Handle::Highlight];

    fn id(self) -> &'static str {
        match self {
            Handle::Shadow => "levels-handle-shadow",
            Handle::Middle => "levels-handle-mid",
            Handle::Highlight => "levels-handle-highlight",
        }
    }
}

/// A handle being dragged, on one document and channel.
#[derive(Clone, Copy, Debug)]
struct Drag {
    doc: u64,
    channel: usize,
    handle: Handle,
    /// From the pointer to the handle when it was grabbed, so that a press moves nothing.
    offset: f32,
}

/// What a cached plot was counted from: the picture before its levels, by address, the area and
/// the channel.
type PlotKey = (Arc<Image>, Region, usize);

#[derive(Default)]
pub(super) struct LevelsUi {
    bounds: Rc<Cell<Bounds<Pixels>>>,
    drag: Option<Drag>,
    plot: RefCell<Option<(PlotKey, Rc<Vec<f32>>)>>,
}

/// Where the handles of channel `ch` (0 all, 1..3 R, G, B) are, 0..1 of the scale.
fn places(c: &ImageCorrection, ch: usize) -> [f32; 3] {
    let at = |end| tone::level(c, ch, end) as f32 / LEVEL_MAX as f32;
    let (lo, hi) = (at(End::Shadow), at(End::Highlight));
    let mid = match ch {
        0 => tone::midtone_place(tone::midtone(c)),
        _ => tone::neutral(c)[ch - 1] as f32 / LEVEL_MAX as f32,
    };
    [lo, lo + (hi - lo) * mid, hi]
}

/// How many levels `end` of channel `ch` (0 all) can go down and up before a channel meets its
/// other end or an end of the scale. A drag of all channels stops there: past it, their levels
/// would lose their differences, and dragging back would not bring them again.
fn room(c: &ImageCorrection, ch: usize, end: End) -> (i64, i64) {
    let channels = if ch == 0 { 1..4 } else { ch..ch + 1 };
    channels.fold((LEVEL_MAX, LEVEL_MAX), |(down, up), i| {
        let (lo, hi) = (
            tone::level(c, i, End::Shadow),
            tone::level(c, i, End::Highlight),
        );
        let gap = (hi - lo - GAP).max(0);
        match end {
            End::Shadow => (down.min(lo), up.min(gap)),
            End::Highlight => (down.min(gap), up.min(LEVEL_MAX - hi)),
        }
    })
}

/// Puts `handle` of channel `ch` at `to` (0..1 of the scale). False when nothing changed.
fn move_handle(c: &mut ImageCorrection, ch: usize, handle: Handle, to: f32) -> bool {
    let level = (to * LEVEL_MAX as f32).round() as i64;
    let (lo, hi) = (
        tone::level(c, ch, End::Shadow),
        tone::level(c, ch, End::Highlight),
    );
    match handle {
        Handle::Shadow => {
            let (down, up) = room(c, ch, End::Shadow);
            tone::set_level(c, ch, End::Shadow, level.max(lo - down).min(lo + up))
        }
        Handle::Highlight => {
            let (down, up) = room(c, ch, End::Highlight);
            tone::set_level(c, ch, End::Highlight, level.max(hi - down).min(hi + up))
        }
        Handle::Middle => {
            let lo = lo as f32 / LEVEL_MAX as f32;
            let room = (hi as f32 / LEVEL_MAX as f32 - lo).max(1e-3);
            let mid = ((to - lo) / room).clamp(0.0, 1.0);
            match ch {
                0 => tone::set_midtone(c, tone::midtone_at(mid)),
                _ => {
                    let v = (mid * LEVEL_MAX as f32).round() as i64;
                    tone::set_neutral_channel(c, ch, v.clamp(1, LEVEL_MAX - 1))
                }
            }
        }
    }
}

/// Puts `handle` of channel `ch` where it changes nothing.
fn reset_handle(c: &mut ImageCorrection, ch: usize, handle: Handle) -> bool {
    match (handle, ch) {
        (Handle::Shadow, _) => tone::set_level(c, ch, End::Shadow, 0),
        (Handle::Highlight, _) => tone::set_level(c, ch, End::Highlight, LEVEL_MAX),
        (Handle::Middle, 0) => tone::set_midtone(c, 100),
        (Handle::Middle, _) => tone::set_neutral_channel(c, ch, 128),
    }
}

/// The handle nearest to `at`, both in points from the left of the plot, when one is close. Of two
/// in one place it is the one that can move that way: Shadow left of them, Highlight right.
fn handle_at(handles: [f32; 3], at: f32) -> Option<Handle> {
    let near = |n: usize| (handles[n] - at).abs();
    let best = (0..3).map(near).fold(f32::MAX, f32::min);
    if best > GRAB {
        return None;
    }
    let mut hits = Handle::ALL
        .into_iter()
        .enumerate()
        .filter(|&(n, _)| near(n) <= best + 0.5)
        .map(|(n, h)| (handles[n], h));
    let first = hits.next()?;
    let last = hits.next_back().unwrap_or(first);
    Some(if at > first.0 { last.1 } else { first.1 })
}

impl Workspace {
    /// The histogram for channel `ch` (0 all) of the selected document before its levels: of the
    /// selected crop, else the frame. None until the first one is made.
    fn levels_plot(&self, ch: usize) -> Option<Rc<Vec<f32>>> {
        let i = self.selected?;
        let picture = self.docs[i].levels_input.as_ref()?.output.clone();
        let rect = self.auto_region(i).unwrap_or((0.0, 0.0, 1.0, 1.0));
        if let Some(((of, r, c), v)) = &*self.levels.plot.borrow()
            && Arc::ptr_eq(of, &picture)
            && (*r, *c) == (rect, ch)
        {
            return Some(v.clone());
        }
        let hist = Histogram::of_region(&picture, false, rect);
        let straight = curves::point_curve(&[]);
        let v = Rc::new(curve_histogram(&hist, ch, &straight));
        *self.levels.plot.borrow_mut() = Some(((picture, rect, ch), v.clone()));
        Some(v)
    }

    /// The channel that Levels shows for `s`: a gray picture has only all of them.
    pub(super) fn levels_shown(&self, s: &ImageSetting) -> usize {
        if develop::is_gray(s) {
            0
        } else {
            self.tone.levels_channel
        }
    }

    /// A window position across the plot, 0..1 of the scale (outside it past the edges).
    fn levels_place(&self, p: Point<Pixels>) -> f32 {
        let b = self.levels.bounds.get();
        f32::from(p.x - b.origin.x) / f32::from(b.size.width).max(1.0)
    }

    fn levels_down(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        self.end_nudge(cx);
        cx.stop_propagation();
        let Some(i) = self.selected else { return };
        let setting = self.docs[i].setting();
        let ch = self.levels_shown(&setting);
        let Some(at) = develop::levels(&setting).map(|c| places(&c, ch)) else {
            return;
        };
        let width = f32::from(self.levels.bounds.get().size.width);
        let to = self.levels_place(ev.position);
        let Some(handle) = handle_at(at.map(|x| x * width), to * width) else {
            return;
        };
        self.docs[i].end_step();
        if ev.click_count >= 2 {
            self.levels.drag = None;
            self.edit_levels(Step::New, cx, |c| reset_handle(c, ch, handle));
            return;
        }
        self.levels.drag = Some(Drag {
            doc: self.docs[i].id,
            channel: ch,
            handle,
            offset: at[handle as usize] - to,
        });
        cx.notify();
    }

    fn levels_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(d) = self.levels.drag else { return };
        let Some(i) = self.selected else { return };
        // The picture or the channel changed in mid-drag, or the button went up elsewhere.
        if ev.pressed_button != Some(MouseButton::Left)
            || self.docs[i].id != d.doc
            || self.levels_shown(&self.docs[i].setting()) != d.channel
        {
            return self.levels_up(cx);
        }
        let to = self.levels_place(ev.position) + d.offset;
        self.edit_levels(Step::Continue, cx, |c| {
            move_handle(c, d.channel, d.handle, to)
        });
    }

    fn levels_up(&mut self, cx: &mut Context<Self>) {
        if self.levels.drag.take().is_some() {
            self.end_gesture(cx);
            cx.notify();
        }
    }

    /// Edits the levels of the selected document, FlexColor's or Print's.
    pub(super) fn edit_levels(
        &mut self,
        step: Step,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut ImageCorrection) -> bool,
    ) {
        if self.edit_selected(step, cx, |s| develop::edit_levels(s, f)) {
            self.pending_slider_sync = true;
        }
    }

    /// The histogram and its handles, for the channel that Levels shows.
    pub(super) fn levels_editor(&self, setting: &ImageSetting, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let ch = self.levels_shown(setting);
        let at = develop::levels(setting).map_or([0.0, 0.5, 1.0], |c| places(&c, ch));
        let plot = self.levels_plot(ch);
        let ink: Hsla = match ch {
            0 => p.muted,
            _ => rgba(CHANNEL_INK[ch - 1]).into(),
        };
        let (line, cover) = (p.muted.opacity(0.6), p.panel.opacity(0.6));
        let bounds = self.levels.bounds.clone();
        let dragging = self.levels.drag.is_some().then(|| cx.entity().downgrade());
        let bars = canvas(
            move |b, _, _| bounds.set(b),
            move |b, _, window, _| {
                if let Some(this) = dragging.clone() {
                    // A drag goes on outside the editor, and one whose mouse-up went elsewhere
                    // ends at the next press.
                    let pressed = this.clone();
                    window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture {
                            let _ = pressed.update(cx, |w, cx| w.levels_up(cx));
                        }
                    });
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture {
                            let _ = this.update(cx, |w, cx| w.levels_move(ev, cx));
                        }
                    });
                }
                let (w, h) = (b.size.width, b.size.height);
                let area = |x: f32, y: f32, across: f32, up: f32| {
                    Bounds::new(
                        point(b.origin.x + w * x, b.origin.y + h * y),
                        size(w * across, h * up),
                    )
                };
                if let Some(bins) = &plot {
                    let bw = 1.0 / bins.len() as f32;
                    for (n, &v) in bins.iter().enumerate().filter(|(_, v)| **v > 0.0) {
                        let bar = area(n as f32 * bw, 1.0 - v, bw, v);
                        window.paint_quad(fill(bar, ink.opacity(0.7)));
                    }
                }
                // What the levels cut off is dim.
                window.paint_quad(fill(area(0.0, 0.0, at[0], 1.0), cover));
                window.paint_quad(fill(area(at[2], 0.0, 1.0 - at[2], 1.0), cover));
                for x in at {
                    let hair = Bounds::new(
                        point(b.origin.x + w * x - px(0.5), b.origin.y),
                        size(px(1.0), h),
                    );
                    window.paint_quad(fill(hair, line));
                }
            },
        )
        .size_full();
        let mut strip = div().relative().w_full().h(px(STRIP_H));
        let fills = [black(), hsla(0.0, 0.0, 0.5, 1.0), white()];
        for (handle, fill) in Handle::ALL.into_iter().zip(fills) {
            let on = self.levels.drag.is_some_and(|d| d.handle == handle);
            let edge = if on { p.accent } else { p.muted };
            strip = strip.child(tid(
                handle.id(),
                div()
                    .absolute()
                    .top_0()
                    .left(relative(at[handle as usize]))
                    .ml(px(-HANDLE_W / 2.0))
                    .w(px(HANDLE_W))
                    .h(px(STRIP_H))
                    .child(triangle(fill, edge)),
            ));
        }
        div().pt_1().pb_1().child(tid(
            "levels-editor",
            div()
                .id("levels-editor")
                .v_flex()
                .px(px(HANDLE_W / 2.0))
                .cursor_ew_resize()
                .child(
                    div()
                        .w_full()
                        .h(px(PLOT_H))
                        .bg(p.panel)
                        .border_b_1()
                        .border_color(p.border)
                        .child(bars),
                )
                .child(strip)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| this.levels_down(ev, cx)),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseUpEvent, _, cx| this.levels_up(cx)),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseUpEvent, _, cx| this.levels_up(cx)),
                ),
        ))
    }
}

/// A handle: a triangle that points up at its level.
fn triangle(fill: Hsla, edge: Hsla) -> Canvas<()> {
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let (x, y, w) = (b.origin.x, b.origin.y + px(2.0), b.size.width);
            let corners = [
                point(x + w / 2.0, y),
                point(x + w - px(1.0), y + px(10.0)),
                point(x + px(1.0), y + px(10.0)),
            ];
            for (mut path, color) in [
                (PathBuilder::fill(), fill),
                (PathBuilder::stroke(px(1.0)), edge),
            ] {
                path.move_to(corners[0]);
                path.line_to(corners[1]);
                path.line_to(corners[2]);
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::{
        End, Handle, ImageCorrection, LEVEL_MAX, handle_at, move_handle, places, reset_handle, tone,
    };

    #[test]
    fn a_handle_goes_where_it_is_put_and_keeps_the_order() {
        for ch in 0..4 {
            let mut c = ImageCorrection::positive();
            for (h, to) in [
                (Handle::Shadow, 0.2),
                (Handle::Highlight, 0.8),
                (Handle::Middle, 0.4),
            ] {
                assert!(move_handle(&mut c, ch, h, to), "{ch} {h:?}");
                let got = places(&c, ch)[h as usize];
                assert!((got - to).abs() < 0.005, "{ch} {h:?}: {got}");
            }
            // Past the other end, Shadow stops next to it and does not push it.
            move_handle(&mut c, ch, Handle::Shadow, 1.5);
            let p = places(&c, ch);
            assert!(p[0] < p[2] && (p[2] - 0.8).abs() < 0.005, "{ch}: {p:?}");
            for h in Handle::ALL {
                reset_handle(&mut c, ch, h);
            }
            let p = places(&c, ch);
            assert!(p[0] == 0.0 && p[2] == 1.0 && (p[1] - 0.5).abs() < 0.005);
        }
    }

    #[test]
    fn a_drag_of_all_channels_keeps_their_differences() {
        let mut c = ImageCorrection::positive();
        let ends = [(10, 250), (20, 200), (30, 150)];
        for (ch, (lo, hi)) in (1..).zip(ends) {
            tone::set_level(&mut c, ch, End::Shadow, lo);
            tone::set_level(&mut c, ch, End::Highlight, hi);
        }
        let at = |c: &ImageCorrection| {
            [1, 2, 3].map(|ch| {
                (
                    tone::level(c, ch, End::Shadow),
                    tone::level(c, ch, End::Highlight),
                )
            })
        };
        let start = at(&c);
        for (h, back) in [(Handle::Shadow, 10), (Handle::Highlight, 250)] {
            for to in [1.0, 0.0, back as f32 / LEVEL_MAX as f32] {
                move_handle(&mut c, 0, h, to);
            }
            assert_eq!(at(&c), start, "{h:?}");
        }
    }

    #[test]
    fn a_press_grabs_the_nearest_handle() {
        let at = [20.0, 100.0, 220.0];
        assert_eq!(handle_at(at, 26.0), Some(Handle::Shadow));
        assert_eq!(handle_at(at, 95.0), Some(Handle::Middle));
        assert_eq!(handle_at(at, 150.0), None);
        // All in one place: the side of the press says which.
        assert_eq!(handle_at([50.0; 3], 47.0), Some(Handle::Shadow));
        assert_eq!(handle_at([50.0; 3], 53.0), Some(Handle::Highlight));
    }
}
