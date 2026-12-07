//! Auto's dust detection on whole real scans, for measuring the detector: how much of each scan
//! it marks, how many candidates it rejects and why, and how long it takes. The scans stay where
//! they are; only numbers are printed.
//!
//!   FLEXDRUM_DUST_BENCH="/path/a.fff:/path/b.tif" \
//!     cargo test --release -p flexdrum-imaging --test dust_bench -- --ignored --nocapture
//!
//! `FLEXDRUM_DUST_LEVELS` lists the levels (default `50`), comma separated. With
//! `FLEXDRUM_DUST_OUT` naming a folder, each scan's candidates at the first level are written
//! there as CSV (cues and score), with contact sheets of candidate crops (positive, 4x) in score
//! order, for labeling. Keep that folder outside the repo: the crops are of the scans.

use std::time::Instant;

use flexdrum_imaging::dust;
use flexdrum_imaging::repair::state;
use flexdrum_imaging::workflow::open_scan_file;

#[test]
#[ignore = "needs real scans named by FLEXDRUM_DUST_BENCH"]
fn auto_on_real_scans() {
    let Some(paths) = std::env::var_os("FLEXDRUM_DUST_BENCH") else {
        eprintln!("FLEXDRUM_DUST_BENCH is not set; skipping");
        return;
    };
    let levels: Vec<f64> = std::env::var("FLEXDRUM_DUST_LEVELS")
        .unwrap_or_else(|_| "50".into())
        .split(',')
        .filter_map(|l| l.trim().parse().ok())
        .collect();
    for path in std::env::split_paths(&paths) {
        let doc = match open_scan_file(&path) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("{}: {e}", path.display());
                continue;
            }
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let (w, h) = (doc.image.width, doc.image.height);
        println!("{name}: {w}x{h} at {:.0} dpi", doc.dpi);
        let cm = 2.54 / doc.dpi as f32;
        let found = flexdrum_imaging::detect::detect(
            &doc.image,
            &flexdrum_imaging::detect::DetectOptions {
                size_cm: (w as f32 * cm, h as f32 * cm),
                positive: None,
                nominal_cm: None,
            },
        );
        for f in found.pictures() {
            println!(
                "  picture at ({:.2}, {:.2}) cm, {:.2} x {:.2} cm, skew {:.2}, confidence {:.2}",
                f.center.0, f.center.1, f.size.0, f.size.1, f.skew_deg, f.confidence
            );
        }
        for &level in &levels {
            let t = Instant::now();
            let (mask, report) = dust::detect_report(&doc.image, doc.dpi, level / 100.0);
            let secs = t.elapsed().as_secs_f64();
            let pct = |n: usize| 100.0 * n as f64 / (w * h) as f64;
            let scratch = mask.data.iter().filter(|&&s| s == state::SCRATCH).count();
            println!(
                "  level {level}: {:.3} % marked ({:.3} % scratches), {secs:.1} s, {report:?}",
                pct(mask.marked()),
                pct(scratch),
            );
        }
        if let (Some(dir), Some(&level)) = (std::env::var_os("FLEXDRUM_DUST_OUT"), levels.first()) {
            let dir = std::path::PathBuf::from(dir);
            std::fs::create_dir_all(&dir).unwrap();
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            let cands = dust::candidates(&doc.image, doc.dpi, level / 100.0);
            write_csv(&dir.join(format!("{stem}.csv")), &cands);
            write_sheets(&dir, &stem, &doc.image, &cands);
        }
    }
}

fn write_csv(path: &std::path::Path, cands: &[dust::Candidate]) {
    use std::fmt::Write as _;
    let mut out = String::from(
        "id,x,y,area,contrast,texture,step,edge_px,edge,interior,elongation,chroma_dev,on_edge,score,kept\n",
    );
    for (i, c) in cands.iter().enumerate() {
        let opt = |v: Option<f32>| v.map_or(String::new(), |v| format!("{v:.3}"));
        writeln!(
            out,
            "{i},{:.1},{:.1},{},{:.2},{:.2},{:.3},{:.3},{:.3},{},{:.3},{},{},{:.4},{}",
            c.x,
            c.y,
            c.area,
            c.contrast,
            c.texture,
            c.step,
            c.edge_px,
            c.edge,
            opt(c.interior),
            c.elongation,
            opt(c.chroma_dev),
            u8::from(c.on_edge),
            c.score,
            u8::from(c.kept),
        )
        .unwrap();
    }
    std::fs::write(path, out).unwrap();
}

/// Sheets of 8 x 8 crops, 40 px each at 4x: the kept candidates with the highest scores, an even
/// spread of the kept ones (in score order), and the rejected ones with the highest scores. The
/// `-order.txt` file lists each sheet's CSV ids.
fn write_sheets(
    dir: &std::path::Path,
    stem: &str,
    img: &flexdrum_imaging::image::Image,
    cands: &[dust::Candidate],
) {
    const SIDE: usize = 40;
    const ZOOM: usize = 4;
    const GRID: usize = 8;
    let n = GRID * GRID;
    let by_score = |keep: bool| {
        let mut v: Vec<usize> = (0..cands.len())
            .filter(|&i| !cands[i].on_edge && cands[i].kept == keep)
            .collect();
        v.sort_by(|&a, &b| cands[b].score.total_cmp(&cands[a].score));
        v
    };
    let kept = by_score(true);
    let spread: Vec<usize> = (0..n.min(kept.len()))
        .map(|k| kept[k * kept.len() / n.min(kept.len())])
        .collect();
    let mut edge: Vec<usize> = (0..cands.len()).filter(|&i| cands[i].on_edge).collect();
    edge.sort_by(|&a, &b| cands[b].score.total_cmp(&cands[a].score));
    edge.truncate(n);
    let sheets = [
        kept.iter().take(n).copied().collect(),
        spread,
        by_score(false).into_iter().take(n).collect::<Vec<_>>(),
        edge,
    ];
    std::fs::write(
        dir.join(format!("{stem}-order.txt")),
        sheets
            .iter()
            .map(|s| {
                s.iter()
                    .map(|i| i.to_string())
                    .collect::<Vec<_>>()
                    .join(" ")
                    + "\n"
            })
            .collect::<String>(),
    )
    .unwrap();
    let cell = SIDE * ZOOM + 4;
    for (s, chunk) in sheets.iter().enumerate() {
        let mut sheet = image::RgbImage::new((cell * GRID) as u32, (cell * GRID) as u32);
        for (k, &i) in chunk.iter().enumerate() {
            let c = &cands[i];
            let (ox, oy) = ((k % GRID) * cell, (k / GRID) * cell);
            // Local stretch of the crop's density, shown as a positive.
            let px = |x: isize, y: isize| {
                let x = x.clamp(0, img.width as isize - 1) as usize;
                let y = y.clamp(0, img.height as isize - 1) as usize;
                let r = img.row(y);
                let p = [r[x * 3], r[x * 3 + 1], r[x * 3 + 2]];
                p.map(|v| (f32::from(v.max(1)) / 16383.0).log10())
            };
            let (x0, y0) = (
                c.x as isize - SIDE as isize / 2,
                c.y as isize - SIDE as isize / 2,
            );
            let mut lo = f32::MAX;
            let mut hi = f32::MIN;
            for y in 0..SIDE as isize {
                for x in 0..SIDE as isize {
                    let v = px(x0 + x, y0 + y).iter().sum::<f32>() / 3.0;
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
            for y in 0..SIDE * ZOOM {
                for x in 0..SIDE * ZOOM {
                    let p = px(x0 + (x / ZOOM) as isize, y0 + (y / ZOOM) as isize);
                    let rgb =
                        p.map(|v| (255.0 * (hi - v) / (hi - lo).max(1e-3)).clamp(0.0, 255.0) as u8);
                    sheet.put_pixel((ox + x) as u32, (oy + y) as u32, image::Rgb(rgb));
                }
            }
        }
        sheet
            .save(dir.join(format!("{stem}-sheet{s}.png")))
            .unwrap();
    }
}
