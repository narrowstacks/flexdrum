//! The window's three modes (issue 684): Scan gets pixels off the film, Library finds and sorts
//! scans, Edit develops them. The toolbar switches between them; a scan keeps running whatever
//! mode is shown.
//!
//! The rules here are plain functions so they test without GPUI.

use super::inspector::InspectorTab;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Mode {
    #[default]
    Scan,
    Library,
    Edit,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Scan, Mode::Library, Mode::Edit];

    /// Stable id for test ids and actions; never shown.
    pub fn id(self) -> &'static str {
        match self {
            Mode::Scan => "scan",
            Mode::Library => "library",
            Mode::Edit => "edit",
        }
    }

    pub fn label(self) -> String {
        match self {
            Mode::Scan => crate::t!("toolbar-mode-scan"),
            Mode::Library => crate::t!("toolbar-mode-library"),
            Mode::Edit => crate::t!("toolbar-mode-edit"),
        }
    }

    /// The viewer, filmstrip and inspector show (not the Library grid).
    pub fn shows_viewer(self) -> bool {
        self != Mode::Library
    }

    /// The inspector tabs this mode shows: none in Scan (the scan controls only), Develop, Info
    /// and History in Edit.
    pub fn inspector_tabs(self) -> &'static [InspectorTab] {
        match self {
            Mode::Scan | Mode::Library => &[],
            Mode::Edit => &[
                InspectorTab::Develop,
                InspectorTab::Info,
                InspectorTab::History,
            ],
        }
    }

    /// The inspector content to show for the tab last chosen (`saved`).
    pub fn inspector_tab(self, saved: InspectorTab) -> InspectorTab {
        match self {
            Mode::Scan | Mode::Library => InspectorTab::Scan,
            Mode::Edit if saved == InspectorTab::Scan => InspectorTab::Develop,
            Mode::Edit => saved,
        }
    }

    /// Preview and Scan sit under the inspector.
    pub fn shows_scan_footer(self) -> bool {
        self == Mode::Scan
    }

    /// The inspector has the History tab.
    pub fn shows_history(self) -> bool {
        self.inspector_tabs().contains(&InspectorTab::History)
    }
}

/// The mode a document opens in when the user opens it (Library, File > Open, a drop, the OS):
/// Edit. A preview or scan from the scanner leaves the mode as it is, so a batch that finishes
/// never moves the user.
pub const OPENED: Mode = Mode::Edit;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_shows_only_scan_controls() {
        assert!(Mode::Scan.inspector_tabs().is_empty());
        assert_eq!(
            Mode::Scan.inspector_tab(InspectorTab::Develop),
            InspectorTab::Scan
        );
        assert!(Mode::Scan.shows_scan_footer());
        assert!(!Mode::Scan.shows_history());
    }

    #[test]
    fn edit_shows_develop_info_and_history() {
        assert_eq!(
            Mode::Edit.inspector_tabs(),
            &[
                InspectorTab::Develop,
                InspectorTab::Info,
                InspectorTab::History
            ]
        );
        assert_eq!(
            Mode::Edit.inspector_tab(InspectorTab::Scan),
            InspectorTab::Develop
        );
        assert_eq!(
            Mode::Edit.inspector_tab(InspectorTab::Info),
            InspectorTab::Info
        );
        assert!(!Mode::Edit.shows_scan_footer());
        assert!(Mode::Edit.shows_history());
    }
}
