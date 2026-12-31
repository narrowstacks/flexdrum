//! The free disk space check (FlexColor checks before scanning and saving): before a scan,
//! batch or batch export, what it will write is compared with the space free on the output
//! folder's disk, with a margin (`batch::disk_margin`). Short of room, a sheet asks before it
//! starts; the Scan section's readout warns ahead of time.

use std::path::PathBuf;

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::testid::tid;
use super::{Sheet, Workspace};
use crate::batch;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::status::{Status, status_line};
use crate::widgets::{ButtonKind, ButtonSize, button};

/// What the disk space sheet holds back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::workspace) enum DiskWhat {
    Scan,
    Export,
}

/// A start held back for want of room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::workspace) struct DiskPrompt {
    pub what: DiskWhat,
    /// Bytes it will write, about.
    pub need: u64,
    /// Bytes free on that folder's disk.
    pub free: u64,
    /// The folder it writes to.
    pub dir: PathBuf,
}

#[derive(Default)]
pub(in crate::workspace) struct DiskState {
    pub prompt: Option<DiskPrompt>,
    /// The next start skips the check once (the sheet's "Anyway").
    pub anyway: bool,
}

/// Free space on the disk of `dir` when writing `need` bytes there leaves less than the margin.
fn disk_short_in(dir: &std::path::Path, need: u64) -> Option<u64> {
    let free = crate::platform::free_bytes(dir);
    batch::disk_short(need, free).and(free)
}

impl Workspace {
    /// Free space on the output folder's disk when writing `need` bytes leaves less than the
    /// margin; None when it fits or the free space cannot be read.
    pub(in crate::workspace) fn disk_short_for(&self, need: u64) -> Option<u64> {
        disk_short_in(&self.output_dir(), need)
    }

    /// False when `need` bytes do not fit on the disk of `dir` and the sheet now asks; true to go ahead (it fits,
    /// the free space is unknown, or the sheet's "Anyway" was clicked).
    pub(in crate::workspace) fn disk_room_for(
        &mut self,
        what: DiskWhat,
        dir: PathBuf,
        need: u64,
        cx: &mut Context<Self>,
    ) -> bool {
        if std::mem::take(&mut self.disk.anyway) {
            return true;
        }
        let Some(free) = disk_short_in(&dir, need) else {
            return true;
        };
        self.disk.prompt = Some(DiskPrompt {
            what,
            dir,
            need,
            free,
        });
        self.sheet = Some(Sheet::DiskSpace);
        self.tell_warning(t!(
            "status-disk-short",
            need = batch::format_bytes(need),
            free = batch::format_bytes(free)
        ));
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
        let Some(d) = &self.disk.prompt else {
            return div();
        };
        let (what, anyway) = match d.what {
            DiskWhat::Scan => ("scan", t!("disk-scan-anyway")),
            DiskWhat::Export => ("export", t!("disk-export-anyway")),
        };
        div()
            .v_flex()
            .gap_2()
            .pt_2()
            .child(status_line(
                Status::Warn,
                t!(
                    "disk-short",
                    what = what,
                    need = batch::format_bytes(d.need),
                    folder = d.dir.display().to_string(),
                    free = batch::format_bytes(d.free),
                    spare = batch::format_bytes(batch::disk_margin(d.need))
                ),
                cx,
            ))
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(t!("disk-short-help", what = what)),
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
                            .label(t!("export-cancel"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.disk.prompt = None;
                                this.status = t!("status-disk-canceled");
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
                                    Some(DiskWhat::Export) => this.queue_held_exports(cx),
                                    None => this.disk.anyway = false,
                                }
                            })),
                    )),
            )
    }
}
