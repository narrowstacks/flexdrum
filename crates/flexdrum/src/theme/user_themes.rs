//! User themes: JSON files in the config folder's Themes folder (docs/theming.md). A file names a
//! built-in `base` and overrides any part of it; files that fail to read or validate are listed
//! with the reason and never applied. The included themes (`included`) load with them; a user
//! file with the same name takes the included theme's place.

use std::path::{Path, PathBuf};

use gpui_kit::Global;
use serde_json::Value;

use super::builtin::Brightness;
use super::model::{ThemeSpec, contrast};
use super::type_scale::TypeScale;

/// Overrides the themes folder (UI tests point it at fixtures).
pub const THEMES_DIR_ENV: &str = "FLEXDRUM_THEMES_DIR";

/// Theme files bigger than this are refused unread.
const MAX_FILE_BYTES: u64 = 64 * 1024;

#[derive(Clone, Debug)]
pub struct UserTheme {
    pub spec: ThemeSpec,
    pub path: PathBuf,
    /// Contrast problems that do not stop the theme from loading.
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct ThemeError {
    pub path: PathBuf,
    pub message: String,
}

/// The themes found in the themes folder and the included ones, kept as a global until Settings
/// reloads them.
#[derive(Clone, Debug, Default)]
pub struct UserThemes {
    pub dir: PathBuf,
    pub themes: Vec<UserTheme>,
    pub errors: Vec<ThemeError>,
    /// The included themes that no user file replaces (their `path` is empty).
    pub included: Vec<UserTheme>,
}

impl Global for UserThemes {}

impl UserThemes {
    /// A user theme by name, else an included one.
    pub fn find(&self, name: &str) -> Option<&UserTheme> {
        self.themes
            .iter()
            .chain(&self.included)
            .find(|t| t.spec.name == name)
    }

    /// Whether `name` is one of the user's own files (not an included theme).
    pub fn is_users(&self, name: &str) -> bool {
        self.themes.iter().any(|t| t.spec.name == name)
    }
}

/// Reads every `*.json` in `dir`, sorted by file name, then adds the included themes that no
/// file replaces. A missing folder has no user themes.
pub fn load(dir: &Path) -> UserThemes {
    let mut out = load_files(dir);
    out.included = super::included::all()
        .into_iter()
        .filter(|spec| !out.is_users(&spec.name))
        .map(|spec| UserTheme {
            warnings: Vec::new(),
            spec,
            path: PathBuf::new(),
        })
        .collect();
    out
}

fn load_files(dir: &Path) -> UserThemes {
    let mut out = UserThemes {
        dir: dir.to_path_buf(),
        ..Default::default()
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("json"))
        })
        .collect();
    paths.sort();
    for path in paths {
        let read = match std::fs::metadata(&path) {
            Ok(m) if m.len() > MAX_FILE_BYTES => {
                Err(format!("larger than {} KB", MAX_FILE_BYTES / 1024))
            }
            _ => std::fs::read_to_string(&path).map_err(|e| e.to_string()),
        };
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let parsed = read.and_then(|text| parse(&text, &stem));
        let parsed = parsed.and_then(|spec| {
            if out.find(&spec.name).is_some() {
                Err(format!("another file already defines \"{}\"", spec.name))
            } else {
                Ok(spec)
            }
        });
        match parsed {
            Ok(spec) => out.themes.push(UserTheme {
                warnings: warnings(&spec),
                spec,
                path,
            }),
            Err(message) => {
                log::warn!("theme {}: {message}", path.display());
                out.errors.push(ThemeError { path, message })
            }
        }
    }
    out
}

/// Reads one theme file: the named `base` (Dark when absent) with the file's values laid over
/// it. `fallback_name` names the theme when the file has no `name`.
pub fn parse(text: &str, fallback_name: &str) -> Result<ThemeSpec, String> {
    let mut file: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let Value::Object(map) = &mut file else {
        return Err(crate::t!("theme-err-not-object"));
    };
    let base = match map.remove("base") {
        None => Brightness::Dark,
        Some(Value::String(s)) => Brightness::from_label(&s)
            .ok_or_else(|| crate::t!("theme-err-unknown-base", base = s.as_str()))?,
        Some(_) => return Err(crate::t!("theme-err-base-type")),
    };
    if !map.contains_key("name") {
        map.insert("name".into(), Value::String(fallback_name.into()));
    }
    let mut merged = serde_json::to_value(base.spec()).map_err(|e| e.to_string())?;
    overlay(&mut merged, file);
    let spec: ThemeSpec = serde_json::from_value(merged).map_err(|e| e.to_string())?;
    validate(&spec)?;
    Ok(spec)
}

/// Lays `top`'s keys over `base`, object by object.
fn overlay(base: &mut Value, top: Value) {
    match (base, top) {
        (Value::Object(b), Value::Object(t)) => {
            for (k, v) in t {
                match b.get_mut(&k) {
                    Some(slot) => overlay(slot, v),
                    None => {
                        b.insert(k, v);
                    }
                }
            }
        }
        (slot, v) => *slot = v,
    }
}

fn validate(spec: &ThemeSpec) -> Result<(), String> {
    let name = spec.name.trim();
    if name.is_empty() {
        return Err(crate::t!("theme-err-name-empty"));
    }
    if name.chars().count() > 40 {
        return Err(crate::t!("theme-err-name-long", max = 40));
    }
    if Brightness::from_label(name).is_some() {
        return Err(crate::t!("theme-err-name-builtin", name = name));
    }
    for (what, r) in [("control", spec.radius.control), ("card", spec.radius.card)] {
        if !(0.0..=24.0).contains(&r) {
            return Err(crate::t!(
                "theme-err-radius",
                what = what,
                value = r.to_string()
            ));
        }
    }
    let (lo, hi) = TypeScale::RANGE;
    if let Some(s) = spec
        .type_scale
        .all()
        .into_iter()
        .find(|s| !(lo..=hi).contains(s))
    {
        return Err(crate::t!(
            "theme-err-text-size",
            size = s.to_string(),
            min = lo.to_string(),
            max = hi.to_string()
        ));
    }
    Ok(())
}

/// Text that will be hard to read: shown in Settings, the theme still loads.
pub fn warnings(spec: &ThemeSpec) -> Vec<String> {
    let (s, t) = (&spec.surfaces, &spec.text);
    let mut out = Vec::new();
    for (what, fg) in [
        ("text", t.fg),
        ("muted", t.muted),
        ("disabled", t.disabled),
        ("warnings", spec.semantic.warn),
    ] {
        let r = contrast(fg, s.panel);
        if r < 4.5 {
            let ratio = crate::i18n::decimal(f64::from(r), 1);
            out.push(crate::t!("theme-warn-contrast", what = what, ratio = ratio));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::model::Color;

    #[test]
    fn a_file_overrides_its_base() {
        let spec = parse(
            r##"{ "name": "Warm", "base": "Light", "surfaces": { "panel": "#f0e8e0" },
                 "accent": "#2255aa", "type": { "body": 13 } }"##,
            "file",
        )
        .unwrap();
        let light = Brightness::Light.spec();
        assert_eq!(spec.name, "Warm");
        assert!(!spec.dark);
        assert_eq!(spec.surfaces.panel, Color(0xf0e8e0));
        assert_eq!(spec.surfaces.app, light.surfaces.app);
        assert_eq!(spec.accent, Some(Color(0x2255aa)));
        assert_eq!(spec.type_scale.body, 13.0);
        assert_eq!(spec.type_scale.caption, light.type_scale.caption);
    }

    #[test]
    fn a_file_may_set_its_style_and_accent_text() {
        use crate::theme::model::Style;
        let spec = parse(r##"{ "style": "flat", "accent_text": "#ffcc66" }"##, "x").unwrap();
        assert_eq!(spec.style, Some(Style::Flat));
        assert_eq!(spec.accent_text, Some(Color(0xffcc66)));
        assert_eq!(parse("{}", "x").unwrap().style, None);
    }

    #[test]
    fn the_file_name_names_an_unnamed_theme() {
        assert_eq!(parse("{}", "Mine").unwrap().name, "Mine");
    }

    #[test]
    fn bad_files_are_refused() {
        for bad in [
            "not json",
            "[]",
            r#"{ "base": "Sepia" }"#,
            r##"{ "surfaces": { "panel": "red" } }"##,
            r##"{ "surfaces": { "pannel": "#ffffff" } }"##,
            r#"{ "radius": { "card": 80 } }"#,
            r#"{ "type": { "body": 3 } }"#,
            r#"{ "name": "Dark" }"#,
            r#"{ "name": "  " }"#,
            r#"{ "style": "glossy" }"#,
        ] {
            assert!(parse(bad, "x").is_err(), "{bad}");
        }
    }

    #[test]
    fn low_contrast_is_a_warning() {
        let spec = parse(r##"{ "text": { "muted": "#2a2a2a" } }"##, "x").unwrap();
        assert_eq!(warnings(&spec).len(), 1);
        assert!(warnings(&Brightness::Dark.spec()).is_empty());
    }

    #[test]
    fn loads_a_folder_and_keeps_the_errors() {
        let dir = std::env::temp_dir().join(format!("flexdrum-themes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.json"), r#"{ "name": "One" }"#).unwrap();
        std::fs::write(dir.join("b.json"), r#"{ "name": "One" }"#).unwrap();
        std::fs::write(dir.join("c.json"), "{").unwrap();
        std::fs::write(dir.join("notes.txt"), "ignored").unwrap();
        let t = load(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(t.themes.len(), 1);
        assert_eq!(t.errors.len(), 2);
        assert!(t.find("One").is_some());
        assert!(t.find("Nord").is_some());
        let none = load(Path::new("/nonexistent/themes"));
        assert!(none.themes.is_empty());
        assert_eq!(none.included.len(), crate::theme::included::all().len());
    }

    #[test]
    fn a_user_file_replaces_an_included_theme_of_the_same_name() {
        let dir = std::env::temp_dir().join(format!("flexdrum-themes-nord-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("nord.json"),
            r##"{ "name": "Nord", "accent": "#123456" }"##,
        )
        .unwrap();
        let t = load(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(t.is_users("Nord"));
        assert!(t.included.iter().all(|i| i.spec.name != "Nord"));
        assert_eq!(t.find("Nord").unwrap().spec.accent, Some(Color(0x123456)));
    }

    #[test]
    fn the_documented_example_loads() {
        let text = include_str!("../../../../docs/themes/example.json");
        let spec = parse(text, "example").unwrap();
        assert!(warnings(&spec).is_empty(), "{:?}", warnings(&spec));
    }
}
