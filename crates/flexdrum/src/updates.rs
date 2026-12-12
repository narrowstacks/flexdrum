//! Software updates. Every GitHub release carries an appcast (Sparkle's RSS format) per OS; see
//! `docs/releasing.md`. macOS installs from its own with Sparkle and Windows with WinSparkle
//! (both through `platform::updater_*`). Linux has no updater: the app reads its appcast itself,
//! here, and links to the release page.
//!
//! The feed address, the EdDSA public key and the version rules are shared with `flexctl`
//! (`flexdrum-update`). A build without the feed and key (any `cargo build`) has no updates at
//! all, so a development build never offers to replace itself.

use std::cmp::Ordering;
use std::time::Duration;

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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// `sparkle:version` (or `sparkle:shortVersionString` when that is all there is).
    pub version: String,
    /// Where the user downloads it: the item's `<link>` (the release page), else the first
    /// matching enclosure.
    pub url: String,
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
        let Some(url) = link.or_else(|| enclosure.attribute("url").map(str::to_string)) else {
            continue;
        };
        out.push(Release { version, url });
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
                    url: "https://example.org/releases/v0.3.0".into()
                },
                // No link: the enclosure; plain "linux" covers every architecture.
                Release {
                    version: "0.2.0".into(),
                    url: "https://example.org/Flexdrum-0.2.0-x86_64.AppImage".into()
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
