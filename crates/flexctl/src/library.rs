//! `flexctl library`: import folders of scans into the library, list and search it, find moved
//! files again, and show a scan's edit history (`flexdrum_library`). Uses the app's library
//! (`library.sqlite` in the config folder, `$FLEXDRUM_CONFIG_DIR` when set) unless `--library`
//! names another.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use flexdrum_library::{Filter, Library};

use crate::Result;

#[derive(Args)]
pub struct LibraryArgs {
    #[command(subcommand)]
    cmd: LibraryCmd,
    /// The library database (default: library.sqlite in the app's config folder).
    #[arg(long, global = true)]
    library: Option<PathBuf>,
}

#[derive(Subcommand)]
enum LibraryCmd {
    /// Add 3F and TIFF scans, and folders of them (all depths). Known files are skipped when
    /// unchanged; moved ones are recognized by their content and relinked.
    Import {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
    /// List scans, newest roll first, optionally filtered.
    List {
        /// Words to search for (roll, stock, camera, caption, file name...).
        #[arg(short, long)]
        search: Option<String>,
        /// Only this roll (its label or id).
        #[arg(long)]
        roll: Option<String>,
        /// Only this film stock.
        #[arg(long)]
        stock: Option<String>,
        /// Only this film: positive, color-negative, bw-negative, bw-positive.
        #[arg(long)]
        film: Option<String>,
        /// Only scans rated at least this many stars.
        #[arg(long)]
        rating: Option<u8>,
        /// Shot (or scanned) on or after this date, YYYY-MM-DD.
        #[arg(long)]
        from: Option<String>,
        /// Shot (or scanned) on or before this date, YYYY-MM-DD.
        #[arg(long)]
        to: Option<String>,
        /// Only scans whose file is missing (checks every file first).
        #[arg(long)]
        missing: bool,
        /// Print rolls instead of scans.
        #[arg(long, conflicts_with_all = ["search", "roll", "stock", "film", "rating", "missing"])]
        rolls: bool,
    },
    /// Find missing files: near where they were, and under the given folders.
    Relink { folders: Vec<PathBuf> },
    /// Show a scan's edit history and snapshots (by id, from `list`).
    History { scan: i64 },
}

fn film_name(s: &str) -> Result<String> {
    Ok(match s.to_ascii_lowercase().as_str() {
        "positive" | "pos" => "Positive",
        "color-negative" | "colornegative" | "neg" => "ColorNegative",
        "bw-negative" | "bwnegative" | "bw" => "BwNegative",
        "bw-positive" | "bwpositive" => "BwPositive",
        other => return Err(format!("unknown film {other:?}").into()),
    }
    .into())
}

fn open(path: Option<&Path>) -> Result<Library> {
    let p = path.map_or_else(flexdrum_library::default_path, Path::to_path_buf);
    let lib = Library::open(&p)?;
    eprintln!("library {}", p.display());
    Ok(lib)
}

pub fn run(args: LibraryArgs) -> Result<()> {
    let lib = open(args.library.as_deref())?;
    match args.cmd {
        LibraryCmd::Import { paths } => {
            let tty = std::io::stderr().is_terminal();
            let rep = lib.import_paths(&paths, &mut |done, total, file| {
                if tty && !file.as_os_str().is_empty() {
                    eprint!("\r{done}/{total} {}\x1b[K", file.display());
                }
            })?;
            if tty {
                eprint!("\r\x1b[K");
            }
            for (f, why) in &rep.skipped {
                eprintln!("skipped {}: {why}", f.display());
            }
            println!(
                "{} added, {} updated, {} unchanged, {} relinked, {} skipped",
                rep.added,
                rep.updated,
                rep.unchanged,
                rep.relinked,
                rep.skipped.len()
            );
        }
        LibraryCmd::List {
            search,
            roll,
            stock,
            film,
            rating,
            from,
            to,
            missing,
            rolls,
        } => {
            if rolls {
                for (id, label, n) in lib.roll_counts()? {
                    println!("{id}\t{label}\t{n} scans");
                }
                return Ok(());
            }
            if missing {
                lib.verify()?;
            }
            let roll = match roll {
                Some(r) => Some(
                    lib.rolls()?
                        .into_iter()
                        .find(|s| s.roll.id == r || s.roll.label == r)
                        .map(|s| s.roll.id)
                        .ok_or_else(|| format!("no roll {r:?} in the library"))?,
                ),
                None => None,
            };
            let f = Filter {
                text: search.unwrap_or_default(),
                roll,
                stock,
                film: film.as_deref().map(film_name).transpose()?,
                from,
                to,
                min_rating: rating,
                missing_only: missing,
                ..Default::default()
            };
            let rows = lib.scans(&f)?;
            for r in &rows {
                println!(
                    "{}\t{}\t{}\t{}\t{}\t{}{}",
                    r.id,
                    r.title(),
                    r.stock.clone().unwrap_or_default(),
                    r.film,
                    "*".repeat(usize::from(r.rating.unwrap_or(0))),
                    r.path.display(),
                    if r.missing { "\tMISSING" } else { "" }
                );
            }
            let (rolls, scans, missing) = lib.counts()?;
            eprintln!(
                "{} of {scans} scans ({rolls} rolls, {missing} missing)",
                rows.len()
            );
        }
        LibraryCmd::Relink { folders } => {
            let mut rep = lib.relink_nearby()?;
            if !folders.is_empty() {
                let more = lib.relink(&folders)?;
                rep.relinked.extend(more.relinked);
                rep.still_missing = more.still_missing;
            }
            for (old, new) in &rep.relinked {
                println!("{} -> {}", old.display(), new.display());
            }
            println!(
                "{} relinked, {} still missing",
                rep.relinked.len(),
                rep.still_missing
            );
        }
        LibraryCmd::History { scan } => {
            let row = lib
                .scan(scan)?
                .ok_or_else(|| format!("no scan {scan} in the library"))?;
            println!("{} ({})", row.title(), row.path.display());
            let h = lib.history(scan)?;
            for (i, s) in h.steps.iter().enumerate() {
                let mark = if i == h.current { ">" } else { " " };
                println!("{mark} {:>3}  {}", s.seq, s.label);
            }
            for s in lib.snapshots(scan)? {
                println!("  snapshot  {}", s.name);
            }
        }
    }
    Ok(())
}
