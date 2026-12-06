//! Image side of the FlexColor rebuild: settings, the correction pipeline (FlexColor's classic
//! engine and a modern negative engine), scan documents in 3F format, and exports (TIFF, JPEG,
//! PNG, WebP, AVIF).

pub mod catalog;
pub mod color;
pub mod curves;
pub mod density;
pub mod detect;
pub mod develop;
pub mod dng;
pub mod document;
pub mod dust;
pub mod export;
pub mod icc;
pub mod image;
pub mod metadata;
pub mod naming;
pub mod negative;
pub mod pipeline;
pub mod provenance;
pub mod rebate;
pub mod repair;
pub mod roll;
pub mod settings;
pub mod sharpen;
pub mod stocks;
pub mod straighten;
pub mod tiff;
pub mod workflow;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("settings plist: {0}")]
    Plist(#[from] plist::Error),
    #[error("{0}")]
    Format(String),
}

pub type Result<T> = std::result::Result<T, Error>;
