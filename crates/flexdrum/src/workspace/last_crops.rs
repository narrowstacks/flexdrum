//! Use Last Crops (issue 753): the crops of the last scanned preview, offered on the next
//! preview of the same holder, as FlexColor keeps the crop set for the next holder.

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use crate::batch::Crop;
use crate::doc::Kind;
use crate::icons::IconName;
use crate::t;
use crate::theme::icon;
use crate::widgets::{ButtonKind, ButtonSize, button};

/// The crops of the last preview that the user scanned, and what it was.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct LastCrops {
    /// The preview's holder (frame) id.
    frame: i32,
    /// Its size on the film, cm.
    size_cm: (f32, f32),
    crops: Vec<Crop>,
}

impl LastCrops {
    pub(super) fn new(frame: i32, size_cm: (f32, f32), crops: Vec<Crop>) -> Self {
        Self {
            frame,
            size_cm,
            crops,
        }
    }

    /// The crops to offer on a preview: only on one of the same holder and size that has no
    /// crops (a new preview replaces the old one and starts with none).
    pub(super) fn offer(
        &self,
        frame: i32,
        size_cm: (f32, f32),
        has_crops: bool,
    ) -> Option<&[Crop]> {
        let same_size =
            (self.size_cm.0 - size_cm.0).abs() < 0.05 && (self.size_cm.1 - size_cm.1).abs() < 0.05;
        (!has_crops && frame == self.frame && same_size).then_some(self.crops.as_slice())
    }
}

impl Workspace {
    /// Scan starts: keep the crops of the preview it scans for the next holder. A preview with
    /// no crops (the whole frame) leaves the last crops as they are.
    pub(super) fn remember_last_crops(&mut self) {
        let Some(i) = self.target_preview() else {
            return;
        };
        let d = &self.docs[i];
        let Kind::Preview { frame, crops, .. } = d.kind() else {
            return;
        };
        if !crops.is_empty() {
            self.last_crops = Some(LastCrops::new(frame.id, d.size_cm(), crops.clone()));
        }
    }

    /// The last crops that the selected preview can take.
    fn last_crops_offer(&self) -> Option<Vec<Crop>> {
        let last = self.last_crops.as_ref()?;
        let d = &self.docs[self.selected?];
        let Kind::Preview { frame, crops, .. } = d.kind() else {
            return None;
        };
        last.offer(frame.id, d.size_cm(), !crops.is_empty())
            .map(<[Crop]>::to_vec)
    }

    /// Puts the last crops on the selected preview, as one undo step.
    fn use_last_crops(&mut self, cx: &mut Context<Self>) {
        let (Some(crops), Some(i)) = (self.last_crops_offer(), self.selected) else {
            return;
        };
        let count = crops.len();
        if self.docs[i].replace_crops(crops) {
            self.crop_sel = None;
            self.crop_pick.clear();
            self.status = t!("crops-used-last", count = count);
            self.refresh_menus(cx);
            cx.notify();
        }
    }

    /// The Crops section's Use Last Crops button, when the selected preview can take them.
    pub(super) fn use_last_crops_row(&self, cx: &mut Context<Self>) -> Option<Div> {
        let count = self.last_crops_offer()?.len();
        Some(
            div().h_flex().pt_1().child(tid(
                "crops-use-last",
                button(
                    "crops-use-last",
                    ButtonKind::Secondary,
                    ButtonSize::XSmall,
                    cx,
                )
                .icon(icon(IconName::Copy))
                .label(t!("crops-use-last", count = count))
                .tooltip(t!("crops-use-last-tip"))
                .on_click(cx.listener(|this, _, _, cx| this.use_last_crops(cx))),
            )),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::LastCrops;
    use crate::batch::Crop;

    #[test]
    fn last_crops_go_only_to_an_empty_preview_of_the_same_holder() {
        let last = LastCrops::new(7, (6.0, 24.0), vec![Crop::WHOLE, Crop::WHOLE]);
        assert_eq!(last.offer(7, (6.0, 24.0), false).map(<[_]>::len), Some(2));
        // A preview with crops, another holder or another size: nothing.
        assert!(last.offer(7, (6.0, 24.0), true).is_none());
        assert!(last.offer(8, (6.0, 24.0), false).is_none());
        assert!(last.offer(7, (6.0, 12.0), false).is_none());
    }
}
