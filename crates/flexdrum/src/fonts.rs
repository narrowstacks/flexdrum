//! The UI font at start. GPUI panics on the first text it lays out when neither the requested
//! family nor any family of its fallback stack is installed (#552), so the app adds the font
//! files it carries (`platform::FALLBACK_FONTS`) before anything draws.

use std::borrow::Cow;

use gpui_kit::App;

use crate::platform;

/// The installed names of GPUI's fallback stack, in its order (`fallback_font_stack` in GPUI's
/// `text_system.rs`; `.ZedMono` and `.ZedSans` are its names for Lilex and IBM Plex Sans).
const GPUI_FALLBACKS: &[&str] = &[
    "Lilex",
    "IBM Plex Sans",
    "Helvetica",
    "Segoe UI",
    "Ubuntu",
    "Adwaita Sans",
    "Cantarell",
    "Noto Sans",
    "DejaVu Sans",
    "Arial",
];

/// True when none of GPUI's fallback families is among the installed ones.
pub fn needs_fallback(installed: &[String]) -> bool {
    !GPUI_FALLBACKS
        .iter()
        .any(|family| installed.iter().any(|name| name == family))
}

/// Adds the fonts the app carries when the system has none GPUI can fall back to. Call it before
/// `gpui_kit::init`, which already measures text. Costs nothing on an OS that always has a UI
/// font (no font list is read there).
pub fn ensure_ui_font(cx: &App) {
    if platform::FALLBACK_FONTS.is_empty() {
        return;
    }
    let text = cx.text_system();
    let installed = text.all_font_names();
    if !needs_fallback(&installed) {
        return;
    }
    log::warn!(
        "No usable UI font is installed ({} families found); using the bundled IBM Plex Sans. \
         Install a font package (for example ttf-dejavu, fonts-dejavu-core or dejavu-sans-fonts) \
         for the system's own fonts.",
        installed.len()
    );
    let fonts = platform::FALLBACK_FONTS
        .iter()
        .map(|bytes| Cow::Borrowed(*bytes))
        .collect();
    if let Err(e) = text.add_fonts(fonts) {
        log::error!("could not load the bundled UI font: {e:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn no_fonts_needs_the_fallback() {
        assert!(needs_fallback(&[]));
    }

    #[test]
    fn fonts_outside_the_stack_still_need_it() {
        assert!(needs_fallback(&names(&["Liberation Serif", "Terminus"])));
    }

    #[test]
    fn one_stack_family_is_enough() {
        assert!(!needs_fallback(&names(&[
            "Liberation Serif",
            "DejaVu Sans"
        ])));
        assert!(!needs_fallback(&names(&["Ubuntu"])));
    }
}
