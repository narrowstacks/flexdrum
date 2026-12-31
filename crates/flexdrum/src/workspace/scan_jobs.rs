//! Scanning: the target preview, resolution, planned jobs, starting and canceling scans and
//! the queue.

use flextight::firmware::Kit;
use flextight::frames::Frame;
use flextight::optics;
use gpui_kit::*;

use super::job_plan::BatchDefaults;
use super::{JobState, QueueItem, Workspace};
use crate::batch::{self, Crop, CropLook, Resolution};
use crate::doc::Kind;
use crate::session::{Command, ScanJob};
use crate::t;
use flexdrum_imaging::develop::{EngineKind, Film};
use flexdrum_imaging::settings::ImageSetting;

impl Workspace {
    // ---- scanning ------------------------------------------------------------------------

    /// The preview that Scan works from: the selected one if it shows the chosen frame, otherwise
    /// the newest preview of that frame. A frame has another size on another model, and a preview
    /// from there does not fit.
    pub(super) fn target_preview(&self) -> Option<usize> {
        let size = |f: &Frame| (f.id, f.width_mode1, f.height, f.aux[1]);
        let cur = size(&self.frame);
        let shows = |i: usize| matches!(self.docs[i].kind(), Kind::Preview { frame, .. } if size(frame) == cur);
        self.selected
            .filter(|&i| shows(i))
            .or_else(|| (0..self.docs.len()).find(|&i| shows(i)))
    }

    pub(super) fn scan_label(&self) -> String {
        let mut crops = self
            .target_preview()
            .map_or(0, |i| self.docs[i].crops().len());
        // After a batch, the crops Scan still has to scan, as the Scan button says (issue 736).
        if crops > 0 && (self.queue_has_done() || !self.picked_crops().is_empty()) {
            crops = self.scan_jobs().len();
        }
        match crops {
            0 => crate::t!("scan-whole-frame", frame = self.frame.name),
            n => crate::t!("scan-crops", count = n),
        }
    }

    /// dpi of the selected frame's whole field at take 1: what Native scans at without zoom.
    pub(super) fn native_dpi(&self) -> f32 {
        optics::native_dpi(self.model(), self.frame.width_mode1)
    }

    pub(crate) fn set_resolution(&mut self, r: Resolution, cx: &mut Context<Self>) {
        self.resolution = r;
        self.resolution_note = None;
        cx.notify();
    }

    pub(crate) fn set_zoom(&mut self, on: bool, cx: &mut Context<Self>) {
        self.zoom = on;
        if on {
            self.resolution_note = None;
        }
        self.keep_resolution_offered();
        cx.notify();
    }

    /// Puts the resolution back to Native when the control no longer offers it (zoom off, or a
    /// holder whose native dpi is higher), with a note saying so: a selected value is never
    /// hidden.
    pub(super) fn keep_resolution_offered(&mut self) {
        let native = self.native_dpi();
        let r = batch::offered_resolution(
            self.resolution,
            native,
            self.zooms(),
            self.model().max_dpi(),
        );
        if r == self.resolution {
            return;
        }
        if let Resolution::Dpi(d) = self.resolution
            && d > native + 1.0
        {
            let (dpi, native) = (
                crate::i18n::decimal(f64::from(d), 0),
                crate::i18n::decimal(f64::from(native), 0),
            );
            self.resolution_note = Some(crate::t!("scan-needs-zoom", dpi = dpi, native = native));
        }
        self.resolution = r;
    }

    /// Why a scanner action is not available now, for its tooltip (issue 713), or None when it
    /// is. `needs_preview`: the action works on a preview (Check focus, Scan detail).
    pub(super) fn scan_unavailable(&self, needs_preview: bool) -> Option<String> {
        if self.connected.is_none() {
            Some(crate::t!("scan-unavailable-no-scanner"))
        } else if self.busy {
            Some(crate::t!("scan-unavailable-busy"))
        } else if !(self.firmware_usable()) {
            // A scanner host keeps its own firmware: say what gets it there.
            let host_refuses = self.fw.host.as_ref().is_some_and(|h| !h.accepts);
            Some(if !self.session.is_remote() {
                crate::t!("scan-unavailable-firmware")
            } else if host_refuses {
                crate::t!("scan-unavailable-host-firmware-refused")
            } else if self.fw.set(Kit::of(self.firmware_model())).is_some() {
                crate::t!("scan-unavailable-host-firmware-send")
            } else {
                crate::t!("scan-unavailable-host-firmware")
            })
        } else if needs_preview && self.target_preview().is_none() {
            Some(crate::t!("scan-unavailable-no-preview"))
        } else {
            None
        }
    }

    pub(super) fn can_scan(&self) -> bool {
        self.connected.is_some() && !self.busy && (self.firmware_usable())
    }

    /// The crops a scan would make: the target preview's, or its whole frame (turned as the
    /// preview is shown) when it has none. With the preview's document id.
    pub(super) fn batch_crops(&self) -> Option<(u64, Vec<Crop>)> {
        let i = self.target_preview()?;
        let d = &self.docs[i];
        let crops = d.crops().to_vec();
        Some((
            d.id,
            if crops.is_empty() {
                vec![Crop {
                    orient: d.output_orientation(),
                    ..Crop::WHOLE
                }]
            } else {
                crops
            },
        ))
    }

    /// Planned scans for the target preview's crops (or the whole frame without crops).
    pub(super) fn jobs(&self) -> Vec<batch::PlannedJob> {
        self.jobs_at(crate::clock::now())
    }

    /// [`Workspace::jobs`], named at `now`.
    pub(super) fn jobs_at(&self, now: crate::clock::Now) -> Vec<batch::PlannedJob> {
        let (crops, size) = match (self.batch_crops(), self.target_preview()) {
            (Some((_, crops)), Some(i)) => (crops, Some(self.docs[i].size_cm())),
            _ => (Vec::new(), None),
        };
        let opts = self.scan_options();
        let mut jobs = batch::plan_batch(
            self.frame,
            size,
            &crops,
            &opts,
            &self.calibration(),
            |_, _, _| String::new(),
        );
        if self.autofocuses() {
            let preview = self
                .target_preview()
                .map(|i| (self.docs[i].view(), self.docs[i].size_cm()));
            self.focus_lines.borrow_mut().autofocus(&mut jobs, preview);
        }
        self.name_jobs(&mut jobs, None, now);
        jobs
    }

    /// The target preview's view image and size in cm, which autofocus picks each crop's
    /// sweep line from.
    pub(super) fn focus_preview(&self) -> Option<(&flexdrum_imaging::image::Image, (f32, f32))> {
        let d = &self.docs[self.target_preview()?];
        Some((&**d.view(), d.size_cm()))
    }

    pub(super) fn start_preview(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.preview_frame(self.detects_holder(), cx);
    }

    /// Previews the chosen frame; with `detect`, the scanner's holder decides instead.
    pub(super) fn preview_frame(&mut self, detect: bool, cx: &mut Context<Self>) {
        self.busy = true;
        if !detect {
            // A by-hand pick: the last holder reading no longer describes what is previewed.
            self.detected = None;
            self.detected_holder = None;
        }
        let custom = detect.then(|| {
            let store = &self.profiles.read(cx).store;
            store
                .holders
                .iter()
                .filter_map(|h| Some((h.code?, h.overview_frame()?)))
                .collect::<Vec<_>>()
        });
        self.stats_preview_started();
        self.session.send(Command::Preview {
            frame: self.frame,
            detect: custom,
        });
        self.status = if detect {
            t!("scan-reading-holder")
        } else {
            t!("scan-previewing", frame = self.frame.name)
        };
        self.refresh_menus(cx);
        cx.notify();
    }

    /// The setting, film type and conversion job `job`'s scan starts with: its batch's, or its
    /// crop's own (`CropLook`), then without the preview's setting, which is for another look.
    pub(super) fn job_look(&self, job: u64) -> (Option<ImageSetting>, Film, EngineKind) {
        let look = self
            .job_crops
            .get(&job)
            .map_or(CropLook::BATCH, |(_, c)| c.look);
        let defaults = self.job_defaults(job).unwrap_or_else(|| BatchDefaults {
            setting: self.batch_setting.clone(),
            film: self.batch_film,
            engine: self.batch_engine,
        });
        defaults.resolve(look)
    }

    pub(super) fn start_scan(&mut self, cx: &mut Context<Self>) {
        let target = self.batch_crops();
        let now = crate::clock::now();
        let out = self.output_format();
        // The crops already scanned with these settings stay out, unless all of them are
        // (issue 736); each job keeps its index among all the crops.
        let start = super::batch_start::plan(
            self.to_scan(self.jobs_at(now)),
            |(_, job)| self.skip_existing(job),
            |(_, job)| job.estimate(out).map(|e| e.bytes_3f),
        );
        let (what, dir) = (super::disk_space::DiskWhat::Scan, self.output_dir());
        if !self.disk_room_for(what, dir, start.bytes_needed, cx) {
            return;
        }
        let planned: Vec<(usize, batch::PlannedJob)> = start
            .run
            .into_iter()
            .map(|(_, crop_job)| crop_job)
            .collect();
        let skipped = start.skipped;
        // The picked crops are queued: the next Scan starts from all crops again (issue 787).
        self.crop_pick.clear();
        if !planned.is_empty() {
            self.remember_last_crops();
        }
        let first_job = self.next_job;
        self.batch_setting = self.target_preview().map(|i| self.docs[i].setting());
        self.batch_film = self.film;
        self.batch_engine = self.engine;
        let roll_note = (!planned.is_empty())
            .then(|| {
                let sizes = planned
                    .iter()
                    .map(|(_, j)| (j.request.crop_width, j.request.crop_height));
                self.roll_for_batch(self.batch_film, sizes.collect::<Vec<_>>(), cx)
            })
            .flatten();
        // A crop that failed before and is scanned now: its failed job goes, as Retry takes
        // the old job away, so the queue does not count it as failed or offer to retry it.
        if let Some((doc, crops)) = &target {
            let now_scanned: Vec<_> = planned
                .iter()
                .filter_map(|(n, _)| crops.get(*n).map(|c| (*doc, *c)))
                .collect();
            let gone: Vec<u64> = self
                .queue
                .iter()
                .filter(|q| matches!(q.state, JobState::Failed(_)))
                .filter(|q| {
                    self.job_crops
                        .get(&q.id)
                        .is_some_and(|dc| now_scanned.contains(dc))
                })
                .map(|q| q.id)
                .collect();
            self.queue.retain(|q| !gone.contains(&q.id));
            for id in gone {
                self.job_crops.remove(&id);
                self.job_plans.clear(id);
            }
        }
        // Among several crops, the preview's fit may be for another one (Auto fits the selected).
        let only_crop = target.as_ref().is_none_or(|(_, crops)| crops.len() <= 1);
        let single = planned.len() == 1 && only_crop && !self.settings.batch.fit_each_scan_alone;
        let jobs: Vec<ScanJob> = planned
            .into_iter()
            .map(|(n, job)| {
                let id = self.next_job;
                if let Some((doc, crops)) = &target
                    && let Some(c) = crops.get(n)
                {
                    self.job_crops.insert(id, (*doc, *c));
                }
                self.job_plans.insert_crop(id, job.orient, job.skew);
                self.roll_for_job(id);
                self.remember_job_name(id, n + 1, &job, now);
                self.next_job += 1;
                let scan = ScanJob {
                    id,
                    name: job.name.clone(),
                    request: job.request.clone(),
                    holder: self.holder_for_job(),
                    check_holder: false,
                };
                self.queue.push(QueueItem {
                    id,
                    name: job.name.clone(),
                    job,
                    frame: self.frame.name.to_string(),
                    state: JobState::Waiting,
                    focus_warning: None,
                    started: None,
                    took: None,
                    ended: None,
                    warnings: Vec::new(),
                    retry_of: None,
                    again: self.again_for(id, single),
                });
                scan
            })
            .collect();
        let status = super::batch_start::status(jobs.len(), skipped, roll_note.as_deref());
        self.begin_batch_roll(jobs.iter().map(|j| j.id));
        self.launch_batch(first_job, jobs, cx);
        self.status = status;
        cx.notify();
    }

    pub(super) fn cancel(&mut self, cx: &mut Context<Self>) {
        self.put_mark_back();
        if self.sheet.is_none() && self.end_bend(cx) {
            return;
        }
        // An open sheet or crop goes first: Esc there during a scan must not cancel the scan.
        if self.gesture.take().is_some()
            || self.sheet.take().is_some()
            || self.close_survey(cx)
            || (self.in_library() && self.close_stack(cx))
            || (!self.busy && self.focus_check.take().is_some())
            || (!self.busy && self.detail.take().is_some())
        {
        } else if self.cropping() {
            self.end_cropping(cx);
        } else if self.busy {
            self.session.cancel();
            self.status = t!("scan-canceling");
        } else if self.crop_sel.take().is_none() && self.sheet.take().is_none() {
            self.close_compare(cx);
        }
        cx.notify();
    }

    pub(super) fn remove_job(&mut self, job: u64, cx: &mut Context<Self>) {
        self.session.skip(job);
        self.job_plans.clear(job);
        self.set_job(job, JobState::Removed, crate::clock::now());
        self.drain_notifications(cx);
        cx.notify();
    }

    /// Has the session skip the jobs that the scanner has not started; it reports each as
    /// removed, and their crops stay ready to scan. Gives their ids: the scanner can have
    /// started the first one already.
    pub(super) fn skip_waiting_jobs(&self) -> Vec<u64> {
        let waiting: Vec<u64> = (self.queue.iter())
            .filter(|q| matches!(q.state, JobState::Waiting))
            .map(|q| q.id)
            .collect();
        for &job in &waiting {
            self.session.skip(job);
        }
        waiting
    }

    pub(super) fn clear_finished_jobs(&mut self, cx: &mut Context<Self>) {
        self.clear_finished_exports();
        self.queue.retain(|q| {
            matches!(
                q.state,
                JobState::Waiting | JobState::Scanning | JobState::Saving
            )
        });
        let queue = &self.queue;
        self.partials
            .keep_only(|id| queue.iter().any(|q| q.id == id));
        self.refresh_badge();
        cx.notify();
    }
}
