//! The Library grid's cell size (issue 756): four steps, changed with the minus and plus
//! buttons above the grid or the zoom keys, and kept in Settings.

use gpui_kit::component::{Disableable, Sizable, StyledExt};
use gpui_kit::*;

use super::super::testid::tid;
use super::super::{Workspace, shortcuts};
use crate::icons::IconName;
use crate::t;
use crate::widgets::tool_button;

/// The cell widths, points: small to check a roll at a glance, large to judge frames. The
/// largest matches the stored thumbnail (`flexdrum_library::THUMB_SIDE`, 256 px), so no step
/// stretches it further than the default already does on a 2x display.
pub(crate) const SIZES: [f32; 4] = [120.0, 168.0, 216.0, 256.0];

/// The step the grid starts at: the size it always had.
pub(crate) fn default() -> usize {
    1
}

/// The cell width and the picture height (the picture keeps the shape it always had) at
/// `step`; a step past the end counts as the last.
pub(crate) fn size(step: usize) -> (f32, f32) {
    let w = SIZES[step.min(SIZES.len() - 1)];
    (w, (w * 110.0 / 168.0).round())
}

/// `step` moved by `delta`, kept inside the steps.
pub(crate) fn stepped(step: usize, delta: i32) -> usize {
    (step as i32 + delta).clamp(0, SIZES.len() as i32 - 1) as usize
}

impl Workspace {
    /// Makes the grid's cells a step larger (`delta` 1) or smaller (-1).
    pub(in crate::workspace) fn step_library_cell(&mut self, delta: i32, cx: &mut Context<Self>) {
        let next = stepped(self.settings.library_cell, delta);
        if next != self.settings.library_cell {
            self.settings.library_cell = next;
            // The rows change: stay at the current scan, or at the first in view.
            let ui = &self.library;
            let at = ui.selected.and_then(|s| ui.cell_of(s));
            ui.grid.reveal_next(at.unwrap_or(ui.grid.drawn().start));
            self.save_settings(cx);
        }
    }

    /// Minus and plus above the grid.
    pub(super) fn cell_size_buttons(&self, cx: &mut Context<Self>) -> Div {
        let step = self.settings.library_cell.min(SIZES.len() - 1);
        div()
            .h_flex()
            .gap_0p5()
            .child(tid(
                "lib-cells-smaller",
                tool_button(
                    "lib-cells-smaller",
                    IconName::Minus,
                    shortcuts::with_hint(&t!("library-cells-smaller"), "ZoomOut", cx),
                )
                .xsmall()
                .disabled(step == 0)
                .on_click(cx.listener(|this, _, _, cx| this.step_library_cell(-1, cx))),
            ))
            .child(tid(
                "lib-cells-larger",
                tool_button(
                    "lib-cells-larger",
                    IconName::Plus,
                    shortcuts::with_hint(&t!("library-cells-larger"), "ZoomIn", cx),
                )
                .xsmall()
                .disabled(step == SIZES.len() - 1)
                .on_click(cx.listener(|this, _, _, cx| this.step_library_cell(1, cx))),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::{SIZES, default, size, stepped};

    #[test]
    fn the_default_is_the_old_size_and_steps_stay_inside() {
        assert_eq!(size(default()), (168.0, 110.0));
        assert_eq!(stepped(0, -1), 0);
        assert_eq!(stepped(SIZES.len() - 1, 1), SIZES.len() - 1);
        assert_eq!(stepped(1, 1), 2);
        assert_eq!(size(99).0, SIZES[SIZES.len() - 1]);
    }
}
