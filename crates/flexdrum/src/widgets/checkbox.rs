//! Checkboxes, and switches for settings that turn a feature on or off. A switch is drawn as a
//! checkbox for now; it has its own entry point so it can get its own look.

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::*;

/// A checkbox; add the label, state and handler.
pub fn checkbox(id: impl Into<ElementId>) -> Checkbox {
    Checkbox::new(id)
}

/// An on/off switch for a feature or a setting.
pub fn switch(id: impl Into<ElementId>) -> Checkbox {
    checkbox(id)
}
