//! Scanner connection and the session's events: previews, scans and live data as they arrive.

use std::sync::Arc;

use flexdrum_acquisition::finish::{fit_for, size_cm};
use flexdrum_acquisition::{ScanLook, scan_details};
use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::detect;
use flexdrum_imaging::develop::FitHints;
use flexdrum_imaging::document::Flavor;
use flexdrum_imaging::workflow;
use flextight::discovery::{Discovery, ScsiSource};
use flextight::holders::Detection;
use gpui_kit::*;

use super::job_failure::{Failure, job_failed};
use super::job_plan::JobPlan;
use super::one_preview;
use super::partial_scan::{COLLECTED, Received, collected_note};
use super::{Doc, JobState, SaveState, Workspace, notifications};
use crate::clock::header_time;
use crate::doc::Kind;
use crate::session::{Event, LiveTarget};

impl Workspace {
    pub(super) fn set_devices(&mut self, found: Discovery, cx: &mut Context<Self>) {
        for e in &found.errors {
            log::warn!("finding scanners: {e}");
        }
        if self.connected.is_none() {
            self.status = match (found.candidates.len(), found.errors.first()) {
                (0, None) => "No scanner found. Use the simulator to try things out.".into(),
                (0, Some(e)) => {
                    format!("No scanner found ({e}). Use the simulator to try things out.")
                }
                (n, _) => format!("{n} scanner(s) found."),
            };
        }
        self.devices = found.candidates;
        cx.notify();
    }

    pub(super) fn find_scanners(&mut self, cx: &mut Context<Self>) {
        self.status = "Looking for scanners...".into();
        Self::discover_devices(cx);
        cx.notify();
    }

    /// Looks for scanners in the background: probing SCSI targets can take a moment.
    pub(super) fn discover_devices(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async { flextight::discover(&[&ScsiSource]) })
                .await;
            let _ = this.update(cx, |w, cx| w.set_devices(found, cx));
        })
        .detach();
    }

    // ---- scanner events -------------------------------------------------------------------

    pub(super) fn on_event(&mut self, ev: Event, cx: &mut Context<Self>) {
        // A band of a running scan redraws only what shows it: the progress readouts observing
        // the report and the live view, not `Workspace` (`scan_progress.rs`, `live.rs`).
        let band = matches!(ev, Event::Progress { .. } | Event::Rows(_));
        if band {
            self.notify_progress();
        }
        // One reading for everything this event records (the log, statistics, names, the 3F).
        let now = crate::clock::now();
        match ev {
            Event::Connected {
                name,
                serial,
                firmware,
                simulated,
                reconnected,
            } => {
                self.simulated = simulated;
                self.stats_connected(&name, &serial, &firmware, simulated, now);
                self.firmware_revision = firmware;
                if simulated {
                    self.simulator_connected();
                }
                self.status = if reconnected {
                    let failed = self.failed_jobs().len();
                    // The host's "finishing" progress, if the app waited for it.
                    self.set_progress(None, cx);
                    format!(
                        "Reconnected to {name} {serial}.{}{}",
                        collected_note(&self.collected),
                        if failed > 0 {
                            " Retry the failed jobs from the queue."
                        } else {
                            ""
                        }
                    )
                } else {
                    format!("Connected to {name} {serial}{}", self.network_note())
                };
                self.lost = None;
                self.connected = Some((name, serial));
                self.refresh_menus(cx);
            }
            Event::Disconnected { reason, watching } => {
                self.stats_disconnected(reason.as_deref(), now);
                self.last_scanner = self.connected.take().or(self.last_scanner.take());
                self.detected = None;
                self.detected_holder = None;
                self.lost = reason.is_some().then_some(watching);
                self.status = match reason {
                    Some(r) if watching => {
                        format!("Scanner connection lost. {r} Flexdrum reconnects when it is back.")
                    }
                    Some(r) => format!("Scanner connection lost. {r}"),
                    None => "Disconnected".into(),
                };
                self.notify_disconnected(cx);
                self.refresh_menus(cx);
                // A connected scanner cannot be probed; look again now that it is free.
                if !self.simulated {
                    Self::discover_devices(cx);
                }
            }
            Event::Usage(u) => self.stats.usage = Some(u),
            Event::FocusChecked(sweep) => self.focus_checked(sweep),
            Event::Detail { image, .. } => self.detail_scanned(image, cx),
            Event::Progress { fraction, message } => {
                self.set_progress(Some((fraction, message)), cx)
            }
            Event::Rows(band) => self.on_rows(band, cx),
            Event::HolderDetected { detection, frame } => {
                let what = match (detection, frame) {
                    (_, Some(f)) => {
                        self.frame = f;
                        format!("Holder: {}", f.name)
                    }
                    (Detection::Empty, _) => "No holder inserted".to_string(),
                    (Detection::Unreadable, _) => "Holder not recognized".to_string(),
                    (Detection::Code(c), None) => format!("Unknown holder code {c:04X}"),
                };
                // What to do, after FlexColor's ScannerErrors and Scanner messages.
                self.status = match (detection, frame) {
                    (_, Some(f)) => format!("Detected {}; previewing...", f.name),
                    (Detection::Empty, _) => format!(
                        "{what}. Insert a holder, or turn off holder detection to pick a frame by hand."
                    ),
                    (Detection::Unreadable, _) => format!(
                        "{what}. Carefully remove the holder, check that its code strip is clean, \
                         insert it again and preview again; or turn off holder detection to pick a \
                         frame by hand."
                    ),
                    (Detection::Code(_), None) => format!(
                        "{what}. Add it as a custom holder, or turn off holder detection to pick a \
                         frame by hand."
                    ),
                };
                self.detected = Some(what);
                self.holder_note = None;
                self.detected_holder = match (detection, frame) {
                    (Detection::Code(c), Some(f)) => Some((c, f.id)),
                    _ => None,
                };
            }
            Event::HolderChanged { message, left } => {
                let note = format!("The holder changed. {message}");
                self.status = note.clone();
                self.holder_note = Some(note);
                self.notify_holder_changed(left, cx);
            }
            Event::Preview { image, info } => {
                self.stats_preview(&info, image.width, image.height, now);
                let frame = info.frame;
                if self.film_auto {
                    self.guess_film(&image);
                }
                let details = scan_details(&info, self.settings.include_serial);
                let hints = FitHints {
                    size_cm: Some(size_cm(&image, info.plan.dpi)),
                    nominal_cm: detect::nominal_from_name(frame.name),
                    sample: None,
                };
                let start = workflow::default_setting(self.film);
                let start = self.setups.start_setting(self.film, start);
                let setting = fit_for(self.engine, start, &image, hints);
                let view = Arc::new(image.downscale(self.settings.performance.working_side()));
                let doc = workflow::document_from_scan(image, &details, setting, header_time(now));
                // One preview at a time: the new one replaces the previews before it
                // (`one_preview`), shown turned as the last of its frame was. Scans made from
                // them stay.
                let display = self.preview_display(frame.id);
                let previews: Vec<u64> = (self.docs.iter())
                    .filter(|d| d.is_preview())
                    .map(|d| d.id)
                    .collect();
                let crops: Vec<_> = (self.docs.iter())
                    .filter(|d| d.is_preview())
                    .flat_map(|d| d.crops().iter().map(move |c| (d.id, *c)))
                    .collect();
                let lost = one_preview::lost_note(one_preview::unscanned_crops(
                    &crops,
                    self.job_crops.values(),
                ));
                if !previews.is_empty() {
                    self.discard_docs(previews, cx);
                }
                let name = format!("Preview {}", frame.name);
                let id = self.alloc_doc();
                let mut d = Doc::with_view(
                    id,
                    name,
                    Kind::Preview {
                        frame,
                        crops: Vec::new(),
                        display,
                    },
                    doc,
                    view,
                );
                // The finished live frame stands in until the real render lands (no blank flash).
                if let Some(l) = self.live.take().filter(|l| l.received >= l.total) {
                    d.rendered = l.frame.map(|f| f.image);
                }
                self.docs.insert(0, d);
                self.select(Some(0), cx);
                self.status = "Preview ready. Drag on the image to add crops, then Scan.".into();
                self.read_dx(id, None, cx);
                if self.settings.batch.detect_after_preview {
                    self.detect_after_preview(0, cx);
                }
                if let Some(g) = self.film_guess.filter(|_| self.film_auto) {
                    self.status += &format!(" {}", film_auto_note(&g));
                }
                if let Some(note) = lost {
                    self.status += &format!(" {note}");
                }
            }
            Event::JobStarted { job } => {
                if let Some(q) = self.queue.iter_mut().find(|q| q.id == job) {
                    q.started = Some(std::time::Instant::now());
                }
                self.set_job(job, JobState::Scanning, now);
                // Its rows arrive from now on: room for them before they do.
                self.trim_pixels();
            }
            Event::Scanned {
                job,
                name,
                image,
                info,
            } => 'scanned: {
                let state = self.queue.iter().find(|q| q.id == job).map(|q| &q.state);
                if matches!(state, Some(JobState::Saving | JobState::Done(_))) {
                    log::info!("scan {job} arrived again from the scanner host; already saved");
                    break 'scanned;
                }
                // The network dropped during the scan and the host finished it meanwhile.
                let collected = matches!(state, Some(JobState::Failed(f)) if f.lost_on_network());
                self.end_live(LiveTarget::Job(job));
                self.stats_scanned(&info, now);
                if let Some(q) = self.queue.iter_mut().find(|q| q.id == job) {
                    if !info.calibration.reused {
                        q.warnings.push("recalibrated".into());
                    }
                    if info.focus == flextight::focus::FocusUse::NoPeak {
                        q.warnings
                            .push("autofocus found no detail: planned focus".into());
                    }
                    q.warnings.extend(info.warnings.iter().cloned());
                }
                let received = Received {
                    job,
                    name,
                    image,
                    details: scan_details(&info, self.settings.include_serial),
                    look: self.scan_look(job),
                    plan: self.job_plans.take(job).unwrap_or_default(),
                    partial: None,
                };
                self.save_received(received, now, cx);
                if collected {
                    self.collected.push(job);
                    self.status = format!("Scan {job} {COLLECTED}; saving...");
                }
            }
            Event::Partial {
                job,
                name,
                image,
                info,
                rows,
            } => self.on_partial(job, name, image, info, rows),
            Event::JobFailed { job, error } => {
                self.end_live(LiveTarget::Job(job));
                let (state, status) = job_failed(job, error);
                // The host may still hand over a scan the network cut short.
                if !matches!(&state, JobState::Failed(f) if f.lost_on_network()) {
                    self.job_plans.clear(job);
                }
                if let Some(s) = status {
                    self.status = s;
                }
                self.set_job(job, state, now);
            }
            Event::Idle => {
                self.stats_idle(now);
                self.live = None;
                self.busy = false;
                self.set_progress(None, cx);
                self.refresh_menus(cx);
                // Preview and scan: only once the asked-for preview is in.
                if let Some(from) = self.scan_after_preview.take()
                    && self
                        .docs
                        .first()
                        .is_some_and(|d| d.is_preview() && d.id >= from)
                    && self.can_scan()
                {
                    self.start_scan(cx);
                }
            }
            Event::Error { during, error } => {
                let e = error.describe(during);
                self.stats_error(during, &error, &e, now);
                self.scan_after_preview = None;
                self.live = None;
                self.busy = false;
                self.set_progress(None, cx);
                if during == crate::session::Step::CheckFocus {
                    self.focus_check = Some(super::focus_check::FocusCheck::Failed(e.clone()));
                }
                if during == crate::session::Step::Detail {
                    self.detail_failed(e.clone());
                }
                self.status = e;
                self.refresh_menus(cx);
            }
        }
        self.drain_notifications(cx);
        if !band {
            cx.notify();
        }
    }

    /// The look job `job`'s scan starts from.
    pub(super) fn scan_look(&self, job: u64) -> ScanLook {
        match self.job_look(job) {
            (Some(base), _, _) => ScanLook::Shared(base),
            (None, film, engine) => ScanLook::Own { film, engine },
        }
    }

    /// Names, develops and saves a received scan (or the partial one the user chose to keep) as
    /// a 3F, opens it and links it in the library.
    pub(super) fn save_received(
        &mut self,
        r: Received,
        now: crate::clock::Now,
        cx: &mut Context<Self>,
    ) {
        let Received {
            job,
            name,
            image,
            details,
            look,
            plan: JobPlan {
                frame: plan,
                names: known,
            },
            partial,
        } = r;
        let what = if partial.is_some() {
            "Partial scan"
        } else {
            "Scan"
        };
        let stamp = header_time(now);
        let side = self.settings.performance.working_side();
        let id = self.alloc_doc();
        if partial.is_none() && matches!(look, ScanLook::Shared(_)) {
            self.batch_scan_landed(job, id);
        }
        let dir = self.output_dir();
        let path = match self.scan_target(known, &name, plan.catalog.as_ref(), now) {
            Ok(p) => p,
            Err(e) => {
                let msg = format!("cannot write to {}: {e}", dir.display());
                self.status = format!("{what} {job}: {msg}");
                match partial {
                    Some(_) => self.partial_saved(job, Err(msg), now),
                    None => self.set_job(job, JobState::Failed(Failure::NotSaved(msg)), now),
                }
                cx.notify();
                return;
            }
        };
        if partial.is_none() {
            self.set_job(job, JobState::Saving, now);
        }
        self.status = format!("{what} {job} received, saving...");
        cx.spawn(async move |this, cx| {
            let shown = cx
                .background_executor()
                .spawn(async move {
                    // Nobody waits on it the way they wait on the next scan's live view.
                    flexdrum_pool::background(|| {
                        crate::scan_cache::land(image, &details, look, &plan, stamp, side)
                    })
                })
                .await;
            // Whether the film lay flat: one side softer than the rest warns.
            let focus_warning = shown.focus.as_ref().and_then(|f| f.soft).map(|s| {
                s.message(flexdrum_imaging::orient::Orient::of_setting(
                    &shown.doc.current(),
                ))
            });
            if let Some(w) = &focus_warning {
                log::warn!("scan {job}: {w}");
            }
            let to_save = shown.doc.clone();
            let doc_name = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or(name);
            let _ = this.update(cx, |w, cx| {
                let mut d = Doc::scan(id, doc_name, path.clone(), shown);
                d.save = SaveState::Saving;
                // Scans develop in parallel and can finish out of order; keep them in
                // the order they were scanned (ids rise with each scan).
                let i = w.docs.iter().rposition(|d| d.id < id).map_or(0, |p| p + 1);
                w.docs.insert(i, d);
                if let Some(s) = w.selected.as_mut().filter(|s| **s >= i) {
                    *s += 1;
                }
                w.ensure_render(i, cx);
                cx.notify();
            });
            let p = path.clone();
            let result = cx
                .background_executor()
                .spawn(
                    async move { flexdrum_pool::background(|| to_save.save(&p, Flavor::Flexdrum)) },
                )
                .await;
            let _ = this.update(cx, |w, cx| {
                if let Some(d) = w.docs.iter_mut().find(|d| d.id == id) {
                    d.save = match &result {
                        Ok(_) => SaveState::Saved,
                        Err(e) => SaveState::Failed(e.to_string()),
                    };
                    if result.is_ok() {
                        d.wrote(&path, Flavor::Flexdrum);
                    }
                }
                w.trim_pixels();
                if let Ok(hashes) = &result {
                    w.library_attach(id, path.clone(), now, Some(hashes.clone()), cx);
                }
                if partial.is_some() {
                    w.partial_saved(
                        job,
                        match &result {
                            Ok(_) => Ok(path.clone()),
                            Err(e) => Err(format!("not saved: {e}")),
                        },
                        now,
                    );
                } else {
                    // Before set_job, so the batch log records the focus warning too.
                    if let Some(q) = w.queue.iter_mut().find(|q| q.id == job) {
                        q.focus_warning = focus_warning.clone();
                        q.warnings.extend(focus_warning.clone());
                    }
                    w.set_job(
                        job,
                        match &result {
                            Ok(_) => JobState::Done(path.clone()),
                            Err(e) => {
                                JobState::Failed(Failure::NotSaved(format!("not saved: {e}")))
                            }
                        },
                        now,
                    );
                }
                let mut status = match result {
                    Ok(_) => format!("{what} {job} saved to {}", path.display()),
                    Err(e) => format!("{what} {job} NOT saved ({}): {e}", path.display()),
                };
                if let Some(i) = w.collected.iter().position(|&j| j == job) {
                    w.collected.remove(i);
                    status += &format!(" ({COLLECTED})");
                }
                if let Some(warn) = &focus_warning {
                    status += &format!("; {warn}");
                }
                // A holder change stays in view; the job row has the save result.
                w.status = w.holder_note.clone().unwrap_or(status);
                w.drain_notifications(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Starts a preview and scans its crops (or whole frame) as soon as it lands, for feeding
    /// holder after holder. With "Detect frames after each preview" on, the detected frames.
    pub(super) fn preview_and_scan(&mut self, cx: &mut Context<Self>) {
        if !self.can_scan() {
            return;
        }
        self.scan_after_preview = Some(self.next_doc);
        self.start_preview(cx);
    }

    pub(super) fn end_live(&mut self, target: LiveTarget) {
        if self.live.as_ref().is_some_and(|l| l.target == target) {
            self.live = None;
        }
    }

    /// The simulator's speed multiplier (0 = instant).
    pub fn sim_speed(&self) -> f32 {
        self.session.sim_speed().get()
    }

    /// Faults for the simulator to play (unplug, stall, busy, sense errors), for tests.
    pub fn sim_faults(&self) -> &flextight::sim::SimFaults {
        self.session.sim_faults()
    }

    /// Sets the simulator's speed; a running scan picks it up from its next read.
    pub fn set_sim_speed(&mut self, speed: f32, cx: &mut Context<Self>) {
        self.session.sim_speed().set(speed);
        cx.notify();
    }

    /// Turns the Auto live-effects lag step-down off (the UI test harness, for load-free runs).
    pub fn pin_fx_lag(&mut self) {
        self.fx_lag_pinned = true;
    }

    pub(super) fn set_job(&mut self, job: u64, state: JobState, now: crate::clock::Now) {
        if let Some(e) = notifications::QueueEvent::of(job, &state) {
            self.notify.push(e);
        }
        let was_open = self.queue.iter().any(|q| {
            q.id == job
                && matches!(
                    q.state,
                    JobState::Waiting | JobState::Scanning | JobState::Saving
                )
        });
        if was_open {
            self.log_job_end(job, &state, now);
        }
        if let Some(q) = self.queue.iter_mut().find(|q| q.id == job) {
            q.state = state;
        }
    }
}

/// "Film: Auto picked Color negative (orange film base)." for the status line.
pub(super) fn film_auto_note(g: &flexdrum_imaging::film_guess::FilmGuess) -> String {
    if g.sure {
        format!(
            "Film: Auto picked {} ({}).",
            crate::workspace::film_name(g.film),
            g.why
        )
    } else {
        format!(
            "Film: Auto could not tell ({}), kept {}.",
            g.why,
            crate::workspace::film_name(g.film)
        )
    }
}
