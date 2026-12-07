//! `flexctl contact-sheet`: a roll (or any library selection) as a contact sheet, a PDF or JPEG
//! pages (`flexdrum_library`'s `export_contact_sheet`).

use std::path::PathBuf;
use std::sync::Arc;

use clap::{Args, ValueEnum};
use flexdrum_imaging::contact_sheet::{Layout, Paper, SheetFormat, SheetOptions};
use flexdrum_imaging::icc::{InputProfile, OutputSpace};
use flexdrum_library::Filter;

use crate::Result;
use crate::library::{film_name, open, roll_id};

#[derive(Args)]
pub struct ContactSheetArgs {
    /// The sheet: .pdf, or .jpg (one file per page, numbered when there are several).
    #[arg(short, long)]
    output: PathBuf,
    /// The format when the extension does not say.
    #[arg(long, value_enum)]
    format: Option<FormatArg>,
    /// The roll (its label or id). Without it, every scan that matches the other filters.
    #[arg(long)]
    roll: Option<String>,
    /// Only these scans (ids from `flexctl library list`), in this order.
    #[arg(long, value_delimiter = ',', conflicts_with_all = ["roll", "search", "stock", "film", "rating"])]
    scans: Vec<i64>,
    /// Words to search for (roll, stock, camera, caption, file name...).
    #[arg(short, long)]
    search: Option<String>,
    /// Only this film stock.
    #[arg(long)]
    stock: Option<String>,
    /// Only this film: positive, color-negative, bw-negative, bw-positive.
    #[arg(long)]
    film: Option<String>,
    /// Only scans rated at least this many stars.
    #[arg(long)]
    rating: Option<u8>,
    /// Leave out virtual copies.
    #[arg(long)]
    masters: bool,
    #[arg(long, value_enum, default_value = "a4")]
    paper: PaperArg,
    #[arg(long)]
    landscape: bool,
    /// 35mm: 6 x 6 frames of 3:2; 120: 4 x 3 square frames. --columns makes a custom grid.
    #[arg(long, value_enum, default_value = "35mm")]
    layout: LayoutArg,
    /// A custom grid this many frames across (1 to 20).
    #[arg(long)]
    columns: Option<u32>,
    /// Rows of the custom grid (default: as many 3:2 rows as fit).
    #[arg(long, requires = "columns")]
    rows: Option<u32>,
    /// Resolution of the frames and of JPEG pages.
    #[arg(long, default_value_t = 300.0)]
    ppi: f32,
    #[arg(long, value_enum, default_value = "srgb")]
    space: SpaceArg,
    /// JPEG quality (1 to 100), for the frames in a PDF too.
    #[arg(long, default_value_t = 90)]
    quality: u8,
    /// Only frame numbers under the frames, no captions or ratings.
    #[arg(long)]
    no_captions: bool,
    /// The scanner's ICC input profile (default: FlexColor's when installed).
    #[arg(long)]
    input_profile: Option<PathBuf>,
    /// The library database (default: library.sqlite in the app's config folder).
    #[arg(long)]
    library: Option<PathBuf>,
}

#[derive(Clone, Copy, ValueEnum)]
enum FormatArg {
    Pdf,
    Jpeg,
}

#[derive(Clone, Copy, ValueEnum)]
enum PaperArg {
    A4,
    Letter,
    A3,
    /// One page as large as the grid.
    Fit,
}

#[derive(Clone, Copy, ValueEnum)]
enum LayoutArg {
    #[value(name = "35mm")]
    Strip35,
    #[value(name = "120")]
    Medium120,
}

#[derive(Clone, Copy, ValueEnum)]
enum SpaceArg {
    Srgb,
    AdobeRgb,
    Prophoto,
    DisplayP3,
}

pub fn run(a: ContactSheetArgs) -> Result<()> {
    let format = match a.format {
        Some(FormatArg::Pdf) => SheetFormat::Pdf,
        Some(FormatArg::Jpeg) => SheetFormat::Jpeg,
        None => a
            .output
            .extension()
            .and_then(|e| SheetFormat::from_extension(&e.to_string_lossy()))
            .ok_or_else(|| format!("{}: use .pdf or .jpg, or --format", a.output.display()))?,
    };
    let opts = SheetOptions {
        paper: match a.paper {
            PaperArg::A4 => Paper::A4,
            PaperArg::Letter => Paper::Letter,
            PaperArg::A3 => Paper::A3,
            PaperArg::Fit => Paper::Fit,
        },
        landscape: a.landscape,
        layout: match (a.columns, a.layout) {
            (Some(columns), _) => Layout::Custom {
                columns,
                rows: a.rows,
            },
            (None, LayoutArg::Strip35) => Layout::Strip35,
            (None, LayoutArg::Medium120) => Layout::Medium120,
        },
        ppi: a.ppi,
        space: match a.space {
            SpaceArg::Srgb => OutputSpace::Srgb,
            SpaceArg::AdobeRgb => OutputSpace::AdobeRgb,
            SpaceArg::Prophoto => OutputSpace::ProPhoto,
            SpaceArg::DisplayP3 => OutputSpace::DisplayP3,
        },
        quality: a.quality,
        captions: !a.no_captions,
    };
    let lib = open(a.library.as_deref())?;
    let rows = if a.scans.is_empty() {
        let f = Filter {
            text: a.search.unwrap_or_default(),
            roll: a.roll.as_deref().map(|r| roll_id(&lib, r)).transpose()?,
            stock: a.stock,
            film: a.film.as_deref().map(film_name).transpose()?,
            min_rating: a.rating,
            masters_only: a.masters,
            ..Default::default()
        };
        lib.scans(&f)?
    } else {
        a.scans
            .iter()
            .map(|id| {
                lib.scan(*id)?
                    .ok_or_else(|| format!("no scan {id} in the library").into())
            })
            .collect::<Result<Vec<_>>>()?
    };
    if rows.is_empty() {
        return Err("no scans match".into());
    }
    let input = a
        .input_profile
        .as_ref()
        .map(|p| InputProfile::from_file(p).map(Arc::new))
        .transpose()?;
    let tty = std::io::IsTerminal::is_terminal(&std::io::stderr());
    let rep = lib.export_contact_sheet(
        &rows,
        &a.output,
        format,
        &opts,
        input,
        &mut |done, total| {
            if tty {
                eprint!("\rdeveloping {done}/{total}\x1b[K");
            }
        },
    )?;
    if tty {
        eprint!("\r\x1b[K");
    }
    for t in &rep.from_thumbnails {
        eprintln!("note: {t}: file missing or unreadable, drawn from the library thumbnail");
    }
    for (t, why) in &rep.skipped {
        eprintln!("skipped {t}: {why}");
    }
    for f in &rep.files {
        println!("{}", f.display());
    }
    eprintln!(
        "{} frame(s) on {} {} file(s)",
        rep.frames,
        rep.files.len(),
        format.label()
    );
    Ok(())
}
