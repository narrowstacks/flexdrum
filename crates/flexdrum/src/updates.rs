//! Software updates. Every GitHub release carries an appcast (Sparkle's RSS format) per OS; see
//! `docs/releasing.md`. macOS installs from its own with Sparkle and Windows with WinSparkle
//! (both through `platform::updater_*`). Linux has no updater: the app reads its appcast itself,
//! here, finds out how it was installed ([`install`]) and says how to update that ([`steps`]).
//!
//! The feed address, the EdDSA public key and the version rules are shared with `flexctl`
//! (`flexdrum-update`). A build without the feed and key (any `cargo build`) has no updates at
//! all, so a development build never offers to replace itself.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::Duration;

use flexdrum_session::remote::compat::Install;
pub use flexdrum_update::{PUBLIC_KEY, compare_versions};

/// This OS's appcast (each OS has its own file in the release feed), when this build has one.
pub fn feed_url() -> Option<String> {
    flexdrum_update::feed_url(crate::platform::APPCAST)
}

/// The latest release's page, when this build has a feed (`.../releases/latest/download`).
pub fn releases_page() -> Option<String> {
    let base = flexdrum_update::FEED_BASE?.trim_end_matches('/');
    Some(base.strip_suffix("/download").unwrap_or(base).to_string())
}

/// How often automatic checks run (Sparkle's and WinSparkle's default too).
pub const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// This build's version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// One release in the appcast, for one OS.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Release {
    /// `sparkle:version` (or `sparkle:shortVersionString` when that is all there is).
    pub version: String,
    /// Where the user downloads it: the item's `<link>` (the release page), else the first
    /// matching enclosure.
    pub url: String,
    /// The enclosure itself: on Linux, this architecture's AppImage.
    pub file: Option<String>,
}

/// An update that a check found, kept in the settings: checks run once a day, so the badge must
/// come back when the app starts again before the next one.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Found {
    /// The version that was running. Any other version makes this out of date.
    by: String,
    /// Which release, when our own check found it (Sparkle and WinSparkle show it themselves).
    pub release: Option<Release>,
}

impl Found {
    pub fn new(release: Option<Release>) -> Found {
        Found {
            by: VERSION.into(),
            release,
        }
    }

    /// Whether this version found it: after an update the badge goes away.
    pub fn is_current(&self) -> bool {
        self.by == VERSION
    }
}

/// What a check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    UpToDate,
    Available(Release),
    Failed(String),
}

const SPARKLE_NS: &str = "http://www.andymatuschak.org/xml-namespaces/sparkle";

/// The releases in `xml` that have an enclosure for `os` (a `sparkle:os` value such as
/// `linux-x86_64`; an enclosure matches when its value is `os` or the part before the `-`,
/// so `linux` matches every Linux architecture).
pub fn parse_appcast(xml: &str, os: &str) -> Result<Vec<Release>, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| format!("appcast: {e}"))?;
    let family = os.split('-').next().unwrap_or(os);
    let sparkle = |n: roxmltree::Node, name: &str| {
        n.children()
            .find(|c| c.has_tag_name((SPARKLE_NS, name)))
            .and_then(|c| c.text())
            .map(|t| t.trim().to_string())
    };
    let mut out = Vec::new();
    for item in doc.descendants().filter(|n| n.has_tag_name("item")) {
        let enclosure = item.children().find(|c| {
            c.has_tag_name("enclosure")
                && c.attribute((SPARKLE_NS, "os"))
                    .is_some_and(|o| o == os || o == family)
        });
        let Some(enclosure) = enclosure else { continue };
        // Sparkle puts the versions on the item; old feeds put them on the enclosure.
        let version = sparkle(item, "version")
            .or_else(|| {
                enclosure
                    .attribute((SPARKLE_NS, "version"))
                    .map(str::to_string)
            })
            .or_else(|| sparkle(item, "shortVersionString"));
        let Some(version) = version else { continue };
        let link = item
            .children()
            .find(|c| c.has_tag_name("link"))
            .and_then(|c| c.text())
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        let file = enclosure.attribute("url").map(str::to_string);
        let Some(url) = link.or_else(|| file.clone()) else {
            continue;
        };
        out.push(Release { version, url, file });
    }
    Ok(out)
}

/// The newest release that is newer than `current`, if any.
pub fn newest_after(releases: &[Release], current: &str) -> Option<Release> {
    releases
        .iter()
        .filter(|r| compare_versions(&r.version, current) == Ordering::Greater)
        .max_by(|a, b| compare_versions(&a.version, &b.version))
        .cloned()
}

/// This machine's `sparkle:os` value on Linux (`linux-x86_64`, `linux-aarch64`).
pub fn linux_os() -> String {
    format!("linux-{}", std::env::consts::ARCH)
}

/// What tells how this copy was installed on Linux, read from the computer by [`install`].
struct Clues {
    exe: PathBuf,
    /// The AppImage file this runs from, when it does.
    appimage: Option<PathBuf>,
    /// The files Homebrew's cask has (what its Caskroom entries lead to).
    brew: Vec<PathBuf>,
    /// dpkg installed the `flexdrum` package.
    dpkg: bool,
}

impl Clues {
    fn read() -> Clues {
        let exe = std::env::current_exe().unwrap_or_default();
        // The variables also reach programs that an AppImage starts, so this one counts only
        // when it runs from that AppImage's folder.
        let appimage = std::env::var_os("APPDIR")
            .filter(|dir| !dir.is_empty() && exe.starts_with(dir))
            .and_then(|_| std::env::var_os("APPIMAGE"))
            .map(PathBuf::from);
        Clues {
            exe,
            appimage,
            brew: brew_files(),
            dpkg: Path::new("/var/lib/dpkg/info/flexdrum.list").exists(),
        }
    }

    fn install(&self) -> Install {
        match &self.appimage {
            Some(file) => {
                // Homebrew moves the AppImage to ~/Applications and leaves a link in its
                // Caskroom. Before September 2026 it did the opposite.
                let file = file.canonicalize().unwrap_or_else(|_| file.clone());
                if self.brew.contains(&file) {
                    Install::Homebrew
                } else {
                    Install::AppImage
                }
            }
            None if self.dpkg && self.exe.starts_with("/usr/bin") => Install::SystemPackage,
            // Another package (made from ours for another distribution) or a copy by hand.
            None => Install::Unknown,
        }
    }
}

/// The real files of the `flexdrum` cask, in every place Homebrew for Linux lives.
fn brew_files() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(|h| Path::new(&h).join(".linuxbrew"));
    let prefixes = std::env::var_os("HOMEBREW_PREFIX")
        .map(PathBuf::from)
        .into_iter()
        .chain(Some("/home/linuxbrew/.linuxbrew".into()))
        .chain(home);
    let entries = |dir: PathBuf| std::fs::read_dir(dir).into_iter().flatten().flatten();
    prefixes
        .flat_map(|p| entries(p.join("Caskroom/flexdrum")))
        .flat_map(|version| entries(version.path()))
        .filter_map(|file| file.path().canonicalize().ok())
        .collect()
}

/// How a person updates this copy on Linux.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Steps {
    pub install: Install,
    /// The file to download first.
    pub download: Option<String>,
    /// The command to run in a terminal (in the folder of the download, when there is one).
    pub command: Option<String>,
}

/// The steps for this copy. Reads a few files: how it was installed.
pub fn steps_here(release: &Release) -> Steps {
    let clues = Clues::read();
    steps(
        release,
        clues.install(),
        clues.appimage.as_deref(),
        std::env::consts::ARCH,
    )
}

/// The steps to `release` for a copy installed with `install`, running from `appimage`.
pub fn steps(release: &Release, install: Install, appimage: Option<&Path>, arch: &str) -> Steps {
    let found = match install {
        // `brew upgrade` alone can use a list of versions that is a day old.
        Install::Homebrew => Some((
            None,
            "brew update && brew upgrade --cask flexdrum".to_string(),
        )),
        // The .deb is beside the AppImage in the release (tools/release/linux.sh names it).
        Install::SystemPackage => release.file.as_deref().and_then(|file| {
            let (folder, _) = file.rsplit_once('/')?;
            let arch = match arch {
                "x86_64" => "amd64",
                "aarch64" => "arm64",
                _ => return None,
            };
            let name = format!("flexdrum_{}_{arch}.deb", release.version);
            plain(&name).then_some(())?;
            Some((
                Some(format!("{folder}/{name}")),
                format!("sudo apt install ./{name}"),
            ))
        }),
        // Over the old file, so its launcher and the file type still find it.
        Install::AppImage => release.file.as_deref().and_then(|file| {
            let name = file.rsplit_once('/')?.1;
            plain(name).then_some(())?;
            let old = quoted(&appimage?.display().to_string());
            Some((
                Some(file.to_string()),
                format!("chmod +x ./{name} && mv ./{name} {old}"),
            ))
        }),
        _ => None,
    };
    match found {
        Some((download, command)) => Steps {
            install,
            download,
            command: Some(command),
        },
        None => Steps {
            install: Install::Unknown,
            download: None,
            command: None,
        },
    }
}

/// Whether a name from the feed can go into a command as it is: nothing a shell reads as more
/// than a file name. The feed is not signed.
fn plain(name: &str) -> bool {
    name.chars()
        .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// `s` as one word for a shell.
fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Checks the feed for a newer release for `os`, blocking: run it off the main thread.
pub fn check(feed: &str, os: &str) -> Outcome {
    match flexdrum_update::http_get(
        feed,
        Duration::from_secs(30),
        &format!("Flexdrum/{VERSION}"),
    ) {
        Ok(body) => match String::from_utf8(body)
            .map_err(|e| format!("appcast: {e}"))
            .and_then(|xml| parse_appcast(&xml, os))
        {
            Ok(releases) => match newest_after(&releases, VERSION) {
                Some(r) => Outcome::Available(r),
                None => Outcome::UpToDate,
            },
            Err(e) => Outcome::Failed(e),
        },
        Err(e) => Outcome::Failed(e),
    }
}

/// Whether an automatic check is due, from the last one (Unix seconds) and the time now.
pub fn check_due(last: Option<i64>, now: i64) -> bool {
    last.is_none_or(|t| now - t >= CHECK_INTERVAL.as_secs() as i64 || t > now)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">
  <channel>
    <title>Flexdrum</title>
    <item>
      <title>Flexdrum 0.3.0</title>
      <link>https://example.org/releases/v0.3.0</link>
      <sparkle:version>0.3.0</sparkle:version>
      <enclosure url="https://example.org/Flexdrum-0.3.0.dmg" sparkle:os="macos" length="1" type="application/octet-stream" sparkle:edSignature="x"/>
    </item>
    <item>
      <title>Flexdrum 0.3.0</title>
      <link>https://example.org/releases/v0.3.0</link>
      <sparkle:version>0.3.0</sparkle:version>
      <enclosure url="https://example.org/Flexdrum-0.3.0-x86_64.AppImage" sparkle:os="linux-x86_64" length="1" type="application/octet-stream" sparkle:edSignature="x"/>
    </item>
    <item>
      <title>Flexdrum 0.2.0</title>
      <sparkle:version>0.2.0</sparkle:version>
      <enclosure url="https://example.org/Flexdrum-0.2.0-x86_64.AppImage" sparkle:os="linux" length="1" type="application/octet-stream" sparkle:edSignature="x"/>
    </item>
  </channel>
</rss>"#;

    #[test]
    fn picks_this_os_items_and_their_page() {
        let r = parse_appcast(FEED, "linux-x86_64").unwrap();
        assert_eq!(
            r,
            vec![
                Release {
                    version: "0.3.0".into(),
                    url: "https://example.org/releases/v0.3.0".into(),
                    file: Some("https://example.org/Flexdrum-0.3.0-x86_64.AppImage".into()),
                },
                // No link: the enclosure; plain "linux" covers every architecture.
                Release {
                    version: "0.2.0".into(),
                    url: "https://example.org/Flexdrum-0.2.0-x86_64.AppImage".into(),
                    file: Some("https://example.org/Flexdrum-0.2.0-x86_64.AppImage".into()),
                },
            ]
        );
        assert_eq!(parse_appcast(FEED, "linux-aarch64").unwrap().len(), 1);
        assert_eq!(parse_appcast(FEED, "windows-x64").unwrap(), vec![]);
    }

    #[test]
    fn newest_newer_release() {
        let r = parse_appcast(FEED, "linux-x86_64").unwrap();
        assert_eq!(newest_after(&r, "0.1.0").unwrap().version, "0.3.0");
        assert_eq!(newest_after(&r, "0.3.0"), None);
        assert_eq!(newest_after(&r, "0.4.0"), None);
    }

    #[test]
    fn a_found_update_ends_with_the_version_that_found_it() {
        let mut found = Found::new(None);
        assert!(found.is_current());
        found.by = "0.0.1".into();
        assert!(!found.is_current());
    }

    fn clues(exe: &str, appimage: Option<&str>) -> Clues {
        Clues {
            exe: exe.into(),
            appimage: appimage.map(PathBuf::from),
            brew: vec!["/home/a/Applications/Flexdrum.AppImage".into()],
            dpkg: true,
        }
    }

    #[test]
    fn finds_how_it_was_installed() {
        let mounted = "/tmp/.mount_FlexdrX/usr/bin/flexdrum";
        let brew = clues(mounted, Some("/home/a/Applications/Flexdrum.AppImage"));
        assert_eq!(brew.install(), Install::Homebrew);
        // A second copy, downloaded by hand.
        let own = clues(mounted, Some("/home/a/Downloads/Flexdrum.AppImage"));
        assert_eq!(own.install(), Install::AppImage);
        let mut deb = clues("/usr/bin/flexdrum", None);
        assert_eq!(deb.install(), Install::SystemPackage);
        // In /usr/bin, but another package manager put it there.
        deb.dpkg = false;
        assert_eq!(deb.install(), Install::Unknown);
        // The .deb is installed too, but this is a build from source.
        let source = clues("/home/a/flexdrum/target/release/flexdrum", None);
        assert_eq!(source.install(), Install::Unknown);
    }

    #[test]
    fn steps_fit_the_install() {
        let base = "https://example.org/releases/download/v0.3.0";
        let mut release = Release {
            version: "0.3.0".into(),
            url: "https://example.org/releases/tag/v0.3.0".into(),
            file: Some(format!("{base}/Flexdrum-0.3.0-linux-aarch64.AppImage")),
        };
        let old = Path::new("/home/a/it's here/Flexdrum.AppImage");
        let brew = steps(&release, Install::Homebrew, Some(old), "aarch64");
        assert_eq!(brew.download, None);
        assert!(brew.command.unwrap().contains("brew upgrade"));
        let deb = steps(&release, Install::SystemPackage, None, "aarch64");
        assert_eq!(
            deb.download.unwrap(),
            format!("{base}/flexdrum_0.3.0_arm64.deb")
        );
        assert_eq!(
            deb.command.unwrap(),
            "sudo apt install ./flexdrum_0.3.0_arm64.deb"
        );
        let app = steps(&release, Install::AppImage, Some(old), "aarch64");
        assert_eq!(app.download, release.file);
        assert_eq!(
            app.command.unwrap(),
            r"chmod +x ./Flexdrum-0.3.0-linux-aarch64.AppImage && mv ./Flexdrum-0.3.0-linux-aarch64.AppImage '/home/a/it'\''s here/Flexdrum.AppImage'"
        );
        // A feed with more than a name in it never reaches a command.
        for bad in ["0.3.0;x|sh;", "0.3.0 $(x)"] {
            let mut release = release.clone();
            release.version = bad.into();
            release.file = Some(format!("{base}/Flexdrum-{bad}.AppImage"));
            for install in [Install::SystemPackage, Install::AppImage] {
                let refused = steps(&release, install, Some(old), "x86_64");
                assert_eq!((refused.download, refused.command), (None, None));
            }
        }
        // A feed without the file: only the release page is left.
        release.file = None;
        let none = steps(&release, Install::AppImage, Some(old), "aarch64");
        assert_eq!((none.install, none.command), (Install::Unknown, None));
    }

    #[test]
    fn bad_feed_is_an_error() {
        assert!(parse_appcast("<rss", "linux").is_err());
    }

    #[test]
    fn automatic_check_once_a_day() {
        let day = CHECK_INTERVAL.as_secs() as i64;
        assert!(check_due(None, 1000));
        assert!(!check_due(Some(1000), 1000 + day - 1));
        assert!(check_due(Some(1000), 1000 + day));
        // A clock set back: check rather than wait for it to catch up.
        assert!(check_due(Some(1000 + day), 1000));
    }
}
