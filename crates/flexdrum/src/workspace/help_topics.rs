//! Help topics made from the code: the keyboard shortcuts (from the shipped shortcut set) and one
//! topic for each Settings pane (from the Settings search index and the rows' info cards). The
//! topics are checked in under `docs/help/` like the hand-written ones, so the website shows them
//! too; a test fails when one is out of date, and writes them again with
//! `FLEXDRUM_WRITE_HELP=1 cargo test -p flexdrum --lib help_topics`.

use super::prefs::SettingsPane;

/// The file name (without `.md`) of the topic for a Settings pane. Shortcuts has the
/// keyboard shortcuts topic.
pub(super) fn settings_topic_id(pane: SettingsPane) -> &'static str {
    match pane {
        SettingsPane::Connect => "settings-connect",
        SettingsPane::Scan => "settings-scan",
        SettingsPane::View => "settings-view",
        SettingsPane::Color => "settings-color",
        SettingsPane::Export => "settings-export",
        SettingsPane::ScannerCare => "settings-scannercare",
        SettingsPane::Application => "settings-application",
        SettingsPane::Notifications => "settings-notifications",
        SettingsPane::Shortcuts => "shortcuts",
        SettingsPane::Developer => "settings-developer",
    }
}

/// The generator runs in the test that checks the files, never in the app.
#[cfg(test)]
mod generate {
    use std::collections::HashMap;

    use super::settings_topic_id;
    use crate::i18n::LOADER;
    use crate::workspace::menus::menu_title;
    use crate::workspace::prefs::SettingsPane;
    use crate::workspace::prefs::search::{INDEX, Kind, MACOS_ONLY};
    use crate::workspace::shortcuts::{self, GROUPS};

    /// Every generated topic: (file name without `.md`, the file's text).
    pub(super) fn generated() -> Vec<(String, String)> {
        let mut out = vec![("shortcuts".to_string(), shortcuts_topic())];
        for (n, pane) in SettingsPane::ALL.into_iter().enumerate() {
            if let Some(text) = settings_topic(pane, n) {
                out.push((settings_topic_id(pane).to_string(), text));
            }
        }
        out
    }

    /// The front matter every generated topic starts with.
    fn header(
        title: &str,
        description: &str,
        section: &str,
        order: usize,
        elements: &str,
    ) -> String {
        let mut s = format!(
            "---\ntitle: {title}\ndescription: {description}\nsection: {section}\norder: {order}\n"
        );
        if !elements.is_empty() {
            s += &format!("elements: {elements}\n");
        }
        s + "---\n"
    }

    /// The keyboard shortcuts topic: each menu's actions with their keys on macOS and on Windows and
    /// Linux, in menu order.
    fn shortcuts_topic() -> String {
        let (mac_binds, other_binds) = (
            shortcuts::defaults_for(true),
            shortcuts::defaults_for(false),
        );
        let mut s = header(
            "Keyboard shortcuts",
            "All the keyboard shortcuts, and how to change them.",
            "scanners-help",
            30,
            "",
        );
        s += "**Help > Keyboard Shortcuts** shows the shortcuts in the app. To find a shortcut, \
          type part of its name, its menu or its keys in the search field. To change a shortcut, \
          click **Customize...**, which opens **Settings > Shortcuts**. This list shows the \
          shortcuts that Flexdrum starts with.\n\n\
          On macOS, ⌘ is the Command key, ⌥ is the Option key and ⇧ is the Shift key.\n";
        for group in GROUPS {
            let mut lines = Vec::new();
            for (_, action, label) in shortcuts::ACTIONS.iter().filter(|(g, ..)| g == group) {
                let shown = |binds: &[shortcuts::Bind], mac: bool| {
                    binds
                        .iter()
                        .filter(|b| b.action == *action)
                        .map(|b| format!("`{}`", shortcuts::display_for(&b.keys, mac)))
                        .collect::<Vec<_>>()
                        .join(" or ")
                };
                let (mac, other) = (shown(&mac_binds, true), shown(&other_binds, false));
                let label = plain_label(label);
                lines.push(if mac == other {
                    if mac.is_empty() {
                        continue;
                    }
                    format!("- **{label}**: {mac}")
                } else if other.is_empty() {
                    format!("- **{label}**: {mac} on macOS")
                } else if mac.is_empty() {
                    format!("- **{label}**: {other} on Windows and Linux")
                } else {
                    format!("- **{label}**: {mac} on macOS, {other} on Windows and Linux")
                });
            }
            if !lines.is_empty() {
                s += &format!("\n## {}\n\n{}\n", menu_title(group), lines.join("\n"));
            }
        }
        // Back, Forward and Find are fixed keys of the help panel, not in the shortcut editor.
        let nav = |mac: bool| {
            let (back, forward, find) = super::super::help_panel::help_nav_keys(mac);
            [back, forward, find].map(|k| {
                let k = shortcuts::normalize_for(k, mac).expect("help keys read");
                format!("`{}`", shortcuts::display_for(&k, mac))
            })
        };
        let (m, o) = (nav(true), nav(false));
        s += &format!(
            "\n## In help\n\n\
             These keys work while help has the focus. You cannot change them.\n\n\
             - **Go back**: {} on macOS, {} on Windows and Linux\n\
             - **Go forward**: {} on macOS, {} on Windows and Linux\n\
             - **Find in help**: {} on macOS, {} on Windows and Linux\n",
            m[0], o[0], m[1], o[1], m[2], o[2]
        );
        s
    }

    /// A menu label without the dots that tell that a dialog opens.
    fn plain_label(label: &str) -> &str {
        label
            .trim_end_matches('\u{2026}')
            .trim_end_matches("...")
            .trim()
    }

    /// A Settings message's info card, as plain text for a topic.
    fn info(id: &str) -> Option<String> {
        for attr in ["info", "tooltip"] {
            if LOADER.has_attr(id, attr) {
                // One card names the screen's refresh rate (`$hz`), which a topic cannot know.
                let args = HashMap::from([("hz", "".into())]);
                let text = LOADER
                    .get_attr_args_concrete(id, attr, args)
                    .replace(['\u{2068}', '\u{2069}'], "")
                    .replace(",  Hz.", ".");
                let text = text.split("\n\n").collect::<Vec<_>>().join(" ");
                return Some(text.split_whitespace().collect::<Vec<_>>().join(" "));
            }
        }
        None
    }

    /// The topic for one Settings pane: its groups as headings, each row with its info card. None
    /// for a pane with no rows in the index (Shortcuts has a topic of its own).
    fn settings_topic(pane: SettingsPane, n: usize) -> Option<String> {
        let rows: Vec<_> = INDEX.iter().filter(|(p, ..)| *p == pane).collect();
        if !rows.iter().any(|(_, kind, _)| *kind == Kind::Row) {
            return None;
        }
        let name = pane.label();
        let mut s = header(
            &format!("Settings: {name}"),
            &format!("What each setting in the {name} pane does."),
            "settings",
            // After the hand-written Settings topics.
            100 + n,
            "",
        );
        s += &format!("Go to **Settings > {name}**.\n");
        for (_, kind, id) in rows {
            let label = LOADER.get(id);
            match kind {
                Kind::Group => s += &format!("\n## {label}\n\n"),
                Kind::Row => {
                    let only = if MACOS_ONLY.contains(id) {
                        " (macOS only)"
                    } else {
                        ""
                    };
                    s += &match info(id) {
                        Some(text) => format!("- **{label}**{only}: {text}\n"),
                        None => format!("- **{label}**{only}\n"),
                    }
                }
            }
        }
        Some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::generate::generated;

    /// The generated topics in `docs/help/` match what the code makes now. With
    /// `FLEXDRUM_WRITE_HELP=1` the test writes them first.
    #[test]
    fn generated_help_topics_are_current() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/help");
        let write = std::env::var_os("FLEXDRUM_WRITE_HELP").is_some();
        let mut stale = Vec::new();
        for (id, text) in generated() {
            let path = dir.join(format!("{id}.md"));
            if write {
                std::fs::write(&path, &text).unwrap();
            }
            // A Windows checkout can turn the line ends into CRLF.
            let on_disk = std::fs::read_to_string(&path).map(|s| s.replace("\r\n", "\n"));
            if on_disk.ok().as_deref() != Some(text.as_str()) {
                stale.push(id);
            }
        }
        assert!(
            stale.is_empty(),
            "out of date in docs/help: {stale:?}. Run FLEXDRUM_WRITE_HELP=1 cargo test -p \
             flexdrum --lib help_topics, then check the diff"
        );
    }
}
