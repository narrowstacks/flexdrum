//! Creative looks: `.cube` 3D LUTs from other makers, laid over a finished Print or Flat picture.
//!
//! A setting names its LUT ([`CreativeLut`]: name, id, strength) and does not hold it, because a
//! table is megabytes. The files are kept in one folder ([`use_dir`], the config folder's `LUTs`),
//! copied there by [`add`] under a name that ends with the id, the start of the file's SHA-256. A
//! setting whose LUT is not on this computer renders without it; [`missing`] says so, and exports
//! refuse, so that nobody gets files without the look they chose.
//!
//! The LUT reads and gives display-encoded sRGB, what Print and Flat make. LUTs for a camera's log
//! picture expect other input and come out wrong; a `.cube` file does not say which kind it is.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::develop;
use crate::helpers::round14;
use crate::image::Image;
use crate::lut::{Interp, Lut};
use crate::pipeline::{self, Engine};
use crate::settings::ImageSetting;
use crate::{Error, Result};

/// The largest file [`add`] reads: a 129-point LUT, twice the largest size in common use.
const MAX_FILE: u64 = 96 << 20;

/// Hex digits of the file's SHA-256 in an id.
const ID_LEN: usize = 16;

/// The LUT of a setting. Stored under `FlexdrumLut`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct CreativeLut {
    /// The file's name without `.cube`, for people.
    pub name: String,
    /// Which table it is (see the module docs).
    pub id: String,
    /// How much of it applies, 0 to 1.
    pub amount: f32,
}

/// The files in the folder and the tables read from them, by id.
#[derive(Default)]
struct Store {
    dir: Option<PathBuf>,
    files: HashMap<String, PathBuf>,
    /// None for a file that cannot be read, so that it is not tried again for every render.
    tables: HashMap<String, Option<Arc<Lut>>>,
}

static STORE: LazyLock<Mutex<Store>> = LazyLock::new(Default::default);

fn id_of(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    hash.iter()
        .take(ID_LEN / 2)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The name and id in a kept file's name, `<name>-<id>.cube`.
fn split_name(path: &Path) -> Option<(String, String)> {
    if path.extension()? != "cube" {
        return None;
    }
    let (name, id) = path.file_stem()?.to_str()?.rsplit_once('-')?;
    let is_id = id.len() == ID_LEN && id.bytes().all(|b| b.is_ascii_hexdigit());
    is_id.then(|| (name.to_string(), id.to_string()))
}

fn parse(bytes: &[u8]) -> Result<Lut> {
    // Comments and titles come in any encoding.
    Lut::parse_cube(&String::from_utf8_lossy(bytes))
}

/// Keeps LUTs in `dir` from now on, and finds the ones already there.
pub fn use_dir(dir: &Path) {
    let files = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((split_name(&e.path())?.1, e.path())))
        .collect();
    let mut store = STORE.lock().unwrap();
    store.dir = Some(dir.into());
    store.files = files;
    store.tables.retain(|_, t| t.is_some());
}

/// Reads the `.cube` file at `path` and keeps a copy in the folder. The LUT at full strength.
pub fn add(path: &Path) -> Result<CreativeLut> {
    let size = std::fs::metadata(path)?.len();
    if size > MAX_FILE {
        return Err(Error::Format(format!(
            ".cube: {} MB is too large",
            size >> 20
        )));
    }
    let bytes = std::fs::read(path)?;
    let table = parse(&bytes)?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let lut = CreativeLut {
        name: stem.trim().to_string(),
        id: id_of(&bytes),
        amount: 1.0,
    };
    let to = {
        let store = STORE.lock().unwrap();
        let new = |d: &PathBuf| d.join(format!("{}-{}.cube", lut.name, lut.id));
        // One file per id: the kept one again, whatever its name.
        (store.files.get(&lut.id).cloned()).or_else(|| store.dir.as_ref().map(new))
    };
    // The kept copy may be gone or damaged since it was found.
    let whole = |p: &PathBuf| std::fs::read(p).is_ok_and(|b| b == bytes);
    if let Some(to) = to.as_ref().filter(|p| !whole(p)) {
        if let Some(dir) = to.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Whole or not at all: a file cut short would not match its id.
        let part = to.with_extension("part");
        std::fs::write(&part, &bytes)?;
        std::fs::rename(&part, to)?;
    }
    let mut store = STORE.lock().unwrap();
    if let Some(to) = to {
        store.files.insert(lut.id.clone(), to);
    }
    store.tables.insert(lut.id.clone(), Some(Arc::new(table)));
    Ok(lut)
}

/// The LUTs in the folder at full strength, by name.
pub fn available() -> Vec<CreativeLut> {
    let store = STORE.lock().unwrap();
    let mut all: Vec<CreativeLut> = store
        .files
        .values()
        .filter_map(|p| split_name(p))
        .map(|(name, id)| CreativeLut {
            name,
            id,
            amount: 1.0,
        })
        .collect();
    all.sort_by_cached_key(|l| (l.name.to_lowercase(), l.id.clone()));
    all
}

/// The table of the LUT `id`, read once; None when this computer does not have it.
fn table(id: &str) -> Option<Arc<Lut>> {
    let path = {
        let store = STORE.lock().unwrap();
        if let Some(t) = store.tables.get(id) {
            return t.clone();
        }
        store.files.get(id)?.clone()
    };
    let read = || -> Result<Lut> {
        let bytes = std::fs::read(&path)?;
        if id_of(&bytes) != id {
            return Err(Error::Changed(path.clone()));
        }
        parse(&bytes)
    };
    let table = read()
        .map_err(|e| log::warn!("{}: {e}", path.display()))
        .ok()
        .map(Arc::new);
    let mut store = STORE.lock().unwrap();
    store.tables.insert(id.into(), table.clone());
    table
}

/// Whether the LUT of a setting is at hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    /// The setting needs none, or its table is in memory.
    Ready,
    /// The file is there and not read yet: the next render with it reads megabytes.
    Unread,
    /// This computer does not have it, or its file is damaged.
    Missing,
}

/// Whether the LUT that `s` renders with is at hand. Reads no file: one that turns out to be
/// damaged counts as missing from the first render on.
pub fn presence(s: &ImageSetting) -> Presence {
    let Some(lut) = develop::creative_lut(s).filter(|l| l.amount > 0.0) else {
        return Presence::Ready;
    };
    let store = STORE.lock().unwrap();
    match store.tables.get(&lut.id) {
        Some(Some(_)) => Presence::Ready,
        None if store.files.contains_key(&lut.id) => Presence::Unread,
        _ => Presence::Missing,
    }
}

/// The LUT that `s` should render with and this computer does not have (see [`presence`]).
pub fn missing(s: &ImageSetting) -> Option<CreativeLut> {
    develop::creative_lut(s).filter(|_| presence(s) == Presence::Missing)
}

/// An error when `s` cannot render with its LUT, for exports.
pub(crate) fn require(s: &ImageSetting) -> Result<()> {
    let Some(lut) = develop::creative_lut(s).filter(|l| l.amount > 0.0) else {
        return Ok(());
    };
    match table(&lut.id) {
        Some(_) => Ok(()),
        None => Err(Error::Format(format!(
            "the LUT \"{}\" of this picture is not on this computer",
            lut.name
        ))),
    }
}

/// `engine` with the LUT of `s` over its result.
pub(crate) fn over(engine: Box<dyn Engine>, s: &ImageSetting) -> Box<dyn Engine> {
    let lut = develop::creative_lut(s).filter(|l| l.amount > 0.0);
    match lut.and_then(|l| Some((table(&l.id)?, l.amount.min(1.0)))) {
        Some((table, amount)) => Box::new(Graded {
            engine,
            table,
            amount,
        }),
        None => engine,
    }
}

/// An engine with a LUT over its result.
struct Graded {
    engine: Box<dyn Engine>,
    table: Arc<Lut>,
    amount: f32,
}

impl Engine for Graded {
    fn render(&self, linear: &Image) -> Image {
        let mut out = self.engine.render(linear);
        let rows = pipeline::band_rows(out.width, out.height);
        pipeline::par_bands(&mut out, rows, |_, band| {
            for px in band.as_chunks_mut::<3>().0 {
                let v = px.map(|v| f32::from(v.min(16383)) * (1.0 / 16383.0));
                let l = self.table.apply(v, Interp::Tetrahedral);
                for c in 0..3 {
                    let mixed = v[c] + (l[c] - v[c]) * self.amount;
                    px[c] = round14(mixed.clamp(0.0, 1.0) * 16383.0);
                }
            }
        });
        out
    }

    fn grayscale(&self) -> bool {
        self.engine.grayscale()
    }

    fn margin(&self) -> usize {
        self.engine.margin()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contact_sheet;
    use crate::develop::{EngineKind, Film};
    use crate::knobs::{KnobId, knob};
    use crate::workflow::default_setting;

    /// The folder is one per process: tests that add files take turns.
    static FOLDER: Mutex<()> = Mutex::new(());

    /// A LUT that swaps red and blue, in a file.
    fn swap_file(dir: &Path, name: &str, comment: &str) -> PathBuf {
        let mut text = format!("# {comment}\nLUT_3D_SIZE 2\n");
        for i in 0..8 {
            text += &format!("{} {} {}\n", i >> 2 & 1, i >> 1 & 1, i & 1);
        }
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    fn scan() -> Image {
        let data = (0..48 * 32)
            .flat_map(|i| [3000 + i * 5, 2000 + i * 3, 1000 + (i * 7) % 900].map(|v| v as u16))
            .collect();
        Image::from_interleaved(48, data)
    }

    fn fitted(film: Film, engine: EngineKind) -> ImageSetting {
        develop::fit(default_setting(film), engine, &scan(), false).unwrap()
    }

    #[test]
    fn a_lut_goes_over_the_finished_picture() {
        let _turn = FOLDER.lock();
        let dir = std::env::temp_dir().join(format!("flexdrum-cube-{}", std::process::id()));
        let lut = add(&swap_file(&dir, "Swap.cube", "over")).unwrap();
        assert_eq!((lut.name.as_str(), lut.amount), ("Swap", 1.0));
        let plain = fitted(Film::ColorNegative, EngineKind::Print);
        let render = |s: &ImageSetting| develop::develop(&scan(), s, 2.0, 3200.0, true).image;
        let before = render(&plain);
        let mut s = plain.clone();
        assert!(develop::set_creative_lut(&mut s, Some(&lut)));
        assert!(!develop::set_creative_lut(&mut s, Some(&lut)), "already on");
        assert_eq!(missing(&s), None);
        let after = render(&s);
        let pairs = before
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .zip(after.data.as_chunks::<3>().0);
        for (b, a) in pairs {
            assert!((0..3).all(|c| a[c].abs_diff(b[2 - c]) <= 1), "{b:?} {a:?}");
        }
        assert_eq!(develop::look_engine(&s, 2.0).render(&scan()), after);
        // Exports hold the same pixels.
        let mut out = Vec::new();
        develop::converted_bands(&scan(), &s, 2.0, 3200.0, None, &mut |b| {
            out.extend_from_slice(&b.data);
            Ok(())
        })
        .unwrap();
        assert!(out == after.data);
        // Half of it is half way; none of it is the picture without it.
        let half = CreativeLut {
            amount: 0.5,
            ..lut.clone()
        };
        develop::set_creative_lut(&mut s, Some(&half));
        for ((b, h), a) in before.data.iter().zip(&render(&s).data).zip(&after.data) {
            assert!(h.abs_diff(((u32::from(*a) + u32::from(*b)) / 2) as u16) <= 1);
        }
        develop::set_creative_lut(&mut s, Some(&CreativeLut { amount: 0.0, ..lut }));
        assert_eq!(render(&s), before);
        assert!(develop::set_creative_lut(&mut s, None));
        assert_eq!(s, plain);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_missing_lut_renders_plain_and_stops_exports() {
        let mut s = fitted(Film::ColorNegative, EngineKind::Flat);
        let plain = develop::look_engine(&s, 2.0).render(&scan());
        let lut = CreativeLut {
            name: "Gone".into(),
            id: "0123456789abcdef".into(),
            amount: 0.7,
        };
        develop::set_creative_lut(&mut s, Some(&lut));
        assert_eq!(missing(&s), Some(lut.clone()));
        assert_eq!(develop::look_engine(&s, 2.0).render(&scan()), plain);
        let export = |s: &ImageSetting| {
            develop::converted_bands(&scan(), s, 2.0, 3200.0, None, &mut |_| Ok(()))
        };
        assert!(export(&s).unwrap_err().to_string().contains("Gone"));
        let table = Lut::look(&s, 2.0, "x", &Default::default());
        assert!(table.unwrap_err().to_string().contains("Gone"));
        let color = Default::default();
        let frame = contact_sheet::render_frame(&scan(), &s, 2.0, 3200.0, &color, (24, 24));
        assert!(frame.unwrap_err().to_string().contains("Gone"));
        // At 0 % it is not needed.
        develop::set_creative_lut(&mut s, Some(&CreativeLut { amount: 0.0, ..lut }));
        assert_eq!(missing(&s), None);
        assert!(export(&s).is_ok());
    }

    #[test]
    fn color_negatives_on_print_and_flat_take_a_lut() {
        let lut = CreativeLut {
            name: "x".into(),
            id: "0".into(),
            amount: 1.0,
        };
        for (film, engine, takes) in [
            (Film::ColorNegative, EngineKind::Print, true),
            (Film::ColorNegative, EngineKind::Flat, true),
            (Film::ColorNegative, EngineKind::Classic, false),
            (Film::BwNegative, EngineKind::Print, false),
            (Film::Positive, EngineKind::Print, false),
        ] {
            let mut s = fitted(film, engine);
            assert_eq!(
                develop::set_creative_lut(&mut s, Some(&lut)),
                takes,
                "{film:?} {engine:?}"
            );
        }
        let mut s = fitted(Film::ColorNegative, EngineKind::Print);
        develop::set_creative_lut(&mut s, Some(&lut));
        let k = knob(KnobId::LutAmount);
        assert!(k.shows(&s) && !k.set(&mut s, 100.0), "already 100 %");
        assert!(k.set(&mut s, 40.0) && k.set(&mut s, 100.0));
        // Auto keeps it, a flat positive for another editor leaves it out, FlexColor never sees it.
        let auto = develop::auto_correct(&s, &scan(), None, Default::default());
        assert_eq!(develop::creative_lut(&auto), Some(lut));
        let (flat, _) = develop::flat_positive(&s, &scan(), Default::default()).unwrap();
        assert_eq!(develop::creative_lut(&flat), None);
        assert!(
            !develop::flexcolor_setting(&s)
                .extra
                .contains_key(develop::LUT_KEY)
        );
    }

    /// The folder keeps a copy, finds it at the next start and refuses a changed one.
    #[test]
    fn the_folder_keeps_copies() {
        let _turn = FOLDER.lock();
        let root = std::env::temp_dir().join(format!("flexdrum-luts-{}", std::process::id()));
        let dir = root.join("LUTs");
        let file = swap_file(&root, "My look - 2.cube", "kept");
        use_dir(&dir);
        let lut = add(&file).unwrap();
        assert_eq!(add(&file).unwrap(), lut, "a second time is the same LUT");
        assert!(available().contains(&lut));
        std::fs::remove_file(&file).unwrap();
        let restart = || {
            STORE.lock().unwrap().tables.remove(&lut.id);
            use_dir(&dir);
        };
        restart();
        assert!(available().contains(&lut));
        assert!(table(&lut.id).is_some());
        let kept = dir.join(format!("My look - 2-{}.cube", lut.id));
        swap_file(
            &dir,
            kept.file_name().unwrap().to_str().unwrap(),
            "other bytes",
        );
        restart();
        assert!(table(&lut.id).is_none());
        // Loading the right file again, under any name, repairs that copy, and brings back one
        // that was deleted while its table was in memory.
        let file = swap_file(&root, "Copy.cube", "kept");
        for _ in 0..2 {
            assert_eq!(add(&file).unwrap().id, lut.id);
            restart();
            assert!(table(&lut.id).is_some());
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
            std::fs::remove_file(&kept).unwrap();
        }
        let _ = std::fs::remove_dir_all(root);
    }
}
