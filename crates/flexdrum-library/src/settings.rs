//! The part of the app's `settings.json` that other programs read: the file name presets.
//!
//! The app loads the whole file into its own settings type; this is the one place that says where
//! the presets sit in it, so `flexctl` and the app cannot drift apart.

use flexdrum_imaging::naming::{FLEXCOLOR_TEMPLATE, NamePresets};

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
}
