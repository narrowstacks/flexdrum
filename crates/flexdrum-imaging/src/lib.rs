//! Image side of the FlexColor rebuild: the correction pipeline (FlexColor's classic engine and
//! modern negative engines), developing and saving scan documents, and exports (TIFF, JPEG, PNG,
//! WebP, AVIF, DNG).
//!
//! The 3F format itself (TIFF I/O, settings, the container) is the MIT `flexcolor_3f` crate; its
//! modules are re-exported here under their old paths.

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
pub mod metadata;
pub mod naming;
pub mod negative;
pub mod pipeline;
pub mod provenance;
pub mod rebate;
pub mod repair;
pub mod roll;
pub mod sharpen;
pub mod stocks;
pub mod straighten;
pub mod workflow;

pub use document::ScanDocumentExt;
pub use flexcolor_3f::{Error, Result, image, settings, tiff};
