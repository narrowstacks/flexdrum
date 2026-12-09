//! How the dust repair fills what Auto marks, on real scans and on large simulated ones (#203):
//! FlexColor's fill against the texture fill, as numbers (grain and streaks inside the fill
//! against the film around it, time, memory) and, with `FLEXDRUM_FILL_OUT` naming a folder, as
//! contact sheets of repairs. Keep that folder outside the repo: the crops are of the scans.
//!
//!   FLEXDRUM_FILL_BENCH="/path/a.fff:/path/b.tif" FLEXDRUM_FILL_OUT=/tmp/fill \
//!     cargo test --release -p flexdrum-imaging --test dust_fill real -- --ignored --nocapture
//!
//!   cargo test --release -p flexdrum-imaging --test dust_fill simulated -- --ignored --nocapture
//!
//! Each sheet row is one repair: the picture, Auto's marks in red, FlexColor's fill and the
//! texture fill, first at 100 % (128 px) and then at 400 % (40 px around the repair).

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use flexdrum_imaging::develop::{self, Dust, DustDetector};
use flexdrum_imaging::dust;
use flexdrum_imaging::image::Image;
use flexdrum_imaging::repair::{Fill, Marks, Params, Patch};
use flexdrum_imaging::tile;
use flexdrum_imaging::workflow::open_scan_file;

/// A group of 8-connected marked pixels.
struct Group {
    px: Vec<usize>,
    /// Bounding box: x0, y0, x1, y1 (inclusive).
    bbox: (usize, usize, usize, usize),
}

impl Group {
    /// A marked pixel in the middle of the group (raster order), to center crops on.
    fn center(&self, w: usize) -> (usize, usize) {
        let i = self.px[self.px.len() / 2];
        (i % w, i / w)
    }

    fn length(&self) -> usize {
        (self.bbox.2 - self.bbox.0).max(self.bbox.3 - self.bbox.1) + 1
    }
}

fn groups(marked: &[usize], w: usize, h: usize) -> Vec<Group> {
    let set: std::collections::HashSet<usize> = marked.iter().copied().collect();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for &i in marked {
        if !seen.insert(i) {
            continue;
        }
        let mut px = vec![i];
        let mut k = 0;
        while k < px.len() {
            let (x, y) = (px[k] % w, px[k] / w);
            for yy in y.saturating_sub(1)..(y + 2).min(h) {
                for xx in x.saturating_sub(1)..(x + 2).min(w) {
                    let j = yy * w + xx;
                    if set.contains(&j) && seen.insert(j) {
                        px.push(j);
                    }
                }
            }
            k += 1;
        }
        let bbox = px.iter().fold((usize::MAX, usize::MAX, 0, 0), |b, &j| {
            (
                b.0.min(j % w),
                b.1.min(j / w),
                b.2.max(j % w),
                b.3.max(j / w),
            )
        });
        out.push(Group { px, bbox });
    }
    out
}

/// Grain inside a fill against the film around it: the deviation of each pixel from its 3 x 3
/// mean, over the filled pixels whose 3 x 3 neighborhood is all filled, against the same over
/// the clean pixels 2 to 4 px from the group; and the correlation of that high-pass between
/// neighbors along x or y (the larger), inside and around; and its correlation 8 px apart along
/// x or y (the larger) within the fill, where FlexColor's fill repeats the 8 rows of grain it
/// copies. None when either side is too small.
fn grain_and_streaks(
    img: &Image,
    g: &Group,
    set: &std::collections::HashSet<usize>,
) -> Option<(f64, f64, f64, f64)> {
    let w = img.width;
    let (x0, y0, x1, y1) = g.bbox;
    if x0 < 6 || y0 < 6 || x1 + 6 >= w || y1 + 6 >= img.height {
        return None;
    }
    let lum = |i: usize| (0..3).map(|c| f64::from(img.data[i * 3 + c])).sum::<f64>();
    let hp = |i: usize| {
        let mut s = 0.0;
        for k in 0..9 {
            s += lum(i + k % 3 + (k / 3) * w - 1 - w);
        }
        lum(i) - s / 9.0
    };
    let mine: std::collections::HashSet<usize> = g.px.iter().copied().collect();
    let inner: Vec<usize> =
        g.px.iter()
            .copied()
            .filter(|&i| (0..9).all(|k| mine.contains(&(i + k % 3 + (k / 3) * w - 1 - w))))
            .collect();
    let near = |i: usize, r: usize| {
        let (x, y) = (i % w, i / w);
        (y - r..=y + r).any(|yy| (x - r..=x + r).any(|xx| mine.contains(&(yy * w + xx))))
    };
    let mut ring = Vec::new();
    for y in y0 - 4..=y1 + 4 {
        for x in x0 - 4..=x1 + 4 {
            let i = y * w + x;
            if !set.contains(&i) && near(i, 4) && !near(i, 1) {
                ring.push(i);
            }
        }
    }
    if inner.len() < 12 || ring.len() < 30 {
        return None;
    }
    let stats = |at: &[usize]| {
        let (mut e, mut cx, mut cy) = (0.0, 0.0, 0.0);
        for &i in at {
            let a = hp(i);
            e += a * a;
            cx += a * hp(i + 1);
            cy += a * hp(i + w);
        }
        (
            (e / at.len() as f64).sqrt(),
            cx.abs().max(cy.abs()) / e.max(1e-9),
        )
    };
    let (gi, si) = stats(&inner);
    let (go, so) = stats(&ring);
    let lag = |step: usize| {
        let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
        for &i in &g.px {
            if mine.contains(&(i + step)) {
                let (a, b) = (hp(i), hp(i + step));
                ab += a * b;
                aa += a * a;
                bb += b * b;
            }
        }
        if aa > 0.0 { ab / (aa * bb).sqrt() } else { 0.0 }
    };
    Some((gi / go.max(1e-9), si, so, lag(8).max(lag(8 * w))))
}

fn median(mut v: Vec<f64>) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Counts live heap bytes and their peak, so a fill's own memory can be read apart from the
/// scan's.
struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            let now = LIVE.fetch_add(l.size(), Ordering::Relaxed) + l.size();
            PEAK.fetch_max(now, Ordering::Relaxed);
        }
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        LIVE.fetch_sub(l.size(), Ordering::Relaxed);
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// Runs `f`, returning its result and the most heap it held above what was live before.
fn peak_of<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let base = LIVE.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let out = f();
    (out, PEAK.load(Ordering::Relaxed).saturating_sub(base))
}

#[test]
#[ignore = "needs real scans named by FLEXDRUM_FILL_BENCH"]
fn real_scans() {
    let Some(paths) = std::env::var_os("FLEXDRUM_FILL_BENCH") else {
        eprintln!("FLEXDRUM_FILL_BENCH is not set; skipping");
        return;
    };
    let out = std::env::var_os("FLEXDRUM_FILL_OUT").map(std::path::PathBuf::from);
    let per_scan: usize = std::env::var("FLEXDRUM_FILL_PER_SCAN")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    let mut rows: Vec<Vec<image::RgbImage>> = Vec::new();
    for path in std::env::split_paths(&paths) {
        let doc = match open_scan_file(&path) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("{}: {e}", path.display());
                continue;
            }
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let pixels = doc.image.load().unwrap();
        let linear: &Image = &pixels;
        let (w, h) = (linear.width, linear.height);
        let t = Instant::now();
        let marks = dust::detect_marks(linear, doc.dpi, 0.5);
        let detect_s = t.elapsed().as_secs_f64();
        let pct = 100.0 * marks.marked() as f64 / (w * h) as f64;
        println!(
            "{name}: {w}x{h} ({:.0} Mpx) at {:.0} dpi, Auto marks {pct:.3} % in {detect_s:.1} s",
            (w * h) as f64 / 1e6,
            doc.dpi
        );
        let fill = |fill: Fill| {
            let p = Params {
                level: 0.5,
                dpi: doc.dpi,
                grain: false,
                fill,
            };
            let t = Instant::now();
            let (patch, _) = Patch::find(linear, &p, Some(marks.clone()));
            (patch, t.elapsed().as_secs_f64())
        };
        let (fc, fc_s) = fill(Fill::FlexColor);
        let (tx, tx_s) = fill(Fill::Texture);
        println!("  fill: FlexColor {fc_s:.2} s, texture {tx_s:.2} s");

        let (marked, _) = marks.clone().into_marked();
        let set: std::collections::HashSet<usize> = marked.iter().copied().collect();
        let gs = groups(&marked, w, h);
        let sizes: Vec<f64> = gs.iter().map(|g| g.px.len() as f64).collect();
        let long = gs.iter().filter(|g| g.length() >= 32).count();
        println!(
            "  {} groups: median {:.0} px, largest {:.0} px, {long} at least 32 px long",
            gs.len(),
            median(sizes.clone()),
            sizes.iter().copied().fold(0.0, f64::max)
        );

        // Grain and streaks in the fills, on the groups large enough to have an inside.
        let rect = |g: &Group| {
            let (x0, y0, x1, y1) = g.bbox;
            let (x0, y0) = (x0.saturating_sub(8), y0.saturating_sub(8));
            let (x1, y1) = ((x1 + 9).min(w), (y1 + 9).min(h));
            (x0, y0, x1 - x0, y1 - y0)
        };
        let patched = |patch: &Patch, g: &Group| {
            let r = rect(g);
            let part = crop(linear, r);
            let p = Params {
                level: 0.5,
                dpi: doc.dpi,
                grain: false,
                fill: Fill::FlexColor,
            };
            (patch.apply_part(&part, (r.0, r.1), &p), r)
        };
        let mut stat: [Vec<f64>; 7] = Default::default();
        for g in gs.iter().filter(|g| g.px.len() >= 40 && g.length() <= 400) {
            let local = |img: &Image, r: (usize, usize, usize, usize)| {
                let px: Vec<usize> =
                    g.px.iter()
                        .map(|&i| (i / w - r.1) * r.2 + i % w - r.0)
                        .collect();
                let set: std::collections::HashSet<usize> = (r.1..r.1 + r.3)
                    .flat_map(|y| (r.0..r.0 + r.2).map(move |x| (x, y)))
                    .filter(|&(x, y)| set.contains(&(y * w + x)))
                    .map(|(x, y)| (y - r.1) * r.2 + x - r.0)
                    .collect();
                let bbox = (
                    g.bbox.0 - r.0,
                    g.bbox.1 - r.1,
                    g.bbox.2 - r.0,
                    g.bbox.3 - r.1,
                );
                grain_and_streaks(img, &Group { px, bbox }, &set)
            };
            let (a, r) = patched(&fc, g);
            let (b, _) = patched(&tx, g);
            if let (Some(a), Some(b)) = (local(&a, r), local(&b, r)) {
                stat[0].push(a.0);
                stat[1].push(b.0);
                stat[2].push(a.1);
                stat[3].push(b.1);
                stat[4].push(a.2);
                stat[5].push(a.3);
                stat[6].push(b.3);
            }
        }
        println!(
            "  {} groups of 40 px or more: grain inside / around, median: FlexColor {:.2}, texture {:.2}; streak (neighbor correlation) median: FlexColor {:.2}, texture {:.2}, film around {:.2}",
            stat[0].len(),
            median(stat[0].clone()),
            median(stat[1].clone()),
            median(stat[2].clone()),
            median(stat[3].clone()),
            median(stat[4].clone()),
        );
        println!(
            "  repeat 8 px apart (high-pass correlation), median: FlexColor {:.2}, texture {:.2}",
            median(stat[5].clone()),
            median(stat[6].clone()),
        );

        // What the viewer repairs at fit: the working copy, at its scale.
        let view = linear.downscale(2400);
        let scale = view.width as f64 / w as f64;
        let vm = dust::detect_marks(&view, doc.dpi * scale, 0.5);
        println!(
            "  at fit (the viewer's {}x{} working copy, {:.0} dpi): Auto marks {:.3} %",
            view.width,
            view.height,
            doc.dpi * scale,
            100.0 * vm.marked() as f64 / (view.width * view.height) as f64
        );

        if out.is_some() {
            for g in pick(&gs, w, h, per_scan) {
                rows.push(sheet_row(&doc, &marks, &fc, &tx, g));
            }
        }
    }
    if let Some(dir) = out {
        std::fs::create_dir_all(&dir).unwrap();
        for (k, chunk) in rows.chunks(8).enumerate() {
            write_sheet(&dir.join(format!("fill-sheet-{}.png", k + 1)), chunk);
        }
        println!("{} repairs on sheets in {}", rows.len(), dir.display());
    }
}

/// Repairs to show from one scan: the longest (a hair or scratch), then the largest of the
/// rest, then specks of a few px spread over the scan.
fn pick(gs: &[Group], w: usize, h: usize, n: usize) -> Vec<&Group> {
    let inside = |g: &&Group| {
        let (x, y) = g.center(w);
        x > 80 && y > 80 && x + 80 < w && y + 80 < h
    };
    let mut out: Vec<&Group> = Vec::new();
    let mut by_len: Vec<&Group> = gs.iter().filter(inside).collect();
    by_len.sort_by_key(|g| std::cmp::Reverse(g.length()));
    out.extend(by_len.first());
    let mut by_size: Vec<&Group> = gs.iter().filter(inside).collect();
    by_size.sort_by_key(|g| std::cmp::Reverse(g.px.len()));
    let next = by_size
        .iter()
        .copied()
        .find(|g| !out.iter().any(|o| std::ptr::eq(*o, *g)));
    out.extend(next);
    let specks: Vec<&Group> = gs
        .iter()
        .filter(inside)
        .filter(|g| (12..=120).contains(&g.px.len()))
        .collect();
    for k in 0..n.saturating_sub(out.len()) {
        if specks.is_empty() {
            break;
        }
        let g = specks[(k * 2 + 1) * specks.len() / (2 * n.max(1))];
        if !out.iter().any(|o| std::ptr::eq(*o, g)) {
            out.push(g);
        }
    }
    out.truncate(n);
    out
}

fn crop(img: &Image, (x, y, w, h): (usize, usize, usize, usize)) -> Image {
    let mut data = Vec::with_capacity(w * h * 3);
    for row in y..y + h {
        data.extend_from_slice(&img.row(row)[x * 3..(x + w) * 3]);
    }
    Image {
        width: w,
        height: h,
        data,
    }
}

/// One sheet row: the picture, the marks, FlexColor's fill and the texture fill, at 100 % and
/// 400 %, developed with the scan's setting through the viewer's tile path.
fn sheet_row(
    doc: &flexdrum_imaging::document::ScanDocument,
    marks: &Marks,
    fc: &Patch,
    tx: &Patch,
    g: &Group,
) -> Vec<image::RgbImage> {
    let pixels = doc.image.load().unwrap();
    let linear: &Image = &pixels;
    let (w, h) = (linear.width, linear.height);
    let mut plain = doc.current();
    // The repairs are shown unoriented, like the marks.
    plain.description = None;
    develop::set_skew(&mut plain, 0.0);
    let mut d = develop::dust(&plain);
    d.on = false;
    develop::set_dust(&mut plain, &d);
    let mut dusty = plain.clone();
    develop::set_dust(
        &mut dusty,
        &Dust {
            on: true,
            level: 50,
            grain: false,
            detector: DustDetector::Auto,
            fill: None,
        },
    );
    let (cx, cy) = g.center(w);
    let render = |side: usize, patch: Option<&Patch>, zoom: usize, red: bool| {
        let x0 = cx.saturating_sub(side / 2).min(w - side);
        let y0 = cy.saturating_sub(side / 2).min(h - side);
        let rect = (x0, y0, side, side);
        let s = if patch.is_some() { &dusty } else { &plain };
        let (img, _) = tile::develop_rect(linear, s, doc.dark_std_dev(), doc.dpi, patch, rect);
        let mut out = image::RgbImage::new((side * zoom) as u32, (side * zoom) as u32);
        for y in 0..side * zoom {
            for x in 0..side * zoom {
                let (u, v) = (x / zoom, y / zoom);
                let i = (v * side + u) * 3;
                let mut px = [0, 1, 2].map(|c| (img.data[i + c] >> 6) as u8);
                if red && !marks.clean((y0 + v) * w + x0 + u) {
                    px = [255, px[1] / 3, px[2] / 3];
                }
                out.put_pixel(x as u32, y as u32, image::Rgb(px));
            }
        }
        out
    };
    let mut row = Vec::new();
    for (side, zoom) in [(128, 1), (40, 4)] {
        row.push(render(side, None, zoom, false));
        row.push(render(side, None, zoom, true));
        row.push(render(side, Some(fc), zoom, false));
        row.push(render(side, Some(tx), zoom, false));
    }
    row
}

fn write_sheet(path: &std::path::Path, rows: &[Vec<image::RgbImage>]) {
    let gap = 4u32;
    let width: u32 = rows[0].iter().map(|p| p.width() + gap).sum::<u32>() + gap * 2;
    let height: u32 = rows.iter().map(|r| r[4].height() + gap).sum::<u32>() + gap;
    let mut sheet = image::RgbImage::from_pixel(width, height, image::Rgb([40, 40, 40]));
    let mut y = gap;
    for r in rows {
        let mut x = gap;
        for (k, p) in r.iter().enumerate() {
            if k == 4 {
                x += gap * 2;
            }
            image::imageops::overlay(&mut sheet, p, i64::from(x), i64::from(y));
            x += p.width() + gap;
        }
        y += r[4].height() + gap;
    }
    sheet.save(path).unwrap();
}

/// A grainy simulated scan with specks, hairs and scratches marked over `percent` of it.
fn simulated(w: usize, h: usize, percent: f64) -> (Image, Marks) {
    let mut img = Image::new(w, h);
    let mut s = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 40) as f64 / (1u64 << 24) as f64
    };
    for y in 0..h {
        let row = &mut img.data[y * w * 3..(y + 1) * w * 3];
        for x in 0..w {
            let base = 5000.0 + 4000.0 * x as f64 / w as f64 + 1500.0 * y as f64 / h as f64;
            let g = (next() + next() + next() - 1.5) * 120.0;
            for (c, k) in [1.0, 0.8, 0.6].into_iter().enumerate() {
                row[x * 3 + c] = ((base + g) * k) as u16;
            }
        }
    }
    let target = (w * h) as f64 * percent / 100.0;
    let mut at = Vec::new();
    let mut lines = Vec::new();
    let mut n = 0.0;
    while n < target {
        let (cx, cy) = (
            8 + (next() * (w - 16) as f64) as usize,
            8 + (next() * (h - 16) as f64) as usize,
        );
        if next() < 0.95 {
            // A speck, 1 to 5 px across plus Auto's ring.
            let r = 1 + (next() * 3.0) as usize;
            for y in cy - r..=cy + r {
                for x in cx - r..=cx + r {
                    at.push(y * w + x);
                }
            }
            n += ((2 * r + 1) * (2 * r + 1)) as f64;
        } else {
            // A hair or scratch, 3 px wide, up to 400 px long, at an angle.
            let len = 40.0 + next() * 360.0;
            let a = next() * std::f64::consts::PI;
            for k in 0..len as usize {
                let (x, y) = (
                    cx as f64 + k as f64 * a.cos(),
                    cy as f64 + k as f64 * a.sin(),
                );
                if x < 2.0 || y < 2.0 || x >= (w - 2) as f64 || y >= (h - 2) as f64 {
                    break;
                }
                for d in 0..3 {
                    lines.push(y as usize * w + x as usize + d - 1);
                }
                n += 3.0;
            }
        }
    }
    use flexdrum_imaging::repair::state;
    let mut mask = flexdrum_imaging::repair::Mask::new(w, h);
    for i in at {
        mask.data[i] = state::DUST;
    }
    for i in lines {
        mask.data[i] = state::SCRATCH;
    }
    (img, Marks::of(&mask))
}

/// Fill times and memory on simulated 80 and 160 Mpx scans, at typical and heavy amounts of
/// dust: what each fill holds at its peak besides the scan and the marks.
#[test]
#[ignore = "allocates about 1 GB and runs for minutes"]
fn simulated_scans() {
    for (w, h) in [(10_000, 8_000), (14_142, 11_314)] {
        for percent in [0.02, 0.1, 1.0] {
            let (img, marks) = simulated(w, h, percent);
            for fill in [Fill::FlexColor, Fill::Texture] {
                let p = Params {
                    level: 0.5,
                    dpi: 3200.0,
                    grain: false,
                    fill,
                };
                let marks = marks.clone();
                let t = Instant::now();
                let ((patch, _), peak) = peak_of(|| Patch::find(&img, &p, Some(marks)));
                let secs = t.elapsed().as_secs_f64();
                println!(
                    "{w}x{h} ({:.0} Mpx), {percent} % marked: {fill:?} {secs:.2} s, {} px written, peak {:.1} MB above the scan and marks",
                    (w * h) as f64 / 1e6,
                    patch.len(),
                    peak as f64 / 1e6,
                );
            }
        }
    }
}
