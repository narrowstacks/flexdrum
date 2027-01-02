//! Firmware and FPGA images for protocol-2 scanners (docs/re/scanner-lifecycle.md §1).
//!
//! The files belong to Hasselblad and are not distributed with this project. Users point the
//! app at their own FlexColor installation (`FlexColor.app/Contents/Resources/Firmware`, or the
//! Windows install folder) and the files are copied into the app's support folder.

use std::path::Path;

use crate::model::Model;
use crate::{Error, Result};

pub mod driver;
pub mod import;
pub mod profiles;

/// The firmware files a family of scanners uses, from a FlexColor installation (every version
/// from 4.0.3 to 4.8.13 has them all).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kit {
    /// 848, 646, 343, 2848 and X1: OS code, `P3Main.bit`, `P3CCD.bit`.
    P3,
    /// 949, RF and X5: the same OS code, `949Main.bit`, `949CCD.bit`.
    P949,
    /// Photo: `microcod.dtp`, sent at every power-on, like the next two.
    Photo,
    /// Precision family: `MICROCOD.3XX`.
    Precision,
    /// Progression family: `Microcod.a3`.
    Progression,
}

impl Kit {
    pub fn of(model: Model) -> Kit {
        match model {
            Model::Photo => Kit::Photo,
            Model::Precision | Model::Precision2 | Model::Precision3 => Kit::Precision,
            Model::Progression | Model::Progression3 => Kit::Progression,
            Model::F949 | Model::RF | Model::X5 => Kit::P949,
            Model::F848 | Model::F646 | Model::F343 | Model::F2848 | Model::X1 => Kit::P3,
        }
    }
}

/// Length of a protocol 1 firmware file ([`Kit::Photo`] and the like).
pub const MICROCODE_LEN: usize = 0x10000;

/// Whether `code` is the protocol 1 firmware file of `kit`: its length, and the identity it
/// reports from offset 0x2D (vendor, product, revision). The three files have the same length,
/// and a scanner runs whatever it is sent.
pub fn check_microcode(kit: Kit, code: &[u8]) -> Result<()> {
    let family = match kit {
        Kit::Photo => b"M4",
        Kit::Precision => b"M3",
        Kit::Progression => b"M5",
        Kit::P3 | Kit::P949 => {
            return Err(Error::Firmware(
                "this scanner does not load its firmware from one file".into(),
            ));
        }
    };
    if code.len() != MICROCODE_LEN || code[0x2D..0x35] != *b"Imacon  " {
        return Err(Error::Firmware(
            "the file is not firmware for an older Flextight".into(),
        ));
    }
    if code[0x45..0x47] != *family {
        return Err(Error::Firmware(format!(
            "the file is for another scanner ({})",
            String::from_utf8_lossy(&code[0x35..0x49])
        )));
    }
    Ok(())
}

/// SHA-256 of the protocol 1 files, the same in FlexColor 4.0.3 and 4.8.
const MICROCODE_SHA256: [(Kit, &str); 3] = [
    (
        Kit::Photo,
        "b6a9570a6f51bfce3b51091857f49b81e7e7fd0e9c6e2255544508ae0590a4ac",
    ),
    (
        Kit::Precision,
        "d8d7188574c52b255cf7940bef7cc9192f744693aabc1f735758b7fecdec65f3",
    ),
    (
        Kit::Progression,
        "3e051f561d2496367df2ce8c5eadf2fa53a9f9f1fec84e57186b81fab6b53140",
    ),
];

/// Whether `code` is byte for byte a file FlexColor ships for `kit`. Only such a file may run in
/// a real scanner: the code drives its motors and can write its flash.
pub fn check_known_microcode(kit: Kit, code: &[u8]) -> Result<()> {
    let sha = import::sha256_hex(code);
    if MICROCODE_SHA256.contains(&(kit, sha.as_str())) {
        return Ok(());
    }
    Err(Error::Firmware(format!(
        "the firmware file is damaged, or from a FlexColor version that Flexdrum does not know \
         (SHA-256 {sha}); nothing was sent to the scanner"
    )))
}

#[derive(Clone, Debug)]
pub struct FirmwareSet {
    /// The scanners the files are for. The driver sends them to no other.
    pub kit: Kit,
    /// `OSCode.BIN`, 128 KiB of scanner OS code.
    pub os_code: Vec<u8>,
    /// `P3Main.bit` or `949Main.bit`, main FPGA (first byte = version).
    pub main_fpga: Vec<u8>,
    /// `P3CCD.bit` or `949CCD.bit`, CCD FPGA (first byte = version).
    pub ccd_fpga: Vec<u8>,
}

/// File names FlexColor looks up for the 848 (`GetCodeName` 0x39b1cc), matched case-insensitively.
pub const OS_CODE: &str = "OSCode.BIN";
pub const MAIN_FPGA: &str = "P3Main.bit";
pub const CCD_FPGA: &str = "P3CCD.bit";
/// The FPGA files of the 949, RF and X5.
pub const MAIN_FPGA_949: &str = "949Main.bit";
pub const CCD_FPGA_949: &str = "949CCD.bit";

fn find_case_insensitive(dir: &Path, name: &str) -> Result<Vec<u8>> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_string_lossy()
            .eq_ignore_ascii_case(name)
        {
            return Ok(std::fs::read(entry.path())?);
        }
    }
    Err(Error::Firmware(format!(
        "{name} not found in {}",
        dir.display()
    )))
}

impl FirmwareSet {
    /// The files in `dir` for `kit`. A FlexColor folder has those of every scanner.
    pub fn load(dir: &Path, kit: Kit) -> Result<FirmwareSet> {
        let (main_fpga, ccd_fpga) = match kit {
            Kit::P3 => (MAIN_FPGA, CCD_FPGA),
            Kit::P949 => (MAIN_FPGA_949, CCD_FPGA_949),
            Kit::Photo | Kit::Precision | Kit::Progression => {
                return Err(Error::Firmware(
                    "this scanner keeps no firmware that can be compared with files".into(),
                ));
            }
        };
        let set = FirmwareSet {
            kit,
            os_code: find_case_insensitive(dir, OS_CODE)?,
            main_fpga: find_case_insensitive(dir, main_fpga)?,
            ccd_fpga: find_case_insensitive(dir, ccd_fpga)?,
        };
        set.os_version().ok_or_else(|| {
            Error::Firmware("OSCode.BIN has no Flextight 848 version string".into())
        })?;
        Ok(set)
    }

    /// Version compiled into the OS code, e.g. 185 for `R185` (`CodeLoaded` 0x38fede: the digits at
    /// `"Flextight 848" + 0x12`).
    pub fn os_version(&self) -> Option<u16> {
        os_code_version(&self.os_code)
    }

    pub fn main_fpga_version(&self) -> u8 {
        self.main_fpga.first().copied().unwrap_or(0)
    }

    pub fn ccd_fpga_version(&self) -> u8 {
        self.ccd_fpga.first().copied().unwrap_or(0)
    }
}

/// The version compiled into 848 OS code: the digits at `"Flextight 848" + 0x12`.
pub fn os_code_version(code: &[u8]) -> Option<u16> {
    let needle = b"Flextight 848";
    let at = code.windows(needle.len()).position(|w| w == needle)?;
    let digits = code.get(at + 0x12..at + 0x15)?;
    let d = |c: u8| c.checked_sub(b'0').filter(|v| *v < 10).map(u16::from);
    Some(100 * d(digits[0])? + 10 * d(digits[1])? + d(digits[2])?)
}

/// The Xilinx bitstream starting at the first `FF FF FF FF` (`DownloadFPGA` 0x3a8130).
pub fn fpga_payload(bit: &[u8]) -> Result<&[u8]> {
    bit.windows(4)
        .position(|w| w == [0xFF; 4])
        .map(|i| &bit[i..])
        .ok_or_else(|| Error::Firmware("FPGA file has no sync word".into()))
}

/// Download buffer ids: (header, data).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    MainFpga,
    CcdFpga,
    OsCode,
}

impl Target {
    pub fn ids(self) -> (u8, u8) {
        match self {
            Target::MainFpga => (1, 2),
            Target::CcdFpga => (3, 4),
            Target::OsCode => (5, 6),
        }
    }
}

/// The 8-byte transfer header: LE32 length, LE32 byte sum (`DownloadP8000Firmware` 0x3a7ff2).
pub fn transfer_header(data: &[u8]) -> [u8; 8] {
    let sum = data.iter().fold(0u32, |s, &b| s.wrapping_add(u32::from(b)));
    let mut h = [0u8; 8];
    h[..4].copy_from_slice(&(data.len() as u32).to_le_bytes());
    h[4..].copy_from_slice(&sum.to_le_bytes());
    h
}

/// Data is sent in WRITE(10) chunks of at most 4 KiB, in order.
pub const CHUNK: usize = 0x1000;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_layout() {
        assert_eq!(transfer_header(&[1, 2, 3]), [3, 0, 0, 0, 6, 0, 0, 0]);
    }

    #[test]
    fn a_set_has_the_files_of_its_own_scanners() {
        let dir = std::env::temp_dir().join(format!("flextight-kits-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut code = vec![0u8; 64];
        code[10..23].copy_from_slice(b"Flextight 848");
        code[10 + 0x12..10 + 0x15].copy_from_slice(b"185");
        std::fs::write(dir.join("oscode.bin"), code).unwrap();
        for (name, version) in [("P3Main.bit", 10), ("P3CCD.bit", 3), ("949main.BIT", 13)] {
            std::fs::write(dir.join(name), [version]).unwrap();
        }
        let set = FirmwareSet::load(&dir, Kit::P3).unwrap();
        assert_eq!((set.main_fpga_version(), set.ccd_fpga_version()), (10, 3));
        // Never another scanner's in place of a missing one.
        let e = FirmwareSet::load(&dir, Kit::P949).unwrap_err();
        assert!(e.to_string().contains("949CCD.bit not found"), "{e}");
        std::fs::write(dir.join("949ccd.BIT"), [5]).unwrap();
        let set = FirmwareSet::load(&dir, Kit::P949).unwrap();
        assert_eq!((set.main_fpga_version(), set.ccd_fpga_version()), (13, 5));
        assert!(FirmwareSet::load(&dir, Kit::Photo).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn os_version_parse() {
        let mut code = vec![0u8; 64];
        code[10..23].copy_from_slice(b"Flextight 848");
        code[10 + 0x12..10 + 0x15].copy_from_slice(b"185");
        let set = FirmwareSet {
            kit: Kit::P3,
            os_code: code,
            main_fpga: vec![10],
            ccd_fpga: vec![3],
        };
        assert_eq!(set.os_version(), Some(185));
    }

    /// Checks the real files when the vendor bundle has been extracted locally (tools/re/extract.sh).
    #[test]
    fn shipped_firmware_matches_spec() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/flexcolor48/FlexColor.app/Contents/Resources/Firmware");
        let Ok(set) = FirmwareSet::load(&dir, Kit::P3) else {
            return;
        };
        assert_eq!(set.os_version(), Some(185));
        assert_eq!(set.main_fpga_version(), 10);
        assert_eq!(set.ccd_fpga_version(), 3);
        let main = fpga_payload(&set.main_fpga).unwrap();
        assert_eq!(main.len(), 97652);
        assert_eq!(&transfer_header(main)[4..], &0x00609DADu32.to_le_bytes());
        assert_eq!(fpga_payload(&set.ccd_fpga).unwrap().len(), 69900);
    }
}
