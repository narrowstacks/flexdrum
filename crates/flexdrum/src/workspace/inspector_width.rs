//! The inspector's width: a drag of its left edge sets it, and a small window lowers it for the
//! picture's sake without a change to the saved width. Everything that needs the width reads it
//! from [`Workspace::controls_w`] and what builds on it.

use gpui_kit::*;

use super::help_panel::help_id;
use super::menus::{NudgeLeft, NudgeLeftBig, NudgeRight, NudgeRightBig};
use super::panels::{GAP, RIGHT_W};
use super::testid::tid;
use super::{Mode, Workspace};
use crate::t;
use crate::widgets::{EdgeEvent, RAIL_W, resize_edge};

/// How narrow and how wide the controls can get.
const RANGE: (f32, f32) = (280., 440.);
/// The picture keeps this much, when the window has room for it beside the narrowest inspector.
const VIEWER_MIN: f32 = 600.;
/// What an arrow key, and one with Shift, adds.
const STEP: f32 = 10.;
const BIG_STEP: f32 = 50.;

/// The pointer must move this far before a press on the edge moves it.
const START: f32 = 3.;

/// A press on the edge: where it was, and the widths then.
#[derive(Clone, Copy)]
struct EdgeDrag {
    from: f32,
    shown: f32,
    saved: f32,
}

impl EdgeDrag {
    /// The width to save with the pointer at `x`. Back at the start, that is the width from before.
    fn width(self, x: f32, room: f32) -> f32 {
        let by = self.from - x;
        let by = if by.abs() < START { 0. } else { by };
        resized(self.saved, self.shown + by, room)
    }
}

pub(super) struct InspectorWidth {
    /// The controls' width in the frame drawn now, without the rail.
    shown: Pixels,
    /// The room that width was made for: the viewer and the controls together.
    room: f32,
    drag: Option<EdgeDrag>,
    focus: FocusHandle,
}

impl InspectorWidth {
    pub fn new(cx: &mut Context<Workspace>) -> Self {
        InspectorWidth {
            shown: RIGHT_W,
            room: f32::INFINITY,
            drag: None,
            focus: cx.focus_handle().tab_stop(true),
        }
    }
}

/// The width that the controls get of `room`, which they share with the viewer.
fn fitted(wanted: f32, room: f32) -> f32 {
    let (min, max) = RANGE;
    wanted.min(room - VIEWER_MIN).clamp(min, max).round()
}

/// The width to save when a person asks for `wanted`. `saved` stays when nothing would move, so a
/// small window does not take away the width of a large one.
fn resized(saved: f32, wanted: f32, room: f32) -> f32 {
    let to = fitted(wanted, room);
    if to == fitted(saved, room) { saved } else { to }
}

/// The part of the window's width that the viewer and the controls share. `help` is the docked
/// help's width.
fn room(window: f32, mode: Mode, help: Option<Pixels>) -> f32 {
    let taken = GAP * 3. + rail_w(mode) + help.map_or(px(0.), |w| w + GAP);
    window - f32::from(taken)
}

/// Edit has the rail of tools beside the controls.
fn rail_w(mode: Mode) -> Pixels {
    match mode {
        Mode::Edit => RAIL_W,
        _ => px(0.),
    }
}

impl Workspace {
    /// Sets the width for the frame drawn now, before the regions draw.
    pub(super) fn fit_inspector(&mut self, window: &Window) {
        let showing =
            self.settings.show_right && self.mode().shows_viewer() && self.editor.is_none();
        if !showing {
            // An edge that went away under the pointer hears no release.
            self.inspector_width.drag = None;
        }
        let help = self.help_docked().then_some(super::help_panel::HELP_W);
        let room = room(window.viewport_size().width.into(), self.mode(), help);
        self.inspector_width.room = room;
        self.inspector_width.shown = px(fitted(self.settings.inspector_width, room));
    }

    /// The width of the inspector's controls.
    pub(super) fn controls_w(&self) -> Pixels {
        self.inspector_width.shown
    }

    /// The inspector's whole width, with the rail.
    pub(super) fn inspector_w(&self) -> Pixels {
        self.controls_w() + rail_w(self.mode())
    }

    /// From the window's right edge to the inspector's left edge, the window margin included.
    pub(super) fn inspector_reach(&self) -> Pixels {
        GAP * 2. + self.inspector_w()
    }

    /// The edge moves now: work that follows the viewer's size waits for its release.
    pub(super) fn resizing_inspector(&self) -> bool {
        self.inspector_width.drag.is_some()
    }

    fn set_inspector_width(&mut self, to: f32, cx: &mut Context<Self>) {
        if to != self.settings.inspector_width {
            self.settings.inspector_width = to;
            cx.notify();
        }
    }

    fn step_inspector_width(&mut self, by: f32, cx: &mut Context<Self>) {
        let wanted = f32::from(self.controls_w()) + by;
        let saved = self.settings.inspector_width;
        self.set_inspector_width(resized(saved, wanted, self.inspector_width.room), cx);
        self.save_settings(cx);
    }

    fn on_inspector_edge(&mut self, ev: EdgeEvent, cx: &mut Context<Self>) {
        match ev {
            EdgeEvent::Press(x) => {
                self.inspector_width.drag = Some(EdgeDrag {
                    from: x,
                    shown: self.controls_w().into(),
                    saved: self.settings.inspector_width,
                });
                cx.notify();
            }
            EdgeEvent::Drag(x) => {
                if let Some(d) = self.inspector_width.drag {
                    self.set_inspector_width(d.width(x, self.inspector_width.room), cx);
                }
            }
            EdgeEvent::Release => {
                self.inspector_width.drag = None;
                self.save_settings(cx);
                cx.notify();
            }
            EdgeEvent::Reset => {
                self.inspector_width.drag = None;
                self.settings.inspector_width = RIGHT_W.into();
                self.save_settings(cx);
                cx.notify();
            }
        }
    }

    /// A line for the UI test harness's `state`.
    pub(super) fn inspector_width_state(&self) -> String {
        let shown = f32::from(self.controls_w());
        format!(
            "inspector width: {shown} saved={}\n",
            self.settings.inspector_width
        )
    }

    /// The edge, in the gap at the left of the inspector.
    pub(super) fn inspector_edge(&self, cx: &mut Context<Self>) -> Div {
        let ws = cx.weak_entity();
        let edge = resize_edge(
            "inspector-edge",
            t!("inspector-edge"),
            t!("inspector-edge", "tooltip"),
            (self.controls_w().into(), RANGE),
            self.resizing_inspector(),
            move |ev, _, cx| {
                // The workspace is gone only when its window is.
                let _ = ws.update(cx, |this, cx| this.on_inspector_edge(ev, cx));
            },
            cx,
        )
        .key_context("Slider")
        .track_focus(&self.inspector_width.focus)
        .on_action(cx.listener(|this, _: &NudgeLeft, _, cx| this.step_inspector_width(STEP, cx)))
        .on_action(cx.listener(|this, _: &NudgeRight, _, cx| this.step_inspector_width(-STEP, cx)))
        .on_action(
            cx.listener(|this, _: &NudgeLeftBig, _, cx| this.step_inspector_width(BIG_STEP, cx)),
        )
        .on_action(
            cx.listener(|this, _: &NudgeRightBig, _, cx| this.step_inspector_width(-BIG_STEP, cx)),
        );
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(-GAP)
            .w(GAP)
            .child(tid("inspector-edge", help_id("inspector-edge", edge)))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::px;

    use super::{EdgeDrag, Mode, RANGE, VIEWER_MIN, fitted, resized, room};

    #[test]
    fn the_width_stays_in_its_limits() {
        assert_eq!(fitted(300., 2000.), 300.);
        assert_eq!(fitted(100., 2000.), RANGE.0);
        assert_eq!(fitted(900., 2000.), RANGE.1);
    }

    #[test]
    fn a_small_window_keeps_the_picture_wide() {
        assert_eq!(fitted(440., VIEWER_MIN + 350.), 350.);
        // No room for both: the inspector stops at its narrowest.
        assert_eq!(fitted(440., 700.), RANGE.0);
    }

    #[test]
    fn a_small_window_does_not_change_the_saved_width() {
        let room = VIEWER_MIN + 350.;
        // A press, and a drag past the limit, change nothing.
        assert_eq!(resized(440., 350., room), 440.);
        assert_eq!(resized(440., 400., room), 440.);
        assert_eq!(resized(440., 320., room), 320.);
    }

    #[test]
    fn a_drag_back_to_its_start_keeps_the_saved_width() {
        let room = VIEWER_MIN + 350.;
        let drag = EdgeDrag {
            from: 900.,
            shown: 350.,
            saved: 440.,
        };
        assert_eq!(drag.width(901., room), 440.);
        assert_eq!(drag.width(930., room), 320.);
        assert_eq!(drag.width(900., room), 440.);
    }

    #[test]
    fn the_rail_and_help_take_their_part() {
        assert_eq!(room(1280., Mode::Scan, None), 1256.);
        assert_eq!(room(1280., Mode::Edit, None), 1196.);
        assert_eq!(room(1280., Mode::Edit, Some(px(300.))), 888.);
    }
}
