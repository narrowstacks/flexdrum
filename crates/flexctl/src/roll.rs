//! `flexctl roll`: show and set a scan's roll and frame metadata, move it to and from roll sheets
//! (CSV or JSON), and look up film stocks (`flexdrum_imaging::catalog`, `stocks`).

use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use flexdrum_imaging::catalog::{
    Catalog, FrameMeta, Place, Resolved, Roll, RollSheet, When, parse_shutter,
};
use flexdrum_imaging::document::{Flavor, ScanDocument};
use flexdrum_imaging::stocks::{self, StockDb};

use flexdrum_library::ConfigDir;

use crate::Result;
use flexdrum_imaging::ScanDocumentExt;

#[derive(Args)]
pub struct RollArgs {
    #[command(subcommand)]
    cmd: RollCmd,
    /// A stocks.toml with your own stocks (default: stocks.toml in the config folder).
    #[arg(long, global = true)]
    stocks: Option<PathBuf>,
}

#[derive(Subcommand)]
enum RollCmd {
    /// Print the roll and frame stored in scans, and what exports will write.
    Show {
        /// Scan files (3F or TIFF).
        files: Vec<PathBuf>,
    },
    /// Set roll and frame fields on a scan. Flexdrum files are rewritten in place; a FlexColor
    /// file needs --output (it is never overwritten in Flexdrum's format).
    Set {
        /// The scan to change.
        file: PathBuf,
        #[command(flatten)]
        fields: Box<Fields>,
        /// Write the result here instead of in place.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Start a new roll (fresh id) instead of editing the scan's own.
        #[arg(long)]
        new_roll: bool,
        /// Remove the roll and frame from the scan.
        #[arg(long, conflicts_with = "new_roll")]
        clear: bool,
    },
    /// Write a roll sheet (.csv or .json) of the scans' roll and frames.
    Sheet {
        /// Scans of one roll; frames are listed in this order.
        files: Vec<PathBuf>,
        /// Sheet to write; the extension picks CSV or JSON.
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Give scans the roll of a sheet (.csv or .json) and its frame rows: a scan whose frame
    /// number is in the sheet takes that row. Others keep their own frame data (with --by-order,
    /// they take the sheet's unused rows in order instead).
    Apply {
        /// The roll sheet (.csv or .json) from `roll sheet`.
        sheet: PathBuf,
        /// Scans to give the sheet's roll to.
        files: Vec<PathBuf>,
        /// Folder for the results (needed for FlexColor files); default: in place.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Scans without a frame number in the sheet take its unused rows in file order.
        #[arg(long)]
        by_order: bool,
    },
    /// List film stocks, optionally those matching a name.
    Stocks {
        /// Part of a stock name, abbreviation or alias.
        query: Option<String>,
    },
    /// Exposure report of a roll's negatives: shadow, mid and highlight density over the film
    /// base per frame, and a plain verdict (underexposed, overexposed, possibly pushed, metering
    /// that varied, fog). Give the roll's scan files, or --library-roll for a library roll.
    Report {
        /// Scans of one roll (ordered by their frame numbers).
        #[arg(
            required_unless_present = "library_roll",
            conflicts_with = "library_roll"
        )]
        files: Vec<PathBuf>,
        /// A roll in the library, by label or id.
        #[arg(long)]
        library_roll: Option<String>,
        /// The library database (default: the app's).
        #[arg(long, requires = "library_roll")]
        library: Option<PathBuf>,
        /// Print JSON instead of text.
        #[arg(long)]
        json: bool,
        /// Also write the frame table as CSV here.
        #[arg(long)]
        csv: Option<PathBuf>,
    },
}

/// Fields `roll set` can change. Empty text clears a field.
#[derive(Args, Default)]
struct Fields {
    /// Roll number or name, e.g. 2026-041.
    #[arg(long)]
    label: Option<String>,
    /// The roll's id. Give the same id to every scan of a roll so they share one roll (a scan
    /// with no roll otherwise gets a fresh id). Any text without spaces; need not match the label.
    #[arg(long)]
    roll_id: Option<String>,
    /// Camera body.
    #[arg(long)]
    camera: Option<String>,
    /// Roll lens (frames can override it with --frame-lens).
    #[arg(long)]
    lens: Option<String>,
    /// Film format: 135, 120, 4x5.
    #[arg(long)]
    format: Option<String>,
    /// Film stock (name, abbreviation or alias, see `flexctl roll stocks`).
    #[arg(long)]
    stock: Option<String>,
    /// Box speed.
    #[arg(long)]
    iso: Option<u32>,
    /// Exposure index the roll was shot at.
    #[arg(long)]
    ei: Option<u32>,
    /// Process, e.g. C-41, E-6, BW.
    #[arg(long)]
    process: Option<String>,
    /// Developer name.
    #[arg(long)]
    developer: Option<String>,
    /// Developer dilution, e.g. 1+1.
    #[arg(long)]
    dilution: Option<String>,
    /// Development time, e.g. 8:30.
    #[arg(long)]
    dev_time: Option<String>,
    /// Development temperature in degrees C.
    #[arg(long)]
    dev_temp: Option<f32>,
    /// Stops pushed (+) or pulled (-).
    #[arg(long, allow_hyphen_values = true)]
    push_pull: Option<f32>,
    /// Lab that developed the roll.
    #[arg(long)]
    lab: Option<String>,
    /// First day shot, YYYY-MM-DD.
    #[arg(long)]
    shot_from: Option<String>,
    /// Last day shot, YYYY-MM-DD.
    #[arg(long)]
    shot_to: Option<String>,
    /// Day developed, YYYY-MM-DD.
    #[arg(long)]
    developed: Option<String>,
    /// Place name of the roll.
    #[arg(long)]
    location: Option<String>,
    /// Latitude of the roll's place, decimal degrees (written to exports only with --gps).
    #[arg(long, allow_hyphen_values = true)]
    lat: Option<f64>,
    /// Longitude of the roll's place, decimal degrees.
    #[arg(long, allow_hyphen_values = true)]
    lon: Option<f64>,
    /// Photographer.
    #[arg(long)]
    photographer: Option<String>,
    /// Copyright notice.
    #[arg(long)]
    copyright: Option<String>,
    /// Roll keywords, comma separated.
    #[arg(long)]
    keywords: Option<String>,
    /// Roll notes.
    #[arg(long)]
    notes: Option<String>,
    /// Frame (edge) number.
    #[arg(long)]
    frame: Option<String>,
    /// When the frame was shot, YYYY-MM-DD[ HH:MM[:SS]].
    #[arg(long)]
    date: Option<String>,
    /// Frame lens, when not the roll's.
    #[arg(long)]
    frame_lens: Option<String>,
    /// Frame aperture as an f-number, e.g. 2.8.
    #[arg(long)]
    aperture: Option<f32>,
    /// Shutter speed: 1/125, 2.
    #[arg(long)]
    shutter: Option<String>,
    /// Frame caption.
    #[arg(long)]
    caption: Option<String>,
    /// Frame keywords, comma separated (added to the roll's).
    #[arg(long)]
    frame_keywords: Option<String>,
    /// 0 to 5.
    #[arg(long)]
    rating: Option<u8>,
}

fn text(v: &Option<String>, slot: &mut Option<String>) {
    if let Some(v) = v {
        *slot = Some(v.trim().to_string()).filter(|s| !s.is_empty());
    }
}

fn list(v: &str) -> Vec<String> {
    v.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn date(v: &Option<String>, slot: &mut Option<String>) -> Result<()> {
    if let Some(d) = v.as_deref().filter(|d| !d.trim().is_empty()) {
        When::parse(d).ok_or_else(|| format!("{d}: not a date (YYYY-MM-DD[ HH:MM[:SS]])"))?;
    }
    text(v, slot);
    Ok(())
}

impl Fields {
    fn apply(&self, c: &mut Catalog) -> Result<()> {
        if let Some(id) = &self.roll_id {
            let id = id.trim();
            if id.is_empty() || id.contains(char::is_whitespace) {
                return Err("--roll-id must be text without spaces".into());
            }
            c.roll.id = id.to_string();
            c.frame.roll = id.to_string();
        }
        let r = &mut c.roll;
        if let Some(l) = &self.label {
            r.label = l.trim().to_string();
        }
        text(&self.camera, &mut r.camera);
        text(&self.lens, &mut r.lens);
        text(&self.format, &mut r.format);
        text(&self.stock, &mut r.stock);
        r.iso_box = self.iso.or(r.iso_box).filter(|v| *v > 0);
        r.ei = self.ei.or(r.ei).filter(|v| *v > 0);
        let d = &mut r.development;
        text(&self.process, &mut d.process);
        text(&self.developer, &mut d.developer);
        text(&self.dilution, &mut d.dilution);
        text(&self.dev_time, &mut d.time);
        d.temp_c = self.dev_temp.or(d.temp_c);
        d.push_pull = self.push_pull.or(d.push_pull);
        text(&self.lab, &mut d.lab);
        date(&self.shot_from, &mut r.shot_from)?;
        date(&self.shot_to, &mut r.shot_to)?;
        date(&self.developed, &mut r.developed)?;
        if self.location.is_some() || self.lat.is_some() || self.lon.is_some() {
            let p = r.location.get_or_insert_with(Place::default);
            text(&self.location, &mut p.name);
            p.lat = self.lat.or(p.lat);
            p.lon = self.lon.or(p.lon);
        }
        text(&self.photographer, &mut r.photographer);
        text(&self.copyright, &mut r.copyright);
        if let Some(k) = &self.keywords {
            r.keywords = list(k);
        }
        if let Some(n) = &self.notes {
            r.notes = n.clone();
        }
        let f = &mut c.frame;
        text(&self.frame, &mut f.frame_no);
        date(&self.date, &mut f.date)?;
        text(&self.frame_lens, &mut f.lens);
        f.aperture = self.aperture.or(f.aperture).filter(|a| *a > 0.0);
        if let Some(s) = self.shutter.as_deref().filter(|s| !s.trim().is_empty()) {
            parse_shutter(s).ok_or_else(|| format!("{s}: not a shutter speed (1/125, 2)"))?;
        }
        text(&self.shutter, &mut f.shutter);
        text(&self.caption, &mut f.caption);
        if let Some(k) = &self.frame_keywords {
            f.keywords = list(k);
        }
        f.rating = self.rating.map(|v| v.min(5)).or(f.rating);
        Ok(())
    }
}

/// Lines describing a scan's roll and frame, for `roll show` and `inspect`.
pub fn describe(c: &Catalog, db: &StockDb) -> Vec<String> {
    let r: Resolved = c.resolve(Some(db));
    let mut out = vec![format!(
        "roll {} ({}), frame {}",
        c.roll.title(),
        c.roll.id,
        r.frame_no.as_deref().unwrap_or("-")
    )];
    let mut add = |k: &str, v: Option<String>| {
        if let Some(v) = v.filter(|v| !v.is_empty()) {
            out.push(format!("  {k:<12} {v}"));
        }
    };
    add("camera", r.camera.clone());
    add("lens", r.lens.clone());
    add("format", r.format.clone());
    add(
        "stock",
        r.stock_name.clone().map(|s| match &r.stock {
            Some(st) => format!("{s} ({}, ISO {}, {})", st.kind.label(), st.iso, st.process),
            None => format!("{s} (not in the stock list)"),
        }),
    );
    add("EI", r.ei.map(|v| v.to_string()));
    add("development", Some(r.development.summary()));
    add("process", r.development.process.clone());
    add("shot", r.date.map(|d| d.iso()));
    add("developed", r.developed.map(|d| d.iso()));
    add(
        "location",
        r.location.as_ref().map(|l| {
            let mut s = l.name.clone().unwrap_or_default();
            if let Some((a, o)) = l.coordinates() {
                s = format!("{s} ({a:.5}, {o:.5})").trim().to_string();
            }
            s
        }),
    );
    add("aperture", r.aperture.map(|a| format!("f/{a}")));
    add("shutter", r.shutter.map(|(n, d)| format!("{n}/{d} s")));
    add("caption", r.caption.clone());
    add("keywords", Some(r.keywords.join(", ")));
    add("photographer", r.photographer.clone());
    add("copyright", r.copyright.clone());
    add("rating", r.rating.map(|v| v.to_string()));
    add("roll notes", r.roll_notes.clone());
    add("frame notes", r.frame_notes.clone());
    out
}

/// Writes `doc` to `output` or back to `input`. FlexColor files are not rewritten in place.
fn write(doc: &ScanDocument, input: &Path, output: Option<&Path>, flexdrum: bool) -> Result<()> {
    let target = match output {
        Some(o) => o.to_path_buf(),
        None if flexdrum => input.to_path_buf(),
        None => {
            return Err(format!(
                "{} is a FlexColor file; give --output (it is not overwritten in Flexdrum's format)",
                input.display()
            )
            .into());
        }
    };
    doc.save(&target, Flavor::Flexdrum)?;
    eprintln!("wrote {}", target.display());
    Ok(())
}

fn open(path: &Path) -> Result<(ScanDocument, bool)> {
    let doc = crate::open_doc(path)?;
    let flexdrum = doc.settings.metadata.is_some();
    Ok((doc, flexdrum))
}

pub fn run(args: RollArgs) -> Result<()> {
    let user = args
        .stocks
        .clone()
        .unwrap_or_else(|| ConfigDir::resolve().stocks());
    if let Some(e) = stocks::use_user_file(Some(&user)) {
        eprintln!("note: {e}");
    }
    let db = stocks::shared();
    match args.cmd {
        RollCmd::Show { files } => {
            for f in files {
                let doc = crate::open_doc(&f)?;
                println!("{}", f.display());
                match doc.catalog() {
                    Some(c) => describe(&c, &db).iter().for_each(|l| println!("  {l}")),
                    None => println!("  no roll"),
                }
            }
        }
        RollCmd::Set {
            file,
            fields,
            output,
            new_roll,
            clear,
        } => {
            let (mut doc, flexdrum) = open(&file)?;
            if clear {
                doc.set_catalog(None);
            } else {
                let mut c = match doc.catalog() {
                    Some(c) if !new_roll => c,
                    _ => Catalog::new(Roll::new(""), None),
                };
                fields.apply(&mut c)?;
                doc.set_catalog(Some(&c));
                describe(&c, &db).iter().for_each(|l| println!("{l}"));
            }
            write(&doc, &file, output.as_deref(), flexdrum)?;
        }
        RollCmd::Sheet { files, output } => {
            let mut sheet: Option<RollSheet> = None;
            for f in &files {
                let doc = crate::open_doc(f)?;
                let Some(c) = doc.catalog() else {
                    eprintln!("{}: no roll, skipped", f.display());
                    continue;
                };
                let s = sheet.get_or_insert_with(|| RollSheet {
                    roll: c.roll.clone(),
                    frames: Vec::new(),
                });
                if c.roll.id != s.roll.id {
                    eprintln!(
                        "{}: on roll {}, not {}; its frame is listed anyway",
                        f.display(),
                        c.roll.title(),
                        s.roll.title()
                    );
                }
                s.frames.push(c.frame);
            }
            let sheet = sheet.ok_or("none of the files has a roll")?;
            sheet.write(&output)?;
            eprintln!(
                "wrote {} ({} frames of roll {})",
                output.display(),
                sheet.frames.len(),
                sheet.roll.title()
            );
        }
        RollCmd::Apply {
            sheet,
            files,
            output,
            by_order,
        } => {
            let sheet = RollSheet::read(&sheet)?;
            if let Some(d) = &output {
                std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
            }
            let mut docs = Vec::new();
            for f in &files {
                let (doc, flexdrum) = open(f)?;
                docs.push((f, doc, flexdrum));
            }
            // Rows taken by frame number first, so --by-order only hands out the rest.
            let number_of = |doc: &ScanDocument| doc.catalog().and_then(|c| c.frame.frame_no);
            let matched: Vec<Option<usize>> = docs
                .iter()
                .map(|(_, d, _)| {
                    let no = number_of(d)?;
                    let no = no.trim();
                    sheet
                        .frames
                        .iter()
                        .position(|f| f.frame_no.as_deref().map(str::trim) == Some(no))
                })
                .collect();
            let mut spare = (0..sheet.frames.len()).filter(|i| !matched.contains(&Some(*i)));
            for ((f, mut doc, flexdrum), row) in docs.into_iter().zip(matched.iter().copied()) {
                let own = doc.catalog().map(|c| c.frame);
                let own_no = own.as_ref().and_then(|f| f.frame_no.clone());
                let (frame, how) = match row.or_else(|| by_order.then(|| spare.next()).flatten()) {
                    Some(i) => (sheet.frames[i].clone(), "from the sheet"),
                    None => {
                        let mut frame = own.unwrap_or_else(|| FrameMeta::new(&sheet.roll, None));
                        frame.roll = sheet.roll.id.clone();
                        let why = match &own_no {
                            Some(n) => format!("frame {n} is not in the sheet"),
                            None => "no frame number".to_string(),
                        };
                        eprintln!(
                            "{}: {why}; keeping its own frame data (--by-order matches by file order)",
                            f.display()
                        );
                        (frame, "own")
                    }
                };
                let c = Catalog {
                    roll: sheet.roll.clone(),
                    frame,
                };
                doc.set_catalog(Some(&c));
                let out = output
                    .as_ref()
                    .map(|d| d.join(f.file_name().unwrap_or_default()));
                println!(
                    "{}: roll {}, frame {} ({how})",
                    f.display(),
                    c.roll.title(),
                    c.frame.frame_no.as_deref().unwrap_or("-")
                );
                write(&doc, f, out.as_deref(), flexdrum)?;
            }
        }
        RollCmd::Report {
            files,
            library_roll,
            library,
            json,
            csv,
        } => {
            let rep = match library_roll {
                Some(r) => {
                    let path = library.unwrap_or_else(flexdrum_library::default_path);
                    let lib = flexdrum_library::Library::open(&path)?;
                    let id = lib
                        .rolls()?
                        .into_iter()
                        .find(|s| s.roll.id == r || s.roll.label == r)
                        .map(|s| s.roll.id)
                        .ok_or_else(|| format!("no roll {r:?} in {}", path.display()))?;
                    lib.exposure_report(&id)?
                }
                None => flexdrum_library::exposure::report_files(&files),
            };
            if let Some(p) = &csv {
                std::fs::write(p, rep.to_csv())?;
                eprintln!("wrote {}", p.display());
            }
            if json {
                println!("{}", rep.to_json());
            } else {
                print!("{}", rep.to_text());
            }
        }
        RollCmd::Stocks { query } => {
            for s in db.search(query.as_deref().unwrap_or("")) {
                println!(
                    "{:<34} {:<15} ISO {:<5} {:<6} {:<8} {}{}",
                    s.name,
                    s.kind.label(),
                    s.iso,
                    s.process,
                    s.short,
                    s.formats.join(" "),
                    if s.discontinued {
                        "  (discontinued)"
                    } else {
                        ""
                    }
                );
            }
        }
    }
    Ok(())
}
