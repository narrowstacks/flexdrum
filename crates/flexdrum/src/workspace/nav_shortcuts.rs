//! Keyboard steps through choices the panels offer: the scan resolution, the crop aspect, and
//! the documents in the filmstrip.

use flextight::optics;
use gpui_kit::*;

use super::{Aspect, Workspace};
use crate::batch::Resolution;

/// Above native the lens has to zoom in on a crop, so those resolutions need zoom on.
const DPI_STEPS: [f32; 6] = [1600.0, 2400.0, 3200.0, 4000.0, 6300.0, 8000.0];

impl Workspace {
    /// The frame's native resolution: one take across its width.
    fn native_dpi(&self) -> f32 {
        optics::take_one_dpi(optics::clamp_field_width(self.frame.width_mode1))
    }

    /// The resolutions the Scan section offers, lowest first, with their dpi. The same list
    /// as its buttons: Native, values below native, and values above it with zoom on.
    fn resolution_steps(&self) -> Vec<(f32, Resolution)> {
        let native = self.native_dpi();
        let mut steps = vec![(native, Resolution::Native)];
        for d in DPI_STEPS {
            if d < native - 1.0 || (self.zoom && d > native + 1.0) {
                steps.push((d, Resolution::Dpi(d)));
            }
        }
        steps.sort_by(|a, b| a.0.total_cmp(&b.0));
        steps
    }

    /// Picks the next higher (`up`) or lower offered resolution; stays at the end.
    pub(super) fn step_resolution(&mut self, up: bool, cx: &mut Context<Self>) {
        let current = match self.resolution {
            Resolution::Native => self.native_dpi(),
            Resolution::Dpi(d) => d,
        };
        let steps = self.resolution_steps();
        let next = if up {
            steps.iter().find(|(d, _)| *d > current + 1.0)
        } else {
            steps.iter().rev().find(|(d, _)| *d < current - 1.0)
        };
        if let Some(&(d, r)) = next {
            self.resolution = r;
            self.status = match r {
                Resolution::Native => format!("Resolution: native ({d:.0} dpi)"),
                Resolution::Dpi(_) => format!("Resolution: {d:.0} dpi"),
            };
            cx.notify();
        }
    }

    /// Picks the next crop aspect preset (after the last, Free again) and fits the selected
    /// crop to it.
    pub(super) fn cycle_aspect(&mut self, cx: &mut Context<Self>) {
        let presets = Aspect::PRESETS;
        let i = presets
            .iter()
            .position(|(_, a)| *a == self.aspect)
            .map_or(0, |i| (i + 1) % presets.len());
        let (label, a) = presets[i];
        self.status = format!("Crop aspect: {label}");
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
        if self.docs.is_empty() {
            return;
        }
        let last = self.docs.len() - 1;
        let next = match (self.selected, forward) {
            (None, true) => 0,
            (None, false) => last,
            (Some(i), true) => (i + 1).min(last),
            (Some(i), false) => i.saturating_sub(1),
        };
        if self.selected != Some(next) {
            self.select(Some(next), cx);
            self.sync_sliders(window, cx);
        }
        cx.notify();
    }

    /// Test state: the scan resolution chosen.
    pub(super) fn resolution_state(&self) -> String {
        format!("resolution: {:?}\n", self.resolution)
    }
}
