//! Saving and exporting documents, and the output folder.

use std::path::PathBuf;

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::document::{ExportOptions, Flavor, SaveOptions};
use flexdrum_imaging::icc::ColorOptions;
use flexdrum_imaging::lut::{self, LutOptions};
use flexdrum_library::settings::ExportSettings;
use gpui_kit::*;

use super::pick::{PickKind, pick_new_path, pick_path};
use super::prefs::AppSettings;
use super::status::outcome;
use super::tasks::Task;
use super::{SaveState, Workspace};
use crate::doc::Kind;
use crate::t;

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

    /// File > Export...: the export sheet, with its presets, for the selected document.
    pub(super) fn export_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_export_sheet(window, cx);
    }

    /// Exports the selected document to `path` with the export settings, in the background.
    /// The file remembers its source scan and setting (round-trip editing).
    pub fn export_to(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let spec = self.settings.export.clone();
        let opts = self.export_options();
        self.run_export(i, path, spec, opts, cx);
    }

    /// The export choices from Settings, as `flexctl` reads them from the same file.
    pub(super) fn export_settings(&self) -> ExportSettings {
        export_settings_of(&self.settings)
    }

    /// The export options from Settings: one place for single and batch exports, the same
    /// resolution `flexctl` makes from the settings file.
    pub(super) fn export_options(&self) -> ExportOptions {
        self.export_settings()
            .options(Some(self.input_profile.clone()))
    }

    /// The export options of `settings` (Settings with a preset applied, say). JPEG tables follow
    /// the performance profile, as in `export_options`.
    pub(super) fn export_options_for(&self, settings: &ExportSettings) -> ExportOptions {
        ExportOptions {
            optimize_jpeg: self.settings.performance.optimize_jpeg(),
            ..settings.options(Some(self.input_profile.clone()))
        }
    }

    /// The color management of exports, from Settings.
    pub(super) fn export_color(&self) -> ColorOptions {
        self.export_options().color.unwrap_or_default()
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
        let name = |p: &std::path::Path| {
            p.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        let task = Task::new("Exporting", name(&path)).status(t!("lut-exporting"));
        let p = path.clone();
        self.run_task(
            task,
            cx,
            // Not through `export::run`: a `.cube` is text, with no picture to check.
            move || lut::export_with_input(&doc, &p, &title, &opts),
            move |w, result, _| {
                let mark = outcome(&result);
                w.status = match result {
                    Ok(r) => t!(
                        "status-lut-exported",
                        file = name(&path),
                        input = name(&lut::input_path(&path)),
                        mean = crate::i18n::decimal(r.accuracy.mean, 2),
                        max = crate::i18n::decimal(r.accuracy.max, 2)
                    ),
                    Err(e) => t!("status-lut-failed", error = e.to_string()),
                };
                w.mark_status(mark);
            },
        );
    }

    /// Cmd/Ctrl+S: rewrite a scan this session saved; anything else (opened files, previews)
    /// asks for a location so an original 3F is never overwritten in our format.
    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        if !self.save_in_place(i, cx) {
            self.save_selected(Flavor::Flexdrum, cx);
        }
    }

    /// Rewrites document `i` where this session saved it; false (nothing done) for anything else.
    pub(super) fn save_in_place(&mut self, i: usize, cx: &mut Context<Self>) -> bool {
        let d = &mut self.docs[i];
        let path = match (d.kind(), &d.save) {
            (Kind::Scan { path: Some(p) }, SaveState::Saved | SaveState::Failed(_)) => p.clone(),
            _ => return false,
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
                    match &result {
                        Ok(_) => d.save = SaveState::Saved,
                        Err(e) => d.save_failed(e.to_string()),
                    }
                    if result.is_ok() {
                        d.wrote(&path, Flavor::Flexdrum);
                    }
                }
                w.trim_pixels(cx);
                if result.is_ok() {
                    w.mark_saved(id, &path, cx);
                }
                let mark = outcome(&result);
                w.status = match result {
                    Ok(hashes) => {
                        w.library_file_saved(path.clone(), crate::clock::now(), hashes, cx);
                        t!("status-saved", path = path.display().to_string())
                    }
                    Err(e) => t!("status-save-failed", error = e.to_string()),
                };
                w.mark_status(mark);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        true
    }

    pub(super) fn save_selected(&mut self, flavor: Flavor, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let suffix = if flavor == Flavor::FlexColor {
            " (FlexColor)"
        } else {
            ""
        };
        let (dir, name) = self.suggested(i, suffix, "fff");
        pick_new_path(cx, &dir, Some(&name), move |w, path, cx| {
            w.save_doc_to(i, flavor, path, cx)
        });
    }

    /// Saves document `i` as a 3F of `flavor` at `path`, in the background.
    pub(super) fn save_doc_to(
        &mut self,
        i: usize,
        flavor: Flavor,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.docs.get(i) else { return };
        let id = d.id;
        let doc = d.doc().clone();
        let opts = SaveOptions {
            binary_settings: self.settings.max_flexcolor_compat,
            ..Default::default()
        };
        let task = Task::new(
            "Saving",
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        );
        let p = path.clone();
        // A second file of a scan that the library has is not a new scan of a followed folder.
        let library = self.library.library_of(id);
        let all = self.library.lib.clone();
        self.run_task(
            task,
            cx,
            move || {
                // It replaces another scan of the library, whose edits are not for this one.
                let replaces = all.is_some_and(|l| matches!(l.scan_at(&p), Ok(Some(_))));
                let saved = doc.save_with(&p, flavor, opts)?;
                if let Some(Err(e)) = library.map(|l| l.leave_out(&p)) {
                    log::warn!("library: {e}");
                }
                Ok::<_, flexdrum_imaging::Error>((saved, replaces))
            },
            move |w, result, cx| {
                let linked = w.library.is_linked(id);
                if let Some(d) = w.docs.iter_mut().find(|d| d.id == id) {
                    match (&result, d.kind()) {
                        // The scan had no good file, and none in the library: this one is its
                        // file.
                        (Ok((hashes, replaces)), _)
                            if flavor == Flavor::Flexdrum && d.unwritten() && !linked =>
                        {
                            d.file_moved(path.clone());
                            d.save = SaveState::Saved;
                            d.wrote(&path, flavor);
                            let (now, hashes) = (crate::clock::now(), Some(hashes.clone()));
                            if !replaces {
                                w.library_attach(id, path.clone(), now, hashes, cx);
                            }
                        }
                        (Ok(_), _) => d.copied(flavor),
                        // It wrote over the scan's own file.
                        (Err(e), Kind::Scan { path: Some(p) }) if *p == path => {
                            d.save_failed(e.to_string())
                        }
                        _ => {}
                    }
                }
                if result.is_ok() {
                    if flavor == Flavor::Flexdrum {
                        w.mark_saved(id, &path, cx);
                    }
                    w.remember_recent(path.clone(), cx);
                }
                let mark = outcome(&result);
                w.status = match result {
                    Ok(_) => t!("status-saved", path = path.display().to_string()),
                    Err(e) => t!("status-save-failed", error = e.to_string()),
                };
                w.mark_status(mark);
            },
        );
    }

    pub(super) fn choose_output_dir(&mut self, cx: &mut Context<Self>) {
        pick_path(cx, PickKind::Folders, &t!("output-choose"), |w, dir, cx| {
            w.status = t!("status-output-dir", folder = dir.display().to_string());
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

/// The export choices in `s`; `ExportSettings::from_bytes` reads the same ones from the file.
fn export_settings_of(s: &AppSettings) -> ExportSettings {
    ExportSettings {
        spec: s.export.clone(),
        rounding: s.export_rounding,
        compress: s.compress_exports,
        space: s.output_space,
        gray: s.gray_output,
        link: s.link_exports,
        optimize_jpeg: s.performance.optimize_jpeg(),
    }
}

#[cfg(test)]
mod tests {
    use super::{AppSettings, ExportSettings, export_settings_of};
    use flexdrum_imaging::document::Rounding8;
    use flexdrum_imaging::export::Format;
    use flexdrum_imaging::icc::{GrayOutput, OutputSpace};
    use flexdrum_library::ConfigDir;

    /// The file the app writes is read back by the shared reader (what flexctl uses) as the same
    /// export settings, and a fresh app starts from the library's defaults.
    #[test]
    fn the_settings_file_reads_back_as_the_apps_export_settings() {
        let cfg = ConfigDir::at("/nonexistent");
        let mut s = AppSettings::default();
        assert_eq!(export_settings_of(&s), ExportSettings::default());
        s.export.format = Format::WebP;
        s.export.quality = 55;
        s.export.long_edge = Some(1600);
        s.export.credit.byline = Some("A".into());
        s.export_rounding = Rounding8::Truncate;
        s.compress_exports = false;
        s.output_space = OutputSpace::DisplayP3;
        s.gray_output = GrayOutput::Gamma18;
        s.link_exports = true;
        // The Reduced profile's streamed JPEG tables reach flexctl too (#471).
        s.performance.jpeg = crate::performance::Level::Reduced;
        assert!(!export_settings_of(&s).optimize_jpeg);
        let bytes = serde_json::to_vec_pretty(&s).unwrap();
        assert_eq!(
            ExportSettings::from_bytes(&bytes, &cfg),
            export_settings_of(&s)
        );
    }
}
