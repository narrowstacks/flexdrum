//! The driver package that binds a Flextight to Windows' scanner driver.
//!
//! Windows needs an INF file that names the scanner before it attaches its own `scsiscan.sys`.
//! Hasselblad's package, in the FlexColor installer, is only that: an INF and its signed catalog.
//! This module reads such an INF (on any OS), says whether Windows has one, and registers one.
//! Only 64-bit Intel and AMD Windows can use it: the package names no scanner for ARM64.

use std::path::Path;

use crate::Result;

/// The part of an INF for 64-bit Intel and AMD Windows. Such a Windows ignores what an INF has for
/// no named processor.
const PLATFORM: &str = "ntamd64";

/// What [`install`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Install {
    /// Windows has the driver, and uses it for a scanner that is connected now or later.
    Done,
    /// The same, after Windows starts again.
    RestartNeeded,
    /// The person did not give Windows the permission. Nothing changed.
    Refused,
    /// Windows does not trust the publisher: the person said no when it asked, or a policy of
    /// this computer did. Nothing changed.
    NotTrusted,
}

/// Whether this computer can use the package: Windows on a 64-bit Intel or AMD processor.
pub fn supported() -> bool {
    #[cfg(target_os = "windows")]
    return crate::windows_driver::supported();
    #[allow(unreachable_code)]
    false
}

/// Whether this Windows has no driver package that names a Flextight. Reads only the INF files
/// that Windows keeps, so it needs no scanner. Always false where [`supported`] is.
pub fn missing() -> bool {
    #[cfg(target_os = "windows")]
    return crate::windows_driver::missing();
    #[allow(unreachable_code)]
    false
}

/// Registers the package of `inf`, whose catalog is beside it, and binds a connected scanner to
/// it. Windows asks the person for the permission of an administrator, checks the signature of
/// the catalog itself, and can ask whether to trust its publisher. Waits for all. Windows only.
pub fn install(inf: &Path) -> Result<Install> {
    #[cfg(target_os = "windows")]
    return crate::windows_driver::install(inf);
    #[allow(unreachable_code)]
    {
        let _ = inf;
        Err(crate::TransportError::Unsupported(
            "only Windows needs a scanner driver",
        ))
    }
}

/// An INF file: its sections in order, each with its `key = value` lines. Names are lowercase.
struct Inf(Vec<(String, Vec<(String, String)>)>);

impl Inf {
    fn parse(bytes: &[u8]) -> Inf {
        let mut sections: Vec<(String, Vec<(String, String)>)> = Vec::new();
        for line in text(bytes).lines() {
            let line = line.split(';').next().unwrap_or("").trim();
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                sections.push((name.trim().to_lowercase(), Vec::new()));
            } else if let (Some((key, value)), Some((_, lines))) =
                (line.split_once('='), sections.last_mut())
            {
                lines.push((key.trim().to_lowercase(), value.trim().to_string()));
            }
        }
        Inf(sections)
    }

    /// The lines of a section, which can be in several parts.
    fn section<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a (String, String)> {
        (self.0.iter())
            .filter(move |(n, _)| n == name)
            .flat_map(|(_, lines)| lines)
    }
}

/// INF files are UTF-16 with a byte order mark, or 8-bit text.
fn text(bytes: &[u8]) -> String {
    let units = |of: fn([u8; 2]) -> u16| -> String {
        let units: Vec<u16> = (bytes[2..].as_chunks().0.iter()).map(|b| of(*b)).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, ..] => units(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => units(u16::from_be_bytes),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// How many hardware ids of Flextights `inf` has for 64-bit Windows. 0: it is of no use here.
pub fn flextight_ids(inf: &[u8]) -> usize {
    let inf = Inf::parse(inf);
    // `%Maker% = Models, NTx86, NTamd64.6.1` stands for [Models.NTx86] and [Models.NTamd64.6.1].
    let mut sections: Vec<String> = Vec::new();
    for (_, value) in inf.section("manufacturer") {
        let mut parts = value.split(',').map(|p| p.trim().to_lowercase());
        let models = parts.next().unwrap_or_default();
        for os in parts {
            let name = format!("{models}.{os}");
            if os.split('.').next() == Some(PLATFORM) && !sections.contains(&name) {
                sections.push(name);
            }
        }
    }
    (sections.iter())
        .flat_map(|name| inf.section(name))
        // `%Name% = InstallSection, hardware id, compatible id...`
        .flat_map(|(_, value)| value.split(',').skip(1))
        .filter(|id| id.to_lowercase().contains("flextight"))
        .count()
}

/// The name of the catalog with the signature of `inf` for 64-bit Windows.
pub fn catalog_name(inf: &[u8]) -> Option<String> {
    let inf = Inf::parse(inf);
    let value = |key: &str| {
        let line = inf.section("version").find(|(k, _)| k == key);
        line.map(|(_, v)| v.trim_matches('"').trim().to_string())
    };
    value(&format!("catalogfile.{PLATFORM}"))
        .or_else(|| value("catalogfile.nt"))
        .or_else(|| value("catalogfile"))
        .filter(|name| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made up, in the shape of Hasselblad's.
    const INF: &str = "\
; a comment
[Version]
Signature=\"$CHICAGO$\"
Class=Image
CatalogFile.NTx86 = maker_x86.cat
CatalogFile.NTamd64 = maker_amd64.cat ; signed

[Manufacturer]
%Maker%=Models,NTx86,NTamd64

[Models.NTx86]
%F848%=Scanner, SBP2\\Imacon__&Flextight_848___&CMDSETID104D8

[Models.NTamd64]
%F848%=Scanner, SBP2\\Imacon__&Flextight_848___&CMDSETID104D8
%Photo%=Scanner, SCSI\\ScannerImacon__FlexTight_DTP____
%Camera%=Scanner, SBP2\\Maker&Camera
";

    #[test]
    fn an_inf_for_flextights_is_known_by_its_ids() {
        assert_eq!(flextight_ids(INF.as_bytes()), 2);
        assert_eq!(
            catalog_name(INF.as_bytes()).as_deref(),
            Some("maker_amd64.cat")
        );
        // As UTF-16, which many INF files are.
        let mut wide = vec![0xFF, 0xFE];
        wide.extend(INF.encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(flextight_ids(&wide), 2);
        assert_eq!(catalog_name(&wide), catalog_name(INF.as_bytes()));
    }

    #[test]
    fn an_inf_that_64_bit_windows_cannot_use_has_none() {
        let old = INF.replace(",NTamd64", "");
        assert_eq!(flextight_ids(old.as_bytes()), 0);
        let plain = "[Version]\nCatalogFile=a.cat\n[Manufacturer]\n%M%=Models\n\
                     [Models]\n%F%=S, SBP2\\Imacon__&Flextight_848___\n";
        assert_eq!(flextight_ids(plain.as_bytes()), 0);
        assert_eq!(catalog_name(plain.as_bytes()).as_deref(), Some("a.cat"));
        for junk in [&b""[..], b"\xFF\xFE", b"\xFF\xFE\x00", b"[", b"=\n[]\n="] {
            assert_eq!(flextight_ids(junk), 0);
            assert_eq!(catalog_name(junk), None);
        }
    }
}
