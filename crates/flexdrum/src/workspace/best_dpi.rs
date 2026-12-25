//! The Best resolution section of the Info tab: the lowest dpi that keeps the detail of the
//! shown scan (`flexdrum_imaging::resolve`), measured when asked for, off the UI thread.

use std::sync::Arc;

use flexdrum_imaging::crop::{PixelCrop, ScanSize};
use flexdrum_imaging::resolve::{self, Band, Finding, Resolve, Unclear};
use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::testid::tid;
use super::{Doc, PixelLoad, Workspace};
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{ButtonKind, ButtonSize, button};

/// Height of the chart, points.
const CHART_H: f32 = 48.;
/// Detail this many times stronger than the grain fills the chart.
const CHART_TOP: f32 = 1000.;
/// The faintest detail the chart shows, as a share of the grain.
const CHART_BOTTOM: f32 = 0.1;

/// A document's measurement.
#[derive(Clone, Debug, Default)]
pub(super) enum BestDpi {
    #[default]
    Idle,
    /// Asked for; starts once the full pixels are in memory.
    Asked,
    Measuring,
    /// With the crop that was measured: another crop needs another measurement.
    Done(Arc<Resolve>, Option<PixelCrop>),
    Failed(String),
}

/// What was found, in a sentence.
fn summary(r: &Resolve) -> String {
    match r.finding {
        Finding::Enough(dpi) => t!("best-dpi-enough", dpi = dpi.round()),
        Finding::Beyond => t!("best-dpi-beyond", dpi = r.dpi.round()),
        Finding::Unclear(Unclear::NoDpi) => t!("best-dpi-no-dpi"),
        Finding::Unclear(Unclear::TooSmall) => t!("best-dpi-too-small"),
        Finding::Unclear(Unclear::NoDetail) => t!("best-dpi-no-detail"),
        Finding::Unclear(Unclear::NoPlainArea) => t!("best-dpi-no-plain"),
    }
}

/// A bar's height, 0 to 1, on a logarithmic scale.
fn bar(b: &Band) -> f32 {
    ((b.detail.max(CHART_BOTTOM) / CHART_BOTTOM).ln() / (CHART_TOP / CHART_BOTTOM).ln()).min(1.0)
}

/// The part of the scan that its crop keeps, None for all of it.
fn measured_part(d: &Doc) -> Option<PixelCrop> {
    let doc = d.doc();
    ScanSize::new(doc.image.width(), doc.image.height(), doc.dpi).crop(&d.setting())
}

impl Workspace {
    fn find_best_dpi(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.selected.and_then(|i| self.docs.get_mut(i)) else {
            return;
        };
        if d.is_preview() || matches!(d.best_dpi, BestDpi::Asked | BestDpi::Measuring) {
            return;
        }
        d.best_dpi = BestDpi::Asked;
        cx.notify();
    }

    /// Measures the shown scan when asked for, once its full pixels are in memory
    /// (`ensure_pixels`). Called on every render; does nothing otherwise.
    pub(super) fn ensure_best_dpi(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.selected.and_then(|i| self.docs.get_mut(i)) else {
            return;
        };
        if !matches!(d.best_dpi, BestDpi::Asked) {
            return;
        }
        let Some(image) = d.doc().image.resident().cloned() else {
            if let PixelLoad::Failed(e) = &d.pixels {
                d.best_dpi = BestDpi::Failed(e.clone());
            }
            return;
        };
        d.best_dpi = BestDpi::Measuring;
        let (id, dpi, crop) = (d.id, d.doc().dpi, measured_part(d));
        cx.spawn(async move |this, cx| {
            let found =
                cx.background_executor()
                    .spawn(async move {
                        flexdrum_pool::background(|| resolve::measure(&image, dpi, crop))
                    })
                    .await;
            let _ = this.update(cx, |w, cx| {
                if let Some(d) = w.docs.iter_mut().find(|d| d.id == id) {
                    d.best_dpi = BestDpi::Done(Arc::new(found), crop);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn best_dpi_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(d) = self
            .selected
            .map(|i| &self.docs[i])
            .filter(|d| !d.is_preview())
        else {
            return panel;
        };
        let p = palette(cx);
        let (head, open) = self.header_with_help(
            "Resolution",
            IconName::ScanSearch,
            Some(t!("best-dpi-help").into()),
            None,
            cx,
        );
        panel = panel.child(head);
        if !open {
            return panel;
        }
        let line = |text: String, color| {
            div()
                .text_role(TextRole::Caption, cx)
                .text_color(color)
                .child(text)
        };
        let r = match &d.best_dpi {
            BestDpi::Done(r, crop) if *crop == measured_part(d) => r,
            BestDpi::Asked | BestDpi::Measuring => {
                return panel.child(line(t!("best-dpi-measuring"), p.muted));
            }
            BestDpi::Idle | BestDpi::Done(..) | BestDpi::Failed(_) => {
                let error = match &d.best_dpi {
                    BestDpi::Failed(e) => {
                        let text = t!("best-dpi-failed", error = e.as_str());
                        Some(line(text, p.warn))
                    }
                    _ => None,
                };
                return panel.children(error).child(
                    div().py_1().child(tid(
                        "best-dpi-find",
                        button(
                            "best-dpi-find",
                            ButtonKind::Secondary,
                            ButtonSize::Small,
                            cx,
                        )
                        .w_full()
                        .label(t!("best-dpi-find"))
                        .tooltip(t!("best-dpi-find-tip"))
                        .on_click(cx.listener(|this, _, _, cx| this.find_best_dpi(cx))),
                    )),
                );
            }
        };
        let answer = div().text_role(TextRole::Label, cx).child(summary(r));
        panel = panel.child(tid("best-dpi-result", div().py_1().child(answer)));
        if r.soft {
            panel = panel.child(line(t!("best-dpi-soft"), p.warn));
        }
        if r.bands.is_empty() {
            return panel;
        }
        let enough = match r.finding {
            Finding::Enough(dpi) => dpi,
            _ => f64::INFINITY,
        };
        let plot = r.bands.iter().fold(
            div()
                .h(px(CHART_H))
                .w_full()
                .h_flex()
                .items_end()
                .gap(px(1.)),
            |plot, b| {
                plot.child(div().flex_1().h(px((CHART_H * bar(b)).max(1.))).bg(
                    if b.dpi <= enough {
                        p.accent
                    } else {
                        p.muted.opacity(0.5)
                    },
                ))
            },
        );
        panel.child(plot).child(
            div()
                .h_flex()
                .justify_between()
                .text_role(TextRole::Caption, cx)
                .text_color(p.muted)
                .child(t!("best-dpi-axis"))
                .child(t!("best-dpi-axis-end", dpi = r.dpi.round())),
        )
    }

    /// Lines for the UI test harness's `state`.
    pub(super) fn best_dpi_state(&self) -> String {
        let said = match self.selected.map(|i| &self.docs[i].best_dpi) {
            None | Some(BestDpi::Idle) => "none".into(),
            Some(BestDpi::Asked | BestDpi::Measuring) => "measuring".into(),
            Some(BestDpi::Failed(e)) => format!("failed {e}"),
            Some(BestDpi::Done(r, _)) => format!("{:?} soft={}", r.finding, r.soft),
        };
        format!("best dpi: {said}\n")
    }
}

#[cfg(test)]
mod tests {
    use super::{Band, Finding, Resolve, Unclear, bar, summary};

    #[test]
    fn bars_fit_the_chart() {
        let of = |detail| {
            bar(&Band {
                dpi: 1000.0,
                detail,
                noise: 1.0,
            })
        };
        assert_eq!(of(0.0), 0.0);
        assert_eq!(of(1e6), 1.0);
        // Detail as strong as the grain is a quarter of the way up the four powers of ten.
        assert!((of(1.0) - 0.25).abs() < 1e-3);
    }

    #[test]
    fn the_summary_says_the_dpi_or_why_not() {
        let of = |finding| {
            summary(&Resolve {
                dpi: 6300.0,
                finding,
                grain_dpi: None,
                soft: false,
                bands: Vec::new(),
                tiles: 0,
                detailed: 0,
            })
        };
        assert!(of(Finding::Enough(3250.0)).contains("3250 dpi"));
        assert!(of(Finding::Beyond).contains("6300 dpi"));
        assert!(of(Finding::Unclear(Unclear::NoPlainArea)).contains("plain area"));
    }
}
