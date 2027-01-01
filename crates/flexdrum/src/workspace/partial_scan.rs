//! The rows a scan received before the connection was lost: kept with the failed job until the
//! user saves them as a 3F marked partial, never saved by themselves. Past a memory bound they
//! wait in a spill file, as the scanner host keeps scans (see [`crate::session::spill`]).

use std::collections::{HashMap, HashSet};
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
use crate::session::spill::{self, HeldImage, Spill};
use crate::t;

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

/// A lost scan: what saving its rows needs besides the rows.
struct Lost {
    name: String,
    info: ScanInfo,
    rows: u32,
    look: ScanLook,
    plan: JobPlan,
}

/// The rows of a lost scan, as received.
pub(super) struct Held {
    image: HeldImage,
    lost: Lost,
}

pub(super) enum PartialState {
    Held(Box<Held>),
    Saving { rows: u32, planned: u32 },
    Saved { rows: u32, planned: u32 },
    Failed(String),
}

/// Failed jobs' partial scans, by job, and where their rows go past the memory bound.
pub(super) struct Partials {
    states: HashMap<u64, PartialState>,
    /// Jobs whose rows are on their way to a 3F, also once the job has left the queue.
    saving: HashSet<u64>,
    spill: Spill,
}

impl Partials {
    /// The app's partial scans, their rows in memory up to `bound` bytes (the memory budget's)
    /// and spilled past it to the cache folder's spill folder; stale spill files there are
    /// deleted.
    pub(super) fn new(bound: usize) -> Partials {
        let dir = flexdrum_library::ConfigDir::resolve().spill();
        Partials::spilling_to(Spill::new(dir, bound))
    }

    fn spilling_to(spill: Spill) -> Partials {
        spill.remove_stale();
        Partials {
            states: HashMap::new(),
            saving: HashSet::new(),
            spill,
        }
    }

    pub(super) fn get(&self, job: u64) -> Option<&PartialState> {
        self.states.get(&job)
    }

    /// How many partial scans are being saved.
    pub(super) fn saving(&self) -> usize {
        self.saving.len()
    }

    /// Lets go of job `job`'s partial scan: the scanner host handed over the whole scan.
    pub(super) fn forget(&mut self, job: u64) {
        self.states.remove(&job);
    }

    /// Lets go of the partial scans of jobs no longer in the queue (retried or cleared).
    pub(super) fn keep_only(&mut self, jobs: impl Fn(u64) -> bool) {
        self.states.retain(|&id, _| jobs(id));
    }

    /// The rows held, in memory or in files.
    fn held(&self) -> impl Iterator<Item = &HeldImage> {
        self.states.values().filter_map(|p| match p {
            PartialState::Held(h) => Some(&h.image),
            _ => None,
        })
    }

    /// Bytes of held rows in memory, which count toward the memory budget's pixels.
    pub(super) fn in_memory(&self) -> u64 {
        spill::in_memory(self.held()) as u64
    }

    /// Keeps job `job`'s rows until saved: in a file when, with the others held, they pass the
    /// memory bound.
    fn hold(&mut self, job: u64, image: Image, lost: Lost) {
        let image = self.spill.hold(image, self.held());
        let held = Held { image, lost };
        self.states.insert(job, PartialState::Held(Box::new(held)));
    }

    /// Takes job `job`'s held rows to save; the job's partial scan is then being saved.
    fn take(&mut self, job: u64) -> Option<Held> {
        let Some(PartialState::Held(h)) = self.states.remove(&job) else {
            return None;
        };
        let (rows, planned) = (h.lost.rows, h.lost.info.plan.lines);
        self.states
            .insert(job, PartialState::Saving { rows, planned });
        self.saving.insert(job);
        Some(*h)
    }

    /// Job `job`'s partial scan was saved, or not.
    fn saved(&mut self, job: u64, result: Result<(), String>) {
        let Some(&PartialState::Saving { rows, planned }) = self.states.get(&job) else {
            return;
        };
        let state = match result {
            Ok(()) => PartialState::Saved { rows, planned },
            Err(e) => PartialState::Failed(e),
        };
        self.states.insert(job, state);
    }
}

impl Held {
    /// What saving needs, the rows read back from their file if they wait in one.
    fn into_received(self, job: u64, include_serial: bool) -> std::io::Result<Received> {
        let Lost {
            name,
            info,
            rows,
            look,
            plan,
        } = self.lost;
        let details = partial_details(&info, rows, include_serial);
        let partial = details.driver.partial;
        Ok(Received {
            job,
            name,
            image: self.image.into_image()?,
            details,
            look,
            plan,
            partial,
        })
    }
}

/// What the status says of a scan the host handed over on reconnecting.
pub(super) fn collected() -> String {
    t!("scan-collected")
}

/// The Reconnected status's note on the scans the host handed over; empty without any.
pub(super) fn collected_note(jobs: &[u64]) -> String {
    let list = jobs
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    match jobs.len() {
        0 => String::new(),
        n => t!(
            "scan-collected-list",
            count = n,
            jobs = list,
            collected = collected()
        ),
    }
}

/// "120 of 480 rows", the size of a partial scan, for the batch log (kept in English).
fn rows_text(rows: u32, planned: u32) -> String {
    format!("{rows} of {planned} rows")
}

/// The job row's note on the failed job that kept rows.
pub(super) fn kept_note(rows: u32, planned: u32) -> String {
    t!("partial-received", rows = rows, planned = planned)
}

impl PartialState {
    /// What the job's row says about it, after the failure.
    pub(super) fn line(&self) -> String {
        match self {
            PartialState::Held(h) => t!(
                "partial-held",
                rows = h.lost.rows,
                planned = h.lost.info.plan.lines
            ),
            PartialState::Saving { .. } => t!("partial-saving"),
            &PartialState::Saved { rows, planned } => {
                t!("partial-saved", rows = rows, planned = planned)
            }
            PartialState::Failed(e) => t!("partial-failed", error = e.as_str()),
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
        cx: &App,
    ) {
        let planned = info.plan.lines;
        // Before the job's failure is logged, so its log line says rows were kept.
        if let Some(q) = self.queue.iter_mut().find(|q| q.id == job) {
            q.warnings.push(kept_note(rows, planned));
        }
        let lost = Lost {
            name,
            info,
            rows,
            look: self.scan_look(job),
            // The job's failure clears the plan, unless the network cut the scan short and the
            // host may still hand it over whole.
            plan: self.job_plans.get(job).unwrap_or_default(),
        };
        self.partials.hold(job, image, lost);
        self.trim_pixels(cx);
    }

    /// Saves job `job`'s partial scan as a 3F named like the scan, its height the rows received.
    /// Rows in a spill file are read back in the background first.
    pub(super) fn save_partial(&mut self, job: u64, cx: &mut Context<Self>) {
        let Some(held) = self.partials.take(job) else {
            return;
        };
        let include_serial = self.settings.include_serial;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let received = cx
                .background_executor()
                .spawn(async move { held.into_received(job, include_serial) })
                .await;
            let _ = this.update(cx, |w, cx| {
                let now = crate::clock::now();
                match received {
                    Ok(r) => w.save_received(r, now, cx),
                    Err(e) => w.partial_saved(
                        job,
                        Err(t!("partial-not-read", error = e.to_string())),
                        now,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Job `job`'s partial scan was saved to the path, or not: the row and the batch log say so.
    pub(super) fn partial_saved(
        &mut self,
        job: u64,
        result: Result<PathBuf, String>,
        now: crate::clock::Now,
    ) {
        self.partials.saving.remove(&job);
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
        self.partials.saved(job, result.map(|_| ()));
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
    use std::path::Path;
    use std::time::Duration;

    use flexdrum_acquisition::{ScanLook, finish_scan};
    use flexdrum_imaging::ScanDocumentExt;
    use flexdrum_imaging::document::{DateTime, Flavor};
    use flexdrum_imaging::image::Image;
    use flexdrum_imaging::settings::ImageSetting;
    use flextight::frames::FRAMES_848;
    use flextight::scanner::{CalibrationUse, CropCm, ScanInfo, ScanPlan};

    use super::{Lost, PartialState, Partials, kept_note};
    use crate::session::spill::Spill;

    fn info() -> ScanInfo {
        ScanInfo {
            plan: ScanPlan {
                dpi: 1600.0,
                take: 2,
                field_width_cm: 4.5,
                take_one_dpi: 3200.0,
                x: 0,
                y: 0,
                width: 40,
                lines: 30,
                ccd_pos: 0,
                optic_pos: 0,
                drum_pos: 0,
            },
            integration_time: 5000,
            shutter: 7,
            frame: FRAMES_848[0],
            white_target: 15000.5,
            scanner: "Hasselblad Flextight 848".into(),
            serial: "SN123".into(),
            firmware: "R185".into(),
            crop_cm: CropCm {
                left: 0.5,
                top: 1.5,
                width: 2.5,
                height: 3.5,
            },
            calibration: CalibrationUse {
                reused: true,
                age: Duration::from_secs(90),
                taken: 1_700_000_000,
            },
            scan_time: 1_700_000_100,
            focus: Default::default(),
            warnings: Vec::new(),
        }
    }

    /// The 12 rows received of a 40x30 scan.
    fn rows() -> Image {
        let mut im = Image::new(40, 12);
        for (i, v) in im.data.iter_mut().enumerate() {
            *v = (i as u16).wrapping_mul(977);
        }
        im
    }

    fn lost() -> Lost {
        Lost {
            name: "roll-01".into(),
            info: info(),
            rows: 12,
            look: ScanLook::Fitted(ImageSetting::default()),
            plan: Default::default(),
        }
    }

    /// Holds job 1's rows in `partials`, saves them as save_received does and gives the 3F's
    /// bytes.
    fn saved(partials: &mut Partials, out: &Path) -> Vec<u8> {
        let r = partials.take(1).unwrap().into_received(1, true).unwrap();
        assert!(r.partial.is_some());
        let doc = finish_scan(
            r.image,
            &r.details,
            r.look,
            Some(&r.plan.frame),
            DateTime::from_unix(0),
        );
        doc.save(out, Flavor::Flexdrum).unwrap();
        std::fs::read(out).unwrap()
    }

    #[test]
    fn a_partial_past_the_memory_bound_waits_in_a_file_and_saves_the_same() {
        let dir = std::env::temp_dir().join(format!("flexdrum-partials-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut memory = Partials::spilling_to(Spill::new(dir.join("none"), usize::MAX));
        let mut file = Partials::spilling_to(Spill::new(dir.clone(), 2000));
        memory.hold(1, rows(), lost());
        file.hold(1, rows(), lost());
        let Some(PartialState::Held(h)) = memory.get(1) else {
            panic!("held");
        };
        assert_eq!(h.image.file(), None);
        let Some(PartialState::Held(h)) = file.get(1) else {
            panic!("held");
        };
        let spilled = h
            .image
            .file()
            .expect("past the bound: in a file")
            .to_path_buf();

        let a = saved(&mut memory, &dir.join("memory.3f"));
        let b = saved(&mut file, &dir.join("file.3f"));
        assert_eq!(a, b, "byte-identical 3F files");
        assert!(!spilled.exists(), "read back to save: the file goes");
        assert_eq!(file.get(1).unwrap().line(), "saving the partial scan");
        // Clearing the failed job does not end its save: quitting still waits for it.
        file.keep_only(|_| false);
        assert_eq!(file.saving(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn partials_count_together_against_the_bound() {
        let dir = std::env::temp_dir().join(format!("flexdrum-partials-b-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // Room for one partial (2880 bytes) in memory, not two.
        let mut partials = Partials::spilling_to(Spill::new(dir.clone(), 4000));
        partials.hold(1, rows(), lost());
        partials.hold(2, rows(), lost());
        let file = |job| match partials.get(job) {
            Some(PartialState::Held(h)) => h.image.file().map(Path::to_path_buf),
            _ => panic!("held"),
        };
        assert_eq!(file(1), None);
        let spilled = file(2).expect("the second passes the bound");
        partials.keep_only(|job| job == 1);
        assert!(!spilled.exists(), "let go: the file goes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn spill_files_outlive_the_cache_eviction() {
        let root = std::env::temp_dir().join(format!("flexdrum-partials-c-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let config = flexdrum_library::ConfigDir::at(&root);
        let mut partials = Partials::spilling_to(Spill::new(config.spill(), 0));
        partials.hold(1, rows(), lost());
        let Some(PartialState::Held(h)) = partials.get(1) else {
            panic!("held");
        };
        let spilled = h.image.file().expect("past the bound").to_path_buf();
        let cache = flexdrum_library::Cache::new(config.cache(), 1 << 20);
        cache.put("scan", "a", &[0; 100]).unwrap();
        // Nothing fits under a cap of 0: everything the cache evicts goes.
        cache.set_cap(0);
        assert!(!cache.contains("scan", "a"), "evicted");
        assert!(
            spilled.exists(),
            "a live spill file is not the cache's to evict"
        );
        let r = partials.take(1).unwrap().into_received(1, true).unwrap();
        assert_eq!(r.image.data, rows().data);
        let _ = std::fs::remove_dir_all(&root);
    }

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
