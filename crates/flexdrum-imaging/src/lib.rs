//! Image side of the FlexColor rebuild: the correction pipeline (FlexColor's classic engine and
//! modern negative engines), developing and saving scan documents, and exports (TIFF, JPEG, PNG,
//! WebP, AVIF, DNG).
//!
//! The 3F format itself (TIFF I/O, settings, the container) is the MIT `fff_format` crate; its
//! modules are re-exported here under their old paths.

pub mod auto_rotate;
pub mod catalog;
pub mod cie;
pub mod color;
pub mod contact_sheet;
pub mod cube_look;
pub mod curves;
pub mod density;
pub mod detect;
pub mod develop;
pub mod dng;
pub mod document;
pub mod dust;
pub mod dust_ai;
pub mod dust_edits;
pub mod dx;
pub mod export;
pub mod exposure;
pub mod film_guess;
pub mod flexcolor_preview;
pub mod gray_axis;
pub mod helpers;
pub mod host;
pub mod icc;
pub mod it8;
pub mod jxl;
pub mod knobs;
pub mod lut;
pub mod metadata;
pub mod model_file;
pub mod naming;
pub mod negative;
pub mod noise;
pub mod orient;
pub mod paste;
pub mod pipeline;
pub mod print_levels;
pub mod print_tone;
pub mod provenance;
pub mod rebate;
pub mod reference;
pub mod repair;
pub mod resolve;
pub mod roll;
pub mod roundtrip;
pub mod setups;
pub mod sharpen;
pub mod sharpness;
pub mod slide;
pub mod stocks;
pub mod straighten;
mod strip;
pub mod tile;
pub mod tone;
pub mod verify;
pub mod white_balance;
pub mod workflow;

pub use document::ScanDocumentExt;
pub use fff_format::{Error, Result, crop, hash, image, settings, tiff};
