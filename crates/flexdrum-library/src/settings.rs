//! The part of the app's `settings.json` that other programs read: the file name presets and the
//! export settings.
//!
//! The app loads the whole file into its own settings type; this is the one place that says where
//! the presets sit in it, so `flexctl` and the app cannot drift apart.

use std::sync::Arc;

use flexdrum_imaging::document::{ExportOptions, Rounding8};
use flexdrum_imaging::export::ExportSpec;
use flexdrum_imaging::icc::{ColorOptions, GrayOutput, InputProfile, OutputSpace};
use flexdrum_imaging::naming::{FLEXCOLOR_TEMPLATE, NamePresets};

use crate::ConfigDir;

/// Reads the name presets from the bytes of `settings.json`, migrating a file from before presets
/// (its `name_template` becomes the preset "Default"). Missing or unreadable bytes give
/// FlexColor's template.
pub fn name_presets(bytes: &[u8]) -> NamePresets {
    let v: serde_json::Value = serde_json::from_slice(bytes).unwrap_or_default();
    let mut p = v
        .get("name_presets")
        .and_then(|p| serde_json::from_value::<NamePresets>(p.clone()).ok())
        .unwrap_or_else(NamePresets::unmigrated);
    let old = v
        .get("name_template")
        .and_then(|t| t.as_str())
        .unwrap_or(FLEXCOLOR_TEMPLATE);
    p.migrate(old);
    p
}

/// Whether exports are linked to their scan (round-trip editing): `link_exports` in
/// `settings.json`, off when missing or unreadable.
pub fn link_exports(bytes: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(bytes)
        .ok()
        .and_then(|v| v.get("link_exports").and_then(|b| b.as_bool()))
        .unwrap_or(false)
}

/// Whether the scanner's serial number may go into files: `include_serial` in `settings.json`,
/// on when missing (the app's default), off when the file says so.
pub fn include_serial(bytes: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(bytes)
        .ok()
        .and_then(|v| v.get("include_serial").and_then(|b| b.as_bool()))
        .unwrap_or(true)
}

/// What an export does, as chosen in the app's Settings: the one set of choices the app and
/// `flexctl` both start from. The app fills it from its Settings; `flexctl` loads it from
/// `settings.json` and then applies the flags the user passed. The defaults are the app's own
/// (and equal what `flexctl` did before it read the file).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportSettings {
    /// Format, depth, quality, size, sharpening, DNG content, GPS and credit.
    pub spec: ExportSpec,
    /// How 16-bit samples become 8-bit ones.
    pub rounding: Rounding8,
    /// Deflate-compress TIFFs.
    pub compress: bool,
    /// RGB output space.
    pub space: OutputSpace,
    /// Gray output space.
    pub gray: GrayOutput,
    /// Link exports to their scan (round-trip editing).
    pub link: bool,
    /// JPEG Huffman tables made for the picture (`ExportOptions::optimize_jpeg`): the app's
    /// performance profile sets it (Reduced streams the standard tables).
    pub optimize_jpeg: bool,
}

impl Default for ExportSettings {
    fn default() -> Self {
        let o = ExportOptions::default();
        let c = ColorOptions::default();
        ExportSettings {
            spec: ExportSpec::default(),
            rounding: o.rounding,
            compress: o.compress,
            space: c.rgb,
            gray: c.gray,
            link: false,
            optimize_jpeg: o.optimize_jpeg,
        }
    }
}

impl ExportSettings {
    /// Reads the export settings from the bytes of `settings.json`. Each field that is missing or
    /// unreadable keeps its default; custom output profiles are looked up in `config`.
    pub fn from_bytes(bytes: &[u8], config: &ConfigDir) -> ExportSettings {
        let v: serde_json::Value = serde_json::from_slice(bytes).unwrap_or_default();
        let d = ExportSettings::default();
        fn get<T: serde::de::DeserializeOwned>(v: &serde_json::Value, k: &str, d: T) -> T {
            v.get(k)
                .and_then(|x| serde_json::from_value(x.clone()).ok())
                .unwrap_or(d)
        }
        let (space, gray) = resolve_output_profiles(
            get(&v, "output_space", d.space),
            get(&v, "gray_output", d.gray),
            config,
        );
        ExportSettings {
            spec: get(&v, "export", d.spec),
            rounding: get(&v, "export_rounding", d.rounding),
            compress: get(&v, "compress_exports", d.compress),
            space,
            gray,
            link: link_exports(bytes),
            optimize_jpeg: optimize_jpeg(&v, d.optimize_jpeg),
        }
    }

    /// The export settings in `config`'s `settings.json`; the defaults when there is none.
    pub fn load(config: &ConfigDir) -> ExportSettings {
        ExportSettings::from_bytes(
            &std::fs::read(config.settings()).unwrap_or_default(),
            config,
        )
    }

    /// The options of a TIFF or other export. `input` is the scanner profile (`None` finds one).
    pub fn options(&self, input: Option<Arc<InputProfile>>) -> ExportOptions {
        ExportOptions {
            rounding: self.rounding,
            compress: self.compress,
            color: Some(ColorOptions {
                rgb: self.space,
                gray: self.gray,
                input,
            }),
            optimize_jpeg: self.optimize_jpeg,
        }
    }
}

/// Whether JPEG exports get tables made for the picture: the performance profile's `jpeg` level
/// in `settings.json` (`"Reduced"` turns it off; the app settles Auto to a level before it saves),
/// `default` when missing or unreadable.
fn optimize_jpeg(v: &serde_json::Value, default: bool) -> bool {
    match v
        .get("performance")
        .and_then(|p| p.get("jpeg"))
        .and_then(|j| j.as_str())
    {
        Some("Reduced") => false,
        Some("Full") => true,
        _ => default,
    }
}

/// Loads the saved output profiles again: a custom choice in the settings file names a profile by
/// a number that only lasts for one run, so it is looked up from the copy in the config folder
/// (the default space when that fails).
pub fn resolve_output_profiles(
    rgb: OutputSpace,
    gray: GrayOutput,
    config: &ConfigDir,
) -> (OutputSpace, GrayOutput) {
    let rgb = match rgb {
        OutputSpace::Custom(_) => OutputSpace::custom(&config.output_profile(false))
            .unwrap_or_else(|e| {
                log::warn!("output profile: {e}");
                OutputSpace::default()
            }),
        o => o,
    };
    let gray = match gray {
        GrayOutput::Custom(_) => {
            GrayOutput::custom(&config.output_profile(true)).unwrap_or_else(|e| {
                log::warn!("gray output profile: {e}");
                GrayOutput::default()
            })
        }
        g => g,
    };
    (rgb, gray)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flexdrum_imaging::naming::MIGRATED;

    #[test]
    fn presets_migrate_from_an_old_file_and_round_trip_a_current_one() {
        // A settings file from before presets: its template becomes "Default".
        let old = br#"{"name_template":"scan-{n}/{dpi}","output_dir":null}"#;
        let p = name_presets(old);
        assert_eq!(p.version, NamePresets::VERSION);
        assert_eq!(p.scan_preset().name, MIGRATED);
        assert_eq!(p.scan_preset().template, "scan-{n}_{dpi}");
        assert_eq!(p.export_preset().name, "Document name");
        // No settings file at all: FlexColor's template.
        assert_eq!(name_presets(b"").scan_preset().template, "{frame} {n}");
        // A current file round-trips.
        let mut q = p.clone();
        q.scans = "Roll and frame".into();
        let json = serde_json::json!({ "name_presets": q, "name_template": "ignored" });
        assert_eq!(name_presets(json.to_string().as_bytes()), q);
    }

    #[test]
    fn linking_exports_is_off_unless_the_file_says_so() {
        assert!(!link_exports(b""));
        assert!(!link_exports(br#"{"output_dir":null}"#));
        assert!(!link_exports(br#"{"link_exports":false}"#));
        assert!(link_exports(br#"{"link_exports":true}"#));
    }

    #[test]
    fn the_serial_goes_into_files_unless_the_file_says_not() {
        assert!(include_serial(b""));
        assert!(include_serial(br#"{"output_dir":null}"#));
        assert!(!include_serial(br#"{"include_serial":false}"#));
    }

    #[test]
    fn a_sample_settings_file_loads_its_user_presets() {
        let sample = br#"{
            "output_dir": null,
            "name_template": "{frame} {n}",
            "name_presets": {
                "version": 1,
                "user": [{"name": "Mine", "template": "{roll}-{seq:3}", "conflict": "counter"}],
                "scans": "Mine",
                "exports": "Document name"
            }
        }"#;
        let p = name_presets(sample);
        assert_eq!(p.scan_preset().name, "Mine");
        assert_eq!(p.get("mine").unwrap().template, "{roll}-{seq:3}");
    }

    #[test]
    fn no_settings_file_gives_the_defaults_every_export_started_from() {
        let d = ExportSettings::default();
        let none = ExportSettings::from_bytes(b"", &ConfigDir::at("/nonexistent"));
        assert_eq!(none, d);
        assert_eq!(d.spec, ExportSpec::default());
        // `options` with no input is what `ExportOptions::default()` was.
        assert_eq!(d.options(None), ExportOptions::default());
        assert!(!d.link);
    }

    #[test]
    fn export_settings_read_the_apps_fields_and_keep_defaults_for_the_rest() {
        let json = serde_json::json!({
            "export": { "format": "Jpeg", "quality": 70, "long_edge": 2048 },
            "export_rounding": "Dither",
            "compress_exports": false,
            "output_space": "Srgb",
            "link_exports": true,
            // A wrong type is ignored, not fatal.
            "gray_output": 7,
        });
        let s = ExportSettings::from_bytes(json.to_string().as_bytes(), &ConfigDir::at("/x"));
        assert_eq!(s.spec.format, flexdrum_imaging::export::Format::Jpeg);
        assert_eq!((s.spec.quality, s.spec.long_edge), (70, Some(2048)));
        assert_eq!(s.spec.bits, ExportSpec::default().bits);
        assert_eq!(s.rounding, Rounding8::Dither);
        assert!(!s.compress && s.link);
        assert_eq!(
            (s.space, s.gray),
            (OutputSpace::Srgb, GrayOutput::default())
        );
    }

    /// The performance profile's JPEG level reaches the options, so the app and flexctl write the
    /// same JPEG from the same file (#471).
    #[test]
    fn the_performance_profiles_jpeg_level_sets_the_jpeg_tables() {
        let cfg = ConfigDir::at("/x");
        let read = |json: serde_json::Value| {
            ExportSettings::from_bytes(json.to_string().as_bytes(), &cfg).options(None)
        };
        let reduced =
            serde_json::json!({ "performance": { "profile": "Reduced", "jpeg": "Reduced" } });
        assert!(!read(reduced).optimize_jpeg);
        let full = serde_json::json!({ "performance": { "profile": "Custom", "jpeg": "Full" } });
        assert!(read(full).optimize_jpeg);
        // Missing or unreadable: the default, tables made for the picture.
        assert!(read(serde_json::json!({ "performance": { "jpeg": 3 } })).optimize_jpeg);
        assert!(read(serde_json::json!({})).optimize_jpeg);
    }

    #[test]
    fn export_settings_load_from_a_config_folder() {
        let dir = std::env::temp_dir().join(format!("flexdrum-es-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = ConfigDir::at(&dir);
        assert_eq!(ExportSettings::load(&cfg), ExportSettings::default());
        std::fs::write(cfg.settings(), br#"{"output_space":"ProPhoto"}"#).unwrap();
        assert_eq!(ExportSettings::load(&cfg).space, OutputSpace::ProPhoto);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
