//! Whether `flexctl` works in a terminal (Settings > Application), and how to install it. The
//! macOS application carries a copy that no terminal finds until a link points to it, and nothing
//! else in the app says so.

use std::path::{Path, PathBuf};

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::Workspace;
use super::scanner_access::command_box;
use super::testid::tid;
use crate::icons::IconName;
use crate::platform;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, Status, button, status_line};

/// Brings any copy of `flexctl` to the newest version.
const UPDATE: &str = "flexctl self-update";

/// A `flexctl` that a terminal finds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: PathBuf,
    /// What it says its version is; None when it did not run.
    pub version: Option<String>,
}

#[derive(Default)]
pub(super) struct CliTool {
    /// The last look: None before the first one ends.
    found: Option<Option<Found>>,
    looking: bool,
    /// Copy Command was clicked: its label says so.
    copied: bool,
    /// Test hook: `found` is what the test set.
    pinned: bool,
}

/// The first of `dirs` with a file named `name`.
fn first_in(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    dirs.iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// The version in what `flexctl --version` prints ("flexctl 0.2.0").
fn version_in(output: &str) -> Option<String> {
    let version = output.trim().strip_prefix("flexctl ")?;
    Some(version.split_whitespace().next()?.to_string())
}

/// Looks where a terminal looks. Blocking.
fn look() -> Option<Found> {
    let name = format!("flexctl{}", std::env::consts::EXE_SUFFIX);
    let path = first_in(&platform::terminal_dirs(), &name)?;
    let version = platform::output_of(&path, "--version").and_then(|o| version_in(&o));
    Some(Found { path, version })
}

/// What the row says about `found`, and the command that helps.
fn advice(found: Option<&Found>, app: &str) -> (Status, String, Option<String>) {
    match found {
        None => (
            Status::Off,
            t!("cli-missing"),
            Some(platform::flexctl_command()),
        ),
        Some(Found {
            version: Some(version),
            ..
        }) if version == app => (
            Status::Ok,
            t!("cli-installed", version = version.as_str()),
            None,
        ),
        Some(Found {
            version: Some(version),
            ..
        }) => (
            Status::Warn,
            t!(
                "cli-other-version",
                version = version.as_str(),
                app = app.to_string()
            ),
            Some(UPDATE.into()),
        ),
        Some(Found { version: None, .. }) => (
            Status::Error,
            t!("cli-broken"),
            Some(platform::flexctl_command()),
        ),
    }
}

impl Workspace {
    /// Looks for `flexctl` in the background, when Settings > Application opens and when the person
    /// comes back to it, possibly from the terminal.
    pub(super) fn check_cli_tool(&mut self, cx: &mut Context<Self>) {
        if self.cli.pinned || self.cli.looking {
            return;
        }
        self.cli.looking = true;
        let look = cx.background_executor().spawn(async { look() });
        cx.spawn(async move |this, cx| {
            let found = look.await;
            let _ = this.update(cx, |w, cx| {
                w.cli.looking = false;
                w.set_cli_tool(found, cx);
            });
        })
        .detach();
    }

    fn set_cli_tool(&mut self, found: Option<Found>, cx: &mut Context<Self>) {
        if self.cli.found.as_ref() == Some(&found) {
            return;
        }
        self.cli.found = Some(found);
        self.cli.copied = false;
        cx.notify();
    }

    /// Test hook: as if a terminal found `found`.
    pub fn pin_cli_tool(&mut self, found: Option<Found>, cx: &mut Context<Self>) {
        self.cli.pinned = true;
        self.set_cli_tool(found, cx);
    }

    /// The Settings group for `flexctl`.
    pub(super) fn cli_tool_rows(&self, cx: &mut Context<Self>) -> Div {
        div()
            .v_flex()
            .child(Self::pref_group(&t!("prefs-group-cli"), cx))
            .child(Self::pref_row_info(
                &t!("prefs-cli"),
                Some(t!("prefs-cli", "info")),
                self.cli_tool_control(cx),
                None,
                cx,
            ))
    }

    fn cli_tool_control(&self, cx: &mut Context<Self>) -> Div {
        let body = div().w_full().v_flex().gap_2();
        let Some(found) = &self.cli.found else {
            return body.child(status_line(Status::Busy, t!("cli-looking"), cx));
        };
        let (status, text, command) = advice(found.as_ref(), env!("CARGO_PKG_VERSION"));
        let line = tid(
            match status {
                Status::Ok => "pref-cli-ok",
                Status::Off => "pref-cli-missing",
                _ => "pref-cli-problem",
            },
            status_line(status, text, cx),
        );
        body.child(line)
            .children(found.as_ref().map(|f| {
                div()
                    .pl_6()
                    .text_role(TextRole::Caption, cx)
                    .text_color(palette(cx).muted)
                    .child(shown(&f.path))
            }))
            .children(command.map(|command| {
                let copied = self.cli.copied;
                div()
                    .v_flex()
                    .items_start()
                    .gap_2()
                    .child(command_box("pref-cli-command", command.clone(), cx))
                    .child(tid(
                        "pref-cli-copy",
                        button(
                            "pref-cli-copy",
                            ButtonKind::Secondary,
                            ButtonSize::Small,
                            cx,
                        )
                        .icon(icon(match copied {
                            true => IconName::Check,
                            false => IconName::Copy,
                        }))
                        .label(match copied {
                            true => t!("host-compat-copied"),
                            false => t!("host-compat-copy"),
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
                            this.cli.copied = true;
                            cx.notify();
                        })),
                    ))
            }))
    }
}

fn shown(path: &Path) -> String {
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::{Found, Status, UPDATE, advice, first_in, platform, version_in};

    #[test]
    fn the_version_is_the_word_after_the_name() {
        assert_eq!(version_in("flexctl 0.2.0\n").as_deref(), Some("0.2.0"));
        assert_eq!(version_in("flexctl 0.2.0 (abc)").as_deref(), Some("0.2.0"));
        assert_eq!(version_in("zsh: killed"), None);
    }

    #[test]
    fn the_first_folder_wins_as_in_a_terminal() {
        let tmp = std::env::temp_dir().join(format!("flexdrum-cli-{}", std::process::id()));
        let [a, b, c] = ["a", "b", "c"].map(|d| tmp.join(d));
        for d in [&a, &b, &c] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(b.join("flexctl"), "").unwrap();
        std::fs::write(c.join("flexctl"), "").unwrap();
        // A folder with that name is not the program.
        std::fs::create_dir(a.join("flexctl")).unwrap();
        let dirs = [a, b.clone(), c];
        assert_eq!(first_in(&dirs, "flexctl"), Some(b.join("flexctl")));
        assert_eq!(first_in(&dirs[..1], "flexctl"), None);
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn another_version_gets_the_update_command() {
        let found = |version: Option<&str>| Found {
            path: "/usr/local/bin/flexctl".into(),
            version: version.map(Into::into),
        };
        let of = |f: Option<Found>| {
            let (status, _, command) = advice(f.as_ref(), "0.2.0");
            (status, command)
        };
        assert_eq!(of(found(Some("0.2.0")).into()), (Status::Ok, None));
        let update = Some(UPDATE.to_string());
        assert_eq!(of(found(Some("0.1.2")).into()), (Status::Warn, update));
        let install = Some(platform::flexctl_command());
        assert_eq!(of(found(None).into()), (Status::Error, install.clone()));
        assert_eq!(of(None), (Status::Off, install));
    }
}
