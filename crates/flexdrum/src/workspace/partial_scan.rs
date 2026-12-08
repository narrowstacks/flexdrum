//! The rows a scan received before the connection was lost: kept with the failed job until the
//! user saves them as a 3F marked partial, never saved by themselves.

use std::collections::HashMap;
use std::path::PathBuf;

use flexdrum_acquisition::{ScanLook, partial_details};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::provenance::PartialScan;
use flexdrum_imaging::workflow::ScanDetails;
use flextight::scanner::ScanInfo;
use gpui_kit::*;

use super::Workspace;
use super::job_plan::JobPlan;
use crate::joblog::{self, Record, Status};

/// A scan on its way to becoming a 3F: what [`Workspace::save_received`] needs.
pub(super) struct Received {
    pub(super) job: u64,
    pub(super) name: String,
    pub(super) image: Image,
    pub(super) details: ScanDetails,
    pub(super) look: ScanLook,
    pub(super) plan: JobPlan,
    /// Set for a partial scan; it is then not the job's result, which stays failed.
    pub(super) partial: Option<PartialScan>,
}

/// The rows of a lost scan, as received.
pub(super) struct Held {
    name: String,
    image: Image,
    info: ScanInfo,
    rows: u32,
    look: ScanLook,
    plan: JobPlan,
}

pub(super) enum PartialState {
    Held(Box<Held>),
    Saving { rows: u32, planned: u32 },
    Saved { rows: u32, planned: u32 },
    Failed(String),
}

/// Failed jobs' partial scans, by job.
#[derive(Default)]
pub(super) struct Partials(HashMap<u64, PartialState>);

impl Partials {
    pub(super) fn get(&self, job: u64) -> Option<&PartialState> {
        self.0.get(&job)
    }

    /// Lets go of the partial scans of jobs no longer in the queue (retried or cleared).
    pub(super) fn keep_only(&mut self, jobs: impl Fn(u64) -> bool) {
        self.0.retain(|&id, _| jobs(id));
    }
}

/// Whether a job failed because the network to the scanner host dropped: the host finishes it
/// and hands it over when the app reconnects, so its plan is kept.
pub(super) fn lost_on_network(error: &str) -> bool {
    error.starts_with(crate::session::remote::HOST_LOST)
}

/// What the status says of a scan the host handed over on reconnecting.
pub(super) const COLLECTED: &str = "finished on the scanner host while the network was down";

/// The Reconnected status's note on the scans the host handed over; empty without any.
pub(super) fn collected_note(jobs: &[u64]) -> String {
    let list = jobs
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    match jobs.len() {
        0 => String::new(),
        1 => format!(" Scan {list} {COLLECTED}."),
        _ => format!(" Scans {list} {COLLECTED}."),
    }
}

/// "120 of 480 rows", the size of a partial scan.
fn rows_text(rows: u32, planned: u32) -> String {
    format!("{rows} of {planned} rows")
}

/// The batch log's note on the failed job that kept rows.
pub(super) fn kept_note(rows: u32, planned: u32) -> String {
    format!("{} received", rows_text(rows, planned))
}

impl PartialState {
    /// What the job's row says about it, after the failure.
    pub(super) fn line(&self) -> String {
        match self {
            PartialState::Held(h) => format!(
                "{} received, not saved",
                rows_text(h.rows, h.info.plan.lines)
            ),
            PartialState::Saving { .. } => "saving the partial scan".into(),
            PartialState::Saved { rows, planned } => {
                format!("partial scan saved ({})", rows_text(*rows, *planned))
            }
            PartialState::Failed(e) => format!("partial scan {e}"),
        }
    }

    pub(super) fn can_save(&self) -> bool {
        matches!(self, PartialState::Held(_))
    }
}

impl Workspace {
    /// The connection was lost during job `job`'s image read, after `rows` rows: they are kept
    /// with the job, with its plan, until the user saves them.
    pub(super) fn on_partial(
        &mut self,
        job: u64,
        name: String,
        image: Image,
        info: ScanInfo,
        rows: u32,
    ) {
        let planned = info.plan.lines;
        // Before the job's failure is logged, so its log line says rows were kept.
        if let Some(q) = self.queue.iter_mut().find(|q| q.id == job) {
            q.warnings.push(kept_note(rows, planned));
        }
        let held = Held {
            name,
            image,
            info,
            rows,
            look: self.scan_look(job),
            plan: self.job_plans.take(job).unwrap_or_default(),
        };
        self.partials
            .0
            .insert(job, PartialState::Held(Box::new(held)));
    }

    /// Saves job `job`'s partial scan as a 3F named like the scan, its height the rows received.
    pub(super) fn save_partial(&mut self, job: u64, cx: &mut Context<Self>) {
        let Some(PartialState::Held(h)) = self.partials.0.remove(&job) else {
            return;
        };
        let Held {
            name,
            image,
            info,
            rows,
            look,
            plan,
        } = *h;
        let planned = info.plan.lines;
        self.partials
            .0
            .insert(job, PartialState::Saving { rows, planned });
        let details = partial_details(&info, rows, self.settings.include_serial);
        let partial = details.driver.partial;
        let received = Received {
            job,
            name,
            image,
            details,
            look,
            plan,
            partial,
        };
        self.save_received(received, crate::clock::now(), cx);
        cx.notify();
    }

    /// Job `job`'s partial scan was saved to the path, or not: the row and the batch log say so.
    pub(super) fn partial_saved(
        &mut self,
        job: u64,
        result: Result<PathBuf, String>,
        now: crate::clock::Now,
    ) {
        let Some(PartialState::Saving { rows, planned }) = self.partials.get(job) else {
            return;
        };
        let (rows, planned) = (*rows, *planned);
        let Some(q) = self.queue.iter().find(|q| q.id == job) else {
            return;
        };
        let record = Record {
            time: joblog::stamp(now),
            job,
            retry_of: q.retry_of,
            name: q.name.clone(),
            frame: q.frame.clone(),
            dpi: q.job.plan.as_ref().ok().map(|p| p.dpi),
            status: match result {
                Ok(_) => Status::Saved,
                Err(_) => Status::Failed,
            },
            file: result.as_ref().ok().map(|p| p.display().to_string()),
            // Not a whole scan: it must not count toward the time estimates.
            duration_s: None,
            warnings: vec![joblog::partial_note(&rows_text(rows, planned))],
            error: result.as_ref().err().cloned(),
        };
        self.append_log(record);
        self.partials.0.insert(
            job,
            match result {
                Ok(_) => PartialState::Saved { rows, planned },
                Err(e) => PartialState::Failed(e),
            },
        );
    }

    /// The state dump's note on job `job`'s partial scan; empty without one.
    pub(super) fn partial_state(&self, job: u64) -> String {
        self.partials
            .get(job)
            .map_or(String::new(), |p| format!(" partial: {}", p.line()))
    }
}

#[cfg(test)]
mod tests {
    use super::{PartialState, kept_note};

    #[test]
    fn rows_are_counted_against_the_planned_height() {
        assert_eq!(kept_note(120, 480), "120 of 480 rows received");
        assert_eq!(
            PartialState::Saved {
                rows: 120,
                planned: 480
            }
            .line(),
            "partial scan saved (120 of 480 rows)"
        );
        assert!(
            !PartialState::Saving {
                rows: 1,
                planned: 2
            }
            .can_save()
        );
    }
}
