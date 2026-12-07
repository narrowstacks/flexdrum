//! `flexctl export-info` and `flexctl update-export`: round-trip editing from the command line
//! (docs/roadmap/round-trip-editing.md). An export remembers its source scan and setting;
//! these find them again, and rewrite the export in place.

use std::path::{Path, PathBuf};

use clap::{Args, ValueEnum};
use flexdrum_imaging::document::ScanDocument;
use flexdrum_imaging::roundtrip::{self, Origin, SourceRef, read_origin};
use flexdrum_imaging::workflow;
use flexdrum_library::{ExportState, Library, SourceLookup, source_ref_of};

use crate::Result;

#[derive(Args)]
pub struct InfoArgs {
    /// An export Flexdrum wrote (TIFF, JPEG, PNG, WebP or AVIF).
    pub file: PathBuf,
    /// The library database (default: library.sqlite in the app's config folder).
    #[arg(long)]
    pub library: Option<PathBuf>,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum SettingArg {
    /// The scan's current setting in the library (its latest edits).
    Library,
    /// The setting the export was rendered from (re-renders it unchanged).
    Export,
}

#[derive(Args)]
pub struct UpdateArgs {
    /// An export Flexdrum wrote.
    pub file: PathBuf,
    /// The library database (default: library.sqlite in the app's config folder).
    #[arg(long)]
    pub library: Option<PathBuf>,
    /// The source 3F, when the library and the recorded path cannot find it (a moved archive).
    #[arg(long)]
    pub source: Option<PathBuf>,
    /// Which setting to render.
    #[arg(long, value_enum, default_value = "library")]
    pub setting: SettingArg,
    /// Rewrite the file even if its image data differs from what Flexdrum wrote (edited in
    /// another program, or written on another machine).
    #[arg(long)]
    pub force: bool,
}

/// The library at `path` (or the default), only when its file exists: a read-only look must not
/// create one.
fn existing_library(path: Option<&Path>) -> Option<Library> {
    let p = path.map_or_else(flexdrum_library::default_path, Path::to_path_buf);
    p.is_file().then(|| Library::open(&p).ok()).flatten()
}

/// What an export of `source` should record, and the library to record the export in.
pub fn source_ref(source: &Path, library: Option<&Path>) -> (SourceRef, Option<Library>) {
    let lib = existing_library(library);
    (source_ref_of(lib.as_ref(), source), lib)
}

/// Records an export in the library when there is one (so an update can tell it from a retouch).
pub fn record(
    lib: Option<&Library>,
    path: &Path,
    scan: Option<i64>,
    o: &roundtrip::Exported,
    o_render: &roundtrip::Render,
) {
    if let Some(l) = lib
        && let Err(e) = l.record_export(path, scan, &o.pixel_hash, o_render)
    {
        eprintln!("note: export not recorded in the library: {e}");
    }
}

fn describe(o: &Origin) {
    println!("source path   {}", o.source.path.display());
    if let Some(id) = o.source.scan {
        println!("source scan   {id} (in the library that made it)");
    }
    if let Some(h) = &o.source.hash {
        println!("source hash   {h}");
    }
    println!(
        "setting       {}",
        match &o.setting {
            Some(s) => format!(
                "kept in the file ({})",
                s.name.as_deref().unwrap_or("unnamed")
            ),
            None => "not in the file (too large); the library has it".into(),
        }
    );
    let r = &o.render;
    println!(
        "export        {} {}-bit, quality {}, {} px long edge, output {:?}",
        r.spec.format.label(),
        r.spec.bits(),
        r.spec.quality(),
        r.spec
            .long_edge
            .map_or("full".to_string(), |e| e.to_string()),
        r.rgb
    );
    if let Some((w, h)) = o.size {
        println!("size          {w} x {h} px");
    }
    println!("exported      {}", o.exported);
}

fn lookup_text(l: &SourceLookup) -> String {
    match l {
        SourceLookup::Found(r) if r.missing || !r.path.is_file() => {
            format!("in the library as {} but the file is offline", r.title())
        }
        SourceLookup::Found(r) => format!("{} ({})", r.title(), r.path.display()),
        SourceLookup::Unregistered(p) => format!("{} (not in the library yet)", p.display()),
        SourceLookup::Missing => "not found (offline drive or moved file)".into(),
    }
}

pub fn info(a: InfoArgs) -> Result<()> {
    let Some(o) = read_origin(&a.file) else {
        return Err(format!(
            "{} is not a Flexdrum export (no source recorded)",
            a.file.display()
        )
        .into());
    };
    println!("{}", a.file.display());
    describe(&o);
    if let Some(lib) = existing_library(a.library.as_deref()) {
        println!(
            "found source  {}",
            lookup_text(&lib.find_source(&o.source)?)
        );
        println!(
            "export state  {}",
            match lib.export_state(&a.file)? {
                ExportState::Unchanged => "as Flexdrum wrote it (metadata edits do not count)",
                ExportState::EditedOutside => "image data edited in another program",
                ExportState::Unknown => "no record of Flexdrum writing it on this machine",
                ExportState::Missing => "missing",
            }
        );
    } else {
        println!("no library found; source lookup and export state skipped");
    }
    Ok(())
}

pub fn update(a: UpdateArgs) -> Result<()> {
    let Some(o) = read_origin(&a.file) else {
        return Err(format!(
            "{} is not a Flexdrum export (no source recorded)",
            a.file.display()
        )
        .into());
    };
    let lib = existing_library(a.library.as_deref());
    let found = match &lib {
        Some(l) => l.find_source(&o.source)?,
        None if o.source.path.is_file() => SourceLookup::Unregistered(o.source.path.clone()),
        None => SourceLookup::Missing,
    };
    let (source_path, scan) = match (&a.source, &found) {
        (Some(p), _) => (p.clone(), None),
        (None, SourceLookup::Found(r)) if !r.missing && r.path.is_file() => {
            (r.path.clone(), Some(r.id))
        }
        (None, SourceLookup::Unregistered(p)) => (p.clone(), None),
        (None, other) => {
            return Err(format!(
                "the source scan is not available: {} (recorded path {}). Connect the drive, \
                 run `flexctl library relink`, or name the file with --source",
                lookup_text(other),
                o.source.path.display()
            )
            .into());
        }
    };
    if !a.force
        && let Some(l) = &lib
    {
        match l.export_state(&a.file)? {
            ExportState::Unchanged => {}
            ExportState::EditedOutside => {
                return Err(format!(
                    "{} was edited in another program since Flexdrum wrote it; updating would \
                     replace those changes. Use --force to replace them",
                    a.file.display()
                )
                .into());
            }
            ExportState::Unknown => {
                return Err(format!(
                    "this library has no record of writing {}, so edits made elsewhere cannot \
                     be ruled out. Use --force to update it anyway",
                    a.file.display()
                )
                .into());
            }
            ExportState::Missing => return Err(format!("{} is missing", a.file.display()).into()),
        }
    } else if !a.force {
        return Err(
            "no library to check the export against; use --force to update it anyway".into(),
        );
    }

    let mut doc: ScanDocument = workflow::open_scan_file(&source_path)?;
    let chosen = match a.setting {
        SettingArg::Library => scan
            .and_then(|id| {
                lib.as_ref()
                    .and_then(|l| l.current_setting(id).ok().flatten())
            })
            .or_else(|| o.setting.clone()),
        SettingArg::Export => o.setting.clone(),
    };
    if let Some(s) = chosen {
        match doc.settings.current_mut() {
            Some(cur) => *cur = s,
            None => doc.settings.settings.push(s),
        }
    } else {
        eprintln!("note: no setting found for the source; using the one in the 3F file");
    }
    let (source, lib2) = source_ref(&source_path, a.library.as_deref());
    let done = roundtrip::update_export(&doc, &a.file, &source, &o.render, None)?;
    record(lib2.as_ref(), &a.file, source.scan, &done, &o.render);
    eprintln!(
        "updated {} ({} x {} px) from {}",
        a.file.display(),
        done.size.0,
        done.size.1,
        source_path.display()
    );
    Ok(())
}
