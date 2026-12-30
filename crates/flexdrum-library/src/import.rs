//! Reading scan files into the library: what a 3F or TIFF holds (tags only, no pixel decode for
//! a 3F), content hashes, folder import, and finding moved files again by hash.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use flexdrum_imaging::catalog::{Catalog, StoredRoll, next_frame_no};
use flexdrum_imaging::crop::ScanSize;
use flexdrum_imaging::develop::{self, Film};
use flexdrum_imaging::document::{
    PixelEncoding, ScanDocument, SourceInfo, read_settings, stored_dpi,
};
use flexdrum_imaging::hash::FileHashes;
use flexdrum_imaging::helpers::gray_flexcolor;
use flexdrum_imaging::image::Image;
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::tiff::{TiffFile, tag};
use flexdrum_imaging::workflow;
use rusqlite::{Connection, OptionalExtension, params};

use crate::history::encode_setting;
use crate::scans::{frame_sort, refresh_search};
use crate::{Error, Library, Result};

/// Long side of stored thumbnails, in pixels.
pub const THUMB_SIDE: usize = 256;

/// A small 8-bit RGB picture of a scan.
#[derive(Clone, Debug, PartialEq)]
pub struct Thumb {
    pub width: usize,
    pub height: usize,
    /// Interleaved RGB, `width * height * 3` bytes.
    pub rgb: Vec<u8>,
}

/// `img` with every pixel made gray as FlexColor's Gray Modes do, when `s` has a gray Mode.
fn gray_if_gray_mode(mut img: Image, s: &ImageSetting) -> Image {
    if develop::is_gray(s) {
        for p in img.data.as_chunks_mut::<3>().0 {
            *p = [gray_flexcolor(p); 3];
        }
    }
    img
}

impl Thumb {
    /// From a developed (display-encoded, 14-bit) image, scaled to [`THUMB_SIDE`].
    pub fn from_developed(img: &Image) -> Thumb {
        let small = img.downscale(THUMB_SIDE);
        Thumb {
            width: small.width,
            height: small.height,
            rgb: small
                .data
                .iter()
                .map(|v| (v.min(&16383) >> 6) as u8)
                .collect(),
        }
    }

    /// From 8-bit RGB of any size of a whole scan, cropped and turned (and for a gray Mode made gray) as `setting` asks and
    /// scaled to fit [`THUMB_SIDE`]. A 3F's stored thumbnail is from before FlexColor's gray
    /// conversion, so a B&W scan's thumbnail keeps the film's slight color until this.
    pub fn from_rgb8(
        width: usize,
        height: usize,
        rgb: &[u8],
        setting: Option<(&ImageSetting, ScanSize)>,
    ) -> Option<Thumb> {
        if width == 0 || height == 0 || rgb.len() < width * height * 3 {
            return None;
        }
        let img = Image {
            width,
            height,
            data: rgb[..width * height * 3]
                .iter()
                .map(|&v| u16::from(v) << 6)
                .collect(),
        };
        let img = match setting {
            Some((s, scan)) => develop::orient_image(gray_if_gray_mode(img, s), s, scan),
            None => img,
        };
        Some(Thumb::from_developed(&img))
    }

    pub(crate) fn to_jpeg(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        jpeg_encoder::Encoder::new(&mut out, 85)
            .encode(
                &self.rgb,
                self.width as u16,
                self.height as u16,
                jpeg_encoder::ColorType::Rgb,
            )
            .map_err(|e| Error::Other(format!("thumbnail: {e}")))?;
        Ok(out)
    }

    pub(crate) fn from_jpeg(width: usize, height: usize, data: &[u8]) -> Option<Thumb> {
        let img = image::load_from_memory_with_format(data, image::ImageFormat::Jpeg).ok()?;
        let rgb = img.to_rgb8();
        if rgb.width() as usize != width || rgb.height() as usize != height {
            log::warn!("thumbnail size does not match its row");
        }
        Some(Thumb {
            width: rgb.width() as usize,
            height: rgb.height() as usize,
            rgb: rgb.into_raw(),
        })
    }
}

/// What the library keeps of a scan file, read from its tags.
#[derive(Clone, Debug)]
pub struct ScanInfo {
    /// "3f" for FlexColor/Flexdrum scans, "tiff" for 16-bit RGB TIFFs of scan data (a 3F
    /// re-saved by another program).
    pub kind: &'static str,
    pub width: usize,
    pub height: usize,
    pub dpi: f64,
    /// The file's current setting.
    pub setting: ImageSetting,
    pub catalog: Option<Catalog>,
    /// When the scan was made (the setting's Created date), else the file's modification time.
    pub scanned: Option<i64>,
    pub thumb: Option<Thumb>,
}

/// Extensions the library imports: 3F (`.fff`, `.3f`) and TIFF.
pub fn is_scan_file(p: &Path) -> bool {
    let hidden = p
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with('.'));
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    !hidden && matches!(ext.as_deref(), Some("fff" | "3f" | "tif" | "tiff"))
}

/// SHA-256 of the whole file, as hex (the [`FileHashes::content`] a scan's save records).
pub fn content_hash(path: &Path) -> Result<String> {
    crate::fixity::hash_file(path, false, &|| false)?
        .map(|h| h.content)
        .ok_or_else(|| Error::Other("cancelled".into()))
}

/// Unix seconds of a FlexColor date dictionary (`Year`, `Month`, ... in UTC).
fn plist_date(v: &plist::Value) -> Option<i64> {
    let d = v.as_dictionary()?;
    let get = |k: &str| d.get(k).and_then(|v| v.as_signed_integer());
    let (y, m, day) = (get("Year")?, get("Month")?, get("Day")?);
    if !(1970..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&day) {
        return None;
    }
    // Days from civil (Howard Hinnant).
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = get("Hour").unwrap_or(0) * 3600
        + get("Minute").unwrap_or(0) * 60
        + get("Second").unwrap_or(0);
    Some(days * 86400 + secs)
}

pub(crate) fn mtime_secs(m: &std::fs::Metadata) -> i64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64)
}

/// Reads what the library keeps of a scan file. For a 3F only the tags are read (the
/// thumbnail comes from its 0xC51A tag); a plain TIFF of scan data is decoded and developed
/// with the default color negative setting, as the app opens it.
pub fn scan_info(path: &Path) -> Result<ScanInfo> {
    let t = TiffFile::open(path)?;
    let o = t.order;
    let ifd0 = t.ifds[0].clone();
    let width = ifd0.uint(o, tag::IMAGE_WIDTH).unwrap_or(0) as usize;
    let height = ifd0.uint(o, tag::IMAGE_LENGTH).unwrap_or(0) as usize;
    let flexcolor = ifd0.get(tag::THUMBNAIL).is_some()
        || ifd0.get(tag::THUMBNAIL_LEGACY).is_some()
        || ifd0.get(tag::SETTINGS_XML).is_some();
    let mtime = std::fs::metadata(path).map(|m| mtime_secs(&m)).ok();
    if !flexcolor {
        let bits = ifd0.uints(o, tag::BITS_PER_SAMPLE).unwrap_or_default();
        let samples = ifd0.uint(o, tag::SAMPLES_PER_PIXEL).unwrap_or(1);
        if samples != 3 || bits.first() != Some(&16) {
            return Err(Error::Other(
                "not a scan (neither a 3F nor a 16-bit RGB TIFF)".into(),
            ));
        }
        drop(t);
        let setting = workflow::default_setting(Film::ColorNegative);
        let doc = ScanDocument::import_tiff(
            path,
            PixelEncoding::FlexColorGamma2,
            setting,
            flexdrum_imaging::document::SOFTWARE,
        )?;
        let small = doc.image.load()?.downscale(THUMB_SIDE * 2);
        let dpi_small = doc.dpi_resized(doc.image.width(), small.width);
        let cur = doc.current();
        let dev = develop::develop(&small, &cur, doc.dark_std_dev(), dpi_small, true);
        return Ok(ScanInfo {
            kind: "tiff",
            width: doc.image.width(),
            height: doc.image.height(),
            dpi: doc.dpi,
            catalog: None,
            scanned: mtime,
            thumb: Some(Thumb::from_developed(&dev.image)),
            setting: cur,
        });
    }
    let settings = read_settings(o, &ifd0, path).unwrap_or_default();
    let setting = settings.current().cloned().unwrap_or_else(|| {
        ImageSetting::new(
            "Default",
            flexdrum_imaging::settings::ImageCorrection::positive(),
        )
    });
    let source = ifd0
        .get(tag::SOURCE_INFO)
        .and_then(|e| SourceInfo::decode(o, &e.bytes));
    let dpi = stored_dpi(&settings, source.as_ref());
    let catalog = settings.metadata.as_ref().and_then(Catalog::of);
    let thumb = ifd0.get(tag::THUMBNAIL).and_then(|e| {
        let b = &e.bytes;
        if b.len() < 6 {
            return None;
        }
        let (w, h) = (
            usize::from(o.read_u16(&b[2..4])),
            usize::from(o.read_u16(&b[4..6])),
        );
        let scan = ScanSize::new(width, height, dpi);
        Thumb::from_rgb8(w, h, &b[6..], Some((&setting, scan)))
    });
    let scanned = setting.extra.get("Created").and_then(plist_date).or(mtime);
    Ok(ScanInfo {
        kind: "3f",
        width,
        height,
        dpi,
        setting,
        catalog,
        scanned,
        thumb,
    })
}

/// What an import did.
#[derive(Debug, Default)]
pub struct ImportReport {
    pub added: usize,
    /// Known files whose contents changed (re-read).
    pub updated: usize,
    pub unchanged: usize,
    /// Known scans found at a new path by their content hash.
    pub relinked: usize,
    /// Files that are not scans or could not be read, with why.
    pub skipped: Vec<(PathBuf, String)>,
    /// The scans imported or found, in the order of the files.
    pub scans: Vec<i64>,
}

/// What finding moved files did.
#[derive(Debug, Default)]
pub struct RelinkReport {
    /// Files missing before the search.
    pub missing: usize,
    /// (old path, new path) of each file found again.
    pub relinked: Vec<(PathBuf, PathBuf)>,
    /// Files still missing.
    pub still_missing: usize,
}

pub(crate) enum Outcome {
    Added(i64),
    Updated(i64),
    Unchanged(i64),
    Relinked(i64),
}

/// A folder whose scans nobody wants in the library: hidden, or the Trash of a Windows drive.
pub(crate) fn hidden_name(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy();
    name.starts_with('.') || name.eq_ignore_ascii_case("$RECYCLE.BIN")
}

/// The disk of `path`, which is gone, is probably connected: a folder above it exists that is
/// not one of the top folders, where disks are mounted.
pub(crate) fn disk_is_there(path: &Path) -> bool {
    path.ancestors()
        .skip(1)
        .find(|d| d.is_dir())
        .is_some_and(|d| d.components().count() > 3 && !holds_disks(d))
}

/// Linux desktops mount disks in `/run/media/<user>` and network folders in
/// `/run/user/<id>/gvfs`, which stay when the disk goes.
fn holds_disks(dir: &Path) -> bool {
    dir.parent() == Some(Path::new("/run/media"))
        || (dir.starts_with("/run/user") && dir.ends_with("gvfs"))
}

/// `roots` without those inside another one, which are searched (or watched) with it.
pub(crate) fn outermost(mut roots: Vec<PathBuf>) -> Vec<PathBuf> {
    roots.sort();
    roots.dedup();
    let all = roots.clone();
    roots.retain(|r| !all.iter().any(|o| o != r && r.starts_with(o)));
    roots
}

/// Every scan file under `dir` (all depths), skipping hidden folders.
pub(crate) fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut list: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    list.sort();
    for p in list {
        if p.is_dir() {
            if !p.file_name().is_some_and(hidden_name) && depth > 0 {
                walk(&p, depth - 1, out);
            }
        } else if is_scan_file(&p) {
            out.push(p);
        }
    }
}

/// The master scan of a file row.
fn master_of(db: &Connection, file: i64) -> rusqlite::Result<Option<i64>> {
    db.query_row(
        "SELECT id FROM scans WHERE file_id = ?1 AND copy_of IS NULL ORDER BY id LIMIT 1",
        [file],
        |r| r.get(0),
    )
    .optional()
}

/// Writes what the file says into a scan's row. The scan's own edits (a library setting) win
/// over the file's film and engine.
fn write_scan_fields(
    db: &Connection,
    scan: i64,
    info: &ScanInfo,
    now: i64,
) -> rusqlite::Result<()> {
    let c = info.catalog.as_ref();
    let frame_no = c.and_then(|c| c.frame.frame_no.clone());
    let camera = c.and_then(|c| c.frame.camera.clone().or_else(|| c.roll.camera.clone()));
    let captured = c.and_then(|c| c.frame.date.clone().or_else(|| c.roll.shot_from.clone()));
    db.execute(
        "UPDATE scans SET roll_id = ?2, frame_no = ?3, frame_sort = ?4, stock = ?5, camera = ?6,
            caption = ?7, width = ?8, height = ?9, dpi = ?10, captured = ?11, scanned = ?12,
            rating = COALESCE(?13, rating), modified = ?14,
            film = CASE WHEN setting IS NULL THEN ?15 ELSE film END,
            engine = CASE WHEN setting IS NULL THEN ?16 ELSE engine END
         WHERE id = ?1",
        params![
            scan,
            c.map(|c| c.roll.id.clone()),
            frame_no,
            frame_sort(frame_no.as_deref()),
            c.and_then(|c| c.roll.stock.clone()),
            camera,
            c.and_then(|c| c.frame.caption.clone()),
            info.width as i64,
            info.height as i64,
            info.dpi,
            captured,
            info.scanned,
            c.and_then(|c| c.frame.rating).map(i64::from),
            now,
            format!("{:?}", develop::film(&info.setting)),
            format!("{:?}", develop::engine(&info.setting)),
        ],
    )?;
    refresh_search(db, scan)
}

impl Library {
    /// Imports scan files and folders of them (all depths). Known files are skipped quickly
    /// when their size and modification time are unchanged; a file at a new path whose content
    /// hash matches a missing one relinks that scan instead of adding another. `progress` gets
    /// (files done, files in all, current file).
    pub fn import_paths(
        &self,
        paths: &[PathBuf],
        now: i64,
        progress: &mut dyn FnMut(usize, usize, &Path),
    ) -> Result<ImportReport> {
        // The folder watcher waits, so it does not read the same files at the same time.
        let _reading = self.reading_first();
        let mut files = Vec::new();
        for p in paths {
            let p = crate::paths::canonical(p);
            if p.is_dir() {
                walk(&p, 32, &mut files);
                self.add_folder(&p)?;
            } else {
                files.push(p);
            }
        }
        let mut seen = HashSet::new();
        files.retain(|f| seen.insert(f.clone()));
        let mut report = ImportReport::default();
        let total = files.len();
        for (i, f) in files.iter().enumerate() {
            progress(i, total, f);
            match self.import_file(f, now, None) {
                Ok(Outcome::Added(id)) => {
                    report.added += 1;
                    report.scans.push(id);
                }
                Ok(Outcome::Updated(id)) => {
                    report.updated += 1;
                    report.scans.push(id);
                }
                Ok(Outcome::Unchanged(id)) => {
                    report.unchanged += 1;
                    report.scans.push(id);
                }
                Ok(Outcome::Relinked(id)) => {
                    report.relinked += 1;
                    report.scans.push(id);
                }
                Err(e) => report.skipped.push((f.clone(), e.to_string())),
            }
        }
        progress(total, total, Path::new(""));
        Ok(report)
    }

    /// Adds one file (or finds it), returning its scan: what the app does when it opens or
    /// saves a scan. `hashes`: the file's hashes when the save that wrote it made them
    /// ([`flexdrum_imaging::document::ScanDocument::write_3f`]), so the file is not read again
    /// to hash it.
    pub fn register_file(&self, path: &Path, now: i64, hashes: Option<&FileHashes>) -> Result<i64> {
        let p = crate::paths::canonical(path);
        match self.import_file(&p, now, hashes)? {
            Outcome::Added(id)
            | Outcome::Updated(id)
            | Outcome::Unchanged(id)
            | Outcome::Relinked(id) => Ok(id),
        }
    }

    pub(crate) fn import_file(
        &self,
        path: &Path,
        now: i64,
        hashes: Option<&FileHashes>,
    ) -> Result<Outcome> {
        let meta = std::fs::metadata(path)?;
        let (size, mtime) = (meta.len() as i64, mtime_secs(&meta));
        let path_s = path.to_string_lossy().into_owned();
        let known: Option<(i64, i64, i64)> = self
            .db()
            .query_row(
                "SELECT id, size, mtime FROM files WHERE path = ?1",
                [&path_s],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        if let Some((file, s, m)) = known
            && s == size
            && m == mtime
        {
            let scan = {
                let db = self.db();
                db.execute(
                    "UPDATE files SET missing = 0, last_seen = ?2 WHERE id = ?1",
                    params![file, now],
                )?;
                master_of(&db, file)?
            };
            if let Some(scan) = scan {
                return Ok(Outcome::Unchanged(scan));
            }
        }
        // Read and hash outside the lock: a full-size 3F takes a moment.
        let info = scan_info(path)?;
        let FileHashes {
            content: hash,
            scan_data,
            ..
        } = crate::fixity::hashes(path, meta.len(), hashes)?;
        let t = now;
        let mut db = self.db();
        let tx = db.transaction()?;
        if let Some(c) = &info.catalog {
            ensure_roll(&tx, c, now)?;
        }
        // Looked up again: the watcher, or the scan that just wrote the file, may have added it
        // while it was read here.
        let known: Option<i64> = tx
            .query_row("SELECT id FROM files WHERE path = ?1", [&path_s], |r| {
                r.get(0)
            })
            .optional()?;
        let outcome = if let Some(file) = known {
            tx.execute(
                "UPDATE files SET size = ?2, mtime = ?3, content_hash = ?4, kind = ?5,
                    missing = 0, last_seen = ?6, scan_data_hash = ?7, verified_at = ?6,
                    fixity = 'ok' WHERE id = ?1",
                params![file, size, mtime, hash, info.kind, t, scan_data],
            )?;
            match master_of(&tx, file)? {
                Some(scan) => {
                    write_scan_fields(&tx, scan, &info, now)?;
                    Outcome::Updated(scan)
                }
                None => Outcome::Added(insert_scan(&tx, file, path, &info, now)?),
            }
        } else if let Some(file) = moved_match(&tx, &hash, scan_data.as_deref())? {
            tx.execute(
                "UPDATE files SET size = ?2, content_hash = ?3,
                    scan_data_hash = COALESCE(?4, scan_data_hash) WHERE id = ?1",
                params![file, size, hash, scan_data],
            )?;
            repoint(&tx, file, path, mtime, t)?;
            match master_of(&tx, file)? {
                Some(scan) => Outcome::Relinked(scan),
                None => Outcome::Added(insert_scan(&tx, file, path, &info, now)?),
            }
        } else {
            tx.execute(
                "INSERT INTO files(path, size, mtime, content_hash, kind, missing, last_seen,
                    scan_data_hash, verified_at, fixity)
                 VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7, ?6, 'ok')",
                params![path_s, size, mtime, hash, info.kind, t, scan_data],
            )?;
            let file = tx.last_insert_rowid();
            Outcome::Added(insert_scan(&tx, file, path, &info, now)?)
        };
        if matches!(outcome, Outcome::Added(_)) {
            crate::sync::forget_left_out(&tx, path, &hash)?;
        }
        tx.commit()?;
        drop(db);
        // A thumbnail only for new scans, or for those without edits of their own.
        if let (Some(th), Outcome::Added(id) | Outcome::Updated(id)) = (&info.thumb, &outcome) {
            let edited: bool = self.db().query_row(
                "SELECT setting IS NOT NULL FROM scans WHERE id = ?1",
                [id],
                |r| r.get(0),
            )?;
            if !edited || matches!(outcome, Outcome::Added(_)) {
                self.set_thumbnail(*id, th)?;
            }
        }
        Ok(outcome)
    }

    /// Checks every file still exists; returns how many are missing.
    pub fn verify(&self) -> Result<usize> {
        let rows: Vec<(i64, String, bool)> = {
            let db = self.db();
            let mut st = db.prepare("SELECT id, path, missing FROM files")?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut missing = 0;
        let mut changes = Vec::new();
        for (id, path, was) in rows {
            let gone = !Path::new(&path).is_file();
            missing += usize::from(gone);
            if gone != was {
                changes.push((id, gone));
            }
        }
        if !changes.is_empty() {
            let mut db = self.db();
            let tx = db.transaction()?;
            for (id, gone) in changes {
                tx.execute(
                    "UPDATE files SET missing = ?2 WHERE id = ?1",
                    params![id, gone],
                )?;
            }
            tx.commit()?;
        }
        Ok(missing)
    }

    /// Looks for missing files under `roots` (all depths): a scan file with the size of a
    /// missing one is hashed, and a matching hash moves the library's file to the new path.
    pub fn relink(&self, roots: &[PathBuf], now: i64) -> Result<RelinkReport> {
        self.search(roots, &[], now)
    }

    /// [`Library::relink`], leaving out what is in `except`.
    fn search(&self, roots: &[PathBuf], except: &[PathBuf], now: i64) -> Result<RelinkReport> {
        self.verify()?;
        let mut candidates = Vec::new();
        if self.any_missing()? {
            let roots = roots.iter().filter(|r| r.is_dir()).cloned().collect();
            for r in outermost(roots) {
                walk(&r, 32, &mut candidates);
            }
        }
        candidates.retain(|c| !except.iter().any(|e| c.starts_with(e)));
        self.match_missing(&candidates, now)
    }

    fn any_missing(&self) -> Result<bool> {
        Ok(self.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE missing = 1)",
            [],
            |r| r.get(0),
        )?)
    }

    /// [`Library::relink`] among `candidates`: files on disk that may be missing ones.
    pub(crate) fn match_missing(&self, candidates: &[PathBuf], now: i64) -> Result<RelinkReport> {
        let missing: Vec<(i64, String, i64, String)> = {
            let db = self.db();
            let mut st =
                db.prepare("SELECT id, path, size, content_hash FROM files WHERE missing = 1")?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut report = RelinkReport {
            missing: missing.len(),
            ..Default::default()
        };
        if missing.is_empty() {
            return Ok(report);
        }
        let mut by_size: HashMap<i64, Vec<usize>> = HashMap::new();
        for (i, m) in missing.iter().enumerate() {
            by_size.entry(m.2).or_default().push(i);
        }
        let mut found = vec![false; missing.len()];
        for c in candidates {
            let Ok(meta) = std::fs::metadata(c) else {
                continue;
            };
            let Some(idx) = by_size.get(&(meta.len() as i64)) else {
                continue;
            };
            if idx.iter().all(|&i| found[i]) || flexdrum_imaging::host::is_cloud_placeholder(&meta)
            {
                continue;
            }
            if self.has_file(c)? {
                continue;
            }
            let Ok(hash) = content_hash(c) else {
                continue;
            };
            let Some(&i) = idx.iter().find(|&&i| !found[i] && missing[i].3 == hash) else {
                continue;
            };
            found[i] = true;
            let mut db = self.db();
            let tx = db.transaction()?;
            repoint(&tx, missing[i].0, c, mtime_secs(&meta), now)?;
            tx.commit()?;
            report
                .relinked
                .push((PathBuf::from(&missing[i].1), c.clone()));
        }
        report.still_missing = found.iter().filter(|f| !**f).count();
        self.follow_folders(&report.relinked)?;
        Ok(report)
    }

    /// The library has a file at `path`.
    pub(crate) fn has_file(&self, path: &Path) -> Result<bool> {
        Ok(self.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE path = ?1)",
            [path.to_string_lossy()],
            |r| r.get(0),
        )?)
    }

    /// Relinks without being told where to look: the imported folders, their parents, and the
    /// nearest existing folders above where missing files were (a renamed or moved folder
    /// usually stays close).
    pub fn relink_nearby(&self, now: i64) -> Result<RelinkReport> {
        if self.verify()? == 0 {
            return Ok(RelinkReport::default());
        }
        let mut roots: Vec<PathBuf> = Vec::new();
        for f in self.folders() {
            roots.extend(f.parent().map(Path::to_path_buf));
            roots.push(f);
        }
        let missing: Vec<String> = {
            let db = self.db();
            let mut st = db.prepare("SELECT path FROM files WHERE missing = 1")?;
            st.query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        for p in missing {
            let mut dir = Path::new(&p).parent();
            // The first existing folder above, and its parent.
            while let Some(d) = dir {
                if d.is_dir() {
                    roots.push(d.to_path_buf());
                    roots.extend(d.parent().map(Path::to_path_buf));
                    break;
                }
                dir = d.parent();
            }
        }
        // Never walk a whole disk: skip the root and top-level folders.
        roots.retain(|r| r.components().count() > 3);
        // A backup copy never takes the place of its scan by itself.
        self.search(&roots, &self.backup_folders(), now)
    }

    /// The hash of the scan data (the image strips, see archive fixity) of the file at `path`,
    /// when the library knows the file as it is now: same size and modification time as when
    /// it was hashed. None for a file it does not know or that changed since: what keys the
    /// cache of a scan's derived data, so a changed file never reads someone else's.
    pub fn scan_data_hash(&self, path: &Path) -> Option<String> {
        let p = crate::paths::try_canonical(path).ok()?;
        let meta = std::fs::metadata(&p).ok()?;
        self.db()
            .query_row(
                "SELECT scan_data_hash FROM files WHERE path = ?1 AND size = ?2 AND mtime = ?3
                    AND missing = 0",
                params![p.to_string_lossy(), meta.len() as i64, mtime_secs(&meta)],
                |r| r.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten()
    }

    /// Updates a known file's size, time and hash after Flexdrum rewrote it (a save), without
    /// re-reading its settings into the library. The new content counts as verified, so a
    /// fixity check never takes Flexdrum's own write for damage. `hashes`: as for
    /// [`Library::register_file`].
    pub fn refresh_file(&self, path: &Path, now: i64, hashes: Option<&FileHashes>) -> Result<()> {
        let p = crate::paths::canonical(path);
        let meta = std::fs::metadata(&p)?;
        let FileHashes {
            content: hash,
            scan_data,
            ..
        } = crate::fixity::hashes(&p, meta.len(), hashes)?;
        self.db().execute(
            "UPDATE files SET size = ?2, mtime = ?3, content_hash = ?4, missing = 0,
                last_seen = ?5, scan_data_hash = ?6, verified_at = ?5, fixity = 'ok'
             WHERE path = ?1",
            params![
                p.to_string_lossy(),
                meta.len() as i64,
                mtime_secs(&meta),
                hash,
                now,
                scan_data
            ],
        )?;
        Ok(())
    }
}

fn scans_of_file(db: &Connection, file: i64) -> rusqlite::Result<Vec<i64>> {
    let mut st = db.prepare_cached("SELECT id FROM scans WHERE file_id = ?1")?;
    st.query_map([file], |r| r.get(0))?.collect()
}

/// File `file` is at `path` now. A scan named after its file takes the new name.
pub(crate) fn repoint(
    db: &Connection,
    file: i64,
    path: &Path,
    mtime: i64,
    now: i64,
) -> rusqlite::Result<()> {
    let old: String = db.query_row("SELECT path FROM files WHERE id = ?1", [file], |r| r.get(0))?;
    db.execute(
        "UPDATE files SET path = ?2, mtime = ?3, missing = 0, last_seen = ?4 WHERE id = ?1",
        params![file, path.to_string_lossy(), mtime, now],
    )?;
    db.execute(
        "UPDATE scans SET name = ?3 WHERE file_id = ?1 AND name = ?2",
        params![file, stem(Path::new(&old)), stem(path)],
    )?;
    for id in scans_of_file(db, file)? {
        refresh_search(db, id)?;
    }
    Ok(())
}

/// A scan's name when nobody gave it one: its file's, without the extension.
fn stem(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A library file with this hash whose path no longer exists (moved or renamed). Else the one
/// file marked missing that has the same scan data: it was moved and its settings were saved
/// by another program.
fn moved_match(
    db: &Connection,
    hash: &str,
    scan_data: Option<&str>,
) -> rusqlite::Result<Option<i64>> {
    let rows: Vec<(i64, String)> = {
        let mut st = db.prepare_cached("SELECT id, path FROM files WHERE content_hash = ?1")?;
        st.query_map([hash], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let same = rows.into_iter().find(|(_, p)| !Path::new(p).is_file());
    if let Some((id, _)) = same {
        return Ok(Some(id));
    }
    let Some(scan_data) = scan_data else {
        return Ok(None);
    };
    let mut st = db.prepare_cached(
        "SELECT id, path FROM files WHERE missing = 1 AND scan_data_hash = ?1 LIMIT 2",
    )?;
    let rows: Vec<(i64, String)> = st
        .query_map([scan_data], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(match rows.as_slice() {
        [(id, p)] if !Path::new(p).is_file() && disk_is_there(Path::new(p)) => Some(*id),
        _ => None,
    })
}

/// Adds the scan's roll from its own copy when the library does not have it yet (the library's
/// copy wins otherwise), counting its next frame on past the scan's.
fn ensure_roll(db: &Connection, c: &Catalog, now: i64) -> Result<()> {
    if c.roll.id.is_empty() {
        return Ok(());
    }
    let next = next_frame_no(c.frame.frame_no.as_deref());
    let have: Option<String> = db
        .query_row(
            "SELECT next_frame FROM rolls WHERE id = ?1",
            [&c.roll.id],
            |r| r.get(0),
        )
        .optional()?;
    match have {
        None => {
            let stored = StoredRoll {
                roll: c.roll.clone(),
                next_frame: next,
            };
            let json =
                serde_json::to_string(&stored.roll).map_err(|e| Error::Other(e.to_string()))?;
            let t = now;
            db.execute(
                "INSERT INTO rolls(id, label, stock, camera, lens, shot_from, next_frame, json,
                                   created, modified)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
                params![
                    c.roll.id,
                    c.roll.label,
                    c.roll.stock,
                    c.roll.camera,
                    c.roll.lens,
                    c.roll.shot_from,
                    stored.next_frame,
                    json,
                    t
                ],
            )?;
        }
        Some(cur) => {
            // Keep the counter ahead of every imported frame.
            if frame_sort(Some(&next)) > frame_sort(Some(&cur)) {
                db.execute(
                    "UPDATE rolls SET next_frame = ?2 WHERE id = ?1",
                    params![c.roll.id, next],
                )?;
            }
        }
    }
    Ok(())
}

fn insert_scan(db: &Connection, file: i64, path: &Path, info: &ScanInfo, now: i64) -> Result<i64> {
    let name = stem(path);
    let t = now;
    db.execute(
        "INSERT INTO scans(file_id, name, film, engine, width, height, dpi, imported, modified)
         VALUES (?1, ?2, '', '', 0, 0, 0, ?3, ?3)",
        params![file, name, t],
    )?;
    let id = db.last_insert_rowid();
    write_scan_fields(db, id, info, now)?;
    // The file's setting is the first step of the history ("As scanned").
    db.execute(
        "INSERT INTO history(scan_id, seq, label, setting, created) VALUES (?1, 1, ?2, ?3, ?4)",
        params![
            id,
            crate::history::FIRST_LABEL,
            encode_setting(&info.setting)?,
            t
        ],
    )?;
    db.execute("UPDATE scans SET history_seq = 1 WHERE id = ?1", [id])?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flexdrum_imaging::settings::ImageCorrection;

    #[test]
    fn gray_mode_thumbnails_are_gray() {
        // A slightly green 8-bit thumbnail, as FlexColor stores one for a B&W scan.
        let rgb: Vec<u8> = [120u8, 130, 112].repeat(40 * 30);
        let scan = ScanSize::new(4000, 3000, 2540.0);
        let bw = ImageSetting::new("BW", ImageCorrection::bw_negative());
        let t = Thumb::from_rgb8(40, 30, &rgb, Some((&bw, scan))).unwrap();
        assert!(
            t.rgb
                .as_chunks::<3>()
                .0
                .iter()
                .all(|p| p[0] == p[1] && p[1] == p[2])
        );
        let mut color = ImageSetting::new("C", ImageCorrection::color_negative());
        let t = Thumb::from_rgb8(40, 30, &rgb, Some((&color, scan))).unwrap();
        assert_ne!(t.rgb[0], t.rgb[1]);
        assert!(scan.set_crop(&mut color, (1000, 0, 2000, 3000)));
        let t = Thumb::from_rgb8(40, 30, &rgb, Some((&color, scan))).unwrap();
        assert_eq!((t.width, t.height), (20, 30), "cut to the scan's crop");
    }
}
