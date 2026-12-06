//! Selection and keyboard focus share one neutral look: selected rows and cards get the hover
//! fill and a 1 px ring in the text color at 55%. No accent beside pictures.

use gpui_kit::*;

use super::tone::{selection_fill, selection_ring};
use crate::theme::palette;

/// Selected styling for list rows and cards.
pub trait SelectionExt: Styled + Sized {
    /// A 1 px ring (transparent when not selected, so rows keep their size) and the selection
    /// fill when `selected`.
    fn selected_row(self, selected: bool, cx: &App) -> Self {
        let p = palette(cx);
        let s = self.border_1();
        if selected {
            s.bg(selection_fill(&p)).border_color(selection_ring(&p))
        } else {
            s.border_color(transparent_black())
        }
    }
}

impl<T: Styled> SelectionExt for T {}
