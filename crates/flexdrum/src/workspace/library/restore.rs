//! Restoring a damaged scan from its backup copy (issue 593): the button beside a file that the
//! archive check reported, and the sheet that asks first. `flexdrum_library` does the work.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use flexdrum_library::{Error, FixityStatus, Restored};
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::*;

use super::super::Sheet;
use super::{
    ButtonKind, ButtonSize, IconName, TextRole, TextRoleExt, Workspace, button, icon, palette, tid,
};
use crate::doc::Kind;
use crate::t;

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
    /// The file being restored. It cannot be opened until then: the window would show, and
    /// possibly save, the damaged pixels.
    running: Option<PathBuf>,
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
        if self.shows_file(&path) {
            self.status = t!("status-library-restore-open", name = name(&path));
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
                        w.status = t!("status-library-restore-no-copy", name = name(&path));
                    }
                    Err(e) => w.status = t!("status-library-error", error = e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// `path` is open in a window tab, or opens now.
    fn shows_file(&self, path: &Path) -> bool {
        let opening = |r: &&flexdrum_library::ScanRow| self.library.opening.contains_key(&r.id);
        self.docs.iter().any(|d| {
            matches!(d.kind(), Kind::Scan { path: Some(p) }
                if flexdrum_library::paths::canonical(p) == path)
        }) || (self.library.results.iter())
            .filter(opening)
            .any(|r| r.path == path)
    }

    /// Whether `path` is being restored; the status line then says why it does not open.
    pub(in crate::workspace) fn blocked_by_restore(
        &mut self,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> bool {
        let blocked = (self.library.restore.running.as_ref())
            .is_some_and(|r| *r == flexdrum_library::paths::canonical(path));
        if blocked {
            self.status = t!("status-library-restore-wait", name = name(path));
            cx.notify();
        }
        blocked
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
            self.status = t!("status-library-restore-open", name = name(&ask.path));
            cx.notify();
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let ui = &mut self.library;
        ui.check_cancel = Some(cancel.clone());
        ui.busy = Some(t!("library-restoring", name = name(&ask.path)));
        ui.restore.running = Some(ask.path.clone());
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
                w.library.restore.running = None;
                let name = name(&ask.path);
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
                w.refresh_library(cx);
            });
        })
        .detach();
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
