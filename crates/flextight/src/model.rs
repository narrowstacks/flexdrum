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
    /// A protocol 1 scanner that waits for its firmware.
    pub fn runs_boot_loader(&self) -> bool {
        self.raw.get(32) == Some(&b'L')
    }
    /// One of this crate's simulators ([`crate::sim`]) that runs no firmware: it says so where a
    /// real scanner has zeros.
    pub(crate) fn is_simulated(&self) -> bool {
        self.raw.ends_with(crate::protocol1::SIMULATED)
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

/// FlexColor's internal model numbers. The Flextight 4800 (1) is left out: nobody has one, and
/// its firmware makes it a Precision (docs/re/supporting-other-models.md section 5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Model {
    Precision = 2,
    Precision2 = 3,
    Precision3 = 4,
    F848 = 5,
    Photo = 6,
    Progression = 7,
    Progression3 = 8,
    F2848 = 9,
    F646 = 10,
    F343 = 11,
    F949 = 12,
    RF = 13,
    X1 = 14,
    X5 = 15,
}

/// The two command sets (docs/re/supporting-other-models.md section 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Protocol {
    /// Older SCSI scanners: ten commands, and one SET WINDOW runs the whole scan.
    One,
    /// The 848 and later: mode pages, focus, motor and lamp commands.
    Two,
}

/// A model's line sensor (`SetCCDInfo`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ccd {
    /// Active pixels.
    pub pixels: u32,
    /// Pixel pitch in cm.
    pub pitch_cm: f32,
    /// Binning factors ("takes"), lowest first.
    pub takes: &'static [u8],
    /// Dark reference pixels before the active ones, and the gap in lines between the R, G and B
    /// rows, both at take 1.
    pub reference: u32,
    pub gap: u32,
}

impl Ccd {
    /// 9 um, in every model but the first Precision.
    const TYPE_1: Ccd = Ccd {
        pixels: f848::CCD_PIXELS,
        pitch_cm: f848::PIXEL_PITCH_CM,
        takes: &f848::TAKES,
        reference: 24,
        gap: 12,
    };
    /// 12 um (docs/re/protocol-1-scanners.md section 6).
    const TYPE_0: Ccd = Ccd {
        pixels: 5984,
        pitch_cm: 0.0012,
        takes: &[1, 2, 4, 8],
        reference: 16,
        gap: 8,
    };
}

/// How far the driver supports a model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Support {
    /// Scanned with on real hardware.
    Tested,
    /// Written from FlexColor's code and run against the simulator only.
    Untested,
    /// Recognized, but the driver cannot scan with it yet.
    Planned,
}

/// What FlexColor's model table says about a model (`_kModelProperties`).
struct Properties {
    /// Stable id for settings and command lines.
    key: &'static str,
    name: &'static str,
    /// INQUIRY product, without padding.
    product: &'static str,
    protocol: Protocol,
    /// Resolution range of the optics for film.
    max_dpi: f32,
    min_dpi: f32,
}

const fn properties(
    key: &'static str,
    name: &'static str,
    product: &'static str,
    protocol: Protocol,
    max_dpi: f32,
    min_dpi: f32,
) -> Properties {
    Properties {
        key,
        name,
        product,
        protocol,
        max_dpi,
        min_dpi,
    }
}

impl Model {
    /// Every model, oldest family first, in the order lists show them.
    pub const ALL: [Model; 14] = [
        Model::Photo,
        Model::Precision,
        Model::Precision2,
        Model::Precision3,
        Model::Progression,
        Model::Progression3,
        Model::F343,
        Model::F646,
        Model::F848,
        Model::F949,
        Model::F2848,
        Model::RF,
        Model::X1,
        Model::X5,
    ];

    #[rustfmt::skip] // one row per model
    fn properties(self) -> Properties {
        use Protocol::{One, Two};
        match self {
            Model::Precision => properties("precision", "Flextight Precision", "FlexTight", One, 4800.0, 715.0),
            Model::Precision2 => properties("precision2", "Flextight Precision II", "FlexTight II", One, 6300.0, 950.0),
            Model::Precision3 => properties("precision3", "Flextight Precision III", "FlexTight III", One, 6300.0, 950.0),
            Model::F848 => properties("848", "Flextight 848", "Flextight 848", Two, 8000.0, 950.0),
            Model::Photo => properties("photo", "Flextight Photo", "FlexTight DTP", One, 3200.0, 3200.0),
            Model::Progression => properties("progression", "Flextight Progression", "Progression", One, 6300.0, 1200.0),
            Model::Progression3 => properties("progression3", "Flextight Progression III", "Progression III", One, 6300.0, 1200.0),
            Model::F2848 => properties("2848", "Flextight 2848", "Flextight 2848", Two, 6800.0, 1200.0),
            Model::F646 => properties("646", "Flextight 646", "Flextight 646", Two, 6300.0, 950.0),
            Model::F343 => properties("343", "Flextight 343", "Flextight 343", Two, 3200.0, 3200.0),
            Model::F949 => properties("949", "Flextight 949", "Flextight 949", Two, 8000.0, 950.0),
            Model::RF => properties("rf", "Flextight RF", "Flextight RF", Two, 8000.0, 950.0),
            Model::X1 => properties("x1", "Flextight X1", "Flextight X1", Two, 6300.0, 950.0),
            Model::X5 => properties("x5", "Flextight X5", "Flextight X5", Two, 8000.0, 950.0),
        }
    }

    /// The model an INQUIRY names (`CalcModel`, FlexColor 4.0.3 0x702888d0).
    pub fn from_inquiry(inq: &Inquiry) -> Option<Model> {
        let hasselbl = inq.raw.get(8..16).is_some_and(|v| v == b"Hasselbl");
        if !hasselbl && !inq.raw.get(8..14).is_some_and(|v| v == b"Imacon") {
            return None;
        }
        let rev = inq.raw.get(32..36)?;
        if rev[0] != b'R' {
            // No protocol 1 scanner is known to say "Hasselbl".
            return (!hasselbl).then(|| Model::protocol_one(inq))?;
        }
        let p = inq.raw.get(16..32)?;
        let model = Model::ALL
            .into_iter()
            .filter(|m| m.protocol() == Protocol::Two)
            .find(|m| p.starts_with(m.product().as_bytes()))
            // An older name of the 343.
            .or_else(|| p.starts_with(b"Flextight 346").then_some(Model::F343))?;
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

    /// Protocol 1: from the revision, or for the boot loader (`L`) from byte 59, which knows
    /// only the family (docs/re/protocol-1-scanners.md section 2).
    fn protocol_one(inq: &Inquiry) -> Option<Model> {
        let byte = |i: usize| inq.raw.get(i).copied().unwrap_or(0);
        let product = inq.product();
        if inq.runs_boot_loader() {
            return match byte(59) {
                0 | b' ' if byte(33) >= b'3' => Some(Model::Precision),
                1 => Some(Model::Photo),
                2 => Some(Model::Progression),
                _ => None,
            };
        }
        match byte(33) {
            b'4' => Some(Model::Photo),
            b'5' if product.starts_with("Progression III") => Some(Model::Progression3),
            b'5' => Some(Model::Progression),
            b'3' if product.starts_with("FlexTight III") => Some(Model::Precision3),
            b'3' if byte(48) & 1 != 0 => Some(Model::Precision2),
            b'3' => Some(Model::Precision),
            _ => None,
        }
    }

    /// The model a scanner's reported name (vendor and product, as in
    /// [`crate::discovery::Candidate::name`]) or its display name stands for.
    pub fn from_name(name: &str) -> Option<Model> {
        Model::ALL
            .into_iter()
            .flat_map(|m| [(m, m.product()), (m, m.name())])
            // An older name of the 343, as in `from_inquiry`.
            .chain([(Model::F343, "Flextight 346")])
            .filter(|(_, n)| name.contains(n))
            .max_by_key(|(_, n)| n.len())
            .map(|(m, _)| m)
    }

    /// The model with this [`Model::key`].
    pub fn from_key(key: &str) -> Option<Model> {
        Model::ALL.into_iter().find(|m| m.key() == key)
    }

    /// Stable id for settings, command lines and simulator ids, e.g. "848" or "photo".
    pub fn key(self) -> &'static str {
        self.properties().key
    }

    pub fn name(self) -> &'static str {
        self.properties().name
    }

    /// The product its INQUIRY reports.
    pub fn product(self) -> &'static str {
        self.properties().product
    }

    pub fn protocol(self) -> Protocol {
        self.properties().protocol
    }

    pub fn max_dpi(self) -> f32 {
        self.properties().max_dpi
    }

    pub fn min_dpi(self) -> f32 {
        self.properties().min_dpi
    }

    /// The optics do not zoom: every frame is scanned with the same field and resolution.
    pub fn fixed_optics(self) -> bool {
        self.max_dpi() == self.min_dpi()
    }

    /// Binning factors ("takes") the CCD offers, lowest first.
    pub fn takes(self) -> &'static [u8] {
        self.ccd().takes
    }

    /// The sensor. INQUIRY tells a protocol 1 scanner's type, and it is part of what makes a
    /// Precision a Precision II.
    pub fn ccd(self) -> &'static Ccd {
        match (self.protocol(), self) {
            (_, Model::Precision) => &Ccd::TYPE_0,
            (Protocol::One, _) => &Ccd {
                takes: &[1, 2, 3, 4, 6, 12],
                ..Ccd::TYPE_1
            },
            (Protocol::Two, _) => &Ccd::TYPE_1,
        }
    }

    /// The optics can zoom to a crop, for more than the frame's own resolution. FlexColor does
    /// this on protocol 2 only.
    pub fn zooms_to_crop(self) -> bool {
        self.protocol() == Protocol::Two && !self.fixed_optics()
    }

    /// The CCD line runs from the right edge of the film (`Mirror` 0x390fb6).
    pub fn mirrored(self) -> bool {
        matches!(self, Model::Photo | Model::F343)
    }

    /// The holder carries a code the scanner can read, so its frame can be found.
    pub fn reads_holder_code(self) -> bool {
        self.protocol() == Protocol::Two && !matches!(self, Model::F343 | Model::RF)
    }

    /// Autofocus is available.
    pub fn has_autofocus(self) -> bool {
        self.protocol() == Protocol::Two && self != Model::F343
    }

    /// What open film base maps to in a scan that asks for `asked`: [`f848::WHITE_TARGET`]
    /// stands for FlexColor's own level, which is full scale on the scanners with a flatbed
    /// (`WhiteCalibration`, 4.0.3 70283940).
    pub fn white_target(self, asked: f32) -> f32 {
        match self {
            Model::Progression | Model::Progression3 | Model::F2848
                if asked == f848::WHITE_TARGET =>
            {
                16383.0
            }
            _ => asked,
        }
    }

    pub fn support(self) -> Support {
        match self {
            Model::F848 | Model::Photo => Support::Tested,
            // The 2848 for film only, without its flatbed.
            Model::F646 | Model::F343 | Model::F949 | Model::F2848 | Model::X1 | Model::X5 => {
                Support::Untested
            }
            m if m.protocol() == Protocol::One => Support::Untested,
            _ => Support::Planned,
        }
    }

    /// The driver can scan with it, tested on hardware or not ([`Model::support`]).
    pub fn is_supported(self) -> bool {
        self.support() != Support::Planned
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

    fn protocol_1(product: &str, rev: &[u8; 4], byte_48: u8, byte_59: u8) -> Inquiry {
        let mut inq = inquiry_848();
        inq.raw[16..32].copy_from_slice(format!("{product:<16}").as_bytes());
        inq.raw[32..36].copy_from_slice(rev);
        inq.raw[48] = byte_48;
        inq.raw[59] = byte_59;
        inq
    }

    #[test]
    fn identifies_the_older_scanners_by_revision() {
        for (product, rev, b48, b59, want) in [
            ("FlexTight DTP", b"M414", 1, 0, Some(Model::Photo)),
            ("FlexTight", b"M333", 0, 0, Some(Model::Precision)),
            ("FlexTight II", b"M333", 1, 0, Some(Model::Precision2)),
            ("FlexTight III", b"M333", 1, 0, Some(Model::Precision3)),
            ("Progression", b"M532", 1, 0, Some(Model::Progression)),
            ("Progression III", b"M532", 1, 0, Some(Model::Progression3)),
            // The boot loader, before the firmware runs.
            ("SCSI Loader", b"L400", 0, 1, Some(Model::Photo)),
            ("SCSI Loader", b"L300", 0, 0, Some(Model::Precision)),
            ("SCSI Loader", b"L300", 0, b' ', Some(Model::Precision)),
            ("SCSI Loader (A3)", b"L300", 0, 2, Some(Model::Progression)),
            // A Flextight 4800, and nothing known.
            ("SCSI Loader", b"L200", 0, 0, None),
            ("FlexTight", b"M999", 0, 0, None),
        ] {
            let inq = protocol_1(product, rev, b48, b59);
            assert_eq!(Model::from_inquiry(&inq), want, "{product} {rev:?}");
        }
    }

    #[test]
    fn keys_and_names_find_their_model() {
        for m in Model::ALL {
            let tested = matches!(m, Model::F848 | Model::Photo);
            assert_eq!(m.support() == Support::Tested, tested);
            assert_eq!(Model::from_key(m.key()), Some(m));
            assert_eq!(Model::from_name(m.name()), Some(m), "{}", m.name());
            let reported = format!("Imacon {}", m.product());
            assert_eq!(Model::from_name(&reported), Some(m), "{reported}");
        }
        assert_eq!(Model::from_name("Epson V850"), None);
    }
}
