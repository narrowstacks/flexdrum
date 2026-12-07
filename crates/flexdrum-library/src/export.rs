//! The one export path: what every export does, whoever asks for it (the app's single, batch
//! and update exports, `flexctl --export` and `flexctl update-export`).
//!
//! An export is written, linked to its source scan when it has one (round-trip editing, see
//! [`crate::SourceLookup`]), read back with [`verify::check_written`], and, when linked,
//! recorded in the library so an update can tell Flexdrum's file from one retouched elsewhere.
//! Callers keep only their own concerns: task rows, status text, the batch's trash option.

use std::path::Path;
use std::sync::Arc;

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::document::{ExportOptions, ScanDocument};
use flexdrum_imaging::export::{ExportSpec, Format};
use flexdrum_imaging::icc::InputProfile;
use flexdrum_imaging::roundtrip::{self, Render};
use flexdrum_imaging::verify;

use crate::{Error, Library, Result, source_ref_of};

/// What to write.
pub enum Write<'a> {
    /// A new file with these choices.
    New {
        spec: &'a ExportSpec,
        opts: &'a ExportOptions,
    },
    /// The export at the job's path rendered again with the choices it was made with, its other
    /// metadata kept (`roundtrip::update_export`). Needs a source.
    Update {
        render: &'a Render,
        input: Option<Arc<InputProfile>>,
    },
}

/// The scan file an export is linked to.
#[derive(Clone, Copy, Debug)]
pub struct Source<'a> {
    pub path: &'a Path,
    /// The library scan, when the caller knows it (a virtual copy exports as itself); else the
    /// library looks the file up.
    pub scan: Option<i64>,
}

pub struct ExportJob<'a> {
    pub doc: &'a ScanDocument,
    pub path: &'a Path,
    pub write: Write<'a>,
    /// `None` writes a plain file: no link, nothing recorded.
    pub source: Option<Source<'a>>,
}

/// What a linked export recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Linked {
    /// `roundtrip::pixel_hash` of the file as written.
    pub pixel_hash: String,
    pub render: Render,
    pub scan: Option<i64>,
}

/// What an export wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exported {
    /// Pixel size, as read back from the file.
    pub size: (u32, u32),
    pub link: Option<Linked>,
    /// Things that went wrong without failing the export (the library record).
    pub notes: Vec<String>,
}

/// Writes `job`, links, verifies and records it. `lib` is where a linked export is recorded
/// and its source looked up; `None` links by the source file's own hash and records nothing.
pub fn run(job: &ExportJob, lib: Option<&Library>) -> Result<Exported> {
    let (format, link) = match (&job.write, job.source) {
        (Write::New { spec, opts }, None) => {
            job.doc.export(job.path, spec, opts)?;
            (spec.format, None)
        }
        (Write::New { spec, opts }, Some(src)) => {
            let sref = source_of(lib, src);
            let done = roundtrip::export_with_origin(job.doc, job.path, spec, opts, &sref)?;
            (
                spec.format,
                Some(Linked {
                    pixel_hash: done.pixel_hash,
                    render: Render::of(spec, opts),
                    scan: sref.scan,
                }),
            )
        }
        (Write::Update { .. }, None) => {
            return Err(Error::Other(
                "this document has no scan file to render from".into(),
            ));
        }
        (Write::Update { render, input }, Some(src)) => {
            let sref = source_of(lib, src);
            let done = roundtrip::update_export(job.doc, job.path, &sref, render, input.clone())?;
            (
                render.spec.format,
                Some(Linked {
                    pixel_hash: done.pixel_hash,
                    render: (*render).clone(),
                    scan: sref.scan,
                }),
            )
        }
    };
    finish(job.path, format, link, lib)
}

/// Reads the written file back, then records it: a file that does not check out is never
/// recorded as Flexdrum's.
fn finish(
    path: &Path,
    format: Format,
    link: Option<Linked>,
    lib: Option<&Library>,
) -> Result<Exported> {
    let size = verify::check_written(path, format).map_err(Error::Check)?;
    let mut notes = Vec::new();
    if let (Some(l), Some(k)) = (lib, &link)
        && let Err(e) = l.record_export(path, k.scan, &k.pixel_hash, &k.render)
    {
        notes.push(format!("export not recorded in the library: {e}"));
    }
    Ok(Exported { size, link, notes })
}

fn source_of(lib: Option<&Library>, src: Source) -> roundtrip::SourceRef {
    let mut sref = source_ref_of(lib, src.path);
    if src.scan.is_some() {
        sref.scan = src.scan;
    }
    sref
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_does_not_check_out_fails_and_is_not_recorded() {
        let dir =
            std::env::temp_dir().join(format!("flexdrum-export-check-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let lib = Library::open(&dir.join("library.sqlite")).unwrap();
        let path = dir.join("short.tif");
        std::fs::write(&path, b"II*\0").unwrap();
        let link = Linked {
            pixel_hash: "00".into(),
            render: Render::default(),
            scan: None,
        };
        let r = finish(&path, Format::Tiff, Some(link), Some(&lib));
        assert!(matches!(r, Err(Error::Check(_))), "{r:?}");
        assert_eq!(lib.export_record(&path).unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
