//! Round-trip editing (docs/roadmap/round-trip-editing.md): exports remember their source scan
//! and setting; opening an export ("Edit in Flexdrum", from Lightroom's Edit In or Open With)
//! opens that scan with the setting, and "Update export" rewrites the file in place.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::roundtrip::{self, Origin, Render};
use flexdrum_imaging::workflow;
use flexdrum_library::{ExportState, Library, SourceLookup, content_hash, source_ref_of};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::*;

use super::pick::{PickKind, pick_path};
use super::testid::tid;
use super::{Sheet, Workspace};
use crate::doc::{Kind, Step};
use crate::icons::IconName;
use crate::render::VIEW_SIDE;
use crate::theme::{TextRole, TextRoleExt, palette};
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
}

impl RoundTripUi {
    /// Forgets the questions of the sheets (the sheet closed).
    pub fn clear_prompts(&mut self) {
        self.prompt = None;
        self.missing = None;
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
    fn export_source(&self, i: usize) -> Option<(PathBuf, Option<i64>)> {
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
        let doc = self.docs[i].doc().clone();
        let id = self.docs[i].id;
        // Linking is opt-in; off, the export is a plain file and the library is not involved.
        let source = self.export_source(i).filter(|_| self.settings.link_exports);
        let lib = self.library.lib.clone();
        self.status = format!("Exporting {}...", spec.format.label());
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
            let (s, o) = (spec.clone(), opts.clone());
            let result = cx
                .background_executor()
                .spawn(async move {
                    let Some((src, scan)) = source else {
                        doc.export(&p, &s, &o)?;
                        return Ok::<_, flexdrum_imaging::Error>(None);
                    };
                    let mut sref = source_ref_of(lib.as_deref(), &src);
                    // A virtual copy exports as itself.
                    if scan.is_some() {
                        sref.scan = scan;
                    }
                    let done = roundtrip::export_with_origin(&doc, &p, &s, &o, &sref)?;
                    let render = Render::of(&s, &o);
                    if let Some(l) = &lib
                        && let Err(e) = l.record_export(&p, sref.scan, &done.pixel_hash, &render)
                    {
                        log::warn!("library: export not recorded: {e}");
                    }
                    Ok(Some((done.pixel_hash, render)))
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                w.end_task(task);
                w.status = match &result {
                    Ok(_) => format!("Exported {}", path.display()),
                    Err(e) => format!("Export failed: {e}"),
                };
                if result.is_ok() {
                    w.stats_export(&path, format, None, crate::clock::now());
                    w.exported(id, &path, cx);
                }
                if let Ok(Some((hash, render))) = result {
                    w.round.targets.insert(
                        id,
                        ExportTarget {
                            path,
                            render,
                            pixel_hash: Some(hash),
                        },
                    );
                }
                cx.notify();
            });
        })
        .detach();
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
            self.status = "This document has no linked export; export it, or open an export".into();
            cx.notify();
            return;
        };
        let lib = self.library.lib.clone();
        self.status = format!("Checking {}...", file_name(&t.path));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let state = cx
                .background_executor()
                .spawn(async move { export_state(lib.as_deref(), &t) })
                .await;
            let _ = this.update(cx, |w, cx| match state {
                ExportState::Unchanged => w.run_update(id, cx),
                ExportState::Missing => {
                    w.status = "The linked export is no longer there; export again".into();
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
                    w.status = "Update paused: the export may have been edited elsewhere".into();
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
        self.status = format!("Updating {}...", file_name(&t.path));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (path, render) = (t.path.clone(), t.render.clone());
            let result = cx
                .background_executor()
                .spawn(async move {
                    let Some((src, scan)) = source else {
                        return Err(flexdrum_imaging::Error::Format(
                            "this document has no scan file to render from".into(),
                        ));
                    };
                    let mut sref = source_ref_of(lib.as_deref(), &src);
                    if scan.is_some() {
                        sref.scan = scan;
                    }
                    let done = roundtrip::update_export(&doc, &path, &sref, &render, Some(input))?;
                    if let Some(l) = &lib
                        && let Err(e) = l.record_export(&path, sref.scan, &done.pixel_hash, &render)
                    {
                        log::warn!("library: export not recorded: {e}");
                    }
                    Ok(done)
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                match result {
                    Ok(done) => {
                        w.status = format!(
                            "Updated {} ({} x {} px)",
                            file_name(&t.path),
                            done.size.0,
                            done.size.1
                        );
                        if let Some(t) = w.round.targets.get_mut(&id) {
                            t.pixel_hash = Some(done.pixel_hash);
                        }
                    }
                    Err(e) => w.status = format!("Update failed: {e}"),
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
            self.status = "Unlinked the export".into();
            cx.notify();
        }
    }

    // ---- Edit in Flexdrum ----------------------------------------------------------------

    /// Opens the scan an export was made from, with the setting it was rendered with, and links
    /// the document to the export so Update export rewrites it.
    pub(super) fn open_export(&mut self, export: PathBuf, origin: Origin, cx: &mut Context<Self>) {
        let lib = self.library.lib.clone();
        self.status = format!("Opening the source of {}...", file_name(&export));
        cx.notify();
        let link = ExportLink { export, origin };
        cx.spawn(async move |this, cx| {
            let src = link.origin.source.clone();
            let found = cx
                .background_executor()
                .spawn(async move {
                    match &lib {
                        Some(l) => l.find_source(&src).map_err(|e| e.to_string()),
                        None if src.path.is_file() => Ok(SourceLookup::Unregistered(src.path)),
                        None => Ok(SourceLookup::Missing),
                    }
                })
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
            other => {
                let why = match other {
                    Ok(SourceLookup::Found(row)) => {
                        format!("{} is in the library but its file is offline", row.title())
                    }
                    Err(e) => e,
                    _ => "it is not in the library and not at its recorded path".into(),
                };
                self.status = format!(
                    "The source scan of {} is not available",
                    file_name(&link.export)
                );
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
        let at = crate::clock::now().timestamp();
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let scan = cx
                .background_executor()
                .spawn(async move { lib.register_file(&p, at) })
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
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let doc = workflow::open_scan_file(&p)?;
                    let view = Arc::new(doc.image.downscale(VIEW_SIDE));
                    Ok::<_, flexdrum_imaging::Error>((doc, view))
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                match loaded {
                    Ok((doc, view)) => {
                        let name = path
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let id = w.alloc_doc();
                        w.docs.push(super::Doc::with_view(
                            id,
                            name,
                            Kind::Scan {
                                path: Some(path.clone()),
                            },
                            doc,
                            view,
                        ));
                        let i = w.docs.len() - 1;
                        w.select(Some(i), cx);
                        w.attach_export(id, link, cx);
                    }
                    Err(e) => w.status = format!("Could not open {}: {e}", path.display()),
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
                self.library
                    .set_next_label(id, format!("From export {}", file_name(&link.export)));
                self.docs[i].set_setting(s.clone(), Step::New);
                if self.selected == Some(i) {
                    self.after_restore(i, cx);
                }
                "its setting is loaded"
            }
            Some(_) => "the scan already has its setting",
            None => "its setting was too large for the file, so the scan keeps its own",
        };
        self.status = format!(
            "Opened {} from {}: {note}. Update Export (File menu) writes the new render back",
            self.docs[i].name,
            file_name(&link.export)
        );
        cx.notify();
    }

    /// The Locate button of the missing-source sheet: the scan file picked stands in for the
    /// source, with a note when it is not the file the export recorded.
    fn locate_source(&mut self, cx: &mut Context<Self>) {
        let Some((link, _)) = self.round.missing.clone() else {
            return;
        };
        pick_path(cx, PickKind::Files, "Use This Scan", move |w, path, cx| {
            w.round.missing = None;
            w.sheet = None;
            let want = link.origin.source.hash.clone();
            cx.spawn(async move |this, cx| {
                let p = path.clone();
                let same = cx
                    .background_executor()
                    .spawn(async move {
                        want.is_none_or(|h| content_hash(&p).is_ok_and(|now| now == h))
                    })
                    .await;
                let _ = this.update(cx, |w, cx| {
                    if !same {
                        log::info!(
                            "{} differs from the export's recorded source",
                            path.display()
                        );
                    }
                    w.open_export_source(link, Ok(SourceLookup::Unregistered(path)), cx);
                });
            })
            .detach();
        });
    }

    // ---- sheets and panel ----------------------------------------------------------------

    /// The sheet that asks before an update replaces a file changed in another program.
    pub(super) fn update_export_sheet(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let name = self
            .round
            .prompt
            .and_then(|(id, _)| self.round.targets.get(&id))
            .map(|t| file_name(&t.path))
            .unwrap_or_default();
        let (text, replace) = match self.round.prompt.map(|(_, w)| w) {
            Some(Why::EditedOutside) => (
                format!(
                    "{name} was changed in another program since Flexdrum wrote it. Updating \
                     replaces its pixels with the new render; keywords, ratings and other \
                     metadata stay."
                ),
                "Replace Anyway",
            ),
            _ => (
                format!(
                    "Flexdrum has no record of writing {name} on this computer, so changes made \
                     in another program cannot be ruled out. Updating replaces its pixels with \
                     the new render; keywords, ratings and other metadata stay."
                ),
                "Update Anyway",
            ),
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
                    .child("Save as New File exports the render to another name and leaves this file alone."),
            )
            .child(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(tid(
                        "update-cancel",
                        button("update-cancel", ButtonKind::Secondary, ButtonSize::Small, cx)
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.round.prompt = None;
                                this.close_sheet(window, cx);
                            })),
                    ))
                    .child(tid(
                        "update-save-new",
                        button("update-save-new", ButtonKind::Secondary, ButtonSize::Small, cx)
                            .label("Save as New File...")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.round.prompt = None;
                                this.close_sheet(window, cx);
                                this.export_selected(cx);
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
            format!(" (content {}...)", &h[..h.len().min(12)])
        });
        div()
            .v_flex()
            .gap_2()
            .pt_2()
            .child(div().text_role(TextRole::Body, cx).child(format!(
                "{} was made from a scan that is not available: {why}.",
                file_name(&link.export)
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
                    .child(
                        "Connect the drive and open the export again, search for the moved file, \
                         or point Flexdrum at the scan.",
                    ),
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
                        .label("Cancel")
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
                        .label("Find Moved Files...")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.round.missing = None;
                            this.close_sheet(window, cx);
                            this.choose_library_relink(cx);
                        })),
                    ))
                    .child(tid(
                        "source-locate",
                        button("source-locate", ButtonKind::Primary, ButtonSize::Small, cx)
                            .label("Locate Scan...")
                            .on_click(cx.listener(|this, _, _, cx| this.locate_source(cx))),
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
        let (head, open) = self.header("Linked export", IconName::Link, None, cx);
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
                            tool_button("export-reveal", IconName::Eye, "Show in Finder")
                                .xsmall()
                                .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&path))),
                        ))
                        .child(tid(
                            "export-unlink",
                            tool_button("export-unlink", IconName::X, "Stop linking this export")
                                .xsmall()
                                .on_click(cx.listener(|this, _, _, cx| this.unlink_export(cx))),
                        )),
                )
                .child(
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .child(format!(
                            "{} export; Update Export renders this scan again over the file and keeps its keywords and ratings.",
                            t.render.spec.format.label()
                        )),
                )
                .child(tid(
                    "update-export",
                    button("update-export", ButtonKind::Secondary, ButtonSize::Small, cx)
                        .label("Update Export")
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
