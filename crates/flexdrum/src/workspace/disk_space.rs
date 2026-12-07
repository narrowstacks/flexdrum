//! The free disk space check (FlexColor checks before scanning and saving): before a scan,
//! batch or batch export, what it will write is compared with the space free on the output
//! folder's disk, with a margin (`batch::disk_margin`). Short of room, a sheet asks before it
//! starts; the Scan section's readout warns ahead of time.

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::testid::tid;
use super::{Sheet, Workspace};
use crate::batch;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{ButtonKind, ButtonSize, button};

/// What the disk space sheet holds back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::workspace) enum DiskWhat {
    Scan,
    Export,
}

/// A start held back for want of room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::workspace) struct DiskPrompt {
    pub what: DiskWhat,
    /// Bytes it will write, about.
    pub need: u64,
    /// Bytes free on the output disk.
    pub free: u64,
}

#[derive(Default)]
pub(in crate::workspace) struct DiskState {
    pub prompt: Option<DiskPrompt>,
    /// The next start skips the check once (the sheet's "Anyway").
    pub anyway: bool,
}

impl Workspace {
    /// Free space on the output folder's disk when writing `need` bytes leaves less than the
    /// margin; None when it fits or the free space cannot be read.
    pub(in crate::workspace) fn disk_short_for(&self, need: u64) -> Option<u64> {
        let free = crate::platform::free_bytes(&self.output_dir());
        batch::disk_short(need, free).and(free)
    }

    /// False when `need` bytes do not fit and the sheet now asks; true to go ahead (it fits,
    /// the free space is unknown, or the sheet's "Anyway" was clicked).
    pub(in crate::workspace) fn disk_room_for(
        &mut self,
        what: DiskWhat,
        need: u64,
        cx: &mut Context<Self>,
    ) -> bool {
        if std::mem::take(&mut self.disk.anyway) {
            return true;
        }
        let Some(free) = self.disk_short_for(need) else {
            return true;
        };
        self.disk.prompt = Some(DiskPrompt { what, need, free });
        self.sheet = Some(Sheet::DiskSpace);
        self.status = format!(
            "Not enough disk space: needs about {}, {} free",
            batch::format_bytes(need),
            batch::format_bytes(free)
        );
        cx.notify();
        false
    }

    /// The disk space line of the window state, for the UI test harness.
    pub(in crate::workspace) fn disk_state(&self) -> String {
        format!(
            "disk: free={:?} prompt={:?}\n",
            crate::platform::free_bytes(&self.output_dir()),
            self.disk.prompt
        )
    }

    /// The sheet that asks before a scan or export the output disk has no room for.
    pub(in crate::workspace) fn disk_space_sheet(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let Some(d) = self.disk.prompt else {
            return div();
        };
        let (what, anyway) = match d.what {
            DiskWhat::Scan => ("This scan", "Scan Anyway"),
            DiskWhat::Export => ("This export", "Export Anyway"),
        };
        let dir = self.output_dir();
        div()
            .v_flex()
            .gap_2()
            .pt_2()
            .child(div().text_role(TextRole::Body, cx).child(format!(
                "{what} writes about {}, and the disk holding {} has {} free. That leaves less \
                 than the {} Flexdrum keeps spare; if the disk fills up, the file being \
                 written fails partway.",
                batch::format_bytes(d.need),
                dir.display(),
                batch::format_bytes(d.free),
                batch::format_bytes(batch::disk_margin(d.need))
            )))
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(
                        "Free some space, choose another output folder (Settings > Output), or \
                         scan fewer crops or at a lower resolution.",
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(tid(
                        "disk-cancel",
                        button("disk-cancel", ButtonKind::Secondary, ButtonSize::Small, cx)
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.disk.prompt = None;
                                this.status = "Canceled: not enough disk space".into();
                                this.close_sheet(window, cx);
                            })),
                    ))
                    .child(tid(
                        "disk-anyway",
                        button("disk-anyway", ButtonKind::Danger, ButtonSize::Small, cx)
                            .label(anyway)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let what = this.disk.prompt.take().map(|d| d.what);
                                this.disk.anyway = true;
                                this.close_sheet(window, cx);
                                match what {
                                    Some(DiskWhat::Scan) => this.start_scan(cx),
                                    Some(DiskWhat::Export) => this.start_batch_export(window, cx),
                                    None => this.disk.anyway = false,
                                }
                            })),
                    )),
            )
    }
}
