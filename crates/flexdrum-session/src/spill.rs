//! Scans held for later, their rows in memory or, past a memory bound, in a file deleted when the
//! scan is let go. The scanner host keeps a dropped client's scans this way, and the app keeps the
//! rows of a scan the lost connection cut short.

use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use flexdrum_imaging::image::Image;
use flextight_remote::wire;

/// Bytes of held rows a process keeps in memory before the next scan's rows go to a file.
pub const MEMORY_BOUND: usize = 256 << 20;

const PREFIX: &str = "flexdrum-held-";
const EXT: &str = "rows";

/// The folder `owner`'s spill files go to, in the system's temporary folder.
pub fn folder(owner: &str) -> PathBuf {
    std::env::temp_dir().join(format!("flexdrum-{owner}"))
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
    File(Spill),
}

/// A file of rows, deleted when dropped.
struct Spill(PathBuf);

impl Drop for Spill {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_file(&self.0) {
            log::warn!("removing {}: {e}", self.0.display());
        }
    }
}

impl HeldImage {
    /// Holds `image`: in a new file in `spill_to` when given, else (or when the file cannot be
    /// written, with a warning) in memory.
    pub fn hold(image: Image, spill_to: Option<&Path>) -> HeldImage {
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
    pub fn in_memory(&self) -> usize {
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
fn spill(image: &Image, dir: &Path) -> io::Result<Spill> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    fs::create_dir_all(dir)?;
    let name = format!(
        "{PREFIX}{}-{}.{EXT}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let spill = Spill(dir.join(name));
    let mut w = BufWriter::new(File::create(&spill.0)?);
    for row in image.data.chunks(1 << 16) {
        w.write_all(&wire::sample_bytes(row))?;
    }
    w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
    Ok(spill)
}

/// Deletes spill files in `dir` older than `age`: left by a process that did not end cleanly.
pub fn remove_stale(dir: &Path, age: Duration) {
    let Ok(entries) = fs::read_dir(dir) else {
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
            .is_some_and(|d| d >= age);
        if ours && old {
            log::info!("removing a stale spill file {}", path.display());
            let _ = fs::remove_file(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::HeldImage;
    use flexdrum_imaging::image::Image;

    fn image() -> Image {
        let mut im = Image::new(7, 5);
        for (i, v) in im.data.iter_mut().enumerate() {
            *v = (i as u16).wrapping_mul(2654).wrapping_add(i as u16 >> 3);
        }
        im
    }

    #[test]
    fn spilled_rows_read_back_as_held_in_memory() {
        let dir = super::folder(&format!("spill-test-{}", std::process::id()));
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
}
