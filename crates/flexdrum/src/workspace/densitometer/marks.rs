//! The densitometer's marks (points, area and set film base): each picture has its own. The
//! marks of a picture with a file, and the sample size, are kept in `densitometer.json` in the
//! config folder, so they are there again when the picture opens again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use flexdrum_imaging::density::Reading;
use serde::{Deserialize, Serialize};

use super::{DEFAULT_SIZE, Rect, SIZES};
use crate::doc::Kind;
use crate::workspace::Doc;
use crate::workspace::prefs::config_dir;

/// Pictures whose marks are kept.
const MAX_KEPT: usize = 200;

/// What the user placed on one picture. Points and areas are in film space (0..1 of the
/// document in film orientation), so they stay on the same film when the view turns.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(in crate::workspace) struct Marks {
    pub points: Vec<(f32, f32)>,
    /// x, y, w, h.
    pub area: Option<Rect>,
    /// Film base per channel set from a spot; None estimates it from the picture.
    pub base: Option<[Reading; 3]>,
}

static NONE: Marks = Marks {
    points: Vec::new(),
    area: None,
    base: None,
};

/// The picture kept marks belong to: its file, and for a virtual copy its id in the Library.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Key {
    path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    copy: Option<i64>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// Index into `SIZES`.
    size: usize,
    /// Newest first.
    pictures: Vec<(Key, Marks)>,
}

impl Default for Kept {
    fn default() -> Self {
        Kept {
            size: DEFAULT_SIZE,
            pictures: Vec::new(),
        }
    }
}

impl Kept {
    fn read(file: &Path) -> Kept {
        let mut k: Kept = std::fs::read(file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        k.size = k.size.min(SIZES.len() - 1);
        k
    }

    fn get(&self, key: &Key) -> Option<&Marks> {
        self.pictures.iter().find(|(k, _)| k == key).map(|(_, m)| m)
    }

    /// Puts a picture's marks first; one with none is left out.
    fn put(&mut self, key: Key, marks: &Marks) {
        self.pictures.retain(|(k, _)| *k != key);
        if *marks != NONE {
            self.pictures.insert(0, (key, marks.clone()));
            self.pictures.truncate(MAX_KEPT);
        }
    }
}

/// None for a path that is not UTF-8, which JSON cannot hold.
fn file_key(path: &Path, copy: Option<i64>) -> Option<Key> {
    path.to_str()?;
    Some(Key {
        path: std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()),
        copy,
    })
}

pub(super) struct Store {
    kept: Kept,
    /// The marks changed or read since the start, by document id.
    open: HashMap<u64, Marks>,
    /// The Library ids of open virtual copies: a copy has its own marks on the same file.
    copies: HashMap<u64, i64>,
}

impl Store {
    pub fn load() -> Store {
        Store {
            kept: Kept::read(&config_dir().densitometer()),
            open: HashMap::new(),
            copies: HashMap::new(),
        }
    }

    fn key(&self, d: &Doc) -> Option<Key> {
        let Kind::Scan { path: Some(path) } = d.kind() else {
            return None;
        };
        file_key(path, self.copies.get(&d.id).copied())
    }

    pub fn get(&self, d: &Doc) -> &Marks {
        self.open
            .get(&d.id)
            .or_else(|| self.kept.get(&self.key(d)?))
            .unwrap_or(&NONE)
    }

    pub fn get_mut(&mut self, d: &Doc) -> &mut Marks {
        let now = self.get(d).clone();
        self.open.entry(d.id).or_insert(now)
    }

    pub fn is_copy(&mut self, doc: u64, scan: i64) {
        self.copies.insert(doc, scan);
    }

    pub fn size(&self) -> usize {
        self.kept.size
    }

    pub fn set_size(&mut self, size: usize) {
        self.kept.size = size;
        self.write();
    }

    /// Keeps the marks of `d` in the file. A picture with no file yet has them until it closes,
    /// or until it is saved.
    pub fn keep(&mut self, d: &Doc) {
        let (Some(key), Some(marks)) = (self.key(d), self.open.get(&d.id)) else {
            return;
        };
        if self.kept.get(&key).unwrap_or(&NONE) != marks {
            self.kept.put(key, marks);
            self.write();
        }
    }

    /// Keeps the marks of `d` with the file it was just written to. A file that is not its own
    /// (a saved preview, a copy saved elsewhere) gets them too, in place of any it had.
    pub fn keep_at(&mut self, d: &Doc, path: &Path) {
        self.keep(d);
        if self.copy_to(d, path) {
            self.write();
        }
    }

    /// Gives the marks of `d` to another file; false when that changes nothing.
    fn copy_to(&mut self, d: &Doc, path: &Path) -> bool {
        let own = self.key(d);
        let Some(key) =
            file_key(path, None).filter(|key| own.is_none_or(|own| own.path != key.path))
        else {
            return false;
        };
        let marks = self.get(d).clone();
        let changed = self.kept.get(&key).unwrap_or(&NONE) != &marks;
        if changed {
            self.kept.put(key, &marks);
        }
        changed
    }

    fn write(&self) {
        let _ = std::fs::create_dir_all(config_dir().root());
        if let Ok(j) = serde_json::to_vec(&self.kept) {
            let _ = std::fs::write(config_dir().densitometer(), j);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(path: &str, copy: Option<i64>) -> Key {
        Key {
            path: path.into(),
            copy,
        }
    }

    fn at(x: f32) -> Marks {
        Marks {
            points: vec![(x, 0.5)],
            ..Marks::default()
        }
    }

    #[test]
    fn each_picture_and_copy_keeps_its_own_marks() {
        let mut k = Kept::default();
        k.put(key("a.fff", None), &at(0.1));
        k.put(key("a.fff", Some(7)), &at(0.2));
        k.put(key("b.fff", None), &at(0.3));
        assert_eq!(k.get(&key("a.fff", None)), Some(&at(0.1)));
        assert_eq!(k.get(&key("a.fff", Some(7))), Some(&at(0.2)));
        assert_eq!(k.get(&key("c.fff", None)), None);
        // Marks taken off again leave nothing behind.
        k.put(key("a.fff", None), &Marks::default());
        assert_eq!(k.get(&key("a.fff", None)), None);
        assert_eq!(k.pictures.len(), 2);
    }

    #[test]
    fn a_file_saved_elsewhere_gets_the_marks() {
        use flexdrum_imaging::document::DateTime;
        use flexdrum_imaging::image::Image;
        use flexdrum_imaging::workflow::{Film, ScanDetails, default_setting, document_from_scan};
        let doc = document_from_scan(
            Image::new(2, 2),
            &ScanDetails::default(),
            default_setting(Film::ColorNegative),
            DateTime::from_unix(0),
        );
        let own = Path::new("/scans/own.fff");
        let kind = Kind::Scan {
            path: Some(own.into()),
        };
        let view = std::sync::Arc::new(Image::new(2, 2));
        let d = Doc::with_view(1, "own".into(), kind, doc, view);
        let mut s = Store {
            kept: Kept::default(),
            open: HashMap::from([(1, at(0.1))]),
            copies: HashMap::new(),
        };
        let saved = Path::new("/scans/saved.fff");
        assert!(s.copy_to(&d, saved));
        assert_eq!(s.kept.get(&file_key(saved, None).unwrap()), Some(&at(0.1)));
        assert!(!s.copy_to(&d, saved));
        assert!(!s.copy_to(&d, own));
    }

    #[test]
    fn the_oldest_pictures_go_first() {
        let mut k = Kept::default();
        for n in 0..=MAX_KEPT {
            k.put(key(&format!("{n}.fff"), None), &at(0.1));
        }
        assert_eq!(k.pictures.len(), MAX_KEPT);
        assert_eq!(k.get(&key("0.fff", None)), None);
    }

    #[test]
    fn the_file_reads_back_and_a_bad_one_is_ignored() {
        let mut k = Kept {
            size: 1,
            ..Kept::default()
        };
        k.put(key("a.fff", Some(3)), &at(0.25));
        let back: Kept = serde_json::from_slice(&serde_json::to_vec(&k).unwrap()).unwrap();
        assert_eq!(back, k);
        assert_eq!(
            Kept::read(Path::new("/no/such/densitometer.json")),
            Kept::default()
        );
    }
}
