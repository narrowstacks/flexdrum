//! The Flexdrum config folder: where it is, and the names of the files and folders in it.
//!
//! Every entry point (app, `flexctl`, library, firmware) resolves it here, so the old-folder
//! move runs whichever starts first.

use std::path::{Path, PathBuf};
use std::sync::Once;

use flexdrum_imaging::{naming::COUNTERS_FILE, setups, stocks::USER_FILE};

/// The environment variable that points the config folder somewhere else (tests, the UI harness).
pub const ENV_VAR: &str = "FLEXDRUM_CONFIG_DIR";

const FOLDER: &str = "Flexdrum";
const OLD_FOLDER: &str = "FlexColor Rebuild";
const FIRMWARE_DIR: &str = "Firmware";
const CACHE_DIR: &str = "Cache";
const SPILL_DIR: &str = "Spill";

/// The config folder and the paths inside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigDir {
    root: PathBuf,
    cache: PathBuf,
}

/// The counters file in the resolved config folder: the one place the app and `flexctl` get it.
pub fn counters_path() -> PathBuf {
    ConfigDir::resolve().counters()
}

impl ConfigDir {
    /// `$FLEXDRUM_CONFIG_DIR`, else `Flexdrum` in the platform's config folder
    /// (`~/Library/Application Support/Flexdrum` on macOS). In the second case a folder left by
    /// the old name moves over once, if the new one does not exist yet.
    pub fn resolve() -> ConfigDir {
        if let Some(dir) = std::env::var_os(ENV_VAR) {
            return ConfigDir::at(dir);
        }
        let cache = dirs::cache_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(FOLDER);
        let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
        let dir = base.join(FOLDER);
        static MIGRATE: Once = Once::new();
        MIGRATE.call_once(|| {
            let old = base.join(OLD_FOLDER);
            if !dir.exists() && old.is_dir() {
                let _ = std::fs::rename(&old, &dir);
            }
        });
        ConfigDir { root: dir, cache }
    }

    /// A config folder at a known place, without looking at the environment. Its cache folder
    /// is inside it.
    pub fn at(root: impl Into<PathBuf>) -> ConfigDir {
        let root = root.into();
        ConfigDir {
            cache: root.join(CACHE_DIR),
            root,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The cache folder ([`crate::Cache`]): the platform's (`~/Library/Caches/Flexdrum` on
    /// macOS), or `Cache` in a config folder set by [`ENV_VAR`], so tests keep theirs apart.
    pub fn cache(&self) -> &Path {
        &self.cache
    }

    /// Where the app and the scanner host spill held scans' rows: a subfolder of the cache
    /// folder, so the cache's eviction (of top-level files only) leaves them alone.
    pub fn spill(&self) -> PathBuf {
        self.cache.join(SPILL_DIR)
    }

    pub fn settings(&self) -> PathBuf {
        self.root.join("settings.json")
    }

    /// The densitometer's sample size and the points of each picture.
    pub fn densitometer(&self) -> PathBuf {
        self.root.join("densitometer.json")
    }

    /// The app's log files (Settings > Developer).
    pub fn logs(&self) -> PathBuf {
        self.root.join("Logs")
    }

    /// The name presets in `settings.json`, as the app sees them (see [`crate::settings`]).
    /// Whether exports are linked to their scan, as the app has it set.
    pub fn link_exports(&self) -> bool {
        crate::settings::link_exports(&std::fs::read(self.settings()).unwrap_or_default())
    }

    /// Whether the app lets the scanner's serial number into files.
    pub fn include_serial(&self) -> bool {
        crate::settings::include_serial(&std::fs::read(self.settings()).unwrap_or_default())
    }

    pub fn name_presets(&self) -> flexdrum_imaging::naming::NamePresets {
        crate::settings::name_presets(&std::fs::read(self.settings()).unwrap_or_default())
    }

    pub fn holders(&self) -> PathBuf {
        self.root.join("holders.json")
    }

    /// Where imported firmware is kept.
    pub fn firmware_root(&self) -> PathBuf {
        self.root.join(FIRMWARE_DIR)
    }

    /// The user's own film stocks.
    pub fn stocks(&self) -> PathBuf {
        self.root.join(USER_FILE)
    }

    pub fn counters(&self) -> PathBuf {
        self.root.join(COUNTERS_FILE)
    }

    /// The user's setups (named settings) and the defaults new previews start from.
    pub fn setups(&self) -> PathBuf {
        self.root.join(setups::USER_FILE)
    }

    /// The folder of roll files kept before rolls moved into the library.
    pub fn rolls(&self) -> PathBuf {
        self.root.join("Rolls")
    }

    pub fn library(&self) -> PathBuf {
        self.root.join(crate::FILE_NAME)
    }

    /// Scanner usage statistics (Settings > Scanner, `flexctl stats`).
    pub fn stats(&self) -> PathBuf {
        self.root.join(crate::stats::FILE_NAME)
    }

    /// Per-scanner state backups (`Scanners/<serial>/state-*.json`, `flexctl bringup`).
    pub fn scanners(&self) -> PathBuf {
        self.root.join("Scanners")
    }

    /// Recordings of the scanner's commands (Settings > Developer), a folder per connection.
    pub fn recordings(&self) -> PathBuf {
        self.root.join("Recordings")
    }

    pub fn themes(&self) -> PathBuf {
        self.root.join("Themes")
    }

    /// The `.cube` LUTs the user loaded ([`flexdrum_imaging::cube_look`]).
    pub fn luts(&self) -> PathBuf {
        self.root.join("LUTs")
    }

    /// Optional models the user downloaded ([`flexdrum_imaging::dust_ai`]).
    pub fn models(&self) -> PathBuf {
        self.root.join("Models")
    }

    /// What the AI dust detector found on each scan, a subfolder of the cache that looks after
    /// its own size.
    pub fn dust_results(&self) -> PathBuf {
        self.cache.join("AI dust")
    }

    /// The scanner input profile the user chose in Settings.
    pub fn input_profile(&self) -> PathBuf {
        self.root.join("Profiles").join("Scanner input.icc")
    }

    /// The scanner profiles made from target scans, one file each.
    pub fn scanner_profiles(&self) -> PathBuf {
        self.root.join("Profiles").join("Scanner")
    }

    /// The RGB or gray output profile the user chose in Settings.
    pub fn output_profile(&self, gray: bool) -> PathBuf {
        let name = if gray {
            "Output gray.icc"
        } else {
            "Output RGB.icc"
        };
        self.root.join("Profiles").join(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_sit_in_the_root() {
        let c = ConfigDir::at("/x");
        assert_eq!(c.settings(), Path::new("/x/settings.json"));
        assert_eq!(c.firmware_root(), Path::new("/x/Firmware"));
        assert_eq!(c.stocks(), Path::new("/x/stocks.toml"));
        assert_eq!(c.library(), Path::new("/x/library.sqlite"));
        assert_eq!(c.cache(), Path::new("/x/Cache"));
        assert_eq!(c.spill(), Path::new("/x/Cache/Spill"));
    }
}
