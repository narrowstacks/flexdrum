//! What a scan needs to show, made once: its working copy (the view every edit renders) and its
//! focus measurements. Both need the whole scan, so they are made in one go when a scan lands
//! ([`land`]) and kept in the cache folder ([`flexdrum_library::Cache`]) keyed by the scan data
//! hash the library keeps for the file. Opening a scan whose entry is there ([`open`]) reads a
//! few tags and the entry, and leaves the full pixels in the file until something asks for them
//! ([`flexdrum_imaging::document::ScanDocument::image`]).
//!
//! An entry is trusted only under its key: the library knows the hash only for the file as it
//! was hashed (same size and modification time), the key carries the working size and the
//! format version, and an entry that does not decode, or whose view does not fit the scan's
//! size, is a miss (and is removed). The film sample and the raw histogram are not stored: they
//! come from the view in milliseconds.

use std::path::Path;
use std::sync::Arc;

use flexdrum_acquisition::finish::size_cm;
use flexdrum_acquisition::{FramePlan, ScanLook, finish_scan};
use flexdrum_imaging::document::{DateTime, ScanDocument};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::sharpness::{FocusMap, Peaks};
use flexdrum_imaging::workflow::{self, ScanDetails};
use flexdrum_library::{Cache, Library};

use crate::render::Focus;

/// Cache kinds: one entry of each per scan and working size.
const VIEW: &str = "view";
const FOCUS: &str = "focus";
/// Bumped whenever what an entry holds or how it is made changes.
const VERSION: u8 = 1;

/// What [`land`] and [`open`] make of a scan.
pub struct Shown {
    pub doc: ScanDocument,
    /// The working copy, `view_side` pixels on its long side.
    pub view: Arc<Image>,
    /// Focus measurements, when made (always on landing) or found in the cache.
    pub focus: Option<Arc<Focus>>,
    /// `view` is only the small preview stored in the file ([`open_quick`]): the real one is to be
    /// made from the full pixels.
    pub quick: bool,
}

/// A received scan, finished: its view, its setting fitted on the view (not the full scan), its
/// focus measured and its document built. Reads the full scan twice (the view's downscale and
/// the focus map), where it used to read it four times.
pub fn land(
    image: Image,
    details: &ScanDetails,
    look: ScanLook,
    plan: &FramePlan,
    now: DateTime,
    view_side: usize,
) -> Shown {
    let view = image.downscale(view_side);
    let setting = look.fit(&view, size_cm(&image, details.dpi as f32));
    let focus = Focus::measure(&image, &view);
    let doc = finish_scan(image, details, ScanLook::Fitted(setting), Some(plan), now);
    Shown {
        doc,
        view: Arc::new(view),
        focus: Some(Arc::new(focus)),
        quick: false,
    }
}

/// The library (which knows each file's scan data hash) and the cache folder, together: where
/// a scan's derived data is kept.
#[derive(Clone)]
pub struct Store {
    lib: Arc<Library>,
    cache: Arc<Cache>,
}

impl Store {
    pub fn new(lib: Arc<Library>, cache: Arc<Cache>) -> Store {
        Store { lib, cache }
    }

    /// Keeps the view (and the focus measurements, when given) of the scan at `path`, once the
    /// library has hashed the file; an entry already there is not written again. Does nothing
    /// for a file the library does not know as it is now.
    pub fn keep(&self, path: &Path, view_side: usize, view: &Image, focus: Option<&Focus>) {
        let Some(key) = self.key(path, view_side) else {
            return;
        };
        let put = |kind: &str, bytes: &dyn Fn() -> Vec<u8>| {
            if self.cache.contains(kind, &key) {
                return;
            }
            if let Err(e) = self.cache.put(kind, &key, &bytes()) {
                log::info!("scan cache: {kind} of {} not kept: {e}", path.display());
            }
        };
        put(VIEW, &|| encode_view(view));
        if let Some(f) = focus {
            put(FOCUS, &|| encode_focus(f));
        }
    }

    /// The scan at `path` from its entry, with its pixels left in the file; None without one.
    fn open(&self, path: &Path, view_side: usize) -> Option<Shown> {
        let key = self.key(path, view_side)?;
        let doc = ScanDocument::open_unloaded(path).ok()?;
        let view = self.view(&key, &doc, view_side)?;
        let focus = self.focus(&key, &doc, &view);
        Some(Shown {
            doc,
            view: Arc::new(view),
            focus,
            quick: false,
        })
    }

    fn key(&self, path: &Path, view_side: usize) -> Option<String> {
        let hash = self.lib.scan_data_hash(path)?;
        Some(format!("{hash}-{view_side}-v{VERSION}"))
    }

    /// The cached view of `doc`, when it reads back whole with the size the scan's view has.
    fn view(&self, key: &str, doc: &ScanDocument, view_side: usize) -> Option<Image> {
        let bytes = self.cache.get(VIEW, key)?;
        let long = doc.image.width().max(doc.image.height()).min(view_side);
        let view = decode_view(&bytes).filter(|v| v.width.max(v.height) == long);
        if view.is_none() {
            self.cache.remove(VIEW, key);
        }
        view
    }

    fn focus(&self, key: &str, doc: &ScanDocument, view: &Image) -> Option<Arc<Focus>> {
        let bytes = self.cache.get(FOCUS, key)?;
        let size = (doc.image.width(), doc.image.height());
        let focus = decode_focus(&bytes, size)
            .filter(|f| (f.peaks.width, f.peaks.height) == (view.width, view.height));
        if focus.is_none() {
            self.cache.remove(FOCUS, key);
        }
        focus.map(Arc::new)
    }
}

/// Opens the scan at `path` (a 3F, or a TIFF of scan data). With its entry in `store`, only the
/// tags and the entry are read and the pixels stay in the file; otherwise the whole file is
/// read and the view made from it.
pub fn open(
    path: &Path,
    store: Option<&Store>,
    view_side: usize,
) -> flexdrum_imaging::Result<Shown> {
    if let Some(shown) = store.and_then(|s| s.open(path, view_side)) {
        return Ok(shown);
    }
    let doc = workflow::open_scan_file(path)?;
    let view = Arc::new(doc.image.load()?.downscale(view_side));
    Ok(Shown {
        doc,
        view,
        focus: None,
        quick: false,
    })
}

/// [`open`] for the window, which wants a picture at once: a 3F with no entry in `store` opens
/// with the small linear preview in the file as its view (`Shown::quick`) and its pixels left in
/// the file, which takes milliseconds however large the scan is. The caller then loads the pixels
/// and makes the real view. Files without such a preview open as [`open`] opens them.
pub fn open_quick(
    path: &Path,
    store: Option<&Store>,
    view_side: usize,
) -> flexdrum_imaging::Result<Shown> {
    if let Some(shown) = store.and_then(|s| s.open(path, view_side)) {
        return Ok(shown);
    }
    if let Ok(doc) = ScanDocument::open_unloaded(path)
        && let Ok(view) = ScanDocument::read_linear_preview(path)
        && stands_in(&view, &doc, view_side)
    {
        return Ok(Shown {
            doc,
            view: Arc::new(view),
            focus: None,
            quick: true,
        });
    }
    open(path, None, view_side)
}

/// Whether the stored preview is a copy of the whole scan (its shape, to a pixel of rounding), and
/// smaller than the view that takes its place.
fn stands_in(preview: &Image, doc: &ScanDocument, view_side: usize) -> bool {
    let (w, h) = (doc.image.width(), doc.image.height());
    let long = preview.width.max(preview.height);
    let off = (preview.width * h).abs_diff(preview.height * w);
    long >= MIN_PREVIEW_SIDE && long < w.max(h).min(view_side) && off <= w.max(h)
}

/// The smallest stored preview worth showing, on its long side: FlexColor's are 400 or more.
const MIN_PREVIEW_SIDE: usize = 300;

/// What every entry starts with: a tag and the format version.
const HEADER: [u8; 8] = [b'F', b'D', b's', b'c', VERSION, 0, 0, 0];

fn encode_view(v: &Image) -> Vec<u8> {
    [HEADER.as_slice(), &v.to_bytes()].concat()
}

fn decode_view(bytes: &[u8]) -> Option<Image> {
    Image::from_bytes(bytes.strip_prefix(&HEADER)?)
}

fn encode_focus(f: &Focus) -> Vec<u8> {
    let mut out = HEADER.to_vec();
    f.map.to_bytes(&mut out);
    f.peaks.to_bytes(&mut out);
    out
}

/// The focus measurements of a scan of `size` pixels.
fn decode_focus(bytes: &[u8], size: (usize, usize)) -> Option<Focus> {
    let mut b = bytes.strip_prefix(&HEADER)?;
    let map = FocusMap::from_bytes(&mut b)?;
    let peaks = Peaks::from_bytes(&mut b)?;
    b.is_empty().then(|| Focus {
        soft: map.check(),
        map,
        peaks,
        size,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use flexdrum_imaging::ScanDocumentExt;
    use flexdrum_imaging::develop::Film;
    use flexdrum_imaging::document::Flavor;
    use flexdrum_library::fixtures;

    const SIDE: usize = 96;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("flexdrum-scan-cache-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A saved fixture scan, a library and a cache folder, all under a temp folder.
    fn setup(tag: &str) -> (std::path::PathBuf, Arc<Library>, Arc<Cache>, Store) {
        let dir = temp_dir(tag);
        let path = dir.join("scan.fff");
        fixtures::scan(3, Film::ColorNegative)
            .save(&path, Flavor::Flexdrum)
            .unwrap();
        let lib = Arc::new(Library::open_in_memory().unwrap());
        let cache = Arc::new(Cache::new(dir.join("Cache"), 1 << 30));
        let store = Store::new(lib.clone(), cache.clone());
        (path, lib, cache, store)
    }

    #[test]
    fn a_second_open_reads_the_cache_and_matches_a_cold_open() {
        let (path, lib, cache, store) = setup("reopen");
        let cold = open(&path, Some(&store), SIDE).unwrap();
        let full = cold
            .doc
            .image
            .resident()
            .expect("a cold open reads the pixels")
            .clone();
        assert!(cold.focus.is_none());
        let focus = Focus::measure(&full, &cold.view);
        // Before the library knows the file there is no key: nothing is kept.
        store.keep(&path, SIDE, &cold.view, Some(&focus));
        assert_eq!(
            std::fs::read_dir(path.with_file_name("Cache")).map_or(0, |d| d.count()),
            0
        );
        lib.register_file(&path, 0, None).unwrap();
        store.keep(&path, SIDE, &cold.view, Some(&focus));
        let key = store.key(&path, SIDE).unwrap();
        assert!(cache.contains(VIEW, &key) && cache.contains(FOCUS, &key));

        let warm = open(&path, Some(&store), SIDE).unwrap();
        assert!(
            warm.doc.image.resident().is_none(),
            "pixels stay in the file"
        );
        assert_eq!(*warm.view, *cold.view);
        let f = warm.focus.expect("focus from the cache");
        assert_eq!(
            (&f.map, &f.peaks, f.soft, f.size),
            (&focus.map, &focus.peaks, focus.soft, focus.size)
        );
        assert_eq!(warm.doc.current(), cold.doc.current());
        assert_eq!(
            (
                warm.doc.image.width(),
                warm.doc.image.height(),
                warm.doc.dpi
            ),
            (
                cold.doc.image.width(),
                cold.doc.image.height(),
                cold.doc.dpi
            )
        );
        // The raw histogram is counted from the view, so it is the same too.
        assert_eq!(
            crate::render::Histogram::of(&warm.view, false).channels,
            crate::render::Histogram::of(&cold.view, false).channels
        );
        // The full pixels read back exactly when asked for.
        assert_eq!(*warm.doc.image.load().unwrap(), *full);
        // Another working size is another entry.
        assert!(
            open(&path, Some(&store), SIDE / 2)
                .unwrap()
                .doc
                .image
                .resident()
                .is_some()
        );
    }

    #[test]
    fn a_first_open_shows_the_stored_preview_and_leaves_the_pixels() {
        let (path, lib, _cache, store) = setup("quick");
        // As small as they are, the fixtures have no preview worth showing.
        let small = open_quick(&path, Some(&store), SIDE).unwrap();
        assert!(!small.quick && small.doc.image.resident().is_some());

        let mut img = Image::new(1500, 1200);
        for (i, v) in img.data.iter_mut().enumerate() {
            *v = (i % 1500 * 8) as u16;
        }
        let mut doc = fixtures::scan(3, Film::ColorNegative);
        doc.image = img.into();
        doc.save(&path, Flavor::Flexdrum).unwrap();
        let side = 1400;
        let quick = open_quick(&path, Some(&store), side).unwrap();
        assert!(quick.quick && quick.doc.image.resident().is_none());
        assert_eq!((quick.view.width, quick.view.height), (1024, 819));

        // Once its view is kept, that one opens.
        lib.register_file(&path, 0, None).unwrap();
        let view = quick.doc.image.load().unwrap().downscale(side);
        store.keep(&path, side, &view, None);
        let kept = open_quick(&path, Some(&store), side).unwrap();
        assert!(!kept.quick && kept.doc.image.resident().is_none());
        assert_eq!(*kept.view, view);
    }

    #[test]
    fn a_changed_file_misses_and_its_old_pixels_are_not_read() {
        let (path, lib, _cache, store) = setup("changed");
        lib.register_file(&path, 0, None).unwrap();
        let cold = open(&path, Some(&store), SIDE).unwrap();
        store.keep(&path, SIDE, &cold.view, None);
        let warm = open(&path, Some(&store), SIDE).unwrap();
        assert!(warm.doc.image.resident().is_none());
        // Other pixels in the same file (a second later, for the modification time).
        std::thread::sleep(std::time::Duration::from_millis(1100));
        fixtures::scan(9, Film::ColorNegative)
            .save(&path, Flavor::Flexdrum)
            .unwrap();
        let again = open(&path, Some(&store), SIDE).unwrap();
        assert!(
            again.doc.image.resident().is_some(),
            "a changed file is read whole"
        );
        assert_ne!(*again.view, *cold.view);
        // The handle from before the change refuses the new file.
        assert!(matches!(
            warm.doc.image.load(),
            Err(flexdrum_imaging::Error::Changed(_))
        ));
    }

    #[test]
    fn a_bad_entry_is_a_miss_and_goes_away() {
        let (path, lib, cache, store) = setup("bad");
        lib.register_file(&path, 0, None).unwrap();
        let cold = open(&path, Some(&store), SIDE).unwrap();
        store.keep(&path, SIDE, &cold.view, None);
        let key = store.key(&path, SIDE).unwrap();
        cache.put(VIEW, &key, b"FDsc not a view").unwrap();
        assert!(
            open(&path, Some(&store), SIDE)
                .unwrap()
                .doc
                .image
                .resident()
                .is_some()
        );
        assert!(!cache.contains(VIEW, &key));
    }

    /// A 6x17 scan's pixels at 6400 ppi (7992 x 22299, 1069 MB), for the benches.
    fn six_by_seventeen() -> Image {
        let (w, h) = (7992usize, 22299usize);
        let mut img = Image::new(w, h);
        for (i, px) in img.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (x, y) = (i % w, i / w);
            let v = 2000 + ((x * 7 + y * 3) % 12000) as u16;
            px.copy_from_slice(&[v, v - 500, v - 1000]);
        }
        img
    }

    /// A 6x17 scan landing as the app lands one: land, save the 3F, add it to the library.
    /// `cargo test -p flexdrum --lib scan_cache::tests::land_a_6x17 -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn land_a_6x17() {
        use std::time::Instant;
        let dir = temp_dir("land");
        let path = dir.join("6x17.fff");
        let lib = Library::open(&dir.join("library.sqlite")).unwrap();
        let details = ScanDetails {
            dpi: 6400.0,
            ..Default::default()
        };
        let look = ScanLook::Own {
            film: Film::ColorNegative,
            engine: flexdrum_imaging::develop::EngineKind::Print,
            setup: None,
        };
        let t = Instant::now();
        let shown = land(
            six_by_seventeen(),
            &details,
            look,
            &FramePlan::default(),
            DateTime::from_unix(0),
            crate::performance::Performance::default().working_side(),
        );
        let landed = t.elapsed();
        let t = Instant::now();
        let hashes = shown.doc.save(&path, Flavor::Flexdrum).unwrap();
        let saved = t.elapsed();
        let t = Instant::now();
        lib.register_file(&path, 0, Some(&hashes)).unwrap();
        let registered = t.elapsed();
        println!(
            "6x17 landing: land {landed:?}, save {saved:?}, library {registered:?}, \
             save + library {:?}",
            saved + registered
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Cold against cached reopen of a 6x17 scan (7992 x 22299, 1069 MB of pixels):
    /// `cargo test -p flexdrum scan_cache::tests::reopen_a_6x17 -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn reopen_a_6x17_cold_and_cached() {
        use std::time::Instant;
        let dir = temp_dir("bench");
        let path = dir.join("6x17.fff");
        let img = six_by_seventeen();
        let meta = flexdrum_imaging::document::flexdrum_metadata(
            6400.0,
            flexdrum_imaging::document::SOFTWARE,
        );
        let source = flexdrum_imaging::document::SourceInfo::scanner_848(
            6400.0,
            3,
            2.0,
            "SIM",
            flexdrum_imaging::document::SOFTWARE,
        );
        let setting = workflow::default_setting(Film::ColorNegative);
        ScanDocument::new(img, 6400.0, setting, meta, source)
            .save(&path, Flavor::Flexdrum)
            .unwrap();
        let lib = Arc::new(Library::open(&dir.join("library.sqlite")).unwrap());
        let store = Store::new(
            lib.clone(),
            Arc::new(Cache::new(dir.join("Cache"), 4 << 30)),
        );
        let mb = |b: Option<u64>| b.map_or(-1.0, |b| b as f64 / 1e6);
        let side = crate::performance::Performance::default().working_side();

        let base = crate::platform::resident_memory();
        let t = Instant::now();
        let cold = open(&path, Some(&store), side).unwrap();
        let cold_time = t.elapsed();
        let cold_mem = crate::platform::resident_memory();
        lib.register_file(&path, 0, None).unwrap();
        let focus = Focus::measure(cold.doc.image.resident().unwrap(), &cold.view);
        store.keep(&path, side, &cold.view, Some(&focus));
        let cold_view = cold.view.clone();
        drop(cold);

        let before = crate::platform::resident_memory();
        let t = Instant::now();
        let warm = open(&path, Some(&store), side).unwrap();
        let warm_time = t.elapsed();
        let warm_mem = crate::platform::resident_memory();
        assert!(warm.doc.image.resident().is_none() && warm.focus.is_some());
        assert_eq!(*warm.view, *cold_view);
        println!(
            "6x17 reopen: cold {cold_time:?} (resident {:.0} -> {:.0} MB), cached {warm_time:?} \
             (resident {:.0} -> {:.0} MB), file {:.0} MB",
            mb(base),
            mb(cold_mem),
            mb(before),
            mb(warm_mem),
            std::fs::metadata(&path).unwrap().len() as f64 / 1e6
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn landing_fits_on_the_view_and_measures_focus_once() {
        let doc = fixtures::scan(5, Film::ColorNegative);
        let image = doc.image.load().unwrap();
        let details = flexdrum_imaging::workflow::ScanDetails {
            dpi: doc.dpi,
            ..Default::default()
        };
        let look = ScanLook::Own {
            film: Film::ColorNegative,
            engine: flexdrum_imaging::develop::EngineKind::Print,
            setup: None,
        };
        let shown = land(
            (*image).clone(),
            &details,
            look.clone(),
            &FramePlan::default(),
            DateTime::from_unix(0),
            SIDE,
        );
        assert_eq!(shown.view.width.max(shown.view.height), SIDE);
        let view = image.downscale(SIDE);
        assert_eq!(*shown.view, view);
        let fitted = look.fit(&view, size_cm(&image, doc.dpi as f32));
        assert_eq!(shown.doc.current().correction, fitted.correction);
        assert_eq!(shown.focus.unwrap().size, (image.width, image.height));
    }
}
