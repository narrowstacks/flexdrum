//! Message details (issue 755): the whole text of the status line or of a failed scan, which
//! the status bar and the queue rows cut short, with the facts support asks for, in a card with
//! Copy Details, Show Log and Retry.

use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::panels::GAP;
use super::testid::tid;
use super::{JobState, Workspace};
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::status::Status;
use crate::widgets::{
    ButtonKind, ButtonSize, Unavailable, button, float, popover_surface, tool_button,
};

/// Width of the card.
const CARD_W: Pixels = px(440.);
/// Height of the status bar (see `regions`; the filmstrip card's is `regions::strip_height`).
const STATUS_H: Pixels = px(24.);
/// Average width of one caption character, for the status bar's guess at whether its text fits.
const CAPTION_CHAR_W: f32 = 6.0;
/// What the status bar keeps for the scanner, the queue chip and its gaps, beside the text.
const STATUS_RESERVED: f32 = 380.;
/// What the progress readout takes while it shows.
const PROGRESS_RESERVED: f32 = 320.;

/// What the card shows: a snapshot made when it opens.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Details {
    pub title: String,
    /// The mark next to the title: the message's own, or an error for a failed job.
    pub mark: Status,
    /// The whole message, never cut short.
    pub message: String,
    /// One line each: the scanner, the holder, the plan, the time.
    pub facts: Vec<String>,
    /// The failed job this is about, for Retry.
    pub job: Option<u64>,
    /// Copy Details was pressed: its label says so.
    pub copied: bool,
}

/// What Copy Details puts on the clipboard: the card's text, then `about` (the app, its commit
/// and the system), for a message to support.
pub(super) fn copy_text(d: &Details, about: &str) -> String {
    let mut out = format!("{}\n\n{}\n", d.title, d.message);
    if !d.facts.is_empty() {
        out.push('\n');
        for f in &d.facts {
            out += f;
            out.push('\n');
        }
    }
    out += &format!("\n{about}\n");
    out
}

/// Whether the status bar shows its Details link: when the text probably does not fit in a bar
/// `width` px wide. A guess from the length, which errs toward showing the link.
pub(super) fn status_cut(status: &str, width: f32, progress: bool) -> bool {
    let reserved = STATUS_RESERVED + if progress { PROGRESS_RESERVED } else { 0. };
    status.chars().count() as f32 * CAPTION_CHAR_W > width - reserved
}

/// "Flexdrum 0.1.2 (abc1234) · macOS 15.2 · aarch64".
fn about() -> String {
    format!(
        "Flexdrum {} ({}) \u{b7} {} \u{b7} {}",
        env!("CARGO_PKG_VERSION"),
        crate::diagnostics::COMMIT,
        crate::platform::os_version(),
        std::env::consts::ARCH
    )
}

impl Workspace {
    /// The scanner fact line: its name and serial number, or that none is connected.
    fn scanner_fact(&self) -> String {
        match &self.connected {
            Some((name, serial)) => t!("details-scanner", scanner = format!("{name} {serial}")),
            None => t!("details-scanner", scanner = t!("status-not-connected")),
        }
    }

    /// The card for the status line.
    pub(super) fn status_details(&self) -> Details {
        Details {
            title: t!("details-status-title"),
            mark: self.status_mark().unwrap_or(Status::Off),
            message: self.status_line(),
            facts: vec![
                self.scanner_fact(),
                t!("details-holder", holder = self.frame.name),
            ],
            job: None,
            copied: false,
        }
    }

    /// The card for failed job `id`, or None when the queue has no such failed job.
    pub(super) fn job_details(&self, id: u64) -> Option<Details> {
        let q = self.queue.iter().find(|q| q.id == id)?;
        let JobState::Failed(e) = &q.state else {
            return None;
        };
        let mut message = super::job_failure::full_sentence(&e.to_string());
        if let Some(part) = self.partials.get(id) {
            message = format!(
                "{message} {}",
                super::job_failure::full_sentence(&part.line())
            );
        }
        let mut facts = vec![
            self.scanner_fact(),
            t!("details-holder", holder = q.frame.as_str()),
            t!("details-plan", plan = self.done_line(q)),
        ];
        if let Some(end) = q.ended {
            let time = crate::joblog::short_time(&crate::joblog::stamp(end), crate::clock::now());
            facts.push(t!("details-time", time = time));
        }
        Some(Details {
            title: t!("details-job-title", scan = self.job_label(id)),
            mark: Status::Error,
            message,
            facts,
            job: Some(id),
            copied: false,
        })
    }

    pub(super) fn open_status_details(&mut self, cx: &mut Context<Self>) {
        self.details = Some(self.status_details());
        cx.notify();
    }

    pub(super) fn open_job_details(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(d) = self.job_details(id) {
            self.details = Some(d);
            cx.notify();
        }
    }

    /// Closes the card; false when none was open (Esc then cancels something else).
    pub(super) fn close_details(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.details.take().is_some();
        if open {
            cx.notify();
        }
        open
    }

    fn copy_details(&mut self, cx: &mut Context<Self>) {
        let redact = self.redaction();
        let Some(d) = self.details.as_mut() else {
            return;
        };
        let mut text = copy_text(d, &about());
        if let Some(r) = redact {
            text = r.apply(&text);
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        d.copied = true;
        cx.notify();
    }

    fn details_show_log(&mut self, cx: &mut Context<Self>) {
        self.drawer_open = true;
        self.drawer_auto = false;
        self.tasks.show = false;
        self.show_log(true, cx);
    }

    fn details_retry(&mut self, id: u64, cx: &mut Context<Self>) {
        self.details = None;
        self.retry_jobs(&[id], cx);
        cx.notify();
    }

    /// The part of the state dump about the card.
    pub(super) fn details_state(&self) -> String {
        match &self.details {
            Some(d) => format!(
                "details: {} | {} | {}{}\n",
                d.title,
                d.message,
                d.facts.join(" | "),
                if d.copied { " (copied)" } else { "" }
            ),
            None => "details: none\n".into(),
        }
    }

    /// The open card, over the bottom left of the window, above the status bar and the
    /// filmstrip: clear of the queue popover, which opens at the bottom right.
    pub(super) fn details_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.details.as_ref()?;
        let p = palette(cx);
        let retry = d.job.filter(|id| self.failed_jobs().contains(id));
        let bottom = STATUS_H
            + GAP * 2.
            + if self.settings.show_filmstrip && !self.in_library() {
                super::regions::strip_height(self.strip_is_empty()) + GAP
            } else {
                px(0.)
            };
        let header = div()
            .h_flex()
            .gap_2()
            .child(icon(d.mark.icon()).small().text_color(d.mark.color(&p)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_role(TextRole::Label, cx)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(d.title.clone()),
            )
            .child(tid(
                "details-close",
                tool_button("details-close", IconName::X, t!("details-close"))
                    .xsmall()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_details(cx);
                    })),
            ));
        let facts = div()
            .v_flex()
            .gap_0p5()
            .text_role(TextRole::Caption, cx)
            .text_color(p.muted)
            .numeric()
            .children(d.facts.iter().map(|f| div().child(f.clone())));
        let actions = div()
            .h_flex()
            .gap_2()
            .pt_1()
            .child(tid(
                "details-copy",
                button("details-copy", ButtonKind::Secondary, ButtonSize::Small, cx)
                    .label(if d.copied {
                        t!("details-copied")
                    } else {
                        t!("details-copy")
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.copy_details(cx))),
            ))
            .child(tid(
                "details-log",
                button("details-log", ButtonKind::Secondary, ButtonSize::Small, cx)
                    .label(t!("details-show-log"))
                    .on_click(cx.listener(|this, _, _, cx| this.details_show_log(cx))),
            ))
            .when_some(retry, |row, id| {
                row.child(div().flex_1()).child(tid(
                    "details-retry",
                    button("details-retry", ButtonKind::Primary, ButtonSize::Small, cx)
                        .label(t!("drawer-retry"))
                        .unavailable(!self.can_retry())
                        .on_click(cx.listener(move |this, _, _, cx| this.details_retry(id, cx))),
                ))
            });
        let card = tid(
            "details",
            popover_surface(cx)
                .v_flex()
                .w(CARD_W)
                .p_3()
                .gap_2()
                .occlude()
                .child(header)
                .child(
                    div()
                        .text_role(TextRole::Body, cx)
                        .text_color(p.fg)
                        .child(d.message.clone()),
                )
                .child(facts)
                .child(actions),
        );
        Some(float(
            div().absolute().bottom(bottom).left(GAP * 2.).child(card),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{Details, Status, copy_text, status_cut};

    fn details() -> Details {
        Details {
            title: "Crop 1: scan failed".into(),
            mark: Status::Error,
            message: "Carefully remove the holder. Switch error (scanner error 0931).".into(),
            facts: vec![
                "Scanner: Imacon Flextight 848 123".into(),
                "Holder: 60x60".into(),
            ],
            job: Some(1),
            copied: false,
        }
    }

    #[test]
    fn copy_has_the_whole_message_the_facts_and_the_app() {
        let text = copy_text(
            &details(),
            "Flexdrum 0.1.2 (abc) \u{b7} Linux \u{b7} x86_64",
        );
        assert_eq!(
            text,
            "Crop 1: scan failed\n\nCarefully remove the holder. Switch error (scanner error \
             0931).\n\nScanner: Imacon Flextight 848 123\nHolder: 60x60\n\nFlexdrum 0.1.2 \
             (abc) \u{b7} Linux \u{b7} x86_64\n"
        );
    }

    #[test]
    fn copy_without_facts_has_no_empty_block() {
        let d = Details {
            facts: Vec::new(),
            ..details()
        };
        assert_eq!(
            copy_text(&d, "app"),
            "Crop 1: scan failed\n\nCarefully remove the holder. Switch error (scanner error \
             0931).\n\napp\n"
        );
    }

    #[test]
    fn details_link_shows_when_the_text_is_too_long_for_the_bar() {
        assert!(!status_cut("Ready", 1440., false));
        let long = "x".repeat(200);
        assert!(status_cut(&long, 1440., false));
        // The progress readout takes room too.
        let mid = "x".repeat(150);
        assert!(!status_cut(&mid, 1440., false));
        assert!(status_cut(&mid, 1440., true));
    }
}
