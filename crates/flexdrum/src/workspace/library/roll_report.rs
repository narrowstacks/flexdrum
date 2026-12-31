//! The roll exposure report in the Library view (docs/roadmap/roll-exposure-report.md): with a
//! roll picked in the sidebar, "Exposure report" replaces the grid with the roll's verdict, a
//! chart of every frame's shadow, mid and highlight density over the film base with the thin,
//! normal and dense bands for the shadows, and the frame table. Clicking a frame opens it.

use std::sync::Arc;

use crate::i18n::decimal;
use crate::t;

use flexdrum_imaging::exposure::{self, Band, FindingKind, RollReport};
use flexdrum_library::Filter;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::super::pick::pick_new_path;
use super::super::status::outcome;
use super::{
    ButtonKind, ButtonSize, IconName, TextRole, TextRoleExt, Workspace, button, icon, palette,
    section_header, tid,
};

/// The report shown in place of the grid, for one roll.
#[derive(Default)]
pub(in crate::workspace) struct RollReportUi {
    pub open: bool,
    roll: Option<String>,
    report: Option<Arc<RollReport>>,
    /// The library scan of each report frame, to open it.
    scans: Vec<Option<i64>>,
    loading: bool,
}

/// Height of the chart's plot, points.
const CHART_H: f32 = 240.0;
/// Width of the density axis labels, points.
const AXIS_W: f32 = 40.0;

impl Workspace {
    /// Shows the report of the roll picked in the sidebar.
    fn open_roll_report(&mut self, cx: &mut Context<Self>) {
        let Some(roll) = self.library.filter.roll.clone() else {
            return;
        };
        self.library.report.open = true;
        self.load_roll_report(roll, cx);
    }

    fn close_roll_report(&mut self, cx: &mut Context<Self>) {
        self.library.report.open = false;
        cx.notify();
    }

    /// After the sidebar's roll changed: the open report follows it, or closes with no roll.
    pub(super) fn roll_report_follow(&mut self, cx: &mut Context<Self>) {
        let r = &self.library.report;
        if !r.open {
            return;
        }
        match self.library.filter.roll.clone() {
            None => self.close_roll_report(cx),
            Some(roll) if r.roll.as_ref() != Some(&roll) => self.load_roll_report(roll, cx),
            Some(_) => {}
        }
    }

    /// Measures the roll's frames in the background.
    fn load_roll_report(&mut self, roll: String, cx: &mut Context<Self>) {
        let Some(lib) = self.library.lib.clone() else {
            return;
        };
        let r = &mut self.library.report;
        r.roll = Some(roll.clone());
        r.report = None;
        r.scans.clear();
        r.loading = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let id = roll.clone();
            let done = cx
                .background_executor()
                .spawn(async move {
                    let rows = lib.scans(&Filter {
                        roll: Some(id.clone()),
                        masters_only: true,
                        ..Filter::default()
                    })?;
                    let stored = lib.roll(&id)?;
                    let rep = flexdrum_library::exposure::report_rows(
                        &rows,
                        stored.as_ref().map(|s| &s.roll),
                    );
                    let scans = rep
                        .frames
                        .iter()
                        .map(|f| {
                            rows.iter()
                                .find(|r| r.frame_no.as_ref().unwrap_or(&r.name) == &f.label)
                                .map(|r| r.id)
                        })
                        .collect::<Vec<_>>();
                    flexdrum_library::Result::Ok((rep, scans))
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                let r = &mut w.library.report;
                if r.roll.as_ref() != Some(&roll) {
                    return;
                }
                r.loading = false;
                match done {
                    Ok((rep, scans)) => {
                        r.report = Some(Arc::new(rep));
                        r.scans = scans;
                    }
                    Err(e) => w.tell_failed(t!("status-report-error", error = e.to_string())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn roll_label(&self, id: &str) -> String {
        self.library
            .rolls
            .iter()
            .find(|(i, ..)| i == id)
            .map(|(_, l, _)| l.clone())
            .filter(|l| !l.trim().is_empty())
            .unwrap_or_else(|| id.to_string())
    }

    /// Saves the frame table as CSV next to the roll's scans.
    fn export_roll_report_csv(&mut self, cx: &mut Context<Self>) {
        let r = &self.library.report;
        let (Some(rep), Some(roll)) = (r.report.clone(), r.roll.clone()) else {
            return;
        };
        let dir = self
            .library
            .results
            .iter()
            .find_map(|s| s.path.parent().map(|p| p.to_path_buf()))
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_default());
        let name = t!("report-csv-name", roll = self.roll_label(&roll));
        pick_new_path(cx, &dir, Some(&name), move |w, path, cx| {
            let result = std::fs::write(&path, rep.to_csv());
            let mark = outcome(&result);
            w.status = match result {
                Ok(()) => t!("status-report-saved", path = path.display().to_string()),
                Err(e) => t!("status-report-not-saved", error = e.to_string()),
            };
            w.mark_status(mark);
            cx.notify();
        });
    }

    /// "Exposure report" for the grid's header, when a roll is picked.
    pub(super) fn roll_report_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.library.filter.roll.as_ref()?;
        Some(
            tid(
                "lib-report",
                button("lib-report", ButtonKind::Secondary, ButtonSize::XSmall, cx)
                    .icon(icon(IconName::ChartColumn))
                    .label(t!("report-button"))
                    .tooltip(t!("report-button-tip"))
                    .on_click(cx.listener(|this, _, _, cx| this.open_roll_report(cx))),
            )
            .into_any_element(),
        )
    }

    /// The report in place of the grid.
    pub(super) fn roll_report_view(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let r = &self.library.report;
        let title = r
            .roll
            .as_deref()
            .map_or(String::new(), |id| self.roll_label(id));
        let head = div()
            .h_flex()
            .gap_2()
            .px_3()
            .pt_3()
            .child(tid(
                "report-back",
                button("report-back", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                    .icon(icon(IconName::ChevronLeft))
                    .label(t!("report-back"))
                    .on_click(cx.listener(|this, _, _, cx| this.close_roll_report(cx))),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_role(TextRole::Title, cx)
                    .child(t!("report-title", roll = title)),
            )
            .child(tid(
                "report-csv",
                button("report-csv", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                    .icon(icon(IconName::ArrowDownToLine))
                    .label(t!("report-export-csv"))
                    .disabled(r.report.is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.export_roll_report_csv(cx))),
            ));
        let mut view = div()
            .id("report")
            .flex_1()
            .min_w_0()
            .h_full()
            .v_flex()
            .overflow_y_scroll()
            .bg(p.app)
            .child(head);
        let Some(rep) = &r.report else {
            return view.child(
                div()
                    .p_6()
                    .text_role(TextRole::Body, cx)
                    .text_color(p.muted)
                    .child(if r.loading {
                        t!("report-measuring")
                    } else {
                        t!("report-none")
                    }),
            );
        };
        view = view.child(self.report_findings(rep, cx));
        if !rep.frames.is_empty() {
            view = view
                .child(self.report_chart(rep, cx))
                .child(self.report_table(rep, cx));
        }
        view
    }

    fn report_findings(&self, rep: &RollReport, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let mut box_ = div()
            .v_flex()
            .gap_1()
            .mx_3()
            .mt_2()
            .p_3()
            .rounded(px(6.))
            .border_1()
            .border_color(p.border)
            .bg(p.panel);
        // The verdict's mark: a check for a normal roll with nothing to warn of.
        let (mark, mark_color) =
            if rep.warnings.is_empty() && rep.exposure == exposure::Exposure::Normal && !rep.pushed
            {
                (IconName::CircleCheck, p.ok)
            } else {
                (IconName::TriangleAlert, p.warn)
            };
        for (k, l) in rep.lines.iter().enumerate() {
            let line = div().id(("report-line", k)).text_role(
                if l.kind == FindingKind::Verdict {
                    TextRole::Title
                } else {
                    TextRole::Body
                },
                cx,
            );
            box_ = box_.child(match l.kind {
                FindingKind::Verdict => line
                    .h_flex()
                    .gap_2()
                    .child(icon(mark).text_color(mark_color))
                    .child(l.text.clone()),
                FindingKind::Detail => line.child(l.text.clone()),
                FindingKind::Warning => line
                    .h_flex()
                    .items_start()
                    .gap_2()
                    .text_color(p.warn)
                    .child(icon(IconName::TriangleAlert).xsmall().mt(px(3.)))
                    .child(div().flex_1().min_w_0().child(l.text.clone())),
                FindingKind::Note => line
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(l.text.clone()),
            });
        }
        box_
    }

    fn report_chart(&self, rep: &RollReport, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let n = rep.frames.len();
        let base = (rep.base[0] + rep.base[1] + rep.base[2]) / 3.0;
        let top = rep
            .frames
            .iter()
            .map(|f| f.highlight)
            .fold(1.0f32, f32::max);
        let (lo, hi) = (-0.15f32, ((top + 0.1) * 2.0).ceil() / 2.0);
        let y = move |d: f32| 1.0 - ((d - lo) / (hi - lo)).clamp(0.0, 1.0);
        let (c_hi, c_mid, c_sh, c_base, c_drift) =
            (p.fg.opacity(0.85), p.muted, p.accent, p.muted, p.danger);
        let series: Vec<[f32; 3]> = rep
            .frames
            .iter()
            .map(|f| [f.highlight, f.mid, f.shadow])
            .collect();
        let bases: Vec<Option<f32>> = rep
            .frames
            .iter()
            .map(|f| f.base.map(|b| b - base))
            .collect();
        let plot = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let (x0, y0) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                let at = |k: usize, d: f32| {
                    point(px(x0 + w * (k as f32 + 0.5) / n as f32), px(y0 + h * y(d)))
                };
                // The film base.
                let mut path = PathBuilder::stroke(px(1.5));
                path.move_to(point(px(x0), px(y0 + h * y(0.0))));
                path.line_to(point(px(x0 + w), px(y0 + h * y(0.0))));
                if let Ok(pt) = path.build() {
                    window.paint_path(pt, c_base);
                }
                for (s, color) in [(0, c_hi), (1, c_mid), (2, c_sh)] {
                    if n > 1 {
                        let mut path = PathBuilder::stroke(px(2.0));
                        path.move_to(at(0, series[0][s]));
                        for (k, v) in series.iter().enumerate().skip(1) {
                            path.line_to(at(k, v[s]));
                        }
                        if let Ok(pt) = path.build() {
                            window.paint_path(pt, color.opacity(0.7));
                        }
                    }
                    for (k, v) in series.iter().enumerate() {
                        let c = at(k, v[s]);
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(c.x - px(4.), c.y - px(4.)),
                                    size(px(8.), px(8.)),
                                ),
                                color,
                            )
                            .corner_radii(px(4.)),
                        );
                    }
                }
                // Each frame's own base where its rebate showed: a tick on the base line.
                for (k, b) in bases.iter().enumerate() {
                    let Some(b) = *b else { continue };
                    let c = at(k, b);
                    let color = if b > exposure::BASE_DRIFT {
                        c_drift
                    } else {
                        c_base
                    };
                    window.paint_quad(fill(
                        Bounds::new(point(c.x - px(7.), c.y - px(1.5)), size(px(14.), px(3.))),
                        color,
                    ));
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        // Bands for the shadows, behind the plot.
        // The thin band is a few points high: its label sits just above it.
        let band = |id: &str, from: f32, to: f32, color: Hsla, label: &str, above: bool| {
            div()
                .id(SharedString::from(id.to_string()))
                .absolute()
                .left_0()
                .w_full()
                .top(relative(y(to)))
                .h(relative(y(from) - y(to)))
                .bg(color)
                .child(
                    div()
                        .absolute()
                        .right(px(4.))
                        .top(px(if above { -16. } else { 2. }))
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .child(label.to_string()),
                )
        };
        let mut area = div()
            .relative()
            .flex_1()
            .h(px(CHART_H))
            .border_l_1()
            .border_b_1()
            .border_color(p.border)
            // Without a film base from the rebate the shadows cannot be placed in a band.
            .when(rep.base_frames > 0, |d| {
                d.child(band(
                    "band-thin",
                    0.0,
                    exposure::THIN,
                    p.warn.opacity(0.16),
                    &t!("report-band-thin"),
                    true,
                ))
                .child(band(
                    "band-normal",
                    exposure::THIN,
                    exposure::DENSE,
                    p.ok.opacity(0.12),
                    &t!("report-band-normal"),
                    false,
                ))
                .child(band(
                    "band-dense",
                    exposure::DENSE,
                    exposure::DENSE + 0.3,
                    p.accent.opacity(0.07),
                    &t!("report-band-dense"),
                    false,
                ))
            })
            .child(plot);
        // A column per frame: hover shows it, a click opens it.
        let mut labels = div().relative().flex_1().h(px(18.));
        for (k, f) in rep.frames.iter().enumerate() {
            let scan = self.library.report.scans.get(k).copied().flatten();
            let tip = t!(
                "report-frame-tip",
                frame = f.label.clone(),
                shadow = decimal(f64::from(f.shadow), 2),
                mid = decimal(f64::from(f.mid), 2),
                highlight = decimal(f64::from(f.highlight), 2)
            );
            let left = relative(k as f32 / n as f32);
            let width = relative(1.0 / n as f32);
            area = area.child(tid(
                format_args!("report-frame-{k}"),
                div()
                    .id(("report-frame", k))
                    .absolute()
                    .top_0()
                    .h_full()
                    .left(left)
                    .w(width)
                    .when(scan.is_some(), |d| {
                        d.cursor_pointer()
                            .hover(|d| d.bg(p.hover.opacity(0.35)))
                            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(s) = scan {
                            this.library_open(s, cx);
                        }
                    })),
            ));
            labels = labels.child(
                div()
                    .absolute()
                    .top_0()
                    .left(left)
                    .w(width)
                    .h_flex()
                    .justify_center()
                    .text_role(TextRole::Caption, cx)
                    .numeric()
                    .text_color(p.muted)
                    .child(f.label.clone()),
            );
        }
        // Density axis.
        let mut axis = div().relative().w(px(AXIS_W)).h(px(CHART_H));
        let mut d = 0.0f32;
        while d <= hi + 1e-3 {
            axis = axis.child(
                div()
                    .absolute()
                    .right(px(6.))
                    .top(relative(y(d)))
                    .mt(px(-8.))
                    .text_role(TextRole::Caption, cx)
                    .numeric()
                    .text_color(p.muted)
                    .child(if d == 0.0 {
                        t!("report-axis-base")
                    } else {
                        format!("{d:.1}")
                    }),
            );
            d += 0.5;
        }
        let entry = |mark: Div, label: String| div().h_flex().gap_1().child(mark).child(label);
        let swatch = |color: Hsla, label: &str| {
            entry(div().size(px(8.)).rounded(px(4.)).bg(color), label.into())
        };
        let legend = div()
            .h_flex()
            .flex_wrap()
            .gap_3()
            .pl(px(AXIS_W))
            .pt_1()
            .text_role(TextRole::Caption, cx)
            .text_color(p.muted)
            .child(swatch(c_hi, &t!("report-legend-highlights")))
            .child(swatch(c_mid, &t!("report-legend-mid")))
            .child(swatch(c_sh, &t!("report-legend-shadows")))
            // The chart draws the film base as a dash.
            .child(entry(
                div().w(px(10.)).h(px(2.)).bg(c_base),
                t!("report-legend-base"),
            ))
            .child(t!("report-legend-note"));
        div()
            .v_flex()
            .mx_3()
            .mt_3()
            .child(section_header(
                "report-chart",
                &t!("report-chart"),
                None,
                None,
                cx,
            ))
            .child(div().h_flex().child(axis).child(area))
            .child(div().h_flex().child(div().w(px(AXIS_W))).child(labels))
            .child(legend)
    }

    fn report_table(&self, rep: &RollReport, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let cell = |w: f32, v: String| div().w(px(w)).flex_shrink_0().child(v);
        let widths = [70.0, 70.0, 70.0, 80.0, 70.0, 70.0, 70.0, 60.0];
        let header = [
            t!("report-col-frame"),
            t!("report-col-shadow"),
            t!("report-col-mid"),
            t!("report-col-highlight"),
            t!("report-col-range"),
            t!("report-col-band"),
            t!("report-col-base"),
            t!("report-col-clipped"),
        ];
        let mut head = div()
            .h_flex()
            .px_2()
            .py_1()
            .text_role(TextRole::Caption, cx)
            .text_color(p.muted)
            .border_b_1()
            .border_color(p.border);
        for (w, h) in widths.iter().zip(header) {
            head = head.child(cell(*w, h));
        }
        let mut table = div().v_flex().mx_3().mt_3().mb_4().child(section_header(
            "report-frames",
            &t!("report-frames"),
            None,
            None,
            cx,
        ));
        table = table.child(head);
        for (k, f) in rep.frames.iter().enumerate() {
            let scan = self.library.report.scans.get(k).copied().flatten();
            let values = [
                f.label.clone(),
                format!("{:.2}", f.shadow),
                format!("{:.2}", f.mid),
                format!("{:.2}", f.highlight),
                format!("{:.2}", f.range()),
                f.band.map_or_else(|| "-".into(), crate::labels::band),
                f.base.map_or("-".into(), |b| format!("{b:.2}")),
                format!("{:.1} %", f.clipped * 100.0),
            ];
            let mut row = div()
                .id(("report-row", k))
                .h_flex()
                .px_2()
                .py(px(3.))
                .rounded(px(4.))
                .text_role(TextRole::Caption, cx)
                .numeric()
                .when(scan.is_some(), |d| {
                    d.cursor_pointer().hover(|d| d.bg(p.hover))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(s) = scan {
                        this.library_open(s, cx);
                    }
                }));
            for (i, (w, v)) in widths.iter().zip(values).enumerate() {
                let c = cell(*w, v);
                row = row.child(match (i, f.band) {
                    (5, Some(Band::Thin)) => c.text_color(p.warn),
                    (5, Some(Band::Dense)) => c.text_color(p.accent_text),
                    _ => c,
                });
            }
            table = table.child(tid(format_args!("report-row-{k}"), row));
        }
        table.child(
            div()
                .pt_1()
                .text_role(TextRole::Caption, cx)
                .text_color(p.muted)
                .child({
                    let source = if rep.base_frames > 0 {
                        t!("report-base-from-rebate", count = rep.base_frames)
                    } else {
                        t!("report-base-estimated")
                    };
                    t!(
                        "report-base-note",
                        red = decimal(f64::from(rep.base[0]), 2),
                        green = decimal(f64::from(rep.base[1]), 2),
                        blue = decimal(f64::from(rep.base[2]), 2),
                        source = source,
                        thin = decimal(f64::from(exposure::THIN), 2),
                        dense = decimal(f64::from(exposure::DENSE), 2)
                    )
                }),
        )
    }

    /// The report's part of the UI test state.
    pub(super) fn roll_report_state(&self) -> String {
        let r = &self.library.report;
        let Some(rep) = &r.report else {
            return format!(
                "roll report: open={} roll={:?} loading={}\n",
                r.open, r.roll, r.loading
            );
        };
        let mut out = format!(
            "roll report: open={} roll={:?} loading={} frames={} skipped={} base_frames={} \
             warnings={} verdict=\"{}\"\n",
            r.open,
            r.roll,
            r.loading,
            rep.frames.len(),
            rep.skipped.len(),
            rep.base_frames,
            rep.warnings.len(),
            rep.headline(),
        );
        for f in &rep.frames {
            out += &format!(
                "report frame {}: band={} shadow={:.2} mid={:.2} highlight={:.2}\n",
                f.label,
                f.band.map_or("-", Band::label),
                f.shadow,
                f.mid,
                f.highlight
            );
        }
        out
    }
}
