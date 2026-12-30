//! Round-trip editing (docs/roadmap/round-trip-editing.md): finding the source scan an export
//! names, and remembering what Flexdrum wrote so an update can tell its own file from one
//! retouched in another editor.

use std::path::{Path, PathBuf};

use flexdrum_imaging::document::{ENCODING_SQRT16, ScanDocument};
use flexdrum_imaging::roundtrip::{Render, SourceRef, pixel_hash};
use rusqlite::{OptionalExtension, params};

use crate::scans::ScanRow;
use crate::{Library, Result, is_scan_file, now};

/// Where an export's source scan is.
#[derive(Clone, Debug, PartialEq)]
pub enum SourceLookup {
    /// A scan in the library (the file may still be offline: see `ScanRow::missing`).
    Found(Box<ScanRow>),
    /// Not in the library, but the file is at the recorded path.
    Unregistered(PathBuf),
    /// Not found, and the file where it was holds another scan now.
    Different(PathBuf),
    /// Neither: an archive drive that is not mounted, or a moved file.
    Missing,
}

/// What the library knows of an export file it wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportRecord {
    pub path: PathBuf,
    pub scan: Option<i64>,
    /// [`pixel_hash`] of the file as Flexdrum wrote it.
    pub pixel_hash: String,
    /// The export choices as JSON (`roundtrip::Render`).
    pub render: String,
    pub exported: i64,
}

/// Whether an export is still the file Flexdrum wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportState {
    /// The image data is as Flexdrum wrote it (metadata may differ).
    Unchanged,
    /// The image data differs: edited in another program.
    EditedOutside,
    /// The library has no record of writing it (another machine, a reset library).
    Unknown,
    /// The file is not there.
    Missing,
}

/// Whether the file at `path` is the scan an export was made from: the same file, or the same scan
/// data with other settings. None when nobody can tell: an export from Flexdrum up to 0.1.2 has no
/// hash of the scan data (then `lib` can say yes when it has the recorded file on record), and a
/// scan saved in the other flavor has its pixels encoded in another way. An export with no recorded
/// hash has nothing to compare, so any file passes. Reads the whole file.
pub fn same_scan(lib: Option<&Library>, src: &SourceRef, path: &Path) -> Result<Option<bool>> {
    if src.hash.is_none() && src.data.is_none() {
        return Ok(Some(true));
    }
    let size = std::fs::metadata(path)?.len();
    let now = crate::fixity::hashes(path, size, None)?;
    if src.hash.as_ref() == Some(&now.content) {
        return Ok(Some(true));
    }
    let want = match (&src.data, &src.hash, lib) {
        (Some(d), ..) => Some(d.clone()),
        (None, Some(h), Some(l)) => l.scan_data_of_content(h)?,
        _ => None,
    };
    if want.is_some() && want == now.scan_data {
        return Ok(Some(true));
    }
    Ok((src.data.is_some() && encoding_of(path) == src.encoding).then_some(false))
}

/// How the 3F at `path` stores its pixels: see [`SourceRef::encoding`]. Reads a few tags.
fn encoding_of(path: &Path) -> Option<String> {
    let doc = ScanDocument::open_unloaded(path).ok()?;
    let ours = (doc.settings.metadata.as_ref()).is_some_and(|m| m.encoding == ENCODING_SQRT16);
    Some(if ours { ENCODING_SQRT16 } else { "gamma2" }.to_string())
}

/// Finds the scan an export was made from: in `lib` ([`Library::find_source`]), or with no library
/// at its recorded path.
pub fn find_source(lib: Option<&Library>, src: &SourceRef) -> Result<SourceLookup> {
    match lib {
        Some(l) => l.find_source(src),
        None if !src.path.is_file() => Ok(SourceLookup::Missing),
        None if is_other_scan(None, src, &src.path) => {
            Ok(SourceLookup::Different(src.path.clone()))
        }
        None => Ok(SourceLookup::Unregistered(src.path.clone())),
    }
}

/// Whether the file at `path` is known to hold another scan than `src` ([`same_scan`]). A file that
/// cannot be read says so when it is opened, so it does not count. Reads the file only when `lib` does not know it as it is now.
fn is_other_scan(lib: Option<&Library>, src: &SourceRef, path: &Path) -> bool {
    let Some(want) = &src.data else {
        return false;
    };
    match lib.and_then(|l| l.scan_data_hash(path)) {
        Some(now) => now != *want && encoding_of(path) == src.encoding,
        None => same_scan(lib, src, path).is_ok_and(|same| same == Some(false)),
    }
}

impl Library {
    /// The reference to put into an export of `scan`: its id, its file's hashes and path.
    pub fn source_ref(&self, scan: i64) -> Result<Option<SourceRef>> {
        let Some(row) = self.scan(scan)? else {
            return Ok(None);
        };
        let (hash, data) = self.file_hashes(row.file_id)?;
        Ok(Some(SourceRef {
            scan: Some(scan),
            hash,
            data,
            encoding: encoding_of(&row.path),
            path: row.path,
        }))
    }

    /// The content hash and the scan data hash on record for a file.
    fn file_hashes(&self, file: i64) -> Result<(Option<String>, Option<String>)> {
        Ok(self
            .db()
            .query_row(
                "SELECT content_hash, scan_data_hash FROM files WHERE id = ?1",
                [file],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .unwrap_or_default())
    }

    /// Finds the scan an export was made from: by id (when one of the file's hashes or its path
    /// agrees, since ids differ between libraries), then by content hash, by scan data hash, and by
    /// path. A file that holds another scan now is passed over.
    pub fn find_source(&self, src: &SourceRef) -> Result<SourceLookup> {
        let mut other = None;
        let mut take = |row: Option<ScanRow>| {
            let row = row.filter(|r| other.as_ref() != Some(&r.path))?;
            if row.path.is_file() && is_other_scan(Some(self), src, &row.path) {
                other.get_or_insert(row.path);
                return None;
            }
            Some(SourceLookup::Found(Box::new(row)))
        };
        if let Some(id) = src.scan
            && let Some(row) = self.scan(id)?
        {
            let (hash, data) = self.file_hashes(row.file_id)?;
            let agrees = (src.hash.is_some() && hash == src.hash)
                || (src.data.is_some() && data == src.data)
                || same_path(&row.path, &src.path);
            if let Some(found) = take(agrees.then_some(row)) {
                return Ok(found);
            }
        }
        for (column, hash) in [("content_hash", &src.hash), ("scan_data_hash", &src.data)] {
            let Some(h) = hash else { continue };
            // Each of them: the first can be a file that another scan was saved over.
            let ids: Vec<i64> = self
                .db()
                .prepare(&format!(
                    "SELECT s.id FROM scans s JOIN files f ON f.id = s.file_id
                     WHERE f.{column} = ?1 AND s.copy_of IS NULL
                     ORDER BY f.missing, f.path != ?2, s.id"
                ))?
                .query_map(params![h, src.path.to_string_lossy()], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            for id in ids {
                if let Some(found) = take(self.scan(id)?) {
                    return Ok(found);
                }
            }
        }
        let canonical = crate::paths::try_canonical(&src.path).ok();
        for p in std::iter::once(&src.path).chain(canonical.as_ref()) {
            if let Some(found) = take(self.scan_at(p)?) {
                return Ok(found);
            }
        }
        if src.path.is_file() && is_scan_file(&src.path) {
            if !is_other_scan(Some(self), src, &src.path) {
                return Ok(SourceLookup::Unregistered(src.path.clone()));
            }
            other.get_or_insert(src.path.clone());
        }
        if let Some(p) = other {
            return Ok(SourceLookup::Different(p));
        }
        Ok(SourceLookup::Missing)
    }

    /// The hash of the scan data in the file with this content hash, when the library still has
    /// that exact file on record. A file that was replaced or saved since says nothing about it.
    fn scan_data_of_content(&self, content: &str) -> Result<Option<String>> {
        Ok(self
            .db()
            .query_row(
                "SELECT scan_data_hash FROM files
                 WHERE content_hash = ?1 AND scan_data_hash IS NOT NULL LIMIT 1",
                [content],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Records that Flexdrum wrote the export at `path`, with its image data hash and choices.
    pub fn record_export(
        &self,
        path: &Path,
        scan: Option<i64>,
        pixel_hash: &str,
        render: &Render,
    ) -> Result<()> {
        let render = serde_json::to_string(render)
            .map_err(|e| crate::Error::Other(format!("encoding the export choices: {e}")))?;
        let path = crate::paths::canonical(path);
        self.db().execute(
            "INSERT INTO exports(path, scan_id, pixel_hash, render, exported)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(path) DO UPDATE SET scan_id = ?2, pixel_hash = ?3, render = ?4,
                                             exported = ?5",
            params![path.to_string_lossy(), scan, pixel_hash, render, now()],
        )?;
        Ok(())
    }

    pub fn export_record(&self, path: &Path) -> Result<Option<ExportRecord>> {
        let path = crate::paths::canonical(path);
        Ok(self
            .db()
            .query_row(
                "SELECT path, scan_id, pixel_hash, render, exported FROM exports WHERE path = ?1",
                [path.to_string_lossy()],
                record,
            )
            .optional()?)
    }

    /// The exports recorded for a scan, newest first.
    pub fn exports_of(&self, scan: i64) -> Result<Vec<ExportRecord>> {
        let db = self.db();
        let mut st = db.prepare_cached(
            "SELECT path, scan_id, pixel_hash, render, exported FROM exports
             WHERE scan_id = ?1 ORDER BY exported DESC, path",
        )?;
        let rows = st.query_map([scan], record)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Compares the export at `path` with what was recorded when Flexdrum wrote it.
    pub fn export_state(&self, path: &Path) -> Result<ExportState> {
        if !path.is_file() {
            return Ok(ExportState::Missing);
        }
        let Some(rec) = self.export_record(path)? else {
            return Ok(ExportState::Unknown);
        };
        Ok(if pixel_hash(path)? == rec.pixel_hash {
            ExportState::Unchanged
        } else {
            ExportState::EditedOutside
        })
    }
}

/// What an export of the scan file at `path` records as its source: the library's id when the file
/// is in `lib`, its hashes and its path. The hashes are the library's when it knows the file as it
/// is now, else the whole file is read: another program can have replaced it.
pub fn source_ref_of(lib: Option<&Library>, path: &Path) -> SourceRef {
    let canonical = crate::paths::canonical(path);
    let known = lib.and_then(|l| {
        let row = l.scan_at(&canonical).ok()??;
        l.source_ref(row.id).ok()?
    });
    if let Some(r) = &known
        && r.data.is_some()
        && lib.and_then(|l| l.scan_data_hash(&canonical)) == r.data
    {
        return r.clone();
    }
    let hashes = std::fs::metadata(&canonical)
        .map_err(crate::Error::from)
        .and_then(|m| crate::fixity::hashes(&canonical, m.len(), None))
        .ok();
    SourceRef {
        scan: known.map(|r| r.scan).unwrap_or_default(),
        data: hashes.as_ref().and_then(|h| h.scan_data.clone()),
        hash: hashes.map(|h| h.content),
        encoding: encoding_of(&canonical),
        path: canonical,
    }
}

fn record(r: &rusqlite::Row<'_>) -> rusqlite::Result<ExportRecord> {
    Ok(ExportRecord {
        path: PathBuf::from(r.get::<_, String>(0)?),
        scan: r.get(1)?,
        pixel_hash: r.get(2)?,
        render: r.get(3)?,
        exported: r.get(4)?,
    })
}

fn same_path(a: &Path, b: &Path) -> bool {
    a == b
        || match (
            crate::paths::try_canonical(a),
            crate::paths::try_canonical(b),
        ) {
            (Ok(x), Ok(y)) => x == y,
            _ => false,
        }
}
