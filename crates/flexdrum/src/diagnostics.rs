//! Bug report text and bundles (Settings > Developer): what the app is, what it runs on, the
//! scanner, the settings that matter and the recent log. Never any image data.

use std::io;
use std::path::{Path, PathBuf};

/// The commit the app was built from (`build.rs`), "unknown" outside a git checkout.
pub const COMMIT: &str = env!("FLEXDRUM_COMMIT");

/// Log lines in the copied text.
pub const RECENT_LINES: usize = 40;

/// The scanner connected when the report was made.
#[derive(Clone, Debug, Default)]
pub struct ScannerFacts {
    pub name: String,
    pub serial: String,
    pub firmware: String,
    pub simulated: bool,
}

/// What a report says.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub os: String,
    pub scanner: Option<ScannerFacts>,
    /// Settings that change behavior, as `name: value`.
    pub settings: Vec<(String, String)>,
    pub log_file: Option<PathBuf>,
    pub recent_log: Vec<String>,
}

/// The report as text. With `redact`, the home folder becomes `~`, the user name `<user>`, and
/// the scanner's serial number is left out.
pub fn report(f: &Facts, redact: bool) -> String {
    let mut out = String::from("Flexdrum diagnostics\n");
    out += &format!("app: {}\n", env!("CARGO_PKG_VERSION"));
    out += &format!("commit: {COMMIT}\n");
    out += &format!("os: {}\n", f.os);
    out += &format!("arch: {}\n", std::env::consts::ARCH);
    match &f.scanner {
        Some(s) => {
            let serial = if redact || s.serial.is_empty() {
                String::new()
            } else {
                format!(" serial {}", s.serial)
            };
            out += &format!(
                "scanner: {}{}{serial}\nfirmware: {}\n",
                s.name,
                if s.simulated { " (simulator)" } else { "" },
                if s.firmware.is_empty() {
                    "unknown"
                } else {
                    &s.firmware
                },
            );
        }
        None => out += "scanner: none\nfirmware: -\n",
    }
    out += "settings:\n";
    for (k, v) in &f.settings {
        out += &format!("  {k}: {v}\n");
    }
    if let Some(p) = &f.log_file {
        out += &format!("log file: {}\n", p.display());
    }
    out += &format!("recent log ({} lines):\n", f.recent_log.len());
    for l in &f.recent_log {
        out += &format!("  {l}\n");
    }
    if redact { redact_text(&out) } else { out }
}

/// The user's home folder and name, for [`redact_with`].
fn identity() -> (Option<String>, Option<String>) {
    let home = dirs::home_dir().map(|h| h.display().to_string());
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok();
    (home, user)
}

/// [`redact_with`] for this user.
pub fn redact_text(text: &str) -> String {
    let (home, user) = identity();
    redact_with(text, home.as_deref(), user.as_deref())
}

/// The home folder written as `~` and the user name (a whole word of at least three letters,
/// so it does not eat parts of other words) as `<user>`.
pub fn redact_with(text: &str, home: Option<&str>, user: Option<&str>) -> String {
    let mut out = match home {
        Some(h) if h.len() > 1 => text.replace(h, "~"),
        _ => text.to_string(),
    };
    if let Some(u) = user.filter(|u| u.len() >= 3) {
        let mut done = String::with_capacity(out.len());
        let mut rest = out.as_str();
        while let Some(i) = rest.find(u) {
            let before = rest[..i].chars().next_back();
            let after = rest[i + u.len()..].chars().next();
            let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
            done += &rest[..i];
            done += if word(before) || word(after) {
                u
            } else {
                "<user>"
            };
            rest = &rest[i + u.len()..];
        }
        done += rest;
        out = done;
    }
    out
}

/// Writes a bundle folder at `dir`: the report, the settings file and the log files (each
/// redacted with `redact`). Returns the files written.
pub fn write_bundle(
    dir: &Path,
    report: &str,
    settings: Option<&Path>,
    logs: &[PathBuf],
    redact: bool,
) -> io::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dir)?;
    let clean = |s: String| if redact { redact_text(&s) } else { s };
    let mut written = Vec::new();
    let mut put = |name: &str, text: String| -> io::Result<()> {
        let path = dir.join(name);
        std::fs::write(&path, text)?;
        written.push(path);
        Ok(())
    };
    put("diagnostics.txt", report.to_string())?;
    if let Some(s) = settings.and_then(|p| std::fs::read_to_string(p).ok()) {
        put("settings.json", clean(s))?;
    }
    for log in logs {
        let Some(name) = log.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let text = String::from_utf8_lossy(&std::fs::read(log)?).into_owned();
        put(name, clean(text))?;
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redaction_hides_the_home_folder_and_user_name_but_not_other_words() {
        let t = "/Users/sam/Pictures/x.3f by sam, samples at /Users/sam";
        assert_eq!(
            redact_with(t, Some("/Users/sam"), Some("sam")),
            "~/Pictures/x.3f by <user>, samples at ~"
        );
        assert_eq!(redact_with("ab ab", None, Some("ab")), "ab ab");
    }

    #[test]
    fn a_report_names_the_app_system_scanner_settings_and_log() {
        let f = Facts {
            os: "macOS 26.1".into(),
            scanner: Some(ScannerFacts {
                name: "Flextight 848".into(),
                serial: "SN123".into(),
                firmware: "R185".into(),
                simulated: true,
            }),
            settings: vec![("log level".into(), "Debug".into())],
            log_file: None,
            recent_log: vec!["a line".into()],
        };
        let r = report(&f, false);
        for key in [
            "app: ",
            "commit: ",
            "os: macOS 26.1",
            "arch: ",
            "scanner: Flextight 848 (simulator) serial SN123",
            "firmware: R185",
            "  log level: Debug",
            "recent log (1 lines):\n  a line",
        ] {
            assert!(r.contains(key), "{key:?} in {r}");
        }
        assert!(!report(&f, true).contains("SN123"));
        let none = report(&Facts::default(), true);
        assert!(none.contains("scanner: none"));
    }

    #[test]
    fn a_bundle_holds_the_report_settings_and_logs() {
        let dir = std::env::temp_dir().join(format!("flexdrum-diag-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("flexdrum.log");
        std::fs::write(&log, "a log line\n").unwrap();
        let out = dir.join("bundle");
        let files = write_bundle(&out, "report", None, &[log], false).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(
            std::fs::read_to_string(out.join("flexdrum.log")).unwrap(),
            "a log line\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
