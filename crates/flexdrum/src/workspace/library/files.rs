//! The Library and the files on disk (#592): it follows the imported folders while the app runs
//! ([`flexdrum_library::watch`]), finds one missing file where the user says it is, and takes
//! scans out of the library.

use std::path::PathBuf;

use flexdrum_library::watch::FolderWatch;
use flexdrum_library::{Located, SyncReport};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::super::status::outcome;
use super::{
    ButtonKind, ButtonSize, IconName, PickKind, TextRole, TextRoleExt, Workspace, button, clock,
    icon, palette, pick_path, section_header, tid,
};
use crate::doc::Kind;
use crate::t;
use crate::widgets::status::{Status, status_caption};
use crate::workspace::Sheet;
use crate::workspace::help_panel::help_area;

/// What the Library knows of the folders it follows.
#[derive(Default)]
pub(super) struct FilesUi {
    watch: Option<FolderWatch>,
    /// The imported folders, as the last refresh read them.
    pub(super) folders: Vec<PathBuf>,
    /// They show under their line in the sidebar. Closed at start.
    open: bool,
    /// The scans that the Remove from Library sheet asks about.
    removing: Vec<i64>,
}

/// What a report of the folder watcher says in the status bar; nothing when files only went
/// away (the sidebar counts those) or came back.
fn sync_status(r: &SyncReport) -> Option<String> {
    let (added, moved) = (r.added.len(), r.relinked.len());
    match (added, moved) {
        (0, 0) => None,
        (0, _) => Some(t!("status-library-relinked", count = moved)),
        (_, 0) => Some(t!("status-library-new-files", count = added)),
        _ => Some(t!(
            "status-library-new-and-moved",
            added = added,
            moved = moved
        )),
    }
}

impl Workspace {
    /// Follows the imported folders from now on: new 3F files join the library, and renamed
    /// and moved ones keep their edits.
    pub fn watch_library_folders(&mut self, cx: &mut Context<Self>) {
        let Some(lib) = self.library.lib.clone() else {
            return;
        };
        let (tx, rx) = async_channel::unbounded();
        let watch = FolderWatch::start(
            lib,
            || clock::now().timestamp(),
            move |r| {
                let _ = tx.try_send(r);
            },
        );
        match watch {
            Ok(w) => self.library.files.watch = Some(w),
            Err(e) => return log::warn!("library folders are not watched: {e}"),
        }
        cx.spawn(async move |this, cx| {
            while let Ok(r) = rx.recv().await {
                let shown = this.update(cx, |w, cx| {
                    if let Some(s) = sync_status(&r) {
                        w.status = s;
                    }
                    w.library_files_moved(&r.relinked, cx);
                    w.refresh_library(cx);
                });
                if shown.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// The imported folders may have changed.
    pub(super) fn follow_library_folders(&self) {
        if let Some(w) = &self.library.files.watch {
            w.folders_changed();
        }
    }

    /// Files of the library are at new paths, `moved` among them: open scans save to and read
    /// from the new place, and Open Recent lists it.
    pub(super) fn library_files_moved(
        &mut self,
        moved: &[(PathBuf, PathBuf)],
        cx: &mut Context<Self>,
    ) {
        let ui = &self.library;
        if let Some(lib) = &ui.lib {
            for d in &mut self.docs {
                let Kind::Scan { path: Some(at) } = d.kind() else {
                    continue;
                };
                let row = (ui.linked.get(&d.id)).and_then(|l| lib.scan(l.scan()).ok().flatten());
                if let Some(row) = row
                    && !row.missing
                    && row.path != *at
                    && !at.is_file()
                {
                    d.file_moved(row.path);
                }
            }
        }
        let mut recent = false;
        for p in &mut self.settings.recent_files {
            if let Some((_, new)) = moved.iter().find(|(old, _)| old == p) {
                *p = new.clone();
                recent = true;
            }
        }
        if recent {
            self.save_settings(cx);
            self.check_recent_files(cx);
            self.refresh_menus(cx);
        }
    }

    /// Stops following an imported folder; its scans stay in the library.
    fn remove_library_folder(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if let Some(lib) = &self.library.lib
            && let Err(e) = lib.remove_folder(&dir)
        {
            self.tell_failed(t!("status-library-error", error = e.to_string()));
        }
        self.follow_library_folders();
        self.refresh_library(cx);
    }

    /// Asks where the missing file of `scan` is.
    pub(super) fn choose_library_file(&mut self, scan: i64, cx: &mut Context<Self>) {
        pick_path(
            cx,
            PickKind::Files,
            &t!("library-locate-button"),
            move |w, path, cx| w.locate_library_file(scan, path, cx),
        );
    }

    fn locate_library_file(&mut self, scan: i64, path: PathBuf, cx: &mut Context<Self>) {
        let Some(lib) = self.library.lib.clone() else {
            return;
        };
        let name = (path.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let at = clock::now().timestamp();
        self.library.busy = Some(t!("library-relinking"));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move { lib.locate_file(scan, &path, at) })
                .await;
            let _ = this.update(cx, |w, cx| {
                w.library.busy = None;
                let mark = match &found {
                    Ok(Located::Different | Located::Taken) => Status::Warn,
                    r => outcome(r),
                };
                w.status = match found {
                    Ok(Located::Found(moved)) => {
                        w.library_files_moved(&moved, cx);
                        w.follow_library_folders();
                        match moved.len().saturating_sub(1) {
                            0 => t!("status-library-located", name = name),
                            more => t!("status-library-located-more", name = name, count = more),
                        }
                    }
                    Ok(Located::Different) => t!("status-library-locate-different", name = name),
                    Ok(Located::Taken) => t!("status-library-locate-taken", name = name),
                    Err(e) => t!("status-library-relink-failed", error = e.to_string()),
                };
                w.mark_status(mark);
                w.refresh_library(cx);
            });
        })
        .detach();
    }

    /// Asks before the selected scans leave the library.
    pub(super) fn ask_library_remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.library.files.removing = self.library_selection();
        if !self.library.files.removing.is_empty() {
            self.open_sheet(Sheet::RemoveScans, window, cx);
        }
    }

    fn remove_library_scans(&mut self, cx: &mut Context<Self>) {
        let scans = std::mem::take(&mut self.library.files.removing);
        let Some(lib) = self.library.lib.clone() else {
            return;
        };
        self.status = match lib.remove_scans(&scans) {
            Ok(()) => t!("status-library-removed", count = scans.len()),
            Err(e) => t!("status-library-error", error = e.to_string()),
        };
        // Open pictures of these scans and of their copies: the library no longer keeps their
        // edits, so closing them asks again.
        let ui = &mut self.library;
        ui.linked.retain(|doc, l| {
            let there = !matches!(lib.scan(l.scan()), Ok(None));
            if !there && let Some(d) = self.docs.iter_mut().find(|d| d.id == *doc) {
                d.left_library();
            }
            there
        });
        ui.picked.clear();
        ui.selected = None;
        ui.anchor = None;
        for s in scans {
            ui.forget_thumb(s);
        }
        self.refresh_menus(cx);
        self.refresh_library(cx);
    }

    pub(in crate::workspace) fn remove_scans_sheet(&self, cx: &mut Context<Self>) -> Div {
        let count = self.library.files.removing.len();
        div()
            .v_flex()
            .gap_2()
            .pt_2()
            .child(
                div()
                    .text_role(TextRole::Body, cx)
                    .child(t!("library-remove-scans", count = count)),
            )
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(palette(cx).muted)
                    .child(t!("library-remove-scans-note")),
            )
            .child(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(tid(
                        "remove-cancel",
                        button(
                            "remove-cancel",
                            ButtonKind::Secondary,
                            ButtonSize::Small,
                            cx,
                        )
                        .label(t!("export-cancel"))
                        .on_click(cx.listener(|this, _, window, cx| this.close_sheet(window, cx))),
                    ))
                    .child(tid(
                        "remove-scans",
                        button("remove-scans", ButtonKind::Danger, ButtonSize::Small, cx)
                            .label(t!("library-remove"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_sheet(window, cx);
                                this.remove_library_scans(cx);
                            })),
                    )),
            )
    }

    /// The details panel's part for a scan whose file is missing: what to do about it.
    pub(super) fn missing_file(&self, scan: i64, cx: &mut Context<Self>) -> Div {
        div()
            .v_flex()
            .items_start()
            .gap_1()
            .child(status_caption(
                Status::Error,
                t!("library-file-missing"),
                cx,
            ))
            .child(help_area(
                "lib-locate",
                tid(
                    "lib-locate",
                    button("lib-locate", ButtonKind::Secondary, ButtonSize::Small, cx)
                        .icon(icon(IconName::Search))
                        .label(t!("library-locate"))
                        .tooltip(t!("library-locate-tip"))
                        .disabled(self.library.busy.is_some())
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.choose_library_file(scan, cx)),
                        ),
                ),
            ))
    }

    /// The details panel's button that takes the selected scans out of the library.
    pub(super) fn remove_button(&self, cx: &mut Context<Self>) -> Div {
        div().h_flex().child(help_area(
            "lib-remove",
            tid(
                "lib-remove",
                button("lib-remove", ButtonKind::Ghost, ButtonSize::Small, cx)
                    .icon(icon(IconName::Trash))
                    .label(t!("library-remove-from"))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.ask_library_remove(window, cx)),
                    ),
            ),
        ))
    }

    /// The followed folders in one line of the sidebar, which opens their list.
    pub(super) fn followed_folders(&self, cx: &mut Context<Self>) -> Div {
        let ui = &self.library.files;
        let sec = div().v_flex().gap_1();
        if ui.folders.is_empty() {
            return sec;
        }
        let open = ui.open;
        let line = t!("library-folders", count = ui.folders.len());
        sec.child(help_area(
            "lib-folders",
            section_header("lib-folders", &line, None, Some(!open), cx).on_click(cx.listener(
                |this, _, _, cx| {
                    this.library.files.open = !this.library.files.open;
                    cx.notify();
                },
            )),
        ))
        .when(open, |sec| {
            let p = palette(cx);
            sec.child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(t!("library-folders-note")),
            )
            .children(ui.folders.iter().enumerate().map(|(k, dir)| {
                let d = dir.clone();
                let path = SharedString::from(dir.display().to_string());
                let name = (dir.file_name())
                    .map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
                div()
                    .h_flex()
                    .gap_1()
                    .items_center()
                    .text_role(TextRole::Caption, cx)
                    .child(icon(IconName::FolderOpen).xsmall())
                    .child(
                        // Its name, as two long paths look the same when they are cut off.
                        div()
                            .id(("lib-folder", k))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(name)
                            .tooltip(move |window, cx| {
                                Tooltip::new(path.clone()).build(window, cx)
                            }),
                    )
                    .child(tid(
                        format_args!("lib-folder-remove-{k}"),
                        button(
                            SharedString::from(format!("lib-folder-remove-{k}")),
                            ButtonKind::Ghost,
                            ButtonSize::XSmall,
                            cx,
                        )
                        .label(t!("library-remove"))
                        .tooltip(t!("library-folder-remove-tip"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.remove_library_folder(d.clone(), cx)
                        })),
                    ))
            }))
        })
    }

    /// A line for the UI test harness's `state`.
    pub(super) fn library_files_state(&self) -> String {
        let ui = &self.library.files;
        format!(
            "library folders: {} watched={} open={} removing={}\n",
            ui.folders.len(),
            ui.watch.is_some(),
            ui.open,
            ui.removing.len()
        )
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's `test` attribute would come with it.
    use std::path::PathBuf;

    use flexdrum_library::SyncReport;

    use super::sync_status;

    #[test]
    fn the_status_names_what_joined_and_what_moved() {
        let moved = |n: usize| vec![(PathBuf::from("a"), PathBuf::from("b")); n];
        let says = |added: usize, n: usize| {
            sync_status(&SyncReport {
                added: vec![1; added],
                relinked: moved(n),
                gone: 1,
                ..Default::default()
            })
        };
        assert_eq!(says(0, 0), None);
        assert_eq!(says(1, 0).as_deref(), Some("Library: 1 new scan added"));
        assert_eq!(says(0, 2).as_deref(), Some("Library: found 2 moved files"));
        assert_eq!(
            says(3, 2).as_deref(),
            Some("Library: 3 added, 2 moved or renamed")
        );
    }
}
