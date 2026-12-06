//! Saving and exporting documents, and the output folder.

use std::path::PathBuf;

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::document::{Flavor, SaveOptions};
use gpui_kit::*;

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
        let target = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = target.await else {
                return;
            };
            let _ = this.update(cx, |w, cx| w.export_to(path, cx));
        })
        .detach();
    }

    /// Exports the selected document to `path` with the export settings, in the background.
    pub fn export_to(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let doc = self.docs[i].doc().clone();
        let spec = self.settings.export.clone();
        let opts = flexdrum_imaging::document::ExportOptions {
            rounding: self.settings.export_rounding,
            compress: self.settings.compress_exports,
            color: Some(flexdrum_imaging::icc::ColorOptions {
                rgb: self.settings.output_space,
                gray: self.settings.gray_output,
                input: Some(self.input_profile.clone()),
            }),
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
                        d.mark_saved();
                    }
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
        let target = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = target.await else {
                return;
            };
            let p = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { doc.save_with(&p, flavor, opts) })
                .await;
            let _ = this.update(cx, |w, cx| {
                if result.is_ok() && flavor == Flavor::Flexdrum {
                    if let Some(d) = w.docs.iter_mut().find(|d| d.id == id) {
                        d.mark_saved();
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
    }

    pub(super) fn choose_output_dir(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |w, cx| {
                w.status = format!("Scans now go to {}", dir.display());
                w.settings.output_dir = Some(dir);
                w.save_settings(cx);
            });
        })
        .detach();
    }

    pub(super) fn reveal_output(&mut self, cx: &mut Context<Self>) {
        let dir = self.output_dir();
        let _ = std::fs::create_dir_all(&dir);
        cx.reveal_path(&dir);
    }
}
