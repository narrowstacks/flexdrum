//! UI text in Fluent files (`i18n/<locale>/flexdrum.ftl`), embedded in the binary. English
//! (`en-US`) is the source and the fallback: a message missing in another language shows in
//! English. Use [`t!`](crate::t) for every string a person reads; it checks the message id and its
//! arguments against the English file at compile time.
//!
//! The language is chosen once at startup ([`init`]) from the Language setting or the system's
//! languages; changing it takes effect after a restart. Never persist, compare or match on text
//! from here: settings, test ids, action names, file names, logs and `flexctl` stay English.
//! See `docs/agents/i18n.md`.

use std::sync::LazyLock;

use i18n_embed::fluent::{FluentLanguageLoader, fluent_language_loader};
use i18n_embed::unic_langid::LanguageIdentifier;
use i18n_embed::{DesktopLanguageRequester, LanguageLoader};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "i18n/"]
struct Localizations;

/// The loader every [`t!`](crate::t) reads. Holds English until [`init`] picks a language.
pub static LOADER: LazyLock<FluentLanguageLoader> = LazyLock::new(|| {
    let loader: FluentLanguageLoader = fluent_language_loader!();
    loader
        .load_fallback_language(&Localizations)
        .expect("the English strings are embedded and parse");
    // Fluent wraps arguments in Unicode isolation marks for right-to-left text; GPUI does not
    // lay out right-to-left text and can draw the marks as boxes.
    loader.set_use_isolating(false);
    loader
});

/// A message by id, with optional `name = value` arguments: `t!("units-mm-name")`,
/// `t!("setups-selected-items", count = n)`. Returns a `String`.
#[macro_export]
macro_rules! t {
    ($($args:tt)*) => {
        i18n_embed_fl::fl!($crate::i18n::LOADER, $($args)*)
    };
}

/// Picks the UI language at startup: `language` (the Language setting, a locale such as `de`)
/// or, when None, the system's preferred languages. Also sets the language of gpui-component's
/// own widget strings so they agree. Call before any window or menu is built.
pub fn init(language: Option<&str>) {
    let requested: Vec<LanguageIdentifier> = match language.and_then(|l| l.parse().ok()) {
        Some(l) => vec![l],
        None => DesktopLanguageRequester::requested_languages(),
    };
    let chosen = match i18n_embed::select(&*LOADER, &Localizations, &requested) {
        Ok(chosen) => chosen,
        Err(e) => {
            log::warn!("Could not load the UI language {requested:?}: {e}");
            Vec::new()
        }
    };
    let lang = chosen
        .first()
        .cloned()
        .unwrap_or_else(|| LOADER.fallback_language().clone());
    log::info!("UI language {lang} (asked for {requested:?})");
    gpui_kit::component::set_locale(&component_locale(&lang));
}

/// The locales shipped in the binary, fallback first.
pub fn available() -> Vec<LanguageIdentifier> {
    let mut all = LOADER
        .available_languages(&Localizations)
        .unwrap_or_default();
    let fallback = LOADER.fallback_language().clone();
    all.retain(|l| *l != fallback);
    all.sort_by_key(|l| l.to_string());
    all.insert(0, fallback);
    all
}

/// The OS as messages select on it: `macos` or `other` (Windows and Linux share their wording).
pub fn os() -> &'static str {
    if crate::platform::MAC {
        "macos"
    } else {
        "other"
    }
}

/// The "Show in Finder" button's label.
pub fn reveal_label() -> String {
    crate::t!("reveal-in-file-manager", os = os())
}

/// What the user calls the Trash ("Recycle Bin" on Windows).
pub fn trash_label() -> String {
    match crate::platform::trash_label() {
        "Recycle Bin" => crate::t!("trash-recycle-bin"),
        _ => crate::t!("trash-trash"),
    }
}

/// A number shown to the user with `places` decimals ("4.5"). The one place on-screen decimals
/// are formatted, so the locale's separator can follow later (#479, phase 3); exports, sidecars
/// and `flexctl` keep their own `.` formatting.
pub fn decimal(v: f64, places: usize) -> String {
    format!("{v:.places$}")
}

/// [`decimal`] with a sign in front, also for zero and positive values.
pub fn signed(v: f64, places: usize) -> String {
    format!("{v:+.places$}")
}

/// gpui-component's locale names (`en`, `ja`, `zh-CN`, `pt-BR`) from ours.
fn component_locale(lang: &LanguageIdentifier) -> String {
    match (lang.language.as_str(), lang.region) {
        ("zh", Some(r)) => format!("zh-{r}"),
        ("zh", None) if lang.script.is_some_and(|s| s.as_str() == "Hant") => "zh-TW".into(),
        ("zh", None) => "zh-CN".into(),
        ("pt", Some(r)) => format!("pt-{r}"),
        (l, _) => l.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    use fluent_syntax::ast;

    use super::*;

    const FALLBACK: &str = "en-US";

    fn i18n_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("i18n")
    }

    /// Each locale's .ftl files: locale -> (message or term id -> variables it uses).
    type Catalog = BTreeMap<String, BTreeSet<String>>;

    fn parse_locale(dir: &Path) -> (Catalog, BTreeSet<String>) {
        let mut messages = Catalog::new();
        let mut term_refs = BTreeSet::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "ftl") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let res = fluent_syntax::parser::parse(text.as_str())
                .unwrap_or_else(|(_, errs)| panic!("{} does not parse: {errs:?}", path.display()));
            for entry in res.body {
                let (id, value, attrs) = match entry {
                    ast::Entry::Message(m) => (m.id.name.to_string(), m.value, m.attributes),
                    ast::Entry::Term(t) => (format!("-{}", t.id.name), Some(t.value), t.attributes),
                    _ => continue,
                };
                let mut vars = BTreeSet::new();
                let patterns = value.iter().chain(attrs.iter().map(|a| &a.value));
                for p in patterns {
                    walk_pattern(p, &mut vars, &mut term_refs);
                }
                assert!(
                    messages.insert(id.clone(), vars).is_none(),
                    "{} defines {id} twice",
                    path.display()
                );
            }
        }
        (messages, term_refs)
    }

    fn walk_pattern(
        p: &ast::Pattern<&str>,
        vars: &mut BTreeSet<String>,
        terms: &mut BTreeSet<String>,
    ) {
        for el in &p.elements {
            if let ast::PatternElement::Placeable { expression } = el {
                walk_expr(expression, vars, terms);
            }
        }
    }

    fn walk_expr(
        e: &ast::Expression<&str>,
        vars: &mut BTreeSet<String>,
        terms: &mut BTreeSet<String>,
    ) {
        match e {
            ast::Expression::Select { selector, variants } => {
                walk_inline(selector, vars, terms);
                for v in variants {
                    walk_pattern(&v.value, vars, terms);
                }
            }
            ast::Expression::Inline(i) => walk_inline(i, vars, terms),
        }
    }

    fn walk_inline(
        i: &ast::InlineExpression<&str>,
        vars: &mut BTreeSet<String>,
        terms: &mut BTreeSet<String>,
    ) {
        match i {
            ast::InlineExpression::VariableReference { id } => {
                vars.insert(id.name.to_string());
            }
            ast::InlineExpression::TermReference { id, .. } => {
                terms.insert(format!("-{}", id.name));
            }
            ast::InlineExpression::FunctionReference { arguments, .. } => {
                for a in &arguments.positional {
                    walk_inline(a, vars, terms);
                }
            }
            ast::InlineExpression::Placeable { expression } => walk_expr(expression, vars, terms),
            _ => {}
        }
    }

    fn locales() -> Vec<String> {
        let mut all: Vec<String> = std::fs::read_dir(i18n_dir())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        all.sort();
        all
    }

    /// Every locale parses; every translated id exists in English and uses the same variables;
    /// every term referenced exists in that locale or in English.
    #[test]
    fn translations_match_english() {
        let (english, english_terms) = parse_locale(&i18n_dir().join(FALLBACK));
        for t in &english_terms {
            assert!(english.contains_key(t), "en-US uses undefined term {t}");
        }
        for locale in locales() {
            if locale == FALLBACK {
                continue;
            }
            let (msgs, terms) = parse_locale(&i18n_dir().join(&locale));
            for (id, vars) in &msgs {
                if id.starts_with('-') {
                    continue;
                }
                let en = english
                    .get(id)
                    .unwrap_or_else(|| panic!("{locale}: {id} is not in en-US"));
                assert_eq!(
                    vars, en,
                    "{locale}: {id} uses different variables than en-US"
                );
            }
            for t in &terms {
                assert!(
                    msgs.contains_key(t) || english.contains_key(t),
                    "{locale}: undefined term {t}"
                );
            }
        }
    }

    /// Every English message is used somewhere in the source, so renamed or removed text does
    /// not linger for translators.
    #[test]
    fn every_english_message_is_used() {
        let (english, _) = parse_locale(&i18n_dir().join(FALLBACK));
        let mut source = String::new();
        // The sharing program reads the same file.
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut stack = vec![here.join("src"), here.join("../flexdrum-host/src")];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    source.push_str(&std::fs::read_to_string(path).unwrap());
                }
            }
        }
        let unused: Vec<&String> = english
            .keys()
            .filter(|id| !id.starts_with('-') && !source.contains(&format!("\"{id}\"")))
            .collect();
        assert!(
            unused.is_empty(),
            "en-US messages not used in src/: {unused:?}"
        );
    }

    #[test]
    fn loads_english_and_maps_component_locales() {
        assert_eq!(t!("units-mm-name"), "Millimeters");
        // Plurals and NUMBER options work as the English text expects.
        assert_eq!(t!("scan-crops", count = 1), "Scan 1 crop");
        assert_eq!(t!("scan-crops", count = 3), "Scan 3 crops");
        assert_eq!(
            t!(
                "prefs-scanner-problems-summary",
                failed = 1,
                failed_shown = "1",
                lost = 0,
                lost_shown = "0",
                errors = 2,
                errors_shown = "2",
                focus = 1200,
                focus_shown = "1,200",
                period = "in the last 30 days"
            ),
            "1 failed pass, 0 lost connections, 2 errors, 1,200 focus warnings in the last 30 days"
        );
        assert_eq!(
            t!(
                "crop-row-place",
                crop = 2,
                size = "40.0 × 35.0 mm",
                x = decimal(0.0, 1),
                y = decimal(1.24, 1)
            ),
            "2   40.0 × 35.0 mm   at 0.0, 1.2"
        );
        assert_eq!(available()[0].to_string(), FALLBACK);
        let l = |s: &str| component_locale(&s.parse().unwrap());
        assert_eq!(l("en-US"), "en");
        assert_eq!(l("zh-Hans"), "zh-CN");
        assert_eq!(l("zh-Hant"), "zh-TW");
        assert_eq!(l("pt-BR"), "pt-BR");
        assert_eq!(l("de-AT"), "de");
    }
}
