//! The flat switch for settings that turn a feature on or off: a small pill track, off in the
//! text color at 20%, on in the neutral control fill, with a white knob that slides across.
//!
//! It is the component library's small switch (28 x 16 track, 12 px knob, 2 px inset), which
//! keeps keyboard focus, Space to toggle and the accessible name.

use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Sizable, ThemeColor};
use gpui_kit::*;

use crate::theme::{Palette, palette};

/// An on/off switch for a feature or a setting; add the label, state and handler.
pub fn switch(id: impl Into<ElementId>, cx: &App) -> Switch {
    Switch::new(id).small().color(palette(cx).control)
}

/// The switch's off track and knob in the component theme.
pub fn switch_colors(k: &mut ThemeColor, p: &Palette) {
    k.switch = p.fg.opacity(0.2);
    k.switch_thumb = white();
}
