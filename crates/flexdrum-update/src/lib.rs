//! The update rules the app and `flexctl` share: where a release build looks for updates, how
//! versions compare, how a download's signature is checked, and fetching over HTTPS. See
//! `docs/releasing.md`.
//!
//! The feed address and the Ed25519 public key are baked in at build time from
//! `packaging/update.env` by the release scripts. A build without them (any plain `cargo build`)
//! has neither, so a development build never offers to replace itself.

use std::cmp::Ordering;
use std::process::{Command, Stdio};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

/// Where a release's update files are (`.../releases/latest/download`), when this build was made
/// by the release scripts.
pub const FEED_BASE: Option<&str> = option_env!("FLEXDRUM_UPDATE_BASE");

/// The base64 Ed25519 public key updates are signed with (Sparkle's `SUPublicEDKey`).
pub const PUBLIC_KEY: Option<&str> = option_env!("FLEXDRUM_UPDATE_KEY");

/// The address of `file` in the release feed, when this build has one.
pub fn feed_url(file: &str) -> Option<String> {
    Some(format!("{}/{file}", FEED_BASE?.trim_end_matches('/')))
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

/// Checks `signature` (base64, as Sparkle's `sign_update` prints it) over `data` against
/// `public_key` (base64, as `generate_keys` prints it).
pub fn verify(data: &[u8], signature: &str, public_key: &str) -> Result<(), String> {
    let key: [u8; 32] = BASE64
        .decode(public_key.trim())
        .ok()
        .and_then(|k| k.try_into().ok())
        .ok_or("the update key is not a base64 Ed25519 public key")?;
    let sig: [u8; 64] = BASE64
        .decode(signature.trim())
        .ok()
        .and_then(|s| s.try_into().ok())
        .ok_or("the signature is not a base64 Ed25519 signature")?;
    let key = ed25519_dalek::VerifyingKey::from_bytes(&key)
        .map_err(|_| "the update key is not a valid Ed25519 public key")?;
    key.verify_strict(data, &ed25519_dalek::Signature::from_bytes(&sig))
        .map_err(|_| {
            "the signature does not match: the file is damaged or not from a release".into()
        })
}

/// Fetches `url` with the system's `curl` (in macOS since long before 10.13, Windows 10 1803 and
/// later, and every desktop Linux), so neither the app nor `flexctl` carries an HTTP or TLS stack.
/// HTTPS only. Blocking.
pub fn http_get(url: &str, timeout: Duration, user_agent: &str) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new("curl");
    cmd.args([
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--max-time",
    ])
    .arg(timeout.as_secs().max(1).to_string())
    .args(["--proto", "=https", "--user-agent", user_agent])
    .arg(url)
    .stdin(Stdio::null());
    // The Windows app is a GUI program: without this, each update check would open a console
    // window for curl. The output is piped either way, so `flexctl` loses nothing.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("could not run curl: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    // RFC 8032, test 2: a one-byte message.
    const KEY: &str = "PUAXw+hDiVqStwqnTRt+vJyYLM8uxJaMwM1V8Sr0Zgw=";
    const SIG: &str =
        "kqAJqfDUyrhyDoILX2QlQKKye1QWUD+Ps3YiI+vbadoIWsHkPhWZbkWPNhPQ8R2MOHsurrQwKu6wDSkWErsMAA==";

    #[test]
    fn signatures_verify() {
        assert_eq!(verify(&[0x72], SIG, KEY), Ok(()));
        assert!(verify(&[0x73], SIG, KEY).is_err());
        assert!(verify(&[0x72], SIG, "not a key").is_err());
        assert!(verify(&[0x72], "c2hvcnQ=", KEY).is_err());
    }
}
