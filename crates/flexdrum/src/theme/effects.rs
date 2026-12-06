//! Every depth effect the interface draws: shadows, glows, gradient fills, grain, the translucent
//! inspector and the scan pulse. Widgets ask here and draw what comes back; none of them checks
//! the style itself. Flat returns nothing (solid palette fills, 1 px lines, opaque panels).
//!
//! Rich returns nothing yet either: its values land with the Rich effects. Until then both styles
//! draw flat, and each Rich arm below is where that style's value goes.

use gpui_kit::{Background, BoxShadow};

use super::Palette;
use super::model::Style;

/// Cards in the inspector and Settings.
pub fn card_shadow(p: &Palette) -> Vec<BoxShadow> {
    match p.style {
        Style::Rich => Vec::new(),
        Style::Flat => Vec::new(),
    }
}

/// Buttons, fields and segments.
pub fn control_shadow(p: &Palette) -> Vec<BoxShadow> {
    match p.style {
        Style::Rich => Vec::new(),
        Style::Flat => Vec::new(),
    }
}

/// Popovers, menus and sheets.
pub fn popover_shadow(p: &Palette) -> Vec<BoxShadow> {
    match p.style {
        Style::Rich => Vec::new(),
        Style::Flat => Vec::new(),
    }
}

/// The accent glow around the primary button (Scan).
pub fn primary_glow(p: &Palette) -> Vec<BoxShadow> {
    match p.style {
        Style::Rich => Vec::new(),
        Style::Flat => Vec::new(),
    }
}

/// The glow on the scan progress ring.
pub fn progress_glow(p: &Palette) -> Vec<BoxShadow> {
    match p.style {
        Style::Rich => Vec::new(),
        Style::Flat => Vec::new(),
    }
}

/// The window's ground behind the panels; None: the solid `app` color.
pub fn ground_fill(p: &Palette) -> Option<Background> {
    match p.style {
        Style::Rich => None,
        Style::Flat => None,
    }
}

/// A card's fill; None: the solid `panel` color.
pub fn card_fill(p: &Palette) -> Option<Background> {
    match p.style {
        Style::Rich => None,
        Style::Flat => None,
    }
}

/// The primary button's fill; None: the solid accent.
pub fn primary_fill(p: &Palette) -> Option<Background> {
    match p.style {
        Style::Rich => None,
        Style::Flat => None,
    }
}

/// An ordinary button's fill; None: the solid `raised` color.
pub fn secondary_fill(p: &Palette) -> Option<Background> {
    match p.style {
        Style::Rich => None,
        Style::Flat => None,
    }
}

/// The grain texture's opacity over the ground, cards and Scan; None: no grain.
pub fn grain(p: &Palette) -> Option<f32> {
    match p.style {
        Style::Rich => None,
        Style::Flat => None,
    }
}

/// The inspector's fill opacity: 1 is the docked opaque panel, below 1 the floating translucent
/// one.
pub fn inspector_opacity(p: &Palette) -> f32 {
    match p.style {
        Style::Rich => 1.0,
        Style::Flat => 1.0,
    }
}

/// Whether the Scan button pulses while scanning (reduced motion turns it off as well).
pub fn scan_pulse(p: &Palette) -> bool {
    match p.style {
        Style::Rich => false,
        Style::Flat => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Accent, Brightness, Look, TextSize, ViewerSurround};

    fn look(style: Style) -> Look {
        Look {
            brightness: Brightness::Dark,
            user_theme: None,
            accent: Accent::Amber,
            text_size: TextSize::Normal,
            surround: ViewerSurround::default(),
            style,
        }
    }

    fn palette(style: Style) -> Palette {
        Palette::new(&Brightness::Dark.spec(), &look(style))
    }

    #[test]
    fn flat_draws_no_effects() {
        let p = palette(Style::Flat);
        assert_eq!(p.style, Style::Flat);
        for shadows in [
            card_shadow(&p),
            control_shadow(&p),
            popover_shadow(&p),
            primary_glow(&p),
            progress_glow(&p),
        ] {
            assert!(shadows.is_empty());
        }
        for fill in [
            ground_fill(&p),
            card_fill(&p),
            primary_fill(&p),
            secondary_fill(&p),
        ] {
            assert!(fill.is_none());
        }
        assert!(grain(&p).is_none());
        assert_eq!(inspector_opacity(&p), 1.0);
        assert!(!scan_pulse(&p));
    }

    #[test]
    fn a_theme_style_overrides_the_setting() {
        let mut spec = Brightness::Dark.spec();
        spec.style = Some(Style::Flat);
        assert_eq!(Palette::new(&spec, &look(Style::Rich)).style, Style::Flat);
        assert_eq!(palette(Style::Rich).style, Style::Rich);
    }
}
