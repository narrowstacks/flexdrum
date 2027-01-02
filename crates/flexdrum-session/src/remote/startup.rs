//! Starting a scanner host with the computer, without administrator rights: an entry for this user
//! that the system runs at login. `flexctl service install` and the helper's Start at Login share
//! it. On Linux the service can also start before the login, when the user has lingering on.
//!
//! What each system gets:
//! - macOS: a LaunchAgent in `~/Library/LaunchAgents` (it works on 10.13; `SMAppService` needs 13).
//! - Linux: a systemd user service for [`Entry::Service`], and an autostart file for
//!   [`Entry::Helper`], whose tray icon needs the desktop.
//! - Windows: a scheduled task for [`Entry::Service`], which has no window to close, and a value of
//!   the user's `Run` key for [`Entry::Helper`], which Task Manager shows under Startup apps.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Which program the system starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    /// `flexctl serve`, kept running by the system.
    Service,
    /// The menu bar or tray program.
    Helper,
}

/// A program with its arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub path: PathBuf,
    pub args: Vec<String>,
}

impl Program {
    fn words(&self) -> Vec<String> {
        let path = self.path.to_string_lossy().into_owned();
        std::iter::once(path)
            .chain(self.args.iter().cloned())
            .collect()
    }
}

/// Makes the entry, in place of an earlier one. A service also starts now; the helper does not,
/// because the program that asks for its entry starts it.
pub fn install(entry: Entry, program: &Program, log: &Path) -> Result<(), String> {
    if program
        .words()
        .iter()
        .any(|w| w.contains(['\n', '\r', '\0']))
    {
        return Err("a path or option with a line break cannot start with the computer".into());
    }
    imp::install(entry, program, log)
}

/// Removes the entry, and ends a service that it started; false when there was none.
pub fn remove(entry: Entry) -> Result<bool, String> {
    if !installed(entry) {
        return Ok(false);
    }
    imp::remove(entry).map(|()| true)
}

pub fn installed(entry: Entry) -> bool {
    imp::installed(entry)
}

/// Whether the service is a program inside `folder`.
pub fn service_in(folder: &Path) -> bool {
    imp::service_in(folder)
}

/// Starts an installed service that does not run.
pub fn start_service() -> Result<(), String> {
    if installed(Entry::Service) {
        imp::start_service()
    } else {
        Ok(())
    }
}

/// Runs one of the system's programs; what it prints, or its error text when it fails.
fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let mut c = Command::new(program);
    c.args(args).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    let out = c.output().map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let said = [out.stderr, out.stdout]
        .iter()
        .map(|b| String::from_utf8_lossy(b).trim().to_string())
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| out.status.to_string());
    Err(format!("{program} {}: {said}", args.join(" ")))
}

/// Where the system writes what the service prints; `log` is the file that [`install`] got.
pub fn service_log(log: &Path) -> String {
    if cfg!(all(unix, not(target_os = "macos"))) {
        "see why with: journalctl --user -u flexdrum-host".into()
    } else {
        format!("see why in {}", log.display())
    }
}

/// The service can also start before the login, when the user has lingering on.
pub const LINGERS: bool = cfg!(all(unix, not(target_os = "macos")));

#[cfg(any(target_os = "macos", windows, test))]
fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(unix)]
fn write(path: &Path, text: &str) -> Result<(), String> {
    let why = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(why)?;
    }
    std::fs::write(path, text).map_err(why)
}

#[cfg(unix)]
fn delete(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("{}: {e}", path.display()))
        }
        _ => Ok(()),
    }
}

#[cfg(unix)]
fn home() -> Result<PathBuf, String> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
        .ok_or_else(|| "there is no home folder (HOME)".into())
}

/// The LaunchAgent file. launchd starts a service again after a failure; a stop is no failure.
#[cfg(any(target_os = "macos", test))]
fn launch_agent(entry: Entry, label: &str, program: &Program, log: &Path) -> String {
    let words: String = (program.words().iter())
        .map(|w| format!("\n        <string>{}</string>", xml(w)))
        .collect();
    let more = match entry {
        Entry::Service => format!(
            "\n    <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>\
             \n    <key>ThrottleInterval</key><integer>10</integer>\
             \n    <key>StandardErrorPath</key><string>{}</string>",
            xml(&log.to_string_lossy())
        ),
        // System Settings > General > Login Items shows it under the app's name.
        Entry::Helper => "\n    <key>AssociatedBundleIdentifiers</key>\
             <string>org.flexdrum.app</string>\
             \n    <key>LimitLoadToSessionType</key><string>Aqua</string>"
            .into(),
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key><string>{label}</string>
    <key>ProgramArguments</key>
    <array>{words}
    </array>
    <key>RunAtLoad</key><true/>
    <key>ProcessType</key><string>Interactive</string>{more}
</dict>
</plist>
"#
    )
}

/// One word of a systemd `ExecStart`: quoted, with its own escapes, specifiers and variables.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn systemd_word(s: &str) -> String {
    let s = s
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
        .replace('$', "$$");
    format!("\"{s}\"")
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn systemd_unit(program: &Program) -> String {
    let words: Vec<String> = program.words().iter().map(|w| systemd_word(w)).collect();
    format!(
        "[Unit]\n\
         Description=Flexdrum scanner host\n\
         \n\
         [Service]\n\
         ExecStart={}\n\
         Restart=on-failure\n\
         RestartSec=10\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        words.join(" ")
    )
}

/// One word of a desktop entry's `Exec`. The value's own escapes come on top of the quoting.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn desktop_word(s: &str) -> String {
    let mut quoted = String::from("\"");
    for c in s.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            quoted.push('\\');
        }
        if c == '%' {
            quoted.push('%');
        }
        quoted.push(c);
    }
    quoted.push('"');
    quoted.replace('\\', "\\\\")
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn desktop_entry(program: &Program) -> String {
    let words: Vec<String> = program.words().iter().map(|w| desktop_word(w)).collect();
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Flexdrum scanner host\n\
         Exec={}\n\
         TryExec={}\n\
         Icon=flexdrum\n\
         NoDisplay=true\n\
         X-GNOME-Autostart-enabled=true\n",
        words.join(" "),
        // Without the program (Flexdrum was removed) the desktop skips the entry.
        program.path.to_string_lossy().replace('\\', "\\\\"),
    )
}

/// One argument as Windows programs read it from a command line.
#[cfg(any(windows, test))]
fn windows_word(s: &str) -> String {
    if !s.is_empty() && !s.contains([' ', '\t', '"']) {
        return s.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in s.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                slashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(slashes));
                slashes = 0;
            }
        }
        if c != '\\' {
            out.push(c);
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

/// The scheduled task: at this user's login, with no time limit (the default ends a task after
/// three days), and on battery too.
#[cfg(any(windows, test))]
fn task(user: &str, program: &Program) -> String {
    let args: Vec<String> = program.args.iter().map(|a| windows_word(a)).collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Shares the Flextight scanner of this computer (flexctl serve).</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <RestartOnFailure>
      <Interval>PT1M</Interval>
      <Count>10</Count>
    </RestartOnFailure>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{command}</Command>
      <Arguments>{args}</Arguments>
    </Exec>
  </Actions>
</Task>
"#,
        user = xml(user),
        command = xml(&program.path.to_string_lossy()),
        args = xml(&args.join(" ")),
    )
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;

    fn label(entry: Entry) -> &'static str {
        match entry {
            Entry::Service => "org.flexdrum.host-service",
            Entry::Helper => "org.flexdrum.app.host",
        }
    }

    fn file(entry: Entry) -> Result<PathBuf, String> {
        Ok(home()?
            .join("Library/LaunchAgents")
            .join(format!("{}.plist", label(entry))))
    }

    /// launchd's name for the login of this user.
    fn domain() -> String {
        // SAFETY: a plain call that cannot fail.
        format!("gui/{}", unsafe { libc::getuid() })
    }

    pub fn installed(entry: Entry) -> bool {
        file(entry).is_ok_and(|f| f.is_file())
    }

    pub fn install(entry: Entry, program: &Program, log: &Path) -> Result<(), String> {
        let path = file(entry)?;
        if let Some(dir) = log.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text = launch_agent(entry, label(entry), program, log);
        if entry == Entry::Helper {
            return write(&path, &text);
        }
        let old = std::fs::read_to_string(&path).ok();
        unload(entry);
        write(&path, &text)
            .and_then(|()| load(&path))
            .inspect_err(|_| {
                let _ = match old {
                    Some(old) => write(&path, &old).and_then(|()| load(&path)),
                    None => delete(&path),
                };
            })
    }

    fn load(path: &Path) -> Result<(), String> {
        let text = path.to_string_lossy();
        let mut last = Ok(String::new());
        // Right after an unload, launchd can still be busy with the old one.
        for _ in 0..10 {
            last = run("/bin/launchctl", &["bootstrap", &domain(), &text]);
            if last.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        last.map(|_| ())
    }

    pub fn service_in(folder: &Path) -> bool {
        let text = file(Entry::Service).map(std::fs::read_to_string);
        matches!(text, Ok(Ok(t)) if t.contains(&xml(&folder.to_string_lossy())))
    }

    pub fn start_service() -> Result<(), String> {
        let name = format!("{}/{}", domain(), label(Entry::Service));
        run("/bin/launchctl", &["kickstart", &name]).map(|_| ())
    }

    /// Ends the loaded entry. That it was not loaded is no error.
    fn unload(entry: Entry) {
        let name = format!("{}/{}", domain(), label(entry));
        if let Err(e) = run("/bin/launchctl", &["bootout", &name]) {
            log::debug!("{e}");
        }
    }

    pub fn remove(entry: Entry) -> Result<(), String> {
        delete(&file(entry)?)?;
        // The helper's own entry may have started this very process, so it only loses its file:
        // launchd then does not start it at the next login.
        if entry == Entry::Service {
            unload(entry);
        }
        Ok(())
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod imp {
    use super::*;

    const UNIT: &str = "flexdrum-host.service";

    fn file(entry: Entry) -> Result<PathBuf, String> {
        let config = match std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from) {
            Some(d) if d.is_absolute() => d,
            _ => home()?.join(".config"),
        };
        Ok(match entry {
            Entry::Service => config.join("systemd/user").join(UNIT),
            Entry::Helper => config.join("autostart/org.flexdrum.Host.desktop"),
        })
    }

    pub fn installed(entry: Entry) -> bool {
        file(entry).is_ok_and(|f| f.is_file())
    }

    pub fn install(entry: Entry, program: &Program, _log: &Path) -> Result<(), String> {
        let path = file(entry)?;
        if entry == Entry::Helper {
            return write(&path, &desktop_entry(program));
        }
        let old = std::fs::read_to_string(&path).ok();
        load(&path, &systemd_unit(program)).inspect_err(|_| {
            let _ = match old {
                Some(old) => load(&path, &old),
                None => remove(entry),
            };
        })
    }

    /// Writes the unit, and starts it now and at login.
    fn load(path: &Path, unit: &str) -> Result<(), String> {
        write(path, unit)?;
        run("systemctl", &["--user", "daemon-reload"])?;
        // By its path: the service manager can have another XDG_CONFIG_HOME than this shell, and
        // then finds the unit only through the link that this makes.
        run("systemctl", &["--user", "enable", &path.to_string_lossy()])?;
        run("systemctl", &["--user", "restart", UNIT]).map(|_| ())
    }

    pub fn service_in(folder: &Path) -> bool {
        let text = file(Entry::Service).map(std::fs::read_to_string);
        let word = systemd_word(&folder.to_string_lossy());
        matches!(text, Ok(Ok(t)) if t.contains(word.trim_matches('"')))
    }

    pub fn start_service() -> Result<(), String> {
        run("systemctl", &["--user", "start", UNIT]).map(|_| ())
    }

    pub fn remove(entry: Entry) -> Result<(), String> {
        let path = file(entry)?;
        if entry == Entry::Service {
            // While the file is there: it says which links to take away.
            if let Err(e) = run("systemctl", &["--user", "disable", "--now", UNIT]) {
                log::debug!("{e}");
            }
        }
        delete(&path)?;
        if entry == Entry::Service {
            let _ = run("systemctl", &["--user", "daemon-reload"]);
        }
        Ok(())
    }
}

#[cfg(windows)]
mod imp {
    use super::*;

    const TASK: &str = "Flexdrum scanner host";
    const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

    pub fn installed(entry: Entry) -> bool {
        match entry {
            Entry::Service => run("schtasks", &["/Query", "/TN", TASK]).is_ok(),
            Entry::Helper => run("reg", &["query", RUN_KEY, "/v", TASK]).is_ok(),
        }
    }

    pub fn install(entry: Entry, program: &Program, _log: &Path) -> Result<(), String> {
        if entry == Entry::Helper {
            // Always in quotes: Windows tries each space as the end of a bare path.
            let words: Vec<String> = program.args.iter().map(|a| windows_word(a)).collect();
            let line = format!("\"{}\" {}", program.path.display(), words.join(" "));
            let line = line.trim_end();
            return run(
                "reg",
                &["add", RUN_KEY, "/v", TASK, "/t", "REG_SZ", "/d", line, "/f"],
            )
            .map(|_| ());
        }
        let var = |name| std::env::var(name).map_err(|_| format!("{name} is not set"));
        let user = format!(r"{}\{}", var("USERDOMAIN")?, var("USERNAME")?);
        // schtasks reads the XML as UTF-16 only.
        let bytes: Vec<u8> = std::iter::once(0xfeff)
            .chain(task(&user, program).encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        let file = std::env::temp_dir().join(format!("flexdrum-task-{}.xml", std::process::id()));
        std::fs::write(&file, bytes).map_err(|e| format!("{}: {e}", file.display()))?;
        let text = file.to_string_lossy().into_owned();
        let made = run("schtasks", &["/Create", "/TN", TASK, "/XML", &text, "/F"]);
        let _ = std::fs::remove_file(&file);
        if let Err(e) = made {
            // The task from before is still there.
            let _ = super::start_service();
            return Err(e);
        }
        if let Some(note) = service_note() {
            let _ = note.parent().map(std::fs::create_dir_all);
            if let Err(e) = std::fs::write(&note, &*program.path.to_string_lossy()) {
                log::warn!("{}: {e}", note.display());
            }
        }
        start_service()
    }

    /// Holds the path of the service's program. schtasks prints it in the code page of the
    /// console, which cannot hold each path.
    fn service_note() -> Option<PathBuf> {
        let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
        Some(base.join("Flexdrum").join("host-service.txt"))
    }

    pub fn service_in(folder: &Path) -> bool {
        let text = service_note().map(std::fs::read_to_string);
        let lower = |s: &str| PathBuf::from(s.to_lowercase());
        matches!(text, Some(Ok(t))
            if installed(Entry::Service)
                && lower(&t).starts_with(lower(&folder.to_string_lossy())))
    }

    pub fn start_service() -> Result<(), String> {
        run("schtasks", &["/Run", "/TN", TASK]).map(|_| ())
    }

    pub fn remove(entry: Entry) -> Result<(), String> {
        if entry == Entry::Service
            && let Some(note) = service_note()
        {
            let _ = std::fs::remove_file(note);
        }
        match entry {
            Entry::Service => run("schtasks", &["/Delete", "/TN", TASK, "/F"]),
            Entry::Helper => run("reg", &["delete", RUN_KEY, "/v", TASK, "/f"]),
        }
        .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program() -> Program {
        Program {
            path: "/opt/My Tools/flexctl".into(),
            args: vec!["serve".into(), "--name".into(), "A & \"B\" 50% $x".into()],
        }
    }

    #[test]
    fn the_launch_agent_restarts_a_service_only() {
        let log = Path::new("/l/host.log");
        let service = launch_agent(Entry::Service, "a.b", &program(), log);
        assert!(service.contains("<string>/opt/My Tools/flexctl</string>"));
        assert!(service.contains("<string>A &amp; &quot;B&quot; 50% $x</string>"));
        assert!(service.contains("<key>KeepAlive</key>") && service.contains("/l/host.log"));
        let helper = launch_agent(Entry::Helper, "a.b", &program(), log);
        assert!(!helper.contains("KeepAlive"));
        assert!(helper.contains("org.flexdrum.app"));
    }

    #[test]
    fn systemd_reads_the_words_back() {
        let unit = systemd_unit(&program());
        assert!(
            unit.contains(
                r#"ExecStart="/opt/My Tools/flexctl" "serve" "--name" "A & \"B\" 50%% $$x""#
            ),
            "{unit}"
        );
        assert!(unit.contains("WantedBy=default.target"));
    }

    #[test]
    fn the_desktop_entry_escapes_twice() {
        let entry = desktop_entry(&program());
        assert!(
            entry.contains(
                r#"Exec="/opt/My Tools/flexctl" "serve" "--name" "A & \\"B\\" 50%% \\$x""#
            ),
            "{entry}"
        );
        assert!(entry.contains("TryExec=/opt/My Tools/flexctl\n"));
    }

    #[test]
    fn windows_words_follow_the_rules_of_the_c_library() {
        assert_eq!(windows_word("--lan"), "--lan");
        assert_eq!(windows_word(""), r#""""#);
        assert_eq!(windows_word(r"C:\My Dir\"), r#""C:\My Dir\\""#);
        assert_eq!(windows_word(r#"a "b""#), r#""a \"b\"""#);
        assert_eq!(windows_word(r#"a\"b"#), r#""a\\\"b""#);
    }

    #[test]
    fn the_task_never_times_out() {
        let t = task(r"PC\Ana", &program());
        assert!(t.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(t.contains(r"<UserId>PC\Ana</UserId>"));
        assert!(t.contains("<Command>/opt/My Tools/flexctl</Command>"));
        assert!(
            t.contains(r#"serve --name &quot;A &amp; \&quot;B\&quot; 50% $x&quot;"#),
            "{t}"
        );
    }

    #[test]
    fn a_line_break_is_refused() {
        let bad = Program {
            args: vec!["a\nExecStartPre=b".into()],
            ..program()
        };
        assert!(install(Entry::Service, &bad, Path::new("/l")).is_err());
    }
}
