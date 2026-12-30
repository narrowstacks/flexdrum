//! `flexctl export-info` and `flexctl update-export`: round-trip editing from the command line
//! (docs/roadmap/round-trip-editing.md). An export remembers its source scan and setting;
//! these find them again, and rewrite the export in place.

use std::path::{Path, PathBuf};

use clap::{Args, ValueEnum};
use flexdrum_imaging::document::ScanDocument;
use flexdrum_imaging::roundtrip::{Origin, read_origin};
use flexdrum_library::export::{self, ExportJob, Exported, Source, Write};
use flexdrum_library::{ExportState, Library, SourceLookup, find_source, same_scan};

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
    /// Use the file at --source, or at the recorded path, even if it is not the scan the export was
    /// made from.
    #[arg(long)]
    pub any_source: bool,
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
pub fn existing_library(path: Option<&Path>) -> Option<Library> {
    let p = path.map_or_else(flexdrum_library::default_path, Path::to_path_buf);
    p.is_file().then(|| Library::open(&p).ok()).flatten()
}

/// Reports an export the one export path wrote, after its notes.
pub fn wrote(path: &Path, done: &Exported) {
    for n in &done.notes {
        eprintln!("note: {n}");
    }
    eprintln!("wrote {}", path.display());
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
        "export        {} {}-bit, quality {}, {} px long edge, output {}",
        r.spec.format.label(),
        r.spec.bits(),
        r.spec.quality(),
        r.spec
            .long_edge
            .map_or("full".to_string(), |e| e.to_string()),
        crate::choices::output_space_name(r.rgb)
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
        SourceLookup::Different(p) => {
            format!("not found ({} is a different scan now)", p.display())
        }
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
            lookup_text(&find_source(Some(&lib), &o.source)?)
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
    let found = find_source(lib.as_ref(), &o.source)?;
    let (source_path, scan) = match (&a.source, &found) {
        (Some(p), _) => (p.clone(), None),
        (None, SourceLookup::Found(r)) if !r.missing && r.path.is_file() => {
            (r.path.clone(), Some(r.id))
        }
        (None, SourceLookup::Unregistered(p)) => (p.clone(), None),
        (None, SourceLookup::Different(p)) if a.any_source => (p.clone(), None),
        (None, SourceLookup::Different(p)) => {
            return Err(format!(
                "{} is not the scan {} was made from: another scan was saved over it. Name the \
                 scan with --source, or add --any-source to render the export from this one",
                p.display(),
                a.file.display()
            )
            .into());
        }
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

    // The file that the lookup found by itself needs no question.
    let same = |p: &Path, q: &Path| {
        p.canonicalize()
            .ok()
            .is_some_and(|c| q.canonicalize().ok() == Some(c))
    };
    let resolved = match &found {
        SourceLookup::Found(r) => Some(r.path.as_path()),
        SourceLookup::Unregistered(p) => Some(p.as_path()),
        SourceLookup::Different(_) | SourceLookup::Missing => None,
    };
    if !a.any_source
        && let Some(p) = &a.source
        && !resolved.is_some_and(|r| same(p, r))
        && let known = same_scan(lib.as_ref(), &o.source, p)
            .map_err(|e| format!("cannot read {}: {e}", p.display()))?
        && known != Some(true)
    {
        let why = match known {
            Some(_) => "it is a different scan",
            None => {
                "a different scan, or the same scan with settings saved since or in the other flavor"
            }
        };
        return Err(format!(
            "{} is not the file {} was made from: {why}. Use --any-source to render the export \
             from it anyway",
            p.display(),
            a.file.display()
        )
        .into());
    }

    let mut doc: ScanDocument = crate::open_scan(&source_path)?;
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
    let job = ExportJob {
        doc: &doc,
        path: &a.file,
        write: Write::Update {
            render: &o.render,
            input: None,
        },
        source: Some(Source {
            path: &source_path,
            scan: None,
        }),
    };
    let done = export::run(&job, lib.as_ref())?;
    for n in &done.notes {
        eprintln!("note: {n}");
    }
    eprintln!(
        "updated {} ({} x {} px) from {}",
        a.file.display(),
        done.size.0,
        done.size.1,
        source_path.display()
    );
    Ok(())
}
