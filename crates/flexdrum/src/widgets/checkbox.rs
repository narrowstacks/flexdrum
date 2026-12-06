//! Checkboxes, for options inside a task (zoom lens, net density). On/off settings use
//! [`switch`](super::switch::switch).

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::*;

/// A checkbox; add the label, state and handler.
pub fn checkbox(id: impl Into<ElementId>) -> Checkbox {
    Checkbox::new(id)
}
