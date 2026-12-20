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
            Failure::Session(e) => f.write_str(&crate::labels::job_failure(e)),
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

impl Failure {
    /// The network to the scanner host dropped while the job ran: the host finishes it and
    /// hands it over when the app reconnects, so its plan is kept.
    pub(super) fn lost_on_network(&self) -> bool {
        matches!(self, Failure::Session(f) if matches!(**f, JobFailure::HostLost { .. }))
    }
}

/// What the session's failure of a job makes of it, and the status line it shows: None keeps
/// the status as it is (a removed job, and jobs a lost connection or a changed holder never
/// started, so the message that explains them stays in view). `scan` names the job as the
/// person sees it ("Crop 1 (60x60-60x45 1)", issue 735), never by its job number.
pub(super) fn job_failed(scan: &str, failure: JobFailure) -> (JobState, Option<String>) {
    match failure {
        JobFailure::Canceled => (
            JobState::Canceled,
            Some(crate::t!("job-canceled", scan = scan)),
        ),
        JobFailure::Removed => (JobState::Removed, None),
        f @ (JobFailure::NotScanned | JobFailure::HolderChanged { .. }) => {
            (JobState::Failed(Failure::Session(Arc::new(f))), None)
        }
        f @ (JobFailure::HostLost { .. } | JobFailure::Incomplete | JobFailure::Scanner(_)) => {
            let status = crate::t!(
                "job-failed",
                scan = scan,
                error = full_sentence(&crate::labels::job_failure(&f))
            );
            (
                JobState::Failed(Failure::Session(Arc::new(f))),
                Some(status),
            )
        }
    }
}

/// `text` with a capital first letter, so a cause reads as a sentence of its own after "not
/// scanned." (issue 734).
pub(super) fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// [`sentence`] that ends in a full stop, for the status line, where more text can follow.
pub(super) fn full_sentence(text: &str) -> String {
    let s = sentence(text.trim_end());
    if s.ends_with(['.', '!', '?']) {
        s
    } else {
        s + "."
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
        let disconnected = "The scanner disconnected (cable); check its cable and power, then \
                            connect again";
        let cases = [
            (
                JobFailure::Canceled,
                JobState::Canceled,
                Some("Crop 1 (a) canceled".to_string()),
            ),
            (JobFailure::Removed, JobState::Removed, None),
            (JobFailure::NotScanned, failed(JobFailure::NotScanned), None),
            (
                JobFailure::HolderChanged {
                    message: "expected A, found B".into(),
                    mismatch: None,
                },
                failed(JobFailure::HolderChanged {
                    message: "expected A, found B".into(),
                    mismatch: None,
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
                    "Crop 1 (a) not scanned. The connection to the scanner host was lost: reset."
                        .to_string(),
                ),
            ),
            (
                JobFailure::Incomplete,
                failed(JobFailure::Incomplete),
                Some(
                    "Crop 1 (a) not scanned. The image from the scanner host is not complete."
                        .to_string(),
                ),
            ),
            (
                JobFailure::Scanner(E::Disconnected("cable".into())),
                failed(JobFailure::Scanner(E::Disconnected("cable".into()))),
                Some(format!("Crop 1 (a) not scanned. {disconnected}.")),
            ),
        ];
        for (failure, state, status) in cases {
            let what = format!("{failure:?}");
            let (got, got_status) = job_failed("Crop 1 (a)", failure);
            assert_eq!(format!("{got:?}"), format!("{state:?}"), "{what}");
            assert_eq!(got_status, status, "{what}");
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
                message: "m".into(),
                mismatch: None,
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
        let lost = |f: JobFailure| Failure::Session(Arc::new(f)).lost_on_network();
        assert!(lost(JobFailure::HostLost { why: "x".into() }));
        for f in [
            JobFailure::NotScanned,
            JobFailure::Scanner(E::Disconnected("x".into())),
            JobFailure::Incomplete,
        ] {
            let what = format!("{f:?}");
            assert!(!lost(f), "{what}");
        }
        assert!(!Failure::NotSaved("x".into()).lost_on_network());
    }
}
