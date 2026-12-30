//! File > Open Recent (issue 754): the 3F files last opened or saved, newest first, kept in
//! Settings. A file that was not found at the last check says so. Clicking it checks again, and
//! asks where the file is now when it is still not there (issue 802).

use std::path::{Path, PathBuf};

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::Workspace;
use super::menus::ClearRecent;
use super::pick::{PickKind, pick_path};
use super::testid::tid;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{ButtonKind, ButtonSize, button};

/// How many recent files the empty Edit view lists.
const EMPTY_STATE_ROWS: usize = 5;

/// How many files Open Recent keeps.
pub(super) const MAX_RECENT: usize = 10;

/// An Open Recent item: opens its file. It carries the path, not a place in the list, as the
/// list can change between the menu and the click.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = flexdrum, no_json)]
pub(super) struct OpenRecentFile {
    pub path: PathBuf,
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `list` with `path` first: once, and at most `MAX_RECENT` files. A path that is not UTF-8 is
/// left out, as Settings (JSON) cannot keep it.
pub(super) fn push_recent(list: &mut Vec<PathBuf>, path: PathBuf) {
    if path.to_str().is_none() {
        return;
    }
    list.retain(|p| p != &path);
    list.insert(0, path);
    list.truncate(MAX_RECENT);
}

/// Puts `new` in the place of `old`, once: the file was found there.
fn replace_recent(list: &mut Vec<PathBuf>, old: &Path, new: PathBuf) {
    if new.to_str().is_none() || new == old {
        return;
    }
    list.retain(|p| p != &new);
    if let Some(p) = list.iter_mut().find(|p| *p == old) {
        *p = new;
    }
}

/// A recent file's menu label: its name and its folder, with the home folder as `~`.
fn recent_label(path: &Path, home: Option<&Path>, exists: bool) -> String {
    let name = file_name(path);
    if !exists {
        return crate::t!("menu-recent-missing", name = name);
    }
    let folder = path
        .parent()
        .map(|dir| super::export_draft::short_dir(dir, home))
        .unwrap_or_default();
    crate::t!("menu-recent-item", name = name, folder = folder)
}

impl Workspace {
    /// A file was opened or saved: it goes first in Open Recent.
    pub(super) fn remember_recent(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        // A full path, so it still opens if the working folder changes.
        let path = std::path::absolute(&path).unwrap_or(path);
        let was_missing = self.recent_missing.remove(&path);
        // A file found at a new place: it opened, so it takes the place of the missing one.
        if let Some((old, _)) = self.recent_found.take_if(|(_, new)| *new == path) {
            replace_recent(&mut self.settings.recent_files, &old, path.clone());
            self.recent_missing.remove(&old);
            self.save_settings(cx);
            self.refresh_menus(cx);
        }
        if self.settings.recent_files.first() == Some(&path) {
            if was_missing {
                self.refresh_menus(cx);
                cx.notify();
            }
            return;
        }
        push_recent(&mut self.settings.recent_files, path);
        self.save_settings(cx);
        self.refresh_menus(cx);
    }

    /// Finds which recent files are gone, off the main thread (a file can be on a slow or
    /// disconnected drive), then marks them in the menu and the empty Edit view. At start and
    /// after each click on a recent file.
    pub(super) fn check_recent_files(&mut self, cx: &mut Context<Self>) {
        let files = self.settings.recent_files.clone();
        if files.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let missing = cx
                .background_executor()
                .spawn(async move {
                    files
                        .into_iter()
                        .filter(|p| !p.exists())
                        .collect::<std::collections::HashSet<_>>()
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                // The list can change during the check, such as when a file is found.
                let mut missing = missing;
                missing.retain(|p| w.settings.recent_files.contains(p));
                if w.recent_missing != missing {
                    w.recent_missing = missing;
                    w.refresh_menus(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// File > Open Recent > Clear Menu.
    pub(super) fn clear_recent(&mut self, cx: &mut Context<Self>) {
        self.settings.recent_files.clear();
        self.recent_missing.clear();
        self.save_settings(cx);
        self.refresh_menus(cx);
    }

    /// Opens a recent file, or asks where it is now when it is gone (its drive can be back since
    /// the last check). Checks the list again.
    pub(super) fn open_recent(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let there = cx
                .background_executor()
                .spawn(async move { p.exists() })
                .await;
            let _ = this.update(cx, |w, cx| {
                if there {
                    w.open_paths(vec![path], cx);
                } else {
                    w.find_recent(path, cx);
                }
                w.check_recent_files(cx);
            });
        })
        .detach();
    }

    /// Asks where the recent file `old` is now and opens it from there. The Library keeps its own
    /// path: it finds moved files itself.
    fn find_recent(&mut self, old: PathBuf, cx: &mut Context<Self>) {
        let folder = old.parent().unwrap_or(&old);
        self.status = crate::t!(
            "status-recent-find",
            name = file_name(&old),
            folder = super::export_draft::short_dir(folder, dirs::home_dir().as_deref())
        );
        cx.notify();
        pick_path(
            cx,
            PickKind::Files,
            &crate::t!("docs-open"),
            move |w, new, cx| {
                let new = std::path::absolute(&new).unwrap_or(new);
                // The list changes when it opens (`remember_recent`), so a wrong file loses nothing.
                w.recent_found = Some((old.clone(), new.clone()));
                w.status.clear();
                w.open_paths(vec![new], cx);
            },
        );
    }

    /// The Open Recent submenu: each file with its folder (or "not found"), then Clear Menu.
    pub(super) fn open_recent_menu(&self) -> Menu {
        let home = dirs::home_dir();
        let files = &self.settings.recent_files;
        let mut items: Vec<MenuItem> = files
            .iter()
            .map(|path| {
                let exists = !self.recent_missing.contains(path);
                MenuItem::action(
                    recent_label(path, home.as_deref(), exists),
                    OpenRecentFile { path: path.clone() },
                )
            })
            .collect();
        if items.is_empty() {
            items.push(MenuItem::action(crate::t!("menu-recent-none"), ClearRecent).disabled(true));
        }
        items.push(MenuItem::separator());
        items.push(
            MenuItem::action(crate::t!("action-clear-recent"), ClearRecent)
                .disabled(files.is_empty()),
        );
        Menu {
            name: crate::t!("menu-open-recent").into(),
            items,
            disabled: false,
        }
    }
}

impl Workspace {
    /// Edit with nothing open: the newest recent files, one click to open each. None when
    /// there are none.
    pub(super) fn recent_rows(&self, cx: &mut Context<Self>) -> Option<Div> {
        let files = &self.settings.recent_files;
        if files.is_empty() {
            return None;
        }
        let p = palette(cx);
        let home = dirs::home_dir();
        let mut list = div().v_flex().items_center().gap_0p5().pt_4().child(
            div()
                .text_role(TextRole::Caption, cx)
                .text_color(p.muted)
                .child(crate::t!("menu-open-recent")),
        );
        for (index, path) in files.iter().take(EMPTY_STATE_ROWS).enumerate() {
            let exists = !self.recent_missing.contains(path);
            let id = SharedString::from(format!("empty-recent-{index}"));
            let path = path.clone();
            list = list.child(tid(
                id.clone(),
                button(id, ButtonKind::Ghost, ButtonSize::XSmall, cx)
                    .label(recent_label(&path, home.as_deref(), exists))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.open_recent(path.clone(), cx)),
                    ),
            ));
        }
        Some(list)
    }

    /// Open Recent for the UI test harness.
    pub(super) fn recent_state(&self) -> String {
        let names: Vec<String> = self
            .settings
            .recent_files
            .iter()
            .map(|p| file_name(p))
            .collect();
        format!(
            "recent: [{}] missing={}\n",
            names.join(", "),
            self.recent_missing.len()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_RECENT, push_recent, replace_recent};
    use std::path::PathBuf;

    #[test]
    fn a_file_moves_to_the_top_once_and_the_list_keeps_ten() {
        let mut list = Vec::new();
        push_recent(&mut list, PathBuf::from("a.fff"));
        push_recent(&mut list, PathBuf::from("b.fff"));
        push_recent(&mut list, PathBuf::from("a.fff"));
        assert_eq!(list, vec![PathBuf::from("a.fff"), PathBuf::from("b.fff")]);
        for n in 0..20 {
            push_recent(&mut list, PathBuf::from(format!("{n}.fff")));
        }
        assert_eq!(list.len(), MAX_RECENT);
        assert_eq!(list[0], PathBuf::from("19.fff"));
    }

    #[test]
    fn a_found_file_takes_the_place_of_the_missing_one() {
        let paths = |l: &[&str]| l.iter().map(PathBuf::from).collect::<Vec<_>>();
        let mut list = paths(&["a.fff", "b.fff", "c.fff"]);
        replace_recent(&mut list, "b.fff".as_ref(), "new/b.fff".into());
        assert_eq!(list, paths(&["a.fff", "new/b.fff", "c.fff"]));
        // Already in the list under its new path: it stays there once.
        replace_recent(&mut list, "a.fff".as_ref(), "c.fff".into());
        assert_eq!(list, paths(&["c.fff", "new/b.fff"]));
        // Back in its folder while the dialog was open.
        replace_recent(&mut list, "c.fff".as_ref(), "c.fff".into());
        assert_eq!(list, paths(&["c.fff", "new/b.fff"]));
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_utf8_stays_out_so_settings_can_save() {
        use std::os::unix::ffi::OsStrExt;
        let mut list = Vec::new();
        let odd = PathBuf::from(std::ffi::OsStr::from_bytes(b"/scans/caf\xe9.fff"));
        push_recent(&mut list, odd);
        assert!(list.is_empty());
    }
}
