//! The library (docs/roadmap/library-management.md) in the window: the Library view (rolls,
//! search and filters on the left, a grid of thumbnails, the selected scan's details), the
//! History section of the adjustments panel, and the link between open scans and their library
//! rows.
//!
//! Editing is non-destructive: an open scan that is in the library records every finished edit
//! (one undo step of the window) as a step of its library history, and undo and redo move the
//! current step. Reopening the scan, even after a relaunch, brings its settings and its undo
//! history back; the file is only rewritten by an explicit save.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use flexdrum_imaging::catalog::RollStore;
use flexdrum_imaging::develop;
use flexdrum_imaging::hash::FileHashes;
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_library::{
    BackupReport, Filter, FixityOptions, FixityProblem, FixityReport, FixityStatus, FixitySummary,
    Flag, History, HistoryEvent, Library, Rolls, ScanHistory, ScanRow, Snapshot, Thumb,
};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::pick::{PickKind, files_or_folders, mixes_files_and_folders, pick_path, pick_paths};
use super::prefs::config_dir;
use super::status::outcome;
use super::strip_menu::StripCell;
use super::tasks::Task;
use super::testid::tid;
use super::{Doc, Workspace, shortcuts};
use crate::clock::{self, Now};
use crate::doc::OpenDoc;
use crate::icons::IconName;
use crate::scan_cache;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::ToggleOn;
use crate::widgets::status::{Status, status_caption};
use crate::widgets::tone::{row_muted, selection_fill, selection_ring};
use crate::widgets::{
    ButtonKind, ButtonSize, GridPlace, SelectionExt, Unavailable, badge, button, lazy_cell,
    lazy_grid, section_header, segment, segmented, stacked_height,
};
use flexdrum_imaging::ScanDocumentExt;

pub(super) mod cell_size;
mod export;
mod files;
mod load;
mod menu;
mod restore;
mod roll_report;
mod selection;
mod stack;
mod thumbs;

pub(super) use export::refreshed;
pub(super) use menu::ScanTarget;
pub(super) use restore::InUse;
pub(super) use selection::Move;

/// Scans of the Library's set the Edit mode's filmstrip shows at most.
const STRIP_SHOWN: usize = 200;
/// Width of a cell of the filmstrip's Library part and height of its picture, points.
const STRIP_CELL_W: f32 = 148.0;
pub(super) const STRIP_PIC_H: f32 = 70.0;
/// Between the cells of the grid; a stack's paper edges show in it.
const GRID_GAP: Pixels = px(12.);
/// History steps listed in the History section (newest first).
const STEPS_SHOWN: usize = 30;

/// `s` on one line: GPUI starts a new line at a line break even in truncated text, and a cell
/// has room for one line of each.
fn one_line(s: impl Into<String>) -> String {
    s.into().replace(['\n', '\r'], " ")
}

pub(super) struct LibraryUi {
    pub(super) lib: Option<Arc<Library>>,
    /// The same library on a connection of its own, for the list and the thumbnails that load
    /// in the background: a click or a key never waits for them.
    reader: Option<Arc<Library>>,
    /// Scans being opened, with the export each is opened from: a second Enter or click while
    /// the file loads must not open it twice.
    opening: HashMap<i64, Option<super::roundtrip::ExportLink>>,
    /// The one of them asked for last, which shows when it opens; None once another picture or mode
    /// was selected.
    pub(super) next: Option<i64>,
    /// The cache folder (scans' views and focus maps; see `scan_cache`).
    pub(super) cache: Arc<flexdrum_library::Cache>,
    /// Why the library could not be opened (rolls then stay in JSON files).
    error: Option<String>,
    pub(super) filter: Filter,
    /// Every scan that matches the filter, in the chosen order.
    results: Vec<ScanRow>,
    /// The grid's cells of `results`.
    cells: Vec<stack::Cell>,
    refresh: load::Refresh,
    /// The library was read once: until then an empty list says nothing.
    loaded: bool,
    /// Scroll to the current scan when the next refresh is done.
    reveal: bool,
    /// The grid's scroll position and rows, and those of the open stack.
    grid: GridPlace,
    stack_grid: GridPlace,
    counts: (i64, i64, i64),
    pub(super) rolls: Vec<(String, String, i64)>,
    stocks: Vec<String>,
    thumbs: thumbs::Thumbs,
    selected: Option<i64>,
    /// Where a selection that Shift and the arrow keys extend started.
    anchor: Option<i64>,
    /// The scans selected together with it, itself included; empty or one while only one is.
    picked: HashSet<i64>,
    /// The scans shown side by side, while the survey is open.
    pub(super) survey: Option<super::survey::Survey>,
    search: Option<Entity<InputState>>,
    snap_name: Option<Entity<InputState>>,
    /// An import or relink in progress.
    pub(super) busy: Option<String>,
    /// The library history of each linked document, by document id.
    linked: HashMap<u64, ScanHistory>,
    /// Documents being added to the library: their events stay queued until the link is made.
    linking: HashSet<u64>,
    snapshots: HashMap<i64, Vec<Snapshot>>,
    /// Archive health: counts, files with something wrong, the backup folders.
    fixity: FixitySummary,
    problems: Vec<FixityProblem>,
    /// The archive's details show under its line in the sidebar. Closed at start.
    archive_open: bool,
    backups: Vec<PathBuf>,
    /// Set while an archive check or a restore runs; setting it stops it.
    check_cancel: Option<Arc<AtomicBool>>,
    restore: restore::RestoreUi,
    /// The Contact sheet section's choices.
    pub(super) sheet: super::contact_sheet::SheetUi,
    report: roll_report::RollReportUi,
    /// The imported folders, which it follows, and the scans to remove.
    files: files::FilesUi,
    /// The open stack and the unstacked scans.
    pub(super) stack: stack::StackUi,
    /// The document selected in Scan, and in Edit and Library, while the other mode is shown:
    /// each mode comes back to its own picture.
    scan_pick: Option<u64>,
    edit_pick: Option<u64>,
}

impl LibraryUi {
    /// Where scans' views and focus maps are kept, when the library is open.
    pub(super) fn scan_store(&self) -> Option<scan_cache::Store> {
        let lib = self.lib.clone()?;
        Some(scan_cache::Store::new(lib, self.cache.clone()))
    }

    /// Opens the library in the config folder and moves the JSON rolls in; without it, rolls
    /// stay in the JSON files. The cache folder holds up to `cache_cap` bytes.
    pub fn open(cache_cap: u64) -> LibraryUi {
        let config = config_dir();
        // FLEXDRUM_NO_LIBRARY: the offscreen tests of what the library would otherwise keep.
        let opened = if std::env::var_os("FLEXDRUM_NO_LIBRARY").is_some() {
            Err(flexdrum_library::Error::Other(
                "FLEXDRUM_NO_LIBRARY is set".into(),
            ))
        } else {
            Library::open(&config.library())
        };
        let (lib, error) = match opened {
            Ok(l) => {
                match l.migrate_roll_files(&config.rolls()) {
                    Ok(r) if r.imported > 0 => {
                        log::info!("{} roll(s) moved into the library", r.imported)
                    }
                    Ok(r) => {
                        for f in r.failed {
                            log::warn!("roll file not read: {f}");
                        }
                    }
                    Err(e) => log::warn!("moving rolls into the library: {e}"),
                }
                (Some(Arc::new(l)), None)
            }
            Err(e) => {
                log::warn!("library not available ({e}); rolls stay in the config folder");
                (None, Some(e.to_string()))
            }
        };
        let reader = lib.as_ref().map(|lib: &Arc<Library>| {
            Library::open(&config.library()).map_or_else(
                |e| {
                    log::warn!("no second connection to the library: {e}");
                    lib.clone()
                },
                Arc::new,
            )
        });
        LibraryUi {
            lib,
            reader,
            opening: HashMap::new(),
            next: None,
            cache: Arc::new(flexdrum_library::Cache::new(config.cache(), cache_cap)),
            error,
            filter: Filter::default(),
            results: Vec::new(),
            cells: Vec::new(),
            refresh: Default::default(),
            loaded: false,
            reveal: false,
            grid: Default::default(),
            stack_grid: Default::default(),
            counts: (0, 0, 0),
            rolls: Vec::new(),
            stocks: Vec::new(),
            thumbs: Default::default(),
            selected: None,
            anchor: None,
            picked: HashSet::new(),
            survey: None,
            search: None,
            snap_name: None,
            busy: None,
            linked: HashMap::new(),
            linking: HashSet::new(),
            snapshots: HashMap::new(),
            fixity: FixitySummary::default(),
            problems: Vec::new(),
            archive_open: false,
            backups: Vec::new(),
            check_cancel: None,
            restore: Default::default(),
            sheet: Default::default(),
            report: Default::default(),
            files: Default::default(),
            stack: Default::default(),
            scan_pick: None,
            edit_pick: None,
        }
    }

    /// Where the Roll section keeps rolls.
    pub fn rolls_store(&self) -> Rolls {
        match &self.lib {
            Some(l) => Rolls::Library(l.clone()),
            None => Rolls::Files(RollStore::new(config_dir().rolls())),
        }
    }

    /// The files that are read in the background, which a restore leaves alone.
    pub(super) fn files(&self) -> restore::FileUse {
        self.restore.files.clone()
    }

    /// Whether a saved scan is being added to the library.
    pub(super) fn linking(&self) -> bool {
        !self.linking.is_empty()
    }

    /// The document's edits are kept in the library (closing it loses nothing).
    pub fn is_linked(&self, doc: u64) -> bool {
        self.linked.contains_key(&doc)
    }

    /// The library, when it keeps the document's edits.
    pub(super) fn library_of(&self, doc: u64) -> Option<Arc<Library>> {
        self.lib.clone().filter(|_| self.is_linked(doc))
    }

    /// The library scan a document is linked to.
    pub(super) fn scan_of(&self, doc: u64) -> Option<i64> {
        self.linked.get(&doc).map(ScanHistory::scan)
    }

    /// Scans that match the filter.
    pub(super) fn total(&self) -> usize {
        self.results.len()
    }

    fn forget_thumb(&mut self, scan: i64) {
        self.thumbs.forget(scan);
        if let Some(s) = &mut self.survey {
            s.forget(scan);
        }
    }
}

/// One frame's events of document `d`: kept queued while its library link is pending
/// (`linking`), written to `history` when it is linked, dropped otherwise (not in the library, a
/// preview, a failed link). The scan, when its thumbnail needs redoing.
fn drain_events(
    d: &mut OpenDoc,
    linking: bool,
    history: Option<&mut ScanHistory>,
    lib: Option<&Library>,
    now: i64,
) -> Option<i64> {
    if linking {
        return None;
    }
    let events = d.take_events();
    let (Some(h), Some(lib)) = (history, lib) else {
        return None;
    };
    (!events.is_empty() && h.apply(lib, events, now)).then(|| h.scan())
}

/// A thumbnail as a GPUI image (BGRA).
fn thumb_image(t: &Thumb) -> Arc<RenderImage> {
    let mut buf = image::RgbaImage::new(t.width as u32, t.height as u32);
    let raw: &mut [u8] = &mut buf;
    let (dst, _) = raw.as_chunks_mut::<4>();
    let (src, _) = t.rgb.as_chunks::<3>();
    for (d, s) in dst.iter_mut().zip(src) {
        *d = [s[2], s[1], s[0], 255];
    }
    crate::render::new_image(buf)
}

/// A film type stored in the library (its English enum name) as the short name shown.
fn film_label(film: &str) -> String {
    match film {
        "Positive" => t!("film-short-positive"),
        "ColorNegative" => t!("film-short-color-negative"),
        "BwNegative" => t!("film-short-bw-negative"),
        "BwPositive" => t!("film-short-bw-positive"),
        _ => String::new(),
    }
}

/// The engine's name for a stored engine value ("Classic" is FlexColor): never the stored text.
fn engine_label(stored: &str) -> Option<String> {
    serde_json::from_value::<develop::EngineKind>(stored.into())
        .ok()
        .map(crate::labels::engine)
}

/// "3 min ago", "2026-04-12 14:03" for older times (UTC), as of `now`.
fn when(secs: i64, now: Now) -> String {
    use chrono::TimeZone;
    let Some(t) = chrono::Local.timestamp_opt(secs, 0).single() else {
        return String::new();
    };
    // A clock time, not "now" or "5 min ago" (issue 732): today and yesterday by name, older
    // and future times with the date.
    let time = t.format("%H:%M").to_string();
    match (now.date_naive() - t.date_naive()).num_days() {
        0 => t!("library-when-today", time = time),
        1 => t!("library-when-yesterday", time = time),
        _ => t.format("%Y-%m-%d %H:%M").to_string(),
    }
}

/// The mark of a file's check result.
fn fixity_mark(status: FixityStatus) -> Status {
    match status {
        FixityStatus::Ok => Status::Ok,
        FixityStatus::MetadataChanged | FixityStatus::ChangedOutside => Status::Warn,
        FixityStatus::Damaged | FixityStatus::Missing => Status::Error,
    }
}

/// The files that a check left out.
fn skipped(r: &FixityReport) -> usize {
    r.skipped_cloud.len() + r.skipped_offline + r.skipped_busy
}

/// The mark of [`archive_status`]: a check only for a complete run that found no problem.
fn archive_mark(backups: &BackupReport, checked: Option<&FixityReport>) -> Status {
    if checked.is_some_and(|r| !r.problems.is_empty()) {
        Status::Error
    } else if !backups.unavailable.is_empty() || checked.is_some_and(|r| skipped(r) > 0) {
        Status::Warn
    } else if backups.cancelled || checked.is_some_and(|r| r.cancelled) {
        Status::Off
    } else {
        Status::Ok
    }
}

/// The status after a search for backup copies and, when it ran, a check of the files: whether it
/// was stopped, and which backup folders were not there.
fn archive_status(backups: &BackupReport, checked: Option<&FixityReport>) -> String {
    let result = match checked {
        Some(r) if r.cancelled => t!(
            "status-library-check-stopped",
            checked = r.checked,
            remaining = r.remaining
        ),
        Some(r) => {
            t!(
                "status-library-checked",
                ok = r.ok,
                problems = r.problems.len(),
                skipped = skipped(r)
            )
        }
        None if backups.cancelled => t!("status-library-backups-stopped"),
        None if !backups.unavailable.is_empty() => t!("status-library-backups-partly"),
        None => t!("status-library-backups-looked"),
    };
    if backups.unavailable.is_empty() {
        return result;
    }
    let folders: Vec<String> = backups
        .unavailable
        .iter()
        .map(|f| f.display().to_string())
        .collect();
    t!(
        "status-library-backups-missing",
        result = result,
        count = folders.len(),
        folders = folders.join(", ")
    )
}

impl Workspace {
    // ---- the library itself ---------------------------------------------------------------

    /// Switches the window's mode (the toolbar's Scan, Library and Edit tabs, Cmd/Ctrl+1 to 3).
    /// A scan that runs keeps running.
    pub(super) fn set_mode(&mut self, mode: super::Mode, cx: &mut Context<Self>) {
        if self.settings.mode == mode {
            return;
        }
        self.library.next = None;
        self.close_survey(cx);
        self.end_cropping(cx);
        self.show_all_tools(|_| true, cx);
        let was_scan = self.settings.mode == super::Mode::Scan;
        self.settings.mode = mode;
        let to_scan = mode == super::Mode::Scan;
        if was_scan != to_scan {
            // Scan and Edit each keep their own picture: a preview, or an opened file, stays
            // in its mode and the other mode's picture comes back. A scan picked in Scan goes
            // on to Edit with it.
            let current = self.selected.map(|i| self.docs[i].id);
            let stays = self.selected.is_some_and(|i| {
                if to_scan {
                    !self.in_strip(i)
                } else {
                    self.docs[i].is_preview()
                }
            });
            let back = if to_scan {
                self.library.edit_pick = current;
                self.library.scan_pick.take()
            } else {
                self.library.scan_pick = current;
                self.library.edit_pick.take()
            };
            if let Some(i) = back
                .and_then(|id| self.docs.iter().position(|d| d.id == id))
                .filter(|&i| stays && self.in_strip(i) && Some(i) != self.selected)
            {
                self.select(Some(i), cx);
            }
        }
        // Scan shows only this session's previews and scans: off an opened file, select the
        // last of them.
        if to_scan && self.selected.is_some_and(|i| !self.in_strip(i)) {
            let last = (0..self.docs.len()).rev().find(|&i| self.in_strip(i));
            self.select(last, cx);
        }
        // The Library grid, and the Edit filmstrip's scans of the Library's set.
        if mode != super::Mode::Scan {
            self.refresh_library(cx);
        }
        self.save_settings(cx);
        cx.notify();
    }

    /// Document `i` has a cell in the filmstrip of the mode shown: Scan leaves out the files
    /// opened from disk or the Library.
    pub(super) fn in_strip(&self, i: usize) -> bool {
        self.settings.mode != super::Mode::Scan || self.docs.get(i).is_some_and(|d| !d.opened)
    }

    /// The mode shown now.
    pub(super) fn mode(&self) -> super::Mode {
        self.settings.mode
    }

    /// The Library grid is shown instead of the viewer.
    pub(super) fn in_library(&self) -> bool {
        self.settings.mode == super::Mode::Library
    }

    /// At launch: reads what the Library and the filmstrip show, when the window opens in one
    /// of their modes, and finds files that moved since the last run near where they were.
    pub(super) fn library_startup(&mut self, cx: &mut Context<Self>) {
        let Some(lib) = self.library.lib.clone() else {
            return;
        };
        if self.mode() != super::Mode::Scan {
            self.refresh_library(cx);
        }
        let at = clock::now().timestamp();
        cx.spawn(async move |this, cx| {
            let rep = cx
                .background_executor()
                .spawn(async move { lib.relink_nearby(at) })
                .await;
            let _ = this.update(cx, |w, cx| match rep {
                Ok(r) if !r.relinked.is_empty() => {
                    w.status = t!("status-library-relinked", count = r.relinked.len());
                    w.library_files_moved(&r.relinked, cx);
                    w.refresh_library(cx);
                }
                Ok(_) => {}
                Err(e) => log::warn!("relinking: {e}"),
            });
            // Scripts of the UI test harness move files on their own and ask for the watcher
            // when they test it.
            if !cfg!(feature = "ui-test") {
                let _ = this.update(cx, |w, cx| w.watch_library_folders(cx));
            }
        })
        .detach();
    }

    /// Imports files and folders of scans in the background.
    pub fn library_import(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        // It would record what it reads of the damaged file.
        if self.restoring() {
            self.status = t!("status-library-import-wait");
            cx.notify();
            return;
        }
        let Some(lib) = self.library.lib.clone() else {
            self.tell_failed(t!(
                "status-library-unavailable",
                error = self.library.error.clone().unwrap_or_default()
            ));
            cx.notify();
            return;
        };
        let (tx, rx) = async_channel::unbounded::<String>();
        let at = clock::now().timestamp();
        self.library.busy = Some(t!("library-importing"));
        self.status = t!("status-library-importing");
        cx.notify();
        cx.spawn(async move |this, cx| {
            while let Ok(msg) = rx.recv().await {
                if this
                    .update(cx, |w, cx| {
                        w.library.busy = Some(msg);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let rep = cx
                .background_executor()
                .spawn(async move {
                    lib.import_paths(&paths, at, &mut |done, total, file| {
                        let name = file
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let _ = tx.try_send(t!(
                            "library-importing-file",
                            done = done,
                            total = total,
                            file = name
                        ));
                    })
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                w.library.busy = None;
                let mark = match &rep {
                    Ok(r) if !r.skipped.is_empty() => Status::Warn,
                    rep => outcome(rep),
                };
                w.status = match rep {
                    Ok(r) => {
                        for id in &r.scans {
                            w.library.forget_thumb(*id);
                        }
                        let done = t!(
                            "status-library-imported",
                            added = r.added,
                            updated = r.updated,
                            unchanged = r.unchanged,
                            relinked = r.relinked,
                            skipped = r.skipped.len()
                        );
                        if w.in_library() {
                            w.tell_here(done.clone());
                        }
                        done
                    }
                    Err(e) => t!("status-library-import-failed", error = e.to_string()),
                };
                w.mark_status(mark);
                w.follow_library_folders();
                w.refresh_library(cx);
            });
        })
        .detach();
    }

    /// Asks for the scans to import: files, folders or, where one dialog has both, either
    /// ([`files_or_folders`]).
    pub(super) fn choose_library_import(&mut self, kind: PickKind, cx: &mut Context<Self>) {
        pick_paths(cx, kind, &t!("library-import-button"), |w, paths, cx| {
            w.library_import(paths, cx)
        });
    }

    /// Looks for missing files in `root` (and near where they were).
    pub fn library_relink(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some(lib) = self.library.lib.clone() else {
            return;
        };
        let at = clock::now().timestamp();
        self.library.busy = Some(t!("library-relinking"));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let rep = cx
                .background_executor()
                .spawn(async move {
                    let mut near = lib.relink_nearby(at)?;
                    if let Some(r) = root {
                        let more = lib.relink(&[r], at)?;
                        near.relinked.extend(more.relinked);
                        near.still_missing = more.still_missing;
                    }
                    Ok::<_, flexdrum_library::Error>(near)
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                w.library.busy = None;
                let mark = match &rep {
                    Ok(r) if r.still_missing > 0 => Status::Warn,
                    r => outcome(r),
                };
                w.status = match rep {
                    Ok(r) => {
                        w.library_files_moved(&r.relinked, cx);
                        w.follow_library_folders();
                        t!(
                            "status-library-relinked-missing",
                            count = r.relinked.len(),
                            missing = r.still_missing
                        )
                    }
                    Err(e) => t!("status-library-relink-failed", error = e.to_string()),
                };
                w.mark_status(mark);
                w.refresh_library(cx);
            });
        })
        .detach();
    }

    pub(super) fn choose_library_relink(&mut self, cx: &mut Context<Self>) {
        pick_path(
            cx,
            PickKind::Folders,
            &t!("library-search-here"),
            |w, dir, cx| w.library_relink(Some(dir), cx),
        );
    }

    /// Looks for copies in the backup folders (after adding `backup`) and re-hashes every
    /// library file when `verify`, in the background, with progress and a way to stop.
    fn library_archive_task(
        &mut self,
        backup: Option<PathBuf>,
        verify: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(lib) = self.library.lib.clone() else {
            return;
        };
        if self.library.check_cancel.is_some() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.library.check_cancel = Some(cancel.clone());
        self.library.busy = Some(t!("library-checking"));
        cx.notify();
        let (tx, rx) = async_channel::unbounded::<String>();
        cx.spawn(async move |this, cx| {
            while let Ok(msg) = rx.recv().await {
                if this
                    .update(cx, |w, cx| {
                        w.library.busy = Some(msg);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let out = cx
                .background_executor()
                .spawn(async move {
                    if let Some(dir) = backup {
                        lib.add_backup_folder(&dir)?;
                    }
                    let name = |f: &std::path::Path| {
                        f.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    };
                    let tx2 = tx.clone();
                    let backups = lib.scan_backups(&cancel, &mut |done, total, f| {
                        let _ = tx2.try_send(t!(
                            "library-backups-progress",
                            done = done,
                            total = total,
                            file = name(f)
                        ));
                    })?;
                    if !verify || backups.cancelled {
                        return Ok((backups, None));
                    }
                    let opts = FixityOptions {
                        due_days: None,
                        max_bytes: None,
                    };
                    lib.verify_fixity(&opts, &cancel, &mut |done, total, f| {
                        let _ = tx.try_send(t!(
                            "library-check-progress",
                            done = done,
                            total = total,
                            file = name(f)
                        ));
                    })
                    .map(|checked| (backups, Some(checked)))
                })
                .await;
            let _: Result<(), _> = this.update(cx, |w, cx| {
                w.library.busy = None;
                w.library.check_cancel = None;
                let mark = match &out {
                    Ok((backups, checked)) => archive_mark(backups, checked.as_ref()),
                    Err(_) => Status::Error,
                };
                w.status = match out {
                    Ok((backups, checked)) => archive_status(&backups, checked.as_ref()),
                    Err(e) => t!("status-library-check-failed", error = e.to_string()),
                };
                w.mark_status(mark);
                w.refresh_library(cx);
            });
        })
        .detach();
    }

    fn stop_archive_check(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = &self.library.check_cancel {
            c.store(true, Ordering::Relaxed);
            self.library.busy = Some(t!("library-stopping"));
            cx.notify();
        }
    }

    fn choose_backup_folder(&mut self, cx: &mut Context<Self>) {
        pick_path(
            cx,
            PickKind::Folders,
            &t!("library-use-as-backup"),
            |w, dir, cx| w.library_archive_task(Some(dir), false, cx),
        );
    }

    fn remove_backup_folder(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if let Some(lib) = &self.library.lib
            && let Err(e) = lib.remove_backup_folder(&dir)
        {
            self.tell_failed(t!("status-library-error", error = e.to_string()));
        }
        self.refresh_library(cx);
    }

    /// Accepts a changed file as it is now (reads it again; the file is not written).
    fn accept_changed_file(&mut self, file: i64, path: &std::path::Path, cx: &mut Context<Self>) {
        let Some(lib) = self.library.lib.clone() else {
            return;
        };
        let Some(held) = self.read_file(path, cx) else {
            return;
        };
        self.run_task(
            Task::new("Library", t!("library-accepting-change")),
            cx,
            move || lib.accept_current(file),
            move |w, r, cx| {
                drop(held);
                if let Err(e) = r {
                    w.tell_failed(t!("status-library-error", error = e.to_string()));
                }
                w.refresh_library(cx);
            },
        );
    }

    fn select_library_scan(&mut self, scan: i64, open: bool, cx: &mut Context<Self>) {
        let several = self.library.picked.len() > 1;
        self.library.picked.clear();
        self.library.keep_selected(scan);
        self.library.anchor = Some(scan);
        if several {
            self.refresh_menus(cx);
        }
        if open {
            self.library_open(scan, cx);
        }
        cx.notify();
    }

    pub(super) fn rate_library_scan(&mut self, scan: i64, stars: u8, cx: &mut Context<Self>) {
        let Some(lib) = &self.library.lib else { return };
        if let Err(e) = lib.set_rating(&[scan], (stars > 0).then_some(stars)) {
            self.tell_failed(t!("status-library-error", error = e.to_string()));
        }
        self.refresh_library(cx);
    }

    /// Puts a file's path on the clipboard as text.
    pub(super) fn copy_path(&mut self, path: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(path));
        self.status = t!("status-path-copied");
        cx.notify();
    }

    /// P, X and U: picks, rejects or clears the flag of the selected scans (issue 757). Only in
    /// Library and in a survey; the menu items do nothing elsewhere.
    pub(super) fn flag_library_scan(&mut self, flag: Flag, cx: &mut Context<Self>) {
        if !self.flags_scans() {
            return;
        }
        let scans = self.rating_targets();
        let Some(lib) = self.library.lib.as_ref().filter(|_| !scans.is_empty()) else {
            return;
        };
        let count = scans.len();
        self.status = match lib.set_flag(&scans, flag) {
            Ok(()) => match flag {
                Flag::Picked => t!("status-flag-picked", count = count),
                Flag::Rejected => t!("status-flag-rejected", count = count),
                Flag::None => t!("status-flag-cleared", count = count),
            },
            Err(e) => t!("status-library-error", error = e.to_string()),
        };
        self.refresh_library(cx);
    }

    /// The library scans that 0 to 5 rate (issue 730) and P, X and U flag: in a survey the
    /// outlined scan; in Library the selected scans; in Edit
    /// the picked pictures in the filmstrip, or the selected one, that are in the library.
    pub(super) fn rating_targets(&self) -> Vec<i64> {
        if let Some(s) = &self.library.survey {
            return s.outlined().into_iter().collect();
        }
        match self.mode() {
            super::Mode::Library => self.library_selection(),
            super::Mode::Edit => {
                let Some(i) = self.selected else {
                    return Vec::new();
                };
                let id = self.docs[i].id;
                let ids: Vec<u64> = if self.marked.contains(&id) && self.marked.len() > 1 {
                    self.marked.iter().copied().collect()
                } else {
                    vec![id]
                };
                let mut scans: Vec<i64> = ids
                    .iter()
                    .filter_map(|d| self.library.scan_of(*d))
                    .collect();
                scans.sort_unstable();
                scans.dedup();
                scans
            }
            super::Mode::Scan => Vec::new(),
        }
    }

    /// 0 to 5: sets the rating of the scans that [`Self::rating_targets`] names.
    pub(super) fn rate_selection(&mut self, stars: u8, cx: &mut Context<Self>) {
        let scans = self.rating_targets();
        let Some(lib) = &self.library.lib else { return };
        if scans.is_empty() {
            if self.mode() == super::Mode::Edit && self.selected.is_some() {
                self.status = t!("status-rating-not-in-library");
                cx.notify();
            }
            return;
        }
        if let Err(e) = lib.set_rating(&scans, (stars > 0).then_some(stars)) {
            self.tell_failed(t!("status-library-error", error = e.to_string()));
            return self.refresh_library(cx);
        }
        self.status = if stars == 0 {
            t!("status-rating-cleared", count = scans.len())
        } else {
            t!("status-rating-set", count = scans.len(), stars = stars)
        };
        self.refresh_library(cx);
    }

    fn library_virtual_copy(&mut self, scan: i64, cx: &mut Context<Self>) {
        let Some(lib) = self.library.lib.clone() else {
            return;
        };
        let n = lib.copies(scan).map_or(0, |c| c.len()) + 1;
        match lib.virtual_copy(scan, &t!("library-copy-name", n = n)) {
            Ok(id) => {
                self.status = t!("status-library-copy-made", n = n);
                self.library.selected = Some(id);
                self.library.anchor = Some(id);
                self.library.picked.clear();
                self.refresh_library(cx);
            }
            Err(e) => self.tell_failed(t!("status-library-error", error = e.to_string())),
        }
    }

    /// Opens a library scan in the workspace with its settings and history; a scan already
    /// open is shown.
    pub fn library_open(&mut self, scan: i64, cx: &mut Context<Self>) {
        self.library_open_with(scan, None, cx);
    }

    /// [`Self::library_open`], linking the document to the export it is opened from.
    pub(super) fn library_open_with(
        &mut self,
        scan: i64,
        link: Option<super::roundtrip::ExportLink>,
        cx: &mut Context<Self>,
    ) {
        self.close_survey(cx);
        let Some(lib) = self.library.lib.clone() else {
            return;
        };
        if let Some(i) = self.docs.iter().position(|d| {
            self.library
                .linked
                .get(&d.id)
                .is_some_and(|l| l.scan() == scan)
        }) {
            self.set_mode(super::mode::OPENED, cx);
            self.select(Some(i), cx);
            if let Some(l) = link {
                self.attach_export(self.docs[i].id, l, cx);
            }
            return;
        }
        let Ok(Some(row)) = lib.scan(scan) else {
            return;
        };
        if row.missing || !row.path.is_file() {
            self.tell_warning(t!(
                "status-library-file-missing",
                path = row.path.display().to_string()
            ));
            cx.notify();
            return;
        }
        let Some(held) = self.read_file(&row.path, cx) else {
            return;
        };
        self.library.next = Some(scan);
        if let Some(waiting) = self.library.opening.get_mut(&scan) {
            if link.is_some() {
                *waiting = link;
            }
            return;
        }
        self.library.opening.insert(scan, link);
        let task =
            Task::new("Opening", row.title()).status(t!("library-opening", name = row.title()));
        let path = row.path.clone();
        let store = self.library.scan_store();
        let side = self.settings.performance.working_side();
        self.run_task(
            task,
            cx,
            move || {
                let shown = scan_cache::open_quick(&path, store.as_ref(), side)?;
                let history = lib
                    .history(scan)
                    .map_err(|e| flexdrum_imaging::Error::Format(e.to_string()))?;
                Ok::<_, flexdrum_imaging::Error>((shown, history))
            },
            move |w, loaded, cx| {
                let _held = held;
                let link = w.library.opening.remove(&scan).flatten();
                // Clicks on several scans open them all, and the last one shows.
                let shows = w.library.next == Some(scan);
                match loaded {
                    Ok((shown, history)) => {
                        let id = w.alloc_doc();
                        let mut d = Doc::scan(id, row.title(), Some(row.path.clone()), shown);
                        d.opened = true;
                        w.docs.push(d);
                        let i = w.docs.len() - 1;
                        w.link_doc(i, scan, history, &row);
                        if shows {
                            w.set_mode(super::mode::OPENED, cx);
                            w.select(Some(i), cx);
                            w.status = t!("status-library-opened", name = row.title());
                        } else {
                            // Its filmstrip cell shows it.
                            w.ensure_render(i, cx);
                        }
                        w.remember_recent(row.path.clone(), cx);
                        if let Some(l) = link {
                            w.attach_export(id, l, cx);
                        }
                    }
                    Err(e) => w.tell_failed(t!(
                        "status-library-open-failed",
                        path = row.path.display().to_string(),
                        error = e.to_string()
                    )),
                }
            },
        );
    }

    /// Puts a document that was opened or scanned into the library (in the background) and
    /// links it, bringing back the library's settings and history when it has some.
    /// `hashes`: the file's hashes when the save that wrote it made them.
    pub(super) fn library_attach(
        &mut self,
        doc: u64,
        path: PathBuf,
        now: Now,
        hashes: Option<FileHashes>,
        cx: &mut Context<Self>,
    ) {
        let Some(lib) = self.library.lib.clone() else {
            return;
        };
        self.library.linking.insert(doc);
        let held = self.library.restore.files.read(&path);
        // Once the file is hashed, its view and focus map go into the cache.
        let store = self.library.scan_store();
        let side = self.settings.performance.working_side();
        let shown = self
            .docs
            .iter()
            .find(|d| d.id == doc && !d.quick)
            .map(|d| (d.view().clone(), d.focus.clone()));
        let was_quick = shown.is_none();
        cx.spawn(async move |this, cx| {
            let got = cx
                .background_executor()
                .spawn(async move {
                    let _held = held;
                    let id = lib.register_file(&path, now.timestamp(), hashes.as_ref())?;
                    if let (Some(store), Some((view, focus))) = (store, shown) {
                        store.keep(&path, side, &view, focus.as_deref());
                    }
                    Ok::<_, flexdrum_library::Error>((
                        id,
                        lib.history(id)?,
                        lib.scan(id)?.ok_or_else(|| {
                            flexdrum_library::Error::Other(t!("library-scan-vanished"))
                        })?,
                    ))
                })
                .await;
            let _ = this.update(cx, |w, cx| match got {
                Ok((scan, history, row)) => {
                    w.library.linking.remove(&doc);
                    // The full picture's view landed before the library knew the file.
                    if was_quick && let Some(i) = w.docs.iter().position(|d| d.id == doc) {
                        w.keep_view(i, cx);
                    }
                    if let Some(i) = w.docs.iter().position(|d| d.id == doc)
                        && !w.library.is_linked(doc)
                    {
                        w.link_doc(i, scan, history, &row);
                        if w.selected == Some(i) {
                            w.after_restore(i, cx);
                        }
                        // A survey of the marked pictures may be possible now.
                        w.refresh_menus(cx);
                    }
                    w.library.forget_thumb(scan);
                    if w.in_library() {
                        w.refresh_library(cx);
                    }
                    cx.notify();
                }
                Err(e) => {
                    // Its queued events are dropped on the next frame.
                    w.library.linking.remove(&doc);
                    log::info!("not added to the library: {e}");
                }
            });
        })
        .detach();
    }

    /// A library file was rewritten in place (a save): its size and hash follow, so it can
    /// still be found by content after a move. `hashes`: those the save made.
    pub(super) fn library_file_saved(
        &mut self,
        path: PathBuf,
        now: Now,
        hashes: FileHashes,
        cx: &mut Context<Self>,
    ) {
        let Some(lib) = self.library.lib.clone() else {
            return;
        };
        let held = self.library.restore.files.read(&path);
        cx.background_executor()
            .spawn(async move {
                let _held = held;
                if let Err(e) = lib.refresh_file(&path, now.timestamp(), Some(&hashes)) {
                    log::warn!("library: {e}");
                }
            })
            .detach();
    }

    /// Links document `i` to library scan `scan`. A document without edits of its own takes
    /// the library's current setting and its steps as undo and redo history; one with edits
    /// keeps them: its queued events (edits made while the link was pending) are written on the
    /// next frame.
    fn link_doc(&mut self, i: usize, scan: i64, h: History, row: &ScanRow) {
        if row.copy_of.is_some() {
            self.dens.is_copy(self.docs[i].id, scan);
        }
        let d = &mut self.docs[i];
        if let Some(first) = h.steps.first() {
            d.set_start(first.setting.clone());
        }
        if d.history_len() == (0, 0)
            && let Some(cur) = h.current_step()
        {
            let past = h.steps[..h.current]
                .iter()
                .map(|s| s.setting.clone())
                .collect();
            let future = h.steps[h.current + 1..]
                .iter()
                .map(|s| s.setting.clone())
                .collect();
            d.seed_history(past, cur.setting.clone(), future);
        }
        let mut history = ScanHistory::new(scan, h, row.roll_id.clone(), row.frame_no.clone());
        if let Some(lib) = &self.library.lib {
            self.library
                .snapshots
                .insert(scan, lib.snapshots(scan).unwrap_or_default());
            let catalog = d.doc().catalog();
            let roll = HistoryEvent::CatalogChanged {
                roll: catalog.as_ref().map(|c| c.roll.id.clone()),
                frame_no: catalog.and_then(|c| c.frame.frame_no),
            };
            history.apply(lib, [roll], clock::now().timestamp());
        }
        self.library.linked.insert(d.id, history);
    }

    /// Writes what happened to linked documents to the library (their recorded events: edits,
    /// undo and redo, roll changes) and redraws the thumbnails that changed. Called on every
    /// frame; cheap when nothing happened.
    pub(super) fn sync_library(&mut self, cx: &mut Context<Self>) {
        let lib = self.library.lib.clone();
        let now = clock::now().timestamp();
        let mut changed = Vec::new();
        let ui = &mut self.library;
        for d in &mut self.docs {
            let linking = ui.linking.contains(&d.id);
            let history = ui.linked.get_mut(&d.id);
            if let Some(scan) = drain_events(d, linking, history, lib.as_deref(), now) {
                let doc = d.doc();
                let view = d.view().clone();
                let dpi = doc.dpi_resized(doc.image.width(), view.width);
                let size = doc.scan_size();
                changed.push((scan, view, doc.dark_std_dev(), dpi, size, d.setting()));
            }
        }
        let Some(lib) = lib else { return };
        for (scan, view, dark, dpi, size, setting) in changed {
            self.library.forget_thumb(scan);
            let lib = lib.clone();
            let saved = cx.background_executor().spawn(async move {
                let small = view.downscale(flexdrum_library::THUMB_SIDE * 2);
                let dev = develop::develop(&small, &setting, dark, dpi, false);
                let shown = develop::orient_image(dev.image, &setting, size);
                if let Err(e) = lib.set_thumbnail(scan, &Thumb::from_developed(&shown)) {
                    log::warn!("library thumbnail: {e}");
                }
            });
            cx.spawn(async move |this, cx| {
                saved.await;
                // The old one may have loaded again before the new one was stored.
                let _ = this.update(cx, |w, cx| {
                    w.library.thumbs.forget(scan);
                    if w.in_library() {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    /// Makes `s` the selected document's setting as a new step labeled `label`.
    fn restore_setting(&mut self, s: ImageSetting, label: String, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        if self.docs[i].set_setting_labelled(s, label) {
            self.after_restore(i, cx);
        }
    }

    fn add_snapshot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(i), Some(lib)) = (self.selected, self.library.lib.clone()) else {
            return;
        };
        let Some(scan) = self.library.scan_of(self.docs[i].id) else {
            return;
        };
        let input = self.library.snap_name.clone();
        let typed = input
            .as_ref()
            .map(|e| e.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let n = self.library.snapshots.get(&scan).map_or(0, Vec::len) + 1;
        let name = if typed.is_empty() {
            t!("library-snapshot-name", n = n)
        } else {
            typed
        };
        match lib.add_snapshot(scan, &name, &self.docs[i].setting()) {
            Ok(_) => {
                self.status = t!("status-library-snapshot-saved", name = name.clone());
                self.library
                    .snapshots
                    .insert(scan, lib.snapshots(scan).unwrap_or_default());
                if let Some(e) = input {
                    e.update(cx, |st, cx| st.set_value("", window, cx));
                }
            }
            Err(e) => self.tell_failed(t!("status-library-error", error = e.to_string())),
        }
        cx.notify();
    }

    /// A virtual copy of the selected document's scan, opened next to it.
    fn copy_open_doc(&mut self, cx: &mut Context<Self>) {
        let (Some(i), Some(lib)) = (self.selected, self.library.lib.clone()) else {
            return;
        };
        let Some(scan) = self.library.scan_of(self.docs[i].id) else {
            return;
        };
        let n = lib.copies(scan).map_or(0, |c| c.len()) + 1;
        match lib.virtual_copy(scan, &t!("library-copy-name", n = n)) {
            Ok(copy) => self.library_open(copy, cx),
            Err(e) => self.tell_failed(t!("status-library-error", error = e.to_string())),
        }
    }

    /// Creates the text fields once (they need the window), then writes finished edits.
    pub(super) fn library_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.survey_frame(cx);
        if self.library.search.is_none() {
            let search = cx.new(|cx| {
                InputState::new(window, cx).placeholder(t!("library-search-placeholder"))
            });
            let sub = cx.subscribe_in(
                &search,
                window,
                |this: &mut Self, input, ev: &InputEvent, _, cx| {
                    if let InputEvent::Change = ev {
                        let v = input.read(cx).value().to_string();
                        this.set_library_filter(|f| f.text = v, cx);
                    }
                },
            );
            self._subscriptions.push(sub);
            self.library.search = Some(search);
            self.library.snap_name = Some(cx.new(|cx| {
                InputState::new(window, cx).placeholder(t!("library-snapshot-placeholder"))
            }));
        }
        self.sync_library(cx);
    }

    // ---- drawing ---------------------------------------------------------------------------

    /// The content of the History panel: the selected library picture's steps, its snapshots and
    /// Virtual copy. A picture that is not in the library has no history.
    pub(super) fn history_list(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let mut panel = div().v_flex().w_full().gap_1();
        let linked = self
            .selected
            .and_then(|i| self.library.linked.get(&self.docs[i].id).map(|l| (i, l)));
        let Some((i, link)) = linked else {
            return panel.child(tid(
                "history-none",
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(if self.selected.is_some() {
                        t!("history-not-in-library")
                    } else {
                        t!("history-no-picture")
                    }),
            ));
        };
        let mut list = div().v_flex().gap(px(1.));
        let h = link.history();
        let n = h.steps.len();
        for (k, step) in h.steps.iter().enumerate().rev().take(STEPS_SHOWN) {
            let current = k == h.current;
            let undone = k > h.current;
            let doc_id = self.docs[i].id;
            list = list.child(tid(
                format_args!("hist-step-{k}"),
                div()
                    .id(("hist-step", k))
                    .h_flex()
                    .gap_2()
                    .px_2()
                    .py(px(3.))
                    .rounded(px(4.))
                    .text_role(TextRole::Caption, cx)
                    .selected_row(current, cx)
                    .when(current, |d| d.font_semibold())
                    .when(undone, |d| d.text_color(row_muted(&p)))
                    .when(!current, |d| d.cursor_pointer().hover(|d| d.bg(p.hover)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(step.label.clone()),
                    )
                    .child(
                        div()
                            .text_color(row_muted(&p))
                            .child(when(step.created, clock::now())),
                    )
                    // Looks the step up on click: cloning every shown step's setting into its
                    // handler on each render cost more than the click ever does.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if current {
                            return;
                        }
                        let Some(step) = this
                            .library
                            .linked
                            .get(&doc_id)
                            .and_then(|l| l.history().steps.get(k))
                        else {
                            return;
                        };
                        let (s, label) = (step.setting.clone(), step.label.clone());
                        this.restore_setting(s, t!("library-restore", name = label), cx);
                    })),
            ));
        }
        if n > STEPS_SHOWN {
            list = list.child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .numeric()
                    .text_color(p.muted)
                    .px_2()
                    .child({
                        let older = n - STEPS_SHOWN;
                        t!("library-older-steps", count = older)
                    }),
            );
        }
        panel = panel.child(list);
        let scan = link.scan();
        let snaps = self
            .library
            .snapshots
            .get(&scan)
            .map_or(&[][..], Vec::as_slice);
        let mut row = div().h_flex().gap_1().mt_2().items_center();
        if let Some(input) = &self.library.snap_name {
            row = row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(tid("snap-name", Input::new(input).xsmall())),
            );
        }
        row = row.child(tid(
            "snap-add",
            button("snap-add", ButtonKind::Secondary, ButtonSize::XSmall, cx)
                .icon(icon(IconName::BookmarkPlus))
                .label(t!("library-snapshot"))
                .tooltip(t!("library-snapshot-tip"))
                .on_click(cx.listener(|this, _, window, cx| this.add_snapshot(window, cx))),
        ));
        panel = panel.child(row);
        for (k, sn) in snaps.iter().enumerate() {
            panel = panel.child(tid(
                format_args!("snap-{k}"),
                div()
                    .id(("snap", k))
                    .h_flex()
                    .gap_2()
                    .px_2()
                    .py(px(3.))
                    .rounded(px(4.))
                    .text_role(TextRole::Caption, cx)
                    .cursor_pointer()
                    .hover(|d| d.bg(p.hover))
                    .child(icon(IconName::Bookmark).xsmall())
                    .child(div().flex_1().min_w_0().truncate().child(sn.name.clone()))
                    .child(
                        div()
                            .text_color(row_muted(&p))
                            .child(when(sn.created, clock::now())),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let Some(sn) = this.library.snapshots.get(&scan).and_then(|v| v.get(k))
                        else {
                            return;
                        };
                        let (s, name) = (sn.setting.clone(), sn.name.clone());
                        this.restore_setting(s, t!("library-restore", name = name), cx);
                    })),
            ));
        }
        panel.child(
            div().h_flex().mt_2().child(tid(
                "virtual-copy",
                button("virtual-copy", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                    .icon(icon(IconName::CopyPlus))
                    .label(t!("library-virtual-copy"))
                    .tooltip(t!("library-virtual-copy-tip"))
                    .on_click(cx.listener(|this, _, _, cx| this.copy_open_doc(cx))),
            )),
        )
    }

    /// The Library view: filters, the grid of scans, the selected scan's details.
    pub(super) fn library_view(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let ui = &self.library;
        let Some(_) = &ui.lib else {
            return div()
                .flex_1()
                .v_flex()
                .items_center()
                .justify_center()
                .bg(p.viewer)
                .text_color(p.muted)
                .child(t!(
                    "library-not-opened",
                    error = ui.error.clone().unwrap_or_default()
                ));
        };
        if let Some(s) = &ui.survey {
            return div().size_full().child(self.survey_view(s, cx));
        }
        div()
            .h_flex()
            .size_full()
            .min_w_0()
            .child(self.library_sidebar(cx))
            .child(if ui.report.open {
                self.roll_report_view(cx)
            } else {
                self.library_grid(cx)
            })
            // Nothing to show details of until the library has scans; a report takes the room.
            .when(ui.counts.1 > 0 && !ui.report.open, |d| {
                d.child(self.library_detail(cx))
            })
    }

    fn library_sidebar(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let ui = &self.library;
        let f = &ui.filter;
        let (rolls, scans, missing) = ui.counts;
        let mut side = div()
            .id("lib-side")
            .v_flex()
            .w(px(250.))
            .flex_shrink_0()
            .h_full()
            .px_3()
            .pb_4()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(p.border)
            .bg(p.panel)
            .child(section_header(
                "lib-head",
                &t!("library-title"),
                None,
                None,
                cx,
            ))
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .numeric()
                    .text_color(p.muted)
                    .pb_2()
                    .child(t!("library-counts", scans = scans, rolls = rolls))
                    .when(missing > 0, |d| {
                        let text = t!("library-missing-files", count = missing);
                        d.child(status_caption(Status::Warn, text, cx).text_color(p.fg))
                    }),
            );
        if let Some(search) = &ui.search {
            side = side.child(tid(
                "lib-search",
                Input::new(search)
                    .small()
                    .prefix(icon(IconName::Search).xsmall()),
            ));
        }
        side = side.child(
            div()
                .h_flex()
                .gap_1()
                .pt_2()
                .child(tid(
                    "lib-import",
                    button("lib-import", ButtonKind::Secondary, ButtonSize::XSmall, cx)
                        .icon(icon(IconName::FolderInput))
                        .label(t!("library-import"))
                        .tooltip(if mixes_files_and_folders(cx) {
                            t!("library-import-tip")
                        } else {
                            t!("library-import-files-tip")
                        })
                        .disabled(ui.busy.is_some())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.choose_library_import(files_or_folders(cx), cx)
                        })),
                ))
                .when(!mixes_files_and_folders(cx), |d| {
                    d.child(tid(
                        "lib-import-folder",
                        button(
                            "lib-import-folder",
                            ButtonKind::Secondary,
                            ButtonSize::XSmall,
                            cx,
                        )
                        .icon(icon(IconName::Folder))
                        .tooltip(t!("library-import-folder-tip"))
                        .disabled(ui.busy.is_some())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.choose_library_import(PickKind::Folders, cx)
                        })),
                    ))
                })
                .child(tid(
                    "lib-relink",
                    button("lib-relink", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                        .icon(icon(IconName::Link))
                        .label(t!("library-relink"))
                        .tooltip(t!("library-relink-tip"))
                        .disabled(ui.busy.is_some())
                        .on_click(cx.listener(|this, _, _, cx| this.choose_library_relink(cx))),
                )),
        );
        if let Some(b) = &ui.busy {
            side = side.child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .pt_1()
                    .child(b.clone()),
            );
        }

        // Rolls.
        side = side.child(section_header(
            "lib-rolls",
            &t!("library-rolls"),
            None,
            None,
            cx,
        ));
        let roll_row = |id: String, label: String, n: i64, on: bool| {
            div()
                .id(SharedString::from(id))
                .h_flex()
                .gap_2()
                .px_2()
                .py(px(3.))
                .rounded(px(4.))
                .text_role(TextRole::Caption, cx)
                .numeric()
                .cursor_pointer()
                .selected_row(on, cx)
                .when(!on, |d| d.hover(|d| d.bg(p.hover)))
                .child(div().flex_1().min_w_0().truncate().child(label))
                .child(n.to_string())
        };
        side = side.child(tid(
            "lib-roll-all",
            roll_row(
                "lib-roll-all".into(),
                t!("library-all-scans"),
                scans,
                f.roll.is_none(),
            )
            .on_click(cx.listener(|this, _, _, cx| this.set_library_filter(|f| f.roll = None, cx))),
        ));
        for (k, (id, label, n)) in ui.rolls.iter().enumerate() {
            let on = f.roll.as_deref() == Some(id.as_str());
            let rid = id.clone();
            let label = if label.trim().is_empty() {
                id.clone()
            } else {
                label.clone()
            };
            side = side.child(tid(
                format_args!("lib-roll-{k}"),
                roll_row(format!("lib-roll-{k}"), label, *n, on).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let r = (!on).then(|| rid.clone());
                        this.set_library_filter(|f| f.roll = r, cx)
                    },
                )),
            ));
        }

        // Film.
        side = side.child(section_header(
            "lib-films",
            &t!("library-film"),
            None,
            None,
            cx,
        ));
        let mut films = segmented(cx);
        for (id, label, value) in [
            ("lib-film-any", t!("library-any"), None),
            (
                "lib-film-neg",
                film_label("ColorNegative"),
                Some("ColorNegative"),
            ),
            ("lib-film-bw", film_label("BwNegative"), Some("BwNegative")),
            ("lib-film-pos", film_label("Positive"), Some("Positive")),
        ] {
            let on = f.film.as_deref() == value;
            films = films.child(
                segment(id, &label, None, on, false, cx).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.set_library_filter(|f| f.film = value.map(str::to_string), cx)
                    },
                )),
            );
        }
        side = side.child(films);

        // Stock.
        if !ui.stocks.is_empty() {
            side = side.child(section_header(
                "lib-stocks",
                &t!("library-film-stock"),
                None,
                None,
                cx,
            ));
            let mut chips = div().h_flex().flex_wrap().gap_1();
            for (k, st) in ui.stocks.iter().enumerate() {
                let on = f
                    .stock
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(st));
                let value = st.clone();
                chips = chips.child(tid(
                    format_args!("lib-stock-{k}"),
                    div()
                        .id(("lib-stock", k))
                        .px_2()
                        .py(px(2.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(p.border)
                        .text_role(TextRole::Caption, cx)
                        .cursor_pointer()
                        .when(on, |d| d.bg(p.accent).text_color(p.accent_fg))
                        .when(!on, |d| d.hover(|d| d.bg(p.hover)))
                        .child(st.clone())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let v = (!on).then(|| value.clone());
                            this.set_library_filter(|f| f.stock = v, cx)
                        })),
                ));
            }
            side = side.child(chips);
        }

        // Rating.
        side = side.child(section_header(
            "lib-ratings",
            &t!("library-rating"),
            None,
            None,
            cx,
        ));
        let mut stars = segmented(cx);
        for n in 0..=5u8 {
            let on = f.min_rating.unwrap_or(0) == n;
            let label = if n == 0 {
                t!("library-any")
            } else {
                t!("library-rating-at-least", n = n)
            };
            stars = stars.child(
                segment(format!("lib-rating-{n}"), &label, None, on, false, cx).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.set_library_filter(|f| f.min_rating = (n > 0).then_some(n), cx)
                    }),
                ),
            );
        }
        side = side.child(stars);

        // Flag (issue 757).
        side = side.child(section_header(
            "lib-flags",
            &t!("library-flag"),
            None,
            None,
            cx,
        ));
        let mut flags = segmented(cx);
        for (key, flag, label) in [
            ("any", None, t!("library-any")),
            ("picked", Some(Flag::Picked), t!("library-flag-picked")),
            (
                "rejected",
                Some(Flag::Rejected),
                t!("library-flag-rejected"),
            ),
        ] {
            flags =
                flags.child(
                    segment(
                        format!("lib-flag-{key}"),
                        &label,
                        None,
                        f.flag == flag,
                        false,
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_library_filter(|f| f.flag = flag, cx)
                    })),
                );
        }
        side = side.child(flags);
        let (missing_only, problems_only) = (f.missing_only, f.problems_only);
        side = side.child(
            div()
                .v_flex()
                .items_start()
                .pt_2()
                .child(tid(
                    "lib-missing",
                    button("lib-missing", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                        .icon(icon(IconName::TriangleAlert))
                        .toggle_on(missing_only, IconName::TriangleAlert, cx)
                        .label(t!("library-missing-only"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_library_filter(|f| f.missing_only = !missing_only, cx)
                        })),
                ))
                .child(tid(
                    "lib-problems",
                    button("lib-problems", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                        .icon(icon(IconName::TriangleAlert))
                        .toggle_on(problems_only, IconName::TriangleAlert, cx)
                        .label(t!("library-problems-only"))
                        .tooltip(t!("library-problems-only-tip"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_library_filter(|f| f.problems_only = !problems_only, cx)
                        })),
                )),
        );
        side.child(
            div()
                .mt_3()
                .pt_3()
                .border_t_1()
                .border_color(p.border)
                .child(self.contact_sheet_button(cx)),
        )
        .child(self.followed_folders(cx))
        .child(self.archive_health(cx))
    }

    /// Archive health in one line ("Archive: 6 of 6 OK"), which opens the details (issue 731):
    /// how much of the archive was verified, files with something wrong, and how many verified
    /// backup copies the scans have.
    fn archive_health(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let ui = &self.library;
        let s = &ui.fixity;
        let bad = ui.problems.len();
        let checked = s.files - s.never_checked;
        let archive = archive_line(s.files, s.never_checked, bad as i64);
        let line = match archive {
            ArchiveLine::NoFiles => t!("library-archive-no-files"),
            ArchiveLine::NotChecked => t!("library-archive-not-checked"),
            ArchiveLine::Partly => {
                t!("library-archive-partly", checked = checked, files = s.files)
            }
            ArchiveLine::Ok => t!("library-archive-ok", ok = s.ok, files = s.files),
            ArchiveLine::Problems => t!("library-archive-problems", count = bad),
        };
        let open = ui.archive_open;
        let mut sec = div().v_flex().gap_1().child(
            section_header("lib-archive", &line, Some(archive.mark()), Some(!open), cx).on_click(
                cx.listener(|this, _, _, cx| {
                    this.library.archive_open = !this.library.archive_open;
                    cx.notify();
                }),
            ),
        );
        if !open {
            return sec;
        }
        let checking = ui.check_cancel.is_some();
        let caption = |text: String| {
            div()
                .text_role(TextRole::Caption, cx)
                .numeric()
                .text_color(p.muted)
                .child(text)
        };
        // With no file checked, the header line above says so.
        let any_checked = s.never_checked < s.files;
        if any_checked {
            sec = sec.child(caption(match s.oldest_verified {
                Some(at) => t!(
                    "library-health-checked-oldest",
                    verified = checked,
                    files = s.files,
                    oldest = when(at, clock::now())
                ),
                None => t!(
                    "library-health-checked",
                    verified = checked,
                    files = s.files
                ),
            }));
        }
        if let Some(at) = s.last_run {
            sec = sec.child(caption(t!(
                "library-health-last-run",
                when = when(at, clock::now())
            )));
        }
        sec = sec.child(caption(t!(
            "library-health-backups",
            none = s.no_backup,
            one = s.one_backup,
            more = s.many_backups
        )));
        if bad > 0 || any_checked {
            sec = sec.child(if bad == 0 {
                // No green check while there are files that nobody checked.
                let mark = match s.never_checked {
                    0 => Status::Ok,
                    _ => Status::Off,
                };
                status_caption(mark, t!("library-health-fine"), cx)
            } else {
                status_caption(
                    Status::Error,
                    t!("library-health-problems", count = bad),
                    cx,
                )
            });
        }
        for (k, pr) in ui.problems.iter().enumerate().take(8) {
            let name = pr
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let path = pr.path.clone();
            let accepted = pr.path.clone();
            let file = pr.file_id;
            let accept = !matches!(pr.status, FixityStatus::Missing);
            sec = sec.child(
                div()
                    .h_flex()
                    .gap_1()
                    .items_center()
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .text_role(TextRole::Caption, cx)
                            .child(div().truncate().child(name))
                            .child(status_caption(
                                fixity_mark(pr.status),
                                crate::labels::fixity(pr.status),
                                cx,
                            )),
                    )
                    .child(tid(
                        format_args!("fix-reveal-{k}"),
                        button(
                            SharedString::from(format!("fix-reveal-{k}")),
                            ButtonKind::Ghost,
                            ButtonSize::XSmall,
                            cx,
                        )
                        .icon(icon(IconName::FolderOpen))
                        .tooltip(crate::i18n::reveal_label())
                        .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&path))),
                    ))
                    .children(self.restore_button(
                        format!("fix-restore-{k}").into(),
                        file,
                        pr.status,
                        pr.backup_copies,
                        true,
                        cx,
                    ))
                    .when(accept, |d| {
                        d.child(tid(
                            format_args!("fix-accept-{k}"),
                            button(
                                SharedString::from(format!("fix-accept-{k}")),
                                ButtonKind::Ghost,
                                ButtonSize::XSmall,
                                cx,
                            )
                            .icon(icon(IconName::Check))
                            .tooltip(t!("library-accept-tip"))
                            .on_click(cx.listener(
                                move |this, _, _, cx| this.accept_changed_file(file, &accepted, cx),
                            )),
                        ))
                    }),
            );
        }
        if bad > 8 {
            let more = bad - 8;
            sec = sec.child(caption(t!("library-health-more", count = more)));
        }
        sec = sec.child(div().h_flex().gap_1().pt_1().child(tid(
            "fix-check",
            if checking {
                button("fix-check", ButtonKind::Danger, ButtonSize::XSmall, cx)
                    .icon(icon(IconName::SquareDashed))
                    .label(t!("library-stop"))
                    .on_click(cx.listener(|this, _, _, cx| this.stop_archive_check(cx)))
            } else {
                button("fix-check", ButtonKind::Secondary, ButtonSize::XSmall, cx)
                    .icon(icon(IconName::CircleCheck))
                    .label(t!("library-check-all"))
                    .tooltip(t!("library-check-all-tip"))
                    .disabled(ui.busy.is_some())
                    .on_click(
                        cx.listener(|this, _, _, cx| this.library_archive_task(None, true, cx)),
                    )
            },
        )));
        for (k, dir) in ui.backups.iter().enumerate() {
            let d = dir.clone();
            sec = sec.child(
                div()
                    .h_flex()
                    .gap_1()
                    .items_center()
                    .text_role(TextRole::Caption, cx)
                    .child(icon(IconName::HardDriveDownload).xsmall())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(dir.display().to_string()),
                    )
                    .child(tid(
                        format_args!("fix-backup-remove-{k}"),
                        button(
                            SharedString::from(format!("fix-backup-remove-{k}")),
                            ButtonKind::Ghost,
                            ButtonSize::XSmall,
                            cx,
                        )
                        .label(t!("library-remove"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.remove_backup_folder(d.clone(), cx)
                        })),
                    )),
            );
        }
        sec.child(tid(
            "fix-backup-add",
            button("fix-backup-add", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                .icon(icon(IconName::HardDriveDownload))
                .label(t!("library-add-backup"))
                .tooltip(t!("library-add-backup-tip"))
                .disabled(ui.busy.is_some())
                .on_click(cx.listener(|this, _, _, cx| this.choose_backup_folder(cx))),
        ))
    }

    /// The Edit mode's filmstrip after the open documents (issue 684): the scans of the
    /// Library's set (its roll, search and filters) that are not open, at most
    /// [`STRIP_SHOWN`]. A click opens one in Edit.
    /// The Library scans the Edit filmstrip shows, in the Library's order.
    pub(super) fn strip_scans(&self) -> Vec<&ScanRow> {
        self.library
            .results
            .iter()
            .filter(|r| !r.missing)
            .take(STRIP_SHOWN)
            .collect()
    }

    /// The Edit filmstrip's Library part: a divider, then the set in the Library's order, as
    /// Lightroom's filmstrip does. A scan that is open shows its document's cell from `open`
    /// (by scan id) in its place, so opening a scan does not move it.
    pub(super) fn library_strip(
        &self,
        open: &mut HashMap<i64, AnyElement>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = palette(cx);
        let ui = &self.library;
        let rows = self.strip_scans();
        if rows.is_empty() {
            return Vec::new();
        }
        let set = match &ui.filter.roll {
            Some(roll) => ui
                .rolls
                .iter()
                .find(|(id, _, _)| id == roll)
                .map_or_else(|| roll.clone(), |(_, label, _)| label.clone()),
            None => t!("strip-library-all"),
        };
        let caption = p.type_scale.size(TextRole::Caption);
        let mut out = Vec::with_capacity(rows.len() + 1);
        // Where the open documents end and the library's set begins.
        out.push(
            tid(
                "strip-library",
                super::filmstrip::separator(IconName::LibraryBig, set, cx),
            )
            .into_any_element(),
        );
        for (k, r) in rows.into_iter().enumerate() {
            let scan = r.id;
            if let Some(cell) = open.remove(&scan) {
                out.push(cell);
                continue;
            }
            // Built only when it shows: the set has up to `STRIP_SHOWN` cells.
            let ws = cx.weak_entity();
            let cell = lazy_cell(
                px(STRIP_CELL_W),
                move |window| {
                    let rem = f32::from(window.rem_size());
                    let gap = 0.125 * rem; // `gap_0p5`
                    let parts = [5., 5., 1., 1., STRIP_PIC_H, gap, gap];
                    stacked_height(window, &parts, 2., caption)
                },
                move |_, cx| {
                    ws.update(cx, |this, cx| {
                        this.want_thumbs(&[scan], cx);
                        let r = this.library.results.iter().find(|r| r.id == scan)?;
                        Some(this.strip_scan_cell(k, r, cx))
                    })
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| div().into_any_element())
                },
            );
            out.push(tid(format_args!("strip-lib-{k}"), cell).into_any_element());
        }
        out
    }

    /// The filmstrip cell of a scan of the Library's set that is not open.
    fn strip_scan_cell(&self, k: usize, r: &ScanRow, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let ui = &self.library;
        let scan = r.id;
        let pic = match ui.thumbs.get(r.id) {
            Some(t) => div().size_full().child(
                img(ImageSource::Render(t.clone()))
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            ),
            None => div().size_full().bg(p.raised),
        };
        // The same card as an open document's, so opening a scan changes only its outline:
        // the engine chip (by the filmstrip's rule) and the file type, written on disk.
        let film = serde_json::from_value::<develop::Film>(r.film.clone().into()).ok();
        let engine = serde_json::from_value::<develop::EngineKind>(r.engine.clone().into())
            .ok()
            .filter(|&e| {
                !film.is_some_and(|f| f.is_positive()) || e != develop::EngineKind::Classic
            });
        let thumb = div()
            .relative()
            .w_full()
            .h(px(STRIP_PIC_H))
            .rounded(px(4.))
            .overflow_hidden()
            .bg(p.viewer)
            .child(pic)
            .child(Self::strip_badge(
                IconName::Check,
                super::filmstrip::file_kind(Some(&r.path)),
                p.ok,
                gpui_kit::black(),
                cx,
            ))
            .children(engine.map(|e| {
                div()
                    .absolute()
                    .left(px(4.))
                    .top(px(4.))
                    .child(Self::strip_chip(crate::labels::engine(e), cx))
            }));
        let sub = [r.stock.clone(), Some(film_label(&r.film))]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let cell = div()
            .id(("strip-lib", k))
            .v_flex()
            .gap_0p5()
            .w(px(STRIP_CELL_W))
            .p(px(5.))
            .rounded(px(7.))
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .cursor_pointer()
            .hover(|d| d.bg(p.hover))
            .on_click(cx.listener(move |this, _, _, cx| this.library_open(scan, cx)))
            .child(thumb)
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .truncate()
                    .child(one_line(r.title())),
            )
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(row_muted(&p))
                    .truncate()
                    .child(one_line(sub)),
            );
        self.with_strip_menu(cell, StripCell::Scan(scan), cx)
            .into_any_element()
    }

    fn library_grid(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let ui = &self.library;
        if ui.counts.1 == 0 {
            if !ui.loaded {
                return div().id("lib-grid-area").flex_1().h_full().bg(p.app);
            }
            return self.library_empty(cx);
        }
        let (ws, seen) = (cx.weak_entity(), cx.weak_entity());
        let grid = lazy_grid(
            ui.cells.len(),
            GRID_GAP,
            &ui.grid,
            self.scan_cell_size(cx),
            move |i, _, cx| {
                ws.update(cx, |this, cx| {
                    let c = this.library.cells.get(i)?;
                    let k = c.row();
                    let r = this.library.results.get(k)?;
                    let cell = this.scan_cell(r, ("lib-scan", k).into(), c.copies(), cx);
                    Some(tid(format_args!("lib-scan-{k}"), div().child(cell)).into_any_element())
                })
                .ok()
                .flatten()
                .unwrap_or_else(|| div().into_any_element())
            },
            move |cells, again, _, cx| {
                let _ = seen.update(cx, |this, cx| this.library_grid_drawn(cells, again, cx));
            },
        );
        let head = div()
            .h_flex()
            .justify_between()
            .flex_shrink_0()
            .px_3()
            .pt_3()
            .text_role(TextRole::Caption, cx)
            .numeric()
            .text_color(p.muted)
            .child(t!("library-scan-count", count = ui.total()))
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .items_center()
                    // An open stack covers this row and has the button itself.
                    .children(
                        (ui.stack.open.is_none())
                            .then(|| self.survey_button(cx))
                            .flatten(),
                    )
                    .child(self.sort_menu(cx))
                    .child(self.cell_size_buttons(cx))
                    .children(self.roll_report_button(cx)),
            );
        let empty = ui.results.is_empty().then(|| {
            div()
                .p_6()
                .text_role(TextRole::Body, cx)
                .text_color(p.muted)
                .child(t!("library-no-match"))
        });
        let scroll = div()
            .id("lib-grid")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&ui.grid.scroll)
            .children(empty)
            .child(div().p_3().child(grid));
        div()
            .id("lib-grid-area")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .v_flex()
            .bg(p.app)
            .child(head)
            .child(scroll)
            .children(self.stack_panel(cx))
    }

    /// The size of a scan's cell in the grid.
    fn scan_cell_size(&self, cx: &App) -> impl Fn(&Window) -> Size<Pixels> + use<> {
        let (cell_w, pic_h) = cell_size::size(self.settings.library_cell);
        let caption = palette(cx).type_scale.size(TextRole::Caption);
        move |window| {
            let rem = f32::from(window.rem_size());
            let (pad, gap) = (0.375 * rem, 0.25 * rem); // `p_1p5`, `gap_1`
            let parts = [pad, pad, 1., 1., pic_h, gap, gap];
            size(px(cell_w), stacked_height(window, &parts, 2., caption))
        }
    }

    /// The grid was drawn with `cells` in view: loads their thumbnails, and those of half a
    /// screen above and below, which show next.
    fn library_grid_drawn(&mut self, cells: Range<usize>, again: bool, cx: &mut Context<Self>) {
        let ui = &mut self.library;
        let near = cells.len() / 2;
        let end = (cells.end + near).min(ui.cells.len());
        let row = |c: &stack::Cell| ui.results[c.row()].id;
        let above = ui.cells[cells.start.saturating_sub(near)..cells.start].iter();
        let mut scans: Vec<i64> = ui.selected.into_iter().collect();
        scans.extend(ui.cells[cells.start..end].iter().chain(above).map(row));
        ui.thumbs.next_view();
        self.want_thumbs(&scans, cx);
        if again {
            let ws = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = ws.update(cx, |_, cx| cx.notify());
            });
        }
    }

    /// One scan's cell in the grid or in an open stack; `copies` > 0 draws it as a stack whose
    /// click opens it.
    fn scan_cell(
        &self,
        r: &ScanRow,
        id: ElementId,
        copies: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let ui = &self.library;
        let selected = ui.is_selected(r.id);
        let scan = r.id;
        let (cell_w, pic_h) = cell_size::size(self.settings.library_cell);
        let pic = match ui.thumbs.get(r.id) {
            Some(t) => div().size_full().child(
                img(ImageSource::Render(t.clone()))
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            ),
            None => div().size_full().bg(p.raised),
        };
        let sub = [r.stock.clone(), Some(film_label(&r.film))]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let stars = r.rating.filter(|n| *n > 0).map(|n| "★".repeat(n as usize));
        let cell = div()
            .id(id)
            .v_flex()
            .w(px(cell_w))
            .p_1p5()
            .gap_1()
            .rounded(px(6.))
            .border_1()
            .border_color(if selected {
                selection_ring(&p)
            } else {
                p.border
            })
            .when(copies > 0, |d| d.bg(p.app))
            .when(selected, |d| d.bg(selection_fill(&p)))
            .cursor_pointer()
            .hover(|d| d.bg(p.hover))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                // The keys go to the grid, not on to the search field.
                window.focus(&this.focus, cx);
                if this.extend_library_selection(scan, ev.modifiers(), cx) {
                    return;
                }
                let open = ev.click_count() >= 2;
                if copies > 0 && !open {
                    this.open_stack(scan, cx)
                } else {
                    this.select_library_scan(scan, open, cx)
                }
            }))
            .child(
                div()
                    .relative()
                    .h(px(pic_h))
                    .rounded(px(4.))
                    .overflow_hidden()
                    .bg(p.viewer)
                    // A rejected scan dims, so the keepers stand out (issue 757).
                    .child(pic.when(r.flag == Flag::Rejected, |d| d.opacity(0.35)))
                    .when(r.flag != Flag::None, |d| {
                        let (text, bg, fg) = if r.flag == Flag::Picked {
                            (t!("library-badge-picked"), p.accent, p.accent_fg)
                        } else {
                            (
                                t!("library-badge-rejected"),
                                gpui_kit::black().opacity(0.7),
                                gpui_kit::white(),
                            )
                        };
                        d.child(
                            div()
                                .absolute()
                                .left(px(4.))
                                .bottom(px(4.))
                                .child(badge(text, bg, fg, cx)),
                        )
                    })
                    .when(r.missing, |d| {
                        d.child(div().absolute().left(px(4.)).top(px(4.)).child(badge(
                            t!("library-badge-missing"),
                            p.danger,
                            gpui_kit::white(),
                            cx,
                        )))
                    })
                    .when(copies > 0, |d| {
                        d.child(div().absolute().right(px(4.)).top(px(4.)).child(badge(
                            t!("library-badge-stack", count = copies),
                            p.accent,
                            p.accent_fg,
                            cx,
                        )))
                    })
                    .when(copies == 0 && r.copy_of.is_some(), |d| {
                        d.child(div().absolute().right(px(4.)).top(px(4.)).child(badge(
                            t!("library-badge-copy"),
                            gpui_kit::black().opacity(0.7),
                            gpui_kit::white(),
                            cx,
                        )))
                    }),
            )
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .font_semibold()
                    .truncate()
                    .child(one_line(r.title())),
            )
            .child(
                div()
                    .h_flex()
                    .gap_1()
                    .text_role(TextRole::Caption, cx)
                    .numeric()
                    .text_color(row_muted(&p))
                    .child(div().flex_1().min_w_0().truncate().child(one_line(sub)))
                    .children(stars.map(|s| div().flex_shrink_0().text_color(p.warn).child(s))),
            );
        // The keys go to the grid here too. Before the menu opens: when it closes, it gives the
        // focus back to what had it then.
        let cell =
            cell.capture_any_mouse_down(cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                if ev.button == MouseButton::Right {
                    window.focus(&this.focus, cx);
                }
            }));
        let cell = self.with_strip_menu(cell, StripCell::Library(scan), cx);
        if copies == 0 {
            return cell.into_any_element();
        }
        // Paper edges: two cards under the cell, a little lower and to the right, in the gap
        // between the cells.
        let edge = |n: f32| {
            div()
                .absolute()
                .left(px(4. * n))
                .top(px(4. * n))
                .w(px(cell_w))
                .h_full()
                .rounded(px(6.))
                .border_1()
                .border_color(p.muted.opacity(0.5))
                .bg(p.raised)
        };
        div()
            .relative()
            .child(edge(2.))
            .child(edge(1.))
            .child(cell)
            .into_any_element()
    }

    fn library_detail(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let ui = &self.library;
        let mut panel = div()
            .id("lib-detail")
            .v_flex()
            .w(px(280.))
            .flex_shrink_0()
            .h_full()
            .px_3()
            .pb_4()
            .gap_1()
            .overflow_y_scroll()
            .border_l_1()
            .border_color(p.border)
            .bg(p.panel);
        let Some(r) = ui
            .selected
            .and_then(|s| ui.results.iter().find(|r| r.id == s))
        else {
            return panel.child(
                div()
                    .pt_4()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(t!("library-detail-hint")),
            );
        };
        let scan = r.id;
        panel = panel
            .child(section_header(
                "lib-detail-head",
                &t!("library-scan"),
                None,
                None,
                cx,
            ))
            .child(
                div()
                    .h(px(170.))
                    .rounded(px(4.))
                    .overflow_hidden()
                    .bg(p.viewer)
                    .children(ui.thumbs.get(scan).map(|t| {
                        img(ImageSource::Render(t.clone()))
                            .size_full()
                            .object_fit(ObjectFit::Contain)
                    })),
            )
            .child(div().text_role(TextRole::Title, cx).pt_1().child(r.title()));
        let line = |k: String, v: String| {
            div()
                .h_flex()
                .gap_2()
                .text_role(TextRole::Caption, cx)
                .numeric()
                .child(div().w(px(70.)).text_color(p.muted).child(k))
                .child(div().flex_1().min_w_0().truncate().child(v))
        };
        let marked = |k: String, v: String, mark: Option<Status>| match mark {
            None => line(k, v),
            Some(m) => div()
                .h_flex()
                .items_start()
                .gap_2()
                .text_role(TextRole::Caption, cx)
                .numeric()
                .child(div().w(px(70.)).text_color(p.muted).child(k))
                .child(status_caption(m, v, cx).flex_1().min_w_0()),
        };
        let fields = [
            (t!("library-field-roll"), r.roll_label.clone()),
            (t!("library-field-frame"), r.frame_no.clone()),
            (t!("library-film-stock"), r.stock.clone()),
            (t!("library-field-camera"), r.camera.clone()),
            (t!("library-field-caption"), r.caption.clone()),
            (t!("library-film"), Some(film_label(&r.film))),
            (t!("library-field-engine"), engine_label(&r.engine)),
            (
                t!("library-field-size"),
                Some(t!(
                    "library-size",
                    width = r.width,
                    height = r.height,
                    dpi = crate::i18n::decimal(r.dpi, 0)
                )),
            ),
            (t!("library-field-shot"), r.captured.clone()),
            (
                t!("library-field-scanned"),
                r.scanned.map(|t| when(t, clock::now())),
            ),
            (t!("library-field-edits"), {
                let steps = (r.steps - 1).max(0);
                Some(t!("library-edits", count = steps))
            }),
        ];
        for (k, v) in fields {
            if let Some(v) = v.filter(|v| !v.is_empty()) {
                panel = panel.child(line(k, v));
            }
        }
        // A check from before the file went missing says nothing about it now.
        let status = match r.missing {
            true => Some(FixityStatus::Missing),
            false => r.fixity.as_deref().and_then(FixityStatus::parse),
        };
        panel = panel
            .child(marked(
                t!("library-field-verified"),
                match (r.verified_at, status) {
                    (Some(t), Some(FixityStatus::Ok) | None) => when(t, clock::now()),
                    (_, Some(st)) => crate::labels::fixity(st),
                    (None, _) => t!("library-not-yet"),
                },
                // No mark for a file that nobody checked yet.
                status
                    .filter(|_| r.verified_at.is_some() || r.missing)
                    .map(fixity_mark),
            ))
            .child(line(
                t!("library-field-backups"),
                t!("library-backup-copies", count = r.backup_copies),
            ));
        if let Some(b) = status.filter(|_| !r.missing).and_then(|st| {
            let id = "lib-restore".into();
            self.restore_button(id, r.file_id, st, r.backup_copies, false, cx)
        }) {
            panel = panel.child(div().h_flex().child(b));
        }
        // The whole path, wrapped, so the file can be found on disk, with buttons to show it
        // in the file manager and to copy it (issue 732).
        let path = r.path.clone();
        let shown = path.display().to_string();
        panel = panel.child(
            div()
                .h_flex()
                .items_start()
                .gap_2()
                .text_role(TextRole::Caption, cx)
                .child(
                    div()
                        .w(px(70.))
                        .flex_shrink_0()
                        .text_color(p.muted)
                        .child(t!("library-field-file")),
                )
                .child(tid(
                    "lib-path",
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .child(shown.clone()),
                )),
        );
        panel = panel.child(
            div()
                .h_flex()
                .flex_wrap()
                .gap_1()
                .child(tid(
                    "lib-reveal",
                    button("lib-reveal", ButtonKind::Ghost, ButtonSize::Small, cx)
                        .icon(icon(IconName::FolderOpen))
                        .label(crate::i18n::reveal_label())
                        .unavailable(r.missing)
                        .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&path))),
                ))
                .child(tid(
                    "lib-copy-path",
                    button("lib-copy-path", ButtonKind::Ghost, ButtonSize::Small, cx)
                        .icon(icon(IconName::Copy))
                        .label(t!("library-copy-path"))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.copy_path(shown.clone(), cx)),
                        ),
                )),
        );
        if r.missing {
            panel = panel.child(self.missing_file(scan, cx));
        }
        let mut stars = div().h_flex().gap(px(2.)).pt_1();
        let rating = r.rating.unwrap_or(0);
        for n in 1..=5u8 {
            stars = stars.child(tid(
                format_args!("lib-rate-{n}"),
                div()
                    .id(("lib-rate", n as usize))
                    .cursor_pointer()
                    .px(px(1.))
                    // The stars are glyphs sized as icons, not text, so they keep their own size.
                    .text_base()
                    .text_color(if n <= rating { p.warn } else { p.muted })
                    .child(if n <= rating { "★" } else { "☆" })
                    .tooltip({
                        // The key that sets this rating, as the issue asks (730).
                        let tip = shortcuts::with_hint(
                            &t!("action-rate", stars = n),
                            &format!("Rate{n}"),
                            cx,
                        );
                        move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip.clone())
                                .build(window, cx)
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        // Clicking the current rating clears it.
                        let v = if n == rating { 0 } else { n };
                        this.rate_library_scan(scan, v, cx)
                    })),
            ));
        }
        panel = panel.child(stars);
        panel = panel.child(
            div()
                .h_flex()
                .gap_1()
                .pt_2()
                .child(tid(
                    "lib-open",
                    button("lib-open", ButtonKind::Primary, ButtonSize::Small, cx)
                        .icon(icon(IconName::FolderOpen))
                        .label(t!("library-open"))
                        .unavailable(r.missing)
                        .on_click(cx.listener(move |this, _, _, cx| this.library_open(scan, cx))),
                ))
                .child(tid(
                    "lib-copy",
                    button("lib-copy", ButtonKind::Ghost, ButtonSize::Small, cx)
                        .icon(icon(IconName::CopyPlus))
                        .label(t!("library-virtual-copy"))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.library_virtual_copy(scan, cx)),
                        ),
                )),
        );
        panel = panel.child(self.remove_button(cx));
        if let Some(snaps) = ui.snapshots.get(&scan).filter(|s| !s.is_empty()) {
            panel = panel.child(section_header(
                "lib-snaps",
                &t!("library-snapshots"),
                None,
                None,
                cx,
            ));
            for s in snaps {
                panel = panel.child(
                    div()
                        .h_flex()
                        .gap_2()
                        .text_role(TextRole::Caption, cx)
                        .numeric()
                        .child(icon(IconName::Bookmark).xsmall())
                        .child(div().flex_1().min_w_0().truncate().child(s.name.clone()))
                        .child(
                            div()
                                .text_color(p.muted)
                                .child(when(s.created, clock::now())),
                        ),
                );
            }
        }
        panel
    }

    /// The library's part of the UI test state.
    pub(super) fn library_state(&self) -> String {
        let ui = &self.library;
        let mut out = format!(
            "library: {} open={} scans={} rolls={} missing={} shown={} total={} selected={:?} cell={}\n",
            if ui.lib.is_some() {
                "ok"
            } else {
                "unavailable"
            },
            self.in_library(),
            ui.counts.1,
            ui.counts.0,
            ui.counts.2,
            ui.results.len(),
            ui.total(),
            ui.selected,
            self.settings.library_cell,
        );
        out += &format!(
            "library grid: sort={:?} drawn={:?}\n",
            self.settings.library_sort,
            ui.grid.drawn()
        );
        out += &self.library_files_state();
        if ui.picked.len() > 1 {
            out += &format!("library selection: {}\n", self.library_selection().len());
        }
        out += &self.survey_state();
        let f = &ui.fixity;
        out += &format!(
            "archive: files={} checked={} ok={} damaged={} metadata={} changed={} missing={} \
             backups={}/{}/{} checking={}\n",
            f.files,
            f.files - f.never_checked,
            f.ok,
            f.damaged,
            f.metadata_changed,
            f.changed_outside,
            f.missing,
            f.no_backup,
            f.one_backup,
            f.many_backups,
            ui.check_cancel.is_some(),
        );
        for p in &ui.problems {
            out += &format!(
                "archive problem: {} | {} | copies={}\n",
                p.path
                    .file_name()
                    .map(|n| n.to_string_lossy())
                    .unwrap_or_default(),
                p.status.as_str(),
                p.backup_copies
            );
        }
        out += &ui.sheet.state();
        for (k, r) in ui.results.iter().enumerate().take(40) {
            out += &format!(
                "lib {k}: {} | stock={} film={} rating={} steps={} missing={} thumb={} \
                 fixity={} backups={} flag={:?}\n",
                r.title(),
                r.stock.clone().unwrap_or_default(),
                r.film,
                r.rating.unwrap_or(0),
                r.steps,
                r.missing,
                ui.thumbs.get(r.id).is_some(),
                r.fixity.as_deref().unwrap_or("-"),
                r.backup_copies,
                r.flag,
            );
        }
        out += &self.roll_report_state();
        out += &self.stack_state();
        let mut linked: Vec<_> = ui.linked.iter().collect();
        linked.sort_by_key(|(d, _)| **d);
        for (doc, l) in linked {
            let snaps = ui
                .snapshots
                .get(&l.scan())
                .map(|s| {
                    s.iter()
                        .map(|s| s.name.clone())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            out += &format!(
                "linked doc {doc}: scan={} steps={} current={} step=\"{}\" snapshots=[{snaps}]\n",
                l.scan(),
                l.history().steps.len(),
                l.history().current,
                l.history().current_step().map_or("", |s| s.label.as_str()),
            );
        }
        out
    }
}

/// What the sidebar's one line says about the archive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArchiveLine {
    NoFiles,
    NotChecked,
    /// Nothing is wrong so far, but some files were never read back.
    Partly,
    Ok,
    Problems,
}

impl ArchiveLine {
    /// Green only when every file was read back: a check that is not complete proves nothing
    /// about the other files.
    fn mark(self) -> Status {
        match self {
            ArchiveLine::NoFiles | ArchiveLine::NotChecked | ArchiveLine::Partly => Status::Off,
            ArchiveLine::Ok => Status::Ok,
            ArchiveLine::Problems => Status::Error,
        }
    }
}

/// `files` scans' files, of which `never_checked` were never read back and `bad` need a
/// check. A problem always shows, whatever else is true.
fn archive_line(files: i64, never_checked: i64, bad: i64) -> ArchiveLine {
    if bad > 0 {
        ArchiveLine::Problems
    } else if files == 0 {
        ArchiveLine::NoFiles
    } else if never_checked == files {
        ArchiveLine::NotChecked
    } else if never_checked > 0 {
        ArchiveLine::Partly
    } else {
        ArchiveLine::Ok
    }
}

#[cfg(test)]
mod archive_tests {
    use super::{ArchiveLine, Status, archive_line};

    #[test]
    fn the_archive_line_puts_problems_first() {
        assert_eq!(archive_line(0, 0, 0), ArchiveLine::NoFiles);
        assert_eq!(archive_line(6, 6, 0), ArchiveLine::NotChecked);
        assert_eq!(archive_line(6, 2, 0), ArchiveLine::Partly);
        assert_eq!(archive_line(6, 0, 0), ArchiveLine::Ok);
        // A missing file counts, also when no file was read back.
        assert_eq!(archive_line(6, 6, 1), ArchiveLine::Problems);
        // A check that is not complete is not green.
        assert_eq!(archive_line(6, 2, 0).mark(), Status::Off);
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's `test` attribute would come with it.
    use std::sync::Arc;

    use flexdrum_imaging::settings::ImageSetting;
    use flexdrum_imaging::workflow;
    use flexdrum_library::{BackupReport, FixityReport, Library, ScanHistory};

    use super::{Status, archive_mark, archive_status, drain_events, when};

    #[test]
    fn the_archive_status_names_missing_folders_and_a_stop() {
        let done = BackupReport::default();
        let stopped = BackupReport {
            cancelled: true,
            ..Default::default()
        };
        let away = BackupReport {
            unavailable: vec!["/Volumes/A".into(), "/Volumes/B".into()],
            ..Default::default()
        };
        let checked = FixityReport {
            checked: 3,
            ok: 3,
            ..Default::default()
        };
        assert_eq!(
            archive_status(&done, None),
            "Search for backup copies complete"
        );
        assert_eq!(
            archive_status(&stopped, None),
            "Search for backup copies stopped before the end"
        );
        assert_eq!(
            archive_status(&away, None),
            "Search for backup copies not complete. \
             Backup folders not available: /Volumes/A, /Volumes/B"
        );
        let both = archive_status(&away, Some(&checked));
        assert!(both.starts_with("Archive checked: 3 files correct"));
        assert!(both.ends_with("not available: /Volumes/A, /Volumes/B"));
        assert!(!archive_status(&done, Some(&checked)).contains("available"));

        // Green only for a complete run that found nothing wrong and left nothing out.
        assert_eq!(archive_mark(&done, None), Status::Ok);
        assert_eq!(archive_mark(&done, Some(&checked)), Status::Ok);
        assert_eq!(archive_mark(&stopped, None), Status::Off);
        assert_eq!(archive_mark(&away, Some(&checked)), Status::Warn);
        let left_out = FixityReport {
            skipped_offline: 1,
            ..Default::default()
        };
        assert_eq!(archive_mark(&done, Some(&left_out)), Status::Warn);
    }

    #[test]
    fn times_show_the_clock_not_now() {
        use chrono::TimeZone;
        let now = chrono::Local
            .with_ymd_and_hms(2026, 12, 20, 14, 0, 0)
            .single()
            .unwrap();
        let at = |d, h, m| {
            chrono::Local
                .with_ymd_and_hms(2026, 12, d, h, m, 0)
                .single()
                .unwrap()
                .timestamp()
        };
        assert_eq!(when(at(20, 13, 59), now), "Today 13:59");
        assert_eq!(when(at(19, 8, 12), now), "Yesterday 08:12");
        assert_eq!(when(at(17, 8, 12), now), "2026-12-17 08:12");
    }
    use crate::doc::{Kind, OpenDoc, Step};
    use flexdrum_library::fixtures;

    const NOW: i64 = 1_800_000_000;

    #[test]
    fn detail_names_the_engine_not_its_stored_value() {
        assert_eq!(super::engine_label("Classic").as_deref(), Some("FlexColor"));
        assert_eq!(super::engine_label("Print").as_deref(), Some("Print"));
        assert_eq!(super::engine_label("something else"), None);
    }

    fn brightness(d: &OpenDoc, v: i64) -> ImageSetting {
        let mut s = d.setting();
        s.correction.brightness = Some(v);
        s
    }

    #[test]
    fn edits_made_while_the_link_is_pending_reach_the_library() {
        let dir = std::env::temp_dir().join(format!("flexdrum-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let files = fixtures::write_folder(&dir).unwrap();
        let lib = Library::open_in_memory().unwrap();
        let doc = workflow::open_scan_file(&files[0]).unwrap();
        let view = Arc::new(doc.image.load().unwrap().downscale(64));
        let kind = Kind::Scan {
            path: Some(files[0].clone()),
        };
        let mut d = OpenDoc::new(1, "a".into(), kind, doc, view);

        // Frames go by while the scan is being added: the edits stay queued.
        let (b3, b6) = (brightness(&d, 3), brightness(&d, 6));
        d.set_setting(b3, Step::New);
        assert_eq!(drain_events(&mut d, true, None, Some(&lib), NOW), None);
        d.set_setting(b6.clone(), Step::New);
        assert!(d.undo() && d.redo());
        assert_eq!(drain_events(&mut d, true, None, Some(&lib), NOW), None);

        // The link resolves; the next frame writes them in order.
        let scan = lib.register_file(&files[0], NOW, None).unwrap();
        let row = lib.scan(scan).unwrap().unwrap();
        let mut h = ScanHistory::new(scan, lib.history(scan).unwrap(), row.roll_id, row.frame_no);
        assert_eq!(
            drain_events(&mut d, false, Some(&mut h), Some(&lib), NOW),
            Some(scan)
        );
        let stored = lib.history(scan).unwrap();
        let labels: Vec<_> = stored.steps.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, ["As scanned", "Brightness +3", "Brightness +6"]);
        assert_eq!(stored.current, 2);
        assert_eq!(lib.current_setting(scan).unwrap(), Some(b6));
        assert_eq!(h.history().current, 2);

        // A document that is not linked has its events dropped.
        d.set_setting(brightness(&d, 9), Step::New);
        assert_eq!(drain_events(&mut d, false, None, Some(&lib), NOW), None);
        assert!(d.take_events().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
