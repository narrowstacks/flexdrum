//! Batch export (FlexColor's Batch Save): the filmstrip's marked documents exported in one go,
//! one after another in the background through the one export path (`flexdrum_library::export`:
//! linked and recorded when "link exports" is on, each checked once written).
//! Opt-in, a checked export's source 3F then goes to the Trash. Exports run beside the scanner
//! queue (CPU work, not scanner jobs), show in the queue popover and end in the batch log.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use flexdrum_imaging::export::{ExportSpec, Format, OutputSharpening};
use flexdrum_imaging::naming::Target;
use flexdrum_library::Library;
use flexdrum_library::export::{self, ExportJob, Exported, Source, Write};
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::*;

use super::testid::tid;
use super::{Sheet, Workspace};
use crate::doc::Kind;
use crate::joblog::{self, Record, Status};
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{ButtonKind, ButtonSize, Unavailable, button, checkbox, segment, segmented};

/// Long edge of a Preview export, pixels.
pub(in crate::workspace) const PREVIEW_EDGE: u32 = 2048;

/// What a batch export writes (FlexColor's Batch Save choices; its Layers is FC-OUT-11, not done).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ExportPreset {
    /// The export settings as they are (Settings > Output): FlexColor's Normal.
    #[default]
    Normal,
    /// A small JPEG for proofing and sharing.
    Preview,
    /// Linear DNG for raw editors.
    Dng,
    /// A flat, unclipped positive to grade elsewhere: 16-bit TIFF in ProPhoto, negatives through
    /// the Flat engine, named with a `-flat` suffix.
    Flat,
}

impl ExportPreset {
    pub const ALL: [ExportPreset; 4] = [
        ExportPreset::Normal,
        ExportPreset::Preview,
        ExportPreset::Dng,
        ExportPreset::Flat,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ExportPreset::Normal => "Normal",
            ExportPreset::Preview => "Preview",
            ExportPreset::Dng => "DNG",
            ExportPreset::Flat => "Flat positive",
        }
    }

    fn key(self) -> &'static str {
        match self {
            ExportPreset::Normal => "normal",
            ExportPreset::Preview => "preview",
            ExportPreset::Dng => "dng",
            ExportPreset::Flat => "flat",
        }
    }

    /// Added to the exported file's name.
    pub fn suffix(self) -> &'static str {
        match self {
            ExportPreset::Flat => "-flat",
            _ => "",
        }
    }

    /// The export spec, from the export settings `base`.
    pub fn spec(self, base: &ExportSpec) -> ExportSpec {
        match self {
            ExportPreset::Normal => base.clone(),
            ExportPreset::Preview => ExportSpec {
                format: Format::Jpeg,
                bits: 8,
                long_edge: Some(PREVIEW_EDGE),
                ..base.clone()
            },
            ExportPreset::Dng => ExportSpec {
                format: Format::Dng,
                bits: 16,
                long_edge: None,
                ..base.clone()
            },
            ExportPreset::Flat => ExportSpec {
                format: Format::Tiff,
                bits: 16,
                long_edge: None,
                scale_percent: None,
                sharpening: OutputSharpening::Off,
                flat: true,
                ..base.clone()
            },
        }
    }

    /// "TIFF 16-bit, as in Settings > Output".
    fn describe(self, base: &ExportSpec) -> String {
        match self {
            ExportPreset::Normal => format!(
                "{} {}-bit{}, as in Settings > Output",
                base.format.label(),
                base.bits
                    .min(*base.format.bit_depths().last().unwrap_or(&8)),
                base.long_edge
                    .map(|e| format!(", {e} px long edge"))
                    .unwrap_or_default()
            ),
            ExportPreset::Preview => format!("JPEG, {PREVIEW_EDGE} px long edge, for proofing"),
            ExportPreset::Dng => "Linear DNG for raw editors".into(),
            ExportPreset::Flat => "16-bit TIFF in ProPhoto RGB, for grading elsewhere: negatives \
                                   through the Flat engine with nothing clipped, no curves or \
                                   sharpening; positives as developed. Named with -flat"
                .into(),
        }
    }
}

/// Where one export is.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::workspace) enum ExportState {
    Waiting,
    Running,
    Done,
    Failed(String),
}

#[derive(Clone, Debug)]
pub(in crate::workspace) struct ExportItem {
    pub id: u64,
    /// The document exported (its id).
    doc: u64,
    pub name: String,
    pub path: PathBuf,
    pub spec: ExportSpec,
    /// The 3F to move to the Trash once the export checks out.
    trash: Option<PathBuf>,
    pub state: ExportState,
    /// What happened to the source: "moved to the Trash", or why it was kept.
    pub source_note: Option<String>,
}

#[derive(Default)]
pub(in crate::workspace) struct BatchExport {
    pub items: Vec<ExportItem>,
    next: u64,
    running: bool,
    /// The sheet's "move to the Trash" box; off every time the sheet opens.
    trash: bool,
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
    format!(
        "exported without a link (its source is going to the {})",
        crate::platform::trash_label()
    )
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
        Err(_) => format!("source kept: {}", src.display()),
        Ok(_) => match move_to_trash(src) {
            Ok(()) => format!(
                "source moved to the {}: {}",
                crate::platform::trash_label(),
                src.display()
            ),
            Err(e) => format!("source kept ({e}): {}", src.display()),
        },
    });
    (checked, note)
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

impl Workspace {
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
            self.status = "Nothing to export: mark scans in the filmstrip first".into();
            cx.notify();
            return;
        }
        self.bx.trash = false;
        self.open_sheet(Sheet::BatchExport, window, cx);
    }

    /// Queues an export of every document `export_docs` takes, with the chosen preset, and
    /// starts them.
    pub(in crate::workspace) fn start_batch_export(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let preset = self.settings.batch.export_preset;
        let spec = preset.spec(&self.settings.export);
        let need: u64 = self
            .export_docs()
            .into_iter()
            .map(|i| {
                let img = &self.docs[i].doc().image;
                export_bytes(&spec, img.width(), img.height())
            })
            .sum();
        if !self.disk_room_for(super::disk_space::DiskWhat::Export, need, cx) {
            return;
        }
        let ext = spec.format.extension();
        let trash = self.bx.trash;
        let mut taken: HashSet<PathBuf> = HashSet::new();
        let mut queued = 0;
        let now = crate::clock::now();
        for i in self.export_docs() {
            let id = self.bx.next + 1;
            self.bx.next = id;
            let d = &self.docs[i];
            let (path, state) = match self.export_target(i, ext, preset.suffix(), now) {
                Ok(Target::Skipped(p)) => (
                    p,
                    ExportState::Failed("the file exists and the export preset skips it".into()),
                ),
                Ok(t) => {
                    let p = t.path().map(Path::to_path_buf).unwrap_or_default();
                    // Two documents named alike must not write one file: the second would
                    // replace an export whose source may already be in the Trash.
                    if taken.insert(p.clone()) {
                        (p, ExportState::Waiting)
                    } else {
                        (
                            p,
                            ExportState::Failed(
                                "another document of this batch exports to the same name".into(),
                            ),
                        )
                    }
                }
                Err(e) => (PathBuf::new(), ExportState::Failed(e.to_string())),
            };
            if state == ExportState::Waiting {
                queued += 1;
            }
            let item = ExportItem {
                id,
                doc: d.id,
                name: d.name.clone(),
                path,
                spec: spec.clone(),
                trash: if trash { source_3f(d.kind()) } else { None },
                state,
                source_note: None,
            };
            if let ExportState::Failed(e) = &item.state {
                self.log_export(&item, Err(e.clone()), now);
            }
            self.bx.items.push(item);
        }
        self.bx.trash = false;
        self.close_sheet(window, cx);
        self.status = format!("Exporting {queued} document{}...", plural(queued));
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
            let Some(i) = self.docs.iter().position(|d| d.id == self.bx.items[k].doc) else {
                self.bx.items[k].state = ExportState::Failed("the document was closed".into());
                let item = self.bx.items[k].clone();
                self.log_export(
                    &item,
                    Err("the document was closed".into()),
                    crate::clock::now(),
                );
                continue;
            };
            let doc = self.docs[i].doc().clone();
            let opts = self.export_options();
            // Linked like a single export: off, the library is not involved.
            let source = self.export_source(i).filter(|_| self.settings.link_exports);
            let unlinked = source.is_some() && self.bx.items[k].trash.is_some();
            let source = linked_source(source, self.bx.items[k].trash.as_deref());
            let lib = self.library.lib.clone();
            self.bx.items[k].state = ExportState::Running;
            self.bx.running = true;
            let item = self.bx.items[k].clone();
            self.status = format!("Exporting {}...", item.name);
            cx.spawn(async move |this, cx| {
                let (path, spec, trash) =
                    (item.path.clone(), item.spec.clone(), item.trash.clone());
                let (result, note) = cx
                    .background_executor()
                    .spawn(async move {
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
                        export_one(&job, lib.as_deref(), trash.as_deref())
                    })
                    .await;
                let note = match (note, unlinked) {
                    (Some(n), true) => Some(format!("{n}; {}", unlinked_note())),
                    (n, _) => n,
                };
                let _ = this.update(cx, |w, cx| {
                    w.bx.running = false;
                    if let Ok(done) = &result {
                        w.export_written(item.doc, &item.path, done);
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
                    w.status = match &result {
                        Ok(_) => format!("Exported {}", item.path.display()),
                        Err(e) => format!("Export of {} failed: {e}", item.name),
                    };
                    if let Some(n) = &note {
                        w.status += &format!("; {n}");
                    }
                    if !w.bx.items.iter().any(|e| e.state == ExportState::Waiting) {
                        let failed =
                            w.bx.items
                                .iter()
                                .filter(|e| matches!(e.state, ExportState::Failed(_)))
                                .count();
                        if failed > 0 {
                            w.status = format!(
                                "Batch export done, {failed} failed: see the queue's Log tab"
                            );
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
            self.settings.batch.export_preset.key(),
            self.bx.trash,
            self.export_docs().len()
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

    /// The batch export sheet: what is exported, as what, where, and whether the sources go.
    pub(in crate::workspace) fn batch_export_sheet(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let docs = self.export_docs();
        let n = docs.len();
        let sources = docs
            .iter()
            .filter(|&&i| source_3f(self.docs[i].kind()).is_some())
            .count();
        let preset = self.settings.batch.export_preset;
        let mut seg = segmented(cx);
        for pr in ExportPreset::ALL {
            seg = seg.child(
                segment(
                    SharedString::from(format!("bx-{}", pr.key())),
                    pr.label(),
                    None,
                    pr == preset,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.batch.export_preset = pr;
                    this.save_settings(cx);
                })),
            );
        }
        let names: Vec<String> = docs
            .iter()
            .take(4)
            .map(|&i| self.docs[i].name.clone())
            .collect();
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
            format!(
                "Export {n}, then move {sources} 3F file{} to the {}",
                plural(sources),
                crate::platform::trash_label()
            )
        } else {
            format!("Export {n}")
        };
        div()
            .v_flex()
            .gap_2()
            .pt_2()
            .child(div().text_role(TextRole::Body, cx).child(format!(
                "{n} document{}: {}{}",
                plural(n),
                names.join(", "),
                if more > 0 {
                    format!(" and {more} more")
                } else {
                    String::new()
                }
            )))
            .child(seg)
            .child(caption(preset.describe(&self.settings.export)))
            .child(caption(format!(
                "Into {}, named by the exports' file name preset. One at a time in the \
                 background; the queue shows progress and the Log tab every result.",
                self.output_dir().display()
            )))
            .child(tid(
                "bx-trash",
                checkbox("bx-trash")
                    .label(format!(
                        "Move each source 3F to the {} once its export is checked",
                        crate::platform::trash_label()
                    ))
                    .checked(trash)
                    .disabled(sources == 0)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        this.bx.trash = *on;
                        cx.notify();
                    })),
            ))
            .child(caption(if sources == 0 {
                "None of these documents has a 3F file on disk.".into()
            } else if trash {
                format!(
                    "A 3F goes only after its export is written and reads back whole; a failed \
                     export keeps it. The {} keeps them until you empty it ({sources} of {n} \
                     have a 3F).{}",
                    crate::platform::trash_label(),
                    if link_exports {
                        " Those exports are written without a link to their 3F."
                    } else {
                        ""
                    }
                )
            } else {
                "Off: the 3F files stay where they are.".into()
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
                            .label("Cancel")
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
    let (w, h) = (w as f64, h as f64);
    let k = spec
        .long_edge
        .map_or(1.0, |e| (f64::from(e) / w.max(h)).min(1.0));
    let px = (w * k).round() * (h * k).round();
    let per_px = match spec.format {
        Format::Tiff | Format::Png => 3.0 * f64::from(spec.bits.min(16)) / 8.0,
        Format::Dng => 6.0,
        Format::Jpeg | Format::WebP | Format::Avif => 0.75,
    };
    (px * per_px) as u64 + 64 * 1024
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use flexdrum_imaging::document::ExportOptions;

    use super::{ExportJob, ExportPreset, ExportSpec, Format, Kind, Library, PREVIEW_EDGE};
    use super::{Source, Write, export_bytes, export_one, linked_source, source_3f};

    #[test]
    fn presets_keep_the_export_settings_but_their_own_format() {
        let base = ExportSpec {
            format: Format::Tiff,
            bits: 16,
            ..ExportSpec::default()
        };
        assert_eq!(ExportPreset::Normal.spec(&base), base);
        let p = ExportPreset::Preview.spec(&base);
        assert_eq!(
            (p.format, p.bits, p.long_edge),
            (Format::Jpeg, 8, Some(PREVIEW_EDGE))
        );
        let d = ExportPreset::Dng.spec(&base);
        assert_eq!((d.format, d.long_edge), (Format::Dng, None));
        // Flat: a full-size 16-bit TIFF, whatever the settings say.
        let small = ExportSpec {
            format: Format::Jpeg,
            bits: 8,
            long_edge: Some(900),
            sharpening: super::OutputSharpening::High,
            ..base.clone()
        };
        let f = ExportPreset::Flat.spec(&small);
        assert_eq!(
            (f.format, f.bits, f.long_edge, f.sharpening, f.flat),
            (Format::Tiff, 16, None, super::OutputSharpening::Off, true)
        );
        assert_eq!(ExportPreset::Flat.suffix(), "-flat");
        assert!(
            !ExportPreset::ALL
                .iter()
                .any(|p| *p != ExportPreset::Flat && p.spec(&base).flat)
        );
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
        let preview = ExportPreset::Preview.spec(&tiff);
        // 4000 x 2000 resized to 2048 x 1024, a lossy bound.
        assert_eq!(
            export_bytes(&preview, 4000, 2000),
            2048 * 1024 * 3 / 4 + pad
        );
        let dng = ExportPreset::Dng.spec(&tiff);
        assert_eq!(export_bytes(&dng, 1000, 500), 1000 * 500 * 6 + pad);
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
        let spec = ExportPreset::Preview.spec(&ExportSpec::default());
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
