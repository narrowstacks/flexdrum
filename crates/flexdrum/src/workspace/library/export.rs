//! Export from the Library: the selected scans go through the batch export (`batch_export.rs`)
//! with their current edits, and those that are not open do not open.

use std::path::Path;
use std::sync::Arc;

use flexdrum_imaging::document::ScanDocument;
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::workflow;
use flexdrum_library::{Library, ScanRow};
use gpui_kit::*;

use super::Workspace;
use super::restore::{FileUse, InUse};
use crate::t;
use crate::workspace::batch_export::{DocFrom, ExportDoc, ExportRun};
use crate::workspace::tasks::Task;

/// Opens the scan at `path` with `setting`. Its pixels stay in the file until the export reads
/// them, so a run of many scans does not fill the memory.
fn open(path: &Path, setting: Option<ImageSetting>) -> flexdrum_imaging::Result<ScanDocument> {
    let mut doc = ScanDocument::open_unloaded(path).or_else(|_| workflow::open_scan_file(path))?;
    doc.image.unload();
    if let Some(s) = setting {
        match doc.settings.current_mut() {
            Some(cur) => *cur = s,
            None => doc.settings.settings.push(s),
        }
    }
    Ok(doc)
}

/// The library's `scan` with its current edits, and the mark that its file is in use.
fn read(
    lib: &Library,
    files: &FileUse,
    scan: i64,
    path: &Path,
) -> Result<(ScanDocument, InUse), String> {
    let shown = path.display().to_string();
    if !path.is_file() {
        return Err(t!("status-library-file-missing", path = shown));
    }
    let Some(held) = files.read(path) else {
        return Err(t!("status-library-restore-wait", name = shown));
    };
    let setting = lib.current_setting(scan).map_err(|e| e.to_string())?;
    let doc = open(path, setting).map_err(|e| e.to_string())?;
    Ok((doc, held))
}

/// `doc` as it was queued, read again when its file was saved since: a save changes the edits
/// in the file, and the export keeps the queued ones.
pub(in crate::workspace) fn refreshed(doc: Arc<ScanDocument>, file: &InUse) -> Arc<ScanDocument> {
    if doc.image.resident().is_some() || doc.image.reloadable() {
        return doc;
    }
    // A file that cannot be read keeps the old document, whose export says why.
    open(file.path(), Some(doc.current())).map_or(doc, Arc::new)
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
        ExportDoc {
            id: self.alloc_doc(),
            name: r.title(),
            from: DocFrom::Library {
                scan: r.id,
                path: r.path.clone(),
            },
            size: (r.width.max(0) as usize, r.height.max(0) as usize),
            source: Some((r.path.clone(), Some(r.id))),
            trash: None,
            held: None,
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
        let files = self.library.files();
        let status = t!("status-batch-reading", count = run.docs.len());
        self.run_task(
            Task::new("Exporting", status.clone()).status(status),
            cx,
            move || {
                for d in &mut run.docs {
                    if let DocFrom::Library { scan, path } = &d.from {
                        d.from = match read(&lib, &files, *scan, path) {
                            Ok((doc, held)) => {
                                d.held = Some(Arc::new(held));
                                DocFrom::Ready(Arc::new(doc))
                            }
                            Err(e) => DocFrom::Failed(e),
                        };
                    }
                }
                run
            },
            |w, run, cx| w.queue_read_exports(run, cx),
        );
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's `test` attribute would come with it.
    use flexdrum_imaging::develop::Film;
    use flexdrum_imaging::document::{Flavor, ScanDocumentExt};
    use flexdrum_imaging::workflow;
    use flexdrum_library::{Library, fixtures};

    use super::super::restore::FileUse;
    use super::{read, refreshed};
    use std::sync::Arc;

    #[test]
    fn a_scan_that_is_not_open_is_read_with_its_library_edits() {
        let dir = std::env::temp_dir().join(format!("flexdrum-lib-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = fixtures::write_folder(&dir).unwrap();
        let lib = Library::open_in_memory().unwrap();
        let scan = lib.register_file(&paths[0], 1_770_000_000, None).unwrap();
        let copy = lib.virtual_copy(scan, "B&W").unwrap();
        let mut edited = lib.current_setting(scan).unwrap().unwrap();
        edited.correction.brightness = Some(6);
        lib.commit(scan, &edited, "Brightness +6").unwrap();
        let bw = workflow::default_setting(Film::BwNegative);
        lib.commit(copy, &bw, "Film").unwrap();

        // The file is the same; the edits are each scan's own.
        let files = FileUse::default();
        let (doc, held) = read(&lib, &files, scan, &paths[0]).unwrap();
        assert_eq!(doc.current(), edited);
        assert_eq!(read(&lib, &files, copy, &paths[0]).unwrap().0.current(), bw);
        assert!(read(&lib, &files, scan, &dir.join("none.fff")).is_err());

        // Saved with other edits before its turn: the export still has the queued ones.
        let mut saved = workflow::open_scan_file(&paths[0]).unwrap();
        *saved.settings.current_mut().unwrap() = bw;
        std::fs::remove_file(&paths[0]).unwrap();
        saved.save(&paths[0], Flavor::Flexdrum).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&paths[0])
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH)
            .unwrap();
        assert!(doc.image.load().is_err());
        let again = refreshed(Arc::new(doc), &held);
        assert!(again.image.load().is_ok());
        assert_eq!(again.current(), edited);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
