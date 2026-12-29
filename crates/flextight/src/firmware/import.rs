//! Firmware import: finds the 848's firmware files in the FlexColor download the user picked,
//! checks them and keeps a copy in the app's support folder with a manifest.
//!
//! Nothing here downloads anything. The user gets FlexColor from Hasselblad's own page
//! ([`DOWNLOAD_PAGE`]) and points the app at it; only the three firmware files are copied out,
//! never FlexColor's program, help or other resources.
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
//! and version string, the FPGA header, design and sync word). Files whose SHA-256 is in
//! [`KNOWN`] are "verified"; structurally valid unknown files are accepted with a warning.

use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{CCD_FPGA, FirmwareSet, Kit, MAIN_FPGA, OS_CODE, os_code_version};
use crate::{Error, Result};

/// Hasselblad's downloads page, where FlexColor (Mac and Windows) is offered. Vendor pages move:
/// check this at release time.
pub const DOWNLOAD_PAGE: &str = "https://www.hasselblad.com/my-hasselblad/downloads/";

/// The folder (under the firmware root) and manifest of the 848 set.
pub const MODEL_848: &str = "848";
const MANIFEST: &str = "manifest.json";

/// One firmware file the 848 needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    OsCode,
    MainFpga,
    CcdFpga,
}

impl Role {
    pub const ALL: [Role; 3] = [Role::OsCode, Role::MainFpga, Role::CcdFpga];

    /// The name the file is stored under; installers use other cases (`oscode.bin`).
    pub fn file_name(self) -> &'static str {
        match self {
            Role::OsCode => OS_CODE,
            Role::MainFpga => MAIN_FPGA,
            Role::CcdFpga => CCD_FPGA,
        }
    }

    /// The role of a file named `name` (any case, any folder), if the 848 needs it.
    pub fn for_name(name: &str) -> Option<Role> {
        let base = base_name(name);
        Role::ALL
            .into_iter()
            .find(|r| base.eq_ignore_ascii_case(r.file_name()))
    }

    pub fn label(self) -> &'static str {
        match self {
            Role::OsCode => "OS code",
            Role::MainFpga => "Main FPGA",
            Role::CcdFpga => "CCD FPGA",
        }
    }
}

/// A firmware file seen in a FlexColor release.
pub struct Known {
    pub role: Role,
    pub sha256: &'static str,
    /// Where it ships, for the manifest and the UI.
    pub release: &'static str,
}

/// Known-good 848 files. The Mac 4.8.13 bundle and the Windows 4.8.9.1 installer carry
/// byte-identical copies.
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
];

/// The newest OS code release known; older ones are accepted with a warning.
pub const NEWEST_OS: u16 = 185;

/// OS code images are exactly this long.
pub const OS_CODE_LEN: usize = 128 * 1024;

/// Xilinx `.bit` header bytes 1..13 (byte 0 carries the FPGA version in Hasselblad's files).
const BIT_MAGIC: [u8; 12] = [
    0x09, 0x0F, 0xF0, 0x0F, 0xF0, 0x0F, 0xF0, 0x0F, 0xF0, 0x00, 0x00, 0x01,
];

/// The design and part each 848 FPGA file is built for.
fn fpga_design(role: Role) -> (&'static str, &'static str) {
    match role {
        Role::MainFpga => ("p3main.ncd", "2s100fg256"),
        _ => ("x3-ccd.ncd", "2s50tq144"),
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The structural checks for `role`; returns the version (`R185`, `v10`).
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
        Role::MainFpga | Role::CcdFpga => {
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
    /// `R185` for OS code, `v10` for an FPGA.
    pub version: String,
    /// The release this exact file is known from; None when the hash is not in [`KNOWN`].
    pub release: Option<String>,
}

/// What is stored next to an imported set.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub model: String,
    /// File or folder name the user imported from.
    pub source: String,
    /// Seconds since 1970.
    pub imported: u64,
    pub files: Vec<FileRecord>,
    pub warnings: Vec<String>,
}

impl Manifest {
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

/// Picks the best candidate per role and checks it. Errors name what is missing or invalid.
pub fn choose(source: &str, found: Vec<Found>, notes: &[String]) -> Result<Checked> {
    let mut records = Vec::new();
    let mut data = Vec::new();
    let mut warnings = Vec::new();
    let mut problems = Vec::new();
    for role in Role::ALL {
        let mut best: Option<(u8, u16, FileRecord, Vec<u8>)> = None;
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
            // Known files first, then the newest version.
            let rank = u8::from(release.is_some());
            let num: u16 = version.trim_start_matches(['R', 'v']).parse().unwrap_or(0);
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
            best = Some((rank, num, record, f.data.clone()));
        }
        match best {
            Some((_, num, record, bytes)) => {
                if role == Role::OsCode && num < NEWEST_OS {
                    warnings.push(format!(
                        "{} is R{num}, older than R{NEWEST_OS} from FlexColor 4.8. Prefer the newest FlexColor.",
                        record.name
                    ));
                }
                records.push(record);
                data.push((role, bytes));
            }
            None if rejected.is_empty() => {
                problems.push(format!("{} ({}) not found", role.file_name(), role.label()))
            }
            None => problems.push(format!(
                "{} is not valid: {}",
                role.file_name(),
                rejected.join("; ")
            )),
        }
    }
    let unknown: Vec<&str> = records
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
    if !problems.is_empty() {
        let mut msg = format!(
            "No usable Flextight 848 firmware in {source}: {}.",
            problems.join(", ")
        );
        for n in notes {
            msg += " ";
            msg += n;
        }
        return Err(Error::Firmware(msg));
    }
    let imported = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Ok(Checked {
        manifest: Manifest {
            model: MODEL_848.into(),
            source: source.into(),
            imported,
            files: records,
            warnings,
        },
        data,
    })
}

/// Looks through `source` (file or folder) for the 848 files and checks them, writing nothing.
/// `progress` hears what is being read.
pub fn inspect(source: &Path, progress: &mut dyn FnMut(&str)) -> Result<Checked> {
    let mut scan = Scanner {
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
        scan.walk(source, &name, 0)?;
    } else {
        let mut file = std::fs::File::open(source)?;
        scan.consider(&name, name.clone(), &mut file, 0, true)?;
    }
    (scan.progress)("Checking files");
    let Scanner { found, notes, .. } = scan;
    choose(&name, found, &notes)
}

/// Imports the 848 set from `source` into `root/848`, replacing what was there only once the new
/// set is complete. Returns the manifest written.
pub fn import(source: &Path, root: &Path, progress: &mut dyn FnMut(&str)) -> Result<Manifest> {
    let checked = inspect(source, progress)?;
    progress("Storing");
    store(&checked, root)?;
    Ok(checked.manifest)
}

/// Writes a checked set to `root/848` with its manifest.
pub fn store(checked: &Checked, root: &Path) -> Result<()> {
    std::fs::create_dir_all(root)?;
    let dir = root.join(&checked.manifest.model);
    let tmp = root.join(format!(".{}.importing", checked.manifest.model));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp)?;
    for (role, bytes) in &checked.data {
        std::fs::write(tmp.join(role.file_name()), bytes)?;
    }
    let json = serde_json::to_vec_pretty(&checked.manifest)
        .map_err(|e| Error::Firmware(format!("manifest: {e}")))?;
    std::fs::write(tmp.join(MANIFEST), json)?;
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    std::fs::rename(&tmp, &dir)?;
    Ok(())
}

/// The stored 848 set: its folder and manifest, after checking the files still match it.
#[derive(Clone, Debug)]
pub struct Installed {
    pub dir: PathBuf,
    pub manifest: Manifest,
}

/// The 848 set under `root`, if one was imported. Errors when it is there but damaged.
pub fn installed(root: &Path) -> Result<Option<Installed>> {
    let dir = root.join(MODEL_848);
    let bytes = match std::fs::read(dir.join(MANIFEST)) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let manifest: Manifest = serde_json::from_slice(&bytes)
        .map_err(|e| Error::Firmware(format!("{}: {e}", dir.join(MANIFEST).display())))?;
    for role in Role::ALL {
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

/// Loads the stored 848 set for the driver.
pub fn load_installed(root: &Path) -> Result<FirmwareSet> {
    let inst = installed(root)?
        .ok_or_else(|| Error::Firmware("no firmware imported; import FlexColor first".into()))?;
    FirmwareSet::load(&inst.dir, Kit::P3)
}

/// The files of a stored set, in [`Role::ALL`] order, after checking that they still match its
/// manifest. For sending the set to a scanner host.
pub fn installed_files(inst: &Installed) -> Result<Vec<(Role, Vec<u8>)>> {
    Role::ALL
        .into_iter()
        .map(|role| {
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
    let found = files
        .into_iter()
        .map(|(role, data)| Found {
            role,
            origin: format!("{source}/{}", role.file_name()),
            data,
        })
        .collect();
    choose(source, found, &[])
}

fn base_name(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or(name)
}

/// Largest firmware file taken (the 848's are at most 128 KiB).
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

    fn note(&mut self, note: &str) {
        if !self.notes.iter().any(|n| n == note) {
            self.notes.push(note.into());
        }
    }

    fn walk(&mut self, dir: &Path, origin: &str, depth: usize) -> Result<()> {
        if depth > MAX_DIR_DEPTH {
            return Ok(());
        }
        let mut entries: Vec<_> = std::fs::read_dir(dir)?.filter_map(|e| e.ok()).collect();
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
                self.walk(&path, &origin, depth + 1)?;
            } else if meta.is_file() {
                let file = std::fs::File::open(&path)?;
                self.consider(&name, origin, &mut { file }, 0, false)?;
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
                let wanted = Role::for_name(&name).is_some() || container_name(base_name(&name));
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

    #[test]
    fn names_match_in_any_case_and_folder() {
        assert_eq!(Role::for_name("oscode.bin"), Some(Role::OsCode));
        assert_eq!(Role::for_name("A/B\\OSCODE.BIN"), Some(Role::OsCode));
        assert_eq!(Role::for_name("x/P3Main.BIT"), Some(Role::MainFpga));
        assert_eq!(Role::for_name("p3ccd.bit"), Some(Role::CcdFpga));
        assert_eq!(Role::for_name("oscode184.bin"), None);
        assert_eq!(Role::for_name("949main.BIT"), None);
        assert_eq!(Role::for_name("ccd.BIT"), None);
    }

    #[test]
    fn synthetic_files_pass_the_structure_checks_but_are_not_known() {
        let d = tmp("synth");
        write_synthetic_848(&d, 185).unwrap();
        let checked = inspect(&d, &mut quiet()).unwrap();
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
    fn known_hashes_win_and_misses_are_reported() {
        let d = tmp("pick");
        write_synthetic_848(&d, 185).unwrap();
        let mut found: Vec<Found> = Role::ALL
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
        let c = choose("src", found.clone(), &[]).unwrap();
        assert_eq!(c.manifest.file(Role::OsCode).unwrap().version, "R185");
        assert!(!c.manifest.warnings.iter().any(|w| w.contains("older")));
        // Only the old one: accepted with a warning.
        found.retain(|f| f.role != Role::OsCode || f.origin == "old");
        let c = choose("src", found.clone(), &[]).unwrap();
        assert!(c.manifest.warnings.iter().any(|w| w.contains("R184")));
        // A missing file fails and names it, with any notes.
        found.retain(|f| f.role != Role::CcdFpga);
        let e = choose("src", found, &["Hint.".into()])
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
        assert!(installed(&root).unwrap().is_none());
        let m = import(&src, &root, &mut quiet()).unwrap();
        let inst = installed(&root).unwrap().unwrap();
        assert_eq!(inst.manifest, m);
        let set = load_installed(&root).unwrap();
        assert_eq!(set.os_version(), Some(185));
        // Importing again replaces the set.
        import(&src, &root, &mut quiet()).unwrap();
        assert!(installed(&root).unwrap().is_some());
        std::fs::write(inst.dir.join(MAIN_FPGA), b"x").unwrap();
        assert!(installed(&root).is_err());
        let _ = std::fs::remove_dir_all(&src);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_sent_set_is_checked_like_an_import() {
        let src = tmp("send-src");
        let root = tmp("send-root");
        let other = tmp("send-other");
        write_synthetic_848(&src, 185).unwrap();
        import(&src, &root, &mut quiet()).unwrap();
        let inst = installed(&root).unwrap().unwrap();
        let files = installed_files(&inst).unwrap();
        assert_eq!(
            files.iter().map(|(r, _)| *r).collect::<Vec<_>>(),
            Role::ALL.to_vec()
        );
        // The receiving end checks and stores the same set.
        let checked = receive("Mac", files.clone()).unwrap();
        assert_eq!(checked.manifest.source, "Mac");
        store(&checked, &other).unwrap();
        let got = installed(&other).unwrap().unwrap();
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
        let c = inspect(&zip_path, &mut quiet()).unwrap();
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
        let c = inspect(&path, &mut quiet()).unwrap_or_else(|e| panic!("{name}: {e}"));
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
        let c = inspect(&d.join("Bundle.mpkg"), &mut quiet()).unwrap();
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
        assert_eq!(inspect(&d, &mut quiet()).unwrap().data.len(), 3);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn refuses_disk_images_with_a_hint() {
        let d = tmp("dmg");
        let mut img = vec![0u8; 4096];
        let n = img.len();
        img[n - 512..n - 508].copy_from_slice(b"koly");
        std::fs::write(d.join("FlexColor.dmg"), img).unwrap();
        let e = inspect(&d.join("FlexColor.dmg"), &mut quiet())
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
            let c = inspect(&path, &mut quiet()).unwrap();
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
            if let Ok(c) = inspect(&vendor.join(dir), &mut quiet()) {
                assert!(c.manifest.verified(), "{dir}");
                sets.push(c.data);
            }
        }
        for s in sets.windows(2) {
            assert_eq!(s[0], s[1]);
        }
    }
}
