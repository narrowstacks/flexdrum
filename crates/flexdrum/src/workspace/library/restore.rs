//! Restoring a damaged scan from its backup copy (issue 593): the button beside a file that the
//! archive check reported, and the sheet that asks first. `flexdrum_library` does the work.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use flexdrum_library::{Error, FixityStatus, Restored};
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::*;

use super::super::Sheet;
use super::super::status::outcome;
use super::{
    ButtonKind, ButtonSize, IconName, TextRole, TextRoleExt, Workspace, button, icon, palette, tid,
};
use crate::doc::Kind;
use crate::t;
use crate::widgets::status::Status;

/// The file that the sheet asks about.
struct Ask {
    file: i64,
    path: PathBuf,
    status: FixityStatus,
    /// The backup copy to use.
    copy: PathBuf,
}

#[derive(Default)]
pub(super) struct RestoreUi {
    ask: Option<Ask>,
    pub(super) files: FileUse,
}

/// Which files something reads in the background, and which one is being restored: never both
/// for one file. A reader that ended after the restore would show the damaged pixels, and a
/// save would write them back.
#[derive(Clone, Default)]
pub(in crate::workspace) struct FileUse(Arc<Mutex<HashMap<PathBuf, Use>>>);

#[derive(Clone, Copy, PartialEq)]
enum Use {
    Readers(usize),
    Restore,
}

/// Ends the use of a file when it is dropped.
pub(in crate::workspace) struct InUse {
    files: FileUse,
    path: PathBuf,
}

impl InUse {
    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

impl FileUse {
    fn map(&self) -> MutexGuard<'_, HashMap<PathBuf, Use>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Marks `path` as read until the result is dropped; None while it is being restored.
    pub(in crate::workspace) fn read(&self, path: &Path) -> Option<InUse> {
        self.take(path, |now| match now {
            None => Some(Use::Readers(1)),
            Some(Use::Readers(n)) => Some(Use::Readers(n + 1)),
            Some(Use::Restore) => None,
        })
    }

    /// Marks `path` as being restored; None while it is in use.
    fn restore(&self, path: &Path) -> Option<InUse> {
        self.take(path, |now| now.is_none().then_some(Use::Restore))
    }

    fn take(&self, path: &Path, next: impl FnOnce(Option<Use>) -> Option<Use>) -> Option<InUse> {
        let path = flexdrum_library::paths::canonical(path);
        let mut map = self.map();
        let now = next(map.get(&path).copied())?;
        map.insert(path.clone(), now);
        drop(map);
        Some(InUse {
            files: self.clone(),
            path,
        })
    }

    fn restoring(&self) -> bool {
        self.map().values().any(|u| *u == Use::Restore)
    }
}

impl Drop for InUse {
    fn drop(&mut self) {
        let mut map = self.files.map();
        match map.get_mut(&self.path) {
            Some(Use::Readers(n)) if *n > 1 => *n -= 1,
            _ => {
                map.remove(&self.path);
            }
        }
    }
}

fn name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl Workspace {
    /// The button that asks to restore `file`, when the library knows a good copy of it.
    /// `small`: with an icon only, for the list of problems.
    pub(super) fn restore_button(
        &self,
        id: SharedString,
        file: i64,
        status: FixityStatus,
        copies: i64,
        small: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !status.can_restore() || copies == 0 {
            return None;
        }
        let size = if small {
            ButtonSize::XSmall
        } else {
            ButtonSize::Small
        };
        let mut b = button(id.clone(), ButtonKind::Ghost, size, cx)
            .icon(icon(IconName::HardDriveDownload))
            .tooltip(t!("library-restore-tip"))
            .disabled(self.library.busy.is_some())
            .on_click(cx.listener(move |this, _, _, cx| this.ask_restore(file, cx)));
        if !small {
            b = b.label(t!("library-restore-backup"));
        }
        Some(tid(id, b).into_any_element())
    }

    /// Looks for the copy to use, off the main thread (a disk that sleeps answers late), then
    /// asks.
    fn ask_restore(&mut self, file: i64, cx: &mut Context<Self>) {
        let Some(lib) = self.library.lib.clone() else {
            return;
        };
        let Some(problem) = self.library.problems.iter().find(|p| p.file_id == file) else {
            return;
        };
        let (path, status) = (problem.path.clone(), problem.status);
        if !status.can_restore() {
            return;
        }
        if self.shows_file(&path) {
            self.tell_warning(t!("status-library-restore-open", name = name(&path)));
            cx.notify();
            return;
        }
        cx.spawn(async move |this, cx| {
            let copies = cx
                .background_executor()
                .spawn(async move {
                    let mut all = lib.backup_copies(file)?;
                    all.retain(|p| p.is_file());
                    Ok::<_, Error>(all)
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                match copies.map(|all| all.into_iter().next()) {
                    Ok(Some(copy)) => {
                        w.library.restore.ask = Some(Ask {
                            file,
                            path,
                            status,
                            copy,
                        });
                        w.sheet = Some(Sheet::RestoreScan);
                    }
                    Ok(None) => {
                        w.tell_warning(t!("status-library-restore-no-copy", name = name(&path)));
                    }
                    Err(e) => w.tell_failed(t!("status-library-error", error = e.to_string())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A document of `path` is open.
    fn shows_file(&self, path: &Path) -> bool {
        self.docs.iter().any(|d| {
            matches!(d.kind(), Kind::Scan { path: Some(p) }
                if flexdrum_library::paths::canonical(p) == path)
        })
    }

    /// Marks `path` as read until the result is dropped. None while it is being restored; the
    /// status line then says why it does not open.
    pub(in crate::workspace) fn read_file(
        &mut self,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> Option<InUse> {
        let held = self.library.restore.files.read(path);
        if held.is_none() {
            self.status = t!("status-library-restore-wait", name = name(path));
            cx.notify();
        }
        held
    }

    /// Whether a restore runs.
    pub(in crate::workspace) fn restoring(&self) -> bool {
        self.library.restore.files.restoring()
    }

    /// Stops a restore that runs, before the application quits: it then removes its temporary
    /// file.
    pub(in crate::workspace) fn stop_restore(&self) {
        if let Some(c) = self
            .library
            .check_cancel
            .as_ref()
            .filter(|_| self.restoring())
        {
            c.store(true, Ordering::Relaxed);
        }
    }

    fn run_restore(&mut self, cx: &mut Context<Self>) {
        let (Some(lib), Some(ask)) = (self.library.lib.clone(), self.library.restore.ask.take())
        else {
            return;
        };
        // Another archive task, or an import, possibly started while the sheet was open.
        if self.library.busy.is_some() {
            return;
        }
        if self.shows_file(&ask.path) {
            self.tell_warning(t!("status-library-restore-open", name = name(&ask.path)));
            cx.notify();
            return;
        }
        let Some(held) = self.library.restore.files.restore(&ask.path) else {
            self.tell_warning(t!("status-library-restore-in-use", name = name(&ask.path)));
            cx.notify();
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let ui = &mut self.library;
        ui.check_cancel = Some(cancel.clone());
        ui.busy = Some(t!("library-restoring", name = name(&ask.path)));
        // Its Stop button is there.
        ui.archive_open = true;
        let cache = ui.cache.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let file = ask.file;
            let done = cx
                .background_executor()
                .spawn(async move { lib.restore_from_backup(file, &cache, &cancel) })
                .await;
            let _ = this.update(cx, |w, cx| {
                w.library.busy = None;
                w.library.check_cancel = None;
                drop(held);
                w.forget_pictures(file);
                let name = name(&ask.path);
                let mark = match &done {
                    Err(Error::NoGoodCopy(_)) => Status::Warn,
                    Ok(Restored::Cancelled) => Status::Off,
                    r => outcome(r),
                };
                w.status = match done {
                    Ok(Restored::Replaced { kept, .. }) => t!(
                        "status-library-restored",
                        name = name,
                        kept = self::name(&kept)
                    ),
                    Ok(Restored::AlreadyGood) => {
                        t!("status-library-restore-not-needed", name = name)
                    }
                    Ok(Restored::Cancelled) => t!("status-library-restore-stopped", name = name),
                    Err(Error::NoGoodCopy(tried)) => {
                        log::warn!("restore of {}: {}", ask.path.display(), tried.join(", "));
                        t!("status-library-restore-no-copy", name = name)
                    }
                    Err(e) => t!(
                        "status-library-restore-failed",
                        name = name,
                        error = e.to_string()
                    ),
                };
                w.mark_status(mark);
                w.refresh_library(cx);
            });
        })
        .detach();
    }

    /// Drops the pictures in memory that were possibly made from the damaged file, and has a
    /// survey ask for those that it could not read during the restore.
    fn forget_pictures(&mut self, file: i64) {
        let scans: Vec<i64> = (self.library.results.iter())
            .filter(|r| r.file_id == file)
            .map(|r| r.id)
            .collect();
        for scan in scans {
            self.library.forget_thumb(scan);
        }
        if let Some(s) = &mut self.library.survey {
            s.forget_all();
        }
    }

    /// The sheet that asks before a restore: which file, from which copy, and what happens to
    /// the file that is there now.
    pub(in crate::workspace) fn restore_sheet(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let Some(ask) = &self.library.restore.ask else {
            return div();
        };
        let line = |label: String, value: String| {
            div()
                .v_flex()
                .text_role(TextRole::Caption, cx)
                .child(div().text_color(p.muted).child(label))
                .child(div().whitespace_normal().child(value))
        };
        div()
            .v_flex()
            .gap_2()
            .pt_2()
            .child(
                div()
                    .text_role(TextRole::Body, cx)
                    .child(t!("library-restore-ask", name = name(&ask.path))),
            )
            .child(line(
                crate::labels::fixity(ask.status),
                ask.path.display().to_string(),
            ))
            .child(line(
                t!("library-restore-copy"),
                ask.copy.display().to_string(),
            ))
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(t!("library-restore-kept")),
            )
            .child(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(tid(
                        "restore-cancel",
                        button(
                            "restore-cancel",
                            ButtonKind::Secondary,
                            ButtonSize::Small,
                            cx,
                        )
                        .label(t!("export-cancel"))
                        .on_click(cx.listener(|this, _, window, cx| this.close_sheet(window, cx))),
                    ))
                    .child(tid(
                        "restore-run",
                        button("restore-run", ButtonKind::Primary, ButtonSize::Small, cx)
                            .label(t!("library-restore-run"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_sheet(window, cx);
                                this.run_restore(cx);
                            })),
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{FileUse, Path};

    #[test]
    fn a_file_is_read_or_restored_never_both() {
        let files = FileUse::default();
        let (a, b) = (Path::new("a.fff"), Path::new("b.fff"));
        let first = files.read(a).unwrap();
        let second = files.read(a).unwrap();
        drop(first);
        assert!(files.restore(a).is_none(), "one reader is left");
        drop(second);
        let held = files.restore(a).unwrap();
        assert!(files.restoring());
        assert!(files.read(a).is_none() && files.restore(a).is_none());
        assert!(files.read(b).is_some(), "another file is free");
        drop(held);
        assert!(!files.restoring());
        assert!(files.read(a).is_some());
    }
}
