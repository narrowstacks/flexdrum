//! The card of the target tool: what to do next, the color error of the new profile next to the
//! one in use, and the name to save it under.

use flexdrum_imaging::cie::DeltaEStats;
use flexdrum_imaging::it8::Built;
use gpui_kit::component::input::Input;
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::*;

use super::{Verdict, verdict};
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::dock::INSET;
use crate::widgets::{ButtonKind, ButtonSize, Unavailable, button, info_button, tool_button};
use crate::workspace::Workspace;
use crate::workspace::densitometer::CARD_WIDTH;
use crate::workspace::help_panel::help_id;
use crate::workspace::testid::tid;

/// Width of a number column.
const NUMBER: f32 = 48.0;

/// A line of the error table: a name, the mean and the largest error.
fn error_row(label: String, e: &DeltaEStats) -> Div {
    let cell = |v: f64| {
        div()
            .w(px(NUMBER))
            .text_right()
            .child(crate::i18n::decimal(v, 2))
    };
    div()
        .h_flex()
        .numeric()
        .child(div().flex_1().min_w_0().truncate().child(label))
        .child(cell(e.mean))
        .child(cell(e.max))
}

impl Workspace {
    pub(super) fn target_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let mut card = div()
            .id("target-card")
            .absolute()
            .top(INSET)
            .left(INSET)
            .w(px(CARD_WIDTH))
            .v_flex()
            .gap_2()
            .p_2()
            .rounded(px(p.radius.control + 2.))
            .bg(p.panel)
            .border_1()
            .border_color(p.border)
            .text_role(TextRole::Caption, cx)
            // The picture under the card takes no clicks.
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.target_head(cx))
            .child(self.reference_row(cx));
        card = match (&self.target.reference, &self.target.result) {
            (None, _) => card.child(
                div()
                    .px_1()
                    .text_color(p.muted)
                    .child(t!("target-reference-hint")),
            ),
            (_, None) => card.child(div().px_1().child(t!("target-marks-hint"))),
            (_, Some(Err(e))) => card
                .child(div().px_1().child(t!("target-marks-hint")))
                .child(
                    div()
                        .px_1()
                        .text_color(p.warn)
                        .child(t!("target-failed", error = e.clone())),
                ),
            (_, Some(Ok(b))) => card
                .child(div().px_1().child(t!("target-marks-hint")))
                .child(self.target_report(b, cx))
                .child(self.target_save(cx)),
        };
        tid("target-card", help_id("target-card", card)).into_any_element()
    }

    fn target_head(&self, cx: &mut Context<Self>) -> Div {
        div()
            .h_flex()
            .gap_0p5()
            .child(
                div()
                    .flex_1()
                    .px_1()
                    .font_semibold()
                    .child(t!("target-title")),
            )
            .child(tid(
                "target-help",
                div().child(info_button(
                    "target-help",
                    &t!("target-title"),
                    t!("target-info"),
                    crate::help::for_element("target-card").map(|t| t.id),
                    cx,
                )),
            ))
            .child(tid(
                "target-close",
                tool_button("target-close", IconName::X, t!("target-close-tip"))
                    .xsmall()
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_target(cx))),
            ))
    }

    fn reference_row(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let (label, muted) = match &self.target.reference {
            Some((_, file)) => (file.clone(), false),
            None => (t!("target-reference-none"), true),
        };
        div()
            .h_flex()
            .gap_2()
            .px_1()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(if muted { p.muted } else { p.fg })
                    .child(label),
            )
            .child(tid(
                "target-reference",
                button(
                    "target-reference",
                    ButtonKind::Secondary,
                    ButtonSize::XSmall,
                    cx,
                )
                .icon(icon(IconName::FolderOpen))
                .label(t!("target-reference"))
                .on_click(cx.listener(|this, _, _, cx| this.choose_reference(cx))),
            ))
    }

    /// The color error of the new profile and of the one in use, and what to make of it.
    fn target_report(&self, b: &Built, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        // While a mark moves or a fit runs, the numbers are those of the marks before.
        let old = self.target_fit().is_none();
        let head = |label: String| div().w(px(NUMBER)).text_right().child(label);
        let (word, color) = match verdict(b) {
            Verdict::Bad => (t!("target-verdict-bad"), p.warn),
            Verdict::Worse => (t!("target-verdict-worse"), p.warn),
            Verdict::Better => (t!("target-verdict-better"), p.ok),
        };
        let clipped = b.clipped.len();
        div()
            .v_flex()
            .gap_0p5()
            .px_1()
            .opacity(if old { 0.5 } else { 1.0 })
            .child(
                div()
                    .h_flex()
                    .text_color(p.muted)
                    .child(div().flex_1().child(t!("target-error")))
                    .child(head(t!("target-mean")))
                    .child(head(t!("target-largest"))),
            )
            .child(error_row(
                t!("target-new-profile"),
                &b.report.held_out.de2000,
            ))
            .child(error_row(t!("target-profile-in-use"), &b.now.de2000))
            .child(
                div()
                    .pt_1()
                    .text_color(color)
                    .child(tid("target-verdict", div().child(word))),
            )
            .child(div().text_color(p.muted).child(t!(
                "target-worst",
                patch = b.worst.0.clone(),
                error = crate::i18n::decimal(b.worst.1, 2)
            )))
            .children((clipped > 0).then(|| {
                div()
                    .text_color(p.warn)
                    .child(t!("target-clipped", count = clipped))
            }))
    }

    fn target_save(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let fit = self.target_fit();
        // The main button only for a profile that helps. The others can be saved all the same.
        let kind = match fit.map(|b| verdict(b)) {
            Some(Verdict::Better) => ButtonKind::Primary,
            _ => ButtonKind::Secondary,
        };
        let ready = fit.is_some();
        div()
            .v_flex()
            .gap_1p5()
            .px_1()
            .children(
                self.target
                    .name
                    .as_ref()
                    .map(|n| tid("target-name", Input::new(n).xsmall())),
            )
            .child(div().text_color(p.muted).child(t!("target-film-note")))
            .child(
                div().h_flex().justify_end().child(tid(
                    "target-save",
                    button("target-save", kind, ButtonSize::Small, cx)
                        .label(t!("target-save"))
                        .unavailable(!ready)
                        .on_click(cx.listener(|this, _, _, cx| this.save_target_profile(cx))),
                )),
            )
    }
}
