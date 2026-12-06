//! Density: the spacing and control heights every widget reads, so the whole UI tightens or
//! loosens in one place. Only Regular exists for now.

use gpui_kit::App;

/// Spacing and control heights in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Density {
    /// Inside cards and the inspector's sections.
    pub card_padding: f32,
    /// Between controls in a group (the footer's buttons).
    pub gap: f32,
    /// List rows and tabs.
    pub row: f32,
    /// The inspector footer's Preview, Scan and Cancel.
    pub footer_button: f32,
    /// Segmented control chips.
    pub segment: f32,
    /// Square icon buttons.
    pub icon_button: f32,
}

impl Density {
    pub const REGULAR: Density = Density {
        card_padding: 12.,
        gap: 10.,
        row: 26.,
        footer_button: 34.,
        segment: 25.,
        icon_button: 24.,
    };
}

/// The density in use.
pub fn density(_cx: &App) -> Density {
    Density::REGULAR
}
