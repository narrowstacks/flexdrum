//! Scanner connection and the session's events: previews, scans and live data as they arrive.

use std::sync::Arc;

use flexdrum_acquisition::finish::{self, FitRequest, size_cm};
use flexdrum_acquisition::{ScanLook, scan_details};
use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::auto_rotate;
use flexdrum_imaging::document::Flavor;
use flexdrum_imaging::setups;
use flexdrum_imaging::workflow;
use flextight::holders::Detection;
use gpui_kit::*;

use super::job_failure::{Failure, job_failed};
use super::job_plan::JobPlan;
use super::one_preview;
use super::partial_scan::{Received, collected, collected_note};
use super::status::outcome;
use super::{Doc, JobState, PreviewStatus, SaveState, Workspace, notifications};
use crate::clock::header_time;
use crate::doc::Kind;
use crate::session::{Event, LiveTarget};
use crate::t;
use crate::widgets::status::Status as MarkStatus;
use flexdrum_session::Lost;

impl Workspace {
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
                model,
            } => {
                self.simulated = simulated;
                self.search.connecting = false;
                self.host_access(None);
                self.search.remote = self.on_network();
                self.search.model = model;
                // An older host sends only the name.
                let known = model.or_else(|| flextight::model::Model::from_name(&name));
                if let Some(model) = known.filter(|_| self.search.remote && !simulated)
                    && self.settings.network.note_model(model)
                {
                    self.save_settings(cx);
                }
                if let Some(mac) = self.session.host_mac().filter(|_| self.search.remote)
                    && self.settings.network.note_mac(mac)
                {
                    self.save_settings(cx);
                }
                self.stats_connected(&name, &serial, &firmware, simulated, now);
                self.firmware_revision = firmware;
                let name = super::scanner_models::scanner_name(name, model);
                if simulated {
                    self.simulator_connected();
                }
                self.status = if reconnected {
                    let failed = self.failed_jobs().len();
                    // The host's "finishing" progress, if the app waited for it.
                    self.set_progress(None, cx);
                    let mut s = t!(
                        "scanner-reconnected",
                        name = name.as_str(),
                        serial = serial.as_str()
                    );
                    s += &collected_note(&self.collected);
                    if failed > 0 {
                        s += &t!("scanner-retry-failed");
                    }
                    s
                } else {
                    t!(
                        "scanner-connected",
                        name = name.as_str(),
                        serial = serial.as_str()
                    ) + &self.network_note()
                };
                // The firmware that an older scanner takes while it connects.
                self.set_progress(None, cx);
                self.lost = None;
                self.connected = Some((name, serial));
                if !simulated {
                    self.use_scanner(self.model(), cx);
                }
                self.follow_model();
                self.mark_status(MarkStatus::Ok);
                self.host_firmware_needed();
                if let Some(note) = self.take_unsaved_note() {
                    if !self.status.ends_with('.') {
                        self.status.push('.');
                    }
                    self.status += &note;
                    self.mark_status(MarkStatus::Warn);
                }
                self.refresh_menus(cx);
            }
            Event::Disconnected {
                reason,
                watching,
                lost,
            } => {
                // The app's own words when the session sent them as values. A failed scan is
                // named as the queue names it, not by its job number (issue 735).
                let reason = lost
                    .as_ref()
                    .map(|l| match l {
                        Lost::Scan { job, error } => t!(
                            "job-failed",
                            scan = self.job_label(*job),
                            error = super::job_failure::full_sentence(error)
                        ),
                        l => crate::labels::lost(l),
                    })
                    .or(reason);
                self.stats_disconnected(reason.as_deref(), now);
                self.search.connecting = false;
                self.last_scanner = self.connected.take().or(self.last_scanner.take());
                self.detected = None;
                self.detected_holder = None;
                // The holder list belongs to the pill, which goes with the scanner unless a
                // preview keeps it.
                if !self.scan_settings_known() {
                    self.holder_open = false;
                }
                self.lost = reason.is_some().then_some(watching);
                self.status = match reason {
                    Some(r) if watching => t!("scanner-lost-watching", reason = r),
                    Some(r) => t!("scanner-lost", reason = r),
                    None => t!("scanner-disconnected"),
                };
                if self.lost.is_some() {
                    self.mark_status(MarkStatus::Error);
                }
                self.notify_disconnected(cx);
                self.refresh_menus(cx);
                // A connected scanner cannot be probed; look again now that it is free.
                if !self.simulated {
                    self.discover_devices(None, cx);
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
                        t!("holder-detected", name = f.name)
                    }
                    (Detection::Empty, _) => t!("holder-empty"),
                    (Detection::Unreadable, _) => t!("holder-unreadable"),
                    (Detection::Code(c), None) => {
                        let code = format!("{c:04X}");
                        t!("holder-unknown-code", code = code)
                    }
                };
                // What to do, after FlexColor's ScannerErrors and Scanner messages.
                self.status = match (detection, frame) {
                    (_, Some(f)) => t!("holder-previewing", name = f.name),
                    (Detection::Empty, _) => t!("holder-empty-hint", what = what.as_str()),
                    (Detection::Unreadable, _) => {
                        t!("holder-unreadable-hint", what = what.as_str())
                    }
                    (Detection::Code(_), None) => {
                        t!("holder-unknown-hint", what = what.as_str())
                    }
                };
                if frame.is_none() {
                    self.mark_status(MarkStatus::Warn);
                }
                self.detected = Some(super::holder_popover::HolderRead {
                    text: what,
                    found: frame.is_some(),
                });
                self.holder_note = None;
                self.detected_holder = match (detection, frame) {
                    (Detection::Code(c), Some(f)) => Some((c, f.id)),
                    _ => None,
                };
            }
            Event::HolderChanged {
                message,
                left,
                mismatch,
            } => {
                let message = mismatch
                    .as_ref()
                    .map(crate::labels::holder_mismatch)
                    .unwrap_or(message);
                let note = t!("holder-changed", message = message.as_str());
                self.tell_warning(note.clone());
                self.holder_note = Some(note);
                self.notify_holder_changed(left, cx);
            }
            Event::Preview { image, info } => {
                self.stats_preview(&info, image.width, image.height, now);
                let frame = info.frame;
                self.follow_default_engine();
                if self.film_auto {
                    self.guess_film(&image);
                }
                let details = scan_details(&info, self.settings.include_serial);
                let setup = self.start_setup(self.film, self.roll_ui.stock());
                let cm = Some(size_cm(&image, info.plan.dpi));
                let req = FitRequest::auto(self.engine);
                // Fitted on the view, as scans are and as Auto does: Auto then changes nothing.
                let view = Arc::new(image.downscale(self.settings.performance.working_side()));
                let setting = setups::start(setup.as_deref(), self.film, self.engine, |s| {
                    finish::fit(s.clone(), &view, cm, Some(frame.name), req)
                        .map_or(s, |f| f.setting)
                });
                let doc = workflow::document_from_scan(image, &details, setting, header_time(now));
                // One preview at a time: the new one replaces the previews before it
                // (`one_preview`), shown turned as the last of its frame was. Scans made from
                // them stay.
                let (display, view_turns) = self.preview_display(&frame);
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
                // Outside Scan the picture being edited stays selected (unless it was the old
                // preview, which the new one replaces).
                let keep = (self.mode() != super::Mode::Scan)
                    .then(|| self.selected.map(|i| self.docs[i].id))
                    .flatten()
                    .filter(|id| !previews.contains(id));
                if !previews.is_empty() {
                    self.discard_docs(previews, cx);
                }
                let name = t!("doc-preview-name", frame = frame.name);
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
                d.set_view_turns(view_turns);
                // The finished live frame stands in until the real render lands (no blank flash).
                if let Some(l) = self.live.take().filter(|l| l.received >= l.total) {
                    d.rendered = l.frame.map(|f| f.image);
                }
                self.docs.insert(0, d);
                match keep.and_then(|k| self.docs.iter().position(|d| d.id == k)) {
                    // The same document, one place on: no new selection, nothing to redo.
                    Some(i) => {
                        self.selected = Some(i);
                        // The panel shows this picture, not what the preview started with.
                        let s = self.docs[i].setting();
                        self.engine = flexdrum_imaging::develop::engine(&s);
                        self.film = flexdrum_imaging::develop::film(&s);
                    }
                    None => {
                        // A scan on its way from the Library still shows when it is there.
                        let coming = self.library.next;
                        self.select(Some(0), cx);
                        self.library.next = coming;
                    }
                }
                self.tell_for(t!("status-preview-ready"), super::Mode::Scan);
                // Until something else takes the line, it follows the crops (issue 714). Notes
                // added after it (film guess, lost connection, DX code) stay.
                self.preview_status = Some(PreviewStatus {
                    base: self.status.clone(),
                });
                self.read_dx(id, None, cx);
                if self.settings.batch.detect_after_preview {
                    self.detect_after_preview(0, cx);
                }
                if let Some(g) = self.film_guess.filter(|_| self.film_auto) {
                    self.status += &format!(" {}", film_auto_note(&g));
                }
                if let Some(note) = lost {
                    self.status += &format!(" {note}");
                    self.mark_status(MarkStatus::Warn);
                }
            }
            Event::JobStarted { job } => {
                if let Some(q) = self.queue.iter_mut().find(|q| q.id == job) {
                    q.started = Some(std::time::Instant::now());
                }
                self.set_job(job, JobState::Scanning, now);
                // Its rows arrive from now on: room for them before they do.
                self.trim_pixels(cx);
            }
            // The session's link to a scanner host keeps it (for a partial scan, #307).
            Event::JobScanning { .. } => {}
            Event::Scanned {
                job,
                name,
                image,
                info,
            } => 'scanned: {
                let state = self.queue.iter().find(|q| q.id == job).map(|q| &q.state);
                // One that could not be saved is open, or the user closed it.
                if matches!(
                    state,
                    Some(
                        JobState::Saving
                            | JobState::Done(_)
                            | JobState::Failed(Failure::NotSaved(_))
                    )
                ) {
                    log::info!("scan {job} arrived again from the scanner host; already here");
                    break 'scanned;
                }
                // The network dropped during the scan and the host finished it meanwhile.
                let collected = matches!(state, Some(JobState::Failed(f)) if f.lost_on_network());
                if collected {
                    // The rows kept when the connection was lost are no longer needed.
                    self.partials.forget(job);
                }
                self.end_live(LiveTarget::Job(job));
                self.stats_scanned(&info, now);
                if let Some(q) = self.queue.iter_mut().find(|q| q.id == job) {
                    if !info.calibration.reused {
                        q.warnings.push(t!("job-warning-recalibrated"));
                    }
                    if info.focus == flextight::focus::FocusUse::NoPeak {
                        q.warnings.push(t!("job-warning-no-focus-peak"));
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
                    self.status = t!(
                        "scan-collected-saving",
                        job = job,
                        collected = super::partial_scan::collected()
                    );
                }
            }
            Event::Partial {
                job,
                name,
                image,
                info,
                rows,
            } => self.on_partial(job, name, image, info, rows, cx),
            Event::JobFailed { job, error } => {
                self.end_live(LiveTarget::Job(job));
                let (state, status) = job_failed(&self.job_label(job), error);
                // The host may still hand over a scan the network cut short.
                if !matches!(&state, JobState::Failed(f) if f.lost_on_network()) {
                    self.job_plans.clear(job);
                }
                if let Some(s) = status {
                    self.status = s;
                    if matches!(state, JobState::Failed(_)) {
                        self.mark_status(MarkStatus::Error);
                    }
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
            Event::HostFirmware(f) => self.host_firmware(f),
            // Sending the firmware fails apart from the scanner's work: it leaves that alone.
            Event::Error {
                during: crate::session::Step::SendFirmware,
                error,
            } => {
                let e = crate::labels::step_error(crate::session::Step::SendFirmware, &error);
                self.send_firmware_failed(e);
            }
            Event::Error {
                error: crate::session::StepError::Incompatible(m),
                ..
            } => {
                self.search.connecting = false;
                self.host_access(Some(&crate::session::StepError::Incompatible(m.clone())));
                self.live = None;
                self.busy = false;
                self.set_progress(None, cx);
                self.host_incompatible(m);
                self.refresh_menus(cx);
            }
            Event::Error { during, error } => {
                let e = crate::labels::step_error(during, &error);
                self.stats_error(during, &error, &e, now);
                self.search.connecting = false;
                if during == crate::session::Step::Connect {
                    self.host_access(Some(&error));
                }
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
                self.tell_failed(e);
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
            (Some(base), _, _) => {
                let single = (self.queue.iter()).any(|q| q.id == job && q.again.single);
                ScanLook::of_preview(base, single)
            }
            (None, film, engine) => ScanLook::Own {
                film,
                engine,
                setup: self.job_setup(job),
            },
        }
    }

    /// Names, develops and saves a received scan (or the partial one the user chose to keep) as
    /// a 3F, opens it and links it in the library. Without a place in the output folder (its
    /// drive was unplugged) it still opens, as a scan that could not be saved.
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
        let what = if partial.is_some() { "partial" } else { "scan" };
        let stamp = header_time(now);
        let side = self.settings.performance.working_side();
        let id = self.alloc_doc();
        if partial.is_none() && matches!(look, ScanLook::Shared(_)) {
            self.batch_scan_landed(job, id);
        }
        let dir = self.output_dir();
        let target = self
            .scan_target(known, &name, plan.catalog.as_ref(), now)
            .map_err(|e| {
                t!(
                    "scan-cannot-write",
                    dir = dir.display().to_string(),
                    error = e.to_string()
                )
            });
        if partial.is_none() {
            self.set_job(job, JobState::Saving, now);
        }
        // The next scans of the batch could not be saved either, and each would stay in memory.
        let skipped = if target.is_err() && partial.is_none() {
            self.skip_waiting_jobs()
        } else {
            Vec::new()
        };
        self.status = t!("scan-received", what = what, job = job);
        let hold = self.task_hold();
        let upright = partial.is_none() && self.turns_new_scans();
        cx.spawn(async move |this, cx| {
            let (shown, turned) = cx
                .background_executor()
                .spawn(async move {
                    // Nobody waits on it the way they wait on the next scan's live view.
                    flexdrum_pool::background(|| {
                        let mut shown =
                            crate::scan_cache::land(image, &details, look, &plan, stamp, side);
                        let turned = upright
                            .then(|| auto_rotate::turn_upright(&mut shown.doc, &shown.view))
                            .transpose();
                        (shown, turned.map(Option::flatten))
                    })
                })
                .await;
            if let Some(rx) = hold {
                let _ = rx.recv().await;
            }
            // Whether the film lay flat: one side softer than the rest warns.
            let focus_warning = shown.focus.as_ref().and_then(|f| f.soft).map(|s| {
                s.message(flexdrum_imaging::orient::Orient::of_setting(
                    &shown.doc.current(),
                ))
            });
            if let Some(w) = &focus_warning {
                log::warn!("scan {job}: {w}");
            }
            // Without the network the scan stays as it was scanned.
            let (turned, not_turned) = match turned {
                Ok(t) => (t, None),
                Err(e) => {
                    log::warn!("scan {job}: automatic rotation: {e}");
                    (None, Some(super::auto_rotate::failure(&e)))
                }
            };
            let to_save = shown.doc.clone();
            let path = target.as_ref().ok().cloned();
            let doc_name = path
                .as_ref()
                .and_then(|p| p.file_stem())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or(name);
            let _ = this.update(cx, |w, cx| {
                let mut d = Doc::scan(id, doc_name, path, shown);
                d.save = SaveState::Saving;
                if let Some(turns) = turned {
                    d.set_auto_turned(turns);
                }
                // Scans develop in parallel and can finish out of order; keep them in
                // the order they were scanned (ids rise with each scan).
                let i = w.docs.iter().rposition(|d| d.id < id).map_or(0, |p| p + 1);
                // A strip scrolled to its end follows the new scan; one scrolled back stays.
                let follow =
                    i == w.docs.len() && super::filmstrip::strip_at_end(&w.filmstrip_scroll);
                w.docs.insert(i, d);
                if follow {
                    let previews = w.docs.iter().map(|d| d.is_preview());
                    if let Some(child) = super::filmstrip::strip_child(previews, i) {
                        w.filmstrip_scroll.scroll_to_item(child);
                    }
                }
                if let Some(s) = w.selected.as_mut().filter(|s| **s >= i) {
                    *s += 1;
                }
                w.ensure_render(i, cx);
                cx.notify();
            });
            // Where it was saved and the file's hashes, or why not: for the job, then for the
            // status line.
            let result = match target {
                Ok(path) => {
                    let p = path.clone();
                    let saved = cx
                        .background_executor()
                        .spawn(async move {
                            flexdrum_pool::background(|| to_save.save(&p, Flavor::Flexdrum))
                        })
                        .await;
                    match saved {
                        Ok(hashes) => Ok((path, hashes)),
                        Err(e) => Err((
                            t!("scan-not-saved", error = e.to_string()),
                            t!(
                                "scan-save-failed",
                                what = what,
                                job = job,
                                path = path.display().to_string(),
                                error = e.to_string()
                            ),
                        )),
                    }
                }
                Err(msg) => {
                    let status = t!(
                        "scan-status",
                        what = what,
                        job = job,
                        message = msg.as_str()
                    );
                    Err((msg, status))
                }
            };
            let _ = this.update(cx, |w, cx| {
                if let Some(d) = w.docs.iter_mut().find(|d| d.id == id) {
                    match &result {
                        Ok((path, _)) => {
                            d.save = SaveState::Saved;
                            d.wrote(path, Flavor::Flexdrum);
                        }
                        Err((msg, _)) => d.save_failed(msg.clone()),
                    }
                }
                w.trim_pixels(cx);
                if let Ok((path, hashes)) = &result {
                    w.library_attach(id, path.clone(), now, Some(hashes.clone()), cx);
                }
                if partial.is_some() {
                    w.partial_saved(
                        job,
                        match &result {
                            Ok((path, _)) => Ok(path.clone()),
                            Err((msg, _)) => Err(msg.clone()),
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
                            Ok((path, _)) => JobState::Done(path.clone()),
                            Err((msg, _)) => JobState::Failed(Failure::NotSaved(msg.clone())),
                        },
                        now,
                    );
                }
                let stopped = (w.queue.iter())
                    .filter(|q| skipped.contains(&q.id))
                    .filter(|q| matches!(q.state, JobState::Waiting | JobState::Removed))
                    .count();
                // A part of a scan, one that was not turned or one with doubtful focus is saved,
                // but not as the user asked.
                let doubtful = partial.is_some() || not_turned.is_some() || focus_warning.is_some();
                let mark = match &result {
                    _ if w.holder_note.is_some() => MarkStatus::Warn,
                    Ok(_) if doubtful => MarkStatus::Warn,
                    result => outcome(result),
                };
                let mut status = match result {
                    Ok((path, _)) => t!(
                        "scan-saved",
                        what = what,
                        job = job,
                        path = path.display().to_string()
                    ),
                    Err((_, status)) if stopped > 0 => {
                        status + ". " + &t!("scan-batch-stopped", count = stopped)
                    }
                    Err((_, status)) => status,
                };
                if let Some(i) = w.collected.iter().position(|&j| j == job) {
                    w.collected.remove(i);
                    status += &t!("scan-collected-note", collected = collected());
                }
                if turned.is_some() {
                    status += &t!("scan-turned-note");
                }
                if let Some(why) = &not_turned {
                    status += &format!("; {why}");
                }
                if let Some(warn) = &focus_warning {
                    status += &format!("; {warn}");
                }
                // A holder change stays in view; the job row has the save result.
                w.status = w.holder_note.clone().unwrap_or(status);
                w.mark_status(mark);
                w.drain_notifications(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Starts a preview and scans its crops (or whole frame) as soon as it lands, for feeding
    /// holder after holder. With "Detect frames after each preview" on, the detected frames;
    /// if detection finds none or is not sure, nothing (`detect_after_preview`).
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

    /// Treats the machine as ARM, as Apple silicon, whatever it is (the UI test harness: the
    /// scripts are written for it, and Auto effects quality follows the CPU).
    pub fn pin_arm(&mut self) {
        self.machine.arm = true;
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
    let film = crate::workspace::film_name(g.film);
    if g.sure {
        t!(
            "status-film-auto-picked",
            film = film,
            why = crate::labels::film_clue(g.why)
        )
    } else {
        t!(
            "status-film-auto-unsure",
            film = film,
            why = crate::labels::film_clue(g.why)
        )
    }
}
