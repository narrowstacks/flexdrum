//! Detail view (FlexColor's Detail, FC-SCN-14): scan a small area of a crop at the crop's own
//! final dpi and optics, and show it developed in place over the preview, to check focus,
//! grain and dust before a long scan. FlexColor opened a separate window; here the detail stays
//! on the preview, so zooming in on that spot shows final pixels instead of the preview's.

use std::sync::Arc;

use flexdrum_imaging::image::Image;
use flextight::optics::Calibration;
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::*;

use crate::batch::Crop;
use crate::icons::IconName;
use crate::render;
use crate::session::Command;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon};
use crate::widgets::{ButtonKind, ButtonSize, Unavailable, button, tool_button};
use crate::workspace::Workspace;
use crate::workspace::testid::tid;

/// Most scan pixels on a side of a detail: a few seconds of scanning at any dpi.
pub(super) const MAX_PX: f32 = 1200.0;

/// A rectangle in 0..1 of the preview: x, y, w, h.
pub(super) type Rect = (f32, f32, f32, f32);

/// The area a detail scans, in 0..1 of the preview: the part of `visible` inside `crop`, at most
/// `max` across and down, about the middle of that part. None when they do not overlap.
pub(super) fn area(crop: Rect, visible: Rect, max: (f32, f32)) -> Option<Rect> {
    let x0 = crop.0.max(visible.0);
    let y0 = crop.1.max(visible.1);
    let x1 = (crop.0 + crop.2).min(visible.0 + visible.2);
    let y1 = (crop.1 + crop.3).min(visible.1 + visible.3);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let w = (x1 - x0).min(max.0);
    let h = (y1 - y0).min(max.1);
    let x = ((x0 + x1 - w) / 2.0).clamp(x0, x1 - w);
    let y = ((y0 + y1 - h) / 2.0).clamp(y0, y1 - h);
    Some((x, y, w, h))
}

/// The part `(x, y, w, h)` of an image shown at `rect` (viewer points) that a viewer `size`
/// across shows, in 0..1 of the image.
pub(super) fn visible(rect: Rect, size: (f32, f32)) -> Option<Rect> {
    let (x, y, w, h) = rect;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let x0 = ((0.0 - x) / w).clamp(0.0, 1.0);
    let y0 = ((0.0 - y) / h).clamp(0.0, 1.0);
    let x1 = ((size.0 - x) / w).clamp(0.0, 1.0);
    let y1 = ((size.1 - y) / h).clamp(0.0, 1.0);
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
}

/// A detail asked for, scanning, or shown.
pub(super) struct Detail {
    /// The preview it lies on.
    pub doc: u64,
    /// Where on the preview, in 0..1 of it in film orientation.
    pub area: Crop,
    /// dpi it scans at: its crop's.
    pub dpi: f32,
    pub state: DetailState,
}

pub(super) enum DetailState {
    Scanning,
    Failed(String),
    Scanned {
        image: Arc<Image>,
        /// The developed picture and the render key it was made under.
        shown: Option<(u64, Arc<RenderImage>)>,
        rendering: bool,
    },
}

impl Workspace {
    /// The preview, crop and planned job a detail would come from: the selected crop's, else
    /// the first.
    pub(super) fn can_scan_detail(&self) -> bool {
        self.can_scan() && self.target_preview().is_some()
    }

    /// Scans a detail of the selected crop (or the first, or the whole frame): the part of it
    /// on screen when zoomed in, else its middle, at most [`MAX_PX`] a side.
    pub(super) fn scan_detail(&mut self, cx: &mut Context<Self>) {
        if !self.can_scan_detail() {
            return;
        }
        let Some(i) = self.target_preview() else {
            return;
        };
        let jobs = self.jobs();
        let Some((_, crops)) = self.batch_crops() else {
            return;
        };
        let k = self.crop_sel.filter(|&k| k < jobs.len()).unwrap_or(0);
        let (Some(job), Some(crop)) = (jobs.get(k), crops.get(k)) else {
            return;
        };
        let Ok(plan) = &job.plan else {
            self.status = t!("detail-not-scannable");
            cx.notify();
            return;
        };
        let d = &self.docs[i];
        let (size_cm, display) = (d.size_cm(), d.orientation());
        // What is on screen, back in film orientation; the whole preview when it is another
        // document that is shown.
        let shown = (self.selected == Some(i))
            .then(|| {
                let (iw, ih) = super::viewer::display_size(d);
                let b = self.viewer_bounds.get();
                let extent = (f32::from(b.size.width), f32::from(b.size.height));
                visible(self.image_rect(iw, ih), extent)
            })
            .flatten()
            .map(|(x, y, w, h)| {
                Crop {
                    x,
                    y,
                    w,
                    h,
                    ..Crop::WHOLE
                }
                .from_view(display)
            })
            .map_or((0.0, 0.0, 1.0, 1.0), |c| (c.x, c.y, c.w, c.h));
        let side_cm = MAX_PX / plan.dpi * 2.54;
        let max = (side_cm / size_cm.0.max(0.01), side_cm / size_cm.1.max(0.01));
        let Some((x, y, w, h)) = area((crop.x, crop.y, crop.w, crop.h), shown, max) else {
            self.status = t!("detail-off-screen");
            cx.notify();
            return;
        };
        let cm = (x * size_cm.0, y * size_cm.1, w * size_cm.0, h * size_cm.1);
        let req = match job.request.detail(cm, &Calibration::DEFAULT) {
            Ok(r) => r,
            Err(e) => {
                self.status = t!("detail-cannot", error = e.to_string());
                cx.notify();
                return;
            }
        };
        self.detail = Some(Detail {
            doc: d.id,
            area: Crop {
                x,
                y,
                w,
                h,
                ..Crop::WHOLE
            },
            dpi: plan.dpi,
            state: DetailState::Scanning,
        });
        self.session.send(Command::Detail(req));
        self.busy = true;
        let crop = k + 1;
        let dpi = crate::i18n::decimal(f64::from(plan.dpi), 0);
        self.status = t!("detail-scanning-crop", crop = crop, dpi = dpi);
        self.refresh_menus(cx);
        cx.notify();
    }

    /// The session's answer to [`Command::Detail`].
    pub(super) fn detail_scanned(&mut self, image: Image, cx: &mut Context<Self>) {
        let Some(d) = self.detail.as_mut() else {
            return;
        };
        let dpi = crate::i18n::decimal(f64::from(d.dpi), 0);
        self.status = t!(
            "detail-scanned",
            dpi = dpi,
            width = image.width,
            height = image.height
        );
        d.state = DetailState::Scanned {
            image: Arc::new(image),
            shown: None,
            rendering: false,
        };
        self.ensure_detail_render(cx);
    }

    pub(super) fn detail_failed(&mut self, e: String) {
        if let Some(d) = self.detail.as_mut() {
            d.state = DetailState::Failed(e);
        }
    }

    pub(super) fn clear_detail(&mut self, cx: &mut Context<Self>) {
        if self.detail.take().is_some() {
            cx.notify();
        }
    }

    /// Develops the detail as its preview is developed now (the preview's setting and the
    /// screen's color), again whenever that changes.
    pub(super) fn ensure_detail_render(&mut self, cx: &mut Context<Self>) {
        let color = self.view_color();
        let Some(det) = self.detail.as_ref() else {
            return;
        };
        let Some(d) = self.docs.iter().find(|d| d.id == det.doc) else {
            return;
        };
        let DetailState::Scanned {
            image,
            shown,
            rendering: false,
        } = &det.state
        else {
            return;
        };
        let setting = d.render_setting();
        let key = render::view_key(&setting, &color, false);
        if shown.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let input = render::RenderInput {
            setting,
            dark: d.doc().dark_std_dev(),
            dpi: f64::from(det.dpi),
            scale: 1.0,
            color,
        };
        let image = image.clone();
        if let Some(Detail {
            state: DetailState::Scanned { rendering, .. },
            ..
        }) = self.detail.as_mut()
        {
            *rendering = true;
        }
        cx.spawn(async move |this, cx| {
            let picture = cx
                .background_executor()
                .spawn(async move {
                    render::render_view(&image, &input, (false, false), &Default::default()).image
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                if let Some(Detail {
                    state:
                        DetailState::Scanned {
                            shown, rendering, ..
                        },
                    ..
                }) = w.detail.as_mut()
                {
                    *shown = Some((key, picture));
                    *rendering = false;
                }
                // The setting may have moved on while it rendered.
                w.ensure_detail_render(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The Scan section's Scan detail button.
    pub(super) fn scan_detail_button(&self, cx: &mut Context<Self>) -> AnyElement {
        tid(
            "scan-detail",
            button("scan-detail", ButtonKind::Secondary, ButtonSize::Small, cx)
                .flex_1()
                .min_w_0()
                .icon(icon(IconName::ZoomIn))
                .label(t!("detail-scan"))
                .tooltip(super::inspector::tip_with_reason(
                    t!("detail-scan-tip"),
                    self.scan_unavailable(true),
                ))
                .unavailable(!self.can_scan_detail())
                .on_click(cx.listener(|this, _, _, cx| this.scan_detail(cx))),
        )
        .into_any_element()
    }

    /// The detail over the shown preview at `(x, y, w, h)`: its picture, an outline, and a
    /// label that says what it is and closes it.
    pub(super) fn detail_layer(
        &self,
        mut v: Stateful<Div>,
        doc: u64,
        display: crate::batch::Orient,
        (x, y, w, h): (f32, f32, f32, f32),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(det) = self.detail.as_ref().filter(|d| d.doc == doc) else {
            return v;
        };
        let a = det.area.to_view(display);
        let (ax, ay, aw, ah) = (x + a.x * w, y + a.y * h, a.w * w, a.h * h);
        if let DetailState::Scanned {
            shown: Some((_, pic)),
            ..
        } = &det.state
        {
            v = v.child(tid(
                "detail-image",
                div()
                    .absolute()
                    .left(px(ax))
                    .top(px(ay))
                    .w(px(aw))
                    .h(px(ah))
                    .child(img(ImageSource::Render(pic.clone())).size_full()),
            ));
        }
        let ink = super::viewer::crop_ink().1;
        v = v.child(
            div()
                .absolute()
                .left(px(ax))
                .top(px(ay))
                .w(px(aw))
                .h(px(ah))
                .border_1()
                .border_dashed()
                .border_color(ink),
        );
        let dpi = crate::i18n::decimal(f64::from(det.dpi), 0);
        let text = match &det.state {
            DetailState::Scanning => t!("detail-scanning", dpi = dpi),
            DetailState::Failed(e) => e.clone(),
            DetailState::Scanned { image, .. } => t!(
                "detail-label",
                dpi = dpi,
                width = image.width,
                height = image.height
            ),
        };
        v.child(
            div()
                .absolute()
                .left(px(ax))
                .top(px((ay - 22.0).max(0.0)))
                .h_flex()
                .gap_1()
                .px_1()
                .rounded(px(4.))
                .bg(gpui_kit::black().opacity(0.6))
                .text_role(TextRole::Caption, cx)
                .text_color(gpui_kit::white())
                .child(text)
                .child(tid(
                    "detail-close",
                    tool_button("detail-close", IconName::X, t!("detail-remove"))
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, cx| this.clear_detail(cx))),
                )),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{area, visible};

    fn close(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
        let d = [a.0 - b.0, a.1 - b.1, a.2 - b.2, a.3 - b.3];
        d.iter().all(|v| v.abs() < 1e-5)
    }

    #[test]
    fn a_detail_is_the_middle_of_what_shows_of_the_crop_at_most_max_across() {
        let whole = (0.0, 0.0, 1.0, 1.0);
        // Not zoomed: the crop's middle.
        let a = area((0.2, 0.2, 0.4, 0.4), whole, (0.1, 0.05)).unwrap();
        assert!(close(a, (0.35, 0.375, 0.1, 0.05)), "{a:?}");
        // Zoomed in on the crop's corner: the middle of the part on screen.
        let a = area((0.2, 0.2, 0.4, 0.4), (0.5, 0.5, 0.2, 0.2), (0.05, 0.05)).unwrap();
        assert!(close(a, (0.525, 0.525, 0.05, 0.05)), "{a:?}");
        // Smaller than the cap: all of it.
        let a = area((0.2, 0.2, 0.4, 0.4), (0.3, 0.3, 0.02, 0.03), (0.1, 0.1)).unwrap();
        assert!(close(a, (0.3, 0.3, 0.02, 0.03)), "{a:?}");
        // The crop off screen.
        assert!(area((0.0, 0.0, 0.2, 0.2), (0.5, 0.5, 0.2, 0.2), (0.1, 0.1)).is_none());
    }

    #[test]
    fn what_a_viewer_shows_of_the_image() {
        // Fitted with margins: all of it.
        let v = visible((10.0, 20.0, 100.0, 50.0), (120.0, 90.0)).unwrap();
        assert!(close(v, (0.0, 0.0, 1.0, 1.0)), "{v:?}");
        // Zoomed 4x and panned: a quarter across, from a quarter in.
        let v = visible((-100.0, -100.0, 400.0, 400.0), (100.0, 100.0)).unwrap();
        assert!(close(v, (0.25, 0.25, 0.25, 0.25)), "{v:?}");
        assert!(visible((0.0, 0.0, 0.0, 10.0), (10.0, 10.0)).is_none());
    }
}
