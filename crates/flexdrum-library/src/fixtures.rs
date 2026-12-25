//! Made-up scans for tests, the benchmark and the UI harness: small Flexdrum 3F files on two
//! cataloged rolls plus one loose scan, each with different pixels (so different hashes).

use std::path::{Path, PathBuf};

use flexdrum_imaging::catalog::{Catalog, Roll};
use flexdrum_imaging::develop::Film;
use flexdrum_imaging::document::{Flavor, ScanDocument, SourceInfo, flexdrum_metadata};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::it8;
use flexdrum_imaging::workflow;

use crate::Result;
use flexdrum_imaging::ScanDocumentExt;

/// A small scan: a soft gradient with a bright patch whose place depends on `seed`.
pub fn scan(seed: u32, film: Film) -> ScanDocument {
    let (w, h) = (240usize, 160usize);
    let mut img = Image::new(w, h);
    let (px, py) = (
        (seed as usize * 37) % (w - 40),
        (seed as usize * 23) % (h - 30),
    );
    for y in 0..h {
        for x in 0..w {
            let base = 2000 + (x * 9000 / w) as u16 + (y * 3000 / h) as u16;
            let patch = (px..px + 40).contains(&x) && (py..py + 30).contains(&y);
            let v = if patch { 15000 } else { base };
            let i = (y * w + x) * 3;
            img.data[i] = v;
            img.data[i + 1] = v.saturating_sub(800 + (seed as u16 % 7) * 100);
            img.data[i + 2] = v.saturating_sub(1600);
        }
    }
    let meta = flexdrum_metadata(1600.0, flexdrum_imaging::document::SOFTWARE);
    ScanDocument::new(
        img,
        1600.0,
        workflow::default_setting(film),
        meta,
        SourceInfo::scanner_848(1600.0, 3, 2.0, "SIM", flexdrum_imaging::document::SOFTWARE),
    )
}

fn roll(id: &str, label: &str, stock: &str, camera: &str, shot: &str) -> Roll {
    let mut r = Roll::new(label);
    r.id = id.into();
    r.stock = Some(stock.into());
    r.camera = Some(camera.into());
    r.shot_from = Some(shot.into());
    r
}

/// Writes the fixture scans into `dir`: `2026-041/` (Kodak Portra 400, frames 1 to 3),
/// `2026-042/` (Ilford HP5 Plus, frames 1 and 2) and `loose.fff` (no roll). Returns the files.
pub fn write_folder(dir: &Path) -> Result<Vec<PathBuf>> {
    let portra = roll(
        "R0000A041",
        "2026-041",
        "Portra 400",
        "Nikon F3",
        "2026-04-12",
    );
    let hp5 = roll(
        "R0000A042",
        "2026-042",
        "HP5 Plus",
        "Leica M6",
        "2026-05-02",
    );
    let mut out = Vec::new();
    let mut seed = 1;
    for (r, film, frames) in [
        (&portra, Film::ColorNegative, 3),
        (&hp5, Film::BwNegative, 2),
    ] {
        let sub = dir.join(&r.label);
        std::fs::create_dir_all(&sub)?;
        for n in 1..=frames {
            let mut doc = scan(seed, film);
            seed += 1;
            let mut c = Catalog::new(r.clone(), Some(n.to_string()));
            if n == 2 {
                c.frame.caption = Some("Tram 28 at dusk".into());
                c.frame.rating = Some(4);
            }
            doc.set_catalog(Some(&c));
            let path = sub.join(format!("{} {n:02}.fff", r.label));
            doc.save(&path, Flavor::Flexdrum)?;
            out.push(path);
        }
    }
    std::fs::create_dir_all(dir)?;
    let loose = dir.join("loose.fff");
    scan(seed, Film::Positive).save(&loose, Flavor::Flexdrum)?;
    out.push(loose);
    Ok(out)
}

/// Writes a roll of `frames` color negative scans to `dir` (`2026-050 01.fff`...): Portra 400 at
/// EI 800 in a Nikon F3, pushed a stop, with a caption on frame 2 and a rating on frame 3.
pub fn write_roll(dir: &Path, frames: u32) -> Result<Vec<PathBuf>> {
    let mut r = roll(
        "R0000A050",
        "2026-050",
        "Portra 400",
        "Nikon F3",
        "2026-06-01",
    );
    r.ei = Some(800);
    r.lens = Some("Nikkor 50mm f/1.4".into());
    r.shot_to = Some("2026-06-09".into());
    r.development.process = Some("C-41".into());
    r.development.push_pull = Some(1.0);
    r.location = Some(flexdrum_imaging::catalog::Place {
        name: Some("Lisbon".into()),
        ..Default::default()
    });
    std::fs::create_dir_all(dir)?;
    let mut out = Vec::new();
    for n in 1..=frames {
        let mut doc = scan(n + 10, Film::ColorNegative);
        let mut c = Catalog::new(r.clone(), Some(n.to_string()));
        match n {
            2 => c.frame.caption = Some("Tram 28 at dusk".into()),
            3 => c.frame.rating = Some(4),
            _ => {}
        }
        doc.set_catalog(Some(&c));
        let path = dir.join(format!("{} {n:02}.fff", r.label));
        doc.save(&path, Flavor::Flexdrum)?;
        out.push(path);
    }
    Ok(out)
}

/// Writes a roll of synthetic color negatives (`flexdrum_imaging::exposure::synthetic`) to
/// `dir/2026-050/` for the exposure report: eight frames of Portra 400 shot one stop under, the
/// first fogged, frame 5 half a stop over. Returns the files.
pub fn write_exposure_roll(dir: &Path) -> Result<Vec<PathBuf>> {
    use flexdrum_imaging::exposure::synthetic::{self, Shot};
    let mut r = roll(
        "R0000A050",
        "2026-050",
        "Portra 400",
        "Nikon FM2",
        "2026-06-20",
    );
    r.ei = Some(800);
    let sub = dir.join(&r.label);
    std::fs::create_dir_all(&sub)?;
    let mut out = Vec::new();
    for n in 1..=8u32 {
        let shot = Shot {
            scene: n,
            ev: if n == 5 { 0.5 } else { -1.0 },
            fog: if n == 1 { 0.1 } else { 0.0 },
            ..Shot::default()
        };
        let (img, cm) = synthetic::frame(&shot);
        let dpi = f64::from(img.width as f32 * 2.54 / cm.0);
        let mut doc = ScanDocument::new(
            img,
            dpi,
            workflow::default_setting(Film::ColorNegative),
            flexdrum_metadata(dpi, flexdrum_imaging::document::SOFTWARE),
            SourceInfo::scanner_848(dpi, 3, 2.0, "SIM", flexdrum_imaging::document::SOFTWARE),
        );
        doc.set_catalog(Some(&Catalog::new(r.clone(), Some(n.to_string()))));
        let path = sub.join(format!("{} {n:02}.fff", r.label));
        doc.save(&path, Flavor::Flexdrum)?;
        out.push(path);
    }
    Ok(out)
}

/// Side of [`write_checker`]'s squares, pixels.
pub const CHECKER: usize = 16;

/// Writes a positive scan to `path`, larger than the viewer's working copy so zooming in shows
/// tiles: a gray checker of [`CHECKER`] pixel squares, shifted half a square so every tile
/// boundary (a multiple of the tile side) runs through the middle of a square.
pub fn write_checker(path: &Path) -> Result<()> {
    let (w, h) = (3001usize, 2203usize);
    let mut img = Image::new(w, h);
    let half = CHECKER / 2;
    for y in 0..h {
        for x in 0..w {
            let dark = ((x + half) / CHECKER + (y + half) / CHECKER).is_multiple_of(2);
            let v = if dark { 3000 } else { 9000 };
            img.data[(y * w + x) * 3..][..3].fill(v);
        }
    }
    let dpi = 3200.0;
    ScanDocument::new(
        img,
        dpi,
        workflow::default_setting(Film::Positive),
        flexdrum_metadata(dpi, flexdrum_imaging::document::SOFTWARE),
        SourceInfo::scanner_848(dpi, 3, 2.0, "SIM", flexdrum_imaging::document::SOFTWARE),
    )
    .save(path, Flavor::Flexdrum)?;
    Ok(())
}

/// Writes a made-up IT8.7/1 target ([`it8::synthetic`]) to `dir`: its scan (`target.fff`) and its
/// reference file (`target.txt`).
pub fn write_target(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let (reference, img, _) = it8::synthetic(&it8::SYNTHETIC_SCANNER, 0.002, 7);
    std::fs::write(dir.join("target.txt"), reference.to_cgats())?;
    let dpi = 400.0;
    ScanDocument::new(
        img,
        dpi,
        workflow::default_setting(Film::Positive),
        flexdrum_metadata(dpi, flexdrum_imaging::document::SOFTWARE),
        SourceInfo::scanner_848(dpi, 3, 2.0, "SIM", flexdrum_imaging::document::SOFTWARE),
    )
    .save(&dir.join("target.fff"), Flavor::Flexdrum)?;
    Ok(())
}

/// Writes a positive scan to `path`, larger than the viewer's working copy: a smooth gradient
/// with dark specks one to four pixels across, which the working copy's own repair, at its
/// lower resolution, sees differently from the full scan's.
pub fn write_dusty(path: &Path) -> Result<()> {
    let (w, h) = (3001usize, 2203usize);
    let mut img = Image::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let v = (4000 + 6000 * x / w + 2000 * y / h) as u16;
            img.data[(y * w + x) * 3..][..3].fill(v);
        }
    }
    for i in 0..60usize {
        let (cx, cy, r) = (
            50 + (i * 487) % (w - 100),
            50 + (i * 331) % (h - 100),
            1 + i % 4,
        );
        for y in cy..cy + r {
            for x in cx..cx + r {
                img.data[(y * w + x) * 3..][..3].fill(600);
            }
        }
    }
    let dpi = 3200.0;
    ScanDocument::new(
        img,
        dpi,
        workflow::default_setting(Film::Positive),
        flexdrum_metadata(dpi, flexdrum_imaging::document::SOFTWARE),
        SourceInfo::scanner_848(dpi, 3, 2.0, "SIM", flexdrum_imaging::document::SOFTWARE),
    )
    .save(path, Flavor::Flexdrum)?;
    Ok(())
}

impl crate::Library {
    /// Fills the library with `scans` made-up rows on `rolls` rolls (no files on disk), for
    /// the benchmark. Each scan gets one history step.
    #[doc(hidden)]
    pub fn bench_fill(&self, scans: usize, rolls: usize) -> Result<()> {
        use rusqlite::params;
        let stocks = [
            "Portra 400",
            "HP5 Plus",
            "Ektar 100",
            "Tri-X 400",
            "Gold 200",
        ];
        let setting = crate::encode_setting(&workflow::default_setting(Film::ColorNegative))?;
        let t = crate::now();
        let mut db = self.db();
        let tx = db.transaction()?;
        for r in 0..rolls {
            let mut roll = Roll::new(&format!("2026-{r:03}"));
            roll.id = format!("R{r:08X}");
            roll.stock = Some(stocks[r % stocks.len()].into());
            roll.camera = Some("Nikon F3".into());
            roll.shot_from = Some(format!("{}-{:02}-01", 2020 + r % 7, 1 + r % 12));
            let json =
                serde_json::to_string(&roll).map_err(|e| crate::Error::Other(e.to_string()))?;
            tx.execute(
                "INSERT INTO rolls(id, label, stock, camera, shot_from, next_frame, json, created,
                                   modified) VALUES (?1, ?2, ?3, ?4, ?5, '1', ?6, ?7, ?7)",
                params![
                    roll.id,
                    roll.label,
                    roll.stock,
                    roll.camera,
                    roll.shot_from,
                    json,
                    t
                ],
            )?;
        }
        for i in 0..scans {
            let r = i % rolls;
            let frame = (i / rolls + 1).to_string();
            tx.execute(
                "INSERT INTO files(path, size, mtime, content_hash, kind, missing, last_seen)
                 VALUES (?1, ?2, ?3, ?4, '3f', 0, ?3)",
                params![
                    format!("/Volumes/Scans/2026-{r:03}/2026-{r:03} {frame}.fff"),
                    300_000_000 + i as i64,
                    t,
                    format!("{i:064x}")
                ],
            )?;
            let file = tx.last_insert_rowid();
            let caption = (i % 97 == 0).then(|| format!("Tram {i}"));
            tx.execute(
                "INSERT INTO scans(file_id, name, roll_id, frame_no, frame_sort, stock, caption,
                    film, engine, width, height, dpi, rating, captured, scanned, imported,
                    modified, setting, history_seq)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'ColorNegative', 'Print', 8000, 6000,
                    3200, ?8, ?9, ?10, ?10, ?10, NULL, 1)",
                params![
                    file,
                    format!("2026-{r:03} {frame}"),
                    format!("R{r:08X}"),
                    frame,
                    (i / rolls + 1) as i64,
                    stocks[r % stocks.len()],
                    caption,
                    (i % 6) as i64,
                    format!("{}-{:02}-01", 2020 + r % 7, 1 + r % 12),
                    t
                ],
            )?;
            let id = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO history(scan_id, seq, label, setting, created)
                 VALUES (?1, 1, 'As scanned', ?2, ?3)",
                params![id, setting, t],
            )?;
            crate::scans::refresh_search(&tx, id)?;
        }
        tx.commit()?;
        Ok(())
    }
}
