//! Whether a scanner host and an app can work together, and which one to update when they
//! cannot. See docs/roadmap/network-scanning.md, Compatibility.
//!
//! The hello carries the protocol's major version, [`wire::VERSION`]. It goes up only for a
//! change an older end cannot work with: the hello or the handshake, or a message changed or
//! removed. An addition (a new command, event or field) leaves it alone, so a user updates
//! the app or the host only when they truly no longer fit:
//!
//! - A new command or event gets a name in [`FEATURES`]. Each end lists its features after
//!   the handshake (`Identify` and `Welcome`), and sends the new message only to a peer that
//!   lists it ([`ToHost::feature`]). A command the host lacks fails with
//!   [`StepError::Incompatible`] and does not reach it.
//! - A new field is `#[serde(default)]`, so a message from an older peer still parses. Serde
//!   skips fields it does not know, so an older peer reads a newer message.
//!
//! When the major versions differ, the host's refusal says which flexctl it runs and how it was
//! installed ([`HostInfo`]), so the app can say what to update and how.
//!
//! [`wire::VERSION`]: crate::wire::VERSION
//! [`ToHost::feature`]: crate::wire::ToHost::feature
//! [`StepError::Incompatible`]: crate::StepError::Incompatible

use std::path::Path;

use serde::{Deserialize, Serialize};

/// The additions to the current major version this build has. Empty at a major version's start;
/// a new command or event adds its name here, and the end that sends it checks the peer has it.
pub const FEATURES: &[&str] = &[FIRMWARE, JOB_SCANNING, FIRMWARE_KITS, HOST_ACCESS];

/// The host reports its scanner firmware (`Welcome.firmware`, `ToClient::Firmware`) and takes
/// a set from the app (`ToHost::SendFirmware`).
pub const FIRMWARE: &str = "firmware";

/// The host also keeps and reports the firmware of scanners that do not use the 848's
/// (`HostFirmware.kits`), and takes it in `ToHost::SendFirmware`. An older host cannot read the
/// message, because it does not know the names of those files.
pub const FIRMWARE_KITS: &str = "firmware-kits";

/// The host says when a batch job's image read begins, with its scan info
/// (`Event::JobScanning`), so the app can offer the rows it received when the host never comes
/// back (#307).
pub const JOB_SCANNING: &str = "job-scanning";

/// The host says when Linux does not let it search for its scanner or use it
/// ([`StepError::HostMayNotSearch`], [`StepError::HostMayNotUse`]). An older app gets
/// [`StepError::NoScannerOnHost`].
///
/// [`StepError::HostMayNotSearch`]: crate::StepError::HostMayNotSearch
/// [`StepError::HostMayNotUse`]: crate::StepError::HostMayNotUse
/// [`StepError::NoScannerOnHost`]: crate::StepError::NoScannerOnHost
pub const HOST_ACCESS: &str = "host-access";

/// This build's [`FEATURES`], as a message carries them.
pub fn features() -> Vec<String> {
    FEATURES.iter().map(|f| f.to_string()).collect()
}

/// How the host's flexctl was installed, which decides how it is updated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Install {
    /// Inside Flexdrum.app or installed with the Flexdrum Windows installer: the app's own
    /// updater (Check for Updates) replaces it.
    App,
    /// A Homebrew cask.
    Homebrew,
    /// A system package (the Linux `.deb`).
    SystemPackage,
    /// Inside an AppImage.
    AppImage,
    /// A plain copy (the install script, or copied by hand): `flexctl self-update`.
    Standalone,
    /// A newer host's install kind this build does not know.
    #[serde(other)]
    Unknown,
}

impl Install {
    /// How the flexctl at `exe` (its real path) was installed. `sibling` says whether a file of
    /// that name is next to it (the Windows installer leaves its uninstaller there).
    pub fn of(exe: &Path, sibling: impl Fn(&str) -> bool) -> Install {
        let path = exe.to_string_lossy().replace('\\', "/");
        if path.contains(".app/Contents/") || sibling("unins000.exe") {
            Install::App
        } else if path.contains("/Cellar/") || path.contains("/Caskroom/") {
            Install::Homebrew
        } else if path.starts_with("/usr/bin/") || path.starts_with("/usr/lib/") {
            Install::SystemPackage
        } else if path.starts_with("/tmp/.mount_") {
            Install::AppImage
        } else {
            Install::Standalone
        }
    }

    /// The command that updates flexctl on the host, when one command does. The others are
    /// updated with the app's Check for Updates, or a new package from the releases page.
    pub fn update_command(self) -> Option<&'static str> {
        match self {
            Install::Standalone => Some("flexctl self-update"),
            Install::Homebrew => Some("brew upgrade --cask flexctl"),
            Install::App | Install::SystemPackage | Install::AppImage | Install::Unknown => None,
        }
    }
}

/// What a scanner host says about itself: when it refuses another major version, and in its
/// `Welcome`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostInfo {
    /// The version of the flexctl serving, for example "0.1.0".
    pub version: String,
    pub install: Install,
}

impl HostInfo {
    /// The flexctl at `version` (the caller's `CARGO_PKG_VERSION`), installed as `install`.
    /// The caller gives the version because this crate's own version is not flexctl's.
    pub fn this(version: &str, install: Install) -> HostInfo {
        HostInfo {
            version: version.to_string(),
            install,
        }
    }
}

/// Which end to update.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Update {
    /// The host's flexctl is older than this app.
    Host,
    /// This app is older than the host's flexctl.
    App,
}

/// Why a host and this app cannot work together.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mismatch {
    /// This app's major protocol version, and the host's.
    pub ours: u16,
    pub theirs: u16,
    /// What the host said about itself; None from a host too old to say.
    pub host: Option<HostInfo>,
    /// The feature the host lacks, when the major versions match.
    pub feature: Option<String>,
}

impl Mismatch {
    /// The end to update. A host without a feature this app uses, or with an older major
    /// version, is the older one.
    pub fn update(&self) -> Update {
        if self.feature.is_some() || self.theirs < self.ours {
            Update::Host
        } else {
            Update::App
        }
    }

    /// The host's flexctl version, or "?" when the host did not say.
    pub fn host_version(&self) -> &str {
        self.host.as_ref().map_or("?", |h| h.version.as_str())
    }

    /// The command that updates the host, when this is the host's to fix and one command does.
    pub fn host_command(&self) -> Option<&'static str> {
        if self.update() != Update::Host {
            return None;
        }
        self.host.as_ref()?.install.update_command()
    }
}

impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let host = self.host_version();
        match (self.update(), &self.feature) {
            (Update::Host, Some(feature)) => write!(
                f,
                "the scanner host's flexctl {host} cannot do {feature}; update flexctl on the host"
            ),
            (Update::Host, None) => write!(
                f,
                "the scanner host's flexctl {host} is too old for this Flexdrum (network protocol \
                 {} against {}); update flexctl on the host",
                self.theirs, self.ours
            ),
            (Update::App, _) => write!(
                f,
                "this Flexdrum is too old for the scanner host's flexctl {host} (network protocol \
                 {} against {}); update Flexdrum",
                self.ours, self.theirs
            ),
        }?;
        if let Some(cmd) = self.host_command() {
            write!(f, " with `{cmd}`")?;
        }
        Ok(())
    }
}

/// Which end to update when a host announces major version `theirs`; None when they match.
pub fn update_for(ours: u16, theirs: u16) -> Option<Update> {
    match theirs.cmp(&ours) {
        std::cmp::Ordering::Less => Some(Update::Host),
        std::cmp::Ordering::Equal => None,
        std::cmp::Ordering::Greater => Some(Update::App),
    }
}

/// Whether `features` (a peer's list) has `feature`.
pub fn has(features: &[String], feature: &str) -> bool {
    features.iter().any(|f| f == feature)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mismatch(ours: u16, theirs: u16, install: Option<Install>) -> Mismatch {
        Mismatch {
            ours,
            theirs,
            host: install.map(|install| HostInfo {
                version: "0.1.0".into(),
                install,
            }),
            feature: None,
        }
    }

    #[test]
    fn the_older_end_is_the_one_to_update() {
        assert_eq!(update_for(6, 5), Some(Update::Host));
        assert_eq!(update_for(6, 6), None);
        assert_eq!(update_for(6, 7), Some(Update::App));
        assert_eq!(mismatch(6, 5, None).update(), Update::Host);
        assert_eq!(mismatch(6, 7, None).update(), Update::App);
        let lacks = Mismatch {
            feature: Some("detail".into()),
            ..mismatch(6, 6, None)
        };
        assert_eq!(lacks.update(), Update::Host);
    }

    #[test]
    fn the_host_command_follows_its_install() {
        assert_eq!(
            mismatch(6, 5, Some(Install::Standalone)).host_command(),
            Some("flexctl self-update")
        );
        assert_eq!(
            mismatch(6, 5, Some(Install::Homebrew)).host_command(),
            Some("brew upgrade --cask flexctl")
        );
        assert_eq!(mismatch(6, 5, Some(Install::App)).host_command(), None);
        assert_eq!(mismatch(6, 5, None).host_command(), None);
        // The app is the one to update: no host command.
        assert_eq!(
            mismatch(6, 7, Some(Install::Standalone)).host_command(),
            None
        );
    }

    #[test]
    fn install_kinds_come_from_the_path() {
        let none = |_: &str| false;
        let of = |p: &str| Install::of(Path::new(p), none);
        assert_eq!(
            of("/Applications/Flexdrum.app/Contents/MacOS/flexctl"),
            Install::App
        );
        assert_eq!(
            of("/opt/homebrew/Caskroom/flexctl/0.1.0/flexctl"),
            Install::Homebrew
        );
        assert_eq!(of("/usr/bin/flexctl"), Install::SystemPackage);
        assert_eq!(
            of("/tmp/.mount_FlexdrXYZ/usr/bin/flexctl"),
            Install::AppImage
        );
        assert_eq!(of("/usr/local/bin/flexctl"), Install::Standalone);
        assert_eq!(
            Install::of(Path::new(r"C:\Program Files\Flexdrum\flexctl.exe"), |n| {
                n == "unins000.exe"
            }),
            Install::App
        );
    }

    #[test]
    fn an_unknown_install_kind_still_parses() {
        let info: HostInfo =
            serde_json::from_str(r#"{"version":"0.9.0","install":"flatpak"}"#).unwrap();
        assert_eq!(info.install, Install::Unknown);
        assert_eq!(
            serde_json::to_string(&HostInfo::this("0.1.0", Install::SystemPackage)).unwrap(),
            r#"{"version":"0.1.0","install":"system-package"}"#
        );
    }
}
