//! `flexctl resolve`: the lowest dpi that still holds the detail of a scan, past which there is
//! only grain (`flexdrum_imaging::resolve`).

use std::path::PathBuf;

use clap::Args;
use flexdrum_imaging::crop::ScanSize;
use flexdrum_imaging::resolve::{self, Finding, Resolve};
use serde_json::json;

use crate::Result;

#[derive(Args)]
pub struct ResolveArgs {
    /// Scans to measure (3F or TIFF), made at the highest dpi you can.
    #[arg(required = true)]
    inputs: Vec<PathBuf>,
    /// Print each band of the spectrum too: the detail over the grain, and the grain over its own
    /// low frequencies.
    #[arg(long)]
    spectrum: bool,
    /// Print one JSON object instead of text.
    #[arg(long)]
    json: bool,
}

/// `finding` in the `--json` output.
fn code(f: Finding) -> &'static str {
    match f {
        Finding::Enough(_) => "enough",
        Finding::Beyond => "beyond",
        Finding::Unclear(_) => "unclear",
    }
}

fn lines(r: &Resolve) -> Vec<String> {
    let mut out = vec![match r.finding {
        Finding::Enough(dpi) => format!("all detail: {dpi:.0} dpi (scanned at {:.0} dpi)", r.dpi),
        Finding::Beyond => format!(
            "all detail: {:.0} dpi or more, the detail goes on to the limit of the scan",
            r.dpi
        ),
        Finding::Unclear(why) => format!("unclear: {}", why.message()),
    }];
    if let Some(dpi) = r.grain_dpi {
        out.push(format!("grain: half its strength at {dpi:.0} dpi"));
    }
    if r.soft {
        out.push(
            "warning: the grain fades before the detail ends; the scan is possibly out of focus"
                .into(),
        );
    }
    out
}

pub fn run(a: ResolveArgs) -> Result<()> {
    let mut files = Vec::new();
    for path in &a.inputs {
        let doc = crate::open_scan(path)?;
        let image = doc.image.load()?;
        let size = ScanSize::new(image.width, image.height, doc.dpi);
        let crop = doc.settings.current().and_then(|s| size.crop(s));
        let start = std::time::Instant::now();
        let r = resolve::measure(&image, doc.dpi, crop);
        let ms = start.elapsed().as_millis();
        if a.json {
            files.push(json!({
                "file": path,
                "dpi": crate::num(r.dpi),
                "finding": code(r.finding),
                "useful_dpi": match r.finding {
                    Finding::Enough(dpi) => Some(crate::num(dpi)),
                    _ => None,
                },
                "reason": match r.finding {
                    Finding::Unclear(why) => Some(why.message()),
                    _ => None,
                },
                "grain_dpi": r.grain_dpi.map(crate::num),
                "soft": r.soft,
                "tiles": r.tiles,
                "detailed": r.detailed,
                "elapsed_ms": ms,
                "spectrum": r.bands.iter().map(|b| json!({
                    "dpi": crate::num(b.dpi),
                    "detail": crate::num(b.detail),
                    "grain": crate::num(b.noise),
                })).collect::<Vec<_>>(),
            }));
            continue;
        }
        if a.inputs.len() > 1 {
            println!("{}", path.display());
        }
        for line in lines(&r) {
            println!("{line}");
        }
        println!(
            "{} of {} tiles have detail to judge, {ms} ms",
            r.detailed, r.tiles
        );
        if a.spectrum {
            for b in &r.bands {
                // Three # per doubling, from a tenth of the grain's power up.
                let bar = ((b.detail.max(0.1) * 10.0).log2() * 3.0).round() as usize;
                println!(
                    "{:7.0} dpi {:9.2} {:7.3} {}",
                    b.dpi,
                    b.detail,
                    b.noise,
                    "#".repeat(bar)
                );
            }
        }
    }
    if a.json {
        crate::print_json(&json!({ "files": files }))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flexdrum_imaging::resolve::Unclear;

    #[test]
    fn the_text_says_what_was_found() {
        let of = |finding| Resolve {
            dpi: 8000.0,
            finding,
            grain_dpi: Some(5200.4),
            soft: true,
            bands: Vec::new(),
            tiles: 100,
            detailed: 40,
        };
        assert_eq!(
            lines(&of(Finding::Enough(3210.0)))[..2],
            [
                "all detail: 3210 dpi (scanned at 8000 dpi)",
                "grain: half its strength at 5200 dpi"
            ]
        );
        assert!(lines(&of(Finding::Beyond))[0].starts_with("all detail: 8000 dpi or more"));
        assert!(lines(&of(Finding::Enough(3210.0)))[2].starts_with("warning:"));
        assert_eq!(
            lines(&of(Finding::Unclear(Unclear::NoPlainArea)))[0],
            "unclear: the scan has no plain area that shows the grain alone"
        );
    }
}
