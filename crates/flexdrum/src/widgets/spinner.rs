//! The Scan button's spinner, a view of its own: while a scan runs it turns every frame, and only
//! this view is drawn again for that. The spinner the button draws for itself would notify the
//! workspace every frame and draw all of it again. It holds still with reduced motion on.

use gpui_kit::component::progress::ProgressCircle;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme, Sizable};
use gpui_kit::*;

/// The spinner of the loading Scan button: give the button [`ScanSpinner::slot`] as its icon
/// and keep the view's look current with [`ScanSpinner::set`].
#[derive(Default)]
pub struct ScanSpinner {
    /// What the spinner is drawn from: the primary button's text color and reduced motion.
    look: Option<(Hsla, bool)>,
}

impl ScanSpinner {
    /// Takes the theme's current look, drawing this view again only when it changed.
    pub fn set(&mut self, cx: &mut Context<Self>) {
        let look = Some((cx.theme().button_primary_foreground, cx.reduce_motion()));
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
        let spinner = Spinner::new().with_size(component::Size::Medium);
        match self.look {
            Some((color, _)) => spinner.color(color),
            None => spinner,
        }
    }
}
