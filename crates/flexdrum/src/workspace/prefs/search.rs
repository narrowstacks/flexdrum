//! Settings search: every group title and row label in Settings, by the pane that shows it,
//! and the entries that match what the person types. A match on a row's info card counts too,
//! so a search for a word that only the card explains still finds the row.

use super::model::SettingsPane::{self, *};
use crate::i18n::LOADER;

/// Whether an index entry is a group title or a row label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::workspace) enum Kind {
    Group,
    Row,
}
use Kind::*;

/// Every group title and row label in Settings (message ids), by pane, in pane order.
/// `index_names_every_row_in_the_pane_files` fails when a row is added without an entry here.
pub(in crate::workspace) const INDEX: &[(SettingsPane, Kind, &str)] = &[
    (Connect, Group, "share-title"),
    (Connect, Row, "share-scanner"),
    (Connect, Row, "share-login"),
    (Connect, Row, "share-name"),
    (Connect, Row, "share-pairing"),
    (Connect, Group, "network-title"),
    (Connect, Row, "network-on-lan"),
    (Connect, Row, "network-saved"),
    (Connect, Row, "network-name"),
    (Connect, Row, "network-location"),
    (Connect, Row, "network-host"),
    (Connect, Row, "network-secret"),
    (Connect, Row, "network-pairing-code"),
    (Connect, Row, "network-wake"),
    (Connect, Group, "prefs-scanners-group"),
    (Connect, Row, "prefs-scanners-models"),
    (Connect, Group, "prefs-firmware-group"),
    (Connect, Row, "prefs-scanner-firmware"),
    (Connect, Row, "prefs-host-firmware"),
    (Connect, Group, "prefs-scanner-group-scanner"),
    (Connect, Row, "prefs-scanner-model"),
    (Connect, Row, "prefs-scanner-model-2"),
    (Connect, Row, "prefs-scanner-serial-number"),
    (Connect, Row, "prefs-scanner-connection"),
    (Connect, Row, "prefs-scanner-calibration"),
    (Connect, Row, "prefs-scanner-scanner-counters"),
    (Connect, Row, "prefs-scanner-holders"),
    (Connect, Row, "prefs-scanner-resolutions"),
    (Scan, Group, "prefs-scanning-group-new-documents"),
    (Scan, Row, "prefs-scanning-holder"),
    (Scan, Row, "prefs-scanning-batch"),
    (Scan, Row, "prefs-scanning-photo-engine"),
    (Scan, Group, "prefs-scanning-group-calibration"),
    (Scan, Row, "prefs-scanning-every-scan"),
    (Scan, Row, "prefs-scanning-recalibrate-after-idle"),
    (Scan, Group, "prefs-scanning-group-negatives"),
    (Scan, Row, "prefs-scanning-batch-fit"),
    (Scan, Group, "prefs-scanning-group-frame-detection"),
    (Scan, Row, "prefs-scanning-after-preview"),
    (Scan, Row, "prefs-scanning-keep-film-base"),
    (Scan, Row, "prefs-scanning-skew"),
    (Scan, Group, "prefs-scanning-group-simulator"),
    (Scan, Row, "prefs-scanning-speed"),
    (View, Group, "prefs-viewer-group-image"),
    (View, Row, "prefs-viewer-cache"),
    (View, Row, "prefs-viewer-histogram"),
    (View, Row, "prefs-viewer-clipping"),
    (View, Row, "prefs-viewer-crop"),
    (View, Row, "prefs-viewer-grid"),
    (View, Row, "prefs-viewer-units"),
    (View, Group, "prefs-viewer-group-panels"),
    (View, Row, "prefs-viewer-show"),
    (View, Group, "prefs-viewer-group-live-scan"),
    (View, Row, "prefs-viewer-unscanned-area"),
    (View, Row, "prefs-viewer-effects-quality"),
    (View, Row, "prefs-viewer-frame-rate"),
    (View, Row, "prefs-viewer-scan-line"),
    (Color, Group, "prefs-viewer-group-color"),
    (Color, Row, "prefs-viewer-color-management"),
    (Color, Row, "prefs-viewer-preview-color-accuracy"),
    (Color, Row, "prefs-viewer-display-profile"),
    (Color, Group, "prefs-output-group-color"),
    (Color, Row, "prefs-output-color-space"),
    (Color, Row, "prefs-output-rgb-profile"),
    (Color, Row, "prefs-output-gray-images"),
    (Color, Row, "prefs-output-gray-profile"),
    (Color, Row, "prefs-output-scanner-profile"),
    (Export, Group, "prefs-output-group-files"),
    (Export, Row, "prefs-output-folder"),
    (Export, Row, "prefs-output-3f-files"),
    (Export, Row, "prefs-scanning-3f-files"),
    (Export, Group, "prefs-output-group-file-names"),
    (Export, Row, "names-presets"),
    (Export, Row, "names-name"),
    (Export, Row, "names-template"),
    (Export, Row, "names-if-exists"),
    (Export, Row, "names-next-number"),
    (Export, Group, "prefs-output-group-export"),
    (Export, Row, "prefs-output-format"),
    (Export, Row, "prefs-output-negatives"),
    (Export, Row, "prefs-output-bit-depth"),
    (Export, Row, "prefs-output-quality"),
    (Export, Row, "prefs-output-size-by"),
    (Export, Row, "prefs-output-long-edge"),
    (Export, Row, "prefs-output-long-edge-2"),
    (Export, Row, "prefs-output-long-edge-3"),
    (Export, Row, "prefs-output-resolution"),
    (Export, Row, "prefs-output-8-bit-samples"),
    (Export, Row, "prefs-output-output-sharpening"),
    (Export, Row, "prefs-output-tiff-compression"),
    (Export, Row, "prefs-output-location"),
    (Export, Row, "prefs-output-round-trip-editing"),
    (Export, Row, "prefs-output-open-exports-in"),
    (Export, Row, "prefs-output-after-exporting"),
    (Export, Group, "prefs-output-group-credit"),
    (Export, Row, "prefs-profiles-byline"),
    (Export, Row, "prefs-profiles-copyright"),
    (Export, Row, "prefs-profiles-keywords"),
    (ScannerCare, Group, "prefs-scanner-group-maintenance"),
    (ScannerCare, Row, "prefs-scanner-calibrations"),
    (ScannerCare, Row, "prefs-scanner-problems"),
    (ScannerCare, Row, "prefs-scanner-clean-every"),
    (ScannerCare, Group, "prefs-scanner-group-statistics"),
    (ScannerCare, Group, "prefs-scanner-group-statistics-2"),
    (ScannerCare, Row, "prefs-scanner-period"),
    (ScannerCare, Row, "prefs-scanner-simulator"),
    (ScannerCare, Row, "prefs-scanner-scanning-time"),
    (ScannerCare, Row, "prefs-scanner-passes"),
    (ScannerCare, Row, "prefs-scanner-written"),
    (ScannerCare, Row, "prefs-scanner-per-frame"),
    (ScannerCare, Row, "prefs-scanner-breakdown"),
    (ScannerCare, Row, "prefs-scanner-activity"),
    (Application, Group, "prefs-group-appearance"),
    (Application, Row, "appearance-theme"),
    (Application, Row, "appearance-custom-themes"),
    (Application, Row, "appearance-accent"),
    (Application, Row, "appearance-style"),
    (Application, Row, "appearance-animations"),
    (Application, Row, "appearance-text-size"),
    (Application, Row, "appearance-surround"),
    (Application, Group, "prefs-performance-group-profile"),
    (Application, Row, "prefs-performance-profile"),
    (Application, Group, "prefs-performance-group-what-it-sets"),
    (Application, Row, "prefs-performance-effects-quality"),
    (Application, Row, "prefs-performance-scan-line"),
    (Application, Row, "prefs-performance-preview-color-accuracy"),
    (Application, Group, "prefs-group-downloads"),
    (Application, Row, "prefs-ai-dust"),
    (Application, Row, "prefs-auto-rotate"),
    (Application, Group, "prefs-group-cli"),
    (Application, Row, "prefs-cli"),
    (Application, Group, "prefs-group-help"),
    (Application, Row, "prefs-welcome-guide"),
    (
        Notifications,
        Group,
        "prefs-notifications-group-tell-me-when",
    ),
    (Notifications, Row, "prefs-notifications-batch"),
    (Notifications, Row, "prefs-notifications-failure"),
    (Notifications, Row, "prefs-notifications-stall"),
    (Notifications, Row, "prefs-notifications-stalled-after"),
    (Notifications, Row, "prefs-notifications-disconnect"),
    (Notifications, Row, "prefs-notifications-holder"),
    (Notifications, Group, "prefs-notifications-group-how"),
    (Notifications, Row, "prefs-notifications-window"),
    (Notifications, Row, "prefs-notifications-sound"),
    (Notifications, Row, "prefs-notifications-when-a-batch-ends"),
    (Notifications, Row, "prefs-notifications-dock-icon"),
    (Notifications, Group, "prefs-notifications-group-status"),
    (Developer, Group, "prefs-dev-group-performance"),
    (Developer, Row, "prefs-dev-overlay"),
    (Developer, Row, "prefs-dev-slow-frames"),
    (Developer, Group, "prefs-dev-group-viewer"),
    (Developer, Row, "prefs-dev-tiles"),
    (Developer, Row, "prefs-dev-redraws"),
    (Developer, Group, "prefs-dev-group-log"),
    (Developer, Row, "prefs-dev-level"),
    (Developer, Row, "prefs-dev-detail-for"),
    (Developer, Row, "prefs-dev-scsi"),
    (Developer, Row, "prefs-dev-file"),
    (Developer, Group, "prefs-dev-group-bug-reports"),
    (Developer, Row, "prefs-dev-privacy"),
    (Developer, Row, "prefs-dev-diagnostics"),
    (Developer, Row, "prefs-dev-scanner-state"),
    (Developer, Row, "prefs-dev-recording"),
];

/// The rows that only macOS shows (`platform::MAC`): the search leaves them out elsewhere, and
/// the help topics mark them.
pub(in crate::workspace) const MACOS_ONLY: &[&str] = &["prefs-notifications-dock-icon"];

/// One match: the pane, and the label as Settings shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Hit {
    pub pane: SettingsPane,
    pub kind: Kind,
    pub label: String,
}

/// The most matches listed at once.
const MAX_HITS: usize = 40;

/// The entries whose label, info card or pane name holds every word of `query` (case aside),
/// labels that match first. Pane names alone match too, as the pane's first entry. An empty
/// query matches nothing.
pub(super) fn search(query: &str) -> Vec<Hit> {
    let words: Vec<String> = query.split_whitespace().map(|w| w.to_lowercase()).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let holds = |text: &str| {
        let text = text.to_lowercase();
        words.iter().all(|w| text.contains(w.as_str()))
    };
    let mut on_label = Vec::new();
    let mut elsewhere = Vec::new();
    for pane in SettingsPane::ALL {
        let pane_name = pane.label();
        if holds(&pane_name) {
            on_label.push(Hit {
                pane,
                kind: Group,
                label: pane.title(),
            });
        }
        for &(_, kind, id) in INDEX.iter().filter(|(p, ..)| *p == pane) {
            if !crate::platform::MAC && MACOS_ONLY.contains(&id) {
                continue;
            }
            let label = LOADER.get(id);
            let info = if LOADER.has_attr(id, "info") {
                // The search reads the words only, so a variable gets an empty value (one info
                // card has `$hz`); without it Fluent logs an error on each search.
                let args = std::collections::HashMap::from([("hz", "".into())]);
                LOADER.get_attr_args_concrete(id, "info", args)
            } else {
                String::new()
            };
            let hit = Hit { pane, kind, label };
            if holds(&hit.label) {
                on_label.push(hit);
            } else if holds(&format!("{} {info} {pane_name}", hit.label)) {
                elsewhere.push(hit);
            }
        }
    }
    on_label.extend(elsewhere);
    on_label.dedup();
    on_label.truncate(MAX_HITS);
    on_label
}

#[cfg(test)]
mod tests {
    use super::{INDEX, Kind, search};
    use crate::workspace::prefs::SettingsPane;

    /// The files that build Settings rows, with `pref_row`, `pref_row_info` and `pref_group`.
    const SOURCES: &[&str] = &[
        include_str!("../network.rs"),
        include_str!("../firmware.rs"),
        include_str!("../appearance.rs"),
        include_str!("../names.rs"),
        include_str!("developer.rs"),
        include_str!("notifications.rs"),
        include_str!("output.rs"),
        include_str!("performance.rs"),
        include_str!("profiles.rs"),
        include_str!("scanner.rs"),
        include_str!("scanning.rs"),
        include_str!("viewer.rs"),
        include_str!("mod.rs"),
        include_str!("../ai_dust.rs"),
        include_str!("../auto_rotate.rs"),
        include_str!("../downloads.rs"),
        include_str!("../cli_tool.rs"),
        include_str!("../sharing.rs"),
    ];

    /// The message ids that the sources pass as a row label or a group title.
    fn labels_in_sources() -> Vec<String> {
        let mut out = Vec::new();
        for src in SOURCES {
            for call in ["pref_row(", "pref_row_info(", "pref_group("] {
                for (at, _) in src.match_indices(call) {
                    let rest = src[at + call.len()..].trim_start();
                    let Some(rest) = rest.strip_prefix("&t!(") else {
                        continue;
                    };
                    let rest = rest.trim_start();
                    let Some(rest) = rest.strip_prefix('"') else {
                        continue;
                    };
                    if let Some(end) = rest.find('"') {
                        out.push(rest[..end].to_string());
                    }
                }
            }
        }
        out
    }

    #[test]
    fn index_names_every_row_in_the_pane_files() {
        let found = labels_in_sources();
        assert!(found.len() > 100, "{}", found.len());
        for id in &found {
            assert!(
                INDEX.iter().any(|(_, _, i)| i == id),
                "{id} is a Settings row: add it to search::INDEX"
            );
        }
        for (_, _, id) in INDEX {
            assert!(
                found.iter().any(|f| f == id),
                "{id} is in search::INDEX but no pane shows it"
            );
        }
    }

    #[test]
    fn finds_rows_by_label_info_and_pane() {
        assert!(search("").is_empty());
        assert!(search("   ").is_empty());
        // A label.
        let hits = search("firmware");
        assert!(
            hits.iter()
                .any(|h| h.pane == SettingsPane::Connect && h.kind == Kind::Group),
            "{hits:?}"
        );
        // Case and word order do not matter.
        let hits = search("PROFILE display");
        assert_eq!(hits[0].pane, SettingsPane::Color, "{hits:?}");
        // A word only the info card has: the secret's card says the connection is encrypted.
        let hits = search("encrypted");
        assert!(
            hits.iter().any(|h| h.pane == SettingsPane::Connect),
            "{hits:?}"
        );
        // A pane's name.
        let hits = search("scanner care");
        assert_eq!(hits[0].pane, SettingsPane::ScannerCare, "{hits:?}");
        // Labels that match come before matches in an info card.
        let hits = search("folder");
        assert_eq!(hits[0].label, "Folder", "{hits:?}");
        assert!(search("zzzz-no-such-setting").is_empty());
        // Only macOS shows the Dock icon row.
        assert_eq!(search("dock icon").is_empty(), !crate::platform::MAC);
    }
}
