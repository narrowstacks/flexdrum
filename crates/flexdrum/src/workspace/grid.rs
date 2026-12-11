//! The grid overlay (FlexColor's Grid): evenly spaced lines over the image to check that
//! horizons and verticals are straight, spaced in the unit chosen in Settings > Viewer.

use gpui_kit::*;

use super::{Doc, Workspace};
use crate::units::{GRID_CHOICES_PX, Units, grid_choices_mm};

/// Closest lines are drawn, in points; wider steps double up until they clear it.
const MIN_GAP: f32 = 10.0;
/// Lines drawn at most per direction.
const MAX_LINES: usize = 200;

impl Workspace {
    /// The grid spacing in cm on the document, and the label of each choice for Settings.
    pub(super) fn grid_spacing_cm(&self, d: &Doc) -> f32 {
        let i = self.settings.grid_spacing.min(3);
        match self.settings.units {
            Units::Pixels => GRID_CHOICES_PX[i] as f32 / (d.doc().dpi.max(1.0) as f32 / 2.54),
            u => grid_choices_mm(u)[i] / 10.0,
        }
    }

    /// The Settings labels of the four spacings in the current unit.
    pub(super) fn grid_labels(&self) -> [String; 4] {
        let u = self.settings.units;
        match u {
            Units::Pixels => GRID_CHOICES_PX
                .map(|v| crate::t!("units-grid-spacing", value = v, unit = u.label())),
            u => grid_choices_mm(u).map(|mm| {
                let v = (u.from_mm(mm, None) * 1000.0).round() / 1000.0;
                crate::t!("units-grid-spacing", value = v, unit = u.label())
            }),
        }
    }

    /// Draws the grid over the image at `(x, y, w, h)`: each line dark with a light one beside
    /// it, so it shows on any picture.
    pub(super) fn grid_layer(
        &self,
        mut v: Stateful<Div>,
        d: &Doc,
        (x, y, w, h): (f32, f32, f32, f32),
    ) -> Stateful<Div> {
        if !self.settings.show_grid || w <= 0.0 || h <= 0.0 {
            return v;
        }
        let (wcm, hcm) = d.view_size_cm();
        let step = self.grid_spacing_cm(d);
        if wcm <= 0.0 || hcm <= 0.0 || step <= 0.0 {
            return v;
        }
        let (dark, light) = (
            gpui_kit::black().opacity(0.45),
            gpui_kit::white().opacity(0.55),
        );
        let mut gap = step / wcm * w;
        let mut every = 1usize;
        while gap < MIN_GAP && every < 1 << 16 {
            gap *= 2.0;
            every *= 2;
        }
        let step_x = step * every as f32 / wcm * w;
        let step_y = step * every as f32 / hcm * h;
        let line = |left: f32, top: f32, lw: f32, lh: f32| {
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(lw))
                .h(px(lh))
        };
        for i in 1..=MAX_LINES {
            let dx = i as f32 * step_x;
            if dx >= w - 0.5 {
                break;
            }
            v = v
                .child(line(x + dx, y, 1.0, h).bg(dark))
                .child(line(x + dx + 1.0, y, 1.0, h).bg(light));
        }
        for i in 1..=MAX_LINES {
            let dy = i as f32 * step_y;
            if dy >= h - 0.5 {
                break;
            }
            v = v
                .child(line(x, y + dy, w, 1.0).bg(dark))
                .child(line(x, y + dy + 1.0, w, 1.0).bg(light));
        }
        v
    }

    /// For the UI tests' state.
    pub(super) fn grid_state(&self) -> String {
        let spacing = self
            .selected
            .map(|i| format!("{:.3}cm", self.grid_spacing_cm(&self.docs[i])))
            .unwrap_or_default();
        format!(
            "grid: on={} spacing={} units={:?}\n",
            self.settings.show_grid, spacing, self.settings.units
        )
    }
}
