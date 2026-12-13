//! The Scan button's spinner, a view of its own: it turns with the batch's progress, a small
//! step each time the progress moves, instead of animating every frame, so a long batch draws
//! frames for it only when progress arrives (which redraws the readouts anyway). The spinner
//! the button draws for itself would animate freely and notify the workspace every frame. It
//! holds still with reduced motion on.

use gpui_kit::component::progress::ProgressCircle;
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable};
use gpui_kit::*;

/// Steps the spinner takes over a whole batch.
const BATCH_STEPS: f32 = 1000.;
/// Steps in a turn. The loader icon has 8 alike spokes, so it looks the same every eighth
/// turn: [`spinner_step`] counts within one eighth.
const TURN_STEPS: u32 = 64;
const SPOKE_STEPS: u32 = TURN_STEPS / 8;

/// Where the spinner stands `fraction` (0..1) of the way through the batch, in steps of
/// 1/[`TURN_STEPS`] turn within one spoke's eighth: it moves only when the progress does.
fn spinner_step(fraction: f32) -> u32 {
    (fraction.clamp(0., 1.) * BATCH_STEPS) as u32 % SPOKE_STEPS
}

/// The spinner of the loading Scan button: give the button [`ScanSpinner::slot`] as its icon
/// and keep it current with [`ScanSpinner::set`].
#[derive(Default)]
pub struct ScanSpinner {
    /// What the spinner is drawn from: the primary button's text color, reduced motion and the
    /// step it stands at.
    look: Option<(Hsla, bool, u32)>,
}

impl ScanSpinner {
    /// Takes the theme's current look and the batch's progress (0..1), drawing this view again
    /// only when either changed what it shows.
    pub fn set(&mut self, fraction: f32, cx: &mut Context<Self>) {
        let still = cx.reduce_motion();
        let step = if still { 0 } else { spinner_step(fraction) };
        let look = Some((cx.theme().button_primary_foreground, still, step));
        if self.look != look {
            self.look = look;
            cx.notify();
        }
    }

    /// The loading button's icon: an invisible ring the button takes in place of its own
    /// spinner (same size and place), holding `view`.
    pub fn slot(view: Entity<Self>) -> ProgressCircle {
        ProgressCircle::new("scan-spinner")
            .color(transparent_black())
            .child(view.cached(StyleRefinement::default().size_full()))
    }
}

impl Render for ScanSpinner {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (color, step) = match self.look {
            Some((color, _, step)) => (Some(color), step),
            None => (None, 0),
        };
        let mut icon = Icon::new(IconName::Loader)
            .with_size(component::Size::Medium)
            .transform(Transformation::rotate(percentage(
                step as f32 / TURN_STEPS as f32,
            )));
        if let Some(color) = color {
            icon = icon.text_color(color);
        }
        div().child(icon)
    }
}

/// A spinner that turns every frame, as a view of its own: an animation asks to draw the view it
/// is in again each frame, so a spinner put straight into a big view (the workspace, whose sheets
/// draw in it) draws all of that view and every region observing it, each frame. Put it as a
/// cached view: then each frame draws only this.
pub struct BusySpinner {
    color: Hsla,
}

impl BusySpinner {
    pub fn new(color: Hsla) -> Self {
        Self { color }
    }

    /// Changes the color, drawing this view again only when it changed.
    pub fn set_color(&mut self, color: Hsla, cx: &mut Context<Self>) {
        if self.color != color {
            self.color = color;
            cx.notify();
        }
    }

    /// The spinner's place: a small icon's size.
    pub fn layout() -> StyleRefinement {
        StyleRefinement::default().flex_shrink_0()
    }
}

impl Render for BusySpinner {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().flex_shrink_0().child(
            gpui_kit::component::spinner::Spinner::new()
                .icon(crate::theme::icon(crate::icons::IconName::LoaderCircle))
                .small()
                .color(self.color),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{BATCH_STEPS, SPOKE_STEPS, spinner_step};

    #[test]
    fn the_spinner_steps_with_progress_and_wraps_at_a_spoke() {
        assert_eq!(spinner_step(0.), 0);
        // Progress too small to move it leaves it where it was (no redraw).
        assert_eq!(spinner_step(0.5 / BATCH_STEPS), 0);
        assert_eq!(spinner_step(1.5 / BATCH_STEPS), 1);
        assert_eq!(spinner_step((SPOKE_STEPS as f32 + 0.5) / BATCH_STEPS), 0);
        for f in [0.13, 0.5, 0.999, 1.0, 2.0, -1.0] {
            assert!(spinner_step(f) < SPOKE_STEPS);
        }
    }
}
