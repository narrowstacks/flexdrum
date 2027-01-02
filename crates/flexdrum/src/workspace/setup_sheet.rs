//! The welcome guide sheet: the beta notice, then one question at a time, with what is running under the question and
//! a Status panel beside it. It opens at launch until the user agrees, and from Help and
//! Settings. Which question shows is `onboarding.rs`; the work behind each answer reuses the
//! firmware import, network pairing, output folder, 3F default and appearance code.

use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::appearance_preview::{AppearancePreview, ScanLook};
use super::downloads::Extra;
use super::help_panel::help_area;
use super::network::{HostAction, found_label, found_model, host_action};
use super::onboarding::{Link, Question, Segment, SetupFlow};
use super::prefs::live_effect_name;
use super::scanner_models::{model_list, unproven};
use super::testid::tid;
use super::{Sheet, Workspace};
use crate::icons::IconName;
use crate::platform;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, UserThemes, icon, palette};
use crate::widgets::{
    BusySpinner, ButtonKind, ButtonSize, Status, Unavailable, button, checkbox, status_line, switch,
};
use flexdrum_session::remote::discovery::FoundHost;

/// Where people report problems.
const ISSUES_PAGE: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues");

/// The guide's state while the sheet is open.
#[derive(Default)]
pub(super) struct SetupUi {
    flow: SetupFlow,
    /// The notice's two boxes: beta and unofficial, and own risk.
    agreed: [bool; 2],
    /// Only the notice shows, for someone who saw the guide in an earlier version.
    notice_alone: bool,
    /// The user accepted the output folder.
    folder_set: bool,
    /// The user selected Not Now on the Files question.
    files_declined: bool,
    /// The user selected Not Now on the optional downloads question.
    extras_declined: bool,
    /// The user went on from the Appearance question.
    look_set: bool,
    /// The user went on from the log question.
    log_set: bool,
    /// The busy note's spinner, a view of its own so its frames draw only it.
    spinner: Option<Entity<BusySpinner>>,
    /// The Appearance question's preview, a view of its own for the same reason.
    preview: Option<Entity<AppearancePreview>>,
}

impl SetupUi {
    /// Shows the notice without the questions after it.
    pub(super) fn show_notice_alone(&mut self) {
        self.notice_alone = true;
    }

    pub(super) fn notice_alone(&self) -> bool {
        self.notice_alone
    }
}

/// One row of the Status panel.
struct Fact {
    label: String,
    note: String,
    ok: bool,
    /// Not needed on the path the user took (no scanner): a neutral dash, not an open step.
    skip: bool,
}

impl Workspace {
    /// Opens the welcome guide at its notice, with the boxes checked if the user agreed before.
    pub(super) fn open_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.setup = SetupUi {
            agreed: [self.settings.beta_notice_agreed; 2],
            ..Default::default()
        };
        self.check_scan_default(cx);
        self.open_sheet(Sheet::Setup, window, cx);
    }

    /// The guide is open at the beta notice.
    pub(super) fn setup_at_notice(&self) -> bool {
        self.sheet == Some(Sheet::Setup) && self.setup.flow.question() == Question::Notice
    }

    /// The guide is open at the question that shares the scanner.
    pub(super) fn setup_at_sharing(&self) -> bool {
        self.sheet == Some(Sheet::Setup) && self.setup.flow.question() == Question::Sharing
    }

    /// The beta notice shows and waits for the user's agreement.
    pub(super) fn setup_needs_answer(&self) -> bool {
        self.setup_at_notice() && !self.settings.beta_notice_agreed
    }

    /// The debug state line: the question and its step number on this path.
    pub(super) fn setup_state(&self) -> String {
        let f = &self.setup.flow;
        let log = &self.settings.dev.log;
        format!(
            "setup: q={:?} step={:?} of {} agreed={:?}\nlog: level={:?} transport={} scsi={}\n",
            f.question(),
            f.number(),
            f.steps(),
            self.setup.agreed,
            log.level,
            log.transport,
            log.scsi_trace
        )
    }

    fn setup_flow(&mut self, f: impl FnOnce(&mut SetupFlow), cx: &mut Context<Self>) {
        f(&mut self.setup.flow);
        cx.notify();
    }

    /// The answer to the Connection question.
    fn setup_choose(&mut self, link: Link, window: &mut Window, cx: &mut Context<Self>) {
        self.setup.flow.choose(link);
        match link {
            Link::Network => self.ensure_network_inputs(window, cx),
            Link::Local | Link::Share | Link::NoScanner => {}
        }
        cx.notify();
    }

    /// The next question, by Continue or Skip.
    fn setup_next(&mut self, cx: &mut Context<Self>) {
        self.setup.flow.next();
        cx.notify();
    }

    /// An import ended: on the Firmware question for a network scanner, send the new set to a host
    /// that has none.
    pub(super) fn setup_firmware_imported(&mut self, cx: &mut Context<Self>) {
        if self.sheet == Some(Sheet::Setup)
            && self.setup.flow.question() == Question::Firmware
            && self.setup.flow.link() == Some(Link::Network)
            && self.can_send_firmware()
        {
            self.send_firmware_to_host(cx);
        }
    }

    /// A pairing ended and the host connects: on the Pairing question, go on to its firmware.
    pub(super) fn setup_paired(&mut self, connected: bool, cx: &mut Context<Self>) {
        if connected
            && self.sheet == Some(Sheet::Setup)
            && self.setup.flow.question() == Question::Pairing
        {
            self.setup.flow.next();
            cx.notify();
        }
    }

    /// A found host on the Pairing question: connect it when it is paired, else pair with it.
    fn setup_use_host(&mut self, host: FoundHost, window: &mut Window, cx: &mut Context<Self>) {
        match host_action(&host, &self.settings.network) {
            HostAction::Connect => {
                self.connect_found(&host, cx);
                self.setup.flow.next();
                cx.notify();
            }
            HostAction::Pair => self.select_pair_host(host, window, cx),
            HostAction::Update => {}
        }
    }

    /// What runs now, shown under the question with a spinner.
    fn setup_busy(&self) -> Option<String> {
        if let Some(step) = &self.fw.importing {
            return Some(t!("setup-busy-firmware", step = step.clone()));
        }
        if self.fw.sending {
            return Some(t!("setup-busy-sending"));
        }
        match self.setup.flow.question() {
            Question::Pairing if self.network_pairing() => Some(t!("setup-busy-pairing")),
            Question::Files if self.scan_default.busy() => Some(t!("setup-busy-files")),
            _ => None,
        }
    }

    fn setup_facts(&self, cx: &App) -> [Fact; 8] {
        let link = self.setup.flow.link();
        let none = link == Some(Link::NoScanner);
        let chosen = self.settings.named_scanners();
        let models = Fact {
            label: t!("setup-fact-models"),
            note: if !chosen.is_empty() {
                model_list(&chosen)
            } else if link == Some(Link::Network) {
                t!("setup-fact-models-host")
            } else {
                t!("setup-fact-not-set")
            },
            ok: !chosen.is_empty(),
            skip: chosen.is_empty() && none,
        };
        let firmware = match (self.fw.status(&self.settings.scanner_models()), link) {
            (Some(status), _) => Fact {
                label: t!("setup-fact-firmware"),
                note: t!("setup-fact-firmware-ok", status = status),
                ok: true,
                skip: false,
            },
            (None, Some(Link::NoScanner)) => Fact {
                label: t!("setup-fact-firmware"),
                note: t!("setup-fact-firmware-not-needed"),
                ok: false,
                skip: true,
            },
            (None, _) => Fact {
                label: t!("setup-fact-firmware"),
                note: t!("setup-fact-not-set"),
                ok: false,
                skip: false,
            },
        };
        let scanner = Fact {
            label: t!("setup-fact-scanner"),
            note: match (&self.connected, link) {
                (Some((name, _)), _) if self.simulated => {
                    t!("setup-fact-scanner-simulator", name = name.as_str())
                }
                (Some((name, _)), _) => name.clone(),
                (None, Some(Link::NoScanner)) => t!("setup-fact-scanner-none"),
                (None, _) => t!("setup-fact-scanner-not-connected"),
            },
            ok: self.connected.is_some(),
            skip: self.connected.is_none() && link == Some(Link::NoScanner),
        };
        let folder = self.output_dir();
        let output = Fact {
            label: t!("setup-fact-output"),
            note: folder
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| folder.display().to_string()),
            ok: self.setup.folder_set || self.settings.output_dir.is_some(),
            skip: false,
        };
        let opens = self.scan_default.opens_here() == Some(true);
        let files = Fact {
            label: t!("setup-fact-files"),
            note: if opens {
                t!("setup-fact-files-ok")
            } else if self.setup.files_declined {
                t!("setup-fact-files-not-now")
            } else {
                t!("setup-fact-not-set")
            },
            ok: opens,
            // "Not now" is an answer, not an open step.
            skip: !opens && self.setup.files_declined,
        };
        let have = self.extras_wanted();
        let extras = Fact {
            label: t!("prefs-group-downloads"),
            note: match self.extras_note() {
                Some(note) => note,
                None if self.setup.extras_declined => t!("setup-fact-files-not-now"),
                None => t!("setup-fact-not-set"),
            },
            ok: have,
            // Optional: "Not now" is an answer.
            skip: !have && self.setup.extras_declined,
        };
        let look = Fact {
            label: t!("setup-fact-look"),
            note: t!(
                "setup-fact-look-ok",
                theme = self.theme_name(cx),
                style = self.settings.style.name()
            ),
            ok: self.setup.look_set,
            skip: false,
        };
        let recorded = self.settings.dev.log.records_scanner();
        let log = Fact {
            label: t!("prefs-dev-group-log"),
            note: if recorded {
                t!("setup-fact-log-scanner")
            } else {
                t!("setup-fact-log-short")
            },
            ok: recorded || self.setup.log_set,
            skip: none && !recorded,
        };
        [models, firmware, scanner, output, files, extras, look, log]
    }

    /// The welcome guide sheet's body.
    pub(super) fn setup_sheet(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let flow = self.setup.flow.clone();
        let q = flow.question();
        let kicker = match flow.number() {
            Some(n) => t!(
                "setup-kicker",
                step = n,
                steps = flow.steps(),
                name = q.id()
            ),
            None if q == Question::Notice => t!("setup-kicker-notice"),
            None => t!("setup-kicker-done"),
        };
        let bars = div()
            .h_flex()
            .gap_1()
            .children(flow.segments().into_iter().map(|s| {
                div().flex_1().h(px(3.)).rounded_full().bg(match s {
                    Segment::Done => p.accent,
                    Segment::Current => p.muted,
                    Segment::ToDo => p.border,
                })
            }));
        let busy = self.setup_busy().map(|text| {
            let spin = if cx.reduce_motion() {
                icon(IconName::LoaderCircle).small().into_any_element()
            } else {
                let accent = p.accent;
                let s = self
                    .setup
                    .spinner
                    .get_or_insert_with(|| cx.new(|_| BusySpinner::new(accent)))
                    .clone();
                s.update(cx, |s, cx| s.set_color(accent, cx));
                s.cached(BusySpinner::layout()).into_any_element()
            };
            tid(
                "setup-busy",
                div()
                    .h_flex()
                    .gap_2()
                    .items_center()
                    .px_3()
                    .py_2()
                    .rounded(px(8.))
                    .bg(p.accent_soft)
                    .child(spin)
                    .child(div().text_role(TextRole::Body, cx).child(text)),
            )
        });
        let page = match q {
            Question::Notice => self.setup_notice(cx),
            Question::Connection => self.setup_connection(cx),
            Question::Scanners => self.setup_scanners(cx),
            Question::Firmware => self.setup_firmware(cx),
            Question::Pairing => self.setup_pairing(cx),
            Question::Sharing => self.setup_sharing(cx),
            Question::Output => self.setup_output(cx),
            Question::Files => self.setup_files(cx),
            Question::Extras => self.setup_extras(cx),
            Question::Appearance => self.setup_appearance(cx),
            Question::Logging => self.setup_logging(cx),
            Question::Done => self.setup_done(cx),
        };
        // Continue shows once the question has its answer; Output has Use This Folder in its
        // place, and the other questions go on by their own buttons.
        let can_continue = match q {
            Question::Firmware if self.setup.flow.link() == Some(Link::Network) => {
                self.connected.is_some() && self.firmware_usable() && !self.fw.sending
            }
            Question::Scanners => !self.settings.named_scanners().is_empty(),
            Question::Firmware => self.firmware_ready() && self.fw.importing.is_none(),
            Question::Sharing => self.sharing.on(),
            Question::Files => self.scan_default.opens_here() == Some(true),
            Question::Extras => self.extras_wanted(),
            // Each control has a value from the start.
            Question::Appearance | Question::Logging => true,
            _ => false,
        };
        let footer = div()
            .h_flex()
            .items_center()
            .gap_3()
            .pt_3()
            .border_t_1()
            .border_color(p.border)
            .child(div().when(flow.can_back(), |d| {
                d.child(tid(
                    "setup-back",
                    button("setup-back", ButtonKind::Ghost, ButtonSize::Small, cx)
                        .icon(icon(IconName::ChevronLeft))
                        .label(t!("setup-back"))
                        .on_click(cx.listener(|this, _, _, cx| this.setup_flow(|f| f.back(), cx))),
                ))
            }))
            .child(div().flex_1())
            .when(flow.can_skip(), |d| {
                d.child(
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .child(t!("setup-skip-note")),
                )
                .child(tid(
                    "setup-skip",
                    button("setup-skip", ButtonKind::Ghost, ButtonSize::Small, cx)
                        .label(t!("setup-skip"))
                        .on_click(cx.listener(|this, _, _, cx| this.setup_next(cx))),
                ))
            })
            .when(q == Question::Notice, |d| {
                d.child(self.setup_notice_continue(cx))
            })
            .when(q == Question::Output, |d| {
                d.child(Self::setup_folder_use(cx))
            })
            .when(can_continue, |d| d.child(Self::setup_continue(cx)));
        let alone = self.setup.notice_alone;
        let main = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .v_flex()
            .gap_3()
            .p_5()
            .when(!alone, |d| {
                d.child(
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.accent_text)
                        .child(kicker),
                )
                .child(bars)
            })
            .child(
                div()
                    .id("setup-page")
                    // The notice alone sets the sheet's height; a question fills a fixed one.
                    .map(|d| if alone { d.flex_initial() } else { d.flex_1() })
                    .min_h_0()
                    .overflow_y_scroll()
                    .v_flex()
                    .gap_3()
                    .pt_2()
                    // Room for the focus ring of the last control.
                    .pb_1()
                    .child(page)
                    .children(busy),
            )
            // Outside the scrolled text, so a small window never hides what Continue waits for.
            .when(q == Question::Notice, |d| {
                d.child(self.setup_agree_boxes(cx))
            })
            // The same for the warning, which a click in the scrolled list shows.
            .when(q == Question::Scanners, |d| {
                d.children(self.unproven_note(&self.settings.named_scanners(), cx))
            })
            .child(footer);
        div()
            .map(|d| if alone { d.flex_initial() } else { d.flex_1() })
            .min_h_0()
            .h_flex()
            .items_stretch()
            .child(main)
            .when(!alone, |d| d.child(self.setup_status(cx)))
    }

    /// The Status panel: one row for each thing the guide sets.
    fn setup_status(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let rows = self.setup_facts(cx).into_iter().enumerate().map(|(n, f)| {
            let mark = if f.skip {
                format!("setup-fact-skip-{n}")
            } else if f.ok {
                format!("setup-fact-ok-{n}")
            } else {
                format!("setup-fact-open-{n}")
            };
            let row = div()
                .h_flex()
                .items_start()
                .gap_2()
                .py_1p5()
                .child(
                    div()
                        .mt(px(1.))
                        .size(px(16.))
                        .flex_shrink_0()
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(f.ok, |d| {
                            d.bg(p.ok)
                                .child(icon(IconName::Check).size(px(11.)).text_color(p.app))
                        })
                        .when(!f.ok && f.skip, |d| {
                            d.child(icon(IconName::Minus).size(px(12.)).text_color(p.muted))
                        })
                        .when(!f.ok && !f.skip, |d| d.border_1().border_color(p.border)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .child(div().text_role(TextRole::Label, cx).child(f.label))
                        .child(
                            div()
                                .text_role(TextRole::Caption, cx)
                                .text_color(p.muted)
                                .child(f.note),
                        ),
                );
            tid(mark, row)
        });
        tid(
            "setup-status",
            div()
                .w(px(220.))
                .h_full()
                .flex_shrink_0()
                .v_flex()
                .gap_1()
                .p_4()
                .bg(p.app)
                .border_l_1()
                .border_color(p.border)
                .child(
                    div()
                        .pb_1()
                        .text_role(TextRole::Header, cx)
                        .text_color(p.muted)
                        .child(t!("setup-status")),
                )
                .children(rows)
                .child(div().flex_1())
                .child(
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .child(t!("setup-again-note")),
                ),
        )
        .into_any_element()
    }

    fn setup_title(text: String, body: Option<String>, cx: &App) -> Div {
        let p = palette(cx);
        div()
            .v_flex()
            .gap_1p5()
            .child(
                div()
                    .text_size(px(20.))
                    .font_semibold()
                    .text_color(p.fg)
                    .child(text),
            )
            .when_some(body, |d, body| {
                d.child(
                    div()
                        .text_role(TextRole::Body, cx)
                        .text_color(p.muted)
                        .child(body),
                )
            })
    }

    /// What the user agrees to before the first question, and where to report problems.
    fn setup_notice(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let point = |glyph: IconName, title: String, body: String| {
            div()
                .h_flex()
                .items_start()
                .gap_3()
                .child(
                    div()
                        .mt(px(1.))
                        .flex_shrink_0()
                        .child(icon(glyph).text_color(p.accent_text)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .child(div().text_role(TextRole::Label, cx).child(title))
                        .child(
                            div()
                                .text_role(TextRole::Body, cx)
                                .text_color(p.muted)
                                .child(body),
                        ),
                )
        };
        let points = div()
            .v_flex()
            .gap_3()
            .child(point(
                IconName::TriangleAlert,
                t!("setup-notice-beta"),
                t!("setup-notice-beta", "note"),
            ))
            .child(point(
                IconName::Info,
                t!("setup-notice-unofficial"),
                t!("setup-notice-unofficial", "note"),
            ))
            .child(point(
                IconName::Scan,
                t!("setup-notice-risk"),
                t!("setup-notice-risk", "note"),
            ));
        let report = div()
            .h_flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .min_w_0()
                    .text_role(TextRole::Body, cx)
                    .text_color(p.muted)
                    .child(t!("setup-notice-report")),
            )
            .child(tid(
                "setup-issues",
                button("setup-issues", ButtonKind::Secondary, ButtonSize::Small, cx)
                    .icon(icon(IconName::ExternalLink))
                    .label(t!("setup-notice-issues"))
                    .tooltip(ISSUES_PAGE)
                    .on_click(cx.listener(|_, _, _, cx| cx.open_url(ISSUES_PAGE))),
            ));
        div()
            .v_flex()
            .gap_4()
            .child(Self::setup_title(t!("setup-notice-title"), None, cx))
            .child(points)
            .child(report)
    }

    /// The notice's two boxes, which Continue waits for.
    fn setup_agree_boxes(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let agree = |n: usize, label: String, on: bool, cx: &mut Context<Self>| {
            let id = SharedString::from(format!("setup-agree-{n}"));
            tid(
                id.clone(),
                checkbox(id).label(label).checked(on).on_click(cx.listener(
                    move |this, on: &bool, _, cx| {
                        this.setup.agreed[n] = *on;
                        cx.notify();
                    },
                )),
            )
        };
        let [beta, risk] = self.setup.agreed;
        div()
            .v_flex()
            .gap_2()
            .p_3()
            .rounded(px(8.))
            .bg(p.raised)
            .child(agree(0, t!("setup-agree-beta"), beta, cx))
            .child(agree(1, t!("setup-agree-risk"), risk, cx))
    }

    /// The notice's Continue, dim until both boxes are checked. It keeps the answer, so the guide
    /// does not open by itself again.
    fn setup_notice_continue(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let agreed = self.setup.agreed == [true; 2];
        tid(
            "setup-notice-continue",
            button(
                "setup-notice-continue",
                ButtonKind::Primary,
                ButtonSize::Small,
                cx,
            )
            .label(t!("setup-continue"))
            .unavailable(!agreed)
            .on_click(cx.listener(|this, _, window, cx| {
                if this.setup.agreed != [true; 2] {
                    return;
                }
                this.settings.beta_notice_agreed = true;
                this.settings.firmware_intro_seen = true;
                this.save_settings(cx);
                if this.setup.notice_alone {
                    this.close_sheet(window, cx);
                } else {
                    this.setup_flow(|f| f.next(), cx)
                }
            })),
        )
    }

    fn setup_connection(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let choices = [
            (
                Link::Local,
                "local",
                IconName::Cable,
                t!("setup-choice-local"),
                t!("setup-choice-local", "note"),
            ),
            (
                Link::Share,
                "share",
                IconName::Wifi,
                t!("setup-choice-share"),
                t!("setup-choice-share", "note"),
            ),
            (
                Link::Network,
                "network",
                IconName::Link,
                t!("setup-choice-network"),
                t!("setup-choice-network", "note"),
            ),
            (
                Link::NoScanner,
                "none",
                IconName::Image,
                t!("setup-choice-none"),
                t!("setup-choice-none", "note"),
            ),
        ];
        let chosen = self.setup.flow.link();
        let mut list = div().v_flex().gap_2();
        for (n, (link, key, glyph, label, note)) in choices.into_iter().enumerate() {
            let id = SharedString::from(format!("setup-choice-{key}"));
            let on = chosen == Some(link);
            list = list.child(tid(
                id.clone(),
                div()
                    .id(id)
                    .h_flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2p5()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if on { p.accent } else { p.border })
                    .bg(p.raised)
                    .cursor_pointer()
                    .hover(|d| d.bg(p.hover))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.setup_choose(link, window, cx)),
                    )
                    .child(
                        div()
                            .size(px(22.))
                            .flex_shrink_0()
                            .rounded(px(5.))
                            .border_1()
                            .border_color(p.border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_role(TextRole::Caption, cx)
                            .text_color(p.muted)
                            .child((n + 1).to_string()),
                    )
                    .child(icon(glyph).text_color(p.accent_text))
                    .child(
                        div()
                            .flex_1()
                            .v_flex()
                            .child(div().text_role(TextRole::Label, cx).child(label))
                            .child(
                                div()
                                    .text_role(TextRole::Caption, cx)
                                    .text_color(p.muted)
                                    .child(note),
                            ),
                    ),
            ));
        }
        div()
            .v_flex()
            .gap_4()
            .child(Self::setup_title(t!("setup-connection-title"), None, cx))
            .child(list)
    }

    fn setup_scanners(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .v_flex()
            .gap_3()
            .child(Self::setup_title(
                t!("setup-scanners-title"),
                Some(t!("setup-scanners-body")),
                cx,
            ))
            .children(self.access_card("setup-access", false, cx))
            .child(self.find_scanners_row("setup-find-scanners", cx))
            .child(self.scanner_model_list(&self.settings.named_scanners(), cx))
    }

    fn setup_firmware(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let network = self.setup.flow.link() == Some(Link::Network);
        let ready = self.firmware_ready();
        let importing = self.fw.importing.is_some();
        let known = !self.settings.named_scanners().is_empty();
        let buttons = div()
            .h_flex()
            .flex_wrap()
            .gap_2()
            .child(tid(
                "setup-fw-choose",
                button(
                    "setup-fw-choose",
                    if ready {
                        ButtonKind::Secondary
                    } else {
                        ButtonKind::Primary
                    },
                    ButtonSize::Small,
                    cx,
                )
                .icon(icon(IconName::FolderOpen))
                .label(if ready {
                    t!("firmware-import-again")
                } else {
                    t!("setup-fw-select")
                })
                .unavailable(importing)
                .on_click(cx.listener(|this, _, _, cx| this.choose_firmware_source(cx))),
            ))
            .children(self.firmware_folder_button("setup-fw-choose-folder", cx))
            .child(Self::download_button("setup-fw-download", cx));
        let mut page = div()
            .v_flex()
            .gap_3()
            .child(Self::setup_title(
                t!("setup-fw-title"),
                Some(if network {
                    t!("setup-fw-body-network")
                } else {
                    t!("setup-fw-body")
                }),
                cx,
            ))
            .child(buttons)
            // Until a scanner host tells its model, nobody knows which firmware is missing.
            .when(
                !network || importing || self.fw.error.is_some() || known,
                |d| {
                    d.child(
                        div()
                            .p_3()
                            .rounded(px(8.))
                            .bg(p.raised)
                            .child(self.firmware_status(cx)),
                    )
                },
            );
        // A network scanner: what the host has, and Send to Host when it has none.
        if network {
            page = match self.host_firmware_status(cx) {
                Some(host) => page
                    .child(div().p_3().rounded(px(8.)).bg(p.raised).child(host))
                    .when(self.can_send_firmware(), |d| {
                        d.child(
                            div()
                                .h_flex()
                                .child(self.send_to_host_button("setup-fw-send", cx)),
                        )
                    }),
                None if self.connected.is_none() => page.child(self.setup_host_state(cx)),
                None => page,
            };
        }
        if !network {
            page = page.children(
                self.driver_card("setup-driver", cx)
                    .map(|c| help_area("setup-driver", c)),
            );
        }
        // A local scanner: once the firmware is stored, find it and connect.
        if ready && !network && !importing {
            page = page.child(self.setup_local_scanner(cx));
        }
        page
    }

    /// Why the scanner host's scanner is not there, on the Firmware question.
    fn setup_host_state(&self, cx: &mut Context<Self>) -> Div {
        let note = div().v_flex().items_start().gap_2();
        if self.settings.network.current_scanner().is_none() {
            return note.child(status_line(
                Status::Off,
                t!("setup-fw-host-not-connected"),
                cx,
            ));
        }
        if self.search.connecting {
            return note.child(status_line(
                Status::Busy,
                t!("setup-fw-host-connecting"),
                cx,
            ));
        }
        let (status, text) = match &self.access.failed {
            None => (Status::Off, t!("setup-fw-host-idle")),
            Some(why) if self.access.no_scanner => {
                (Status::Warn, t!("setup-fw-host-failed", why = why.as_str()))
            }
            Some(why) => (Status::Warn, super::job_failure::full_sentence(why)),
        };
        let line = status_line(status, text, cx);
        // Linux on the host: the command that lets it use its scanner.
        let setup = (self.access.failed.as_ref()).and_then(|_| self.host_access_card(cx));
        note.child(tid("setup-host-failed", line))
            .children(setup)
            .child(tid(
                "setup-host-again",
                button(
                    "setup-host-again",
                    ButtonKind::Secondary,
                    ButtonSize::Small,
                    cx,
                )
                .label(t!("setup-fw-host-again"))
                .on_click(cx.listener(|this, _, _, cx| this.connect_network(cx))),
            ))
    }

    /// The scanners found on this computer, each with Connect, and Find Scanners.
    fn setup_local_scanner(&mut self, cx: &mut Context<Self>) -> Div {
        if let Some((name, _)) = &self.connected {
            let text = t!("setup-scanner-connected", name = name.as_str());
            return status_line(Status::Ok, text, cx);
        }
        let mut list = div().v_flex().gap_2();
        let real: Vec<_> = self
            .devices
            .iter()
            .filter(|d| !d.simulated)
            .cloned()
            .collect();
        for (i, d) in real.into_iter().enumerate() {
            let id = SharedString::from(format!("setup-connect-{i}"));
            let name = d.name.clone();
            list = list.child(
                div()
                    .h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().flex_1().text_role(TextRole::Body, cx).child(name))
                    .child(tid(
                        id.clone(),
                        button(id, ButtonKind::Primary, ButtonSize::Small, cx)
                            .label(t!("setup-connect"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.connect_device(d.clone(), window, cx)
                            })),
                    )),
            );
        }
        list.children(self.access_card("setup-look-access", false, cx))
            .child(self.find_scanners_row("setup-look", cx))
    }

    fn setup_continue(cx: &mut Context<Self>) -> impl IntoElement {
        tid(
            "setup-continue",
            button("setup-continue", ButtonKind::Primary, ButtonSize::Small, cx)
                .label(t!("setup-continue"))
                .on_click(cx.listener(|this, _, _, cx| {
                    match this.setup.flow.question() {
                        Question::Appearance => this.setup.look_set = true,
                        Question::Logging => this.setup.log_set = true,
                        _ => {}
                    }
                    this.setup_next(cx)
                })),
        )
    }

    /// Theme, style, the unscanned-area effect and the scan line glow, over a preview that shows
    /// them. The window takes a
    /// theme as the Theme menu lights it, so the preview and the sheet show it too.
    fn setup_appearance(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let look = ScanLook {
            effect: self.shown_effect(cx),
            full: self.full_effects(cx),
            glow: self.settings.glow_line,
        };
        let preview = self
            .setup
            .preview
            .get_or_insert_with(|| cx.new(|_| AppearancePreview::new()))
            .clone();
        preview.update(cx, |v, cx| v.set(look, cx));
        // Aurora and Embers need full effects; say what shows in their place.
        let chosen = self.settings.live_effect;
        let effect_note = (chosen != look.effect).then(|| {
            t!(
                "setup-look-effect-light",
                effect = live_effect_name(chosen),
                light = live_effect_name(look.effect)
            )
        });
        let themes = cx.try_global::<UserThemes>().cloned().unwrap_or_default();
        // A label at the left, the control and a note under it at the right.
        let row = |label: String, control: AnyElement, note: Option<String>, cx: &App| {
            div()
                .h_flex()
                .items_start()
                .gap_3()
                .child(
                    div()
                        .w(px(112.))
                        .h(px(28.))
                        .flex_shrink_0()
                        .h_flex()
                        .justify_end()
                        .text_role(TextRole::Label, cx)
                        .text_color(p.muted)
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .gap_1()
                        .child(div().min_h(px(28.)).h_flex().child(control))
                        .when_some(note, |d, note| {
                            d.child(
                                div()
                                    .text_role(TextRole::Caption, cx)
                                    .text_color(p.muted)
                                    .child(note),
                            )
                        }),
                )
        };
        let theme = row(
            t!("appearance-theme"),
            self.theme_dropdown(&themes, cx),
            Some(t!("setup-look-theme-note")),
            cx,
        );
        let style = row(
            t!("appearance-style"),
            self.style_control(cx).into_any_element(),
            None,
            cx,
        );
        let unscanned = row(
            t!("prefs-viewer-unscanned-area"),
            self.live_effect_control(cx).into_any_element(),
            effect_note,
            cx,
        );
        let line = row(
            t!("prefs-viewer-scan-line"),
            self.glow_line_switch(cx),
            None,
            cx,
        );
        div()
            .v_flex()
            .gap_3()
            .child(Self::setup_title(
                t!("setup-look-title"),
                Some(t!("setup-look-body")),
                cx,
            ))
            .child(tid(
                "setup-look-preview",
                div()
                    .w_full()
                    .child(preview.cached(AppearancePreview::layout())),
            ))
            .child(
                div()
                    .v_flex()
                    .gap_2()
                    .child(theme)
                    .child(style)
                    .child(unscanned)
                    .child(line),
            )
    }

    fn setup_pairing(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .v_flex()
            .gap_3()
            .child(Self::setup_title(
                t!("setup-pair-title"),
                Some(t!("setup-pair-body")),
                cx,
            ))
            .child(self.setup_hosts(cx))
            .when(self.pair_host().is_some(), |d| {
                d.child(self.pairing_body(cx))
                    .child(div().h_flex().child(self.pair_button(cx)))
            })
    }

    fn setup_sharing(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .v_flex()
            .gap_3()
            .child(Self::setup_title(
                t!("setup-share-title"),
                Some(t!("setup-share-body")),
                cx,
            ))
            .child(self.sharing_controls(cx))
    }

    /// The scanner hosts found on the network, each with Pair or Connect.
    fn setup_hosts(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let found = self.found_hosts();
        let selected = self.pair_host().map(|h| h.address.clone());
        let mut list = div().v_flex().gap_2();
        if found.is_empty() {
            list = list.child(Self::note(t!("setup-pair-none-found"), cx));
        }
        for (i, h) in found.into_iter().enumerate() {
            let id = SharedString::from(format!("setup-host-{i}"));
            let action = host_action(&h, &self.settings.network);
            let on = selected.as_deref() == Some(h.address.as_str());
            let host = h.clone();
            list = list.child(
                div()
                    .h_flex()
                    .gap_3()
                    .items_center()
                    .px_3()
                    .py_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if on { p.accent } else { p.border })
                    .bg(p.raised)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_role(TextRole::Body, cx)
                            .child(found_label(&h))
                            .children(found_model(&h, &self.settings.network).map(|model| {
                                tid(format!("setup-host-model-{i}"), div())
                                    .text_role(TextRole::Caption, cx)
                                    .text_color(p.muted)
                                    .child(model)
                            })),
                    )
                    .child(tid(
                        id.clone(),
                        button(id, ButtonKind::Secondary, ButtonSize::Small, cx)
                            .label(if action == HostAction::Connect {
                                t!("setup-connect")
                            } else {
                                t!("network-pair")
                            })
                            .unavailable(action == HostAction::Update)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.setup_use_host(host.clone(), window, cx)
                            })),
                    )),
            );
        }
        list
    }

    fn setup_output(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let folder = self.output_dir().display().to_string();
        div()
            .v_flex()
            .gap_3()
            .child(Self::setup_title(
                t!("setup-output-title"),
                Some(t!("setup-output-body")),
                cx,
            ))
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .items_center()
                    .px_3()
                    .py_2()
                    .rounded(px(8.))
                    .bg(p.raised)
                    .child(icon(IconName::FolderOpen).small().text_color(p.muted))
                    .child(tid(
                        "setup-folder",
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_role(TextRole::Body, cx)
                            .child(folder),
                    ))
                    .child(tid(
                        "setup-folder-change",
                        button(
                            "setup-folder-change",
                            ButtonKind::Secondary,
                            ButtonSize::Small,
                            cx,
                        )
                        .label(t!("setup-folder-change"))
                        .on_click(cx.listener(|this, _, _, cx| this.choose_output_dir(cx))),
                    )),
            )
    }

    /// The Output step's main button, at the bottom right where Continue shows on the other
    /// steps.
    fn setup_folder_use(cx: &mut Context<Self>) -> impl IntoElement {
        tid(
            "setup-folder-use",
            button(
                "setup-folder-use",
                ButtonKind::Primary,
                ButtonSize::Small,
                cx,
            )
            .label(t!("setup-folder-use"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.setup.folder_set = true;
                this.setup_flow(|f| f.next(), cx)
            })),
        )
    }

    fn setup_files(&mut self, cx: &mut Context<Self>) -> Div {
        let windows = platform::DEFAULT_APP_IN_OS_SETTINGS;
        let done = self.scan_default.opens_here() == Some(true);
        let buttons = div().h_flex().gap_2().when(!done, |d| {
            d.child(tid(
                "setup-files-yes",
                button(
                    "setup-files-yes",
                    ButtonKind::Primary,
                    ButtonSize::Small,
                    cx,
                )
                .label(if windows {
                    t!("prefs-output-open-scans-button-windows")
                } else {
                    t!("prefs-output-open-scans-button")
                })
                .unavailable(self.scan_default.busy())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_scans_here(cx);
                    this.setup_flow(|f| f.next(), cx)
                })),
            ))
            .child(tid(
                "setup-files-no",
                button(
                    "setup-files-no",
                    ButtonKind::Secondary,
                    ButtonSize::Small,
                    cx,
                )
                .label(t!("setup-files-no"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.setup.files_declined = true;
                    this.setup_flow(|f| f.next(), cx)
                })),
            ))
        });
        div()
            .v_flex()
            .gap_3()
            .child(Self::setup_title(
                t!("setup-files-title"),
                Some(if done {
                    t!("prefs-output-open-scans-yes")
                } else if windows {
                    t!("setup-files-body-windows")
                } else {
                    t!("setup-files-body")
                }),
                cx,
            ))
            .child(buttons)
    }

    /// The optional downloads. They go on while the guide does.
    fn setup_extras(&mut self, cx: &mut Context<Self>) -> Div {
        let mut list = div().v_flex().gap_3();
        for (extra, id, note) in [
            (Extra::Dust, "setup-dust-get", t!("setup-extras-dust")),
            (Extra::Rotate, "setup-rotate-get", t!("setup-extras-rotate")),
        ] {
            list = list.child(
                div()
                    .v_flex()
                    .items_start()
                    .gap_1p5()
                    .child(div().text_role(TextRole::Label, cx).child(extra.name()))
                    .child(Self::note(note, cx))
                    .children(
                        self.extra_error(extra)
                            .map(|e| status_line(Status::Error, e, cx)),
                    )
                    .child(self.extra_installed_line(extra, cx).unwrap_or_else(|| {
                        self.extra_get_button(extra, id, ButtonKind::Secondary, cx)
                    })),
            );
        }
        div()
            .v_flex()
            .gap_3()
            .child(Self::setup_title(
                t!("setup-extras-title"),
                Some(t!("setup-extras-body")),
                cx,
            ))
            .child(list)
            .when(!self.extras_wanted(), |d| {
                d.child(
                    div().h_flex().pt_2().child(tid(
                        "setup-extras-no",
                        button(
                            "setup-extras-no",
                            ButtonKind::Secondary,
                            ButtonSize::Small,
                            cx,
                        )
                        .label(t!("setup-files-no"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.setup.extras_declined = true;
                            this.setup_flow(|f| f.next(), cx)
                        })),
                    )),
                )
            })
    }

    /// What the log keeps. Nobody has scanned with most models yet, and a report about one of them
    /// is of use only with the commands that the scanner got.
    fn setup_logging(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let on = self.settings.dev.log.records_scanner();
        let models = match (&self.connected, self.search.model) {
            (Some(_), Some(model)) if !self.simulated => vec![model],
            _ => self.settings.named_scanners(),
        };
        let untested = unproven(&models);
        let (status, text) = if on {
            (Status::Ok, t!("setup-log-is-on"))
        } else if !untested.is_empty() {
            (
                Status::Warn,
                t!(
                    "setup-log-unproven",
                    count = untested.len(),
                    names = model_list(&untested)
                ),
            )
        } else if !models.is_empty()
            && models
                .iter()
                .all(|m| m.support() == flextight::model::Support::Tested)
        {
            (Status::Off, t!("setup-log-proven"))
        } else {
            (Status::Off, t!("setup-log-unknown"))
        };
        let advice = div()
            .v_flex()
            .items_start()
            .gap_2()
            .p_3()
            .rounded(px(8.))
            .bg(p.raised)
            .child(tid(
                match status {
                    Status::Ok => "setup-log-ok",
                    Status::Warn => "setup-log-warning",
                    _ => "setup-log-note",
                },
                status_line(status, text, cx),
            ))
            .when(!on, |d| {
                let kind = match status {
                    Status::Warn => ButtonKind::Primary,
                    _ => ButtonKind::Secondary,
                };
                d.child(tid(
                    "setup-log-on",
                    button("setup-log-on", kind, ButtonSize::Small, cx)
                        .label(t!("setup-log-turn-on"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.settings.dev.log.record_scanner();
                            this.save_settings(cx);
                        })),
                ))
            });
        let log = self.settings.dev.log.clone();
        let options = div()
            .v_flex()
            .child(Self::pref_row(
                &t!("prefs-dev-level"),
                self.log_level_control("setup-log-level", cx),
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-dev-detail-for"),
                Self::pref_check(
                    "setup-log-transport",
                    t!("prefs-dev-log-transport"),
                    log.transport,
                    |s| s.dev.log.transport = !s.dev.log.transport,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-dev-scsi"),
                Self::pref_check(
                    "setup-log-scsi",
                    t!("prefs-dev-scsi-check"),
                    log.scsi_trace,
                    |s| s.dev.log.scsi_trace = !s.dev.log.scsi_trace,
                    cx,
                ),
                None,
                cx,
            ));
        div()
            .v_flex()
            .gap_3()
            .child(Self::setup_title(
                t!("setup-log-title"),
                Some(t!("setup-log-body")),
                cx,
            ))
            .child(advice)
            .child(options)
    }

    fn setup_done(&mut self, cx: &mut Context<Self>) -> Div {
        let scanner = self.connected.is_some();
        let primary = if scanner {
            tid(
                "setup-preview",
                button("setup-preview", ButtonKind::Primary, ButtonSize::Small, cx)
                    .icon(icon(IconName::Scan))
                    .label(t!("setup-preview"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.close_sheet(window, cx);
                        this.start_preview(cx);
                    })),
            )
            .into_any_element()
        } else {
            tid(
                "setup-open",
                button("setup-open", ButtonKind::Primary, ButtonSize::Small, cx)
                    .icon(icon(IconName::FolderOpen))
                    .label(t!("setup-open-file"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.close_sheet(window, cx);
                        this.open_files(cx);
                    })),
            )
            .into_any_element()
        };
        div()
            .v_flex()
            .gap_4()
            .child(Self::setup_title(
                // Say what the chosen path is ready for (issue 709).
                if scanner {
                    t!("setup-done-title")
                } else {
                    t!("setup-done-title-files")
                },
                Some(if scanner {
                    t!("setup-done-scanner")
                } else {
                    t!("setup-done-no-scanner")
                }),
                cx,
            ))
            .child(tid(
                "setup-notify",
                switch("setup-notify", cx)
                    .label(t!("setup-notify"))
                    .checked(self.settings.notify.done)
                    .on_click(cx.listener(|this, _: &bool, _, cx| {
                        this.settings.notify.done = !this.settings.notify.done;
                        this.save_settings(cx);
                    })),
            ))
            .child(div().h_flex().gap_2().child(primary).when(!scanner, |d| {
                d.child(self.simulator_button(
                    "setup-sim",
                    ButtonKind::Secondary,
                    t!("setup-simulator"),
                    true,
                    cx,
                ))
            }))
    }
}
