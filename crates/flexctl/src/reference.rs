//! `flexctl match`: fits a color or B&W negative's Print or Flat develop to a reference picture
//! of the same frame (a lab scan, an earlier scan, a photo of a print), prints how the reference
//! lines up and how close the fit gets, and writes renders and the matched scan when asked.

use std::path::PathBuf;
use std::sync::Arc;

use clap::Args;
use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::develop::{self, EngineKind, FitHints};
use flexdrum_imaging::document::{ExportOptions, Flavor};
use flexdrum_imaging::export::{ExportSpec, Format};
use flexdrum_imaging::reference::Reference;

use crate::Result;

#[derive(Args)]
pub struct MatchArgs {
    /// The negative: a 3F or TIFF scan.
    input: PathBuf,
    /// The reference picture of the same frame (JPEG, PNG or TIFF; its color profile is used).
    #[arg(long, short)]
    reference: PathBuf,
    /// Fit the Flat engine instead of Print when the scan has neither yet.
    #[arg(long)]
    flat: bool,
    /// How far to take the match, 0 to 1.
    #[arg(long, default_value_t = 1.0)]
    amount: f32,
    /// Folder for NAME-before.jpg and NAME-matched.jpg.
    #[arg(long)]
    out_dir: Option<PathBuf>,
    /// Save the scan with the matched setting here (Flexdrum's 3F).
    #[arg(long)]
    save: Option<PathBuf>,
}

/// Working size of the linear scan, long side.
const WORK_SIDE: usize = 2400;

pub fn run(a: MatchArgs) -> Result<()> {
    let mut doc = crate::open_scan(&a.input)?;
    let full = doc.image.load()?;
    let cm = |px: usize| (px as f64 * 2.54 / doc.dpi.max(1.0)) as f32;
    let size_cm = (cm(full.width), cm(full.height));
    let work = Arc::new(full.downscale(WORK_SIDE));
    let mut setting = doc.current();
    if develop::negative_params(&setting).is_none() {
        if develop::film(&setting).is_positive() {
            return Err("match works on negatives (the Print and Flat engines)".into());
        }
        let engine = if a.flat {
            EngineKind::Flat
        } else {
            EngineKind::Print
        };
        let hints = FitHints {
            size_cm: Some(size_cm),
            ..FitHints::default()
        };
        setting = develop::fit_with(setting, engine, &work, false, hints)?;
    }
    let reference = Reference::open(&a.reference)?;
    let m = develop::match_reference(&setting, &work, &reference)?;
    let before = develop::negative_params(&setting).ok_or("not a negative engine")?;
    let r = &m.registration;
    println!(
        "reference: {} (score {:.3}, center {:.3},{:.3})",
        r.describe(),
        r.score,
        r.center.0,
        r.center.1
    );
    println!(
        "Delta E over {} px: before {}, matched {}",
        m.samples, m.before, m.after
    );
    let p = &m.params;
    let contrast = match p.output {
        flexdrum_imaging::negative::NegOutput::Print { contrast } => format!("{contrast:.3}"),
        flexdrum_imaging::negative::NegOutput::Flat => "flat".into(),
    };
    println!(
        "matched: exposure {:+.3}, balance {:+.4?}, contrast {contrast}, crosstalk {:.3}, \
         density ranges {:.3?} (were {:.3?})",
        p.exposure,
        p.balance,
        p.crosstalk,
        std::array::from_fn::<f32, 3, _>(|c| p.d_max[c] - p.d_min[c]),
        std::array::from_fn::<f32, 3, _>(|c| before.d_max[c] - before.d_min[c]),
    );
    for w in &m.warnings {
        println!("warning: {w}");
    }
    let mut matched = setting.clone();
    // The fit did not see the levels of a Print picture.
    develop::clear_print_levels(&mut matched);
    develop::take_look(&mut matched, &before, &m.params, a.amount);
    if let Some(dir) = &a.out_dir {
        std::fs::create_dir_all(dir)?;
        let name = a
            .input
            .file_stem()
            .map_or("scan".into(), |s| s.to_string_lossy().replace(' ', "-"));
        let mut view = doc.clone();
        view.dpi = doc.dpi_resized(full.width, work.width);
        view.image = work.clone().into();
        let copy = view.scan_size();
        if let Some(cur) = view.settings.current_mut() {
            doc.scan_size().move_crop(cur, copy);
        }
        for (label, s) in [("before", &setting), ("matched", &matched)] {
            if let Some(cur) = view.settings.current_mut() {
                *cur = develop::keep_orientation(cur, s.clone());
            }
            let path = dir.join(format!("{name}-{label}.jpg"));
            let spec = ExportSpec {
                format: Format::Jpeg,
                bits: 8,
                quality: 90,
                long_edge: Some(1200),
                ..ExportSpec::default()
            };
            view.export(&path, &spec, &ExportOptions::default())?;
            eprintln!("wrote {}", path.display());
        }
    }
    if let Some(out) = &a.save {
        if let Some(cur) = doc.settings.current_mut() {
            *cur = develop::keep_orientation(cur, matched);
        }
        doc.save(out, Flavor::Flexdrum)?;
        eprintln!("wrote {}", out.display());
    }
    Ok(())
}
