//! Export from the Library: the selected scans go through the batch export (`batch_export.rs`)
//! with their current edits, and those that are not open do not open.

use std::path::Path;
use std::sync::Arc;

use flexdrum_imaging::document::ScanDocument;
use flexdrum_imaging::workflow;
use flexdrum_library::{Library, ScanRow};
use gpui_kit::*;

use super::Workspace;
use crate::t;
use crate::workspace::batch_export::{DocFrom, ExportDoc, ExportRun};

/// The scan at `path` with its current library setting. Its pixels stay in the file until the
/// export reads them, so a run of many scans does not fill the memory.
fn read(lib: &Library, scan: i64, path: &Path) -> Result<ScanDocument, String> {
    let mut doc = ScanDocument::open_unloaded(path)
        .or_else(|_| workflow::open_scan_file(path))
        .map_err(|e| e.to_string())?;
    doc.image.unload();
    let setting = lib.current_setting(scan).map_err(|e| e.to_string())?;
    if let Some(s) = setting {
        match doc.settings.current_mut() {
            Some(cur) => *cur = s,
            None => doc.settings.settings.push(s),
        }
    }
    Ok(doc)
}

impl Workspace {
    /// The scans selected in the Library, in the order the grid shows them.
    pub(super) fn library_selection_rows(&self) -> Vec<ScanRow> {
        let ids = self.library_selection();
        let rows = self.library.results.iter();
        rows.filter(|r| ids.contains(&r.id)).cloned().collect()
    }

    /// Export... in the Library's menu: the batch export sheet for the selected scans.
    pub(super) fn open_library_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.library_selection_rows();
        if !rows.is_empty() {
            self.open_batch_sheet(Some(rows), window, cx);
        }
    }

    /// The Library scan `r`, to export: its open document when it has one.
    pub(in crate::workspace) fn export_library_doc(&mut self, r: &ScanRow) -> ExportDoc {
        let mut docs = self.docs.iter();
        if let Some(i) = docs.position(|d| self.library.scan_of(d.id) == Some(r.id)) {
            return ExportDoc {
                trash: None,
                ..self.export_doc(i)
            };
        }
        let held = self.library.files().read(&r.path);
        let path = r.path.display().to_string();
        let from = if r.missing || !r.path.is_file() {
            DocFrom::Failed(t!("status-library-file-missing", path = path))
        } else if held.is_none() {
            DocFrom::Failed(t!("status-library-restore-wait", name = r.title()))
        } else {
            DocFrom::Library {
                scan: r.id,
                path: r.path.clone(),
            }
        };
        ExportDoc {
            id: self.alloc_doc(),
            name: r.title(),
            from,
            size: (r.width.max(0) as usize, r.height.max(0) as usize),
            source: Some((r.path.clone(), Some(r.id))),
            trash: None,
            held: held.map(Arc::new),
        }
    }

    /// Reads the scans of `run` that are not open, in the background, then queues them all.
    pub(in crate::workspace) fn read_library_docs(
        &mut self,
        mut run: ExportRun,
        cx: &mut Context<Self>,
    ) {
        let Some(lib) = self.library.lib.clone() else {
            return;
        };
        self.status = t!("status-batch-reading", count = run.docs.len());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let run = cx
                .background_executor()
                .spawn(async move {
                    for d in &mut run.docs {
                        if let DocFrom::Library { scan, path } = &d.from {
                            d.from = match read(&lib, *scan, path) {
                                Ok(doc) => DocFrom::Ready(Arc::new(doc)),
                                Err(e) => DocFrom::Failed(e),
                            };
                        }
                    }
                    run
                })
                .await;
            let _ = this.update(cx, |w, cx| w.queue_read_exports(run, cx));
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's `test` attribute would come with it.
    use flexdrum_imaging::develop::Film;
    use flexdrum_imaging::workflow;
    use flexdrum_library::{Library, fixtures};

    use super::read;

    #[test]
    fn a_scan_that_is_not_open_is_read_with_its_library_edits() {
        let dir = std::env::temp_dir().join(format!("flexdrum-lib-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let files = fixtures::write_folder(&dir).unwrap();
        let lib = Library::open_in_memory().unwrap();
        let scan = lib.register_file(&files[0], 1_770_000_000, None).unwrap();
        let copy = lib.virtual_copy(scan, "B&W").unwrap();
        let mut edited = lib.current_setting(scan).unwrap().unwrap();
        edited.correction.brightness = Some(6);
        lib.commit(scan, &edited, "Brightness +6").unwrap();
        let bw = workflow::default_setting(Film::BwNegative);
        lib.commit(copy, &bw, "Film").unwrap();

        // The file is the same; the edits are each scan's own.
        let doc = read(&lib, scan, &files[0]).unwrap();
        assert_eq!(doc.current(), edited);
        assert_eq!(read(&lib, copy, &files[0]).unwrap().current(), bw);
        assert!(doc.image.load().is_ok());
        assert!(read(&lib, scan, &dir.join("none.fff")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
