//! The UI font at start. GPUI panics on the first text it lays out when neither the requested
//! family nor any family of its fallback stack is installed (#552), so the app adds the font
//! files it carries (`platform::FALLBACK_FONTS`) before anything draws. It also adds them when the
//! family GPUI would use has no bold there (#915).
//!
//! Where `.SystemUIFont` names a family that is not installed (Linux), GPUI logs a warning for
//! every font (weight and features) it first resolves through its fallback stack. gpui-component
//! names the family it lands on, but only after the first update, when the window has already
//! measured text (#467). [`name_ui_font`] names it before any window opens.

use std::borrow::Cow;

use gpui_kit::component::Theme;
use gpui_kit::{App, Font, FontWeight, TextSystem, font};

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

/// The family GPUI draws `.SystemUIFont` with when `system` (its platform name) is not
/// installed: the first installed family of its fallback stack. Lilex is a monospace family, so
/// it is passed over for a sans when there is one. None when `system` is installed (GPUI finds
/// it directly, with no warning) or nothing of the stack is.
pub fn ui_family<'a>(system: &str, installed: &'a [String]) -> Option<&'a str> {
    let has = |family: &str| installed.iter().find(|name| *name == family);
    if has(system).is_some() {
        return None;
    }
    GPUI_FALLBACKS
        .iter()
        .skip(1)
        .chain(GPUI_FALLBACKS.first())
        .find_map(|family| has(family))
        .map(String::as_str)
}

/// Names the installed family `.SystemUIFont` lands on, on the theme, before any window lays
/// out text: GPUI then finds it directly and logs no warning, and text draws as before. Call it
/// after `gpui_kit::init` (which makes the theme) and before the look is applied. A theme that
/// names a family of its own is left alone. Nothing to do where the OS has the font.
pub fn name_ui_font(cx: &mut App) {
    let Some(system) = platform::SYSTEM_UI_FAMILY else {
        return;
    };
    if Theme::global(cx).font_family != ".SystemUIFont" {
        return;
    }
    let installed = cx.text_system().all_font_names();
    if let Some(family) = ui_family(system, &installed) {
        log::info!("UI font: {system} is not installed, using {family}.");
        Theme::global_mut(cx).font_family = family.to_string().into();
    }
}

/// True when none of GPUI's fallback families is among the installed ones.
pub fn needs_fallback(installed: &[String]) -> bool {
    !GPUI_FALLBACKS
        .iter()
        .any(|family| installed.iter().any(|name| name == family))
}

/// Whether `family`, an installed one, draws semibold text heavier than normal text. GPUI's Linux
/// text system draws every weight of a variable font (one file for all weights) as normal text
/// (#915), so it has no bold with a family such as Adwaita Sans.
fn draws_bold(text: &TextSystem, family: &str) -> bool {
    let id = |weight| {
        text.resolve_font(&Font {
            weight,
            ..font(family.to_owned())
        })
    };
    id(FontWeight::NORMAL) != id(FontWeight::SEMIBOLD)
}

/// Adds the fonts the app carries when the system has none GPUI can fall back to, or when the one
/// it falls back to has no bold. They then come first, as `.SystemUIFont` names them. Call it
/// before `gpui_kit::init`, which already measures text. Costs nothing on an OS that always has a
/// UI font (no font list is read there).
pub fn ensure_ui_font(cx: &App) {
    let Some(system) = platform::SYSTEM_UI_FAMILY else {
        return;
    };
    if platform::FALLBACK_FONTS.is_empty() {
        return;
    }
    let text = cx.text_system();
    let installed = text.all_font_names();
    if needs_fallback(&installed) {
        log::warn!(
            "No usable UI font is installed ({} families found); using the bundled IBM Plex Sans. \
             Install a font package (for example ttf-dejavu, fonts-dejavu-core or \
             dejavu-sans-fonts) for the system's own fonts.",
            installed.len()
        );
    } else {
        let family = ui_family(system, &installed).unwrap_or(system);
        if draws_bold(text, family) {
            return;
        }
        log::info!("UI font: {family} has no bold here, using the bundled IBM Plex Sans.");
    }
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
    fn the_ui_family_is_the_first_installed_fallback() {
        let ubuntu = names(&["DejaVu Sans", "Liberation Serif", "Ubuntu"]);
        assert_eq!(ui_family("IBM Plex Sans", &ubuntu), Some("Ubuntu"));
        let plasma = names(&["DejaVu Sans", "Noto Sans"]);
        assert_eq!(ui_family("IBM Plex Sans", &plasma), Some("Noto Sans"));
    }

    #[test]
    fn an_installed_system_font_needs_no_name() {
        let with_plex = names(&["IBM Plex Sans", "Ubuntu"]);
        assert_eq!(ui_family("IBM Plex Sans", &with_plex), None);
    }

    #[test]
    fn a_monospace_fallback_comes_last() {
        assert_eq!(
            ui_family("IBM Plex Sans", &names(&["Lilex", "Cantarell"])),
            Some("Cantarell")
        );
        assert_eq!(
            ui_family("IBM Plex Sans", &names(&["Lilex"])),
            Some("Lilex")
        );
        assert_eq!(ui_family("IBM Plex Sans", &names(&["Terminus"])), None);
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
