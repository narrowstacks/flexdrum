//! Batch export (FlexColor's Batch Save): the filmstrip's marked documents, or the scans selected
//! in the Library (open or not, see `library/export.rs`), exported in one go,
//! each with one or several presets (the export sheet also queues its several presets here),
//! one after another in the background through the one export path (`flexdrum_library::export`:
//! linked and recorded when "link exports" is on, each checked once written).
//! Opt-in, a checked export's source 3F then goes to the Trash. Exports run beside the scanner
//! queue (CPU work, not scanner jobs), show in the queue popover and end in the batch log.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use flexdrum_imaging::dng::DngContent;
use flexdrum_imaging::document::{ExportOptions, ScanDocument};
use flexdrum_imaging::export::{ExportSpec, Format};
use flexdrum_imaging::naming::{NameFields, Target};
use flexdrum_library::export::{self, ExportJob, Exported, Source, Write};
use flexdrum_library::presets::ExportPreset;
use flexdrum_library::settings::ExportSettings;
use flexdrum_library::{Library, ScanRow};
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::*;

use super::export_draft;
use super::library::{InUse, refreshed};
use super::status::outcome;
use super::testid::tid;
use super::{Sheet, Workspace};
use crate::doc::Kind;
use crate::joblog::{self, Record, Status};
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::status::Status as MarkStatus;
use crate::widgets::{ButtonKind, ButtonSize, Unavailable, button, checkbox};

/// What a batch export wrote before presets (FlexColor's Batch Save choices), still read from
/// old settings files: `BatchSettings::preset` names a preset now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LegacyBatchPreset {
    #[default]
    Normal,
    Preview,
    Dng,
    Flat,
}

impl LegacyBatchPreset {
    /// The preset that does the same now. A DNG followed the DNG content in Settings.
    pub fn preset_name(self, dng: DngContent) -> &'static str {
        match self {
            LegacyBatchPreset::Normal => export_draft::SETTINGS,
            LegacyBatchPreset::Preview => "Web JPEG",
            LegacyBatchPreset::Dng if dng == DngContent::Scan => "Raw negative DNG",
            LegacyBatchPreset::Dng => "Raw DNG",
            LegacyBatchPreset::Flat => "Flat positive",
        }
    }
}

/// The presets a batch can use: every listed one but 3F, which is saved, not exported.
/// Not the export sheet's "Last used": it changes with each export, so a batch could not keep it.
pub(in crate::workspace) fn batch_presets(list: Vec<ExportPreset>) -> Vec<ExportPreset> {
    list.into_iter()
        .filter(|p| p.spec().is_some() && p.name != export_draft::LAST_USED)
        .collect()
}

/// Where one export is.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::workspace) enum ExportState {
    Waiting,
    Running,
    Done,
    Failed(String),
}

/// What an export writes, taken when it is queued, so that edits made while earlier files of the
/// run are written do not reach the later ones. The pixels are shared, not copied.
#[derive(Clone)]
struct Snapshot {
    doc: Arc<ScanDocument>,
    opts: ExportOptions,
    /// The scan to link to; none with Link exports off.
    source: Option<(PathBuf, Option<i64>)>,
    /// A Library scan that is not open: keeps a restore away from its file.
    held: Option<Arc<InUse>>,
}

/// What an [`ExportDoc`] is written from.
pub(in crate::workspace) enum DocFrom {
    /// The document, as it is now.
    Ready(Arc<ScanDocument>),
    /// A Library scan that is not open: its file and settings are read before it is queued.
    Library { scan: i64, path: PathBuf },
    /// It could not be read, and why.
    Failed(String),
}

/// A scan to export.
pub(in crate::workspace) struct ExportDoc {
    /// The open document's id, or a new one.
    pub id: u64,
    pub name: String,
    pub from: DocFrom,
    /// Pixels of the full scan, for the disk space.
    pub size: (usize, usize),
    /// The scan file and its library scan, which a linked export records.
    pub source: Option<(PathBuf, Option<i64>)>,
    /// The 3F that can go to the Trash after the exports.
    pub trash: Option<PathBuf>,
    pub held: Option<Arc<InUse>>,
}

#[derive(Clone)]
pub(in crate::workspace) struct ExportItem {
    pub id: u64,
    /// The run it was queued in: its document's other files in that run share the source.
    run: u64,
    /// The document exported (its id).
    doc: u64,
    pub name: String,
    pub path: PathBuf,
    pub spec: ExportSpec,
    /// Taken when the export starts.
    snapshot: Option<Snapshot>,
    /// `path` is a new, empty file that holds the name until the export is written.
    reserved: bool,
    /// The 3F to move to the Trash once every export of the document in this run checks out.
    trash: Option<PathBuf>,
    /// Another export of the document in this run failed, so its 3F stays.
    keep_source: bool,
    /// Asked for in the export sheet: counts and opens like a single export.
    from_sheet: bool,
    pub state: ExportState,
    /// What happened to the source: "moved to the Trash", or why it was kept.
    pub source_note: Option<String>,
}

/// Exports to queue: every document with every preset.
pub(in crate::workspace) struct ExportRun {
    pub docs: Vec<ExportDoc>,
    /// None of them a 3F, which is saved, not exported.
    pub presets: Vec<ExportPreset>,
    /// The folder and file stem from the export sheet; `None` names each file by the exports'
    /// file name preset in the output folder.
    pub place: Option<(PathBuf, String)>,
    /// Move each source 3F to the Trash after its exports check out.
    pub trash: bool,
}

#[derive(Default)]
pub(in crate::workspace) struct BatchExport {
    pub items: Vec<ExportItem>,
    next: u64,
    running: bool,
    /// The first run queued since no export was active: the end of the last one counts the
    /// failures from here.
    batch_from: u64,
    /// The sheet's "move to the Trash" box; off every time the sheet opens.
    trash: bool,
    /// The Library scans that the sheet exports; `None` for the marked documents.
    pub scans: Option<Vec<ScanRow>>,
    /// A run that waits for an answer about the disk space.
    held: Option<ExportRun>,
}

/// The source 3F of a scan document, when it has one on disk.
fn source_3f(kind: &Kind) -> Option<PathBuf> {
    let Kind::Scan { path: Some(p) } = kind else {
        return None;
    };
    let ext = p.extension()?.to_string_lossy().to_ascii_lowercase();
    matches!(ext.as_str(), "fff" | "3f").then(|| p.clone())
}

/// The source an export is linked to: none when the batch moves that 3F to the Trash, so no
/// export is ever recorded against a file that is gone from where the library knows it (a
/// restored 3F is found again by its hash through Relink).
fn unlinked_note() -> String {
    t!("export-unlinked-note")
}

/// Removes the file that held the name of an export that was not written.
fn release_name(e: &ExportItem) {
    if e.reserved && std::fs::metadata(&e.path).is_ok_and(|m| m.is_file() && m.len() == 0) {
        let _ = std::fs::remove_file(&e.path);
    }
}

/// The presets in `list` named `first` and `also`. When `first` is gone, the others stay; when
/// all are gone, the first in the list.
fn picked(list: &[ExportPreset], first: &str, also: &[String]) -> Vec<ExportPreset> {
    let named: Vec<ExportPreset> = list
        .iter()
        .filter(|p| {
            p.name.eq_ignore_ascii_case(first.trim())
                || also.iter().any(|n| n.eq_ignore_ascii_case(&p.name))
        })
        .cloned()
        .collect();
    if named.is_empty() {
        list.first().cloned().into_iter().collect()
    } else {
        named
    }
}

/// What moves to the Trash with the export `items[k]`: its source, when this is the document's
/// last file of the run and none of them failed. The note says why a source stays instead.
fn trash_with(items: &[ExportItem], k: usize) -> (Option<PathBuf>, Option<String>) {
    let e = &items[k];
    let more = items
        .iter()
        .any(|o| o.id != e.id && same_source(o, e) && o.state == ExportState::Waiting);
    match &e.trash {
        Some(src) if !more && e.keep_source => {
            let path = src.display().to_string();
            (None, Some(crate::t!("bx-source-kept", path = path)))
        }
        Some(src) if !more => (Some(src.clone()), None),
        _ => (None, None),
    }
}

/// The failed exports of run `from` and the runs after it.
fn failed_since(items: &[ExportItem], from: u64) -> usize {
    items
        .iter()
        .filter(|e| e.run >= from && matches!(e.state, ExportState::Failed(_)))
        .count()
}

/// Two files of one document in one run.
fn same_source(a: &ExportItem, b: &ExportItem) -> bool {
    a.run == b.run && a.doc == b.doc
}

/// After a failure of `items[k]`, its document's other exports of the run keep the source.
fn keep_source_of(items: &mut [ExportItem], k: usize) {
    let failed = items[k].clone();
    for o in items.iter_mut().filter(|o| same_source(o, &failed)) {
        o.keep_source = true;
    }
}

fn linked_source<T>(source: Option<T>, trash: Option<&Path>) -> Option<T> {
    source.filter(|_| trash.is_none())
}

/// Writes one export through the one export path (linked and recorded when `job` has a source,
/// always read back), then moves `trash` to the Trash when it checked out. The export result,
/// and what happened to the source.
fn export_one(
    job: &ExportJob,
    lib: Option<&Library>,
    trash: Option<&Path>,
) -> (Result<Exported, String>, Option<String>) {
    let checked = export::run(job, lib).map_err(|e| e.to_string());
    let note = trash.map(|src| match &checked {
        Err(_) => crate::t!("bx-source-kept", path = src.display().to_string()),
        Ok(_) => match move_to_trash(src) {
            Ok(()) => crate::t!(
                "bx-source-trashed",
                trash = crate::i18n::trash_label(),
                path = src.display().to_string()
            ),
            Err(e) => crate::t!(
                "bx-source-kept-error",
                error = e.to_string(),
                path = src.display().to_string()
            ),
        },
    });
    let auto = matches!(&checked, Ok(done) if done.auto_dust);
    let note = match (auto.then(|| crate::t!("ai-dust-export-auto")), note) {
        (Some(a), Some(n)) => Some(crate::t!("status-with-note", status = n, note = a)),
        (a, n) => a.or(n),
    };
    (checked, note)
}

/// The status line of an export with the note of [`export_one`] after it. What happened to the
/// source goes on in the same sentence; the note about the dust is a sentence of its own.
fn with_note(status: &str, note: &str) -> String {
    if note.starts_with(&crate::t!("ai-dust-export-auto")) {
        t!("status-with-note", status = status, note = note)
    } else {
        t!("status-with-source-note", status = status, note = note)
    }
}

/// Moves `src` to the Trash; into `$FLEXDRUM_TRASH_DIR` instead when that is set (the UI test
/// harness sets it, so tests never touch the user's Trash).
fn move_to_trash(src: &Path) -> Result<(), String> {
    let Some(dir) = std::env::var_os("FLEXDRUM_TRASH_DIR") else {
        return crate::platform::move_to_trash(src);
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name = src.file_name().ok_or("not a file")?;
    std::fs::rename(src, dir.join(name)).map_err(|e| e.to_string())
}

/// A preset name as the test ids and state lines spell it: "Web JPEG" is `web-jpeg`.
fn preset_key(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

impl Workspace {
    /// The presets batch exports use, in list order: the ones chosen, else what an old settings
    /// file chose, else Settings. Never a 3F, never empty.
    fn batch_picks(&self) -> Vec<ExportPreset> {
        let list = batch_presets(self.export_list());
        let b = &self.settings.batch;
        let name = if b.preset.is_empty() {
            b.export_preset
                .preset_name(self.settings.export.dng_content)
        } else {
            b.preset.as_str()
        };
        picked(&list, name, &b.also)
    }

    /// Ticks or unticks a preset in the batch sheet. The last tick stays.
    fn toggle_batch_preset(&mut self, name: &str, cx: &mut Context<Self>) {
        let mut names: Vec<String> = self.batch_picks().into_iter().map(|p| p.name).collect();
        match names.iter().position(|n| n == name) {
            Some(_) if names.len() == 1 => return,
            Some(k) => {
                names.remove(k);
            }
            None => names.push(name.to_string()),
        }
        self.settings.batch.preset = names.remove(0);
        self.settings.batch.also = names;
        self.save_settings(cx);
        cx.notify();
    }

    /// The documents a batch export takes, by index: the marked ones (the selected one when
    /// none are marked), scans only.
    pub(in crate::workspace) fn export_docs(&self) -> Vec<usize> {
        let marked: Vec<usize> = (0..self.docs.len())
            .filter(|&i| self.marked.contains(&self.docs[i].id))
            .collect();
        let pick = if marked.is_empty() {
            self.selected.into_iter().collect()
        } else {
            marked
        };
        pick.into_iter()
            .filter(|&i| !self.docs[i].is_preview())
            .collect()
    }

    /// File > Export Marked: the batch export sheet.
    pub(in crate::workspace) fn open_batch_export(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.export_docs().is_empty() {
            self.status = t!("status-batch-nothing");
            cx.notify();
            return;
        }
        self.open_batch_sheet(None, window, cx);
    }

    /// Opens the batch export sheet for the Library's `scans`, or for the marked documents.
    pub(in crate::workspace) fn open_batch_sheet(
        &mut self,
        scans: Option<Vec<ScanRow>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.bx.trash = false;
        self.bx.scans = scans;
        self.open_sheet(Sheet::BatchExport, window, cx);
    }

    /// Document `i` as it is now, to export.
    pub(in crate::workspace) fn export_doc(&self, i: usize) -> ExportDoc {
        let d = &self.docs[i];
        let image = &d.doc().image;
        ExportDoc {
            id: d.id,
            name: d.name.clone(),
            size: (image.width(), image.height()),
            from: DocFrom::Ready(d.doc().clone()),
            source: self.export_source(i),
            trash: source_3f(d.kind()),
            held: None,
        }
    }

    /// Queues an export of every scan of the sheet, with each chosen preset, and starts them.
    fn start_batch_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let docs = match self.bx.scans.take() {
            Some(rows) => rows.iter().map(|r| self.export_library_doc(r)).collect(),
            None => {
                let docs = self.export_docs().into_iter();
                docs.map(|i| self.export_doc(i)).collect()
            }
        };
        let run = ExportRun {
            docs,
            presets: export_draft::distinct(self.batch_picks()),
            place: None,
            trash: std::mem::take(&mut self.bx.trash),
        };
        self.close_sheet(window, cx);
        self.queue_exports(run, cx);
    }

    /// Goes on with the exports that waited for an answer about the disk space.
    pub(in crate::workspace) fn queue_held_exports(&mut self, cx: &mut Context<Self>) {
        if let Some(run) = self.bx.held.take() {
            self.queue_exports(run, cx);
        }
    }

    /// Queues every document of `run` with every preset, document by document, and starts them.
    /// Asks first when the disk has no room; reads the Library scans that are not open.
    pub(in crate::workspace) fn queue_exports(&mut self, run: ExportRun, cx: &mut Context<Self>) {
        let specs: Vec<ExportSpec> = run.presets.iter().filter_map(ExportPreset::spec).collect();
        let sizes = run.docs.iter().map(|d| d.size);
        let need: u64 = sizes
            .flat_map(|(w, h)| specs.iter().map(move |spec| export_bytes(spec, w, h)))
            .sum();
        let dir = match &run.place {
            Some((dir, _)) => dir.clone(),
            None => self.output_dir(),
        };
        if !self.disk_room_for(super::disk_space::DiskWhat::Export, dir, need, cx) {
            self.bx.held = Some(run);
            return;
        }
        let unread = |d: &ExportDoc| matches!(d.from, DocFrom::Library { .. });
        if run.docs.iter().any(unread) {
            self.read_library_docs(run, cx);
        } else {
            self.queue_read_exports(run, cx);
        }
    }

    /// Queues the documents of `run`, which are all read.
    pub(in crate::workspace) fn queue_read_exports(
        &mut self,
        run: ExportRun,
        cx: &mut Context<Self>,
    ) {
        let writes: Vec<(ExportSpec, ExportSettings)> = run
            .presets
            .iter()
            .filter_map(|p| Some((p.spec()?, self.export_settings().with_preset(p))))
            .collect();
        let now = crate::clock::now();
        let run_id = self.bx.next + 1;
        if self.exports_active() == 0 {
            self.bx.batch_from = run_id;
        }
        let mut taken: HashSet<PathBuf> = HashSet::new();
        let mut queued = 0;
        for d in run.docs {
            let first = self.bx.items.len();
            let (doc, targets) = match d.from {
                DocFrom::Ready(doc) => {
                    let fields = NameFields::of_document(
                        &doc,
                        &doc.current(),
                        &d.name,
                        &self.settings.export,
                        now.naive_local(),
                    );
                    let targets = self.export_targets(&fields, &run.presets, run.place.as_ref());
                    (Some(doc), targets)
                }
                // Read before this; there is nothing to write from.
                DocFrom::Library { .. } => continue,
                DocFrom::Failed(e) => {
                    let failed = writes.iter().map(|_| Err(std::io::Error::other(e.clone())));
                    (None, failed.collect())
                }
            };
            // Linked like a single export: off, the library is not involved.
            let source = d.source.filter(|_| self.settings.link_exports);
            for ((spec, settings), target) in writes.iter().zip(targets) {
                let reserved = matches!(target, Ok(Target::New(_)));
                let (path, state) = match target {
                    Ok(Target::Skipped(p)) => {
                        (p, ExportState::Failed(crate::t!("bx-skipped-exists")))
                    }
                    Ok(t) => {
                        let p = t.path().map(Path::to_path_buf).unwrap_or_default();
                        // Two documents named alike must not write one file: the second would
                        // replace an export whose source may already be in the Trash.
                        if taken.insert(p.clone()) {
                            (p, ExportState::Waiting)
                        } else {
                            (p, ExportState::Failed(crate::t!("bx-same-name")))
                        }
                    }
                    Err(e) => (PathBuf::new(), ExportState::Failed(e.to_string())),
                };
                if state == ExportState::Waiting {
                    queued += 1;
                }
                self.bx.next += 1;
                let doc = doc.clone().filter(|_| state == ExportState::Waiting);
                self.bx.items.push(ExportItem {
                    id: self.bx.next,
                    run: run_id,
                    doc: d.id,
                    name: d.name.clone(),
                    path,
                    spec: spec.clone(),
                    snapshot: doc.map(|doc| Snapshot {
                        doc,
                        opts: self.export_options_for(settings),
                        source: source.clone(),
                        held: d.held.clone(),
                    }),
                    reserved,
                    trash: d.trash.clone().filter(|_| run.trash),
                    keep_source: false,
                    from_sheet: run.place.is_some(),
                    state,
                    source_note: None,
                });
            }
            for k in first..self.bx.items.len() {
                let item = self.bx.items[k].clone();
                if let ExportState::Failed(e) = &item.state {
                    keep_source_of(&mut self.bx.items, k);
                    self.log_export(&item, Err(e.clone()), now);
                }
            }
        }
        if queued > 0 {
            self.status = t!("status-batch-exporting", count = queued);
        } else {
            let failed = failed_since(&self.bx.items, self.bx.batch_from);
            self.tell_failed(t!("status-batch-done-failed", failed = failed));
        }
        self.peek_drawer(cx);
        self.run_exports(cx);
    }

    /// Starts the next waiting export unless one is running; each one starts the next as it ends.
    fn run_exports(&mut self, cx: &mut Context<Self>) {
        if self.bx.running {
            return;
        }
        loop {
            let Some(k) = self
                .bx
                .items
                .iter()
                .position(|e| e.state == ExportState::Waiting)
            else {
                cx.notify();
                return;
            };
            let Some(Snapshot {
                doc,
                opts,
                source,
                held,
            }) = self.bx.items[k].snapshot.take()
            else {
                self.bx.items.remove(k);
                continue;
            };
            let unlinked = source.is_some() && self.bx.items[k].trash.is_some();
            let source = linked_source(source, self.bx.items[k].trash.as_deref());
            let lib = self.library.lib.clone();
            let (trash, kept) = trash_with(&self.bx.items, k);
            self.bx.items[k].state = ExportState::Running;
            self.bx.running = true;
            let item = self.bx.items[k].clone();
            self.status = t!("status-exporting", name = item.name.clone());
            cx.spawn(async move |this, cx| {
                let (path, spec) = (item.path.clone(), item.spec.clone());
                let (result, note, source_stays) = cx
                    .background_executor()
                    .spawn(async move {
                        let doc = match &held {
                            Some(file) => refreshed(doc, file),
                            None => doc,
                        };
                        let job = ExportJob {
                            doc: &doc,
                            path: &path,
                            write: Write::New {
                                spec: &spec,
                                opts: &opts,
                            },
                            source: source
                                .as_ref()
                                .map(|(path, scan)| Source { path, scan: *scan }),
                        };
                        let (result, note) = export_one(&job, lib.as_deref(), trash.as_deref());
                        let stays = trash.as_deref().is_some_and(Path::exists);
                        (result, note, stays)
                    })
                    .await;
                // The export is there, but its source did not go to the Trash as asked, or Auto
                // found the dust in place of the AI detector.
                let differs =
                    source_stays || kept.is_some() || matches!(&result, Ok(done) if done.auto_dust);
                let note = match (note.or(kept), unlinked) {
                    (Some(n), true) => Some(format!("{n}; {}", unlinked_note())),
                    (n, _) => n,
                };
                let _ = this.update(cx, |w, cx| {
                    w.bx.running = false;
                    if let Ok(done) = &result {
                        if item.from_sheet {
                            let format = item.spec.format.label();
                            w.stats_export(&item.path, format, None, crate::clock::now());
                            w.exported(item.doc, &item.path, cx);
                        }
                        w.export_written(item.doc, &item.path, done);
                    } else if let Some(k) = w.bx.items.iter().position(|e| e.id == item.id) {
                        release_name(&item);
                        keep_source_of(&mut w.bx.items, k);
                    }
                    if let Some(e) = w.bx.items.iter_mut().find(|e| e.id == item.id) {
                        e.state = match &result {
                            Ok(_) => ExportState::Done,
                            Err(err) => ExportState::Failed(err.clone()),
                        };
                        e.source_note = note.clone();
                        let done = e.clone();
                        w.log_export(&done, result.clone().map(|_| ()), crate::clock::now());
                    }
                    let mark = match &result {
                        Ok(_) if differs => MarkStatus::Warn,
                        result => outcome(result),
                    };
                    w.status = match &result {
                        Ok(_) => t!("status-exported", path = item.path.display().to_string()),
                        Err(e) => t!(
                            "status-export-failed",
                            name = item.name.clone(),
                            error = e.clone()
                        ),
                    };
                    if let Some(n) = &note {
                        w.status = with_note(&w.status, n);
                    }
                    w.mark_status(mark);
                    if !w.bx.items.iter().any(|e| e.state == ExportState::Waiting) {
                        let failed = failed_since(&w.bx.items, w.bx.batch_from);
                        if failed > 0 {
                            w.tell_failed(t!("status-batch-done-failed", failed = failed));
                        }
                    }
                    w.run_exports(cx);
                });
            })
            .detach();
            cx.notify();
            return;
        }
    }

    /// One batch log line for an export that ended.
    fn log_export(&mut self, e: &ExportItem, result: Result<(), String>, now: crate::clock::Now) {
        let record = Record {
            time: joblog::stamp(now),
            job: e.id,
            retry_of: None,
            name: e.name.clone(),
            frame: e.spec.format.label().to_string(),
            dpi: None,
            status: if result.is_ok() {
                Status::Exported
            } else {
                Status::ExportFailed
            },
            file: (!e.path.as_os_str().is_empty()).then(|| e.path.display().to_string()),
            duration_s: None,
            warnings: e.source_note.iter().cloned().collect(),
            error: result.err(),
        };
        self.append_log(record);
    }

    /// Batch exports still to run or running.
    pub(in crate::workspace) fn exports_active(&self) -> usize {
        self.bx
            .items
            .iter()
            .filter(|e| matches!(e.state, ExportState::Waiting | ExportState::Running))
            .count()
    }

    /// Quit Anyway: removes the empty files that hold the names of exports not yet written.
    pub(in crate::workspace) fn release_export_names(&self) {
        let active =
            |e: &&ExportItem| matches!(e.state, ExportState::Waiting | ExportState::Running);
        self.bx.items.iter().filter(active).for_each(release_name);
    }

    /// Drops ended exports from the popover.
    pub(in crate::workspace) fn clear_finished_exports(&mut self) {
        self.bx
            .items
            .retain(|e| matches!(e.state, ExportState::Waiting | ExportState::Running));
    }

    /// A line of the window state for the UI test harness.
    pub(in crate::workspace) fn batch_export_state(&self) -> String {
        let mut out = format!(
            "batch export: preset={} trash={} docs={}\n",
            self.batch_picks()
                .iter()
                .map(|p| preset_key(&p.name))
                .collect::<Vec<_>>()
                .join("+"),
            self.bx.trash,
            self.batch_docs().0.len()
        );
        for e in &self.bx.items {
            out += &format!(
                "export {}: {} {:?} -> {} source={:?}\n",
                e.id,
                e.name,
                e.state,
                e.path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                e.source_note
            );
        }
        out
    }

    /// The names of what the sheet exports, and how many have a 3F that can go to the Trash:
    /// none of the Library's, which would lose the file.
    fn batch_docs(&self) -> (Vec<String>, usize) {
        if let Some(rows) = &self.bx.scans {
            return (rows.iter().map(ScanRow::title).collect(), 0);
        }
        let docs = self.export_docs();
        let has_source = |i: &&usize| source_3f(self.docs[**i].kind()).is_some();
        let sources = docs.iter().filter(has_source).count();
        let names = docs.iter().map(|&i| self.docs[i].name.clone());
        (names.collect(), sources)
    }

    /// The batch export sheet: what is exported, as what, where, and whether the sources go.
    pub(in crate::workspace) fn batch_export_sheet(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let (mut names, sources) = self.batch_docs();
        let n = names.len();
        let library = self.bx.scans.is_some();
        let picks = export_draft::distinct(self.batch_picks());
        let files = n * picks.len();
        let mut list = div().flex().flex_wrap().gap_y_2();
        for pr in batch_presets(self.export_list()) {
            let id = SharedString::from(format!("bx-preset-{}", preset_key(&pr.name)));
            let name = pr.name.clone();
            let on = picks.iter().any(|q| q.name == pr.name);
            list = list.child(
                div().w(relative(0.5)).child(tid(
                    id.clone(),
                    checkbox(id)
                        .label(export_draft::shown_name(&pr.name))
                        .checked(on)
                        .on_click(cx.listener(move |this, _: &bool, _, cx| {
                            this.toggle_batch_preset(&name, cx)
                        })),
                )),
            );
        }
        names.truncate(4);
        let more = n.saturating_sub(names.len());
        let caption = |t: String| {
            div()
                .text_role(TextRole::Caption, cx)
                .text_color(p.muted)
                .child(t)
        };
        let trash = self.bx.trash;
        let link_exports = self.settings.link_exports;
        let start_label = if trash && sources > 0 {
            t!(
                "batch-start-and-move",
                count = files,
                sources = sources,
                trash = crate::i18n::trash_label()
            )
        } else {
            t!("batch-start", count = files)
        };
        div()
            .v_flex()
            .gap_2()
            .pt_2()
            .child(div().text_role(TextRole::Body, cx).child({
                let names = names.join(", ");
                match (library, more) {
                    (true, 0) => t!("batch-scans", count = n, names = names),
                    (true, _) => t!("batch-scans-more", count = n, names = names, more = more),
                    (false, 0) => t!("batch-documents", count = n, names = names),
                    (false, _) => t!(
                        "batch-documents-more",
                        count = n,
                        names = names,
                        more = more
                    ),
                }
            }))
            .child(list)
            .child(div().v_flex().gap_0p5().children(picks.iter().map(|pr| {
                let what = if pr.suffix.is_empty() {
                    crate::labels::preset_summary(pr)
                } else {
                    t!(
                        "batch-preset-suffix",
                        preset = crate::labels::preset_summary(pr),
                        suffix = pr.suffix.trim().to_string()
                    )
                };
                caption(if picks.len() == 1 {
                    what
                } else {
                    let name = export_draft::shown_name(&pr.name);
                    t!("batch-preset-line", name = name, what = what)
                })
            })))
            .child(caption(t!(
                "batch-where",
                folder = self.output_dir().display().to_string()
            )))
            .children((!library).then(|| {
                tid(
                    "bx-trash",
                    checkbox("bx-trash")
                        .label(t!("batch-move-sources", trash = crate::i18n::trash_label()))
                        .checked(trash)
                        .disabled(sources == 0)
                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                            this.bx.trash = *on;
                            cx.notify();
                        })),
                )
            }))
            .children((!library).then(|| {
                caption(if sources == 0 {
                    t!("batch-no-sources")
                } else if trash {
                    let note = t!(
                        "batch-move-note",
                        trash = crate::i18n::trash_label(),
                        sources = sources,
                        count = n
                    );
                    if link_exports {
                        t!("batch-move-note-unlinked", note = note)
                    } else {
                        note
                    }
                } else {
                    t!("batch-move-off")
                })
            }))
            .child(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(tid(
                        "bx-cancel",
                        button("bx-cancel", ButtonKind::Secondary, ButtonSize::Small, cx)
                            .label(t!("export-cancel"))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.close_sheet(window, cx)),
                            ),
                    ))
                    .child(tid(
                        "bx-start",
                        button(
                            "bx-start",
                            if trash && sources > 0 {
                                ButtonKind::Danger
                            } else {
                                ButtonKind::Primary
                            },
                            ButtonSize::Small,
                            cx,
                        )
                        .label(start_label)
                        .unavailable(n == 0)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.start_batch_export(window, cx)),
                        ),
                    )),
            )
    }
}

/// About the most bytes an export of a `w` x `h` scan writes with `spec`: uncompressed for
/// TIFF, PNG and DNG; a generous bound for the lossy formats.
fn export_bytes(spec: &ExportSpec, w: usize, h: usize) -> u64 {
    let (ow, oh) = if spec.format.is_rendered() {
        spec.output_size(w, h)
    } else {
        (w, h)
    };
    let px = ow as f64 * oh as f64;
    let per_px = match spec.format {
        Format::Tiff | Format::Png => 3.0 * f64::from(spec.bits.min(16)) / 8.0,
        Format::Dng => 6.0,
        Format::Jpeg | Format::WebP | Format::Avif => 0.75,
        // Lossless is the worst case: a little over half of TIFF's bytes, bounded at TIFF's.
        Format::Jxl if spec.quality() >= 100 => 3.0 * f64::from(spec.bits.min(16)) / 8.0,
        Format::Jxl => 0.75,
    };
    (px * per_px) as u64 + 64 * 1024
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::ExportOptions;
    use super::{ExportItem, ExportState, failed_since, keep_source_of, trash_with};
    use super::{ExportJob, ExportPreset, ExportSettings, ExportSpec, Format, Kind, Library};
    use super::{LegacyBatchPreset, batch_presets, export_draft, preset_key};
    use super::{Source, Write, export_bytes, export_one, linked_source, source_3f};
    use flexdrum_library::presets;

    #[test]
    fn old_batch_choices_name_the_same_presets_and_3f_is_left_out() {
        use flexdrum_imaging::dng::DngContent;
        let list = batch_presets(export_draft::listed(&ExportSettings::default(), &[], None));
        assert!(list.iter().all(|p| p.spec().is_some()));
        for (old, dng, want) in [
            (LegacyBatchPreset::Normal, DngContent::Scan, "Settings"),
            (LegacyBatchPreset::Preview, DngContent::Scan, "Web JPEG"),
            (LegacyBatchPreset::Dng, DngContent::Scan, "Raw negative DNG"),
            (
                LegacyBatchPreset::Dng,
                DngContent::LinearPositive,
                "Raw DNG",
            ),
            (LegacyBatchPreset::Flat, DngContent::Scan, "Flat positive"),
        ] {
            let name = old.preset_name(dng);
            assert_eq!(name, want);
            assert!(presets::find(&list, name).is_some(), "{name}");
        }
        // The flat positive keeps its -flat names.
        let flat = presets::find(&list, "Flat positive").unwrap();
        assert_eq!(flat.suffix, "-flat");
        let f = flat.spec().unwrap();
        assert_eq!((f.format, f.bits, f.flat), (Format::Tiff, 16, true));
        assert_eq!(preset_key("Raw negative DNG"), "raw-negative-dng");
    }

    #[test]
    fn export_sizes_are_upper_bounds_by_format() {
        let tiff = ExportSpec {
            format: Format::Tiff,
            bits: 16,
            long_edge: None,
            ..ExportSpec::default()
        };
        let pad = 64 * 1024;
        assert_eq!(export_bytes(&tiff, 1000, 500), 1000 * 500 * 6 + pad);
        let all = ExportPreset::builtins();
        let web = presets::find(&all, "Web JPEG").unwrap().spec().unwrap();
        // 4000 x 2000 resized to 2048 x 1024, a lossy bound.
        assert_eq!(export_bytes(&web, 4000, 2000), 2048 * 1024 * 3 / 4 + pad);
        let dng = presets::find(&all, "Raw DNG").unwrap().spec().unwrap();
        assert_eq!(export_bytes(&dng, 1000, 500), 1000 * 500 * 6 + pad);
        // A short edge or a box sizes the bound too.
        let short = ExportSpec {
            short_edge: Some(250),
            ..tiff.clone()
        };
        assert_eq!(export_bytes(&short, 1000, 500), 500 * 250 * 6 + pad);
    }

    #[test]
    fn failures_of_earlier_batches_do_not_count() {
        let run = |run, state| ExportItem {
            run,
            ..item(run, 1, state)
        };
        let failed = || ExportState::Failed("no".into());
        let items = [
            run(1, failed()),
            run(3, failed()),
            run(3, ExportState::Done),
            run(5, failed()),
        ];
        assert_eq!(failed_since(&items, 1), 3);
        assert_eq!(failed_since(&items, 3), 2);
        assert_eq!(failed_since(&items, 6), 0);
    }

    #[test]
    fn only_3f_files_are_sources() {
        let scan = |p: &str| Kind::Scan {
            path: Some(PathBuf::from(p)),
        };
        assert_eq!(
            source_3f(&scan("/a/b.fff")),
            Some(PathBuf::from("/a/b.fff"))
        );
        assert_eq!(source_3f(&scan("/a/b.3F")), Some(PathBuf::from("/a/b.3F")));
        assert_eq!(source_3f(&scan("/a/b.tif")), None);
        assert_eq!(source_3f(&Kind::Scan { path: None }), None);
    }

    fn doc() -> flexdrum_imaging::document::ScanDocument {
        flexdrum_imaging::workflow::document_from_scan(
            flexdrum_imaging::image::Image::new(8, 8),
            &Default::default(),
            flexdrum_imaging::workflow::default_setting(flexdrum_imaging::develop::Film::Positive),
            flexdrum_imaging::document::DateTime::from_unix(0),
        )
    }

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("flexdrum-bx-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn item(id: u64, doc: u64, state: ExportState) -> ExportItem {
        ExportItem {
            id,
            run: 1,
            doc,
            name: String::new(),
            path: PathBuf::new(),
            spec: ExportSpec::default(),
            snapshot: None,
            reserved: true,
            trash: Some(PathBuf::from("scan.fff")),
            keep_source: false,
            from_sheet: false,
            state,
            source_note: None,
        }
    }

    #[test]
    fn a_deleted_preset_leaves_the_other_ticks() {
        let list = batch_presets(export_draft::listed(&ExportSettings::default(), &[], None));
        let names = |first: &str, also: &[&str]| -> Vec<String> {
            let also: Vec<String> = also.iter().map(|s| s.to_string()).collect();
            let picked = super::picked(&list, first, &also);
            picked.into_iter().map(|p| p.name).collect()
        };
        assert_eq!(
            names("Print TIFF", &["Web JPEG"]),
            ["Web JPEG", "Print TIFF"]
        );
        assert_eq!(names("Deleted", &["Web JPEG"]), ["Web JPEG"]);
        assert_eq!(names("Deleted", &["Gone"]), ["Settings"]);
    }

    /// An export that fails gives its name back, but never removes a file with something in it.
    #[test]
    fn a_failed_export_leaves_no_empty_file() {
        let dir = temp("release");
        let mut e = item(1, 7, ExportState::Waiting);
        e.path = dir.join("frame.jpg");
        std::fs::write(&e.path, b"").unwrap();
        super::release_name(&e);
        assert!(!e.path.exists());
        std::fs::write(&e.path, b"picture").unwrap();
        super::release_name(&e);
        assert!(e.path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// With several presets, the source goes with the document's last file, and stays when any
    /// of them failed, also after the failed row was cleared from the queue.
    #[test]
    fn a_source_is_trashed_after_the_last_export_and_only_if_all_succeeded() {
        use ExportState::{Done, Failed, Waiting};
        let mut items = vec![
            item(1, 7, Waiting),
            item(2, 7, Waiting),
            item(3, 8, Waiting),
        ];
        assert_eq!(trash_with(&items, 0), (None, None));
        items[0].state = Done;
        assert_eq!(trash_with(&items, 1).0, Some(PathBuf::from("scan.fff")));
        items[0].state = Failed("disk".into());
        keep_source_of(&mut items, 0);
        items.remove(0);
        let (trash, note) = trash_with(&items, 0);
        assert_eq!(trash, None);
        assert!(note.unwrap().starts_with("source kept"));
        // The other document is not touched.
        assert_eq!(trash_with(&items, 1).0, Some(PathBuf::from("scan.fff")));
    }

    /// With Link exports on, a batch that trashes the source writes a plain export instead of a
    /// link to a 3F that is about to leave its folder.
    #[test]
    fn a_trashed_source_is_never_linked() {
        let src = Some("scan.fff");
        assert_eq!(linked_source(src, None), src);
        assert_eq!(linked_source(src, Some(Path::new("scan.fff"))), None);
    }

    /// A failed export keeps its source; the source is only touched after the check passes.
    #[test]
    fn a_failed_export_never_trashes_its_source() {
        let dir = temp("fail");
        let src = dir.join("scan.fff");
        std::fs::write(&src, b"3F").unwrap();
        let doc = doc();
        // A folder where the file should go: the export fails.
        let out = dir.join("taken.tif");
        std::fs::create_dir_all(&out).unwrap();
        let (spec, opts) = (ExportSpec::default(), ExportOptions::default());
        let job = ExportJob {
            doc: &doc,
            path: &out,
            write: Write::New {
                spec: &spec,
                opts: &opts,
            },
            source: None,
        };
        let (r, note) = export_one(&job, None, Some(&src));
        assert!(r.is_err());
        assert!(note.unwrap().starts_with("source kept"));
        assert!(src.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// New with the one export path: with linking on, a batch export names its source scan and
    /// is recorded in the library, like a single export (before, batch files were plain).
    #[test]
    fn a_linked_batch_export_is_linked_and_recorded() {
        let dir = temp("link");
        let scans = dir.join("scans");
        flexdrum_library::fixtures::write_folder(&scans).unwrap();
        let lib = Library::open(&dir.join("library.sqlite")).unwrap();
        lib.import_paths(std::slice::from_ref(&scans), 0, &mut |_, _, _| {})
            .unwrap();
        let row = lib
            .scans(&flexdrum_library::Filter::default())
            .unwrap()
            .remove(0);
        let doc = flexdrum_imaging::workflow::open_scan_file(&row.path).unwrap();
        let out = dir.join("batch.jpg");
        let all = ExportPreset::builtins();
        let spec = presets::find(&all, "Web JPEG").unwrap().spec().unwrap();
        let opts = ExportOptions::default();
        let job = ExportJob {
            doc: &doc,
            path: &out,
            write: Write::New {
                spec: &spec,
                opts: &opts,
            },
            source: Some(Source {
                path: &row.path,
                scan: None,
            }),
        };
        let (r, note) = export_one(&job, Some(&lib), None);
        assert!(r.unwrap().link.is_some());
        assert_eq!(note, None);
        let origin = flexdrum_imaging::roundtrip::read_origin(&out).unwrap();
        assert_eq!(origin.source.scan, Some(row.id));
        assert_eq!(
            lib.export_record(&out).unwrap().map(|r| r.scan),
            Some(Some(row.id))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
