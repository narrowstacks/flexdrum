//! `flexctl self-update`: replaces this flexctl with a newer release, for machines without a
//! package manager (an old Intel iMac on High Sierra driving a scanner with `flexctl serve`).
//!
//! The source is the latest GitHub release, or a release zip given with `--from` (a file copied
//! over on a USB stick, or an https address on a mirror). Either way the zip's `flexctl.sig`, the
//! Ed25519 signature of the binary made with the same key as the app's appcasts, must match the
//! key this build carries, so a zip from anywhere is trusted only if the release key signed it.
//! The new binary is run once (`--version`) before it replaces this one. Copies that something
//! else installs and updates (the app, Homebrew, the `.deb`, the Windows installer) are left to
//! it. See `docs/releasing.md`.

use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Duration;

use clap::Args;
use flexdrum_session::remote::compat::Install;
use flexdrum_update::{FEED_BASE, PUBLIC_KEY, compare_versions, feed_url, http_get, verify};
use sha2::{Digest, Sha256};

use crate::Result;

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The release file that lists each platform's zip.
const MANIFEST: &str = "flexctl.json";
const SIGNATURE: &str = "flexctl.sig";

#[derive(Args)]
pub struct SelfUpdateArgs {
    /// Only say whether a newer version exists; change nothing.
    #[arg(long)]
    check: bool,
    /// Update from this release zip (a path, or an https address) instead of GitHub.
    #[arg(long, value_name = "ZIP")]
    from: Option<String>,
    /// Install even when the new version is not newer than this one.
    #[arg(long)]
    allow_downgrade: bool,
    /// Install without checking the release signature (for a zip you built yourself).
    #[arg(long)]
    no_verify: bool,
}

pub fn run(args: SelfUpdateArgs) -> Result<ExitCode> {
    let exe = std::env::current_exe()?;
    let exe = fs::canonicalize(&exe).unwrap_or(exe);
    if let Some(owner) = managed_by(&exe, |name| exe.with_file_name(name).exists()) {
        return Err(format!("{} was installed by {owner}", exe.display()).into());
    }
    let zip = match &args.from {
        Some(from) => read_source(from)?,
        None => {
            let Some(file) = latest()? else {
                println!("flexctl {VERSION} is up to date");
                return Ok(ExitCode::SUCCESS);
            };
            if args.check {
                println!("flexctl {} is available (this is {VERSION})", file.version);
                return Ok(ExitCode::SUCCESS);
            }
            eprintln!("downloading {}", file.name);
            let zip = fetch(&file.url, Duration::from_secs(600))?;
            if zip.len() as u64 != file.size || sha256_hex(&zip) != file.sha256 {
                return Err(format!("{}: the download is incomplete or damaged", file.name).into());
            }
            zip
        }
    };

    let (binary, signature) = unpack(&zip)?;
    if args.no_verify {
        eprintln!("warning: not checking the release signature (--no-verify)");
    } else {
        let key = PUBLIC_KEY.ok_or(
            "this flexctl was not built by the release scripts and has no update key; \
             use --no-verify to install a zip you trust",
        )?;
        let signature = signature.ok_or("the zip has no flexctl.sig, so it is not a release")?;
        verify(&binary, &signature, key)?;
    }

    // Next to this one, so the final rename stays on one disk.
    let staged = exe.with_file_name(format!(".flexctl-update-{}", std::process::id()));
    write_executable(&staged, &binary).map_err(|e| write_error(&exe, e))?;
    let result = install(&exe, &staged, &args);
    let _ = fs::remove_file(&staged);
    result
}

/// Runs the staged binary, checks its version, and swaps it in.
fn install(exe: &Path, staged: &Path, args: &SelfUpdateArgs) -> Result<ExitCode> {
    let out = Command::new(staged)
        .arg("--version")
        .output()
        .map_err(|e| {
            format!(
                "the new flexctl does not run on this machine ({e}); is the zip for this system?"
            )
        })?;
    let new = parse_version(&String::from_utf8_lossy(&out.stdout))
        .filter(|_| out.status.success())
        .ok_or("the new flexctl does not run on this machine; is the zip for this system?")?;
    let newer = compare_versions(&new, VERSION).is_gt();
    if args.check {
        if newer {
            println!("flexctl {new} is available (this is {VERSION})");
        } else {
            println!("the zip has flexctl {new}; this is {VERSION}");
        }
        return Ok(ExitCode::SUCCESS);
    }
    if !newer && !args.allow_downgrade {
        println!(
            "flexctl {VERSION} is already as new as {new}; --allow-downgrade installs it anyway"
        );
        return Ok(ExitCode::SUCCESS);
    }
    replace(exe, staged).map_err(|e| write_error(exe, e))?;
    println!("flexctl {VERSION} -> {new}: {}", exe.display());
    Ok(ExitCode::SUCCESS)
}

/// Deletes the copy a Windows update set aside (a running .exe cannot be deleted, only renamed).
/// Cheap and silent; run at start-up.
pub fn clean_old() {
    if let Ok(exe) = std::env::current_exe() {
        let old = old_copy(&exe);
        if old.exists() {
            let _ = fs::remove_file(old);
        }
    }
}

fn old_copy(exe: &Path) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_os_string();
    name.push(".old");
    exe.with_file_name(name)
}

/// Puts `staged` where `exe` is. Renaming over the file is atomic on macOS and Linux, and a
/// running `flexctl serve` keeps its open copy; Windows cannot replace a running .exe, so this
/// one moves aside first and `clean_old` deletes it on the next run.
fn replace(exe: &Path, staged: &Path) -> std::io::Result<()> {
    if cfg!(windows) {
        let old = old_copy(exe);
        let _ = fs::remove_file(&old);
        fs::rename(exe, &old)?;
        if let Err(e) = fs::rename(staged, exe) {
            let _ = fs::rename(&old, exe);
            return Err(e);
        }
        Ok(())
    } else {
        fs::rename(staged, exe)
    }
}

fn write_executable(path: &Path, data: &[u8]) -> std::io::Result<()> {
    fs::write(path, data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

fn write_error(exe: &Path, e: std::io::Error) -> crate::Error {
    let dir = exe.parent().unwrap_or(exe).display();
    if e.kind() == std::io::ErrorKind::PermissionDenied {
        let how = if cfg!(windows) {
            "run it from an administrator prompt"
        } else {
            "run it with sudo"
        };
        format!("cannot write to {dir}: {how}").into()
    } else {
        format!("cannot replace {}: {e}", exe.display()).into()
    }
}

/// Who installed and updates a copy at `exe`, if not the user by hand. `sibling` says whether a
/// file of that name sits next to it. The same rule tells the app how to update a host
/// ([`Install::of`]).
fn managed_by(exe: &Path, sibling: impl Fn(&str) -> bool) -> Option<&'static str> {
    match Install::of(exe, sibling) {
        Install::App if exe.to_string_lossy().contains(".app/Contents/") => {
            Some("Flexdrum.app; the app updates it (Check for Updates)")
        }
        Install::App => Some("the Flexdrum installer; the app updates it (Check for Updates)"),
        Install::Homebrew => Some("Homebrew; update it with `brew upgrade --cask flexctl`"),
        Install::SystemPackage => {
            Some("a system package; install the new package from the releases page")
        }
        Install::AppImage => Some("an AppImage; download the new AppImage instead"),
        Install::Standalone | Install::Unknown => None,
    }
}

/// How the running flexctl was installed, for the app's Update Host.
pub fn install_kind() -> Install {
    let Ok(exe) = std::env::current_exe() else {
        return Install::Unknown;
    };
    let exe = fs::canonicalize(&exe).unwrap_or(exe);
    Install::of(&exe, |name| exe.with_file_name(name).exists())
}

/// This machine's name in `flexctl.json`: `macos` (one universal zip), `windows-x64`,
/// `windows-arm64`, `linux-x86_64`, `linux-aarch64`.
fn platform(os: &str, arch: &str) -> String {
    match (os, arch) {
        ("macos", _) => "macos".into(),
        ("windows", "x86_64") => "windows-x64".into(),
        ("windows", "aarch64") => "windows-arm64".into(),
        (os, arch) => format!("{os}-{arch}"),
    }
}

/// This platform's zip in the latest release.
#[derive(Debug, PartialEq)]
struct ReleaseFile {
    version: String,
    name: String,
    url: String,
    size: u64,
    sha256: String,
}

/// The latest release's zip for this machine, or None when this flexctl is already as new.
fn latest() -> Result<Option<ReleaseFile>> {
    let url = feed_url(MANIFEST).ok_or(
        "this flexctl was not built by the release scripts and has no update address; \
         download a release zip and use --from",
    )?;
    let base = FEED_BASE.unwrap_or_default().trim_end_matches('/');
    let json = fetch(&url, Duration::from_secs(30))?;
    let me = platform(std::env::consts::OS, std::env::consts::ARCH);
    let file = pick(&serde_json::from_slice(&json)?, &me, base)?;
    Ok((compare_versions(&file.version, VERSION).is_gt()).then_some(file))
}

/// Reads this platform's entry out of `flexctl.json`. Its file is fetched from `base`, the same
/// release the manifest came from.
fn pick(manifest: &serde_json::Value, platform: &str, base: &str) -> Result<ReleaseFile> {
    let version = manifest["version"]
        .as_str()
        .ok_or("flexctl.json has no version")?;
    let entry = &manifest["files"][platform];
    let name = entry["name"]
        .as_str()
        .ok_or_else(|| format!("the latest release has no flexctl for {platform}"))?;
    Ok(ReleaseFile {
        version: version.into(),
        url: format!("{base}/{name}"),
        name: name.into(),
        size: entry["size"].as_u64().ok_or("flexctl.json: no size")?,
        sha256: entry["sha256"]
            .as_str()
            .ok_or("flexctl.json: no sha256")?
            .to_lowercase(),
    })
}

fn fetch(url: &str, timeout: Duration) -> Result<Vec<u8>> {
    http_get(url, timeout, &format!("flexctl/{VERSION}")).map_err(|e| {
        format!(
            "could not download {url}: {e}\n\
             Without a working connection, download the zip on another computer and use --from."
        )
        .into()
    })
}

fn read_source(from: &str) -> Result<Vec<u8>> {
    if from.starts_with("https://") {
        fetch(from, Duration::from_secs(600))
    } else if from.contains("://") {
        Err("--from takes a file or an https:// address".into())
    } else {
        fs::read(from).map_err(|e| format!("{from}: {e}").into())
    }
}

/// The binary (`flexctl` or `flexctl.exe`, at any depth) and its signature from a release zip.
fn unpack(zip: &[u8]) -> Result<(Vec<u8>, Option<String>)> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip))?;
    let (mut binary, mut signature) = (None, None);
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry
            .name()?
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_string();
        match name.as_str() {
            "flexctl" | "flexctl.exe" => {
                let mut data = Vec::new();
                entry.read_to_end(&mut data)?;
                binary = Some(data);
            }
            SIGNATURE => {
                let mut text = String::new();
                entry.read_to_string(&mut text)?;
                signature = Some(text.trim().to_string());
            }
            _ => {}
        }
    }
    Ok((binary.ok_or("the zip has no flexctl in it")?, signature))
}

/// `flexctl 0.2.0` (clap's `--version`) -> `0.2.0`.
fn parse_version(out: &str) -> Option<String> {
    let v = out.trim().strip_prefix("flexctl ")?.trim();
    (!v.is_empty()).then(|| v.to_string())
}

fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn platform_names_match_the_release() {
        assert_eq!(platform("macos", "x86_64"), "macos");
        assert_eq!(platform("macos", "aarch64"), "macos");
        assert_eq!(platform("windows", "x86_64"), "windows-x64");
        assert_eq!(platform("windows", "aarch64"), "windows-arm64");
        assert_eq!(platform("linux", "aarch64"), "linux-aarch64");
    }

    #[test]
    fn managed_copies_are_left_alone() {
        let none = |_: &str| false;
        let by = |p: &str| managed_by(Path::new(p), none);
        assert!(by("/Applications/Flexdrum.app/Contents/MacOS/flexctl").is_some());
        assert!(by("/opt/homebrew/Caskroom/flexctl/0.1.0/flexctl").is_some());
        assert!(by("/usr/local/Cellar/flexctl/0.1.0/bin/flexctl").is_some());
        assert!(by("/usr/bin/flexctl").is_some());
        assert!(by("/usr/local/bin/flexctl").is_none());
        assert!(by("/Users/me/bin/flexctl").is_none());
        let installer = |n: &str| n == "unins000.exe";
        assert!(
            managed_by(
                Path::new(r"C:\Program Files\Flexdrum\flexctl.exe"),
                installer
            )
            .is_some()
        );
    }

    #[test]
    fn manifest_entry_for_this_platform() {
        let m: serde_json::Value = serde_json::from_str(
            r#"{"version":"0.2.0","files":{"macos":{"name":"flexctl-0.2.0-macos.zip","size":12,"sha256":"AB"}}}"#,
        )
        .unwrap();
        assert_eq!(
            pick(&m, "macos", "https://x/latest/download").unwrap(),
            ReleaseFile {
                version: "0.2.0".into(),
                name: "flexctl-0.2.0-macos.zip".into(),
                url: "https://x/latest/download/flexctl-0.2.0-macos.zip".into(),
                size: 12,
                sha256: "ab".into(),
            }
        );
        assert!(pick(&m, "linux-x86_64", "https://x").is_err());
    }

    #[test]
    fn unpacks_binary_and_signature() {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            z.start_file("flexctl-0.2.0/README.txt", opts).unwrap();
            z.start_file("flexctl-0.2.0/flexctl", opts).unwrap();
            z.write_all(b"binary").unwrap();
            z.start_file("flexctl-0.2.0/flexctl.sig", opts).unwrap();
            z.write_all(b"sig\n").unwrap();
            z.finish().unwrap();
        }
        let (bin, sig) = unpack(buf.get_ref()).unwrap();
        assert_eq!(bin, b"binary");
        assert_eq!(sig.as_deref(), Some("sig"));
    }

    #[test]
    fn version_from_clap_output() {
        assert_eq!(parse_version("flexctl 0.2.0\n").as_deref(), Some("0.2.0"));
        assert_eq!(parse_version("something else"), None);
    }

    #[test]
    fn windows_sets_the_running_copy_aside() {
        assert_eq!(
            old_copy(Path::new("/x/flexctl.exe")),
            Path::new("/x/flexctl.exe.old")
        );
    }
}
