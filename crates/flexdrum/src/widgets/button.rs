//! The app's buttons: the component Button in one of our kinds and sizes. Every button in the app
//! starts here, so a restyle of a kind (the primary action, the quiet ghost) changes one place.

use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants};
use gpui_kit::component::{Disableable, Selectable, Sizable, StyledExt, ThemeColor};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::density::Density;
use super::tone::{hover_of, lighten};
use crate::icons::IconName;
use crate::theme::{Palette, effects, icon, palette};

/// What a button is for, which decides how it is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    /// A raised surface with a 1 px border: the ordinary button.
    Secondary,
    /// The solid accent fill with the on-accent text: the one action a place is about (Scan,
    /// Done, Connect).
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
    /// The inspector footer's Preview, Scan and Cancel, as tall as the density says.
    Large,
}

/// A button of `kind` and `size`, with the style's fill and shadow for its kind; add the label,
/// icon, tooltip and handler. Disable it with [`Unavailable::unavailable`], not `disabled`: the
/// component replays the caller's style in every state, so a disabled button would keep them.
pub fn button(id: impl Into<ElementId>, kind: ButtonKind, size: ButtonSize, cx: &App) -> Button {
    let p = palette(cx);
    let (fill, shadow) = match kind {
        ButtonKind::Primary => (effects::primary_fill(&p), effects::primary_shadow(&p)),
        ButtonKind::Secondary => (effects::secondary_fill(&p), effects::secondary_shadow(&p)),
        ButtonKind::Danger => (None, effects::control_shadow(&p)),
        ButtonKind::Ghost => (None, Vec::new()),
    };
    let b = plain(id, kind, size).when_some(fill, |b, fill| b.bg(fill));
    if shadow.is_empty() {
        b
    } else {
        b.shadow(shadow)
    }
}

/// A button of `kind` and `size` without the style's depth.
fn plain(id: impl Into<ElementId>, kind: ButtonKind, size: ButtonSize) -> Button {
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
        // Title type role (13 px semibold); buttons are built without the app context, so the
        // height is Regular density's.
        ButtonSize::Large => b
            .h(px(Density::REGULAR.footer_button))
            .text_size(px(13.))
            .font_semibold(),
    }
}

/// Disables a [`button`] along with its fill and shadow.
pub trait Unavailable {
    fn unavailable(self, disabled: bool) -> Self;
}

impl Unavailable for Button {
    fn unavailable(mut self, disabled: bool) -> Self {
        if disabled {
            let style = self.style();
            style.background = None;
            style.box_shadow = None;
        }
        self.disabled(disabled)
    }
}

/// A square icon-only button for toolbars, with a tooltip.
pub fn tool_button(id: impl Into<ElementId>, name: IconName, tooltip: impl Into<String>) -> Button {
    plain(id, ButtonKind::Ghost, ButtonSize::Small)
        .size(px(Density::REGULAR.icon_button))
        .icon(icon(name))
        .tooltip(tooltip.into())
}

/// The on state of a view toggle: a solid accent tile with the icon in the accent's text color.
pub trait ToggleOn {
    fn toggle_on(self, on: bool, name: IconName, cx: &App) -> Self;
}

impl ToggleOn for Button {
    fn toggle_on(self, on: bool, name: IconName, cx: &App) -> Self {
        let p = palette(cx);
        self.selected(on).when(on, |b| {
            b.custom(
                ButtonCustomVariant::new(cx)
                    .color(p.accent)
                    .foreground(p.accent_fg)
                    .hover(p.accent)
                    .active(p.accent),
            )
            .icon(icon(name).text_color(p.accent_fg))
        })
    }
}

/// The buttons' colors in the component theme: solid fills, hover 6% lighter (darker for the
/// raised surface in light themes). The secondary kind draws its 1 px border in `input`. Rich
/// fills are gradients, which the component's hover color replaces with its solid one.
pub fn button_colors(k: &mut ThemeColor, p: &Palette) {
    k.button = p.raised;
    k.button_hover = hover_of(p.raised, p.dark);
    k.button_foreground = p.fg;
    k.input = p.border;
    k.button_primary = p.accent;
    k.button_primary_hover = lighten(p.accent);
    k.button_primary_active = lighten(p.accent);
    k.button_primary_foreground = p.accent_fg;
}
