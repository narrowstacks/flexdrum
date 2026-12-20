//! The flat switch for settings that turn a feature on or off: a small pill track with a knob
//! that slides across. Off is a dark groove; on is a bright track in the text color with a knob
//! in the panel color, so the two states differ at a glance (issue 744). Both stay neutral, so
//! nothing near the picture takes the accent.
//!
//! It is the component library's small switch (28 x 16 track, 12 px knob, 2 px inset), which
//! keeps keyboard focus, Space to toggle and the accessible name.

use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Sizable, ThemeColor};
use gpui_kit::*;

use crate::theme::{Palette, palette};

/// The off track: the text color over the surface, dim enough to read as off and light enough
/// to show the knob.
const OFF_TRACK: f32 = 0.375;

/// An on/off switch for a feature or a setting; add the label, state and handler.
pub fn switch(id: impl Into<ElementId>, cx: &App) -> Switch {
    Switch::new(id).small().color(on_track(&palette(cx)))
}

/// The on track.
fn on_track(p: &Palette) -> Hsla {
    p.fg
}

/// The switch's off track and knob in the component theme.
pub fn switch_colors(k: &mut ThemeColor, p: &Palette) {
    k.switch = p.fg.opacity(OFF_TRACK);
    k.switch_thumb = p.panel;
}

#[cfg(test)]
mod tests {
    use super::{OFF_TRACK, on_track};
    use crate::theme::effects::contrast;
    use crate::theme::{Accent, Brightness, Look, Palette, Style, TextSize, ViewerSurround};

    /// In every built-in theme, on each surface a switch sits on (panel, app, raised), the on
    /// track stands apart from the off track and the knob from the on track at 3:1 (WCAG's ratio
    /// for the parts of a control), and the knob stays visible on the off track at 2:1. No one
    /// off track gives 3:1 for all three, and on against off is what tells the state.
    #[test]
    fn on_and_off_differ_in_every_theme() {
        for b in Brightness::ALL {
            let look = Look {
                brightness: b,
                follow_system: false,
                user_theme: None,
                accent: Accent::Amber,
                text_size: TextSize::Normal,
                surround: ViewerSurround::default(),
                style: Style::Flat,
            };
            let p = Palette::new(&b.spec(), &look);
            for (name, ground) in [("panel", p.panel), ("app", p.app), ("raised", p.raised)] {
                let off = ground.blend(p.fg.opacity(OFF_TRACK));
                let on = on_track(&p);
                for (what, a, c, min) in [
                    ("on/off", on, off, 3.0),
                    ("knob on", p.panel, on, 3.0),
                    ("knob off", p.panel, off, 2.0),
                ] {
                    let r = contrast(a, c);
                    assert!(r >= min, "{b:?} on {name}: {what} {r:.2}");
                }
            }
        }
    }
}
