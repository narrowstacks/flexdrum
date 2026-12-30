//! `flexctl library`: import folders of scans into the library, list and search it, find moved
//! files again, and show a scan's edit history (`flexdrum_library`). Uses the app's library
//! (`library.sqlite` in the config folder, `$FLEXDRUM_CONFIG_DIR` when set) unless `--library`
//! names another.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use flexdrum_library::cache::DEFAULT_CAP_BYTES;
use flexdrum_library::{BackupReport, Cache, ConfigDir, Filter, FixityOptions, Library, Restored};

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
        /// Only scans whose file the last check found missing, damaged or changed.
        #[arg(long)]
        problems: bool,
        /// Print rolls instead of scans.
        #[arg(long, conflicts_with_all = ["search", "roll", "stock", "film", "rating", "missing", "problems"])]
        rolls: bool,
        /// Print one JSON object instead of text: `scans`, or `rolls` with --rolls.
        #[arg(long)]
        json: bool,
    },
    /// Find missing files: near where they were, and under the given folders.
    Relink {
        /// Extra folders to search for moved files.
        folders: Vec<PathBuf>,
    },
    /// Show a scan's edit history and snapshots (by id, from `list`).
    History {
        /// Scan id, from `library list`.
        scan: i64,
    },
    /// Re-hash files and report any that changed without Flexdrum writing them (bit rot, a
    /// bad copy, a sync tool). Reads only. Exits 3 when something is wrong, for cron.
    Verify {
        /// Check every file now, not only those not verified for the interval.
        #[arg(long)]
        all: bool,
        /// Verify files not checked for this many days (default: the library's setting, 90).
        #[arg(long, conflicts_with = "all")]
        days: Option<u32>,
        /// Stop after about this many GB, so a large archive is spread over several runs.
        #[arg(long)]
        budget_gb: Option<f64>,
        /// Also look for copies in the backup folders first.
        #[arg(long)]
        backups: bool,
        /// Print one JSON object instead of text (the exit code is the same).
        #[arg(long)]
        json: bool,
    },
    /// Accept a scan's file as it is now after a reported change (records its current hash).
    Accept {
        /// Scan id, from `library list`.
        scan: i64,
    },
    /// Replace a scan's file, reported as damaged or changed, with a verified copy from a backup
    /// folder. The old file stays beside it, with `.before-restore` after its name. Close the
    /// scan in the app first.
    Restore {
        /// Scan id, from `library list`.
        scan: i64,
    },
    /// Backup folders: add or remove some, then find the copies in them and show how many
    /// scans have none, one or more verified copies.
    Backups {
        /// A folder holding copies of the scans.
        #[arg(long)]
        add: Vec<PathBuf>,
        /// Stop using this backup folder.
        #[arg(long)]
        remove: Vec<PathBuf>,
        /// Only show the folders and counts; do not hash anything.
        #[arg(long)]
        no_scan: bool,
    },
}

fn progress_line(tty: bool, done: usize, total: usize, file: &Path) {
    if tty && !file.as_os_str().is_empty() {
        eprint!("\r{done}/{total} {}\x1b[K", file.display());
    }
}

/// Clears the progress line and names the backup folders that the search could not read.
fn backups_not_searched(rep: &BackupReport, tty: bool) {
    if tty {
        eprint!("\r\x1b[K");
    }
    for d in &rep.unavailable {
        eprintln!("not available: {}", d.display());
    }
}

fn backup_summary(lib: &Library) -> Result<()> {
    let s = lib.fixity_summary()?;
    println!(
        "{} files: {} without a backup copy, {} with one, {} with more",
        s.files, s.no_backup, s.one_backup, s.many_backups
    );
    Ok(())
}

pub(crate) fn film_name(s: &str) -> Result<String> {
    Ok(match s.to_ascii_lowercase().as_str() {
        "positive" | "pos" => "Positive",
        "color-negative" | "colornegative" | "neg" => "ColorNegative",
        "bw-negative" | "bwnegative" | "bw" => "BwNegative",
        "bw-positive" | "bwpositive" => "BwPositive",
        other => return Err(format!("unknown film {other:?}").into()),
    }
    .into())
}

pub(crate) fn open(path: Option<&Path>) -> Result<Library> {
    let p = path.map_or_else(flexdrum_library::default_path, Path::to_path_buf);
    let lib = Library::open(&p)?;
    eprintln!("library {}", p.display());
    Ok(lib)
}

/// The id of a roll given by its id or label.
pub(crate) fn roll_id(lib: &Library, r: &str) -> Result<String> {
    Ok(lib
        .rolls()?
        .into_iter()
        .find(|s| s.roll.id == r || s.roll.label == r)
        .map(|s| s.roll.id)
        .ok_or_else(|| format!("no roll {r:?} in the library"))?)
}

pub fn run(args: LibraryArgs) -> Result<()> {
    let lib = open(args.library.as_deref())?;
    let now = chrono::Local::now().timestamp();
    match args.cmd {
        LibraryCmd::Import { paths } => {
            let tty = std::io::stderr().is_terminal();
            let rep = lib.import_paths(&paths, now, &mut |done, total, file| {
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
            problems,
            rolls,
            json,
        } => {
            if rolls {
                let counts = lib.roll_counts()?;
                if json {
                    let rolls: Vec<_> = counts
                        .iter()
                        .map(|(id, label, n)| {
                            serde_json::json!({ "id": id, "label": label, "scans": n })
                        })
                        .collect();
                    return crate::print_json(&serde_json::json!({ "rolls": rolls }));
                }
                for (id, label, n) in counts {
                    println!("{id}\t{label}\t{n} scans");
                }
                return Ok(());
            }
            if missing {
                lib.verify()?;
            }
            let roll = roll.as_deref().map(|r| roll_id(&lib, r)).transpose()?;
            let f = Filter {
                text: search.unwrap_or_default(),
                roll,
                stock,
                film: film.as_deref().map(film_name).transpose()?,
                from,
                to,
                min_rating: rating,
                missing_only: missing,
                problems_only: problems,
                ..Default::default()
            };
            let rows = lib.scans(&f)?;
            if json {
                let scans: Vec<_> = rows
                    .iter()
                    .map(|r| {
                        serde_json::json!({
                            "id": r.id,
                            "title": r.title(),
                            "roll_id": r.roll_id,
                            "roll": r.roll_label,
                            "frame": r.frame_no,
                            "stock": r.stock,
                            "film": r.film,
                            "engine": r.engine,
                            "rating": r.rating.unwrap_or(0),
                            "width": r.width,
                            "height": r.height,
                            "dpi": r.dpi,
                            "path": r.path.display().to_string(),
                            "missing": r.missing,
                        })
                    })
                    .collect();
                return crate::print_json(&serde_json::json!({ "scans": scans }));
            }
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
            let mut rep = lib.relink_nearby(now)?;
            if !folders.is_empty() {
                let more = lib.relink(&folders, now)?;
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
        LibraryCmd::Verify {
            all,
            days,
            budget_gb,
            backups,
            json,
        } => {
            let tty = std::io::stderr().is_terminal();
            let never = std::sync::atomic::AtomicBool::new(false);
            if backups {
                let rep = lib.scan_backups(&never, &mut |d, t, f| progress_line(tty, d, t, f))?;
                backups_not_searched(&rep, tty);
            }
            let opts = FixityOptions {
                due_days: if all {
                    None
                } else {
                    Some(days.unwrap_or_else(|| lib.fixity_interval_days()))
                },
                max_bytes: budget_gb.map(|g| (g * 1e9) as u64),
            };
            let rep =
                lib.verify_fixity(&opts, &never, &mut |d, t, f| progress_line(tty, d, t, f))?;
            if tty {
                eprint!("\r\x1b[K");
            }
            let problems = lib.fixity_problems()?;
            for f in &rep.skipped_cloud {
                eprintln!("skipped, online-only: {}", f.display());
            }
            if json {
                let s = lib.fixity_summary()?;
                crate::print_json(&serde_json::json!({
                    "checked": rep.checked,
                    "bytes": rep.bytes,
                    "ok": rep.ok,
                    "new_problems": rep.problems.len(),
                    "remaining": rep.remaining,
                    "skipped_cloud": rep.skipped_cloud.iter().map(|f| f.display().to_string()).collect::<Vec<_>>(),
                    "skipped_offline": rep.skipped_offline,
                    "skipped_busy": rep.skipped_busy,
                    "problems": problems.iter().map(|p| serde_json::json!({
                        "scan_id": p.scan_id,
                        "status": p.status.label(),
                        "path": p.path.display().to_string(),
                        "backup_copies": p.backup_copies,
                    })).collect::<Vec<_>>(),
                    "backups": {
                        "files": s.files,
                        "no_backup": s.no_backup,
                        "one_backup": s.one_backup,
                        "many_backups": s.many_backups,
                    },
                }))?;
            } else {
                for p in &problems {
                    let copies = match p.backup_copies {
                        0 => "no backup copy".to_string(),
                        n => format!("{n} backup cop{}", if n == 1 { "y" } else { "ies" }),
                    };
                    println!(
                        "{}\t{}\t{}\t{copies}",
                        p.scan_id.map_or("-".to_string(), |i| i.to_string()),
                        p.status.label(),
                        p.path.display()
                    );
                }
                println!(
                    "{} checked ({:.1} GB), {} fine, {} with problems, {} left for later, {} skipped",
                    rep.checked,
                    rep.bytes as f64 / 1e9,
                    rep.ok,
                    rep.problems.len(),
                    rep.remaining,
                    rep.skipped_cloud.len() + rep.skipped_offline + rep.skipped_busy
                );
                backup_summary(&lib)?;
            }
            if !problems.is_empty() {
                std::process::exit(i32::from(crate::EXIT_FINDING));
            }
        }
        LibraryCmd::Accept { scan } => {
            let row = lib
                .scan(scan)?
                .ok_or_else(|| format!("no scan {scan} in the library"))?;
            lib.accept_current(row.file_id)?;
            println!("{} accepted as it is now", row.path.display());
        }
        LibraryCmd::Restore { scan } => {
            let row = lib
                .scan(scan)?
                .ok_or_else(|| format!("no scan {scan} in the library"))?;
            let cache = Cache::new(ConfigDir::resolve().cache(), DEFAULT_CAP_BYTES);
            let never = std::sync::atomic::AtomicBool::new(false);
            let path = row.path.display();
            match lib.restore_from_backup(row.file_id, &cache, &never)? {
                Restored::Replaced { from, kept } => {
                    println!("{path} restored from {}", from.display());
                    println!("the old file is now {}", kept.display());
                }
                Restored::AlreadyGood => println!("{path} is correct again, nothing written"),
                Restored::Cancelled => {}
            }
        }
        LibraryCmd::Backups {
            add,
            remove,
            no_scan,
        } => {
            for d in &add {
                if !d.is_dir() {
                    return Err(format!("{} is not a folder", d.display()).into());
                }
                lib.add_backup_folder(d)?;
            }
            for d in &remove {
                lib.remove_backup_folder(d)?;
            }
            for d in lib.backup_folders() {
                println!("{}", d.display());
            }
            if !no_scan {
                let tty = std::io::stderr().is_terminal();
                let never = std::sync::atomic::AtomicBool::new(false);
                let rep = lib.scan_backups(&never, &mut |d, t, f| progress_line(tty, d, t, f))?;
                backups_not_searched(&rep, tty);
                println!("{} copies hashed, {} already known", rep.hashed, rep.cached);
            }
            backup_summary(&lib)?;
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
