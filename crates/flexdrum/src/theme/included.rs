//! The included themes: well-known palettes (Catppuccin, Dracula, Nord, ...) mapped onto the
//! theme model, shipped inside the app. They are theme files like a user's (written by
//! `tools/gen-themes.py`, read with [`super::user_themes::parse`]), so they follow the same
//! rules. None sets the viewer or slider-track colors: those stay the neutral gray of the base,
//! so a theme never tints how a picture looks. Notices: `assets/themes/LICENSES.md`.

use super::model::ThemeSpec;
use super::user_themes::parse;

/// File id and contents, in the order Settings shows them.
const FILES: &[(&str, &str)] = &[
    (
        "catppuccin-latte",
        include_str!("../../assets/themes/catppuccin-latte.json"),
    ),
    (
        "catppuccin-frappe",
        include_str!("../../assets/themes/catppuccin-frappe.json"),
    ),
    (
        "catppuccin-macchiato",
        include_str!("../../assets/themes/catppuccin-macchiato.json"),
    ),
    (
        "catppuccin-mocha",
        include_str!("../../assets/themes/catppuccin-mocha.json"),
    ),
    ("dracula", include_str!("../../assets/themes/dracula.json")),
    (
        "gruvbox-dark",
        include_str!("../../assets/themes/gruvbox-dark.json"),
    ),
    (
        "gruvbox-light",
        include_str!("../../assets/themes/gruvbox-light.json"),
    ),
    ("nord", include_str!("../../assets/themes/nord.json")),
    (
        "rose-pine",
        include_str!("../../assets/themes/rose-pine.json"),
    ),
    (
        "solarized-dark",
        include_str!("../../assets/themes/solarized-dark.json"),
    ),
    (
        "solarized-light",
        include_str!("../../assets/themes/solarized-light.json"),
    ),
    (
        "tokyo-night",
        include_str!("../../assets/themes/tokyo-night.json"),
    ),
];

/// Every included theme. The files are checked by unit tests, so none fails to parse.
pub fn all() -> Vec<ThemeSpec> {
    FILES
        .iter()
        .filter_map(|(id, text)| match parse(text, id) {
            Ok(spec) => Some(spec),
            Err(e) => {
                log::error!("included theme {id}: {e}");
                None
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Brightness;
    use crate::theme::model::{accent_colors, contrast};
    use crate::theme::user_themes::warnings;

    fn base_of(spec: &ThemeSpec) -> ThemeSpec {
        if spec.dark {
            Brightness::Dark.spec()
        } else {
            Brightness::Light.spec()
        }
    }

    #[test]
    fn every_file_in_the_folder_is_listed_and_loads() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/themes");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| {
                let name = e.unwrap().file_name().to_string_lossy().into_owned();
                name.strip_suffix(".json").map(str::to_string)
            })
            .collect();
        on_disk.sort();
        let mut listed: Vec<String> = FILES.iter().map(|(id, _)| id.to_string()).collect();
        listed.sort();
        assert_eq!(on_disk, listed);
        assert_eq!(all().len(), FILES.len());
    }

    #[test]
    fn names_are_unique() {
        let mut names: Vec<String> = all().into_iter().map(|t| t.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), FILES.len());
    }

    #[test]
    fn text_reads_on_the_panel() {
        for t in all() {
            assert!(warnings(&t).is_empty(), "{}: {:?}", t.name, warnings(&t));
            assert!(
                contrast(t.semantic.danger, t.surfaces.panel) >= 4.5,
                "{}",
                t.name
            );
            assert!(
                contrast(t.semantic.ok, t.surfaces.panel) >= 4.5,
                "{}",
                t.name
            );
        }
    }

    #[test]
    fn the_accent_reads() {
        for t in all() {
            let fill = t.accent.expect("included themes set their accent");
            let ac = accent_colors(&t, fill);
            assert!(contrast(ac.on_fill, ac.fill) >= 4.5, "{}", t.name);
            assert!(contrast(ac.text, t.surfaces.panel) >= 4.5, "{}", t.name);
        }
    }

    #[test]
    fn the_picture_areas_stay_neutral() {
        for t in all() {
            let base = base_of(&t);
            assert_eq!(t.surfaces.viewer, base.surfaces.viewer, "{}", t.name);
            assert_eq!(t.surfaces.control, base.surfaces.control, "{}", t.name);
            assert_eq!(t.style, None, "{}", t.name);
        }
    }
}
