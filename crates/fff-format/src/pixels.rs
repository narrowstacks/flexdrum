//! A scan's full-resolution pixels: in memory, in the file they were read from, or both.
//!
//! [`ScanPixels`] is what [`crate::ScanDocument::image`] holds. A document opened from a file
//! remembers the file (path, size, modification time, sample encoding), so its pixels can be left
//! there ([`crate::ScanDocument::open_unloaded`]) and read back exactly when they are needed: the
//! decode is deterministic, so a reload gives the same values. A file that changed since is
//! refused ([`crate::Error::Changed`]) rather than read.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use crate::document::{Flavor, PixelEncoding};
use crate::image::Image;
use crate::tiff::TiffFile;
use crate::{Error, Result};

#[derive(Clone)]
pub struct ScanPixels {
    width: usize,
    height: usize,
    memory: Option<Arc<Image>>,
    file: Option<Arc<FileCopy>>,
}

/// A file that holds the pixels, as it was when they were read from it.
#[derive(Debug, PartialEq)]
struct FileCopy {
    path: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
    encoding: PixelEncoding,
}

impl ScanPixels {
    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    /// The pixels, when they are in memory.
    pub fn resident(&self) -> Option<&Arc<Image>> {
        self.memory.as_ref()
    }

    /// The pixels: from memory, else read back from their file (the whole scan, a few seconds
    /// for a large one on a hard disk; call it off the UI thread).
    pub fn load(&self) -> Result<Arc<Image>> {
        if let Some(m) = &self.memory {
            return Ok(m.clone());
        }
        let Some(f) = &self.file else {
            return Err(Error::Format(
                "scan pixels are neither in memory nor in a file".into(),
            ));
        };
        if !f.unchanged() {
            return Err(Error::Changed(f.path.clone()));
        }
        let image = read_linear(&f.path, f.encoding)?;
        if (image.width, image.height) != (self.width, self.height) {
            return Err(Error::Changed(f.path.clone()));
        }
        Ok(Arc::new(image))
    }

    /// Keeps `image`, these pixels as [`ScanPixels::load`] returned them, in memory.
    pub fn keep(&mut self, image: Arc<Image>) {
        debug_assert_eq!((image.width, image.height), (self.width, self.height));
        self.memory = Some(image);
    }

    /// The pixels can leave memory: a file holds them exactly and has not changed since.
    pub fn reloadable(&self) -> bool {
        self.file.as_ref().is_some_and(|f| f.unchanged())
    }

    /// Drops the pixels from memory when [`ScanPixels::reloadable`]; [`ScanPixels::load`] reads
    /// them back. Whoever still holds the `Arc` from an earlier `load` keeps its copy. Returns
    /// whether they left memory.
    pub fn unload(&mut self) -> bool {
        if self.memory.is_none() || !self.reloadable() {
            return false;
        }
        self.memory = None;
        true
    }

    /// These pixels were just written to `path` in `flavor`. Flexdrum's flavor stores them
    /// losslessly, so `path` becomes where they are read back from (a save over the file they
    /// came from would otherwise make it count as changed). FlexColor's flavor rounds them: the
    /// file that held them before stays the only one trusted.
    pub fn written(&mut self, path: &Path, flavor: Flavor) -> Result<()> {
        if flavor == Flavor::Flexdrum {
            self.file = Some(Arc::new(FileCopy::stamp(path, PixelEncoding::Sqrt16)?));
        }
        Ok(())
    }

    /// The file that holds these pixels was moved or renamed to `path`: they are read back from
    /// there, when it is still the same size and time as before.
    pub fn moved_to(&mut self, path: &Path) {
        if let Some(f) = &self.file {
            self.file = Some(Arc::new(FileCopy {
                path: path.to_path_buf(),
                size: f.size,
                modified: f.modified,
                encoding: f.encoding,
            }));
        }
    }

    /// Pixels read from `path` (decoded with `encoding`), in memory and remembered in the file.
    pub(crate) fn read(path: &Path, encoding: PixelEncoding) -> Result<ScanPixels> {
        // The stamp is taken first: a file written during the read then fails a later reload.
        let file = FileCopy::stamp(path, encoding)?;
        let image = read_linear(path, encoding)?;
        Ok(ScanPixels {
            width: image.width,
            height: image.height,
            memory: Some(Arc::new(image)),
            file: Some(Arc::new(file)),
        })
    }

    /// Pixels left in `path`, `width` x `height`, read when [`ScanPixels::load`] asks.
    pub(crate) fn in_file(
        path: &Path,
        encoding: PixelEncoding,
        width: usize,
        height: usize,
    ) -> Result<ScanPixels> {
        Ok(ScanPixels {
            width,
            height,
            memory: None,
            file: Some(Arc::new(FileCopy::stamp(path, encoding)?)),
        })
    }
}

impl From<Image> for ScanPixels {
    fn from(image: Image) -> ScanPixels {
        ScanPixels::from(Arc::new(image))
    }
}

impl From<Arc<Image>> for ScanPixels {
    fn from(image: Arc<Image>) -> ScanPixels {
        ScanPixels {
            width: image.width,
            height: image.height,
            memory: Some(image),
            file: None,
        }
    }
}

impl FileCopy {
    fn stamp(path: &Path, encoding: PixelEncoding) -> Result<FileCopy> {
        let m = std::fs::metadata(path)?;
        Ok(FileCopy {
            path: path.to_path_buf(),
            size: m.len(),
            modified: m.modified().ok(),
            encoding,
        })
    }

    /// The file is still there with the size and modification time it had.
    fn unchanged(&self) -> bool {
        FileCopy::stamp(&self.path, self.encoding).is_ok_and(|now| now == *self)
    }
}

/// Samples worth a thread of their own.
const LINEAR_MIN_SAMPLES: usize = 1 << 18;

/// IFD0 of `path` as linear 14-bit RGB.
fn read_linear(path: &Path, encoding: PixelEncoding) -> Result<Image> {
    let mut t = TiffFile::open(path)?;
    let px = t.read_pixels(0)?;
    if px.samples != 3 || px.bits != 16 {
        return Err(Error::Format(format!(
            "need 16-bit RGB scan data, got {} samples of {} bits",
            px.samples, px.bits
        )));
    }
    let mut data = px.data;
    // Every value once, then the pool looks them up.
    let linear: Vec<u16> = (0..=u16::MAX).map(|v| encoding.to_linear(v)).collect();
    let per = data
        .len()
        .div_ceil(flexdrum_pool::threads())
        .max(LINEAR_MIN_SAMPLES);
    flexdrum_pool::map(data.chunks_mut(per), |part| {
        for v in part {
            *v = linear[usize::from(*v)];
        }
    });
    Ok(Image {
        width: px.width,
        height: px.height,
        data,
    })
}
