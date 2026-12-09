//! Scans held for later, their rows in memory or, past a memory bound, in a file deleted when the
//! scan is let go. The scanner host keeps a dropped client's scans this way, and the app keeps the
//! rows of a scan the lost connection cut short. [`Spill`] decides which, for both.

use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use flexdrum_imaging::image::Image;
use flextight_remote::wire;

/// Bytes of held rows the scanner host (`flexctl serve`, or the UI harness's in-process stand-in
/// for it) keeps in memory before the next scan's rows go to a file. The host has no memory
/// budget; the app passes its own bound, a share of installed memory.
pub const MEMORY_BOUND: usize = 256 << 20;

/// Spill files older than this were left by a process that did not end cleanly; younger ones
/// may belong to another running app or host. Longer than a host keeps a dropped client's scans.
const STALE: Duration = Duration::from_secs(24 * 3600);

const PREFIX: &str = "flexdrum-held-";
const EXT: &str = "rows";

/// Where held rows go past a memory bound: one folder (a subfolder of the cache folder, which
/// evicts only its own top-level files) and the bound, counted across every image held.
#[derive(Clone, Debug)]
pub struct Spill {
    folder: PathBuf,
    bound: usize,
}

impl Spill {
    pub fn new(folder: PathBuf, bound: usize) -> Spill {
        Spill { folder, bound }
    }

    /// Holds `image` with the images already `held`: in memory while all of them fit under the
    /// bound, else in a new file (or in memory, with a warning, when it cannot be written).
    pub fn hold<'a>(
        &self,
        image: Image,
        held: impl IntoIterator<Item = &'a HeldImage>,
    ) -> HeldImage {
        let over = in_memory(held) + image.data.len() * 2 > self.bound;
        HeldImage::hold(image, over.then_some(self.folder.as_path()))
    }

    /// Deletes the spill files in the folder a process that did not end cleanly left.
    pub fn remove_stale(&self) {
        let Ok(entries) = fs::read_dir(&self.folder) else {
            return;
        };
        let now = SystemTime::now();
        for e in entries.flatten() {
            let path = e.path();
            let ours = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(PREFIX) && n.ends_with(EXT));
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|d| d >= STALE);
            if ours && old {
                log::info!("removing a stale spill file {}", path.display());
                let _ = fs::remove_file(&path);
            }
        }
    }
}

/// Bytes of `held` images' rows in memory; spilled rows take none.
pub fn in_memory<'a>(held: impl IntoIterator<Item = &'a HeldImage>) -> usize {
    held.into_iter().map(HeldImage::in_memory).sum()
}

/// An image held for later: its rows in memory or in a file.
pub struct HeldImage {
    width: usize,
    height: usize,
    rows: Rows,
}

enum Rows {
    Memory(Vec<u16>),
    /// Little-endian samples, as they travel.
    File(SpillFile),
}

/// A file of rows, deleted when dropped.
struct SpillFile(PathBuf);

impl Drop for SpillFile {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_file(&self.0) {
            log::warn!("removing {}: {e}", self.0.display());
        }
    }
}

impl HeldImage {
    /// Holds `image`: in a new file in `spill_to` when given, else (or when the file cannot be
    /// written, with a warning) in memory.
    fn hold(image: Image, spill_to: Option<&Path>) -> HeldImage {
        let (width, height) = (image.width, image.height);
        let rows = match spill_to.map(|dir| spill(&image, dir)) {
            Some(Ok(s)) => Rows::File(s),
            Some(Err(e)) => {
                log::warn!("keeping a {width}x{height} scan in memory: {e}");
                Rows::Memory(image.data)
            }
            None => Rows::Memory(image.data),
        };
        HeldImage {
            width,
            height,
            rows,
        }
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    /// Bytes of rows held in memory: none once they are in a file.
    fn in_memory(&self) -> usize {
        match &self.rows {
            Rows::Memory(d) => d.len() * 2,
            Rows::File(_) => 0,
        }
    }

    /// The spill file, if the rows wait in one.
    pub fn file(&self) -> Option<&Path> {
        match &self.rows {
            Rows::File(s) => Some(&s.0),
            Rows::Memory(_) => None,
        }
    }

    /// Rows `first..first + n` as little-endian bytes.
    pub fn row_bytes(&self, first: usize, n: usize) -> io::Result<Vec<u8>> {
        let row = self.width * 3;
        let (a, b) = (first * row, (first + n).min(self.height) * row);
        match &self.rows {
            Rows::Memory(d) => Ok(wire::sample_bytes(&d[a..b])),
            Rows::File(s) => {
                let mut f = File::open(&s.0)?;
                f.seek(SeekFrom::Start(a as u64 * 2))?;
                let mut buf = vec![0u8; (b - a) * 2];
                f.read_exact(&mut buf)?;
                Ok(buf)
            }
        }
    }

    /// The image, its rows read back from the file if they wait in one (which then goes).
    pub fn into_image(self) -> io::Result<Image> {
        let data = match self.rows {
            Rows::Memory(d) => d,
            Rows::File(s) => {
                let samples = self.width * self.height * 3;
                let mut data = Vec::with_capacity(samples);
                let mut r = BufReader::new(File::open(&s.0)?);
                let mut buf = vec![0u8; 1 << 17];
                while data.len() < samples {
                    let want = ((samples - data.len()) * 2).min(buf.len());
                    r.read_exact(&mut buf[..want])?;
                    data.extend(wire::samples(&buf[..want]));
                }
                data
            }
        };
        Ok(Image {
            width: self.width,
            height: self.height,
            data,
        })
    }
}

/// Writes `image`'s samples to a new file in `dir`.
fn spill(image: &Image, dir: &Path) -> io::Result<SpillFile> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    fs::create_dir_all(dir)?;
    let name = format!(
        "{PREFIX}{}-{}.{EXT}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let spill = SpillFile(dir.join(name));
    let mut w = BufWriter::new(File::create(&spill.0)?);
    for row in image.data.chunks(1 << 16) {
        w.write_all(&wire::sample_bytes(row))?;
    }
    w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
    Ok(spill)
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime};

    use super::{HeldImage, STALE, Spill};
    use flexdrum_imaging::image::Image;

    fn image() -> Image {
        let mut im = Image::new(7, 5);
        for (i, v) in im.data.iter_mut().enumerate() {
            *v = (i as u16).wrapping_mul(2654).wrapping_add(i as u16 >> 3);
        }
        im
    }

    /// An empty folder of the test's own.
    fn scratch(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("flexdrum-spill-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn spilled_rows_read_back_as_held_in_memory() {
        let dir = scratch("read-back");
        let memory = HeldImage::hold(image(), None);
        let file = HeldImage::hold(image(), Some(&dir));
        assert_eq!((memory.file(), memory.in_memory()), (None, 7 * 5 * 6));
        let path = file.file().expect("spilled").to_path_buf();
        assert_eq!(file.in_memory(), 0);
        assert_eq!(
            file.row_bytes(1, 3).unwrap(),
            memory.row_bytes(1, 3).unwrap()
        );
        assert_eq!(
            file.row_bytes(4, 9).unwrap(),
            memory.row_bytes(4, 9).unwrap()
        );
        let (a, b) = (memory.into_image().unwrap(), file.into_image().unwrap());
        assert_eq!((b.width, b.height), (7, 5));
        assert_eq!(a.data, b.data);
        assert_eq!(b.data, image().data);
        assert!(!path.exists(), "read back and let go: the file goes");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn images_held_count_together_against_the_bound() {
        let dir = scratch("bound");
        // Room for two images (210 bytes each) in memory, not three.
        let spill = Spill::new(dir.clone(), 500);
        let mut held = Vec::new();
        for _ in 0..3 {
            let h = spill.hold(image(), &held);
            held.push(h);
        }
        let files: Vec<_> = held.iter().map(|h| h.file().is_some()).collect();
        assert_eq!(files, [false, false, true]);
        // One spilled image takes no memory: the next fits again.
        held.remove(0);
        assert_eq!(spill.hold(image(), &held).file(), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stale_spill_files_go_and_young_ones_stay() {
        let dir = scratch("stale");
        std::fs::create_dir_all(&dir).unwrap();
        let [stale, young, other] = [
            "flexdrum-held-1-0.rows",
            "flexdrum-held-1-1.rows",
            "notes.txt",
        ]
        .map(|n| dir.join(n));
        for f in [&stale, &young, &other] {
            std::fs::write(f, b"rows").unwrap();
        }
        let long_ago = SystemTime::now() - STALE - Duration::from_secs(60);
        for f in [&stale, &other] {
            File::options()
                .write(true)
                .open(f)
                .unwrap()
                .set_modified(long_ago)
                .unwrap();
        }
        Spill::new(dir.clone(), 0).remove_stale();
        assert!(
            !stale.exists(),
            "left by a process that did not end cleanly"
        );
        assert!(young.exists(), "may be another running process's");
        assert!(other.exists(), "not a spill file");
        let _ = std::fs::remove_dir_all(dir);
    }
}
