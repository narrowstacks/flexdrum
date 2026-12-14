//! What a batch start decides before it launches (#472): which planned jobs run and which are
//! skipped because their files exist, the space the scans need, and the status line. Plain, so
//! the counts, totals and wording test without GPUI; `Workspace::start_scan` keeps the disk
//! prompt, the job ids and the launch. The roll rules are `roll_break::start_batch`. The Scan
//! readout runs the same `plan` on every redraw, with [`ExistingScans`] in place of a probe for
//! each job (#523).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The planned jobs a batch runs, with what the start reports about them.
#[derive(Debug, PartialEq)]
pub(super) struct BatchStart<J> {
    /// The jobs to scan, each with its index among all planned jobs (its crop and name).
    pub run: Vec<(usize, J)>,
    /// Planned jobs left out because their files exist.
    pub skipped: usize,
    /// Bytes the 3F files of `run` need, for the disk space check; jobs without an estimate
    /// count nothing.
    pub bytes_needed: u64,
}

/// Splits `planned` into the jobs to run and the ones `exists` says to skip, and totals
/// `bytes` (a job's estimated 3F size) over the jobs that run.
pub(super) fn plan<J>(
    planned: Vec<J>,
    exists: impl Fn(&J) -> bool,
    bytes: impl Fn(&J) -> Option<u64>,
) -> BatchStart<J> {
    let total = planned.len();
    let run: Vec<(usize, J)> = planned
        .into_iter()
        .enumerate()
        .filter(|(_, job)| !exists(job))
        .collect();
    let bytes_needed = run.iter().filter_map(|(_, job)| bytes(job)).sum();
    BatchStart {
        skipped: total - run.len(),
        run,
        bytes_needed,
    }
}

/// The 3F file a planned job named `name` writes in the output folder, which the Skip policy
/// looks for.
pub(super) fn scan_file(name: &str) -> String {
    format!("{name}.fff")
}

/// The file names in the output folder, for a check that runs on every redraw (the Scan
/// readout). The folder is listed again only when it changes (another folder, or its modified
/// time moves when a file is added or removed), so a redraw costs one `stat`, not one probe a
/// job. The launch still asks the disk directly.
#[derive(Default)]
pub(super) struct ExistingScans {
    key: Option<(PathBuf, Option<SystemTime>)>,
    names: HashSet<String>,
}

impl ExistingScans {
    /// The names in `dir` now (none when it does not exist or cannot be read).
    pub fn names(&mut self, dir: &Path) -> &HashSet<String> {
        let modified = std::fs::metadata(dir).and_then(|m| m.modified()).ok();
        let key = (dir.to_path_buf(), modified);
        if self.key.as_ref() != Some(&key) {
            self.names = std::fs::read_dir(dir)
                .map(|entries| {
                    entries
                        .filter_map(|e| e.ok()?.file_name().into_string().ok())
                        .collect()
                })
                .unwrap_or_default();
            self.key = Some(key);
        }
        &self.names
    }
}

/// The status line once a batch of `scanning` jobs starts: the count, the skipped jobs, then
/// the roll note.
pub(super) fn status(scanning: usize, skipped: usize, roll_note: Option<&str>) -> String {
    let mut s = format!("Scanning {scanning} frame(s)...");
    if skipped > 0 {
        s += &format!(" ({skipped} skipped: their files exist)");
    }
    if let Some(note) = roll_note {
        s = format!("{s} {note}");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A job as the tests plan it: its name, whether its file exists, its estimated bytes.
    type Job = (&'static str, bool, Option<u64>);

    fn start(jobs: Vec<Job>) -> BatchStart<Job> {
        plan(jobs, |j| j.1, |j| j.2)
    }

    #[test]
    fn jobs_whose_files_exist_are_skipped_and_keep_the_others_indexes() {
        let s = start(vec![
            ("01", true, Some(10)),
            ("02", false, Some(20)),
            ("03", true, Some(30)),
            ("04", false, Some(40)),
        ]);
        let run: Vec<(usize, &str)> = s.run.iter().map(|(i, j)| (*i, j.0)).collect();
        assert_eq!(run, [(1, "02"), (3, "04")]);
        assert_eq!(s.skipped, 2);
    }

    #[test]
    fn only_the_jobs_that_run_count_toward_the_space_needed() {
        let s = start(vec![
            ("01", true, Some(1_000)),
            ("02", false, Some(20)),
            ("03", false, None),
            ("04", false, Some(40)),
        ]);
        assert_eq!(s.bytes_needed, 60);
    }

    #[test]
    fn every_job_skipped_runs_nothing_and_needs_nothing() {
        let s = start(vec![("01", true, Some(10)), ("02", true, Some(20))]);
        assert!(s.run.is_empty());
        assert_eq!((s.skipped, s.bytes_needed), (2, 0));
        assert_eq!(start(Vec::new()).skipped, 0);
    }

    #[test]
    fn existing_scans_follow_the_folder() {
        let dir = std::env::temp_dir().join(format!("flexdrum-existing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut ex = ExistingScans::default();
        assert!(ex.names(&dir).is_empty(), "a missing folder has no files");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(scan_file("Roll 01")), b"3f").unwrap();
        assert!(ex.names(&dir).contains(&scan_file("Roll 01")));
        // A file removed after the readout: the next redraw sees it gone. The modified time may
        // not move within the clock's tick, so wait for it the way a person would.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::remove_file(dir.join(scan_file("Roll 01"))).unwrap();
        assert!(!ex.names(&dir).contains(&scan_file("Roll 01")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_readout_and_the_launch_skip_the_same_jobs() {
        // The issue's case: two 600 MB scans, one 3F already on disk, Skip.
        let existing: HashSet<String> = [scan_file("01")].into();
        let jobs = vec![
            ("01", false, Some(600_000_000)),
            ("02", false, Some(600_000_000)),
        ];
        let s = plan(jobs, |j| existing.contains(&scan_file(j.0)), |j| j.2);
        assert_eq!((s.skipped, s.bytes_needed), (1, 600_000_000));
    }

    #[test]
    fn the_status_names_the_count_then_the_skipped_jobs_then_the_roll_note() {
        assert_eq!(status(3, 0, None), "Scanning 3 frame(s)...");
        assert_eq!(
            status(3, 2, None),
            "Scanning 3 frame(s)... (2 skipped: their files exist)"
        );
        assert_eq!(
            status(1, 1, Some("Roll 12 continues.")),
            "Scanning 1 frame(s)... (1 skipped: their files exist) Roll 12 continues."
        );
        assert_eq!(
            status(2, 0, Some("New roll.")),
            "Scanning 2 frame(s)... New roll."
        );
    }
}
