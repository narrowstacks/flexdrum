//! Software updates. Every GitHub release carries an appcast (Sparkle's RSS format) per OS; see
//! `docs/releasing.md`. macOS installs from its own with Sparkle and Windows with WinSparkle
//! (both through `platform::updater_*`). Linux has no updater: the app reads its appcast itself,
//! here, and links to the release page.
//!
//! The feed address and the EdDSA public key are baked in at build time from
//! `packaging/update.env` by the release scripts. A build without them (any `cargo build`) has
//! no updates at all, so a development build never offers to replace itself.

use std::cmp::Ordering;
use std::time::Duration;

/// Where the appcasts are, when this build was made by the release scripts.
const FEED_BASE: Option<&str> = option_env!("FLEXDRUM_UPDATE_BASE");

/// The base64 Ed25519 public key update downloads are signed with (Sparkle's `SUPublicEDKey`).
pub const PUBLIC_KEY: Option<&str> = option_env!("FLEXDRUM_UPDATE_KEY");

/// This OS's appcast (each OS has its own file under the feed base), when this build has one.
pub fn feed_url() -> Option<String> {
    Some(format!(
        "{}/{}",
        FEED_BASE?.trim_end_matches('/'),
        crate::platform::APPCAST
    ))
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

/// Compares dotted versions the way Sparkle does for plain numbers: component by component,
/// numbers as numbers, a missing component as 0. A pre-release suffix (`1.0.0-beta.2`) sorts
/// before the release it leads to.
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let split = |v: &str| {
        let v = v.trim().trim_start_matches('v');
        match v.split_once('-') {
            Some((main, pre)) => (main.to_string(), Some(pre.to_string())),
            None => (v.to_string(), None),
        }
    };
    let (am, ap) = split(a);
    let (bm, bp) = split(b);
    let nums = |s: &str| -> Vec<u64> { s.split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    let (an, bn) = (nums(&am), nums(&bm));
    for i in 0..an.len().max(bn.len()) {
        let o = an
            .get(i)
            .copied()
            .unwrap_or(0)
            .cmp(&bn.get(i).copied().unwrap_or(0));
        if o != Ordering::Equal {
            return o;
        }
    }
    match (ap, bp) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(x), Some(y)) => compare_pre(&x, &y),
    }
}

/// Pre-release tags (`beta.2`, `rc.1`) by part: numbers as numbers, words as text.
fn compare_pre(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.split('.'), b.split('.'));
    loop {
        let o = match (a.next(), b.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => Ordering::Less,
            (Some(_), None) => Ordering::Greater,
            (Some(x), Some(y)) => match (x.parse::<u64>(), y.parse::<u64>()) {
                (Ok(x), Ok(y)) => x.cmp(&y),
                _ => x.cmp(y),
            },
        };
        if o != Ordering::Equal {
            return o;
        }
    }
}

/// This machine's `sparkle:os` value on Linux (`linux-x86_64`, `linux-aarch64`).
pub fn linux_os() -> String {
    format!("linux-{}", std::env::consts::ARCH)
}

/// Checks the feed for a newer release for `os`, blocking: run it off the main thread.
pub fn check(feed: &str, os: &str) -> Outcome {
    match crate::platform::http_get(feed, Duration::from_secs(30)) {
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
    fn versions_compare_by_number() {
        use Ordering::*;
        assert_eq!(compare_versions("0.10.0", "0.9.9"), Greater);
        assert_eq!(compare_versions("1.0", "1.0.0"), Equal);
        assert_eq!(compare_versions("v1.2.0", "1.2.0"), Equal);
        assert_eq!(compare_versions("1.0.0-beta.2", "1.0.0"), Less);
        assert_eq!(compare_versions("1.0.0-beta.10", "1.0.0-beta.9"), Greater);
        assert_eq!(compare_versions("1.0.0-rc.1", "1.0.0-beta.3"), Greater);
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
