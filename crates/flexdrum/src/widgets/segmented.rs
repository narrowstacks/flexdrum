//! Segmented controls: mutually exclusive options drawn as separate chips, the selected one in a
//! ring (resolution,
//! film type, engine, aspect, and the Settings choices).

use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::density::density;
use crate::icons::IconName;
use crate::theme::{Palette, TextRole, TextRoleExt, effects, icon, palette};
use crate::workspace::testid::{Tagged, tid};

/// Corner radius of a chip.
pub const CHIP_RADIUS: Pixels = px(8.);

/// A row of chips with 4 px between them and no track; add `segment`s as children.
pub fn segmented(_cx: &App) -> Div {
    div().h_flex().gap(px(4.))
}

/// The ring of a selected chip: the border color, taken away from what is around the chip until
/// it reads at 3:1. The raised fill alone is too close to the panel to tell what is selected.
fn selected_ring(p: &Palette) -> Hsla {
    let around = [p.panel, p.app, effects::inspector_ground(p)];
    effects::readable_icon(p.border, &around, p.dark)
}

/// One option of a [`segmented`] control: muted text; selected, the main text color on a raised
/// gray in a gray ring; disabled, disabled text. No accent, so that the picture and the values
/// stand out.
/// `disabled` changes only the look: give a disabled option no `on_click`.
pub fn segment(
    id: impl Into<ElementId>,
    label: &str,
    icon_name: Option<IconName>,
    selected: bool,
    disabled: bool,
    cx: &App,
) -> Tagged<Stateful<Div>> {
    let p = palette(cx);
    let id = id.into();
    let mut chip = div()
        .id(id.clone())
        .flex_1()
        .h_flex()
        .justify_center()
        .gap_1()
        .h(px(density(cx).segment))
        .px_1p5()
        .rounded(CHIP_RADIUS)
        .text_role(TextRole::Caption, cx)
        .whitespace_nowrap()
        .border_1();
    if selected && disabled {
        // The choice of a group that is off: a faint ring and no fill, so it does not look on
        // (issue 724).
        chip = chip.border_color(p.border).text_color(p.disabled);
    } else if selected {
        chip = chip
            .border_color(selected_ring(&p))
            .bg(p.raised)
            .text_color(p.fg);
    } else if disabled {
        chip = chip
            .border_color(transparent_black())
            .text_color(p.disabled);
    } else {
        chip = chip
            .border_color(transparent_black())
            .text_color(p.muted)
            .cursor_pointer()
            .hover(|d| d.bg(p.hover).text_color(p.fg));
    }
    tid(
        &id,
        chip.when_some(icon_name, |d, n| d.child(icon(n).xsmall()))
            .child(label.to_string()),
    )
}

#[cfg(test)]
mod tests {
    use super::{effects, selected_ring};
    use crate::theme::{Accent, Brightness, Look, Palette, Style, TextSize, ViewerSurround};

    /// The ring tells the selected chip from the others (non-text 3:1), and its text reads, in
    /// every built-in theme.
    #[test]
    fn a_selected_chip_stands_out_in_every_theme() {
        for brightness in Brightness::ALL {
            for style in Style::ALL {
                let look = Look {
                    brightness,
                    follow_system: false,
                    user_theme: None,
                    accent: Accent::Amber,
                    text_size: TextSize::Normal,
                    surround: ViewerSurround::default(),
                    style,
                };
                let p = Palette::new(&brightness.spec(), &look);
                for ground in [p.panel, p.app, effects::inspector_ground(&p)] {
                    let r = effects::contrast(selected_ring(&p), ground);
                    assert!(r >= 3., "{} {style:?}: {r:.2}:1", brightness.label());
                    // The ring of a group that is off is no stronger.
                    assert!(effects::contrast(p.border, ground) <= r);
                }
                assert!(effects::contrast(p.fg, p.raised) >= 4.5);
            }
        }
    }
}
