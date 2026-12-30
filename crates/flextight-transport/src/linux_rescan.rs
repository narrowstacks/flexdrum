//! Finds SCSI scanners that were turned on after the computer. Linux searches a parallel SCSI bus
//! once, when the adapter's driver starts; a write to the adapter's `scan` file in sysfs makes it
//! search again. The kernel leaves the devices it already knows alone.
//!
//! Only root may write that file. For everyone else the `.deb` and `scanner-access.sh` install
//! [`HELPER`], which does the same writes and which polkit lets the person at the computer run without a password.
//! Without it, polkit can ask for a password.

use crate::{Prompt, Rescan};
use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Where the `.deb` and `packaging/linux/scanner-access.sh` install [`SCRIPT`].
const HELPER: &str = "/usr/lib/flexdrum/rescan-scsi";

/// Searches as root. Its choice of adapters must match [`parallel_adapters`].
const SCRIPT: &str = include_str!("rescan-scsi.sh");

/// Where udev reads its rules.
const RULES: [&str; 5] = [
    "/etc/udev/rules.d",
    "/run/udev/rules.d",
    "/usr/local/lib/udev/rules.d",
    "/usr/lib/udev/rules.d",
    "/lib/udev/rules.d",
];

/// Every channel, id and LUN.
const EVERYTHING: &[u8] = b"- - -\n";

/// How long udev gets to give the user access to a device that appeared.
const ACCESS: Duration = Duration::from_secs(2);

pub fn rescan(prompt: Prompt) -> Rescan {
    let locked = || generic_devices().iter().any(|d| locked_flextight(d));
    if locked() {
        return Rescan::NoAccess;
    }
    let adapters = parallel_adapters(Path::new("/sys/class"));
    if adapters.is_empty() {
        return Rescan::NoBus;
    }
    let before = generic_devices();
    let ask = |terminal| pkexec(&["/bin/sh", "-c", SCRIPT], terminal);
    // Where the helper is installed, the person at the computer is not asked for a password. Its
    // policy refuses everyone else, such as a person on SSH, who can still give one.
    let as_root = || match (Path::new(HELPER).exists(), prompt) {
        (true, Prompt::Terminal) => pkexec(&[HELPER], false) || ask(true),
        (true, _) => pkexec(&[HELPER], false),
        (false, Prompt::Never) => false,
        (false, Prompt::Window) => ask(false),
        (false, Prompt::Terminal) => ask(true),
    };
    if !(scan(&adapters) || as_root()) {
        return Rescan::NotAllowed;
    }
    let deadline = Instant::now() + ACCESS;
    while generic_devices()
        .difference(&before)
        .any(|d| open(d).is_err())
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(50));
    }
    if locked() {
        return Rescan::NoAccess;
    }
    Rescan::Done
}

pub fn access_rule_missing() -> bool {
    !RULES.iter().any(|dir| has_access_rule(Path::new(dir)))
}

/// A rule in `dir` names the vendor of `60-flexdrum.rules`, whatever its file is called: people
/// also copy the rule into a file of their own.
fn has_access_rule(dir: &Path) -> bool {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
    files
        .map(|f| f.path())
        .filter(|f| f.extension().is_some_and(|e| e == "rules"))
        .filter_map(|f| std::fs::read(f).ok())
        .any(|rules| {
            String::from_utf8_lossy(&rules)
                .lines()
                .any(|l| !l.trim_start().starts_with('#') && l.contains("Imacon"))
        })
}

/// The SCSI adapters whose bus does not report new devices by itself: those that Linux drives as
/// parallel SCSI, and PCI SCSI cards whose older drivers do not say so. SATA, USB and FireWire
/// are SCSI hosts to Linux too, but they notice a new device, and a search can reset a SATA link.
fn parallel_adapters(class: &Path) -> Vec<PathBuf> {
    /// PCI class 01 00: mass storage, SCSI.
    const PCI_SCSI: &str = "0x0100";
    let Ok(hosts) = std::fs::read_dir(class.join("scsi_host")) else {
        return Vec::new();
    };
    let mut found: Vec<_> = hosts
        .filter_map(|h| h.ok().map(|h| h.path()))
        .filter(|host| {
            let spi = (host.file_name()).is_some_and(|n| class.join("spi_host").join(n).exists());
            spi || std::fs::read_to_string(host.join("device/../class"))
                .is_ok_and(|c| c.starts_with(PCI_SCSI))
        })
        .collect();
    found.sort();
    found
}

/// Searches the bus of each adapter; each write returns when its search has ended. False when
/// an adapter did not let this user search.
fn scan(adapters: &[PathBuf]) -> bool {
    adapters.iter().all(|a| {
        let written = OpenOptions::new()
            .write(true)
            .open(a.join("scan"))
            .and_then(|mut f| f.write_all(EVERYTHING));
        // An adapter that fails to search for another reason has no scanner to offer.
        !written.is_err_and(|e| e.kind() == ErrorKind::PermissionDenied)
    })
}

/// Runs `command` as root if polkit agrees, which can ask for a password: the desktop in a window
/// of its own, else `pkexec` in the terminal, with `terminal`.
fn pkexec(command: &[&str], terminal: bool) -> bool {
    Command::new("pkexec")
        .args((!terminal).then_some("--disable-internal-agent"))
        .args(command)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// The names in `/sys/class/scsi_generic`, which are those of the nodes in `/dev`.
fn generic_devices() -> BTreeSet<PathBuf> {
    std::fs::read_dir("/sys/class/scsi_generic")
        .into_iter()
        .flatten()
        .filter_map(|e| Some(Path::new("/dev").join(e.ok()?.file_name())))
        .collect()
}

fn open(node: &Path) -> std::io::Result<File> {
    File::options().read(true).write(true).open(node)
}

/// `node` is a Flextight that this user may not open, by the vendors of `60-flexdrum.rules`.
fn locked_flextight(node: &Path) -> bool {
    let vendor = (node.file_name())
        .map(|n| Path::new("/sys/class/scsi_generic").join(n))
        .and_then(|d| std::fs::read_to_string(d.join("device/vendor")).ok());
    vendor.is_some_and(|v| v.starts_with("Imacon") || v.starts_with("Hasselbl"))
        && open(node).is_err_and(|e| e.kind() == ErrorKind::PermissionDenied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn the_access_rule_is_found_under_any_name() {
        let dir = std::env::temp_dir().join(format!("flextight-rules-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert!(!has_access_rule(&dir));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("60-other.rules"), "# Imacon\nKERNEL==\"sg*\"\n").unwrap();
        let rule = include_str!("../../../packaging/linux/60-flexdrum.rules");
        fs::write(dir.join("60-flexdrum.rules.bak"), rule).unwrap();
        assert!(!has_access_rule(&dir));
        fs::write(dir.join("99-local.rules"), rule).unwrap();
        assert!(has_access_rule(&dir));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_parallel_scsi_adapters_are_searched() {
        let root = std::env::temp_dir().join(format!("flextight-rescan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let class = root.join("class");
        // A SATA port, a card with the parallel SCSI class, and one that only PCI tells of.
        for (host, pci, spi) in [
            ("host0", "0x010601", false),
            ("host1", "0x010400", true),
            ("host2", "0x010000", false),
        ] {
            let device = root.join("devices").join(format!("pci-{host}")).join(host);
            fs::create_dir_all(&device).unwrap();
            fs::write(device.join("../class"), pci).unwrap();
            let entry = class.join("scsi_host").join(host);
            fs::create_dir_all(&entry).unwrap();
            std::os::unix::fs::symlink(&device, entry.join("device")).unwrap();
            fs::write(entry.join("scan"), "").unwrap();
            if spi {
                fs::create_dir_all(class.join("spi_host").join(host)).unwrap();
            }
        }
        let found = parallel_adapters(&class);
        let hosts: Vec<_> = found.iter().map(|p| p.file_name().unwrap()).collect();
        assert_eq!(hosts, ["host1", "host2"]);

        assert!(scan(&found));
        let written = |host| fs::read(class.join("scsi_host").join(host).join("scan")).unwrap();
        assert_eq!(written("host0"), b"");
        assert_eq!(written("host1"), EVERYTHING);
        assert_eq!(written("host2"), EVERYTHING);

        assert!(parallel_adapters(&root.join("none")).is_empty());
        let _ = fs::remove_dir_all(&root);
    }
}
