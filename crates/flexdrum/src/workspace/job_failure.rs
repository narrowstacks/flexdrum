//! Why a batch job failed, as the queue keeps it, and what the status line says when the
//! session reports a failure. Code matches the failure's variant; its text is only shown.

use std::fmt;
use std::sync::Arc;

use super::JobState;
use crate::session::JobFailure;

/// A failed job's cause: the session's, or the app's own when the scan arrived but could not
/// be saved.
#[derive(Clone)]
pub(super) enum Failure {
    Session(Arc<JobFailure>),
    NotSaved(String),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::Session(e) => e.fmt(f),
            Failure::NotSaved(m) => f.write_str(m),
        }
    }
}

/// As its text, quoted: the debug state (and the UI scripts reading it) show `Failed("...")`.
impl fmt::Debug for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.to_string(), f)
    }
}

/// The same failure: the same text (a driver error cannot be compared otherwise).
impl PartialEq for Failure {
    fn eq(&self, other: &Failure) -> bool {
        self.to_string() == other.to_string()
    }
}

impl Failure {
    /// The network to the scanner host dropped while the job ran: the host finishes it and
    /// hands it over when the app reconnects, so its plan is kept.
    pub(super) fn lost_on_network(&self) -> bool {
        matches!(self, Failure::Session(f) if lost_on_network(f))
    }
}

/// Whether a job failed because the network to the scanner host dropped.
pub(super) fn lost_on_network(f: &JobFailure) -> bool {
    matches!(f, JobFailure::HostLost { .. })
}

/// What the session's failure of job `job` makes of it, and the status line it shows: None
/// keeps the status as it is (a removed job, and jobs a lost connection or a changed holder
/// never started, so the message that explains them stays in view).
pub(super) fn job_failed(job: u64, failure: JobFailure) -> (JobState, Option<String>) {
    match failure {
        JobFailure::Canceled => (JobState::Canceled, Some(format!("Scan {job} canceled"))),
        JobFailure::Removed => (JobState::Removed, None),
        f @ (JobFailure::NotScanned | JobFailure::HolderChanged { .. }) => {
            (JobState::Failed(Failure::Session(Arc::new(f))), None)
        }
        f @ (JobFailure::HostLost { .. } | JobFailure::Incomplete | JobFailure::Scanner(_)) => {
            let status = format!("Scan {job} failed: {f}");
            (
                JobState::Failed(Failure::Session(Arc::new(f))),
                Some(status),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const NOT_SCANNED: &str = "not scanned: the connection to the scanner was lost";
    const HOLDER_CHANGED: &str = "not scanned: the holder changed";
    use flextight::Error as E;

    fn failed(f: JobFailure) -> JobState {
        JobState::Failed(Failure::Session(Arc::new(f)))
    }

    #[test]
    fn each_failure_has_its_state_and_status_line() {
        let disconnected = "the scanner disconnected (cable); check its cable and power, then \
                            connect again";
        let cases = [
            (
                JobFailure::Canceled,
                JobState::Canceled,
                Some("Scan 3 canceled".to_string()),
            ),
            (JobFailure::Removed, JobState::Removed, None),
            (JobFailure::NotScanned, failed(JobFailure::NotScanned), None),
            (
                JobFailure::HolderChanged {
                    message: "expected A, found B".into(),
                },
                failed(JobFailure::HolderChanged {
                    message: "expected A, found B".into(),
                }),
                None,
            ),
            (
                JobFailure::HostLost {
                    why: "reset".into(),
                },
                failed(JobFailure::HostLost {
                    why: "reset".into(),
                }),
                Some(
                    "Scan 3 failed: the connection to the scanner host was lost: reset".to_string(),
                ),
            ),
            (
                JobFailure::Incomplete,
                failed(JobFailure::Incomplete),
                Some(
                    "Scan 3 failed: the image did not arrive whole from the scanner host"
                        .to_string(),
                ),
            ),
            (
                JobFailure::Scanner(E::Disconnected("cable".into())),
                failed(JobFailure::Scanner(E::Disconnected("cable".into()))),
                Some(format!("Scan 3 failed: {disconnected}")),
            ),
        ];
        for (failure, state, status) in cases {
            let what = format!("{failure:?}");
            assert_eq!(job_failed(3, failure), (state, status), "{what}");
        }
    }

    #[test]
    fn the_debug_state_shows_a_failure_as_its_quoted_text() {
        let state = failed(JobFailure::NotScanned);
        assert_eq!(format!("{state:?}"), format!("Failed({NOT_SCANNED:?})"));
    }

    #[test]
    fn failures_read_as_before() {
        let text = |f: JobFailure| Failure::Session(Arc::new(f)).to_string();
        assert_eq!(text(JobFailure::NotScanned), NOT_SCANNED);
        assert_eq!(
            text(JobFailure::HolderChanged {
                message: "m".into()
            }),
            format!("{HOLDER_CHANGED}: m")
        );
        assert_eq!(
            text(JobFailure::Scanner(E::NotResponding("simulated".into()))),
            "the scanner stopped responding (simulated); turn it off and on, then connect again"
        );
        assert_eq!(
            Failure::NotSaved("not saved: x".into()).to_string(),
            "not saved: x"
        );
    }

    #[test]
    fn only_a_dropped_network_keeps_the_plan() {
        let host = JobFailure::HostLost { why: "x".into() };
        assert!(lost_on_network(&host));
        assert!(Failure::Session(Arc::new(host)).lost_on_network());
        for f in [
            JobFailure::NotScanned,
            JobFailure::Scanner(E::Disconnected("x".into())),
            JobFailure::Incomplete,
        ] {
            assert!(!lost_on_network(&f), "{f:?}");
        }
        assert!(!Failure::NotSaved("x".into()).lost_on_network());
    }
}
