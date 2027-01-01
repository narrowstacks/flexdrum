//! Reads what the Library shows (the scans that match, the rolls, the archive's state) off the
//! main thread: with tens of thousands of scans the queries take longer than a frame.

use std::path::PathBuf;

use flexdrum_library::{Filter, FixityProblem, FixitySummary, Library, ScanRow, Sort};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::*;

use super::{
    ButtonKind, ButtonSize, IconName, TextRole, TextRoleExt, Workspace, button, icon, palette,
    stack, tid,
};
use crate::t;

/// What one refresh read.
struct Loaded {
    scans: flexdrum_library::Result<Vec<ScanRow>>,
    counts: (i64, i64, i64),
    rolls: Vec<(String, String, i64)>,
    stocks: Vec<String>,
    fixity: FixitySummary,
    problems: Vec<FixityProblem>,
    backups: Vec<PathBuf>,
    folders: Vec<PathBuf>,
}

/// `newest`: the last scan the library had when the refresh was asked for. One added since, such
/// as a file that is being opened, waits for the next refresh: otherwise the time a read takes
/// decides whether an open file moves to the Library's part of the filmstrip.
fn load(lib: &Library, filter: &Filter, newest: i64) -> Loaded {
    let mut scans = lib.scans(filter);
    if let Ok(scans) = &mut scans {
        scans.retain(|r| r.id <= newest);
    }
    Loaded {
        scans,
        counts: lib.counts().unwrap_or_default(),
        rolls: lib.roll_counts().unwrap_or_default(),
        stocks: lib.stocks().unwrap_or_default(),
        fixity: lib.fixity_summary().unwrap_or_default(),
        problems: lib.fixity_problems().unwrap_or_default(),
        backups: lib.backup_folders(),
        folders: lib.folders(),
    }
}

/// A [`Workspace::refresh_library`] in progress.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Refresh {
    #[default]
    Idle,
    Running,
    /// Something changed since it started: what it reads is out of date, so it reads again.
    Again,
}

/// The sort orders as the menu lists them, with their ids and names.
fn sorts() -> [(Sort, &'static str, String); 5] {
    [
        (Sort::Roll, "roll", t!("library-sort-roll")),
        (Sort::Newest, "newest", t!("library-sort-newest")),
        (Sort::Oldest, "oldest", t!("library-sort-oldest")),
        (Sort::Name, "name", t!("library-sort-name")),
        (Sort::Rating, "rating", t!("library-sort-rating")),
    ]
}

impl Workspace {
    /// The scans the Library shows: its filter, in the order chosen in Settings.
    pub(in crate::workspace) fn library_filter(&self) -> Filter {
        Filter {
            sort: self.settings.library_sort,
            ..self.library.filter.clone()
        }
    }

    /// Runs the filter again, in the background. The view keeps what it shows until then.
    pub(in crate::workspace) fn refresh_library(&mut self, cx: &mut Context<Self>) {
        let (Some(lib), Some(reader)) = (self.library.lib.clone(), self.library.reader.clone())
        else {
            return;
        };
        cx.notify();
        if self.library.refresh != Refresh::Idle {
            self.library.refresh = Refresh::Again;
            return;
        }
        self.library.refresh = Refresh::Running;
        // Read now and not in the task, which can start after a scan was added.
        let newest = |lib: &Library| lib.newest_scan().unwrap_or(i64::MAX);
        let mut upto = newest(&reader);
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(filter) = this.update(cx, |w, _| w.library_filter()) else {
                    return;
                };
                let from = reader.clone();
                let loaded = cx
                    .background_executor()
                    .spawn(async move { load(&from, &filter, upto) })
                    .await;
                let again = this.update(cx, |w, cx| {
                    if w.library.refresh == Refresh::Again {
                        w.library.refresh = Refresh::Running;
                        return Some(newest(&reader));
                    }
                    w.library.refresh = Refresh::Idle;
                    w.show_loaded(&lib, loaded, cx);
                    None
                });
                match again {
                    Ok(Some(id)) => upto = id,
                    _ => return,
                }
            }
        })
        .detach();
    }

    fn show_loaded(&mut self, lib: &Library, loaded: Loaded, cx: &mut Context<Self>) {
        let survey_before = (self.in_survey(), self.survey_offered());
        match loaded.scans {
            Ok(r) => self.library.results = r,
            Err(e) => self.tell_failed(t!("status-library-error", error = e.to_string())),
        }
        let ui = &mut self.library;
        ui.restack();
        ui.loaded = true;
        ui.counts = loaded.counts;
        ui.rolls = loaded.rolls;
        ui.stocks = loaded.stocks;
        ui.fixity = loaded.fixity;
        ui.problems = loaded.problems;
        ui.backups = loaded.backups;
        ui.files.folders = loaded.folders;
        if ui
            .selected
            .is_some_and(|s| !ui.results.iter().any(|r| r.id == s))
        {
            ui.selected = None;
        }
        ui.keep_shown();
        if ui.survey.as_mut().is_some_and(|s| !s.refresh(lib)) {
            ui.survey = None;
        }
        if let Some(s) = ui.selected {
            ui.snapshots.insert(s, lib.snapshots(s).unwrap_or_default());
        }
        if std::mem::take(&mut ui.reveal) {
            ui.reveal_selected();
        }
        if survey_before != (self.in_survey(), self.survey_offered()) {
            self.refresh_menus(cx);
        }
        cx.notify();
    }

    pub(super) fn set_library_filter(
        &mut self,
        f: impl FnOnce(&mut Filter),
        cx: &mut Context<Self>,
    ) {
        f(&mut self.library.filter);
        self.library.reveal = true;
        self.refresh_library(cx);
        self.roll_report_follow(cx);
    }

    fn set_library_sort(&mut self, sort: Sort, cx: &mut Context<Self>) {
        if self.settings.library_sort == sort {
            return;
        }
        self.settings.library_sort = sort;
        self.library.reveal = true;
        self.save_settings(cx);
        self.refresh_library(cx);
    }

    /// The order of the scans, above the grid.
    pub(super) fn sort_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let current = self.settings.library_sort;
        let label = (sorts().into_iter())
            .find(|(s, _, _)| *s == current)
            .map(|(_, _, l)| l)
            .unwrap_or_default();
        let this = cx.entity().downgrade();
        let trigger = button("lib-sort", ButtonKind::Ghost, ButtonSize::XSmall, cx)
            .icon(icon(IconName::ArrowUpDown))
            .label(label)
            .tooltip(t!("library-sort-tip"))
            .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
                for (sort, id, name) in sorts() {
                    let this = this.clone();
                    menu = menu.item(
                        PopupMenuItem::element(move |_, cx| {
                            let p = palette(cx);
                            tid(
                                format_args!("lib-sort-{id}"),
                                div().text_role_with(TextRole::Body, &p).child(name.clone()),
                            )
                        })
                        .checked(sort == current)
                        .on_click(move |_, _, cx| {
                            this.update(cx, |w, cx| w.set_library_sort(sort, cx)).ok();
                        }),
                    );
                }
                menu
            });
        tid("lib-sort", div().child(trigger))
    }
}

impl super::LibraryUi {
    /// The grid's cells, after the results or the unstacked scans changed.
    pub(super) fn restack(&mut self) {
        self.cells = stack::cells(&self.results, &self.stack.unstacked);
    }

    /// Scrolls the grid to the current scan when it is drawn next, or to the top.
    pub(super) fn reveal_selected(&self) {
        let at = self.selected.and_then(|s| self.cell_of(s));
        self.grid.reveal_next(at.unwrap_or(0));
    }

    /// The grid's cell that shows `scan`: its own, or the stack it is in.
    pub(super) fn cell_of(&self, scan: i64) -> Option<usize> {
        self.cells.iter().position(|c| match c {
            stack::Cell::Scan(k) => self.results[*k].id == scan,
            stack::Cell::Stack { master, copies } => std::iter::once(master)
                .chain(copies)
                .any(|&k| self.results[k].id == scan),
        })
    }
}
