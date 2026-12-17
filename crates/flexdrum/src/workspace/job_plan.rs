//! What each queued batch job plans for its frame, kept from when the batch starts until the
//! scan is received (or the job ends without one).

use std::collections::HashMap;

use flexdrum_acquisition::FramePlan;
use flexdrum_imaging::catalog::Catalog;
use flexdrum_imaging::orient::Orient;

use flexdrum_imaging::develop::{EngineKind, Film};
use flexdrum_imaging::settings::ImageSetting;

use crate::batch::CropLook;
use crate::naming::NameFields;

/// The look a batch starts its jobs with: the preview's setting, the film type and the
/// conversion, as they were when the batch started.
#[derive(Clone, Debug)]
pub(super) struct BatchDefaults {
    pub setting: Option<ImageSetting>,
    pub film: Film,
    pub engine: EngineKind,
}

impl BatchDefaults {
    /// The setting, film type and conversion a crop with `look` scans with: the crop's own film
    /// type and conversion over these, and the setting only when they are still the batch's
    /// (a setting made for another look does not fit).
    pub fn resolve(self, look: CropLook) -> (Option<ImageSetting>, Film, EngineKind) {
        let (film, engine) = look.resolve(self.film, self.engine);
        let shared = film == self.film && engine == self.engine;
        (self.setting.filter(|_| shared), film, engine)
    }
}

/// One job's plan: how its frame is finished, and what its file name is made from.
#[derive(Clone, Debug, Default)]
pub(super) struct JobPlan {
    pub frame: FramePlan,
    /// The roll, counters and time in it are filled in when the scan is saved.
    pub names: Option<NameFields>,
}

/// The plans of the jobs that have not been scanned yet, by job id. A job's entry is taken when
/// its scan is received and cleared when it is canceled, removed or fails, so none is left over.
#[derive(Default)]
pub(super) struct JobPlans {
    map: HashMap<u64, JobPlan>,
}

impl JobPlans {
    /// Keeps `plan` for job `id` (a job queued again replaces the plan it had).
    pub fn insert(&mut self, id: u64, plan: JobPlan) {
        self.map.insert(id, plan);
    }

    /// Starts job `id`'s plan from its crop's orientation and skew.
    pub fn insert_crop(&mut self, id: u64, orient: Orient, skew: f32) {
        self.insert(
            id,
            JobPlan {
                frame: FramePlan {
                    orient,
                    skew,
                    catalog: None,
                },
                names: None,
            },
        );
    }

    /// A copy of job `id`'s plan, which stays: a partial scan uses it, and the host may still
    /// hand over the whole scan.
    pub fn get(&self, id: u64) -> Option<JobPlan> {
        self.map.get(&id).cloned()
    }

    pub fn orient(&self, id: u64) -> Orient {
        self.map
            .get(&id)
            .map(|p| p.frame.orient)
            .unwrap_or_default()
    }

    pub fn catalog(&self, id: u64) -> Option<&Catalog> {
        self.map.get(&id).and_then(|p| p.frame.catalog.as_ref())
    }

    pub fn set_catalog(&mut self, id: u64, catalog: Catalog) {
        self.map.entry(id).or_default().frame.catalog = Some(catalog);
    }

    pub fn names(&self, id: u64) -> Option<&NameFields> {
        self.map.get(&id).and_then(|p| p.names.as_ref())
    }

    pub fn set_names(&mut self, id: u64, names: NameFields) {
        self.map.entry(id).or_default().names = Some(names);
    }

    /// Takes job `id`'s plan, for its received scan.
    pub fn take(&mut self, id: u64) -> Option<JobPlan> {
        self.map.remove(&id)
    }

    /// Drops job `id`'s plan, when it ends without a scan.
    pub fn clear(&mut self, id: u64) {
        self.map.remove(&id);
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flexdrum_imaging::catalog::Roll;

    /// Two batches' defaults with different settings (a Print batch and a Flat one).
    fn two_batches() -> (BatchDefaults, BatchDefaults) {
        let batch = |name: &str, engine| BatchDefaults {
            setting: Some(ImageSetting::new(name, Default::default())),
            film: Film::ColorNegative,
            engine,
        };
        (
            batch("Print", EngineKind::Print),
            batch("Flat", EngineKind::Flat),
        )
    }

    #[test]
    fn as_batch_crops_keep_their_own_batch_look_in_either_order() {
        let (print, flat) = two_batches();
        for jobs in [[print.clone(), flat.clone()], [flat, print]] {
            for job in jobs {
                let (name, engine) = (job.setting.clone().and_then(|s| s.name), job.engine);
                let (setting, film, got_engine) = job.resolve(CropLook::BATCH);
                assert_eq!(setting.and_then(|s| s.name), name);
                assert_eq!((film, got_engine), (Film::ColorNegative, engine));
            }
        }
    }

    #[test]
    fn a_crop_with_its_own_film_does_not_take_the_batch_setting() {
        let (a, _) = two_batches();
        let other = Film::Positive;
        let look = CropLook {
            film: Some(other),
            engine: None,
        };
        let (setting, film, engine) = a.clone().resolve(look);
        assert!(setting.is_none(), "a setting for another film does not fit");
        assert_eq!((film, engine), (other, a.engine));
    }

    fn names() -> NameFields {
        NameFields::new(
            chrono::NaiveDate::from_ymd_opt(2026, 1, 2)
                .unwrap()
                .and_hms_opt(3, 4, 5)
                .unwrap(),
        )
    }

    /// A job as the batch queues it: crop, then roll frame, then name fields.
    fn queue(p: &mut JobPlans, id: u64, skew: f32) {
        p.insert_crop(id, Orient::default(), skew);
        p.set_catalog(id, Catalog::new(Roll::new("test"), Some("7".into())));
        p.set_names(id, names());
    }

    #[test]
    fn scan_received_takes_everything_once() {
        let mut p = JobPlans::default();
        queue(&mut p, 1, 0.5);
        let plan = p.take(1).unwrap();
        assert_eq!(plan.frame.skew, 0.5);
        assert!(plan.frame.catalog.is_some());
        assert!(plan.names.is_some());
        assert!(p.take(1).is_none());
        assert!(p.is_empty());
    }

    #[test]
    fn failed_or_canceled_jobs_leave_nothing() {
        let mut p = JobPlans::default();
        for id in 1..=3 {
            queue(&mut p, id, 0.0);
        }
        p.clear(1);
        p.clear(2);
        assert!(p.catalog(1).is_none() && p.names(2).is_none());
        assert_eq!(p.orient(1), Orient::default());
        assert!(p.take(1).is_none() && p.take(2).is_none());
        p.take(3);
        assert!(p.is_empty());
        // Clearing a job with no plan is fine (a scan outside a batch).
        p.clear(9);
    }

    #[test]
    fn a_retry_replaces_the_old_plan() {
        let mut p = JobPlans::default();
        queue(&mut p, 1, 0.5);
        p.clear(1);
        p.insert(
            2,
            JobPlan {
                frame: FramePlan {
                    skew: 1.5,
                    ..FramePlan::default()
                },
                names: None,
            },
        );
        assert!(p.take(1).is_none());
        let plan = p.take(2).unwrap();
        assert_eq!(plan.frame.skew, 1.5);
        assert!(plan.names.is_none());
    }
}
