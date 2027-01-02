//! The app's strings (`crates/flexdrum/i18n`), read as the app reads them: see its `i18n.rs`.

use std::sync::LazyLock;

use i18n_embed::fluent::{FluentLanguageLoader, fluent_language_loader};
use i18n_embed::unic_langid::LanguageIdentifier;
use i18n_embed::{DesktopLanguageRequester, LanguageLoader};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "../flexdrum/i18n/"]
struct Localizations;

pub static LOADER: LazyLock<FluentLanguageLoader> = LazyLock::new(|| {
    let loader: FluentLanguageLoader = fluent_language_loader!();
    loader
        .load_fallback_language(&Localizations)
        .expect("the English strings are embedded and parse");
    loader.set_use_isolating(false);
    loader
});

/// A message by id, as the app's `t!`.
#[macro_export]
macro_rules! t {
    ($($args:tt)*) => {
        i18n_embed_fl::fl!($crate::i18n::LOADER, $($args)*)
    };
}

/// Selects the app's language, or the system's when the app has none set.
pub fn init(language: Option<&str>) {
    let requested: Vec<LanguageIdentifier> = match language.and_then(|l| l.parse().ok()) {
        Some(l) => vec![l],
        None => DesktopLanguageRequester::requested_languages(),
    };
    if let Err(e) = i18n_embed::select(&*LOADER, &Localizations, &requested) {
        log::warn!("could not load the language {requested:?}: {e}");
    }
}
