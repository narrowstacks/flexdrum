//! Saving and exporting documents, and the output folder.

use std::path::PathBuf;

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::document::{Flavor, SaveOptions};
use flexdrum_imaging::icc::ColorOptions;
use flexdrum_imaging::lut::{self, LutOptions};
use gpui_kit::*;

use super::pick::{PickKind, pick_new_path, pick_path};
use super::{SaveState, Workspace};
use crate::doc::Kind;

impl Workspace {
    /// Where scans are written: `FLEXDRUM_OUTPUT_DIR`, the chosen folder, or Pictures.
    pub(super) fn output_dir(&self) -> PathBuf {
        if let Some(d) = std::env::var_os("FLEXDRUM_OUTPUT_DIR") {
            return PathBuf::from(d);
        }
        self.settings.output_dir.clone().unwrap_or_else(|| {
            dirs::picture_dir()
                .or_else(dirs::home_dir)
                .unwrap_or_else(|| PathBuf::from("."))
                .join("Flexdrum")
        })
    }

    /// Asks where to export the selected document in the format chosen in Settings.
    pub(super) fn export_selected(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let ext = self.settings.export.format.extension();
        let (dir, name) = self.suggested(i, "", ext);
        pick_new_path(cx, &dir, Some(&name), |w, path, cx| w.export_to(path, cx));
    }

    /// Exports the selected document to `path` with the export settings, in the background.
    pub fn export_to(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let doc = self.docs[i].doc().clone();
        let spec = self.settings.export.clone();
        let opts = flexdrum_imaging::document::ExportOptions {
            rounding: self.settings.export_rounding,
            compress: self.settings.compress_exports,
            color: Some(self.export_color()),
        };
        self.status = format!("Exporting {}...", spec.format.label());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { doc.export(&p, &spec, &opts) })
                .await;
            let _ = this.update(cx, |w, cx| {
                w.status = match result {
                    Ok(()) => format!("Exported {}", path.display()),
                    Err(e) => format!("Export failed: {e}"),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// The color management of exports, from Settings.
    fn export_color(&self) -> ColorOptions {
        ColorOptions {
            rgb: self.settings.output_space,
            gray: self.settings.gray_output,
            input: Some(self.input_profile.clone()),
        }
    }

    /// Asks where to save the selected document's look as a 3D LUT.
    pub(super) fn export_lut_selected(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let (dir, name) = self.suggested(i, " look", "cube");
        pick_new_path(cx, &dir, Some(&name), |w, path, cx| {
            w.export_lut_to(path, cx)
        });
    }

    /// Writes the selected document's look to `path` as a `.cube` (converted like exports), and
    /// beside it the scan's log TIFF the LUT takes as input, in the background.
    pub fn export_lut_to(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let doc = self.docs[i].doc().clone();
        let opts = LutOptions {
            size: lut::DEFAULT_SIZE,
            color: self.export_color(),
        };
        let title = path.file_stem().map_or_else(
            || "Flexdrum look".into(),
            |s| s.to_string_lossy().into_owned(),
        );
        self.status = "Exporting look as LUT...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { lut::export_with_input(&doc, &p, &title, &opts) })
                .await;
            let _ = this.update(cx, |w, cx| {
                w.status = match result {
                    Ok(r) => {
                        let name = |p: &std::path::Path| {
                            p.file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned()
                        };
                        format!(
                            "Exported look LUT {} with its input {} (Delta E to Flexdrum's \
                             render: mean {:.2}, max {:.2})",
                            name(&path),
                            name(&lut::input_path(&path)),
                            r.accuracy.mean,
                            r.accuracy.max
                        )
                    }
                    Err(e) => format!("LUT export failed: {e}"),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Cmd/Ctrl+S: rewrite a scan this session saved; anything else (opened files, previews)
    /// asks for a location so an original 3F is never overwritten in our format.
    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let d = &mut self.docs[i];
        let path = match (d.kind(), &d.save) {
            (Kind::Scan { path: Some(p) }, SaveState::Saved | SaveState::Failed(_)) => p.clone(),
            _ => return self.save_selected(Flavor::Flexdrum, cx),
        };
        let (doc, id) = (d.doc().clone(), d.id);
        d.save = SaveState::Saving;
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { doc.save(&p, Flavor::Flexdrum) })
                .await;
            let _ = this.update(cx, |w, cx| {
                if let Some(d) = w.docs.iter_mut().find(|d| d.id == id) {
                    d.save = match &result {
                        Ok(()) => SaveState::Saved,
                        Err(e) => SaveState::Failed(e.to_string()),
                    };
                    if result.is_ok() {
                        d.written = Some(Flavor::Flexdrum);
                    }
                }
                if result.is_ok() {
                    w.mark_saved(id, cx);
                }
                if result.is_ok() {
                    w.library_file_saved(path.clone(), cx);
                }
                w.status = match result {
                    Ok(()) => format!("Saved {}", path.display()),
                    Err(e) => format!("Save failed: {e}"),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn save_selected(&mut self, flavor: Flavor, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let id = self.docs[i].id;
        let doc = self.docs[i].doc().clone();
        let suffix = if flavor == Flavor::FlexColor {
            " (FlexColor)"
        } else {
            ""
        };
        let (dir, name) = self.suggested(i, suffix, "fff");
        let opts = SaveOptions {
            binary_settings: self.settings.max_flexcolor_compat,
        };
        pick_new_path(cx, &dir, Some(&name), move |_, path, cx| {
            cx.spawn(async move |this, cx| {
                let p = path.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move { doc.save_with(&p, flavor, opts) })
                    .await;
                let _ = this.update(cx, |w, cx| {
                    if result.is_ok() {
                        if let Some(d) = w.docs.iter_mut().find(|d| d.id == id) {
                            d.written = Some(flavor);
                        }
                        if flavor == Flavor::Flexdrum {
                            w.mark_saved(id, cx);
                        }
                    }
                    w.status = match result {
                        Ok(()) => format!("Saved {}", path.display()),
                        Err(e) => format!("Save failed: {e}"),
                    };
                    cx.notify();
                });
            })
            .detach();
        });
    }

    pub(super) fn choose_output_dir(&mut self, cx: &mut Context<Self>) {
        pick_path(cx, PickKind::Folders, "Choose", |w, dir, cx| {
            w.status = format!("Scans now go to {}", dir.display());
            w.settings.output_dir = Some(dir);
            w.save_settings(cx);
        });
    }

    pub(super) fn reveal_output(&mut self, cx: &mut Context<Self>) {
        let dir = self.output_dir();
        let _ = std::fs::create_dir_all(&dir);
        cx.reveal_path(&dir);
    }
}
