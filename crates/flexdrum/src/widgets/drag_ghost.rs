//! What shows under the pointer while something is dragged to a new place.

use gpui_kit::*;

use super::popover_surface;
use crate::theme::{TextRole, TextRoleExt, palette};

/// The name of the dragged thing.
pub struct DragGhost(pub String);

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        popover_surface(cx)
            .px_3()
            .py_1()
            .text_role(TextRole::Caption, cx)
            .text_color(p.fg)
            .child(self.0.clone())
    }
}
