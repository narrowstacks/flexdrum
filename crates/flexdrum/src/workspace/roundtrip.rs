//! Round-trip editing (docs/roadmap/round-trip-editing.md): exports remember their source scan
//! and setting; opening an export ("Edit in Flexdrum", from Lightroom's Edit In or Open With)
//! opens that scan with the setting, and "Update export" rewrites the file in place.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use flexdrum_imaging::roundtrip::{self, Origin, Render};
use flexdrum_library::export::{self, ExportJob, Exported, Source, Write};
use flexdrum_library::{ExportState, Library, SourceLookup, find_source, same_scan};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::*;

use super::pick::{PickKind, pick_path};
use super::status::outcome;
use super::testid::tid;
use super::{Sheet, Workspace};
use crate::doc::Kind;
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::status::Status;
use crate::widgets::{ButtonKind, ButtonSize, button, tool_button};

/// The export a document is linked to: where "Update export" writes.
#[derive(Clone, Debug)]
pub(super) struct ExportTarget {
    pub path: PathBuf,
    /// The choices the export was made with, repeated by an update.
    pub render: Render,
    /// [`roundtrip::pixel_hash`] of the file as Flexdrum last wrote it; `None` when only the
    /// library (if it knows the file) can say.
    pub pixel_hash: Option<String>,
}

/// An export being opened: the file and what it recorded.
#[derive(Clone, Debug)]
pub(super) struct ExportLink {
    pub export: PathBuf,
    pub origin: Origin,
}

/// Why an update asks first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Why {
    /// The image data differs from what Flexdrum wrote.
    EditedOutside,
    /// Nothing says what Flexdrum wrote (the export is from another machine).
    Unknown,
}

#[derive(Default)]
pub(super) struct RoundTripUi {
    /// Linked exports by document id.
    targets: HashMap<u64, ExportTarget>,
    /// The update waiting for an answer (document id and why), while its sheet is up.
    prompt: Option<(u64, Why)>,
    /// The export whose source scan could not be found, while its sheet is up.
    missing: Option<(ExportLink, String)>,
    /// An export and the file picked for its source that is not the recorded scan, while its
    /// sheet is up.
    /// True when it is known to be another scan.
    other: Option<(ExportLink, PathBuf, bool)>,
}

impl RoundTripUi {
    /// Forgets the questions of the sheets (the sheet closed).
    pub fn clear_prompts(&mut self) {
        self.prompt = None;
        self.missing = None;
        self.other = None;
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// Whether the file at `target` is still what Flexdrum wrote: by the image data hash kept for
/// the document, else by the library's record.
fn export_state(lib: Option<&Library>, t: &ExportTarget) -> ExportState {
    if !t.path.is_file() {
        return ExportState::Missing;
    }
    match (&t.pixel_hash, lib) {
        (Some(h), _) => match roundtrip::pixel_hash(&t.path) {
            Ok(now) if now == *h => ExportState::Unchanged,
            Ok(_) => ExportState::EditedOutside,
            Err(_) => ExportState::Unknown,
        },
        (None, Some(l)) => l.export_state(&t.path).unwrap_or(ExportState::Unknown),
        (None, None) => ExportState::Unknown,
    }
}

impl Workspace {
    /// The scan file the selected document is rendered from, and its library scan: what an
    /// export records as its source. `None` for previews and scans not yet on disk.
    pub(super) fn export_source(&self, i: usize) -> Option<(PathBuf, Option<i64>)> {
        let d = &self.docs[i];
        let Kind::Scan { path: Some(p) } = d.kind() else {
            return None;
        };
        let scan = self.library.scan_of(d.id);
        Some((p.clone(), scan))
    }

    /// Exports document `i` to `path` with the export settings in the background, linked to its
    /// source scan when it has one.
    pub(super) fn run_export(
        &mut self,
        i: usize,
        path: PathBuf,
        spec: flexdrum_imaging::export::ExportSpec,
        opts: flexdrum_imaging::document::ExportOptions,
        cx: &mut Context<Self>,
    ) {
        let doc = self.docs[i].export_doc();
        let id = self.docs[i].id;
        // Linking is opt-in; off, the export is a plain file and the library is not involved.
        let source = self.export_source(i).filter(|_| self.settings.link_exports);
        let lib = self.library.lib.clone();
        self.status = t!("status-exporting", name = spec.format.label());
        let format = spec.format.label();
        let task = self.begin_task(
            "Exporting",
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        );
        cx.notify();
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let job = ExportJob {
                        doc: &doc,
                        path: &p,
                        write: Write::New {
                            spec: &spec,
                            opts: &opts,
                        },
                        source: source
                            .as_ref()
                            .map(|(path, scan)| Source { path, scan: *scan }),
                    };
                    export::run(&job, lib.as_deref())
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                w.end_task(task);
                let mark = outcome(&result);
                w.status = match &result {
                    Ok(_) => t!("status-exported", path = path.display().to_string()),
                    Err(e) => t!("status-export-error", error = e.to_string()),
                };
                w.mark_status(mark);
                if let Ok(done) = result {
                    w.note_auto_dust(&done);
                    w.stats_export(&path, format, None, crate::clock::now());
                    w.exported(id, &path, cx);
                    w.export_written(id, &path, &done);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Adds to the status that Auto found the dust of an export set to the AI detector.
    fn note_auto_dust(&mut self, done: &Exported) {
        if done.auto_dust {
            self.status = t!(
                "status-with-note",
                status = self.status.clone(),
                note = t!("ai-dust-export-auto")
            );
            self.mark_status(Status::Warn);
        }
    }

    /// After an export of document `id` to `path`: notes go to the log, and a linked export
    /// becomes the one Update Export rewrites.
    pub(super) fn export_written(&mut self, id: u64, path: &Path, done: &Exported) {
        for n in &done.notes {
            log::warn!("library: {n}");
        }
        if let Some(link) = &done.link {
            self.round.targets.insert(
                id,
                ExportTarget {
                    path: path.to_path_buf(),
                    render: link.render.clone(),
                    pixel_hash: Some(link.pixel_hash.clone()),
                },
            );
        }
    }

    /// Whether the selected document has an export to update.
    pub(super) fn has_linked_export(&self) -> bool {
        self.selected
            .is_some_and(|i| self.round.targets.contains_key(&self.docs[i].id))
    }

    /// File > Update Export: renders the selected document again over its linked export. Asks
    /// first when the file was changed in another program.
    pub(super) fn update_export(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let id = self.docs[i].id;
        let Some(t) = self.round.targets.get(&id).cloned() else {
            self.status = t!("status-roundtrip-no-link");
            cx.notify();
            return;
        };
        let lib = self.library.lib.clone();
        self.status = t!("status-roundtrip-checking", name = file_name(&t.path));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let state = cx
                .background_executor()
                .spawn(async move { export_state(lib.as_deref(), &t) })
                .await;
            let _ = this.update(cx, |w, cx| match state {
                ExportState::Unchanged => w.run_update(id, cx),
                ExportState::Missing => {
                    w.tell_warning(t!("status-roundtrip-gone"));
                    cx.notify();
                }
                other => {
                    let why = if other == ExportState::EditedOutside {
                        Why::EditedOutside
                    } else {
                        Why::Unknown
                    };
                    w.round.prompt = Some((id, why));
                    w.sheet = Some(Sheet::UpdateExport);
                    w.tell_warning(t!("status-roundtrip-paused"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Writes the update: a new file beside the export renamed over it, with the export's other
    /// metadata kept.
    pub(super) fn run_update(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(i) = self.docs.iter().position(|d| d.id == id) else {
            return;
        };
        let Some(t) = self.round.targets.get(&id).cloned() else {
            return;
        };
        let doc = self.docs[i].doc().clone();
        let source = self.export_source(i);
        let lib = self.library.lib.clone();
        let input = self.input_profile.clone();
        self.status = t!("status-roundtrip-updating", name = file_name(&t.path));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (path, render) = (t.path.clone(), t.render.clone());
            let result = cx
                .background_executor()
                .spawn(async move {
                    let job = ExportJob {
                        doc: &doc,
                        path: &path,
                        write: Write::Update {
                            render: &render,
                            input: Some(input),
                        },
                        source: source
                            .as_ref()
                            .map(|(path, scan)| Source { path, scan: *scan }),
                    };
                    export::run(&job, lib.as_deref())
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                match result {
                    Ok(done) => {
                        w.tell_done(t!(
                            "status-roundtrip-updated",
                            name = file_name(&t.path),
                            width = done.size.0,
                            height = done.size.1
                        ));
                        w.note_auto_dust(&done);
                        w.export_written(id, &t.path, &done);
                    }
                    Err(e) => {
                        w.tell_failed(t!("status-roundtrip-update-failed", error = e.to_string()))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Stops linking the selected document to its export.
    pub(super) fn unlink_export(&mut self, cx: &mut Context<Self>) {
        if let Some(i) = self.selected
            && self.round.targets.remove(&self.docs[i].id).is_some()
        {
            self.status = t!("status-roundtrip-unlinked");
            cx.notify();
        }
    }

    // ---- Edit in Flexdrum ----------------------------------------------------------------

    /// Opens the scan an export was made from, with the setting it was rendered with, and links
    /// the document to the export so Update export rewrites it.
    pub(super) fn open_export(&mut self, export: PathBuf, origin: Origin, cx: &mut Context<Self>) {
        let lib = self.library.lib.clone();
        self.status = t!("status-roundtrip-opening", name = file_name(&export));
        cx.notify();
        let link = ExportLink { export, origin };
        cx.spawn(async move |this, cx| {
            let src = link.origin.source.clone();
            let found = cx
                .background_executor()
                .spawn(async move { find_source(lib.as_deref(), &src).map_err(|e| e.to_string()) })
                .await;
            let _ = this.update(cx, |w, cx| w.open_export_source(link, found, cx));
        })
        .detach();
    }

    fn open_export_source(
        &mut self,
        link: ExportLink,
        found: Result<SourceLookup, String>,
        cx: &mut Context<Self>,
    ) {
        match found {
            Ok(SourceLookup::Found(row)) if !row.missing && row.path.is_file() => {
                self.library_open_with(row.id, Some(link), cx);
            }
            Ok(SourceLookup::Unregistered(p)) => self.open_unregistered_source(p, link, cx),
            Ok(SourceLookup::Different(p)) => self.ask_other_scan(link, p, true, cx),
            other => {
                let why = match other {
                    Ok(SourceLookup::Found(row)) => {
                        t!("roundtrip-why-offline", name = row.title())
                    }
                    Err(e) => e,
                    _ => t!("roundtrip-why-missing"),
                };
                self.tell_warning(t!(
                    "status-roundtrip-source-missing",
                    name = file_name(&link.export)
                ));
                self.round.missing = Some((link, why));
                self.sheet = Some(Sheet::SourceMissing);
                cx.notify();
            }
        }
    }

    /// A source file the library does not know yet: added to it first when there is one.
    fn open_unregistered_source(
        &mut self,
        path: PathBuf,
        link: ExportLink,
        cx: &mut Context<Self>,
    ) {
        let Some(lib) = self.library.lib.clone() else {
            return self.open_plain_source(path, link, cx);
        };
        let Some(held) = self.read_file(&path, cx) else {
            return;
        };
        let at = crate::clock::now().timestamp();
        cx.spawn(async move |this, cx| {
            let _held = held;
            let p = path.clone();
            let scan = cx
                .background_executor()
                .spawn(async move { lib.register_file(&p, at, None) })
                .await;
            let _ = this.update(cx, |w, cx| match scan {
                Ok(id) => w.library_open_with(id, Some(link), cx),
                Err(_) => w.open_plain_source(path, link, cx),
            });
        })
        .detach();
    }

    /// Opens a source scan without the library (none, or it would not take the file).
    fn open_plain_source(&mut self, path: PathBuf, link: ExportLink, cx: &mut Context<Self>) {
        let Some(held) = self.read_file(&path, cx) else {
            return;
        };
        let side = self.settings.performance.working_side();
        cx.spawn(async move |this, cx| {
            let _held = held;
            let p = path.clone();
            let loaded = cx
                .background_executor()
                .spawn(async move { crate::scan_cache::open_quick(&p, None, side) })
                .await;
            let _ = this.update(cx, |w, cx| {
                match loaded {
                    Ok(shown) => {
                        let name = path
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let id = w.alloc_doc();
                        let mut d = super::Doc::scan(id, name, Some(path.clone()), shown);
                        d.opened = true;
                        w.docs.push(d);
                        let i = w.docs.len() - 1;
                        w.select(Some(i), cx);
                        w.attach_export(id, link, cx);
                        w.remember_recent(path.clone(), cx);
                    }
                    Err(e) => w.tell_failed(t!(
                        "status-library-open-failed",
                        path = path.display().to_string(),
                        error = e.to_string()
                    )),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Links document `id` to the export in `link` and loads the setting it was rendered with
    /// (one undo step; the library keeps it as a history step).
    pub(super) fn attach_export(&mut self, id: u64, link: ExportLink, cx: &mut Context<Self>) {
        let Some(i) = self.docs.iter().position(|d| d.id == id) else {
            return;
        };
        let pixel_hash = self
            .library
            .lib
            .as_ref()
            .and_then(|l| l.export_record(&link.export).ok().flatten())
            .map(|r| r.pixel_hash);
        self.round.targets.insert(
            id,
            ExportTarget {
                path: link.export.clone(),
                render: link.origin.render.clone(),
                pixel_hash,
            },
        );
        let note = match &link.origin.setting {
            Some(s) if *s != self.docs[i].setting() => {
                let label = t!("roundtrip-step", name = file_name(&link.export));
                self.docs[i].set_setting_labelled(s.clone(), label);
                if self.selected == Some(i) {
                    self.after_restore(i, cx);
                }
                "loaded"
            }
            Some(_) => "same",
            None => "too-large",
        };
        self.status = t!(
            "status-roundtrip-opened",
            name = self.docs[i].name.clone(),
            export = file_name(&link.export),
            setting = note
        );
        cx.notify();
    }

    /// The Locate button of the missing-source sheet: the scan file picked stands in for the
    /// source. Asks first when it is not the scan the export recorded.
    fn locate_source(&mut self, link: ExportLink, cx: &mut Context<Self>) {
        pick_path(
            cx,
            PickKind::Files,
            &t!("roundtrip-use-scan"),
            move |w, path, cx| {
                w.round.clear_prompts();
                w.sheet = None;
                w.status = t!("status-roundtrip-checking", name = file_name(&path));
                cx.notify();
                let lib = w.library.lib.clone();
                let src = link.origin.source.clone();
                cx.spawn(async move |this, cx| {
                    let p = path.clone();
                    let same = cx
                        .background_executor()
                        .spawn(async move { same_scan(lib.as_deref(), &src, &p) })
                        .await;
                    let _ = this.update(cx, |w, cx| match same {
                        Ok(Some(true)) => w.open_located(link, path, cx),
                        Ok(known) => w.ask_other_scan(link, path, known.is_some(), cx),
                        Err(e) => {
                            w.tell_failed(t!(
                                "status-library-open-failed",
                                path = path.display().to_string(),
                                error = e.to_string()
                            ));
                            cx.notify();
                        }
                    });
                })
                .detach();
            },
        );
    }

    /// `path` is not the scan the export was made from (`sure`), or nobody can tell: asks before it
    /// stands in for it.
    fn ask_other_scan(
        &mut self,
        link: ExportLink,
        path: PathBuf,
        sure: bool,
        cx: &mut Context<Self>,
    ) {
        self.status = t!(
            "status-roundtrip-other-scan",
            name = file_name(&path),
            export = file_name(&link.export)
        );
        // A sheet opened during the check stays: nothing is linked, and the status says why.
        if self.sheet.is_none() {
            self.round.other = Some((link, path, sure));
            self.sheet = Some(Sheet::OtherScan);
        }
        cx.notify();
    }

    /// Opens the file picked for the source of an export and links it.
    fn open_located(&mut self, link: ExportLink, path: PathBuf, cx: &mut Context<Self>) {
        self.open_export_source(link, Ok(SourceLookup::Unregistered(path)), cx);
    }

    // ---- sheets and panel ----------------------------------------------------------------

    /// The sheet that asks before an update replaces a file changed in another program.
    pub(super) fn update_export_sheet(&self, cx: &mut Context<Self>) -> Div {
        let name = self
            .round
            .prompt
            .and_then(|(id, _)| self.round.targets.get(&id))
            .map(|t| file_name(&t.path))
            .unwrap_or_default();
        let (text, replace) = match self.round.prompt.map(|(_, w)| w) {
            Some(Why::EditedOutside) => (
                t!("roundtrip-edited-outside", name = name.clone()),
                t!("roundtrip-replace-anyway"),
            ),
            _ => (
                t!("roundtrip-unknown-writer", name = name.clone()),
                t!("roundtrip-update-anyway"),
            ),
        };
        div()
            .v_flex()
            .gap_2()
            .pt_2()
            .child(div().text_role(TextRole::Body, cx).child(text))
            .child(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(tid(
                        "update-cancel",
                        button(
                            "update-cancel",
                            ButtonKind::Secondary,
                            ButtonSize::Small,
                            cx,
                        )
                        .label(t!("export-cancel"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.round.prompt = None;
                            this.close_sheet(window, cx);
                        })),
                    ))
                    .child(tid(
                        "update-save-new",
                        button(
                            "update-save-new",
                            ButtonKind::Secondary,
                            ButtonSize::Small,
                            cx,
                        )
                        .label(t!("roundtrip-save-new"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.round.prompt = None;
                            this.close_sheet(window, cx);
                            this.export_selected(window, cx);
                        })),
                    ))
                    .child(tid(
                        "update-replace",
                        button("update-replace", ButtonKind::Primary, ButtonSize::Small, cx)
                            .label(replace)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let prompt = this.round.prompt.take();
                                this.close_sheet(window, cx);
                                if let Some((id, _)) = prompt {
                                    this.run_update(id, cx);
                                }
                            })),
                    )),
            )
    }

    /// The sheet that says which source scan an export needs and cannot find.
    pub(super) fn source_missing_sheet(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let Some((link, why)) = &self.round.missing else {
            return div();
        };
        let src = &link.origin.source;
        let hash = src.hash.as_deref().map_or(String::new(), |h| {
            let start = h[..h.len().min(12)].to_string();
            t!("roundtrip-content-hash", hash = start)
        });
        div()
            .v_flex()
            .gap_2()
            .pt_2()
            .child(div().text_role(TextRole::Body, cx).child(t!(
                "roundtrip-source-missing",
                name = file_name(&link.export),
                why = why.clone()
            )))
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(format!("{}{hash}", src.path.display())),
            )
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(t!("roundtrip-source-missing-help")),
            )
            .child(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(tid(
                        "source-cancel",
                        button(
                            "source-cancel",
                            ButtonKind::Secondary,
                            ButtonSize::Small,
                            cx,
                        )
                        .label(t!("export-cancel"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.round.missing = None;
                            this.close_sheet(window, cx);
                        })),
                    ))
                    .child(tid(
                        "source-relink",
                        button(
                            "source-relink",
                            ButtonKind::Secondary,
                            ButtonSize::Small,
                            cx,
                        )
                        .label(t!("roundtrip-find-moved"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.round.missing = None;
                            this.close_sheet(window, cx);
                            this.choose_library_relink(cx);
                        })),
                    ))
                    .child(tid(
                        "source-locate",
                        button("source-locate", ButtonKind::Primary, ButtonSize::Small, cx)
                            .label(t!("roundtrip-locate"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some((link, _)) = this.round.missing.clone() {
                                    this.locate_source(link, cx);
                                }
                            })),
                    )),
            )
    }

    /// The sheet that asks before a file that is not the recorded scan becomes an export's source.
    pub(super) fn other_scan_sheet(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let Some((link, path, sure)) = &self.round.other else {
            return div();
        };
        let (name, export) = (file_name(path), file_name(&link.export));
        let text = match sure {
            true => t!("roundtrip-different-scan", name = name, export = export),
            false => t!("roundtrip-other-scan", name = name, export = export),
        };
        div()
            .v_flex()
            .gap_2()
            .pt_2()
            .child(div().text_role(TextRole::Body, cx).child(text))
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(t!("roundtrip-other-scan-help")),
            )
            .child(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(tid(
                        "other-cancel",
                        button("other-cancel", ButtonKind::Secondary, ButtonSize::Small, cx)
                            .label(t!("export-cancel"))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.close_sheet(window, cx)),
                            ),
                    ))
                    .child(tid(
                        "other-use",
                        button("other-use", ButtonKind::Secondary, ButtonSize::Small, cx)
                            .label(t!("roundtrip-use-anyway"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                let other = this.round.other.take();
                                this.close_sheet(window, cx);
                                if let Some((link, path, _)) = other {
                                    this.open_located(link, path, cx);
                                }
                            })),
                    ))
                    .child(tid(
                        "other-locate",
                        button("other-locate", ButtonKind::Primary, ButtonSize::Small, cx)
                            .label(t!("roundtrip-locate"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some((link, ..)) = this.round.other.clone() {
                                    this.locate_source(link, cx);
                                }
                            })),
                    )),
            )
    }

    /// The Linked export section of the Scan tab: shown while the selected document has an
    /// export to update.
    pub(super) fn linked_export_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(t) = self
            .selected
            .and_then(|i| self.round.targets.get(&self.docs[i].id))
        else {
            return panel;
        };
        let p = palette(cx);
        let (head, open) = self.header("Linked export", None, cx);
        panel = panel.child(head);
        if open {
            let path = t.path.clone();
            panel = panel
                .child(
                    div()
                        .h_flex()
                        .gap_1()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_role(TextRole::Caption, cx)
                                .child(file_name(&t.path)),
                        )
                        .child(tid(
                            "export-reveal",
                            tool_button(
                                "export-reveal",
                                IconName::Eye,
                                crate::i18n::reveal_label(),
                            )
                            .xsmall()
                            .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&path))),
                        ))
                        .child(tid(
                            "export-unlink",
                            tool_button("export-unlink", IconName::X, t!("roundtrip-unlink-tip"))
                                .xsmall()
                                .on_click(cx.listener(|this, _, _, cx| this.unlink_export(cx))),
                        )),
                )
                .child(
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .child(t!(
                            "roundtrip-linked-note",
                            format = t.render.spec.format.label()
                        )),
                )
                .child(tid(
                    "update-export",
                    button(
                        "update-export",
                        ButtonKind::Secondary,
                        ButtonSize::Small,
                        cx,
                    )
                    .label(t!("action-update-export"))
                    .on_click(cx.listener(|this, _, _, cx| this.update_export(cx))),
                ));
        }
        panel
    }

    /// The round-trip part of the UI test state.
    pub(super) fn roundtrip_state(&self) -> String {
        let Some(t) = self
            .selected
            .and_then(|i| self.round.targets.get(&self.docs[i].id))
        else {
            return "linked export: none\n".into();
        };
        format!(
            "linked export: {} format={:?} hashed={}\n",
            file_name(&t.path),
            t.render.spec.format,
            t.pixel_hash.is_some()
        )
    }
}
