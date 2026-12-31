//! The Color balance tool: a pad and sliders for the white balance of the Print and Flat engines,
//! the saturation of every engine, and the neutral picker and presets.

use flexdrum_imaging::develop;
use flexdrum_imaging::knobs::{KnobId, knob};
use flexdrum_imaging::white_balance::TempTint;
use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::menus::{
    NudgeDown, NudgeDownBig, NudgeLeft, NudgeLeftBig, NudgeRight, NudgeRightBig, NudgeUp,
    NudgeUpBig,
};
use super::testid::tid;
use super::{Workspace, tone};
use crate::doc::Step;
use crate::icons::IconName;
use crate::t;
use crate::theme::palette;
use crate::widgets::{PadEvent, color_pad};

/// The sliders under the pad, in the order they show: every knob of `Section::Balance`.
const ROWS: [KnobId; 7] = [
    KnobId::Temperature,
    KnobId::Tint,
    KnobId::Red,
    KnobId::Green,
    KnobId::Blue,
    KnobId::PrintSaturation,
    KnobId::Saturation,
];

/// The pad's state.
pub(super) struct BalanceUi {
    /// The arrow keys move the pad's point while it has the focus.
    focus: FocusHandle,
    /// The document that the drag under way began on.
    dragging: Option<u64>,
}

impl BalanceUi {
    pub fn new(cx: &mut App) -> BalanceUi {
        BalanceUi {
            focus: cx.focus_handle().tab_stop(true),
            dragging: None,
        }
    }
}

/// Where a balance is on the pad: the same place across as on the Temperature slider.
fn to_pad(wb: TempTint) -> (f32, f32) {
    let part = |id, v: f32| {
        let k = knob(id);
        ((v - k.min) / (k.max - k.min)).clamp(0., 1.)
    };
    (
        part(KnobId::Temperature, wb.kelvin),
        part(KnobId::Tint, wb.tint),
    )
}

/// The balance at a place on the pad, on the steps of the two sliders.
fn from_pad((x, y): (f32, f32)) -> TempTint {
    let at = |id, f: f32| {
        let k = knob(id);
        k.fit(k.min + f * (k.max - k.min))
    };
    TempTint {
        kelvin: at(KnobId::Temperature, x),
        tint: at(KnobId::Tint, y),
    }
}

/// `wb` moved by whole slider steps, as the arrow keys do.
fn stepped(wb: TempTint, right: f32, up: f32) -> TempTint {
    let at = |id, v: f32, n: f32| {
        let k = knob(id);
        if n == 0. { v } else { k.fit(v + n * k.step) }
    };
    TempTint {
        kelvin: at(KnobId::Temperature, wb.kelvin, right),
        tint: at(KnobId::Tint, wb.tint, up),
    }
}

impl Workspace {
    /// The selected picture's temperature and tint, when it has them.
    fn selected_balance(&self) -> Option<TempTint> {
        develop::temp_tint(&self.docs[self.selected?].setting())
    }

    fn set_balance(&mut self, wb: TempTint, step: Step, cx: &mut Context<Self>) {
        if self.edit_selected(step, cx, |s| develop::set_temp_tint(s, wb)) {
            self.pending_slider_sync = true;
        }
    }

    fn on_balance_pad(&mut self, ev: PadEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            PadEvent::Press { at, clicks } => {
                let Some(i) = self.selected else { return };
                window.focus(&self.balance.focus, cx);
                self.end_nudge(cx);
                self.docs[i].end_step();
                // The pad follows the pointer from the next draw.
                cx.notify();
                if clicks < 2 {
                    self.note_press();
                    self.balance.dragging = Some(self.docs[i].id);
                    return self.set_balance(from_pad(at), Step::Continue, cx);
                }
                // The first click moved the point: the double-click is one step from before it.
                self.take_back_press(cx);
                self.set_balance(TempTint::NEUTRAL, Step::New, cx);
            }
            PadEvent::Drag(at) => {
                let shown = self.selected.map(|i| self.docs[i].id);
                if shown == self.balance.dragging {
                    self.set_balance(from_pad(at), Step::Continue, cx);
                } else if let Some(doc) = self.balance.dragging.take() {
                    // Another picture shows since the press: its balance stays.
                    self.end_step_of(doc, cx);
                    cx.notify();
                }
            }
            PadEvent::Release => {
                if self.balance.dragging.take().is_some() {
                    self.end_gesture(cx);
                    cx.notify();
                }
            }
        }
    }

    /// The arrow keys on the pad: one slider step, or ten with Shift.
    fn nudge_balance(&mut self, right: f32, up: f32, cx: &mut Context<Self>) {
        let (Some(i), Some(wb)) = (self.selected, self.selected_balance()) else {
            return;
        };
        self.set_balance(stepped(wb, right, up), Step::Continue, cx);
        self.end_nudge_after_pause(self.docs[i].id, cx);
    }

    /// The pad, for a picture with a temperature and a tint.
    fn balance_pad(&self, wb: TempTint, cx: &mut Context<Self>) -> impl IntoElement {
        let ink = |n: usize| -> Hsla { rgba(tone::CHANNEL_INK[n]).into() };
        let warm = rgba(super::inspector::WARM_INK).into();
        let ws = cx.weak_entity();
        let pad = color_pad(
            "balance-pad",
            to_pad(wb),
            to_pad(TempTint::NEUTRAL),
            [ink(2), warm, ink(1), ink(4)],
            self.balance.dragging.is_some(),
            move |ev, window, cx| {
                // The workspace is gone only when its window is.
                let _ = ws.update(cx, |this, cx| this.on_balance_pad(ev, window, cx));
            },
            cx,
        )
        // A click leaves the focus on the pad: Enter still accepts a crop there, as on a slider.
        .key_context("Slider")
        .role(Role::Slider)
        .aria_label(t!("balance-pad"))
        .aria_value(format!(
            "{}, {}",
            knob(KnobId::Temperature).format.show(wb.kelvin),
            knob(KnobId::Tint).format.show(wb.tint)
        ))
        .aria_description(t!("balance-pad", "tooltip"));
        let focused = palette(cx).fg;
        macro_rules! arrows {
            ($pad:expr, $($action:ty => ($right:expr, $up:expr)),+ $(,)?) => {
                $pad$(.on_action(cx.listener(|this, _: &$action, _, cx| {
                    this.nudge_balance($right, $up, cx)
                })))+
            };
        }
        let pad = arrows!(
            pad.track_focus(&self.balance.focus)
                .focus_visible(move |s| s.border_color(focused)),
            NudgeLeft => (-1., 0.),
            NudgeRight => (1., 0.),
            NudgeUp => (0., 1.),
            NudgeDown => (0., -1.),
            NudgeLeftBig => (-10., 0.),
            NudgeRightBig => (10., 0.),
            NudgeUpBig => (0., 10.),
            NudgeDownBig => (0., -10.),
        );
        div().pt_1().pb_2().child(tid("balance-pad", pad))
    }

    /// The white balance and the saturation. A gray picture has neither.
    pub(super) fn balance_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(i) = self.selected else {
            return panel;
        };
        let setting = self.docs[i].setting();
        if develop::is_gray(&setting) {
            return panel;
        }
        let (head, open) = self.header_with_help(
            "Balance",
            IconName::Blend,
            Some(t!("balance-help").into()),
            None,
            cx,
        );
        panel = panel.child(head);
        if !open {
            return panel;
        }
        let wb = develop::temp_tint(&setting);
        if let Some(wb) = wb {
            panel = panel.child(self.balance_pad(wb, cx));
        }
        for id in ROWS {
            panel = panel.children(self.knob_row(id, &setting, cx));
        }
        panel
            .child(div().h_flex().pt_1().child(self.wb_pick_button(cx)))
            .child(self.neutral_presets_row(wb.is_none(), cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{KnobId, ROWS, TempTint, from_pad, knob, stepped, to_pad};
    use flexdrum_imaging::knobs::{KNOBS, Section};

    #[test]
    fn every_balance_knob_has_a_row() {
        for k in KNOBS {
            assert_eq!(
                k.section == Section::Balance,
                ROWS.contains(&k.id),
                "{:?}",
                k.id
            );
        }
    }

    #[test]
    fn the_pad_and_the_sliders_agree() {
        let wb = TempTint {
            kelvin: 3200.,
            tint: -20.,
        };
        let back = from_pad(to_pad(wb));
        assert!((back.kelvin - 3200.).abs() < 1. && (back.tint + 20.).abs() < 0.01);
        let low = from_pad((0., 0.));
        assert_eq!(low.kelvin, knob(KnobId::Temperature).min);
        assert_eq!(low.tint, knob(KnobId::Tint).min);
    }

    #[test]
    fn arrow_steps_stop_at_the_edge() {
        let top = from_pad((1., 1.));
        assert_eq!(stepped(top, 1., 10.), top);
        let n = stepped(TempTint::NEUTRAL, 1., 0.);
        assert_eq!((n.kelvin, n.tint), (5550., 0.));
    }
}
