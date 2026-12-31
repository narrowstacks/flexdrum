//! The one export path: what every export does, whoever asks for it (the app's single, batch
//! and update exports, `flexctl --export` and `flexctl update-export`).
//!
//! An export is written, linked to its source scan when it has one (round-trip editing, see
//! [`crate::SourceLookup`]), read back with [`verify::check_written`] before it replaces
//! anything, and, when linked,
//! recorded in the library so an update can tell Flexdrum's file from one retouched elsewhere.
//! Callers keep only their own concerns: task rows, status text, the batch's trash option.
//!
//! `flexctl`'s plain outputs (`--tiff`, `--linear`, `--log`, `--dng`) come through here too:
//! they are never linked, but they are written beside the target and checked before they
//! replace it, like every other export. A look LUT (`.cube`) does not: it is text with no
//! picture to read back, so there is no [`verify::check_written`] for it.

use std::path::Path;
use std::sync::Arc;

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::develop;
use flexdrum_imaging::dng::{DngOptions, DngReport};
use flexdrum_imaging::document::{ExportOptions, ScanDocument};
use flexdrum_imaging::export::{ExportSpec, Format, Written};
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
    /// The current setting as a full-size TIFF with these options
    /// ([`ScanDocumentExt::export_tiff_with`], `flexctl --tiff`). Never linked.
    Tiff { bits: u16, opts: &'a ExportOptions },
    /// The uncorrected scanner data as a 16-bit TIFF (`flexctl --linear` and `--log`). Never
    /// linked.
    ScanData(ScanData),
    /// A linear DNG with these options (`flexctl --dng`); [`Exported::dng`] holds its report.
    /// Never linked.
    Dng(&'a DngOptions),
}

/// How [`Write::ScanData`] encodes the scanner's samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanData {
    /// Linear ([`ScanDocumentExt::export_linear_tiff`]).
    Linear,
    /// The look LUT's log input ([`ScanDocumentExt::export_log_tiff`]).
    Log,
}

impl Write<'_> {
    /// The file format written, for the read-back check.
    fn format(&self) -> Format {
        match self {
            Write::New { spec, .. } => spec.format,
            Write::Update { render, .. } => render.spec.format,
            Write::Tiff { .. } | Write::ScanData(_) => Format::Tiff,
            Write::Dng(_) => Format::Dng,
        }
    }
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
    /// What a [`Write::Dng`] wrote: content, levels and profile.
    pub dng: Option<DngReport>,
    /// The AI dust detector could not run, so Auto found the dust ([`Exported::notes`] says so
    /// too, in English).
    pub auto_dust: bool,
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
    let format = job.write.format();
    let mut size = None;
    let mut failure = None;
    let mut check = |tmp: &Path| {
        verify::check_written(tmp, format)
            .map(|s| size = Some(s))
            .inspect_err(|e| failure = Some(e.clone()))
    };
    develop::take_auto_stood_in();
    let result = write(job, lib, &mut check);
    let auto_dust = develop::take_auto_stood_in();
    if let Some(e) = failure {
        return Err(Error::Check(e));
    }
    let (written, link, dng) = result?;
    let size = size.expect("the check ran when the write succeeded");
    let mut notes = dng.as_ref().map(|r| r.notes.clone()).unwrap_or_default();
    notes.extend(record(job.path, link.as_ref(), lib));
    if auto_dust {
        notes.push("the AI dust detector could not run, so Auto found the dust".into());
    }
    Ok(Exported {
        size,
        written,
        link,
        dng,
        auto_dust,
        notes,
    })
}

type Wrote = (Written, Option<Linked>, Option<DngReport>);

fn write(job: &ExportJob, lib: Option<&Library>, check: roundtrip::Check) -> Result<Wrote> {
    let doc = job.doc;
    let plain = |w: Written| (w, None, None);
    Ok(match (&job.write, job.source) {
        (Write::Tiff { .. } | Write::ScanData(_) | Write::Dng(_), Some(_)) => {
            return Err(Error::Other(
                "a plain TIFF, scanner data or DNG export is never linked to its scan".into(),
            ));
        }
        (Write::Tiff { bits, opts }, None) => {
            roundtrip::write_then_replace(
                job.path,
                |p| doc.export_tiff_with(p, *bits, opts),
                check,
            )?;
            plain(Written {
                dpi: doc.dpi,
                bits: *bits,
            })
        }
        (Write::ScanData(data), None) => {
            roundtrip::write_then_replace(
                job.path,
                |p| match data {
                    ScanData::Linear => doc.export_linear_tiff(p),
                    ScanData::Log => doc.export_log_tiff(p),
                },
                check,
            )?;
            plain(Written {
                dpi: doc.dpi,
                bits: 16,
            })
        }
        (Write::Dng(opts), None) => {
            let report =
                roundtrip::write_then_replace(job.path, |p| doc.export_dng(p, opts), check)?;
            let written = Written {
                dpi: doc.dpi,
                bits: 16,
            };
            (written, None, Some(report))
        }
        (Write::New { spec, opts }, None) => plain(roundtrip::write_then_replace(
            job.path,
            |p| doc.export(p, spec, opts),
            check,
        )?),
        (Write::New { spec, opts }, Some(src)) => {
            let sref = source_of(lib, src);
            let done = roundtrip::export_with_origin(job.doc, job.path, spec, opts, &sref, check)?;
            let link = Linked {
                pixel_hash: done.pixel_hash,
                render: Render::of(spec, opts),
                scan: sref.scan,
            };
            (done.written, Some(link), None)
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
            (done.written, Some(link), None)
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
