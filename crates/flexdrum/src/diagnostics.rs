//! Bug report text and bundles (Settings > Developer): what the app is, what it runs on, the
//! scanner, the settings that matter and the recent log. Never any image data.

use std::io;
use std::path::{Path, PathBuf};

use flexdrum_library::stats::Stats;
use serde_json::Value;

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

/// The report as text, cleaned with `redact`, which also leaves out the connected scanner's serial
/// number.
pub fn report(f: &Facts, redact: Option<&Redaction>) -> String {
    let mut out = String::from("Flexdrum diagnostics\n");
    out += &format!("app: {}\n", env!("CARGO_PKG_VERSION"));
    out += &format!("commit: {COMMIT}\n");
    out += &format!("os: {}\n", f.os);
    out += &format!("arch: {}\n", std::env::consts::ARCH);
    match &f.scanner {
        Some(s) => {
            let serial = if redact.is_some() || s.serial.is_empty() {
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
    match redact {
        Some(r) => r.apply(&out),
        None => out,
    }
}

/// What the privacy option takes out of a text that leaves this computer: the home folder, the
/// user name and the serial numbers of the scanners this computer has used.
#[derive(Clone, Debug, Default)]
pub struct Redaction {
    home: Option<String>,
    user: Option<String>,
    /// Longest first, so no serial number is cut by a shorter one inside it.
    serials: Vec<String>,
}

impl Redaction {
    /// For this user and `serials` (see [`known_serials`]).
    pub fn new(serials: impl IntoIterator<Item = String>) -> Redaction {
        Redaction {
            home: dirs::home_dir().map(|h| h.display().to_string()),
            user: std::env::var("USER")
                .or_else(|_| std::env::var("USERNAME"))
                .ok(),
            serials: Redaction::forms(serials),
        }
    }

    /// Every way a serial number is written: as it is, as a folder name (the state backups) and
    /// as hex (a raw mode page in the log). Fewer than three letters and digits is no serial
    /// number.
    fn forms(serials: impl IntoIterator<Item = String>) -> Vec<String> {
        let mut out: Vec<String> = serials
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| s.chars().filter(char::is_ascii_alphanumeric).count() >= 3)
            .flat_map(|s| {
                [
                    flextight::bringup::file_label(&s),
                    flextight::trace::hex(s.as_bytes()),
                    s,
                ]
            })
            .collect();
        out.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        out.dedup();
        out
    }

    /// `text` with each serial number as `<serial>`, the home folder as `~` and the user name (a
    /// whole word of at least three letters, so it does not eat parts of other words) as
    /// `<user>`.
    pub fn apply(&self, text: &str) -> String {
        let mut out = text.to_string();
        for s in &self.serials {
            out = out.replace(s, "<serial>");
        }
        if let Some(h) = self.home.as_deref().filter(|h| h.len() > 1) {
            out = out.replace(h, "~");
        }
        if let Some(u) = self.user.as_deref().filter(|u| u.len() >= 3) {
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
}

/// The serial numbers that can be in the logs: the connected scanner's, and those of earlier ones
/// from the statistics and the state backups in `backups` (one folder per serial number).
pub fn known_serials(
    connected: Option<&str>,
    stats: Option<&Stats>,
    backups: &Path,
) -> Vec<String> {
    let mut out: Vec<String> = connected.map(str::to_string).into_iter().collect();
    match stats.map(Stats::serials) {
        Some(Ok(s)) => out.extend(s),
        Some(Err(e)) => log::warn!("diagnostics: serial numbers in the statistics: {e}"),
        None => {}
    }
    out.extend(
        std::fs::read_dir(backups)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().into_string().ok()),
    );
    out
}

/// The text of a settings.json without its network secrets. The credential store holds them, but
/// one from an older version stays in the file when the store refuses it
/// (`NetworkSettings::legacy_secret`). A file that cannot be read as JSON is left out, because a
/// secret in it cannot be found.
fn settings_without_secrets(text: &str) -> String {
    fn strip(v: &mut Value) {
        match v {
            Value::Object(o) => {
                for (k, v) in o {
                    if k == "secret" {
                        *v = Value::from("<removed>");
                    } else {
                        strip(v);
                    }
                }
            }
            Value::Array(a) => a.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let clean = serde_json::from_str::<Value>(text).and_then(|mut v| {
        strip(&mut v);
        serde_json::to_string_pretty(&v)
    });
    clean.unwrap_or_else(|e| format!("Left out: settings.json is not valid JSON ({e})\n"))
}

/// Writes a bundle folder at `dir`: the report, the settings file (never with a network secret)
/// and the log files, each cleaned with `redact`. Returns the files written.
pub fn write_bundle(
    dir: &Path,
    report: &str,
    settings: Option<&Path>,
    logs: &[PathBuf],
    redact: Option<&Redaction>,
) -> io::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dir)?;
    let clean = |s: String| redact.map_or_else(|| s.clone(), |r| r.apply(&s));
    let mut written = Vec::new();
    let mut put = |name: &str, text: String| -> io::Result<()> {
        let path = dir.join(name);
        std::fs::write(&path, text)?;
        written.push(path);
        Ok(())
    };
    put("diagnostics.txt", report.to_string())?;
    if let Some(s) = settings.and_then(|p| std::fs::read_to_string(p).ok()) {
        put("settings.json", clean(settings_without_secrets(&s)))?;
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

    fn redaction(home: Option<&str>, user: Option<&str>, serials: &[&str]) -> Redaction {
        Redaction {
            home: home.map(str::to_string),
            user: user.map(str::to_string),
            serials: Redaction::forms(serials.iter().map(|s| s.to_string())),
        }
    }

    #[test]
    fn redaction_hides_the_home_folder_and_user_name_but_not_other_words() {
        let t = "/Users/sam/Pictures/x.3f by sam, samples at /Users/sam";
        assert_eq!(
            redaction(Some("/Users/sam"), Some("sam"), &[]).apply(t),
            "~/Pictures/x.3f by <user>, samples at ~"
        );
        assert_eq!(redaction(None, Some("ab"), &[]).apply("ab ab"), "ab ab");
    }

    #[test]
    fn redaction_hides_serial_numbers_in_every_form_the_log_has() {
        let r = redaction(None, None, &["AB 1234", "AB 12345 ", "", "---"]);
        assert_eq!(
            r.apply(
                "reconnected to Flextight 848 AB 12345\n\
                 backed up to Scanners/AB-1234/state-1.json\n\
                 page 0x3c (Conf) select 0: 00414220313233340000 -> {\"scanner_id\":\"AB 1234\"}"
            ),
            "reconnected to Flextight 848 <serial>\n\
             backed up to Scanners/<serial>/state-1.json\n\
             page 0x3c (Conf) select 0: 00<serial>0000 -> {\"scanner_id\":\"<serial>\"}"
        );
    }

    #[test]
    fn earlier_scanners_are_known_from_the_statistics_and_the_backups() {
        let dir = std::env::temp_dir().join(format!("flexdrum-serials-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("BACKUP1")).unwrap();
        let stats = Stats::open_in_memory().unwrap();
        stats
            .add_pass(&flexdrum_library::stats::Pass {
                serial: "STATS1".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            known_serials(Some("NOW1"), Some(&stats), &dir),
            ["NOW1", "STATS1", "BACKUP1"]
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert!(known_serials(None, None, &dir).is_empty());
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
        let r = report(&f, None);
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
        assert!(!report(&f, Some(&redaction(None, None, &[]))).contains("SN123"));
        let none = report(&Facts::default(), Some(&Redaction::default()));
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
        let files = write_bundle(&out, "report", None, &[log], None).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(
            std::fs::read_to_string(out.join("flexdrum.log")).unwrap(),
            "a log line\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bundle_never_holds_the_network_secret_and_hides_serials_when_asked() {
        let dir = std::env::temp_dir().join(format!("flexdrum-diag-s-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("flexdrum.log");
        std::fs::write(&log, "scanner state changed: SN123456\n").unwrap();
        // As the app writes it when the credential store refused the secret.
        let settings = dir.join("settings.json");
        let net = crate::workspace::NetworkSettings {
            legacy_secret: "hunter22".into(),
            ..Default::default()
        };
        let json = serde_json::json!({ "network": net, "name_template": "SN123456-{n}" });
        std::fs::write(&settings, json.to_string()).unwrap();
        let bundle = |settings: &Path, redact: Option<&Redaction>| {
            let out = dir.join("bundle");
            let logs = std::slice::from_ref(&log);
            write_bundle(&out, "report", Some(settings), logs, redact).unwrap();
            ["settings.json", "flexdrum.log"].map(|f| std::fs::read_to_string(out.join(f)).unwrap())
        };
        let [s, l] = bundle(&settings, None);
        assert!(!s.contains("hunter22") && s.contains("<removed>"), "{s}");
        assert!(s.contains("SN123456") && l.contains("SN123456"));
        let [s, l] = bundle(&settings, Some(&redaction(None, None, &["SN123456"])));
        assert!(!s.contains("hunter22") && !s.contains("SN123456"), "{s}");
        assert!(!l.contains("SN123456"), "{l}");
        // A damaged file: the secret cannot be found, so nothing of it goes in.
        std::fs::write(&settings, "{\"network\":{\"secret\":\"hunter22\"").unwrap();
        let [s, _] = bundle(&settings, None);
        assert!(s.starts_with("Left out") && !s.contains("hunter22"), "{s}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
