//! `flexctl negative`: renders color negatives with the Print or Flat engine in several fits side
//! by side, for judging the negative engines on real scans: the plain fit (clearest pixels for
//! the film base, ranges over the whole image, no crosstalk), the film base from the rebate,
//! crosstalk correction, a roll fit over all the files, and a white balance picked at a point.

use std::path::PathBuf;
use std::sync::Arc;

use clap::Args;
use flexdrum_imaging::density::{Densitometer, PixelRect};
use flexdrum_imaging::develop::{self, Adjustments, EngineKind, FitHints};
use flexdrum_imaging::document::{ExportOptions, ScanDocument};
use flexdrum_imaging::export::{ExportSpec, Format};
use flexdrum_imaging::negative::{NegOutput, NegativeParams};
use flexdrum_imaging::roll::{self, RollFrame};
use flexdrum_imaging::workflow::{self, Film};

use crate::Result;
use flexdrum_imaging::ScanDocumentExt;

/// A Print or Flat fit in one line: film base and where it came from, density ranges, crosstalk,
/// balance, and the roll it follows. `negative` prints it per fit, `inspect` per stored setting.
pub fn fit_line(p: &NegativeParams) -> String {
    let mut line = format!(
        "base {:.3?} ({}), dmin {:.3?}, dmax {:.3?}, crosstalk {:.2}, balance {:+.3?}",
        p.base,
        if p.rebate_base { "rebate" } else { "estimate" },
        p.d_min,
        p.d_max,
        p.crosstalk,
        p.balance
    );
    if let Some(r) = &p.roll {
        line += &format!(
            ", {}roll {} of {} frames ({})",
            if r.explicit { "" } else { "automatic " },
            r.id,
            r.frames,
            if r.follow { "follows it" } else { "own fit" }
        );
    }
    line
}

/// [`fit_line`] as JSON, for `inspect --json`.
pub fn fit_json(p: &NegativeParams) -> serde_json::Value {
    use crate::num;
    let nums = |v: [f32; 3]| v.map(num);
    serde_json::json!({
        "output": match p.output {
            NegOutput::Flat => "Flat".to_string(),
            NegOutput::Print { contrast } => format!("Print (contrast {contrast})"),
        },
        "base": nums(p.base),
        "base_from_rebate": p.rebate_base,
        "density_min": nums(p.d_min),
        "density_max": nums(p.d_max),
        "exposure": num(p.exposure),
        "balance": nums(p.balance),
        "crosstalk": num(p.crosstalk),
        "tone": {
            "highlights": num(p.tone.highlights),
            "shadows": num(p.tone.shadows),
            "whites": num(p.tone.whites),
            "blacks": num(p.tone.blacks),
        },
        "roll": p.roll.as_ref().map(|r| serde_json::json!({
            "id": r.id,
            "frames": r.frames,
            "follow": r.follow,
            "explicit": r.explicit,
        })),
    })
}

#[derive(Args)]
pub struct NegativeArgs {
    /// 3F or TIFF scans of color negatives (several make a roll).
    #[arg(required = true)]
    inputs: Vec<PathBuf>,
    /// Folder for the JPEGs, one per input and fit: NAME-plain.jpg, -rebate, -crosstalk, -roll,
    /// -wb.
    #[arg(long)]
    out_dir: PathBuf,
    /// Flat instead of Print.
    #[arg(long)]
    flat: bool,
    /// Longest side of the JPEGs.
    #[arg(long, default_value_t = 1000)]
    long_edge: u32,
    /// Crosstalk strength for the crosstalk, roll and wb fits (default: the engine's).
    #[arg(long)]
    crosstalk: Option<f32>,
    /// Pick white balance at this point (fractions of the image, x,y) for a -wb render: the
    /// area around it is made neutral, as the viewer's picker does.
    #[arg(long, value_parser = parse_point)]
    wb: Option<(f32, f32)>,
}

fn parse_point(s: &str) -> std::result::Result<(f32, f32), String> {
    let (a, b) = s
        .split_once(',')
        .ok_or("expected x,y fractions, e.g. 0.4,0.6")?;
    let p = |v: &str| v.trim().parse::<f32>().map_err(|e| e.to_string());
    Ok((p(a)?, p(b)?))
}

/// Working size of the linear scans, long side: enough for the JPEGs and fast to fit.
const WORK_SIDE: usize = 2400;

pub fn run(a: NegativeArgs) -> Result<()> {
    std::fs::create_dir_all(&a.out_dir)?;
    let engine = if a.flat {
        EngineKind::Flat
    } else {
        EngineKind::Print
    };
    let mut docs = Vec::new();
    for path in &a.inputs {
        let mut doc = crate::open_scan(path)?;
        let full = doc.image.load()?;
        let cm = |px: usize| (px as f64 * 2.54 / doc.dpi.max(1.0)) as f32;
        let size_cm = (cm(full.width), cm(full.height));
        let small = Arc::new(full.downscale(WORK_SIDE));
        let scan = doc.scan_size();
        doc.dpi = doc.dpi_resized(full.width, small.width);
        doc.image = small.clone().into();
        let copy = doc.scan_size();
        if let Some(cur) = doc.settings.current_mut() {
            scan.move_crop(cur, copy);
        }
        let name = path
            .file_stem()
            .map_or("scan".into(), |s| s.to_string_lossy().replace(' ', "-"));
        docs.push((name, doc, size_cm, small));
    }
    let base = workflow::default_setting(Film::ColorNegative);
    let roll_fit = engine.output().filter(|_| docs.len() > 1).map(|output| {
        let frames: Vec<RollFrame> = docs
            .iter()
            .map(|(_, _, cm, small)| RollFrame {
                image: small,
                size_cm: Some(*cm),
                rect: None,
            })
            .collect();
        roll::fit(&frames, Film::ColorNegative, output)
    });
    let roll_id = roll::new_id();
    for (name, doc, size_cm, small) in &mut docs {
        let hints = FitHints {
            size_cm: Some(*size_cm),
            ..FitHints::default()
        };
        let plain = develop::fit(base.clone(), engine, small, false)?;
        let fitted = develop::fit_with(base.clone(), engine, small, false, hints)?;
        let strength = a
            .crosstalk
            .unwrap_or_else(|| develop::crosstalk(&fitted).unwrap_or(0.0));
        let mut variants = Vec::new();
        let mut s = plain;
        develop::set_crosstalk(&mut s, 0.0);
        variants.push(("plain", s));
        let mut s = fitted.clone();
        develop::set_crosstalk(&mut s, 0.0);
        variants.push(("rebate", s));
        let mut s = fitted.clone();
        develop::set_crosstalk(&mut s, strength);
        variants.push(("crosstalk", s.clone()));
        let mut last = s;
        if let Some(fit) = &roll_fit {
            let mut s = last.clone();
            develop::join_roll(&mut s, &roll_id, docs_len(&a), fit, true);
            variants.push(("roll", s.clone()));
            last = s;
        }
        if let Some(pt) = a.wb {
            let mut s = last.clone();
            pick_neutral(doc, &mut s, pt)?;
            variants.push(("wb", s));
        }
        for (label, s) in variants {
            if let Some(p) = develop::negative_params(&s) {
                eprintln!("{name} {label}: {}", fit_line(&p));
            }
            if let Some(cur) = doc.settings.current_mut() {
                let from = cur.clone();
                *cur = develop::keep_orientation(&from, s);
            }
            let path = a.out_dir.join(format!("{name}-{label}.jpg"));
            let spec = ExportSpec {
                format: Format::Jpeg,
                bits: 8,
                quality: 90,
                long_edge: Some(a.long_edge),
                ..ExportSpec::default()
            };
            doc.export(&path, &spec, &ExportOptions::default())?;
            eprintln!("wrote {}", path.display());
        }
    }
    Ok(())
}

fn docs_len(a: &NegativeArgs) -> u32 {
    a.inputs.len() as u32
}

/// Makes the area around `pt` (about 1 % of the image across) neutral, as the viewer's picker.
fn pick_neutral(
    doc: &ScanDocument,
    s: &mut flexdrum_imaging::settings::ImageSetting,
    pt: (f32, f32),
) -> Result<()> {
    let img = doc.image.load()?;
    let r = 0.005;
    let rect = PixelRect::from_fractions(
        (pt.0 - r, pt.1 - r, 2.0 * r, 2.0 * r),
        img.width,
        img.height,
    );
    let stats = Densitometer::default().area(&img, rect, 100_000);
    let patch = stats.channels.map(|c| c.mean_linear);
    let balance = develop::neutral_balance(s, patch).ok_or("not a negative engine")?;
    if let Adjustments::Negative {
        exposure,
        print_contrast,
        ..
    } = develop::adjustments(s)
    {
        develop::set_adjustments(
            s,
            &Adjustments::Negative {
                exposure,
                balance,
                print_contrast,
            },
        );
        develop::even_print_levels(s);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `inspect` shows the fit a stored Print or Flat setting renders with, roll included, so a
    /// look that differs from a fresh fit can be told apart (#319).
    #[test]
    fn the_fit_line_and_json_name_the_base_ranges_and_roll() {
        let mut p = NegativeParams {
            base: [0.59, 0.25, 0.19],
            d_min: [0.2, 0.3, 0.4],
            d_max: [1.4, 1.4, 1.5],
            output: NegOutput::Print { contrast: 1.0 },
            exposure: 0.0,
            balance: [0.0; 3],
            crosstalk: 0.7,
            saturation: 1.0,
            tone: Default::default(),
            rebate_base: true,
            gray_line: false,
            roll: None,
            reference_match: None,
        };
        let fit = p.clone();
        p.join_roll("R1", 3, &fit, true);
        let line = fit_line(&p);
        assert!(line.starts_with("base [0.590, 0.250, 0.190] (rebate), dmin [0.200"));
        assert!(
            line.ends_with(", roll R1 of 3 frames (follows it)"),
            "{line}"
        );
        let j = fit_json(&p);
        assert_eq!(j["density_max"][2], 1.5);
        assert_eq!(j["base_from_rebate"], true);
        assert_eq!(j["roll"]["frames"], 3);
        assert_eq!(j["roll"]["explicit"], true);
        assert_eq!(j["output"], "Print (contrast 1)");
    }
}
