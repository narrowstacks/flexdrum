//! Scanner identification (`CScannerSCSI::CalcModel` 0x391726, `ValidateDevice` 0x39b3c8).

/// Parsed 96-byte INQUIRY data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inquiry {
    pub raw: Vec<u8>,
}

impl Inquiry {
    fn field(&self, r: std::ops::Range<usize>) -> String {
        self.raw
            .get(r)
            .map(|b| {
                String::from_utf8_lossy(b)
                    .trim_end_matches(['\0', ' '])
                    .to_string()
            })
            .unwrap_or_default()
    }
    pub fn vendor(&self) -> String {
        self.field(8..16)
    }
    pub fn product(&self) -> String {
        self.field(16..32)
    }
    pub fn revision(&self) -> String {
        self.field(32..36)
    }
    /// Firmware version: `R185` gives 185 (`CheckFirmware` 0x3ac6f0).
    pub fn firmware_version(&self) -> Option<u16> {
        let r = self.raw.get(32..36)?;
        if r[0] != b'R' {
            return None;
        }
        let d = |c: u8| c.checked_sub(b'0').filter(|v| *v < 10).map(u16::from);
        Some(100 * d(r[1])? + 10 * d(r[2])? + d(r[3])?)
    }
}

/// FlexColor's internal model numbers for protocol-2 Flextights.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Model {
    F848 = 5,
    F2848 = 9,
    F646 = 10,
    F343 = 11,
    F949 = 12,
    RF = 13,
    X1 = 14,
    X5 = 15,
}

impl Model {
    /// Exact product-prefix match on scanners whose revision starts with 'R'.
    pub fn from_inquiry(inq: &Inquiry) -> Option<Model> {
        let hasselbl = inq.raw.get(8..16).is_some_and(|v| v == b"Hasselbl");
        if !hasselbl && !inq.raw.get(8..14).is_some_and(|v| v == b"Imacon") {
            return None;
        }
        if inq.raw.get(32) != Some(&b'R') {
            return None;
        }
        let p = inq.raw.get(16..32)?;
        const TABLE: &[(&[u8], Model)] = &[
            (b"Flextight 848", Model::F848),
            (b"Flextight 646", Model::F646),
            (b"Flextight 2848", Model::F2848),
            (b"Flextight 346", Model::F343),
            (b"Flextight 343", Model::F343),
            (b"Flextight 949", Model::F949),
            (b"Flextight RF", Model::RF),
            (b"Flextight X1", Model::X1),
            (b"Flextight X5", Model::X5),
        ];
        let model = TABLE
            .iter()
            .find(|(name, _)| p.starts_with(name))
            .map(|(_, m)| *m)?;
        if hasselbl {
            // FlexColor's IOKit matching lists `Hasselbl` but its scanner layer refuses it
            // (docs/re/scsi-commands.md section 2). There is no protocol reason to, so accept it
            // for the 848 only, the one model verified here, and say so.
            if model != Model::F848 {
                return None;
            }
            log::info!("accepting INQUIRY vendor \"Hasselbl\" for {}", model.name());
        }
        Some(model)
    }

    pub fn name(self) -> &'static str {
        match self {
            Model::F848 => "Flextight 848",
            Model::F2848 => "Flextight 2848",
            Model::F646 => "Flextight 646",
            Model::F343 => "Flextight 343",
            Model::F949 => "Flextight 949",
            Model::RF => "Flextight RF",
            Model::X1 => "Flextight X1",
            Model::X5 => "Flextight X5",
        }
    }

    /// Only the 848 has been reverse-engineered in detail so far.
    pub fn is_supported(self) -> bool {
        self == Model::F848
    }
}

/// Fixed properties of the 848 (`_kModelProperties[5]`, `SetCCDInfo`).
pub mod f848 {
    /// Active CCD pixels.
    pub const CCD_PIXELS: u32 = 7992;
    /// Pixel pitch in cm.
    pub const PIXEL_PITCH_CM: f32 = 0.0009;
    pub const MAX_DPI: f32 = 8000.0;
    pub const MIN_DPI: f32 = 950.0;
    /// Binning factors ("takes").
    pub const TAKES: [u8; 4] = [1, 2, 3, 4];
    /// Integration time limits (min, max) per take (`_kIntegrTime`).
    pub const INTEGRATION: [(u32, u32); 4] = [
        (8203, 262091),
        (4926, 314509),
        (3592, 340718),
        (3059, 393160),
    ];
    /// The most auto-exposure may choose, in µs at take 1 (divided by the take): longer
    /// integration than the Mainboard page reports is never used. The line period is this
    /// integration time plus a little transfer: 25.9 ms per line at take 1 and 6.7 ms at take 4,
    /// measured on an 848 (2026-12-10).
    pub const MAX_AUTO_INTEGRATION: u32 = 25000;
    /// White calibration target and pedestal for transmissive scans.
    pub const WHITE_TARGET: f32 = 17406.0;
    pub const PEDESTAL: i32 = 35;
    pub const WHITE_LINES: u16 = 50;
    pub const DARK_LINES: u16 = 180;
    pub const MAX_LINES_PER_READ: u16 = 20;
    /// Drum motor steps per mm of film when the MotorConv page cannot be read: what an 848
    /// reports (2026-12-09).
    pub const DRUM_STEPS_PER_MM: u32 = 1134;
    /// Drum home fallback when the Drum page is unset.
    pub const DRUM_HOME_FALLBACK: u32 = 26500;

    /// Dark reference pixels at the start of each line.
    pub fn special_pixels(take: u8) -> u32 {
        24 / u32::from(take)
    }
    /// Line gap between R, G, B rows, in lines.
    pub fn line_gap(take: u8) -> u32 {
        12 / u32::from(take)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn inquiry_848() -> Inquiry {
        let mut raw = vec![0u8; 96];
        raw[0] = 0x06;
        raw[8..16].copy_from_slice(b"Imacon  ");
        raw[16..32].copy_from_slice(b"Flextight 848   ");
        raw[32..36].copy_from_slice(b"R185");
        Inquiry { raw }
    }

    #[test]
    fn identifies_848() {
        let inq = inquiry_848();
        assert_eq!(Model::from_inquiry(&inq), Some(Model::F848));
        assert_eq!(inq.firmware_version(), Some(185));
        assert_eq!(inq.vendor(), "Imacon");
    }

    #[test]
    fn accepts_hasselbl_vendor_for_the_848() {
        let mut inq = inquiry_848();
        inq.raw[8..16].copy_from_slice(b"Hasselbl");
        assert_eq!(Model::from_inquiry(&inq), Some(Model::F848));
        assert_eq!(inq.vendor(), "Hasselbl");
    }

    #[test]
    fn hasselbl_vendor_is_limited_to_the_848_and_other_vendors_stay_rejected() {
        let mut inq = inquiry_848();
        inq.raw[8..16].copy_from_slice(b"Hasselbl");
        inq.raw[16..32].copy_from_slice(b"Flextight 646   ");
        assert_eq!(Model::from_inquiry(&inq), None);
        inq.raw[16..32].copy_from_slice(b"Flextight 848   ");
        inq.raw[8..16].copy_from_slice(b"Hasselxx");
        assert_eq!(Model::from_inquiry(&inq), None);
        inq.raw[8..16].copy_from_slice(b"Imacon  ");
        assert_eq!(Model::from_inquiry(&inq), Some(Model::F848));
    }
}
