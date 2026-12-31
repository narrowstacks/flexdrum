//! Opening a saved file in another application (FlexColor's "Open final scan using").

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui_kit::*;

use super::Workspace;
use crate::doc::Kind;

#[derive(Default)]
pub(super) struct OpenState {
    /// The last export written for each document.
    exports: HashMap<u64, PathBuf>,
    /// The harness: record the request instead of starting a program.
    pub(super) record_only: bool,
    log: Vec<String>,
}

impl Workspace {
    /// The harness: record opens instead of starting applications.
    pub fn record_opens(&mut self) {
        self.open_app.record_only = true;
    }

    /// An export of document `id` was written to `path`.
    pub(super) fn exported(&mut self, id: u64, path: &Path, cx: &mut Context<Self>) {
        self.open_app.exports.insert(id, path.to_path_buf());
        if self.settings.open_after_export {
            self.open_in_app(path, cx);
        }
    }

    /// The file File > Open in App opens for the selected document: its last export, else the
    /// scan file it was opened from or saved to.
    pub(super) fn openable_file(&self) -> Option<PathBuf> {
        let d = &self.docs[self.selected?];
        let export = self.open_app.exports.get(&d.id).filter(|p| p.exists());
        export
            .cloned()
            .or_else(|| match d.kind() {
                Kind::Scan { path: Some(p) } => Some(p.clone()),
                _ => None,
            })
            .filter(|p| p.exists() || self.open_app.record_only)
    }

    pub(super) fn open_selected_in_app(&mut self, cx: &mut Context<Self>) {
        match self.openable_file() {
            Some(p) => self.open_in_app(&p, cx),
            None => {
                self.status = crate::t!("open-nothing-saved");
                cx.notify();
            }
        }
    }

    /// Opens `path` in the application chosen in Settings > Export (else its default one).
    pub(super) fn open_in_app(&mut self, path: &Path, cx: &mut Context<Self>) {
        let app = self.settings.open_with.clone();
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        self.status = if self.open_app.record_only {
            self.open_app
                .log
                .push(format!("{name} in {}", app_label(app.as_deref())));
            crate::t!("open-opened", name = name.as_str())
        } else {
            match crate::platform::open_in_app(app.as_deref(), path) {
                Ok(()) => crate::t!(
                    "open-opened-in",
                    name = name.as_str(),
                    app = app_label(app.as_deref())
                ),
                Err(e) => {
                    self.tell_failed(e);
                    cx.notify();
                    return;
                }
            }
        };
        cx.notify();
    }

    /// For the UI tests' state.
    pub(super) fn open_state(&self) -> String {
        let mut out = format!(
            "open in app: app={} after_export={} opened={}\n",
            app_label(self.settings.open_with.as_deref()),
            self.settings.open_after_export,
            self.open_app.log.len(),
        );
        for l in &self.open_app.log {
            out += &format!("  opened {l}\n");
        }
        out
    }
}

fn app_label(app: Option<&Path>) -> String {
    app.map_or_else(
        || "default".to_string(),
        |p| {
            p.file_stem()
                .map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into())
        },
    )
}
