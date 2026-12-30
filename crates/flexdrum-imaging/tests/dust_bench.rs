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
        let (w, h) = (doc.image.width(), doc.image.height());
        println!("{name}: {w}x{h} at {:.0} dpi", doc.dpi);
        let cm = 2.54 / doc.dpi as f32;
        let found = flexdrum_imaging::detect::detect(
            &doc.image.load().unwrap(),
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
            let (mask, report) =
                dust::detect_report(&doc.image.load().unwrap(), doc.dpi, level / 100.0);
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
            let cands = dust::candidates(&doc.image.load().unwrap(), doc.dpi, level / 100.0);
            write_csv(&dir.join(format!("{stem}.csv")), &cands);
            write_sheets(&dir, &stem, &doc.image.load().unwrap(), &cands);
            let mask = dust::detect(&doc.image.load().unwrap(), doc.dpi, level / 100.0);
            let lines = dust::lines(&doc.image.load().unwrap(), doc.dpi, level / 100.0);
            for l in &lines {
                let (a, b) = (l.points[0], l.points[l.points.len() - 1]);
                println!(
                    "  line ({:.0}, {:.0}) to ({:.0}, {:.0}): {:.1} mm, straightness {:.2}, contrast {:.3}, asymmetry {:.2}, width {:.0} px, significance {:.0}, evenness {:.2}, clutter {:.2}, light {}, ends {:?}, on edge {}, kept {}",
                    a.0,
                    a.1,
                    b.0,
                    b.1,
                    l.length_mm,
                    l.straightness,
                    l.contrast,
                    l.asymmetry,
                    l.width_px,
                    l.significance,
                    l.evenness,
                    l.clutter,
                    l.light,
                    l.ends,
                    l.on_edge,
                    l.kept
                );
            }
            let kept: Vec<&dust::Line> = lines.iter().filter(|l| l.kept).collect();
            let mut rejected: Vec<&dust::Line> =
                lines.iter().filter(|l| !l.kept && !l.on_edge).collect();
            rejected.sort_by(|a, b| b.significance.total_cmp(&a.significance));
            write_line_sheet(
                &dir.join(format!("{stem}-lines.png")),
                &doc.image.load().unwrap(),
                &mask,
                &kept,
            );
            write_line_sheet(
                &dir.join(format!("{stem}-lines-rejected.png")),
                &doc.image.load().unwrap(),
                &mask,
                &rejected,
            );
        }
    }
}

/// Auto's detection time on a simulated 10000 x 8000 px grainy scan at 3200 dpi (best of 3):
///
///   cargo test --release -p flexdrum-imaging --test dust_bench large -- --ignored --nocapture
#[test]
#[ignore = "allocates about 1 GB and runs for seconds"]
fn auto_on_a_large_simulated_scan() {
    let (w, h) = (10_000, 8_000);
    let mut img = flexdrum_imaging::image::Image::new(w, h);
    let mut s = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 40) as f64 / (1u64 << 24) as f64
    };
    for y in 0..h {
        for x in 0..w {
            let base = 5000.0 + 4000.0 * x as f64 / w as f64 + 1500.0 * y as f64 / h as f64;
            let g = (next() + next() + next() - 1.5) * 120.0;
            let i = (y * w + x) * 3;
            for (c, k) in [1.0, 0.8, 0.6].into_iter().enumerate() {
                img.data[i + c] = ((base + g) * k) as u16;
            }
        }
    }
    let best = (0..3)
        .map(|_| {
            let t = Instant::now();
            let m = dust::detect(&img, 3200.0, 0.5);
            std::hint::black_box(m);
            t.elapsed().as_secs_f64()
        })
        .fold(f64::MAX, f64::min);
    println!("{w}x{h} at 3200 dpi: Auto detection {best:.2} s (best of 3)");
}

/// A brush stroke on a simulated 10000 x 8000 px scan with 3000 specks: the whole scan's repair
/// made afresh against the one reusing the fills kept from the repair before the stroke:
///
///   cargo test --release -p flexdrum-imaging --test dust_bench stroke -- --ignored --nocapture
#[test]
#[ignore = "allocates about 1 GB and runs for seconds"]
fn a_stroke_on_a_large_simulated_scan() {
    use flexdrum_imaging::develop::{self, Dust, DustDetector, Film};
    use flexdrum_imaging::dust_edits::{DustEdits, Mode, Stroke};
    use flexdrum_imaging::repair::{Fill, FillCache};
    use flexdrum_imaging::tile;
    use flexdrum_imaging::workflow::default_setting;
    let (w, h) = (10_000, 8_000);
    let mut img = flexdrum_imaging::image::Image::new(w, h);
    let mut s = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 40) as f64 / (1u64 << 24) as f64
    };
    for y in 0..h {
        for x in 0..w {
            let base = 5000.0 + 4000.0 * x as f64 / w as f64 + 1500.0 * y as f64 / h as f64;
            let g = (next() + next() + next() - 1.5) * 120.0;
            let i = (y * w + x) * 3;
            for (c, k) in [1.0, 0.8, 0.6].into_iter().enumerate() {
                img.data[i + c] = ((base + g) * k) as u16;
            }
        }
    }
    for _ in 0..3000 {
        let (cx, cy) = (
            8 + (next() * (w - 16) as f64) as usize,
            8 + (next() * (h - 16) as f64) as usize,
        );
        let r = (next() * 4.0) as usize;
        for y in cy - r..=cy + r {
            for x in cx - r..=cx + r {
                let i = (y * w + x) * 3;
                img.data[i..i + 3].iter_mut().for_each(|v| *v /= 5);
            }
        }
    }
    let dpi = 3200.0;
    for (detector, fill) in [
        (DustDetector::Classic, Fill::FlexColor),
        (DustDetector::Auto, Fill::FlexColor),
        (DustDetector::Auto, Fill::Texture),
    ] {
        let mut st = default_setting(Film::Positive);
        let dust = Dust {
            on: true,
            level: 50,
            grain: false,
            detector,
            fill: Some(fill),
        };
        develop::set_dust(&mut st, &dust);
        let detected = develop::detection(&img, &st, dpi).unwrap();
        let fills = FillCache::default();
        let t = Instant::now();
        tile::shared_repair_detected(&img, &st, dpi, &detected, Some(&fills)).unwrap();
        let cold = t.elapsed().as_secs_f64();
        let parts = fills.refilled();
        let edits = DustEdits {
            width: w,
            height: h,
            strokes: vec![Stroke {
                mode: Mode::Add,
                radius: 6.0,
                points: vec![(5000.0, 4000.0), (5040.0, 4010.0)],
            }],
        };
        develop::set_dust_edits(&mut st, Some(&edits));
        let t = Instant::now();
        let kept = tile::shared_repair_detected(&img, &st, dpi, &detected, Some(&fills)).unwrap();
        let warm = t.elapsed().as_secs_f64();
        let refilled = fills.refilled();
        let t = Instant::now();
        let fresh = tile::shared_repair_detected(&img, &st, dpi, &detected, None).unwrap();
        let afresh = t.elapsed().as_secs_f64();
        assert_eq!(kept.patch, fresh.patch);
        println!(
            "{w}x{h} {fill:?}: first repair {cold:.3} s ({parts} parts); after a stroke \
             {warm:.3} s ({refilled} refilled), afresh {afresh:.3} s"
        );
    }
}

fn write_csv(path: &std::path::Path, cands: &[dust::Candidate]) {
    use std::fmt::Write as _;
    let mut out = String::from(
        "id,x,y,area,contrast,texture,step,edge_px,edge,rise_px,interior,elongation,chroma_dev,on_edge,score,kept\n",
    );
    for (i, c) in cands.iter().enumerate() {
        let opt = |v: Option<f32>| v.map_or(String::new(), |v| format!("{v:.3}"));
        writeln!(
            out,
            "{i},{:.1},{:.1},{},{:.2},{:.2},{:.3},{:.3},{:.3},{},{},{:.3},{},{},{:.4},{}",
            c.x,
            c.y,
            c.area,
            c.contrast,
            c.texture,
            c.step,
            c.edge_px,
            c.edge,
            opt(c.rise_px),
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

/// Up to 16 lines, each as a square crop around it (positive, local stretch), plain on the
/// left and with Auto's scratch marks in red on the right.
fn write_line_sheet(
    path: &std::path::Path,
    img: &flexdrum_imaging::image::Image,
    mask: &flexdrum_imaging::repair::Mask,
    lines: &[&dust::Line],
) {
    const CELL: usize = 320;
    if lines.is_empty() {
        let _ = std::fs::remove_file(path);
        return;
    }
    let lines = &lines[..lines.len().min(16)];
    let cols = 2;
    let rows = lines.len().div_ceil(cols);
    let mut sheet =
        image::RgbImage::new((cols * (2 * CELL + 8)) as u32, (rows * (CELL + 4)) as u32);
    for (k, l) in lines.iter().enumerate() {
        let (x0, x1, y0, y1) = l.points.iter().fold(
            (f32::MAX, f32::MIN, f32::MAX, f32::MIN),
            |(a, b, c, d), &(x, y)| (a.min(x), b.max(x), c.min(y), d.max(y)),
        );
        let side = ((x1 - x0).max(y1 - y0) + 64.0).clamp(128.0, 1600.0);
        let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let at = |u: usize, v: usize| {
            let x = (cx - side / 2.0 + side * u as f32 / CELL as f32) as isize;
            let y = (cy - side / 2.0 + side * v as f32 / CELL as f32) as isize;
            let x = x.clamp(0, img.width as isize - 1) as usize;
            let y = y.clamp(0, img.height as isize - 1) as usize;
            let r = img.row(y);
            let d = (0..3)
                .map(|c| -(f32::from(r[x * 3 + c].max(1)) / 16383.0).log10())
                .sum::<f32>()
                / 3.0;
            (d, mask.data[y * img.width + x] == state::SCRATCH)
        };
        let mut v: Vec<f32> = (0..CELL * CELL).map(|i| at(i % CELL, i / CELL).0).collect();
        let cell = v.clone();
        v.sort_by(f32::total_cmp);
        let (lo, hi) = (v[v.len() / 100], v[v.len() - 1 - v.len() / 100]);
        let (ox, oy) = ((k % cols) * (2 * CELL + 8), (k / cols) * (CELL + 4));
        for y in 0..CELL {
            for x in 0..CELL {
                let g = (255.0 * (hi - cell[y * CELL + x]) / (hi - lo).max(1e-3)).clamp(0.0, 255.0)
                    as u8;
                sheet.put_pixel((ox + x) as u32, (oy + y) as u32, image::Rgb([g, g, g]));
                let red = if at(x, y).1 {
                    [255, g / 3, g / 3]
                } else {
                    [g, g, g]
                };
                sheet.put_pixel((ox + CELL + 2 + x) as u32, (oy + y) as u32, image::Rgb(red));
            }
        }
    }
    sheet.save(path).unwrap();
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

/// The AI detector on whole real scans: how long the network takes on every core, how much it
/// marks, and how much of what each of the two detectors marks the other marks too:
///
///   FLEXDRUM_DUST_MODEL=/path/model.onnx FLEXDRUM_DUST_BENCH="/path/a.fff" \
///     cargo test --release -p flexdrum-imaging --test dust_bench ai -- --ignored --nocapture
///
/// `FLEXDRUM_DUST_OUT` names a folder for a sheet of the largest spots only one of them marks.
#[test]
#[ignore = "needs the model and real scans"]
fn ai_on_real_scans() {
    use flexdrum_imaging::dust_ai;
    let (Some(model), Some(paths)) = (
        std::env::var_os("FLEXDRUM_DUST_MODEL"),
        std::env::var_os("FLEXDRUM_DUST_BENCH"),
    ) else {
        eprintln!("FLEXDRUM_DUST_MODEL or FLEXDRUM_DUST_BENCH is not set; skipping");
        return;
    };
    let dir = std::env::temp_dir().join(format!("flexdrum-dust-ai-{}", std::process::id()));
    dust_ai::use_dirs(&dir, &dir.join("results"));
    dust_ai::install(&std::fs::read(model).unwrap()).unwrap();
    for path in std::env::split_paths(&paths) {
        let doc = open_scan_file(&path).unwrap();
        let img = doc.image.load().unwrap();
        let threads = flexdrum_pool::threads();
        let t = Instant::now();
        let found = dust_ai::find(&img, doc.dpi, threads, &|_| true).unwrap();
        let network = t.elapsed().as_secs_f64();
        let t = Instant::now();
        let ai = dust_ai::detect_marks(&img, doc.dpi, 0.5, &found).to_mask();
        let marks = t.elapsed().as_secs_f64();
        let auto = dust::detect(&img, doc.dpi, 0.5);
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        println!(
            "{name}: {}x{} at {:.0} dpi, {threads} threads: network {network:.1} s, marks {marks:.1} s",
            img.width, img.height, doc.dpi
        );
        for (what, a, b) in [("AI", &ai, &auto), ("Auto", &auto, &ai)] {
            let spots = components(a, img.width);
            let mut alone: Vec<_> = spots
                .iter()
                .filter(|s| s.iter().all(|&i| b.data[i] == state::CLEAN))
                .collect();
            println!("  {what}: {} spots, {} alone", spots.len(), alone.len());
            if let Some(out) = std::env::var_os("FLEXDRUM_DUST_OUT") {
                alone.sort_by_key(|s| std::cmp::Reverse(s.len()));
                // The largest marks, and a sample of all sizes.
                let step = (alone.len() / 48).max(1);
                let sample: Vec<_> = alone.iter().copied().step_by(step).collect();
                for (kind, spots) in [("largest", &alone), ("sample", &sample)] {
                    let file = format!("{name}-{what}-alone-{kind}.png");
                    spot_sheet(&img, spots)
                        .save(std::path::Path::new(&out).join(file))
                        .unwrap();
                }
            }
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// The pixels of each 8-connected spot of `m`.
fn components(m: &flexdrum_imaging::repair::Mask, w: usize) -> Vec<Vec<usize>> {
    let mut seen = vec![false; m.data.len()];
    let mut out = Vec::new();
    for start in 0..m.data.len() {
        if m.data[start] == state::CLEAN || seen[start] {
            continue;
        }
        seen[start] = true;
        let (mut spot, mut next) = (vec![start], 0);
        while next < spot.len() {
            let (x, y) = (spot[next] % w, spot[next] / w);
            next += 1;
            for yy in y.saturating_sub(1)..(y + 2).min(m.data.len() / w) {
                for xx in x.saturating_sub(1)..(x + 2).min(w) {
                    let i = yy * w + xx;
                    if m.data[i] != state::CLEAN && !seen[i] {
                        seen[i] = true;
                        spot.push(i);
                    }
                }
            }
        }
        out.push(spot);
    }
    out
}

/// The first 48 spots, each in a crop of the scan as a positive with its own contrast.
fn spot_sheet(img: &flexdrum_imaging::image::Image, spots: &[&Vec<usize>]) -> image::RgbImage {
    const SIDE: usize = 160;
    let mut sheet = image::RgbImage::new(8 * SIDE as u32, 6 * SIDE as u32);
    for (n, spot) in spots.iter().take(48).enumerate() {
        let mid = spot[spot.len() / 2];
        let at =
            |v: usize, size: usize| (v.saturating_sub(SIDE / 2)).min(size.saturating_sub(SIDE));
        let (x0, y0) = (
            at(mid % img.width, img.width),
            at(mid / img.width, img.height),
        );
        let px = |x: usize, y: usize| -> [f32; 3] {
            let i = ((y0 + y).min(img.height - 1) * img.width + (x0 + x).min(img.width - 1)) * 3;
            [0, 1, 2].map(|c| -f32::from(img.data[i + c].max(1)).ln())
        };
        for c in 0..3 {
            let mut v: Vec<f32> = (0..SIDE * SIDE)
                .map(|i| px(i % SIDE, i / SIDE)[c])
                .collect();
            v.sort_by(f32::total_cmp);
            let (lo, hi) = (v[v.len() / 100], v[v.len() - 1 - v.len() / 200]);
            for i in 0..SIDE * SIDE {
                let (x, y) = (i % SIDE, i / SIDE);
                let shade = ((px(x, y)[c] - lo) / (hi - lo).max(1e-3)).clamp(0.0, 1.0);
                let (sx, sy) = (n % 8 * SIDE + x, n / 8 * SIDE + y);
                sheet.get_pixel_mut(sx as u32, sy as u32).0[c] = (shade * 255.0) as u8;
            }
        }
    }
    sheet
}
