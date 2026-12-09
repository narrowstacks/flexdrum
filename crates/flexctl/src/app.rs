//! What `scan` and `convert` take from the app's config folder, behind one switch.
//!
//! By default they follow the app: export choices from `settings.json`, name presets from it,
//! naming counters beside it, and linked exports recorded in the library. `--no-app-settings`
//! (or `FLEXDRUM_NO_APP_SETTINGS=1`) turns all of that off, so the same command writes the same
//! files on every machine and leaves the config folder alone: built-in defaults, built-in name
//! presets, no counters, no links, no library.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use flexdrum_imaging::naming::NamePresets;
use flexdrum_library::settings::ExportSettings;
use flexdrum_library::{ConfigDir, Library};

/// The environment variable that does what `--no-app-settings` does.
pub const ENV_VAR: &str = "FLEXDRUM_NO_APP_SETTINGS";

static IGNORED: AtomicBool = AtomicBool::new(false);

/// Stops reading and writing the app's config folder for the rest of the run.
pub fn ignore() {
    IGNORED.store(true, Ordering::Relaxed);
}

/// Whether the app's config folder is left alone.
pub fn ignored() -> bool {
    IGNORED.load(Ordering::Relaxed)
}

/// The export choices flags start from: the app's, or the built-in defaults.
pub fn export_settings() -> ExportSettings {
    if ignored() {
        ExportSettings::default()
    } else {
        ExportSettings::load(&ConfigDir::resolve())
    }
}

/// The name presets: built-in and the app's, or only the built-in ones.
pub fn name_presets() -> NamePresets {
    if ignored() {
        flexdrum_library::settings::name_presets(&[])
    } else {
        ConfigDir::resolve().name_presets()
    }
}

/// The naming counters file, shared with the app; None when the app's folder is left alone.
pub fn counters() -> Option<PathBuf> {
    (!ignored()).then(flexdrum_library::counters_path)
}

/// Whether an export is linked to its scan: the flags, else the app's setting; never when the
/// app's folder is left alone (a link is recorded in the library). `--link` then is an error.
pub fn link_exports(link: bool, no_link: bool, settings: &ExportSettings) -> crate::Result<bool> {
    if ignored() {
        if link {
            return Err(
                "--link records the export in the app's library; it cannot be used with \
                        --no-app-settings"
                    .into(),
            );
        }
        return Ok(false);
    }
    Ok(crate::pick(link, no_link, settings.link))
}

/// The library linked exports are recorded in, when it exists and the app's folder is in use.
pub fn library() -> Option<Library> {
    if ignored() {
        return None;
    }
    crate::roundtrip::existing_library(None)
}
