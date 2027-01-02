//! Share this scanner: what the app and its menu bar helper (`crates/flexdrum-host`) agree on.
//! The app writes [`Shared`], the helper reads it. Whether the helper runs is
//! [`super::control::status`], and whether it starts at login is [`super::startup::installed`]:
//! nothing else remembers either, so the switches cannot disagree with the computer.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::control::{self, Kind, Refusal, Request};
use super::startup::{self, Entry, Program};

/// The helper's program name, without `.exe`.
pub const HELPER: &str = "flexdrum-host";

/// The argument that makes the AppImage run the helper inside it: the image has one entry point,
/// and the program inside has no lasting path.
pub const APPIMAGE_ARG: &str = "--host-helper";

/// Choices for the helper's host, in `host.json` of the config folder.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shared {
    /// The name other computers see; empty for the computer's own.
    pub name: String,
}

impl Shared {
    fn path(config: &Path) -> PathBuf {
        config.join("host.json")
    }

    /// The choices, or the usual ones when none are stored.
    pub fn load(config: &Path) -> Shared {
        std::fs::read(Self::path(config))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, config: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(config)?;
        std::fs::write(Self::path(config), serde_json::to_string_pretty(self)?)
    }

    /// The name other computers see.
    pub fn shown_name(&self) -> String {
        match self.name.trim() {
            "" => super::computer::name(),
            n => n.to_string(),
        }
    }
}

/// How to start the helper at `exe`. In an AppImage (`APPIMAGE` names the image, `APPDIR` the
/// temporary folder with its files) through the image.
pub fn helper(exe: &Path) -> Program {
    let inside = std::env::var_os("APPDIR").is_some_and(|d| exe.starts_with(d));
    match std::env::var_os("APPIMAGE") {
        Some(image) if inside => Program {
            path: image.into(),
            args: vec![APPIMAGE_ARG.into()],
        },
        _ => Program {
            path: exe.into(),
            args: Vec::new(),
        },
    }
}

/// What an installer stopped, for [`after_update`].
const STOPPED: &str = "host-stopped";

/// For an installer, which on Windows cannot replace a running program: ends the helper, or the
/// service of a `flexctl` in `folder`. Refused when that loses a scan.
pub fn stop_for_update(config: &Path, folder: &Path) -> Result<(), Refusal> {
    // From an update that never ended.
    let _ = std::fs::remove_file(config.join(STOPPED));
    let Some(s) = control::status(config) else {
        return Ok(());
    };
    let what = match s.kind {
        Kind::Helper => "helper",
        Kind::Service if startup::service_in(folder) => "service",
        Kind::Service | Kind::Serve => return Ok(()),
    };
    if let Some(Err(e)) = control::ask(config, Request::Stop { force: false }) {
        return Err(e);
    }
    let _ = std::fs::write(config.join(STOPPED), what);
    control::wait_gone(config, std::time::Duration::from_secs(20));
    Ok(())
}

/// After the update: what [`stop_for_update`] ended, which starts again. A service starts here;
/// for the helper the answer is true, and the caller, which is the helper, goes on.
pub fn after_update(config: &Path) -> bool {
    let path = config.join(STOPPED);
    let what = std::fs::read_to_string(&path).unwrap_or_default();
    let _ = std::fs::remove_file(&path);
    if what == "service"
        && let Err(e) = startup::start_service()
    {
        log::warn!("the flexctl service did not start again: {e}");
    }
    what == "helper"
}

/// For an uninstaller: ends the host that runs from `folder`, also during a scan, and removes what
/// starts it at login.
pub fn uninstall(config: &Path, folder: &Path) {
    for (kind, entry) in [
        (Kind::Helper, Entry::Helper),
        (Kind::Service, Entry::Service),
    ] {
        if kind == Kind::Service && !startup::service_in(folder) {
            continue;
        }
        if control::status(config).is_some_and(|s| s.kind == kind) {
            control::ask(config, Request::Stop { force: true });
            control::wait_gone(config, std::time::Duration::from_secs(20));
        }
        if let Err(e) = startup::remove(entry) {
            log::warn!("{e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::control::tests::temp;
    use super::*;

    #[test]
    fn the_name_falls_back_to_the_computer() {
        let dir = temp("share");
        assert_eq!(Shared::load(&dir), Shared::default());
        assert!(!Shared::load(&dir).shown_name().is_empty());
        let s = Shared {
            name: " Studio ".into(),
        };
        s.save(&dir).unwrap();
        assert_eq!(Shared::load(&dir).shown_name(), "Studio");
        std::fs::write(dir.join("host.json"), "{").unwrap();
        assert_eq!(Shared::load(&dir), Shared::default());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn nothing_starts_again_when_nothing_ran() {
        let dir = temp("share-update");
        assert_eq!(stop_for_update(&dir, &dir), Ok(()));
        assert!(!after_update(&dir));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
