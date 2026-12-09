//! The one export path: what every export does, whoever asks for it (the app's single, batch
//! and update exports, `flexctl --export` and `flexctl update-export`).
//!
//! An export is written, linked to its source scan when it has one (round-trip editing, see
//! [`crate::SourceLookup`]), read back with [`verify::check_written`] before it replaces
//! anything, and, when linked,
//! recorded in the library so an update can tell Flexdrum's file from one retouched elsewhere.
//! Callers keep only their own concerns: task rows, status text, the batch's trash option.

use std::path::Path;
use std::sync::Arc;

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::document::{ExportOptions, ScanDocument};
use flexdrum_imaging::export::{ExportSpec, Written};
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
#[derive(Clone, Debug, PartialEq)]
pub struct Exported {
    /// Pixel size, as read back from the file.
    pub size: (u32, u32),
    /// The resolution and depth the export path wrote.
    pub written: Written,
    pub link: Option<Linked>,
    /// Things that went wrong without failing the export (the library record).
    pub notes: Vec<String>,
}

/// Writes `job`, links, verifies and records it. `lib` is where a linked export is recorded
/// and its source looked up; `None` links by the source file's own hash and records nothing.
///
/// The file is written beside `job.path`, read back with [`verify::check_written`], and only
/// then put in place, so a bad write never replaces a good file (an update, or a new export
/// that overwrites).
pub fn run(job: &ExportJob, lib: Option<&Library>) -> Result<Exported> {
    let format = match &job.write {
        Write::New { spec, .. } => spec.format,
        Write::Update { render, .. } => render.spec.format,
    };
    let mut size = None;
    let mut failure = None;
    let mut check = |tmp: &Path| {
        verify::check_written(tmp, format)
            .map(|s| size = Some(s))
            .inspect_err(|e| failure = Some(e.clone()))
    };
    let result = write(job, lib, &mut check);
    if let Some(e) = failure {
        return Err(Error::Check(e));
    }
    let (written, link) = result?;
    let size = size.expect("the check ran when the write succeeded");
    let notes = record(job.path, link.as_ref(), lib);
    Ok(Exported {
        size,
        written,
        link,
        notes,
    })
}

fn write(
    job: &ExportJob,
    lib: Option<&Library>,
    check: roundtrip::Check,
) -> Result<(Written, Option<Linked>)> {
    Ok(match (&job.write, job.source) {
        (Write::New { spec, opts }, None) => {
            let written =
                roundtrip::write_then_replace(job.path, |p| job.doc.export(p, spec, opts), check)?;
            (written, None)
        }
        (Write::New { spec, opts }, Some(src)) => {
            let sref = source_of(lib, src);
            let done = roundtrip::export_with_origin(job.doc, job.path, spec, opts, &sref, check)?;
            let link = Linked {
                pixel_hash: done.pixel_hash,
                render: Render::of(spec, opts),
                scan: sref.scan,
            };
            (done.written, Some(link))
        }
        (Write::Update { .. }, None) => {
            return Err(Error::Other(
                "this document has no scan file to render from".into(),
            ));
        }
        (Write::Update { render, input }, Some(src)) => {
            let sref = source_of(lib, src);
            let done =
                roundtrip::update_export(job.doc, job.path, &sref, render, input.clone(), check)?;
            let link = Linked {
                pixel_hash: done.pixel_hash,
                render: (*render).clone(),
                scan: sref.scan,
            };
            (done.written, Some(link))
        }
    })
}

/// Records the verified file: one that does not check out never gets here, so is never
/// recorded as Flexdrum's. Returns the notes for what went wrong.
fn record(path: &Path, link: Option<&Linked>, lib: Option<&Library>) -> Vec<String> {
    let mut notes = Vec::new();
    if let (Some(l), Some(k)) = (lib, link)
        && let Err(e) = l.record_export(path, k.scan, &k.pixel_hash, &k.render)
    {
        notes.push(format!("export not recorded in the library: {e}"));
    }
    notes
}

fn source_of(lib: Option<&Library>, src: Source) -> roundtrip::SourceRef {
    let mut sref = source_ref_of(lib, src.path);
    if src.scan.is_some() {
        sref.scan = src.scan;
    }
    sref
}
