//! Files and folders dragged onto the main window from Finder, Explorer or a file manager. They
//! open like the Open command, or go into the library like its Import button when the library
//! shows. A drop on the macOS Dock icon goes through `open_urls` instead.

use std::path::{Path, PathBuf};

use gpui_kit::*;

use super::Workspace;
use crate::t;
use crate::theme::palette;

/// What to do with the paths of one drop.
#[derive(Debug, Default, PartialEq)]
pub(super) struct DropPlan {
    /// Files for the Open command.
    pub open: Vec<PathBuf>,
    /// Files and folders for the library import.
    pub import: Vec<PathBuf>,
    /// Files that are not scans or exports, and folders with no scans in them.
    pub skipped: usize,
}

/// A file the Open command can read: a 3F, a TIFF, or an export Flexdrum wrote (which opens its
/// source scan; one without the link fails with a clear message, as from Open).
fn openable(p: &Path) -> bool {
    let hidden = (p.file_name().and_then(|n| n.to_str())).is_some_and(|n| n.starts_with('.'));
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or_default();
    !hidden
        && (flexdrum_library::is_scan_file(p)
            || flexdrum_imaging::export::Format::from_extension(ext).is_some())
}

/// The scan files directly in `dir` (not in its subfolders), sorted by name.
fn scans_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<PathBuf> = (entries.flatten().map(|e| e.path()))
        .filter(|p| p.is_file() && flexdrum_library::is_scan_file(p))
        .collect();
    v.sort();
    v
}

/// Sorts the paths of a drop. In the library, scan files and folders go to the import (which
/// looks through subfolders). Elsewhere, files open and a folder opens the scans directly in it.
pub(super) fn plan_drop(paths: &[PathBuf], in_library: bool) -> DropPlan {
    let mut plan = DropPlan::default();
    for p in paths {
        if p.is_dir() {
            if in_library {
                plan.import.push(p.clone());
            } else {
                let found = scans_in(p);
                if found.is_empty() {
                    plan.skipped += 1;
                }
                plan.open.extend(found);
            }
        } else if in_library && flexdrum_library::is_scan_file(p) {
            plan.import.push(p.clone());
        } else if !in_library && openable(p) {
            plan.open.push(p.clone());
        } else {
            plan.skipped += 1;
        }
    }
    plan
}

impl Workspace {
    /// Opens or imports the paths of a drop, and says in the status bar what it did not take.
    pub(super) fn drop_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        self.file_drag = false;
        let plan = plan_drop(paths, self.in_library());
        if !plan.open.is_empty() {
            self.open_paths(plan.open, cx);
        }
        if !plan.import.is_empty() {
            self.library_import(plan.import, cx);
        }
        // After the import's own status, so the skipped count shows; the import's result
        // replaces it when it is done.
        if plan.skipped > 0 {
            self.tell_warning(t!("status-drop-skipped", count = plan.skipped));
        }
        cx.notify();
    }

    /// Watches for files that are dragged over the window, and opens or imports them on release.
    pub(super) fn file_drop_target<E: InteractiveElement>(
        &self,
        body: E,
        cx: &mut Context<Self>,
    ) -> E {
        body.on_drag_move::<ExternalPaths>(cx.listener(|this, _, _, cx| {
            if !this.file_drag {
                this.file_drag = true;
                cx.notify();
            }
        }))
        .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _, cx| {
            this.drop_paths(paths.paths(), cx);
        }))
    }

    /// The highlight over the window while files are dragged over it: an accent outline and a
    /// line that says what a release does. None when no files are dragged.
    pub(super) fn file_drop_layer(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // The drag left the window, or ended on another application.
        if self.file_drag && !cx.has_active_drag() {
            self.file_drag = false;
        }
        if !self.file_drag {
            return None;
        }
        let p = palette(cx);
        let hint = if self.in_library() {
            t!("drop-hint-import")
        } else {
            t!("drop-hint-open")
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .border_2()
                .border_color(p.accent)
                .rounded(px(10.))
                .bg(p.app.opacity(0.45))
                .child(
                    div()
                        .px(px(14.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(p.accent)
                        .text_color(p.accent_fg)
                        .child(hint),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::plan_drop;
    use std::path::{Path, PathBuf};

    fn tempdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("flexdrum-drop-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn touch(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, b"").unwrap();
        p
    }

    #[test]
    fn scans_and_exports_open_and_other_files_are_skipped() {
        let d = tempdir("files");
        let scan = touch(&d, "a.3F");
        let fff = touch(&d, "b.fff");
        let jpg = touch(&d, "b.jpg");
        let txt = touch(&d, "notes.txt");
        let hidden = touch(&d, ".c.fff");
        let plan = plan_drop(
            &[scan.clone(), fff.clone(), jpg.clone(), txt, hidden],
            false,
        );
        assert_eq!(plan.open, vec![scan, fff, jpg]);
        assert!(plan.import.is_empty());
        assert_eq!(plan.skipped, 2);
    }

    #[test]
    fn a_folder_opens_the_scans_directly_in_it() {
        let d = tempdir("folder");
        let b = touch(&d, "b.fff");
        let a = touch(&d, "a.tif");
        touch(&d, "a.jpg");
        std::fs::create_dir(d.join("sub")).unwrap();
        touch(&d.join("sub"), "c.fff");
        let empty = d.join("empty");
        std::fs::create_dir(&empty).unwrap();
        let plan = plan_drop(&[d.clone(), empty], false);
        assert_eq!(plan.open, vec![a, b]);
        assert_eq!(plan.skipped, 1);
    }

    #[test]
    fn in_the_library_scans_and_folders_are_imported() {
        let d = tempdir("library");
        let scan = touch(&d, "a.fff");
        let jpg = touch(&d, "a.jpg");
        let sub = d.join("roll");
        std::fs::create_dir(&sub).unwrap();
        let plan = plan_drop(&[scan.clone(), jpg, sub.clone()], true);
        assert!(plan.open.is_empty());
        assert_eq!(plan.import, vec![scan, sub]);
        assert_eq!(plan.skipped, 1);
    }
}
