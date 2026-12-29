//! Reads and writes Hasselblad/Imacon FlexColor 3F (`.fff`) scan files, as FlexColor 4.8 writes
//! them for Flextight scanners (format notes: `docs/re/3f-format.md` in the Flexdrum repository).
//!
//! * [`tiff`]: the TIFF and BigTIFF reader and writer underneath (IFDs, SubIFDs, strips, Deflate,
//!   private tags, rationals).
//! * [`settings`]: FlexColor's image settings, from the 0xC519 XML plist, the binary 0xB4C5 tag
//!   and legacy 0xB4C0, and back to XML and binary.
//! * [`document`]: the 3F container, [`ScanDocument`]: open, import a re-saved TIFF, read the
//!   stored previews, and write in two flavors ([`Flavor::FlexColor`], strict, for FlexColor
//!   itself; [`Flavor::Flexdrum`], lossless, with Flexdrum's metadata).
//! * [`crop`]: the crop inside a stored scan, in cm in the settings and in pixels.
//! * [`image`]: the 14-bit RGB image the documents hold.
//! * [`hash`]: a file's content and scan data hashes, made while a 3F is written or read back.
//!
//! The crate does not develop images. Writing a 3F needs a corrected preview, which the caller
//! renders through [`PreviewDeveloper`] ([`Uncorrected`] stores the scan as is).
//!
//! Part of Flexdrum. Not affiliated with, made by or endorsed by Hasselblad.

pub mod crop;
pub mod document;
pub mod hash;
pub mod image;
pub mod pixels;
pub mod settings;
pub mod tiff;

pub use crop::ScanSize;
pub use document::{Flavor, PreviewDeveloper, SaveOptions, ScanDocument, Uncorrected};
pub use image::Image;
pub use pixels::ScanPixels;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("settings plist: {0}")]
    Plist(#[from] plist::Error),
    #[error("{0}")]
    Format(String),
    /// A file the pixels were to be read back from changed (or went away) since they were read.
    #[error("{} changed on disk since it was opened", .0.display())]
    Changed(std::path::PathBuf),
}

pub type Result<T> = std::result::Result<T, Error>;
