//! Keyboard steps through choices the panels offer: the scan resolution, the crop aspect, and
//! the documents in the filmstrip.

use gpui_kit::*;

use super::{Aspect, Workspace};
use crate::batch::{self, Resolution};

impl Workspace {
    /// The resolutions the Scan section's control has enabled, lowest first, with their dpi:
    /// the same `batch::resolution_choices` list it is built from.
    fn resolution_steps(&self) -> Vec<(f32, Resolution)> {
        let mut steps: Vec<(f32, Resolution)> =
            batch::resolution_choices(self.native_dpi(), self.zooms(), self.model().max_dpi())
                .into_iter()
                // The dpi steps only: a percent choice repeats or undercuts them.
                .filter(|c| c.enabled && !matches!(c.resolution, Resolution::Percent(_)))
                .map(|c| (c.dpi, c.resolution))
                .collect();
        steps.sort_by(|a, b| a.0.total_cmp(&b.0));
        steps
    }

    /// Picks the next higher (`up`) or lower offered resolution; stays at the end.
    pub(super) fn step_resolution(&mut self, up: bool, cx: &mut Context<Self>) {
        let current = self.resolution.dpi(self.native_dpi());
        let steps = self.resolution_steps();
        let next = if up {
            steps.iter().find(|(d, _)| *d > current + 1.0)
        } else {
            steps.iter().rev().find(|(d, _)| *d < current - 1.0)
        };
        if let Some(&(d, r)) = next {
            // As if picked in the control: this also clears its snap-back note.
            self.set_resolution(r, cx);
            let dpi = crate::i18n::decimal(f64::from(d), 0);
            self.status = match r {
                Resolution::Native => crate::t!("nav-resolution-native", dpi = dpi),
                Resolution::Dpi(_) | Resolution::Percent(_) => {
                    crate::t!("nav-resolution", dpi = dpi)
                }
            };
        }
    }

    /// Picks the next crop aspect preset (after the last, Free again; Frame needs a frame size) and fits the selected
    /// crop to it.
    pub(super) fn cycle_aspect(&mut self, cx: &mut Context<Self>) {
        let presets = Aspect::PRESETS;
        let mut i = presets
            .iter()
            .position(|(_, a)| *a == self.aspect)
            .map_or(0, |i| (i + 1) % presets.len());
        // Frame only on a frame with a nominal size.
        if presets[i].1 == Aspect::Frame && self.frame_aspect().is_none() {
            i = (i + 1) % presets.len();
        }
        let (label, a) = presets[i];
        self.status = crate::t!(
            "nav-aspect",
            aspect = super::inspector::scan::aspect_label(label)
        );
        self.set_aspect(a, cx);
        cx.notify();
    }

    /// Shows the next (`forward`) or previous document in the filmstrip; stays at the ends.
    pub(super) fn step_document(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The documents the filmstrip shows (Scan leaves out opened files).
        let shown: Vec<usize> = (0..self.docs.len()).filter(|&i| self.in_strip(i)).collect();
        let (Some(&first), Some(&last)) = (shown.first(), shown.last()) else {
            return;
        };
        let next = match (self.selected, forward) {
            (None, true) => first,
            (None, false) => last,
            (Some(i), true) => shown.iter().copied().find(|&k| k > i).unwrap_or(last),
            (Some(i), false) => shown
                .iter()
                .rev()
                .copied()
                .find(|&k| k < i)
                .unwrap_or(first),
        };
        if self.selected != Some(next) {
            self.select(Some(next), cx);
            self.sync_sliders(window, cx);
        }
        cx.notify();
    }
}
