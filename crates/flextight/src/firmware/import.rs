//! Firmware import: finds the firmware files of every scanner family in the FlexColor download the
//! user picked, checks them and keeps a copy in the app's support folder, one folder with a
//! manifest for each [`Kit`]. The user's own scanners decide only what must be there.
//!
//! Nothing here downloads anything. The user gets FlexColor from Hasselblad's own page
//! ([`DOWNLOAD_PAGE`]) and points the app at it; only the firmware files and the scanners' ICC
//! profiles ([`super::profiles`]) are copied out, never FlexColor's program, help or other
//! resources. On Windows the import also keeps Hasselblad's scanner driver from the same download
//! ([`super::driver`]).
//!
//! Hasselblad serves both downloads as a `.zip`: the Mac one holds `FlexColor 4.8.13
//! Installer.mpkg`, the Windows one `SetupFlexColor4891.exe`. Either zip as downloaded, the bare
//! installer, or an installed FlexColor works; what a zip holds is found from its contents, not
//! its name. Containers are opened in any nesting:
//! - folders: an installed `FlexColor.app`, a Windows `FlexColor` program folder, a
//!   bundle-format `.mpkg`/`.pkg` (a directory tree; read in place, also inside a zip);
//! - `.zip` files, including self-extracting `.exe` zips (the Windows setup);
//! - flat `.pkg`/`.mpkg` (xar) packages, whose component `Payload` is gzip'd or pbzx (chunked
//!   xz) cpio;
//! - gzip'd or zlib cpio payloads (`Archive.pax.gz` in a bundle package, odc or newc cpio);
//! - CAB archives appended to an `.exe` (the Windows FlexColor installer, Advanced Installer).
//!
//! Disk images (`.dmg`) and `.msi` files are recognised and refused with a hint to open them
//! and pick what is inside. A damaged archive nested in the source is skipped.
//!
//! Verification: every file must pass the structural checks the driver relies on (OS code size
//! and version string, the FPGA header, design, version and sync word, the INQUIRY data inside a
//! protocol 1 file). Files whose SHA-256 is in
//! [`KNOWN`] are "verified"; structurally valid unknown files are accepted with a warning.

use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    CCD_FPGA, CCD_FPGA_949, Kit, MAIN_FPGA, MAIN_FPGA_949, MICROCODE_LEN, OS_CODE, os_code_version,
};
use crate::model::Model;
use crate::{Error, Result};

/// Hasselblad's downloads page, where FlexColor (Mac and Windows) is offered. Vendor pages move:
/// check this at release time.
pub const DOWNLOAD_PAGE: &str = "https://www.hasselblad.com/my-hasselblad/downloads/";

const MANIFEST: &str = "manifest.json";

/// One firmware file a scanner needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    OsCode,
    /// The main FPGA of the 848 and the models like it.
    MainFpga,
    CcdFpga,
    /// The main FPGA of the 949, RF and X5.
    #[serde(rename = "main_fpga_949")]
    MainFpga949,
    #[serde(rename = "ccd_fpga_949")]
    CcdFpga949,
    /// Protocol 1 firmware, one file for each family.
    MicrocodePhoto,
    MicrocodePrecision,
    MicrocodeProgression,
}

impl Role {
    pub const ALL: [Role; 8] = [
        Role::OsCode,
        Role::MainFpga,
        Role::CcdFpga,
        Role::MainFpga949,
        Role::CcdFpga949,
        Role::MicrocodePhoto,
        Role::MicrocodePrecision,
        Role::MicrocodeProgression,
    ];

    /// The name the file is stored under; installers use other cases (`oscode.bin`).
    pub fn file_name(self) -> &'static str {
        self.names()[0]
    }

    /// The names FlexColor ships the file under, [`Role::file_name`] first. The Windows 4.8
    /// installer calls the 949's FPGA files `main.BIT` and `ccd.BIT`. Other FlexColor folders
    /// have an unrelated `ccd.bit`, which [`check`] refuses.
    fn names(self) -> &'static [&'static str] {
        match self {
            Role::OsCode => &[OS_CODE],
            Role::MainFpga => &[MAIN_FPGA],
            Role::CcdFpga => &[CCD_FPGA],
            Role::MainFpga949 => &[MAIN_FPGA_949, "main.bit"],
            Role::CcdFpga949 => &[CCD_FPGA_949, "ccd.bit"],
            Role::MicrocodePhoto => &["microcod.dtp"],
            Role::MicrocodePrecision => &["MICROCOD.3XX"],
            Role::MicrocodeProgression => &["Microcod.a3"],
        }
    }

    /// The role of a file named `name` (any case, any folder), if a scanner needs it.
    pub fn for_name(name: &str) -> Option<Role> {
        let base = base_name(name);
        Role::ALL
            .into_iter()
            .find(|r| r.names().iter().any(|n| base.eq_ignore_ascii_case(n)))
    }

    pub fn label(self) -> &'static str {
        match self {
            Role::OsCode => "OS code",
            Role::MainFpga | Role::MainFpga949 => "Main FPGA",
            Role::CcdFpga | Role::CcdFpga949 => "CCD FPGA",
            Role::MicrocodePhoto | Role::MicrocodePrecision | Role::MicrocodeProgression => {
                "Firmware"
            }
        }
    }
}

impl Kit {
    pub const ALL: [Kit; 5] = [
        Kit::P3,
        Kit::P949,
        Kit::Photo,
        Kit::Precision,
        Kit::Progression,
    ];

    /// The files of the kit.
    pub fn roles(self) -> &'static [Role] {
        match self {
            Kit::P3 => &[Role::OsCode, Role::MainFpga, Role::CcdFpga],
            Kit::P949 => &[Role::OsCode, Role::MainFpga949, Role::CcdFpga949],
            Kit::Photo => &[Role::MicrocodePhoto],
            Kit::Precision => &[Role::MicrocodePrecision],
            Kit::Progression => &[Role::MicrocodeProgression],
        }
    }

    /// The kit's folder under the firmware root, and `model` in its manifest. "848" is from
    /// before there were other kits.
    pub fn folder(self) -> &'static str {
        match self {
            Kit::P3 => "848",
            Kit::P949 => "949",
            Kit::Photo => "photo",
            Kit::Precision => "precision",
            Kit::Progression => "progression",
        }
    }

    /// The kits `models` need, each once, in [`Kit::ALL`] order.
    pub fn for_models(models: &[Model]) -> Vec<Kit> {
        Kit::ALL
            .into_iter()
            .filter(|k| models.iter().any(|m| Kit::of(*m) == *k))
            .collect()
    }
}

/// The names of the models in `models` that use `kit`, for messages: "Flextight 848, Flextight
/// X1". The kit's best known model when none do.
pub fn model_names(kit: Kit, models: &[Model]) -> String {
    let names: Vec<&str> = models
        .iter()
        .filter(|m| Kit::of(**m) == kit)
        .map(|m| m.name())
        .collect();
    if names.is_empty() {
        return match kit {
            Kit::P3 => Model::F848,
            Kit::P949 => Model::F949,
            Kit::Photo => Model::Photo,
            Kit::Precision => Model::Precision,
            Kit::Progression => Model::Progression,
        }
        .name()
        .into();
    }
    names.join(", ")
}

/// A firmware file seen in a FlexColor release.
pub struct Known {
    pub role: Role,
    pub sha256: &'static str,
    /// Where it ships, for the manifest and the UI.
    pub release: &'static str,
}

/// Known-good files. The Mac 4.8.13 bundle and the Windows 4.8.9.1 installer carry byte-identical
/// copies, and FlexColor 4.0.3 differs only in its older OS code.
pub const KNOWN: &[Known] = &[
    Known {
        role: Role::OsCode,
        sha256: "da08d071fbb3dd601cf8cd492703003476928cc3ea82716867255e3bfa3a4971",
        release: "FlexColor 4.8 (R185)",
    },
    Known {
        role: Role::MainFpga,
        sha256: "56c6c67f0c2c2bb0ac38bedfb3fd526cd0e5887b588e526dd93347127de0636f",
        release: "FlexColor 4.8",
    },
    Known {
        role: Role::CcdFpga,
        sha256: "1ac3d8e4f6cf01ac88ec0dea1133eae4e757fdc3e96fcb70a9aff3dbadc26e88",
        release: "FlexColor 4.8",
    },
    Known {
        role: Role::OsCode,
        sha256: "1670a1cb130bb5679ef0977f3c2bb7dc5f349646aa409623b288fd5ebbf38a4e",
        release: "FlexColor 4.0.3 (R181)",
    },
    Known {
        role: Role::MainFpga949,
        sha256: "a8fca73b4c79e2f0868507be4f3d182e2501dc05653646f2eb7a24d970dd148a",
        release: "FlexColor 4.8",
    },
    Known {
        role: Role::CcdFpga949,
        sha256: "575d3498698d167067c25aa9bc94e62f33650c15f52ec406a011565d98f7290b",
        release: "FlexColor 4.8",
    },
    Known {
        role: Role::MicrocodePhoto,
        sha256: "b6a9570a6f51bfce3b51091857f49b81e7e7fd0e9c6e2255544508ae0590a4ac",
        release: "FlexColor 4.8",
    },
    Known {
        role: Role::MicrocodePrecision,
        sha256: "d8d7188574c52b255cf7940bef7cc9192f744693aabc1f735758b7fecdec65f3",
        release: "FlexColor 4.8",
    },
    Known {
        role: Role::MicrocodeProgression,
        sha256: "3e051f561d2496367df2ce8c5eadf2fa53a9f9f1fec84e57186b81fab6b53140",
        release: "FlexColor 4.8",
    },
];

/// The newest OS code release known; older ones are accepted with a warning.
pub const NEWEST_OS: u16 = 185;

/// OS code images are exactly this long.
pub const OS_CODE_LEN: usize = 128 * 1024;

/// Xilinx `.bit` header bytes 1..13 (byte 0 carries the FPGA version in Hasselblad's files).
const BIT_MAGIC: [u8; 12] = [
    0x09, 0x0F, 0xF0, 0x0F, 0xF0, 0x0F, 0xF0, 0x0F, 0xF0, 0x00, 0x00, 0x01,
];

/// The design and part each FPGA file is built for. The 848's and the 949's files say the same:
/// only the version tells them apart ([`is_949_fpga`]).
fn fpga_design(role: Role) -> (&'static str, &'static str) {
    match role {
        Role::MainFpga | Role::MainFpga949 => ("p3main.ncd", "2s100fg256"),
        _ => ("x3-ccd.ncd", "2s50tq144"),
    }
}

/// Whether version `v` of an FPGA file is the 949's: its main FPGA is v13 (the 848's is v10) and
/// its CCD FPGA v5 (the 848's is v3).
fn is_949_fpga(role: Role, v: u8) -> bool {
    match role {
        Role::MainFpga | Role::MainFpga949 => v >= 13,
        _ => v >= 5,
    }
}

/// Where a protocol 1 file has the INQUIRY data the scanner reports once the file runs in it.
const MICROCODE_INQUIRY: usize = 0x25;
/// The fixed start of that data: device type 6, SCSI-2, 32 more bytes, and the vendor.
const MICROCODE_HEAD: [u8; 16] = *b"\x06\x00\x02\x01\x20\x00\x00\x00Imacon  ";

/// The kit whose one file `role` is.
fn microcode_kit(role: Role) -> Kit {
    match role {
        Role::MicrocodePhoto => Kit::Photo,
        Role::MicrocodePrecision => Kit::Precision,
        _ => Kit::Progression,
    }
}

/// The product in the INQUIRY data of a protocol 1 file. It is the family's: a scanner that runs
/// the file can report another name.
fn microcode_product(role: Role) -> &'static str {
    match role {
        Role::MicrocodePhoto => "FlexTight DTP",
        Role::MicrocodePrecision => "FlexTight II",
        _ => "FlexTight Prg",
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The structural checks for `role`; returns the version (`R185`, `v10`, `M414`).
pub fn check(role: Role, data: &[u8]) -> std::result::Result<String, String> {
    match role {
        Role::OsCode => {
            if data.len() != OS_CODE_LEN {
                return Err(format!(
                    "OS code is {} bytes, expected {OS_CODE_LEN}",
                    data.len()
                ));
            }
            os_code_version(data)
                .map(|v| format!("R{v}"))
                .ok_or_else(|| "OS code has no Flextight 848 version string".into())
        }
        Role::MicrocodePhoto | Role::MicrocodePrecision | Role::MicrocodeProgression => {
            super::check_microcode(microcode_kit(role), data).map_err(|e| e.to_string())?;
            let revision = &data[MICROCODE_INQUIRY + 32..MICROCODE_INQUIRY + 36];
            Ok(String::from_utf8_lossy(revision).trim_end().to_string())
        }
        Role::MainFpga | Role::CcdFpga | Role::MainFpga949 | Role::CcdFpga949 => {
            let fields = bit_fields(data)?;
            let (design, part) = fpga_design(role);
            let get = |k: u8| {
                fields
                    .iter()
                    .find(|(key, _)| *key == k)
                    .map(|(_, v)| v.as_str())
            };
            if get(b'a') != Some(design) || get(b'b') != Some(part) {
                return Err(format!(
                    "FPGA file is for {} on {}, expected {design} on {part}",
                    get(b'a').unwrap_or("?"),
                    get(b'b').unwrap_or("?")
                ));
            }
            match data[0] {
                0 => Err("FPGA file has no version".into()),
                v if is_949_fpga(role, v)
                    != matches!(role, Role::MainFpga949 | Role::CcdFpga949) =>
                {
                    let of = |is_949| if is_949 { "949" } else { "848" };
                    let is_949 = is_949_fpga(role, v);
                    Err(format!(
                        "FPGA file v{v} is for the Flextight {}, not the {}",
                        of(is_949),
                        of(!is_949)
                    ))
                }
                v => Ok(format!("v{v}")),
            }
        }
    }
}

/// The text fields (`a` design, `b` part, `c` date, `d` time) of a Xilinx `.bit` file whose
/// bitstream (`e`) runs to the end of the file and starts with the sync word.
fn bit_fields(data: &[u8]) -> std::result::Result<Vec<(u8, String)>, String> {
    if data.len() < 13 || data[1..13] != BIT_MAGIC {
        return Err("not an FPGA bitstream file".into());
    }
    let mut at = 13;
    let mut fields = Vec::new();
    loop {
        let key = *data.get(at).ok_or("FPGA header is cut short")?;
        if key == b'e' {
            let len = data
                .get(at + 1..at + 5)
                .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
                .ok_or("FPGA header is cut short")?;
            let body = &data[at + 5..];
            if body.len() != len {
                return Err(format!(
                    "FPGA bitstream is {} bytes, header says {len}",
                    body.len()
                ));
            }
            let sync = body.len() >= 8 && body[..4] == [0xFF; 4];
            if !sync
                || !body[..body.len().min(64)]
                    .windows(4)
                    .any(|w| w == [0xAA, 0x99, 0x55, 0x66])
            {
                return Err("FPGA bitstream has no sync word".into());
            }
            return Ok(fields);
        }
        if !(b'a'..=b'd').contains(&key) {
            return Err(format!("unexpected FPGA header field {key:#04x}"));
        }
        let len = data
            .get(at + 1..at + 3)
            .map(|b| u16::from_be_bytes([b[0], b[1]]) as usize)
            .ok_or("FPGA header is cut short")?;
        let text = data
            .get(at + 3..at + 3 + len)
            .ok_or("FPGA header is cut short")?;
        let text = String::from_utf8_lossy(text)
            .trim_end_matches('\0')
            .to_string();
        fields.push((key, text));
        at += 3 + len;
    }
}

/// One firmware file found in a source.
#[derive(Clone, Debug)]
pub struct Found {
    pub role: Role,
    /// Where it was, e.g. `SetupFlexColor4891.exe/fc/FlexColor_v4891_Installer.exe/oscode.bin`.
    pub origin: String,
    pub data: Vec<u8>,
}

/// One file of a checked set, as recorded in the manifest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileRecord {
    pub role: Role,
    /// Stored name in the set folder.
    pub name: String,
    pub origin: String,
    pub size: u64,
    pub sha256: String,
    /// `R185` for OS code, `v10` for an FPGA, `M414` for protocol 1 firmware.
    pub version: String,
    /// The release this exact file is known from; None when the hash is not in [`KNOWN`].
    pub release: Option<String>,
}

/// What is stored next to an imported set.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// The set's [`Kit::folder`].
    pub model: String,
    /// File or folder name the user imported from.
    pub source: String,
    /// Seconds since 1970.
    pub imported: u64,
    pub files: Vec<FileRecord>,
    pub warnings: Vec<String>,
}

impl Manifest {
    /// The kit this set is; None from a newer version that knows more kits.
    pub fn kit(&self) -> Option<Kit> {
        Kit::ALL.into_iter().find(|k| k.folder() == self.model)
    }

    /// Every file matches a known release.
    pub fn verified(&self) -> bool {
        self.files.iter().all(|f| f.release.is_some())
    }

    pub fn file(&self, role: Role) -> Option<&FileRecord> {
        self.files.iter().find(|f| f.role == role)
    }

    /// "Verified" or "Checked (not a known release)".
    pub fn status(&self) -> &'static str {
        if self.verified() {
            "Verified"
        } else {
            "Checked (not a known release)"
        }
    }
}

/// A complete, checked set ready to store.
#[derive(Debug)]
pub struct Checked {
    pub manifest: Manifest,
    pub data: Vec<(Role, Vec<u8>)>,
}

/// The best valid file found for `role`, or why there is none.
fn best_file(role: Role, found: &[Found]) -> std::result::Result<(FileRecord, &[u8]), String> {
    let mut best: Option<(u8, u16, FileRecord, &[u8])> = None;
    let mut rejected = Vec::new();
    for f in found.iter().filter(|f| f.role == role) {
        let version = match check(role, &f.data) {
            Ok(v) => v,
            Err(e) => {
                rejected.push(format!("{}: {e}", f.origin));
                continue;
            }
        };
        let sha = sha256_hex(&f.data);
        let release = KNOWN
            .iter()
            .find(|k| k.role == role && k.sha256 == sha)
            .map(|k| k.release.to_string());
        // A scanner is only sent a file that FlexColor ships, so another one is of no use and must
        // not take the place of a good set. Simulators and tests have their own, made-up file.
        let microcode = matches!(
            role,
            Role::MicrocodePhoto | Role::MicrocodePrecision | Role::MicrocodeProgression
        );
        if microcode && release.is_none() && f.data != synthetic_microcode(microcode_kit(role)) {
            rejected.push(format!(
                "{}: it is damaged, or from a FlexColor version that Flexdrum does not know",
                f.origin
            ));
            continue;
        }
        // Known files first, then the newest version.
        let rank = u8::from(release.is_some());
        let num = version_number(&version);
        if best
            .as_ref()
            .is_some_and(|(r, n, _, _)| (*r, *n) >= (rank, num))
        {
            continue;
        }
        let record = FileRecord {
            role,
            name: role.file_name().into(),
            origin: f.origin.clone(),
            size: f.data.len() as u64,
            sha256: sha,
            version,
            release,
        };
        best = Some((rank, num, record, &f.data));
    }
    match best {
        Some((_, _, record, bytes)) => Ok((record, bytes)),
        None if rejected.is_empty() => {
            Err(format!("{} ({}) not found", role.file_name(), role.label()))
        }
        None => Err(format!(
            "{} is not valid: {}",
            role.file_name(),
            rejected.join("; ")
        )),
    }
}

/// The number in a version (`R185`, `v10`, `M414`).
fn version_number(version: &str) -> u16 {
    version
        .trim_start_matches(['R', 'v', 'M'])
        .parse()
        .unwrap_or(0)
}

/// Picks the best file for each role of `kit` and checks it. The error lists what is missing or
/// invalid.
fn choose_kit(kit: Kit, source: &str, found: &[Found]) -> std::result::Result<Checked, String> {
    let mut files = Vec::new();
    let mut data = Vec::new();
    let mut warnings = Vec::new();
    let mut problems = Vec::new();
    for &role in kit.roles() {
        match best_file(role, found) {
            Ok((record, bytes)) => {
                let num = version_number(&record.version);
                if role == Role::OsCode && num < NEWEST_OS {
                    warnings.push(format!(
                        "{} is R{num}, older than R{NEWEST_OS} from FlexColor 4.8. Prefer the newest FlexColor.",
                        record.name
                    ));
                }
                files.push(record);
                data.push((role, bytes.to_vec()));
            }
            Err(e) => problems.push(e),
        }
    }
    if !problems.is_empty() {
        return Err(problems.join(", "));
    }
    let unknown: Vec<&str> = files
        .iter()
        .filter(|r| r.release.is_none())
        .map(|r| r.name.as_str())
        .collect();
    if !unknown.is_empty() {
        warnings.insert(
            0,
            format!(
                "Not a known FlexColor release: {}. They passed the structural checks.",
                unknown.join(", ")
            ),
        );
    }
    let imported = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Ok(Checked {
        manifest: Manifest {
            model: kit.folder().into(),
            source: source.into(),
            imported,
            files,
            warnings,
        },
        data,
    })
}

/// The checked set of every kit that is complete in `found`, in [`Kit::ALL`] order, and why each
/// other kit is not.
fn sets_in(source: &str, found: &[Found]) -> (Vec<Checked>, Vec<(Kit, String)>) {
    let mut sets = Vec::new();
    let mut left_out = Vec::new();
    for kit in Kit::ALL {
        match choose_kit(kit, source, found) {
            Ok(c) => sets.push(c),
            Err(e) => left_out.push((kit, e)),
        }
    }
    (sets, left_out)
}

/// The checked set of every kit that is complete in `found`, in [`Kit::ALL`] order. The kits
/// `models` need must be among them: errors name what is missing or invalid for which model. Other
/// kits are left out when they are not complete. With no `models`, any one kit will do.
pub fn choose(
    source: &str,
    found: &[Found],
    notes: &[String],
    models: &[Model],
) -> Result<Vec<Checked>> {
    let needed = Kit::for_models(models);
    let (sets, left_out) = sets_in(source, found);
    // With no `models`, the kits that some file was there for say what is wrong with it.
    let nothing = needed.is_empty() && sets.is_empty();
    let tried = |kit: Kit| found.iter().any(|f| kit.roles().contains(&f.role));
    let mut problems: Vec<String> = left_out
        .into_iter()
        .filter(|(kit, _)| needed.contains(kit) || nothing && tried(*kit))
        .map(|(kit, e)| {
            let names = model_names(kit, models);
            format!("No usable {names} firmware in {source}: {e}.")
        })
        .collect();
    if nothing && problems.is_empty() {
        problems.push(format!("No usable firmware in {source}."));
    }
    if problems.is_empty() {
        return Ok(sets);
    }
    problems.extend(notes.iter().cloned());
    Err(Error::Firmware(problems.join(" ")))
}

/// All known files, with no warning: no other set of the kit is better.
fn best_possible(set: &Checked) -> bool {
    set.manifest.verified() && set.manifest.warnings.is_empty()
}

/// Nothing better than `found` can turn up for `models` (for any kit when there are none).
fn complete(source: &str, found: &[Found], models: &[Model]) -> bool {
    let (sets, _) = sets_in(source, found);
    let needed = match models {
        [] => Kit::ALL.to_vec(),
        _ => Kit::for_models(models),
    };
    needed.iter().all(|k| {
        sets.iter()
            .any(|s| s.manifest.kit() == Some(*k) && best_possible(s))
    })
}

/// Looks through `source` (file or folder) for the firmware of every scanner and checks it, writing
/// nothing. One set for each kit; the ones `models` need must be there (see [`choose`]).
/// `progress` hears what is being read and which kits are left out. In a folder, the files that lie there come first, and the
/// archives are read only while something that `models` need is missing.
pub fn inspect(
    source: &Path,
    models: &[Model],
    progress: &mut dyn FnMut(&str),
) -> Result<Vec<Checked>> {
    Ok(look(source, models, false, progress)?.0)
}

/// [`inspect`], and with `driver` also the Windows driver package, if there is one.
pub fn look(
    source: &Path,
    models: &[Model],
    driver: bool,
    progress: &mut dyn FnMut(&str),
) -> Result<(Vec<Checked>, Option<super::driver::Package>)> {
    let seen = search(source, models, driver, progress)?;
    Ok((seen.sets, seen.driver))
}

/// What a source has for an import.
struct Searched {
    sets: Vec<Checked>,
    driver: Option<super::driver::Package>,
    profiles: super::profiles::Seen,
}

/// [`look`], and the scanner profiles that come along. Nothing more is read to find those.
fn search(
    source: &Path,
    models: &[Model],
    driver: bool,
    progress: &mut dyn FnMut(&str),
) -> Result<Searched> {
    let mut scan = Scanner {
        profiles: Default::default(),
        drivers: driver.then(Default::default),
        found: Vec::new(),
        notes: Vec::new(),
        progress,
        entries: 0,
    };
    let name = source
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| source.display().to_string());
    if source.is_dir() {
        let mut archives = Vec::new();
        let walked = scan.walk(source, &name, 0, &mut archives);
        if complete(&name, &scan.found, models) && !scan.driver_due() {
            archives.clear();
        } else {
            walked?;
        }
        for (path, origin) in archives {
            let Ok(mut file) = std::fs::File::open(&path) else {
                scan.note(&format!("{origin} could not be opened."));
                continue;
            };
            scan.consider(&origin, origin.clone(), &mut file, 0, false)?;
            if complete(&name, &scan.found, models) && !scan.driver_due() {
                break;
            }
        }
    } else {
        let mut file = std::fs::File::open(source)?;
        scan.consider(&name, name.clone(), &mut file, 0, true)?;
    }
    (scan.progress)("Checking files");
    let Scanner {
        found,
        notes,
        progress,
        drivers,
        profiles,
        ..
    } = scan;
    let sets = choose(&name, &found, &notes, models)?;
    for (kit, e) in sets_in(&name, &found).1 {
        progress(&format!("No {} firmware: {e}", model_names(kit, &[])));
    }
    let package = drivers.and_then(|seen| {
        let package = seen.package(&name);
        if package.is_none() {
            progress("No Windows scanner driver: only the Windows FlexColor has it");
        }
        package
    });
    Ok(Searched {
        sets,
        driver: package,
        profiles,
    })
}

/// Imports the firmware of every scanner from `source` into `root`, a folder for each kit. Writes
/// nothing when a set that `models` need is not complete. A set that none of `models` needs does not
/// replace a stored one, unless it is known and has no warning, and does not fail the import when
/// it cannot be stored. `progress` hears about both. Returns the manifests written. The scanner
/// profiles in the source are stored too, and a Windows that can use the scanner driver gets that.
pub fn import(
    source: &Path,
    root: &Path,
    models: &[Model],
    progress: &mut dyn FnMut(&str),
) -> Result<Vec<Manifest>> {
    let driver = flextight_transport::driver::supported();
    Ok(import_with(source, root, models, driver, progress)?.sets)
}

/// What [`import_with`] wrote.
#[derive(Debug)]
pub struct Imported {
    pub sets: Vec<Manifest>,
    /// Why the driver package that the source has was not stored.
    pub driver_error: Option<Error>,
}

/// [`import`], with the Windows driver package only for `driver`, whatever this computer is.
pub fn import_with(
    source: &Path,
    root: &Path,
    models: &[Model],
    driver: bool,
    progress: &mut dyn FnMut(&str),
) -> Result<Imported> {
    let Searched {
        sets,
        driver: package,
        profiles,
    } = search(source, models, driver, progress)?;
    progress("Storing");
    // The firmware is of use without the profiles, so this does not fail the import.
    if let Err(e) = super::profiles::store(profiles, root) {
        log::warn!("the scanner profiles were not stored: {e}");
        progress(&format!("The scanner profiles were not stored: {e}"));
    }
    // The firmware is of use without the driver, so this does not fail the import.
    let driver_error = package.and_then(|p| super::driver::store(&p, root).err());
    if let Some(e) = &driver_error {
        log::warn!("the scanner driver was not stored: {e}");
        progress(&format!("The scanner driver was not stored: {e}"));
    }
    let needed = Kit::for_models(models);
    let (own, other): (Vec<_>, Vec<_>) = sets
        .into_iter()
        .partition(|s| s.manifest.kit().is_some_and(|k| needed.contains(&k)));
    let mut stored = Vec::new();
    for set in own {
        store(&set, root)?;
        stored.push(set.manifest);
    }
    let mut failed = None;
    for set in other {
        let Some(kit) = set.manifest.kit() else {
            continue;
        };
        let name = model_names(kit, &[]);
        if !best_possible(&set) && matches!(installed(root, kit), Ok(Some(_))) {
            progress(&format!(
                "Kept the stored {name} firmware: this one is older or not a known release"
            ));
            continue;
        }
        match store(&set, root) {
            Ok(()) => stored.push(set.manifest),
            Err(e) => {
                log::warn!("the {name} firmware was not stored: {e}");
                progress(&format!("The {name} firmware was not stored: {e}"));
                failed = Some(e);
            }
        }
    }
    // With no `models` and nothing stored, the failure is the result.
    match failed {
        Some(e) if stored.is_empty() => Err(e),
        _ => Ok(Imported {
            sets: stored,
            driver_error,
        }),
    }
}

/// Writes a checked set to its kit's folder in `root` with its manifest.
pub fn store(checked: &Checked, root: &Path) -> Result<()> {
    let json = serde_json::to_vec_pretty(&checked.manifest)
        .map_err(|e| Error::Firmware(format!("manifest: {e}")))?;
    let mut files: Vec<(&str, &[u8])> = (checked.data.iter())
        .map(|(role, bytes)| (role.file_name(), bytes.as_slice()))
        .collect();
    files.push((MANIFEST, &json));
    replace_folder(root, &checked.manifest.model, &files)
}

/// Writes `files` to the folder `name` in `root`, in place of what it had, once all are written.
pub(super) fn replace_folder(root: &Path, name: &str, files: &[(&str, &[u8])]) -> Result<()> {
    std::fs::create_dir_all(root)?;
    let dir = root.join(name);
    let tmp = root.join(format!(".{name}.importing"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp)?;
    for (file, bytes) in files {
        std::fs::write(tmp.join(file), bytes)?;
    }
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    std::fs::rename(&tmp, &dir)?;
    Ok(())
}

/// A stored set: its folder and manifest, after checking the files still match it.
#[derive(Clone, Debug)]
pub struct Installed {
    pub dir: PathBuf,
    pub manifest: Manifest,
}

/// The set of `kit` under `root`, if one was imported. Errors when it is there but damaged.
pub fn installed(root: &Path, kit: Kit) -> Result<Option<Installed>> {
    let dir = root.join(kit.folder());
    let bytes = match std::fs::read(dir.join(MANIFEST)) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let manifest: Manifest = serde_json::from_slice(&bytes)
        .map_err(|e| Error::Firmware(format!("{}: {e}", dir.join(MANIFEST).display())))?;
    for &role in kit.roles() {
        let rec = manifest
            .file(role)
            .ok_or_else(|| Error::Firmware(format!("manifest lists no {}", role.file_name())))?;
        let data = std::fs::read(dir.join(&rec.name))?;
        if sha256_hex(&data) != rec.sha256 {
            return Err(Error::Firmware(format!(
                "{} changed since it was imported; import it again",
                rec.name
            )));
        }
    }
    Ok(Some(Installed { dir, manifest }))
}

/// The stored firmware file of a protocol 1 `model`, for [`crate::Scanner::load_code`].
pub fn load_microcode(root: &Path, model: Model) -> Result<Vec<u8>> {
    let kit = Kit::of(model);
    let missing = || {
        Error::Firmware(format!(
            "no firmware for the {} on this computer; import it from FlexColor first",
            model.name()
        ))
    };
    let set = installed(root, kit)?.ok_or_else(missing)?;
    match (kit.roles(), installed_files(&set)?.pop()) {
        ([role], Some((r, data))) if *role == r => Ok(data),
        _ => Err(Error::Firmware(format!(
            "the {} keeps its firmware and takes none at power-on",
            model.name()
        ))),
    }
}

/// The files of a stored set, in [`Kit::roles`] order, after checking that they still match its
/// manifest. For sending the set to a scanner host.
pub fn installed_files(inst: &Installed) -> Result<Vec<(Role, Vec<u8>)>> {
    let kit = inst
        .manifest
        .kit()
        .ok_or_else(|| Error::Firmware(format!("unknown set {}", inst.manifest.model)))?;
    kit.roles()
        .iter()
        .map(|&role| {
            let rec = inst.manifest.file(role).ok_or_else(|| {
                Error::Firmware(format!("manifest lists no {}", role.file_name()))
            })?;
            let data = std::fs::read(inst.dir.join(&rec.name))?;
            if sha256_hex(&data) != rec.sha256 {
                return Err(Error::Firmware(format!(
                    "{} changed since it was imported; import it again",
                    rec.name
                )));
            }
            Ok((role, data))
        })
        .collect()
}

/// Checks a set another machine sent (a Flexdrum app to its scanner host) as an import checks
/// what it finds: the same structural checks and known hashes. `source` names where it came
/// from, for the manifest. Nothing is stored; [`store`] the result.
pub fn receive(source: &str, files: Vec<(Role, Vec<u8>)>) -> Result<Checked> {
    let mut seen = Vec::new();
    for (role, data) in &files {
        if seen.contains(role) {
            return Err(Error::Firmware(format!(
                "{} was sent twice",
                role.file_name()
            )));
        }
        if data.len() as u64 > MAX_FIRMWARE {
            return Err(Error::Firmware(format!(
                "{} is {} bytes, too large for firmware",
                role.file_name(),
                data.len()
            )));
        }
        seen.push(*role);
    }
    // The kit all the files are of; an incomplete one fails with what is missing.
    let kit = Kit::ALL
        .into_iter()
        .find(|k| seen.iter().all(|r| k.roles().contains(r)))
        .ok_or_else(|| Error::Firmware("the files are not of one scanner family".into()))?;
    let found: Vec<Found> = files
        .into_iter()
        .map(|(role, data)| Found {
            role,
            origin: format!("{source}/{}", role.file_name()),
            data,
        })
        .collect();
    choose_kit(kit, source, &found).map_err(|e| {
        Error::Firmware(format!(
            "No usable {} firmware in {source}: {e}.",
            model_names(kit, &[])
        ))
    })
}

pub(super) fn base_name(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or(name)
}

/// Largest firmware file taken (all known ones are at most 128 KiB).
const MAX_FIRMWARE: u64 = 4 << 20;
/// Largest nested container read into memory.
const MAX_BUFFER: u64 = 512 << 20;
/// How deep containers nest (zip in zip in exe ...).
const MAX_DEPTH: usize = 5;
/// Folder levels walked.
const MAX_DIR_DEPTH: usize = 16;
/// Files and entries looked at in one import.
const MAX_ENTRIES: usize = 200_000;

/// Names worth opening while walking a folder or archive.
fn container_name(base: &str) -> bool {
    let lower = base.to_ascii_lowercase();
    [
        ".zip", ".exe", ".gz", ".pax", ".cpio", ".cab", ".dmg", ".pkg", ".mpkg",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
        // The payload of a component package inside a flat .pkg/.mpkg.
        || lower == "payload"
}

struct Scanner<'a> {
    found: Vec<Found>,
    /// Hints about sources that could not be read (disk images, flat packages).
    notes: Vec<String>,
    progress: &'a mut dyn FnMut(&str),
    entries: usize,
    /// The parts of the Windows driver package, when the import wants it.
    drivers: Option<super::driver::Seen>,
    profiles: super::profiles::Seen,
}

impl Scanner<'_> {
    fn count(&mut self) -> Result<()> {
        self.entries += 1;
        if self.entries > MAX_ENTRIES {
            return Err(Error::Firmware(
                "too many files; choose the FlexColor installer or program folder itself".into(),
            ));
        }
        Ok(())
    }

    /// The file is firmware, a scanner profile, or part of the Windows driver package that this
    /// import wants.
    fn wants(&self, name: &str) -> bool {
        Role::for_name(name).is_some()
            || super::profiles::wanted(name)
            || self.drivers.is_some() && super::driver::wanted(name)
    }

    /// The import wants the driver package and has not come across all of it.
    fn driver_due(&self) -> bool {
        (self.drivers.as_ref()).is_some_and(|seen| seen.package("").is_none())
    }

    fn note(&mut self, note: &str) {
        if !self.notes.iter().any(|n| n == note) {
            self.notes.push(note.into());
        }
    }

    /// Keeps the wanted files in `dir` and below, and lists the archives there in `archives`,
    /// with their origins. A file or folder that cannot be read is skipped, except the first.
    fn walk(
        &mut self,
        dir: &Path,
        origin: &str,
        depth: usize,
        archives: &mut Vec<(PathBuf, String)>,
    ) -> Result<()> {
        if depth > MAX_DIR_DEPTH {
            return Ok(());
        }
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if depth > 0 => {
                log::debug!("skipping {origin}: {e}");
                return Ok(());
            }
            Err(e) => return Err(e.into()),
        };
        let mut entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            self.count()?;
            let name = e.file_name().to_string_lossy().into_owned();
            let path = e.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            let origin = format!("{origin}/{name}");
            if meta.is_dir() {
                self.walk(&path, &origin, depth + 1, archives)?;
            } else if meta.is_file() && self.wants(&name) {
                let read = std::fs::File::open(&path)
                    .map_err(Error::from)
                    .and_then(|mut f| self.consider(&name, origin.clone(), &mut f, 0, false));
                if let Err(e) = read {
                    self.note(&format!("{origin} could not be read: {e}."));
                }
            } else if meta.is_file() && container_name(&name) {
                archives.push((path, origin));
            }
        }
        Ok(())
    }

    /// One file or archive entry: kept when it is a firmware file, opened when it may hold one.
    /// `explicit`: the user chose it, so open it whatever its name.
    fn consider(
        &mut self,
        name: &str,
        origin: String,
        r: &mut dyn Read,
        depth: usize,
        explicit: bool,
    ) -> Result<()> {
        let base = base_name(name);
        // AppleDouble files from zips made on a Mac.
        if base.starts_with("._") {
            return Ok(());
        }
        if let Some(role) = Role::for_name(base) {
            let mut data = Vec::new();
            r.take(MAX_FIRMWARE + 1).read_to_end(&mut data)?;
            if data.len() as u64 <= MAX_FIRMWARE {
                self.found.push(Found { role, origin, data });
            }
            return Ok(());
        }
        if let Some(seen) = &mut self.drivers
            && super::driver::wanted(base)
        {
            let mut data = Vec::new();
            let read = r.take(super::driver::MAX_FILE + 1).read_to_end(&mut data);
            // The firmware after it is of use without the driver.
            if let Err(e) = read {
                log::debug!("skipping {origin}: {e}");
            } else if data.len() as u64 <= super::driver::MAX_FILE {
                seen.add(base, origin, data);
            }
            return Ok(());
        }
        if super::profiles::wanted(base) {
            let mut data = Vec::new();
            let read = r.take(super::profiles::MAX_FILE + 1).read_to_end(&mut data);
            // The firmware after it is of use without the profile.
            if let Err(e) = read {
                log::debug!("skipping {origin}: {e}");
            } else if data.len() as u64 <= super::profiles::MAX_FILE {
                self.profiles.add(base, origin, data);
            }
            return Ok(());
        }
        if depth >= MAX_DEPTH || !(explicit || container_name(base)) {
            return Ok(());
        }
        (self.progress)(&format!("Reading {base}"));
        let result = self.container(origin.clone(), r, depth);
        // A damaged archive somewhere inside the source is skipped, not fatal.
        if explicit || self.entries > MAX_ENTRIES {
            return result;
        }
        if let Err(e) = result {
            log::debug!("skipping {origin}: {e}");
        }
        Ok(())
    }

    fn container(&mut self, origin: String, r: &mut dyn Read, depth: usize) -> Result<()> {
        let mut head = [0u8; 8];
        let n = read_up_to(r, &mut head)?;
        let head = &head[..n];
        let mut rest = head.chain(r);
        if head.starts_with(&[0x1F, 0x8B]) {
            let mut gz = flate2::read::MultiGzDecoder::new(rest);
            return self.container(origin, &mut gz, depth + 1);
        }
        // zlib (xar's "x-gzip" encoding): CMF 0x78 and a valid header check.
        if head.len() >= 2
            && head[0] == 0x78
            && (u16::from(head[0]) << 8 | u16::from(head[1])) % 31 == 0
        {
            let mut z = flate2::read::ZlibDecoder::new(rest);
            return self.container(origin, &mut z, depth + 1);
        }
        if head.starts_with(b"070707") || head.starts_with(b"07070") {
            return self.cpio(&origin, &mut rest, depth);
        }
        if head.starts_with(b"pbzx") {
            let data = pbzx(&mut rest)?;
            return self.container(origin, &mut Cursor::new(data), depth + 1);
        }
        let mut data = Vec::new();
        rest.take(MAX_BUFFER).read_to_end(&mut data)?;
        self.blob(&origin, &data, depth)
    }

    fn blob(&mut self, origin: &str, data: &[u8], depth: usize) -> Result<()> {
        if data.starts_with(b"xar!") {
            return self.xar(origin, data, depth);
        }
        if data.len() >= 512 && &data[data.len() - 512..data.len() - 508] == b"koly" {
            self.note("Disk images cannot be read directly: open the .dmg and choose the installer or FlexColor.app inside it.");
            return Ok(());
        }
        let mut opened = false;
        if let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(data)) {
            opened = true;
            for i in 0..zip.len() {
                self.count()?;
                let Ok(mut entry) = zip.by_index(i) else {
                    continue;
                };
                if !entry.is_file() {
                    continue;
                }
                let Ok(name) = entry.name().map(|n| n.to_string()) else {
                    continue;
                };
                self.consider(
                    &name,
                    format!("{origin}/{name}"),
                    &mut entry,
                    depth + 1,
                    false,
                )?;
            }
        }
        // CAB archives inside the file (installers append them to their .exe).
        let mut at = 0;
        while let Some(i) = find(&data[at..], b"MSCF\0\0\0\0") {
            let off = at + i;
            at = off + 8;
            let Ok(mut cab) = cab::Cabinet::new(Cursor::new(&data[off..])) else {
                continue;
            };
            opened = true;
            let names: Vec<String> = cab
                .folder_entries()
                .flat_map(|f| f.file_entries().map(|e| e.name().to_string()))
                .collect();
            for name in names {
                self.count()?;
                let wanted = self.wants(&name) || container_name(base_name(&name));
                if !wanted {
                    continue;
                }
                let Ok(mut reader) = cab.read_file(&name) else {
                    continue;
                };
                self.consider(
                    &name,
                    format!("{origin}/{name}"),
                    &mut reader,
                    depth + 1,
                    false,
                )?;
            }
        }
        if !opened && data.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
            self.note("Windows .msi packages cannot be read yet: install FlexColor and choose its program folder.");
        }
        Ok(())
    }

    /// A flat installer package (`.pkg` or `.mpkg`, a xar archive): every file in it, by path.
    /// Component packages' `Payload` files are gzip'd or pbzx cpio.
    fn xar(&mut self, origin: &str, data: &[u8], depth: usize) -> Result<()> {
        let bad = || Error::Firmware(format!("{origin}: damaged installer package"));
        let be = |r: std::ops::Range<usize>| -> Result<u64> {
            let b = data.get(r).ok_or_else(bad)?;
            Ok(b.iter().fold(0u64, |v, &x| v << 8 | u64::from(x)))
        };
        let header = be(4..6)? as usize;
        let toc_len = be(8..16)? as usize;
        let toc = data.get(header..header + toc_len).ok_or_else(bad)?;
        let mut xml = String::new();
        flate2::read::ZlibDecoder::new(toc)
            .take(64 << 20)
            .read_to_string(&mut xml)
            .map_err(|_| bad())?;
        let heap = &data[header + toc_len..];
        for f in xar_files(&xml) {
            self.count()?;
            let Some(body) = usize::try_from(f.offset)
                .ok()
                .zip(usize::try_from(f.length).ok())
                .and_then(|(o, l)| heap.get(o..o.checked_add(l)?))
            else {
                continue;
            };
            let origin = format!("{origin}/{}", f.path);
            if f.encoding.contains("bzip2") {
                self.note("This package uses bzip2 compression, which cannot be read yet: install it and choose FlexColor.app.");
                continue;
            }
            // "application/x-gzip" in xar is a zlib stream; container() recognises it.
            self.consider(&f.path, origin, &mut { body }, depth + 1, false)?;
        }
        Ok(())
    }

    /// A cpio stream (odc `070707` or newc `070701`/`070702`), read entry by entry.
    fn cpio(&mut self, origin: &str, r: &mut dyn Read, depth: usize) -> Result<()> {
        loop {
            let mut magic = [0u8; 6];
            if read_up_to(r, &mut magic)? < 6 {
                return Ok(());
            }
            let (mode, namesize, filesize, newc) = match &magic {
                b"070707" => {
                    let mut h = [0u8; 70];
                    r.read_exact(&mut h)?;
                    let oct = |s: &[u8]| parse_num(s, 8);
                    (oct(&h[12..18])?, oct(&h[53..59])?, oct(&h[59..70])?, false)
                }
                b"070701" | b"070702" => {
                    let mut h = [0u8; 104];
                    r.read_exact(&mut h)?;
                    let hex = |i: usize| parse_num(&h[i * 8..i * 8 + 8], 16);
                    (hex(1)?, hex(11)?, hex(6)?, true)
                }
                _ => return Err(Error::Firmware(format!("{origin}: damaged cpio archive"))),
            };
            let mut name = vec![0u8; namesize as usize];
            r.read_exact(&mut name)?;
            if newc {
                skip(r, pad4(110 + namesize))?;
            }
            let name = String::from_utf8_lossy(&name)
                .trim_end_matches('\0')
                .to_string();
            if name == "TRAILER!!!" {
                return Ok(());
            }
            self.count()?;
            let mut body = r.take(filesize);
            if mode & 0o170000 == 0o100000 {
                let shown = name.trim_start_matches("./");
                self.consider(
                    &name,
                    format!("{origin}/{shown}"),
                    &mut body,
                    depth + 1,
                    false,
                )?;
            }
            io::copy(&mut body, &mut io::sink())?;
            if newc {
                skip(r, pad4(filesize))?;
            }
        }
    }
}

/// One file in a xar table of contents.
#[derive(Debug, PartialEq)]
struct XarFile {
    path: String,
    offset: u64,
    length: u64,
    encoding: String,
}

/// The files (with data) in a xar table of contents, with their full paths.
fn xar_files(xml: &str) -> Vec<XarFile> {
    #[derive(Default)]
    struct Open {
        name: String,
        offset: Option<u64>,
        length: Option<u64>,
        encoding: String,
    }
    let unescape = |t: &str| {
        t.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&")
    };
    let mut out = Vec::new();
    let mut stack: Vec<Open> = Vec::new();
    // Inside <data> of the innermost file, and inside an <ea> (extended attribute, which has
    // its own offset and length).
    let (mut in_data, mut in_ea) = (false, 0usize);
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        let after = &rest[lt + 1..];
        let Some(gt) = after.find('>') else { break };
        let tag = &after[..gt];
        let text_end = after[gt + 1..].find('<').unwrap_or(after.len() - gt - 1);
        let text = after[gt + 1..gt + 1 + text_end].trim();
        let tag_name = tag
            .split(|c: char| c.is_whitespace() || c == '/')
            .find(|t| !t.is_empty())
            .unwrap_or("");
        let closing = tag.starts_with('/');
        let self_closing = tag.ends_with('/');
        match (tag_name, closing) {
            ("file", false) if !self_closing => stack.push(Open::default()),
            ("file", true) => {
                if let Some(f) = stack.pop()
                    && let (Some(offset), Some(length)) = (f.offset, f.length)
                {
                    let mut path: Vec<&str> = stack.iter().map(|o| o.name.as_str()).collect();
                    path.push(&f.name);
                    out.push(XarFile {
                        path: path.join("/"),
                        offset,
                        length,
                        encoding: f.encoding,
                    });
                }
            }
            ("ea", false) if !self_closing => in_ea += 1,
            ("ea", true) => in_ea = in_ea.saturating_sub(1),
            ("data", false) if !self_closing => in_data = true,
            ("data", true) => in_data = false,
            _ if closing || in_ea > 0 => {}
            ("name", _) if !in_data => {
                if let Some(f) = stack.last_mut() {
                    f.name = unescape(text);
                }
            }
            ("offset", _) if in_data => {
                if let Some(f) = stack.last_mut() {
                    f.offset = text.parse().ok();
                }
            }
            ("length", _) if in_data => {
                if let Some(f) = stack.last_mut() {
                    f.length = text.parse().ok();
                }
            }
            ("encoding", _) if in_data => {
                if let (Some(f), Some(i)) = (stack.last_mut(), tag.find("style=\"")) {
                    let v = &tag[i + 7..];
                    f.encoding = v[..v.find('"').unwrap_or(v.len())].to_string();
                }
            }
            _ => {}
        }
        rest = &after[gt + 1..];
    }
    out
}

/// Decodes a pbzx stream (Apple's chunked xz used for newer package payloads).
fn pbzx(r: &mut dyn Read) -> Result<Vec<u8>> {
    let bad = |what: &str| Error::Firmware(format!("damaged pbzx payload: {what}"));
    let mut word = [0u8; 8];
    let mut magic = [0u8; 4];
    r.read_exact(&mut magic)?;
    r.read_exact(&mut word)?;
    let mut out = Vec::new();
    loop {
        if read_up_to(r, &mut word)? < 8 {
            return Ok(out);
        }
        r.read_exact(&mut word)?;
        let len = u64::from_be_bytes(word);
        if out.len() as u64 + len > MAX_BUFFER {
            return Err(bad("too large"));
        }
        let mut chunk = Vec::new();
        r.take(len).read_to_end(&mut chunk)?;
        if chunk.len() as u64 != len {
            return Err(bad("cut short"));
        }
        if chunk.starts_with(&[0xFD, b'7', b'z', b'X', b'Z', 0]) {
            lzma_rust2::XzReader::new(&chunk[..], true)
                .take(MAX_BUFFER)
                .read_to_end(&mut out)
                .map_err(|e| bad(&e.to_string()))?;
        } else {
            out.extend_from_slice(&chunk);
        }
    }
}

fn pad4(n: u64) -> u64 {
    (4 - n % 4) % 4
}

fn skip(r: &mut dyn Read, n: u64) -> io::Result<()> {
    io::copy(&mut r.take(n), &mut io::sink()).map(|_| ())
}

fn parse_num(s: &[u8], radix: u32) -> Result<u64> {
    std::str::from_utf8(s)
        .ok()
        .and_then(|t| u64::from_str_radix(t, radix).ok())
        .ok_or_else(|| Error::Firmware("damaged cpio header".into()))
}

fn read_up_to(r: &mut dyn Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Made-up protocol 1 firmware for `kit` that passes the structural checks and is not firmware: for
/// a simulated scanner, which runs none, and for tests.
#[doc(hidden)]
pub fn synthetic_microcode(kit: Kit) -> Vec<u8> {
    let role = kit.roles()[0];
    let mut code = vec![0u8; MICROCODE_LEN];
    let revision = match role {
        Role::MicrocodePhoto => "M414",
        Role::MicrocodePrecision => "M333",
        _ => "M532",
    };
    let mut inquiry = MICROCODE_HEAD.to_vec();
    inquiry.extend(format!("{:<16}{revision}", microcode_product(role)).bytes());
    code[MICROCODE_INQUIRY..MICROCODE_INQUIRY + inquiry.len()].copy_from_slice(&inquiry);
    code
}

/// Writes made-up 949 FPGA files and protocol 1 files beside [`write_synthetic_848`]'s, as a
/// FlexColor folder has them. For tests and the UI harness only.
#[doc(hidden)]
pub fn write_synthetic_all(dir: &Path, os_version: u16) -> io::Result<()> {
    write_synthetic_848(dir, os_version)?;
    for (name, role, version) in [
        ("949main.BIT", Role::MainFpga949, 13u8),
        ("949ccd.BIT", Role::CcdFpga949, 5),
    ] {
        std::fs::write(dir.join(name), synthetic_bit(role, version))?;
    }
    for kit in [Kit::Photo, Kit::Precision, Kit::Progression] {
        std::fs::write(
            dir.join(kit.roles()[0].file_name()),
            synthetic_microcode(kit),
        )?;
    }
    Ok(())
}

/// Writes made-up 848 files that pass the structural checks but are not firmware (unknown
/// hashes, so they import as "checked"). For tests and the UI harness only.
#[doc(hidden)]
pub fn write_synthetic_848(dir: &Path, os_version: u16) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut os = vec![0u8; OS_CODE_LEN];
    os[0x100..0x10D].copy_from_slice(b"Flextight 848");
    os[0x112..0x115].copy_from_slice(format!("{os_version:03}").as_bytes());
    std::fs::write(dir.join("oscode.bin"), os)?;
    for (name, role, version) in [
        ("p3main.bit", Role::MainFpga, 10u8),
        ("p3ccd.bit", Role::CcdFpga, 3),
    ] {
        std::fs::write(dir.join(name), synthetic_bit(role, version))?;
    }
    Ok(())
}

fn synthetic_bit(role: Role, version: u8) -> Vec<u8> {
    let (design, part) = fpga_design(role);
    let mut b = vec![version];
    b.extend_from_slice(&BIT_MAGIC);
    for (key, text) in [
        (b'a', design),
        (b'b', part),
        (b'c', "2026/01/01"),
        (b'd', "00:00:00"),
    ] {
        b.push(key);
        b.extend_from_slice(&(text.len() as u16 + 1).to_be_bytes());
        b.extend_from_slice(text.as_bytes());
        b.push(0);
    }
    let mut body = vec![0xFF, 0xFF, 0xFF, 0xFF, 0xAA, 0x99, 0x55, 0x66];
    body.resize(256, 0);
    b.push(b'e');
    b.extend_from_slice(&(body.len() as u32).to_be_bytes());
    b.extend_from_slice(&body);
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("flextight-fw-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn quiet() -> impl FnMut(&str) {
        |_: &str| {}
    }

    fn inspect_848(source: &Path) -> Result<Checked> {
        inspect(source, &[Model::F848], &mut quiet()).map(|mut sets| sets.remove(0))
    }

    fn choose_848(found: &[Found], notes: &[String]) -> Result<Checked> {
        choose("src", found, notes, &[Model::F848]).map(|mut sets| sets.remove(0))
    }

    #[test]
    fn names_match_in_any_case_and_folder() {
        assert_eq!(Role::for_name("oscode.bin"), Some(Role::OsCode));
        assert_eq!(Role::for_name("A/B\\OSCODE.BIN"), Some(Role::OsCode));
        assert_eq!(Role::for_name("x/P3Main.BIT"), Some(Role::MainFpga));
        assert_eq!(Role::for_name("p3ccd.bit"), Some(Role::CcdFpga));
        assert_eq!(Role::for_name("949MAIN.bit"), Some(Role::MainFpga949));
        assert_eq!(Role::for_name("win/main.BIT"), Some(Role::MainFpga949));
        assert_eq!(Role::for_name("Microcod.DTP"), Some(Role::MicrocodePhoto));
        assert_eq!(Role::for_name("oscode184.bin"), None);
    }

    #[test]
    fn synthetic_files_pass_the_structure_checks_but_are_not_known() {
        let d = tmp("synth");
        write_synthetic_848(&d, 185).unwrap();
        let checked = inspect_848(&d).unwrap();
        let m = &checked.manifest;
        assert!(!m.verified());
        assert_eq!(m.file(Role::OsCode).unwrap().version, "R185");
        assert_eq!(m.file(Role::MainFpga).unwrap().version, "v10");
        assert_eq!(m.file(Role::CcdFpga).unwrap().version, "v3");
        assert_eq!(m.warnings.len(), 1);
        assert!(m.warnings[0].contains("OSCode.BIN, P3Main.bit, P3CCD.bit"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn structure_checks_refuse_damaged_files() {
        assert!(check(Role::OsCode, &[0u8; 100]).is_err());
        assert!(check(Role::OsCode, &vec![0u8; OS_CODE_LEN]).is_err());
        let main = synthetic_bit(Role::MainFpga, 10);
        assert!(check(Role::MainFpga, &main).is_ok());
        // The main FPGA file is not a CCD one.
        assert!(check(Role::CcdFpga, &main).is_err());
        // Cut short, a zero version, a lost sync word.
        assert!(check(Role::MainFpga, &main[..main.len() - 1]).is_err());
        let mut v0 = main.clone();
        v0[0] = 0;
        assert!(check(Role::MainFpga, &v0).is_err());
        let mut nosync = main.clone();
        let at = find(&nosync, &[0xAA, 0x99, 0x55, 0x66]).unwrap();
        nosync[at] = 0;
        assert!(check(Role::MainFpga, &nosync).is_err());
    }

    #[test]
    fn a_949_bitstream_is_not_an_848_one() {
        for (p3, p949, v3, v949) in [
            (Role::MainFpga, Role::MainFpga949, 10, 13),
            (Role::CcdFpga, Role::CcdFpga949, 3, 5),
        ] {
            let (old, new) = (synthetic_bit(p3, v3), synthetic_bit(p949, v949));
            assert!(check(p3, &old).is_ok() && check(p949, &new).is_ok());
            let e = check(p3, &new).unwrap_err();
            assert!(e.contains("is for the Flextight 949"), "{e}");
            let e = check(p949, &old).unwrap_err();
            assert!(e.contains("is for the Flextight 848"), "{e}");
        }
    }

    #[test]
    fn protocol_1_firmware_is_checked_by_length_and_identification() {
        for (kit, role, version) in [
            (Kit::Photo, Role::MicrocodePhoto, "M414"),
            (Kit::Precision, Role::MicrocodePrecision, "M333"),
            (Kit::Progression, Role::MicrocodeProgression, "M532"),
        ] {
            let code = synthetic_microcode(kit);
            assert_eq!(check(role, &code).as_deref(), Ok(version));
            assert!(check(role, &code[1..]).is_err());
            assert!(check(role, &vec![0; MICROCODE_LEN]).is_err());
        }
        // Another family's file under this one's name.
        let e = check(Role::MicrocodePhoto, &synthetic_microcode(Kit::Precision)).unwrap_err();
        assert!(e.contains("FlexTight II"), "{e}");
    }

    #[test]
    fn unknown_protocol_1_firmware_does_not_replace_a_good_set() {
        let (src, root) = (tmp("unknown-src"), tmp("unknown-root"));
        let file = src.join(Role::MicrocodePhoto.file_name());
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(&file, synthetic_microcode(Kit::Photo)).unwrap();
        import(&src, &root, &[Model::Photo], &mut quiet()).unwrap();
        let good = installed(&root, Kit::Photo).unwrap().unwrap();
        // It names the right scanner, but one byte of the code is another.
        let mut code = synthetic_microcode(Kit::Photo);
        code[MICROCODE_LEN - 1] ^= 1;
        std::fs::write(&file, code).unwrap();
        let e = import(&src, &root, &[Model::Photo], &mut quiet()).unwrap_err();
        assert!(e.to_string().contains("does not know"), "{e}");
        let kept = installed(&root, Kit::Photo).unwrap().unwrap();
        assert_eq!(kept.manifest, good.manifest);
        let _ = std::fs::remove_dir_all(&src);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn one_import_stores_the_firmware_of_every_scanner() {
        let (src, root) = (tmp("kits-src"), tmp("kits-root"));
        write_synthetic_all(&src, 185).unwrap();
        // FlexColor's folder also has a ccd.bit that is no 949 file.
        std::fs::write(src.join("ccd.bit"), b"something else").unwrap();
        let stored = import(&src, &root, &[Model::F848], &mut quiet()).unwrap();
        let folders: Vec<&str> = stored.iter().map(|m| m.model.as_str()).collect();
        assert_eq!(folders, Kit::ALL.map(Kit::folder));
        // The set of the chosen scanner is stored first.
        std::fs::remove_dir_all(&root).unwrap();
        let stored = import(&src, &root, &[Model::Photo], &mut quiet()).unwrap();
        assert_eq!(stored[0].kit(), Some(Kit::Photo));
        assert_eq!(stored.len(), Kit::ALL.len());
        // Each family gets its own files.
        for (model, kit) in [
            (Model::Photo, Kit::Photo),
            (Model::Precision2, Kit::Precision),
            (Model::Progression3, Kit::Progression),
        ] {
            assert_eq!(
                load_microcode(&root, model).unwrap(),
                synthetic_microcode(kit)
            );
        }
        assert!(load_microcode(&root, Model::F848).is_err());
        let version = |kit, role| {
            let set = installed(&root, kit).unwrap().unwrap();
            set.manifest.file(role).unwrap().version.clone()
        };
        assert_eq!(version(Kit::P3, Role::MainFpga), "v10");
        assert_eq!(version(Kit::P949, Role::MainFpga949), "v13");
        // Each set goes to a scanner host as a set of its own.
        for kit in Kit::ALL {
            let files = installed_files(&installed(&root, kit).unwrap().unwrap()).unwrap();
            assert_eq!(receive("Mac", files).unwrap().manifest.kit(), Some(kit));
        }
        for d in [src, root] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn a_missing_file_matters_only_for_a_chosen_model() {
        let (src, root) = (tmp("miss-src"), tmp("miss-root"));
        write_synthetic_848(&src, 185).unwrap();
        assert!(import(&src, &root, &[Model::F646], &mut quiet()).is_ok());
        let _ = std::fs::remove_dir_all(&root);
        let e = import(&src, &root, &[Model::F848, Model::Photo], &mut quiet())
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("Flextight Photo")
                && e.contains("microcod.dtp")
                && !e.contains("Flextight 848"),
            "{e}"
        );
        // Nothing is stored when a set is missing.
        assert!(installed(&root, Kit::P3).unwrap().is_none());
        let e = load_microcode(&root, Model::Precision2).unwrap_err();
        assert!(e.to_string().contains("Flextight Precision II"), "{e}");
        let _ = std::fs::remove_dir_all(&src);
    }

    #[test]
    fn with_no_model_any_set_will_do() {
        let (src, root) = (tmp("any-src"), tmp("any-root"));
        let e = import(&src, &root, &[], &mut quiet()).unwrap_err();
        assert!(e.to_string().contains("No usable firmware"), "{e}");
        let file = src.join(Role::MicrocodePhoto.file_name());
        std::fs::write(&file, synthetic_microcode(Kit::Photo)).unwrap();
        let stored = import(&src, &root, &[], &mut quiet()).unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].kit(), Some(Kit::Photo));
        // What is left out is said, and a damaged file is named when there is nothing else.
        std::fs::write(src.join("oscode.bin"), b"cut short").unwrap();
        let mut said = Vec::new();
        import(&src, &root, &[], &mut |m: &str| said.push(m.to_string())).unwrap();
        assert!(
            said.iter()
                .any(|m| m.contains("Flextight 848") && m.contains("9 bytes")),
            "{said:?}"
        );
        std::fs::remove_file(&file).unwrap();
        let e = import(&src, &root, &[], &mut quiet()).unwrap_err();
        assert!(e.to_string().contains("9 bytes"), "{e}");
        for d in [src, root] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn a_scanner_nobody_chose_does_not_stop_the_import() {
        let (src, root) = (tmp("block-src"), tmp("block-root"));
        write_synthetic_all(&src, 185).unwrap();
        // A file where the 848's folder goes: that set cannot be stored.
        std::fs::write(root.join("848"), b"in the way").unwrap();
        let stored = import(&src, &root, &[Model::Photo], &mut quiet()).unwrap();
        assert_eq!(stored.len(), Kit::ALL.len() - 1);
        assert!(installed(&root, Kit::Photo).unwrap().is_some());
        assert!(import(&src, &root, &[Model::F848], &mut quiet()).is_err());
        for d in [src, root] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn a_set_nobody_asked_for_does_not_replace_a_stored_one() {
        let (src, root) = (tmp("keep-src"), tmp("keep-root"));
        write_synthetic_all(&src, 185).unwrap();
        import(&src, &root, &[Model::F848], &mut quiet()).unwrap();
        // An older FlexColor for the Photo: the 848's and the 949's sets stay.
        write_synthetic_all(&src, 181).unwrap();
        let stored = import(&src, &root, &[Model::Photo], &mut quiet()).unwrap();
        assert_eq!(stored.len(), 1);
        // Nor with no scanner named.
        assert!(import(&src, &root, &[], &mut quiet()).unwrap().is_empty());
        let os = |kit| {
            let set = installed(&root, kit).unwrap().unwrap();
            set.manifest.file(Role::OsCode).unwrap().version.clone()
        };
        assert_eq!((os(Kit::P3), os(Kit::P949)), ("R185".into(), "R185".into()));
        // The 848 is asked for now, and the damaged set of the 949 is replaced too.
        std::fs::write(root.join("949").join(OS_CODE), b"x").unwrap();
        import(&src, &root, &[Model::F848], &mut quiet()).unwrap();
        assert_eq!((os(Kit::P3), os(Kit::P949)), ("R181".into(), "R181".into()));
        for d in [src, root] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn known_hashes_win_and_misses_are_reported() {
        let d = tmp("pick");
        write_synthetic_848(&d, 185).unwrap();
        let mut found: Vec<Found> = Kit::P3
            .roles()
            .iter()
            .map(|&role| Found {
                role,
                origin: role.file_name().into(),
                data: std::fs::read(d.join(role.file_name().to_ascii_lowercase())).unwrap(),
            })
            .collect();
        // An older OS code is passed over for the newer one, with no warning about age.
        let mut old = found[0].data.clone();
        old[0x112..0x115].copy_from_slice(b"184");
        found.push(Found {
            role: Role::OsCode,
            origin: "old".into(),
            data: old.clone(),
        });
        let c = choose_848(&found, &[]).unwrap();
        assert_eq!(c.manifest.file(Role::OsCode).unwrap().version, "R185");
        assert!(!c.manifest.warnings.iter().any(|w| w.contains("older")));
        // Only the old one: accepted with a warning.
        found.retain(|f| f.role != Role::OsCode || f.origin == "old");
        let c = choose_848(&found, &[]).unwrap();
        assert!(c.manifest.warnings.iter().any(|w| w.contains("R184")));
        // A missing file fails and names it, with any notes.
        found.retain(|f| f.role != Role::CcdFpga);
        let e = choose_848(&found, &["Hint.".into()])
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("P3CCD.bit") && e.contains("not found") && e.contains("Hint."),
            "{e}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn hash_table_entries_are_sha256_hex() {
        for k in KNOWN {
            assert_eq!(k.sha256.len(), 64);
            assert!(k.sha256.bytes().all(|c| c.is_ascii_hexdigit()));
        }
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn stores_and_reads_back_a_set_and_notices_changes() {
        let src = tmp("store-src");
        let root = tmp("store-root");
        write_synthetic_848(&src, 185).unwrap();
        assert!(installed(&root, Kit::P3).unwrap().is_none());
        let m = import(&src, &root, &[Model::F848], &mut quiet())
            .unwrap()
            .remove(0);
        let inst = installed(&root, Kit::P3).unwrap().unwrap();
        assert_eq!(inst.manifest, m);
        let set = crate::firmware::FirmwareSet::load(&inst.dir, Kit::P3).unwrap();
        assert_eq!(set.os_version(), Some(185));
        // Importing again replaces the set.
        import(&src, &root, &[Model::F848], &mut quiet()).unwrap();
        assert!(installed(&root, Kit::P3).unwrap().is_some());
        std::fs::write(inst.dir.join(MAIN_FPGA), b"x").unwrap();
        assert!(installed(&root, Kit::P3).is_err());
        let _ = std::fs::remove_dir_all(&src);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_sent_set_is_checked_like_an_import() {
        let src = tmp("send-src");
        let root = tmp("send-root");
        let other = tmp("send-other");
        write_synthetic_848(&src, 185).unwrap();
        import(&src, &root, &[Model::F848], &mut quiet()).unwrap();
        let inst = installed(&root, Kit::P3).unwrap().unwrap();
        let files = installed_files(&inst).unwrap();
        assert_eq!(
            files.iter().map(|(r, _)| *r).collect::<Vec<_>>(),
            Kit::P3.roles().to_vec()
        );
        // The receiving end checks and stores the same set.
        let checked = receive("Mac", files.clone()).unwrap();
        assert_eq!(checked.manifest.source, "Mac");
        store(&checked, &other).unwrap();
        let got = installed(&other, Kit::P3).unwrap().unwrap();
        assert_eq!(
            got.manifest
                .files
                .iter()
                .map(|f| &f.sha256)
                .collect::<Vec<_>>(),
            inst.manifest
                .files
                .iter()
                .map(|f| &f.sha256)
                .collect::<Vec<_>>()
        );
        // A missing, doubled or broken file is refused.
        assert!(receive("Mac", files[..2].to_vec()).is_err());
        let mut twice = files.clone();
        twice.push(files[0].clone());
        assert!(receive("Mac", twice).is_err());
        let mut broken = files.clone();
        broken[0].1.truncate(100);
        assert!(receive("Mac", broken).is_err());
        // A file changed on disk is not sent.
        std::fs::write(inst.dir.join(OS_CODE), b"x").unwrap();
        assert!(installed_files(&inst).is_err());
        for d in [src, root, other] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// A cpio (odc) archive holding `files`.
    fn odc(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut entry = |name: &str, data: &[u8], mode: u32| {
            out.extend_from_slice(b"070707");
            write!(
                out,
                "{:06o}{:06o}{:06o}{:06o}{:06o}{:06o}{:06o}{:011o}{:06o}{:011o}",
                0,
                1,
                mode,
                0,
                0,
                1,
                0,
                0,
                name.len() + 1,
                data.len()
            )
            .unwrap();
            out.extend_from_slice(name.as_bytes());
            out.push(0);
            out.extend_from_slice(data);
        };
        entry("./FlexColor.app", &[], 0o040755);
        for (n, d) in files {
            entry(n, d, 0o100644);
        }
        entry("TRAILER!!!", &[], 0);
        out
    }

    /// ifeign's case (#889): the file next to an archive.
    #[test]
    fn a_file_beside_archives_is_found_before_they_are_read() {
        let dir = tmp("beside");
        std::fs::create_dir_all(&dir).unwrap();
        let code = synthetic_microcode(Kit::Photo);
        std::fs::write(dir.join("microcod.dtp"), &code).unwrap();
        // One archive is damaged and one sorts before the file and holds another scanner's.
        std::fs::write(dir.join("a.zip"), b"PK\x03\x04 cut short").unwrap();
        let other = synthetic_microcode(Kit::Precision);
        std::fs::write(dir.join("b.zip"), zip_of(&[("MICROCOD.3XX", &other)])).unwrap();
        let sets = inspect(&dir, &[Model::Photo], &mut quiet()).unwrap();
        assert_eq!(sets[0].data, [(Role::MicrocodePhoto, code)]);
        // What the folder has, and what only an archive has.
        let sets = inspect(&dir, &[Model::Photo, Model::Precision], &mut quiet()).unwrap();
        assert_eq!(sets.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_a_zipped_mac_installer_payload() {
        let d = tmp("mac");
        write_synthetic_848(&d, 185).unwrap();
        let read = |n: &str| std::fs::read(d.join(n)).unwrap();
        let (os, main, ccd) = (read("oscode.bin"), read("p3main.bit"), read("p3ccd.bit"));
        let cpio = odc(&[
            (
                "./FlexColor.app/Contents/Resources/Firmware/oscode.bin",
                &os,
            ),
            ("./FlexColor.app/Contents/Resources/Firmware/README", b"x"),
            (
                "./FlexColor.app/Contents/Resources/Firmware/p3main.bit",
                &main,
            ),
            (
                "./FlexColor.app/Contents/Resources/Firmware/p3ccd.bit",
                &ccd,
            ),
        ]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&cpio).unwrap();
        let gz = gz.finish().unwrap();
        let zip_path = d.join("FlexColor installer.zip");
        let mut zw = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file(
            "Installer.mpkg/Contents/Packages/fc.pkg/Contents/Archive.pax.gz",
            opts,
        )
        .unwrap();
        zw.write_all(&gz).unwrap();
        zw.start_file("__MACOSX/Installer.mpkg/._oscode.bin", opts)
            .unwrap();
        zw.write_all(b"junk").unwrap();
        zw.finish().unwrap();
        let c = inspect_848(&zip_path).unwrap();
        assert_eq!(
            c.manifest.file(Role::OsCode).unwrap().origin,
            "FlexColor installer.zip/Installer.mpkg/Contents/Packages/fc.pkg/Contents/Archive.pax.gz/FlexColor.app/Contents/Resources/Firmware/oscode.bin"
        );
        assert_eq!(c.data.len(), 3);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The three synthetic 848 files, by their installer names.
    fn synthetic_files(tag: &str) -> Vec<(String, Vec<u8>)> {
        let d = tmp(tag);
        write_synthetic_848(&d, 185).unwrap();
        let files = ["oscode.bin", "p3main.bit", "p3ccd.bit"]
            .iter()
            .map(|n| (n.to_string(), std::fs::read(d.join(n)).unwrap()))
            .collect();
        let _ = std::fs::remove_dir_all(&d);
        files
    }

    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in entries {
            zw.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap().into_inner()
    }

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(data).unwrap();
        gz.finish().unwrap()
    }

    fn zlib(data: &[u8]) -> Vec<u8> {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(data).unwrap();
        z.finish().unwrap()
    }

    /// The FlexColor.app payload as a cpio archive.
    fn app_cpio(files: &[(String, Vec<u8>)]) -> Vec<u8> {
        let paths: Vec<(String, &[u8])> = files
            .iter()
            .map(|(n, d)| {
                (
                    format!("./FlexColor.app/Contents/Resources/Firmware/{n}"),
                    d.as_slice(),
                )
            })
            .collect();
        let refs: Vec<(&str, &[u8])> = paths.iter().map(|(p, d)| (p.as_str(), *d)).collect();
        odc(&refs)
    }

    /// A flat (xar) product .mpkg holding one component package whose Payload is `payload`.
    fn flat_mpkg(payload: &[u8]) -> Vec<u8> {
        let dist = zlib(b"<installer-gui-script/>");
        let payload_z = zlib(payload);
        // Heap: the TOC checksum (20 bytes), Distribution, the component's Payload.
        let ck = 20;
        let toc = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<xar><toc><checksum style="sha1"><offset>0</offset><size>20</size></checksum>
<file id="1"><data><length>{dl}</length><offset>{ck}</offset><size>23</size>
<encoding style="application/x-gzip"/></data><name>Distribution</name><type>file</type></file>
<file id="2"><name>flexcolor48.pkg</name><type>directory</type>
<file id="3"><ea><name>com.apple.x</name><offset>0</offset><length>3</length></ea>
<data><length>{pl}</length><offset>{po}</offset><size>{ps}</size>
<encoding style="application/x-gzip"/></data><name>Payload</name><type>file</type></file>
</file></toc></xar>"#,
            dl = dist.len(),
            pl = payload_z.len(),
            po = ck + dist.len(),
            ps = payload.len(),
        );
        let toc_z = zlib(toc.as_bytes());
        let mut x = b"xar!".to_vec();
        x.extend_from_slice(&28u16.to_be_bytes());
        x.extend_from_slice(&1u16.to_be_bytes());
        x.extend_from_slice(&(toc_z.len() as u64).to_be_bytes());
        x.extend_from_slice(&(toc.len() as u64).to_be_bytes());
        x.extend_from_slice(&1u32.to_be_bytes());
        x.extend_from_slice(&toc_z);
        x.extend_from_slice(&[0u8; 20]);
        x.extend_from_slice(&dist);
        x.extend_from_slice(&payload_z);
        x
    }

    /// A pbzx stream: the first half of `data` as an xz chunk, the rest stored.
    fn pbzx_of(data: &[u8]) -> Vec<u8> {
        let (a, b) = data.split_at(data.len() / 2);
        let mut xz =
            lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
        xz.write_all(a).unwrap();
        let xz = xz.finish().unwrap();
        let mut out = b"pbzx".to_vec();
        out.extend_from_slice(&(16u64 << 20).to_be_bytes());
        for chunk in [xz.as_slice(), b] {
            out.extend_from_slice(&(16u64 << 20).to_be_bytes());
            out.extend_from_slice(&(chunk.len() as u64).to_be_bytes());
            out.extend_from_slice(chunk);
        }
        out
    }

    /// An Advanced Installer style exe: a PE stub with a CAB appended.
    fn installer_exe(files: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut builder = cab::CabinetBuilder::new();
        let folder = builder.add_folder(cab::CompressionType::MsZip);
        folder.add_file("readme.txt");
        for (n, _) in files {
            folder.add_file(n.clone());
        }
        let mut w = builder.build(Cursor::new(Vec::new())).unwrap();
        while let Some(mut f) = w.next_file().unwrap() {
            let name = f.file_name().to_string();
            let data = files
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, d)| d.clone())
                .unwrap_or_else(|| b"FlexColor".to_vec());
            f.write_all(&data).unwrap();
        }
        let cab = w.finish().unwrap().into_inner();
        let mut exe = b"MZ".to_vec();
        exe.resize(4096, 0x90);
        exe.extend_from_slice(&cab);
        exe
    }

    /// The Windows download's setup: a self-extracting zip holding the installer exe.
    fn setup_exe(files: &[(String, Vec<u8>)]) -> Vec<u8> {
        let inner = installer_exe(files);
        let mut exe = b"MZ".to_vec();
        exe.resize(8192, 0x90);
        exe.extend_from_slice(&zip_of(&[
            ("x86/install.exe", b"MZ stub"),
            ("fc/FlexColor_Installer.exe", &inner),
        ]));
        exe
    }

    fn check_source(dir: &Path, name: &str, bytes: &[u8]) -> Checked {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        let c = inspect_848(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(c.data.len(), 3, "{name}");
        assert_eq!(c.manifest.file(Role::OsCode).unwrap().version, "R185");
        c
    }

    #[test]
    fn reads_every_download_shape() {
        let files = synthetic_files("shapes-src");
        let d = tmp("shapes");
        let cpio = app_cpio(&files);
        // Mac: a bare flat .mpkg (gzip'd and pbzx payloads), and either kind of .mpkg in a zip,
        // whatever the zip is called.
        let flat = flat_mpkg(&gzip(&cpio));
        check_source(&d, "FlexColor 4.8.13 Installer.mpkg", &flat);
        check_source(&d, "flat-pbzx.mpkg", &flat_mpkg(&pbzx_of(&cpio)));
        let c = check_source(
            &d,
            "download.zip",
            &zip_of(&[("FlexColor 4.8.13 Installer.mpkg", &flat)]),
        );
        assert!(
            c.manifest.file(Role::MainFpga).unwrap().origin.ends_with(
                "Installer.mpkg/flexcolor48.pkg/Payload/FlexColor.app/Contents/Resources/Firmware/p3main.bit"
            ),
            "{:?}",
            c.manifest
        );
        let pax = gzip(&cpio);
        check_source(
            &d,
            "mac.zip",
            &zip_of(&[(
                "FlexColor 4.8.13 Installer.mpkg/Contents/Packages/flexcolor48.pkg/Contents/Archive.pax.gz",
                &pax,
            )]),
        );
        // A bundle .mpkg is a folder.
        let bundle = d.join("Bundle.mpkg/Contents/Packages/flexcolor48.pkg/Contents");
        std::fs::create_dir_all(&bundle).unwrap();
        std::fs::write(bundle.join("Archive.pax.gz"), &pax).unwrap();
        let c = inspect_848(&d.join("Bundle.mpkg")).unwrap();
        assert_eq!(c.data.len(), 3);
        // Windows: the bare installer, the setup that wraps it, and the downloaded zip.
        check_source(&d, "FlexColor_Installer.exe", &installer_exe(&files));
        let setup = setup_exe(&files);
        check_source(&d, "SetupFlexColor4891.exe", &setup);
        let c = check_source(
            &d,
            "flexcolor.zip",
            &zip_of(&[("fc4891win/SetupFlexColor4891.exe", &setup)]),
        );
        assert_eq!(
            c.manifest.file(Role::CcdFpga).unwrap().origin,
            "flexcolor.zip/fc4891win/SetupFlexColor4891.exe/fc/FlexColor_Installer.exe/p3ccd.bit"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn xar_toc_paths_skip_extended_attributes() {
        let toc = r#"<xar><toc><file id="1"><name>a &amp; b.pkg</name>
<file id="2"><ea><offset>5</offset><length>9</length></ea><name>Payload</name>
<data><offset>7</offset><length>3</length><encoding style="application/octet-stream"/></data>
</file></file></toc></xar>"#;
        assert_eq!(
            xar_files(toc),
            vec![XarFile {
                path: "a & b.pkg/Payload".into(),
                offset: 7,
                length: 3,
                encoding: "application/octet-stream".into(),
            }]
        );
    }

    #[test]
    fn a_damaged_archive_inside_a_folder_is_skipped() {
        let d = tmp("damaged");
        write_synthetic_848(&d, 185).unwrap();
        std::fs::write(d.join("broken.zip"), b"PK\x03\x04 not a zip").unwrap();
        std::fs::write(d.join("broken.gz"), [0x1F, 0x8B, 0, 1, 2]).unwrap();
        assert_eq!(inspect_848(&d).unwrap().data.len(), 3);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn refuses_disk_images_with_a_hint() {
        let d = tmp("dmg");
        let mut img = vec![0u8; 4096];
        let n = img.len();
        img[n - 512..n - 508].copy_from_slice(b"koly");
        std::fs::write(d.join("FlexColor.dmg"), img).unwrap();
        let e = inspect_848(&d.join("FlexColor.dmg"))
            .unwrap_err()
            .to_string();
        assert!(e.contains("open the .dmg"), "{e}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The real installers, when the user has them in ~/Downloads (never committed). Both give
    /// the same, known 848 set.
    #[test]
    fn real_installers_give_the_same_verified_set() {
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
            return;
        };
        let mut sets = Vec::new();
        for name in [
            "flexcolor-4.8.13-installer.zip",
            "flexcolor-windows.zip",
            "fc4891win/SetupFlexColor4891.exe",
            "FlexColor 4.8.13 Installer.mpkg",
        ] {
            let path = home.join("Downloads").join(name);
            if !path.exists() {
                eprintln!("skipping {}: not present", path.display());
                continue;
            }
            let c = inspect_848(&path).unwrap();
            assert!(c.manifest.verified(), "{name}: {:?}", c.manifest);
            sets.push(c.data);
        }
        // tools/re/extract.sh output; FLEXDRUM_VENDOR_DIR points a worktree at the main checkout's.
        let vendor = std::env::var_os("FLEXDRUM_VENDOR_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor"));
        for dir in [
            "flexcolor48/FlexColor.app",
            "win/files",
            "win/setup/fc/FlexColor_v4891_Installer.exe",
        ] {
            if let Ok(c) = inspect_848(&vendor.join(dir)) {
                assert!(c.manifest.verified(), "{dir}");
                sets.push(c.data);
            }
        }
        // The files of every model, under each FlexColor's names for them.
        for dir in [
            "flexcolor48/FlexColor.app",
            "win/files",
            "win403/Program_Executable_Files/Firmware",
        ] {
            let dir = vendor.join(dir);
            if dir.exists() {
                let all = inspect(&dir, &Model::ALL, &mut quiet()).unwrap();
                assert_eq!(all.len(), Kit::ALL.len());
                for c in all {
                    assert!(c.manifest.verified(), "{:?}", c.manifest);
                }
            }
        }
        for s in sets.windows(2) {
            assert_eq!(s[0], s[1]);
        }
    }
}
