//! About > Credits: the work of other people that Flexdrum uses, and the file with all notices
//! (`THIRD-PARTY-LICENSES.txt`, which `tools/gen-licenses.py` writes).

use flexdrum_imaging::{auto_rotate, dust_ai};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::*;

use super::config_dir;
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, button};
use crate::workspace::Workspace;
use crate::workspace::testid::tid;

/// The notices of everything that Flexdrum ships or offers as a download.
const NOTICES: &str = include_str!("../../../../../THIRD-PARTY-LICENSES.txt");
const NOTICES_FILE: &str = "THIRD-PARTY-LICENSES.txt";

const MIT: &str = "MIT License";
const APACHE: &str = "Apache License 2.0";
const BSD: &str = "BSD License";
const OFL: &str = "SIL Open Font License 1.1";

/// One line of the list. Names of projects, people and licenses are the same in every language.
struct Credit {
    name: &'static str,
    /// What it does in Flexdrum.
    what: String,
    /// Who made it. Empty when the name says it.
    by: &'static str,
    license: &'static str,
    url: &'static str,
    /// A line of [`NOTICES`] that shows its notice is there.
    #[cfg_attr(not(test), allow(dead_code))] // only the test reads it
    notice: &'static str,
}

fn credits() -> Vec<Credit> {
    let credit = |name, what, by, license, url, notice| Credit {
        name,
        what,
        by,
        license,
        url,
        notice,
    };
    vec![
        credit(
            "film-dust",
            t!("about-credit-dust"),
            "Wojciech Gradkowski",
            MIT,
            dust_ai::PROJECT_URL,
            "FILM-DUST",
        ),
        credit(
            "Deep Image Orientation",
            t!("about-credit-rotate"),
            "Duarte Barbosa",
            MIT,
            auto_rotate::PROJECT_URL,
            "DEEP IMAGE ORIENTATION",
        ),
        credit(
            "Sparkle",
            t!("about-credit-updates-mac"),
            "Sparkle Project",
            MIT,
            "https://sparkle-project.org",
            "SPARKLE",
        ),
        credit(
            "WinSparkle",
            t!("about-credit-updates-windows"),
            "Vaclav Slavik",
            MIT,
            "https://winsparkle.org",
            "WINSPARKLE",
        ),
        credit(
            "GPUI",
            t!("about-credit-window"),
            "Zed Industries",
            APACHE,
            "https://www.gpui.rs",
            "  gpui: Apache-2.0",
        ),
        credit(
            "GPUI Kit",
            t!("about-credit-controls"),
            "Longbridge",
            APACHE,
            "https://github.com/longbridge/gpui-kit",
            "  gpui-kit: Apache-2.0",
        ),
        credit(
            "Lucide",
            t!("about-credit-icons"),
            "Lucide Icons and Contributors",
            "ISC License",
            "https://lucide.dev",
            "LUCIDE",
        ),
        credit(
            "Catppuccin, Dracula, Gruvbox, Nord, Rosé Pine, Solarized, Tokyo Night",
            t!("about-credit-themes"),
            "",
            MIT,
            "https://github.com/narrowstacks/flexdrum/blob/main/crates/flexdrum/assets/themes/LICENSES.md",
            "COLOR THEMES",
        ),
        credit(
            "Inter",
            t!("about-credit-contact-font"),
            "The Inter Project Authors",
            OFL,
            "https://rsms.me/inter/",
            "INTER",
        ),
        credit(
            "IBM Plex Sans",
            t!("about-credit-linux-font"),
            "IBM",
            OFL,
            "https://github.com/IBM/plex",
            "IBM PLEX SANS",
        ),
        credit(
            "Little CMS",
            t!("about-credit-color"),
            "Marti Maria Saguer",
            MIT,
            "https://www.littlecms.com",
            "  lcms2-sys: MIT",
        ),
        credit(
            "libjxl",
            t!("about-credit-jxl"),
            "The JPEG XL Project Authors",
            BSD,
            "https://github.com/libjxl/libjxl",
            "  jxl-sys: MIT OR Apache-2.0",
        ),
        credit(
            "libwebp",
            t!("about-credit-webp"),
            "Google",
            BSD,
            "https://developers.google.com/speed/webp",
            "  libwebp-sys: MIT",
        ),
        credit(
            "rav1e",
            t!("about-credit-avif"),
            "The rav1e contributors",
            BSD,
            "https://github.com/xiph/rav1e",
            "  rav1e: BSD-2-Clause",
        ),
    ]
}

impl Workspace {
    /// The list in About, and the button for the file with all notices.
    pub(super) fn credits_section(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        div()
            .v_flex()
            .w_full()
            .gap_2()
            .child(Self::pref_group(&t!("about-credits"), cx))
            .children(credits().into_iter().enumerate().map(|(n, c)| {
                let Credit { name, url, .. } = c;
                div()
                    .v_flex()
                    .child(
                        div()
                            .id(("about-credit", n))
                            .text_role(TextRole::Body, cx)
                            .text_color(p.fg)
                            .cursor_pointer()
                            .hover(|d| d.underline())
                            .on_click(move |_, _, cx| cx.open_url(url))
                            .child(name),
                    )
                    .child(
                        div()
                            .text_role(TextRole::Caption, cx)
                            .text_color(p.muted)
                            .child(
                                [c.what.as_str(), c.by, c.license]
                                    .into_iter()
                                    .filter(|s| !s.is_empty())
                                    .collect::<Vec<_>>()
                                    .join(" \u{b7} "),
                            ),
                    )
            }))
            // The licenses of these two ask for a line in the program or its documentation:
            // jpeg-encoder's IJG license and the FreeType License.
            .children([t!("about-ijg"), t!("about-freetype")].map(|line| {
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(line)
            }))
            .child(
                div().h_flex().child(tid(
                    "about-licenses",
                    button(
                        "about-licenses",
                        ButtonKind::Secondary,
                        ButtonSize::Small,
                        cx,
                    )
                    .icon(icon(IconName::ExternalLink).small())
                    .label(t!("about-licenses"))
                    .tooltip(t!("about-licenses", "tooltip"))
                    .on_click(cx.listener(|this, _, _, cx| this.open_notices(cx))),
                )),
            )
    }

    /// Writes the notices to the app's cache folder and opens them in the text editor.
    fn open_notices(&mut self, cx: &mut Context<Self>) {
        let dir = config_dir().cache().to_path_buf();
        let file = dir.join(NOTICES_FILE);
        match std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&file, NOTICES)) {
            Ok(()) => cx.open_with_system(&file),
            Err(e) => {
                self.tell_failed(t!("about-licenses-failed", error = e.to_string()));
                cx.notify();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI has a `test` macro of its own.
    use super::{NOTICES, NOTICES_FILE, credits};

    #[test]
    fn every_credit_has_its_notice() {
        for c in credits() {
            assert!(
                NOTICES.lines().any(|l| l == c.notice),
                "{}: no line {:?} in {NOTICES_FILE}",
                c.name,
                c.notice
            );
        }
    }
}
