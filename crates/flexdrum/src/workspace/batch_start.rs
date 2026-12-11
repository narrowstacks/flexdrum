//! What a batch start decides before it launches (#472): which planned jobs run and which are
//! skipped because their files exist, the space the scans need, and the status line. Plain, so
//! the counts, totals and wording test without GPUI; `Workspace::start_scan` keeps the disk
//! prompt, the job ids and the launch. The roll rules are `roll_break::start_batch`.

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
