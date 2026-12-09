//! `flexctl build-profile`: a per-unit scanner input profile from a scan of an IT8.7/1 target
//! (`flexdrum_imaging::it8`), with a Delta E report. `--synthetic` runs the same steps on a
//! built-in synthetic target, for trying the tools before a real target is scanned.

use std::path::PathBuf;

use clap::Args;
use flexdrum_imaging::it8::{self, Grid, Reference};

use crate::Result;

#[derive(Args)]
pub struct BuildProfileArgs {
    /// The scanned target (3F or TIFF). Not with --synthetic.
    #[arg(required_unless_present = "synthetic")]
    scan: Option<PathBuf>,
    /// The target's CGATS reference file (the .txt that ships with each IT8 batch).
    #[arg(long, required_unless_present = "synthetic")]
    target: Option<PathBuf>,
    /// Centers of patches A1, A22, L1 and L22 in the scan, in pixels: "x,y x,y x,y x,y".
    #[arg(long, required_unless_present = "synthetic")]
    grid: Option<String>,
    /// Centers of gray scale patches GS0 and GS23: "x,y x,y".
    #[arg(long, required_unless_present = "synthetic")]
    gray: Option<String>,
    /// Use the built-in synthetic target and its scan instead.
    #[arg(long, conflicts_with_all = ["scan", "target", "grid", "gray"])]
    synthetic: bool,
    /// The profile's name (its description). Default: "Flextight 848 (<target name>)".
    #[arg(long)]
    name: Option<String>,
    /// Where to write the profile (.icc).
    #[arg(short, long)]
    output: PathBuf,
}

/// "x,y x,y ..." as points.
fn points(s: &str, n: usize, what: &str) -> Result<Vec<(f32, f32)>> {
    let pts: Vec<(f32, f32)> = s
        .split_whitespace()
        .map(|p| {
            let (x, y) = p.split_once(',')?;
            Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
        })
        .collect::<Option<_>>()
        .ok_or_else(|| format!("--{what}: expected \"x,y\" points, got {s:?}"))?;
    if pts.len() != n {
        return Err(format!("--{what}: expected {n} points, got {}", pts.len()).into());
    }
    Ok(pts)
}

pub fn run(a: BuildProfileArgs) -> Result<()> {
    let (reference, image, grid) = if a.synthetic {
        it8::synthetic(&it8::SYNTHETIC_SCANNER, 0.0005, 1)
    } else {
        let (Some(scan), Some(target), Some(g), Some(gs)) = (&a.scan, &a.target, &a.grid, &a.gray)
        else {
            return Err("give the scan, --target, --grid and --gray, or --synthetic".into());
        };
        let text =
            std::fs::read_to_string(target).map_err(|e| format!("{}: {e}", target.display()))?;
        let reference = Reference::parse(&text)?;
        let g = points(g, 4, "grid")?;
        let gs = points(gs, 2, "gray")?;
        let doc = crate::open_scan(scan)?;
        let image = std::sync::Arc::try_unwrap(doc.image.load()?).unwrap_or_else(|i| (*i).clone());
        let grid = Grid {
            a1: g[0],
            a22: g[1],
            l1: g[2],
            l22: g[3],
            gs0: gs[0],
            gs23: gs[1],
        };
        (reference, image, grid)
    };
    let samples = grid.sample(&image, &reference);
    println!(
        "target: {} ({} of {} patches on the grid)",
        reference.name.as_deref().unwrap_or("unnamed"),
        samples.len(),
        reference.patches.len()
    );
    let name = a.name.unwrap_or_else(|| {
        format!(
            "Flextight 848 ({})",
            reference.name.as_deref().unwrap_or("IT8 target")
        )
    });
    let (icc, fit, report) = it8::build(&samples, &name)?;
    std::fs::write(&a.output, &icc).map_err(|e| format!("{}: {e}", a.output.display()))?;
    println!(
        "curves: gamma {:.3} {:.3} {:.3} on the gamma-2.0 device values",
        fit.gamma[0], fit.gamma[1], fit.gamma[2]
    );
    println!("{report}");
    println!("wrote {} ({name})", a.output.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_parse_and_count() {
        let p = points("10,20 30.5,40", 2, "gray").unwrap();
        assert_eq!(p, vec![(10.0, 20.0), (30.5, 40.0)]);
        assert!(points("10,20", 2, "gray").is_err());
        assert!(points("10;20 1,2", 2, "gray").is_err());
    }
}
