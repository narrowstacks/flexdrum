//! The app's buttons: the component Button in one of our kinds and sizes. Every button in the app
//! starts here, so a restyle of a kind (the primary action, the quiet ghost) changes one place.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{Selectable, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::icons::IconName;
use crate::theme::{icon, palette};

/// What a button is for, which decides how it is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    /// A raised surface: the ordinary button.
    Secondary,
    /// The accent fill: the one action a place is about (Scan, Done, Connect).
    Primary,
    /// No surface until hovered: actions beside content and in toolbars.
    Ghost,
    /// Destructive or stopping actions (Cancel a scan, Remove).
    Danger,
}

/// How big a button is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonSize {
    XSmall,
    Small,
    Medium,
    /// The inspector footer's Preview, Scan and Cancel.
    Large,
}

/// A button of `kind` and `size`; add the label, icon, tooltip and handler.
pub fn button(id: impl Into<ElementId>, kind: ButtonKind, size: ButtonSize) -> Button {
    let b = Button::new(id);
    let b = match kind {
        ButtonKind::Secondary => b,
        ButtonKind::Primary => b.primary(),
        ButtonKind::Ghost => b.ghost(),
        ButtonKind::Danger => b.danger(),
    };
    match size {
        ButtonSize::XSmall => b.xsmall(),
        ButtonSize::Small => b.small(),
        ButtonSize::Medium => b,
        ButtonSize::Large => b.h(px(38.)).text_size(px(13.)).font_semibold(),
    }
}

/// A square icon-only button for toolbars, with a tooltip.
pub fn tool_button(id: impl Into<ElementId>, name: IconName, tooltip: &str) -> Button {
    button(id, ButtonKind::Ghost, ButtonSize::Small)
        .icon(icon(name))
        .tooltip(tooltip.to_string())
}

/// The on state of a view toggle: the selected background and an accent icon.
pub trait ToggleOn {
    fn toggle_on(self, on: bool, name: IconName, cx: &App) -> Self;
}

impl ToggleOn for Button {
    fn toggle_on(self, on: bool, name: IconName, cx: &App) -> Self {
        let accent = palette(cx).accent;
        self.selected(on)
            .when(on, |b| b.icon(icon(name).text_color(accent)))
    }
}
