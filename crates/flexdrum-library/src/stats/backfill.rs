//! What a saved scan tells the statistics when they are filled in from a batch log: its size,
//! scanner, film and stock, read from the 3F's tags without decoding pixels.

use std::path::Path;

use flexdrum_imaging::catalog::Catalog;
use flexdrum_imaging::develop;
use flexdrum_imaging::settings::SettingsList;
use flexdrum_imaging::tiff::{TiffFile, tag};

/// The serial the simulated 848 reports.
pub const SIMULATOR_SERIAL_PREFIX: &str = "SIM";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileFacts {
    pub width: u64,
    pub height: u64,
    pub bytes: u64,
    /// "3F" or "TIFF".
    pub format: String,
    pub scanner: Option<String>,
    pub serial: Option<String>,
    /// The `Film` code of the file's current setting, e.g. "ColorNegative".
    pub film: Option<String>,
    pub stock: Option<String>,
}

impl FileFacts {
    /// The file names the simulator's serial.
    pub fn simulated(&self) -> bool {
        self.serial
            .as_deref()
            .is_some_and(|s| s.starts_with(SIMULATOR_SERIAL_PREFIX))
    }
}

/// Reads `path`'s tags; None when it is gone or not a TIFF-based scan.
pub fn file_facts(path: &Path) -> Option<FileFacts> {
    let bytes = std::fs::metadata(path).ok()?.len();
    let t = TiffFile::open(path).ok()?;
    let o = t.order;
    let ifd0 = t.ifds.first()?;
    let width = u64::from(ifd0.uint(o, tag::IMAGE_WIDTH).unwrap_or(0));
    let height = u64::from(ifd0.uint(o, tag::IMAGE_LENGTH).unwrap_or(0));
    let settings = ifd0.get(tag::SETTINGS_XML).and_then(|e| {
        let n = o.read_u32(e.bytes.get(..4)?) as usize;
        SettingsList::from_xml(e.bytes.get(4..4 + n)?).ok()
    });
    let Some(settings) = settings else {
        return Some(FileFacts {
            width,
            height,
            bytes,
            format: "TIFF".into(),
            ..FileFacts::default()
        });
    };
    let meta = settings.metadata.as_ref();
    let nonempty = |s: Option<&String>| s.filter(|s| !s.trim().is_empty()).cloned();
    Some(FileFacts {
        width,
        height,
        bytes,
        format: "3F".into(),
        scanner: nonempty(meta.and_then(|m| m.scanner.as_ref())),
        serial: nonempty(meta.and_then(|m| m.serial.as_ref())),
        film: settings
            .current()
            .map(|s| format!("{:?}", develop::film(s))),
        stock: meta
            .and_then(Catalog::of)
            .and_then(|c| c.roll.stock)
            .filter(|s| !s.trim().is_empty()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use flexdrum_imaging::ScanDocumentExt;
    use flexdrum_imaging::develop::Film;
    use flexdrum_imaging::document::Flavor;

    #[test]
    fn a_saved_scan_names_its_size_film_and_stock_and_a_missing_file_nothing() {
        let dir = crate::test_util::temp_dir("stats-facts");
        let files = crate::fixtures::write_folder(&dir).unwrap();
        let f = file_facts(&files[0]).unwrap();
        assert_eq!((f.width, f.height), (240, 160));
        assert_eq!(f.format, "3F");
        assert_eq!(f.bytes, std::fs::metadata(&files[0]).unwrap().len());
        assert_eq!(f.stock.as_deref(), Some("Portra 400"));
        assert!(f.film.is_some());
        assert!(!f.simulated());
        assert_eq!(file_facts(&dir.join("gone.fff")), None);
        // A scan from the simulator carries its serial.
        let mut doc = crate::fixtures::scan(9, Film::BwNegative);
        if let Some(m) = doc.settings.metadata.as_mut() {
            m.serial = Some("SIM0000848".into());
        }
        let p = dir.join("sim.fff");
        doc.save(&p, Flavor::Flexdrum).unwrap();
        let s = file_facts(&p).unwrap();
        assert!(s.simulated());
        assert_eq!(s.film.as_deref(), Some("BwNegative"));
    }
}
