//! The welcome guide starts with the beta notice, then asks one question at a time: where the
//! scanner is, which one it is (or pairing: a scanner host tells its model), then the firmware, the
//! output folder, the 3F file default, the optional downloads, the appearance, the log, and a last
//! page. This module holds which question shows
//! and where Back and Skip go. Plain data, so it tests without GPUI; the sheet that draws it is
//! `setup_sheet.rs`.

/// One question of the welcome guide.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Question {
    /// The beta notice, before the numbered questions: the user agrees to it to go on.
    #[default]
    Notice,
    /// Where is the scanner?
    Connection,
    /// Local scanner: which Flextights the person plans to use.
    Scanners,
    /// Import the firmware, and find a local scanner or send it to the host.
    Firmware,
    /// Network scanner: pair with the host, which tells the model of its scanner.
    Pairing,
    /// The scanner is here and other computers use it: turn on the sharing, and pair them.
    Sharing,
    /// Where scans go.
    Output,
    /// Open .fff and .3f files here.
    Files,
    /// The optional downloads: the AI dust detector and automatic rotation.
    Extras,
    /// Theme, style, the live-scan effect and the scan line glow, with a preview.
    Appearance,
    /// What the log keeps, for problem reports about the scanner.
    Logging,
    /// The last page.
    Done,
}

impl Question {
    /// The test id part for this question.
    pub(super) fn id(self) -> &'static str {
        match self {
            Question::Notice => "notice",
            Question::Connection => "connection",
            Question::Scanners => "scanners",
            Question::Firmware => "firmware",
            Question::Pairing => "pairing",
            Question::Sharing => "sharing",
            Question::Output => "output",
            Question::Files => "files",
            Question::Extras => "extras",
            Question::Appearance => "appearance",
            Question::Logging => "logging",
            Question::Done => "done",
        }
    }

    /// The step number in "Step N of 8", or `None` on the notice and the last page.
    pub(super) fn number(self) -> Option<usize> {
        match self {
            Question::Connection => Some(1),
            Question::Scanners | Question::Pairing | Question::Sharing => Some(2),
            Question::Firmware => Some(3),
            Question::Output => Some(4),
            Question::Files => Some(5),
            Question::Extras => Some(6),
            Question::Appearance => Some(7),
            Question::Logging => Some(8),
            Question::Notice | Question::Done => None,
        }
    }
}

/// The answer to the Connection question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Link {
    /// FireWire or SCSI on this computer.
    Local,
    /// On this computer, for the other ones on the network.
    Share,
    /// Another computer that shares it.
    Network,
    /// No scanner now: files and the simulator.
    NoScanner,
}

/// The numbered questions (the progress bar's segments) with a scanner.
pub(super) const STEPS: usize = 8;
/// The ones only a scanner needs: which one it is or pairing, and the firmware; at the end, the log.
const SCANNER_STEPS: usize = 2;
const LOG_STEPS: usize = 1;

/// Where the user is in the guide.
#[derive(Clone, Debug, Default)]
pub(super) struct SetupFlow {
    question: Question,
    link: Option<Link>,
}

impl SetupFlow {
    pub(super) fn question(&self) -> Question {
        self.question
    }

    pub(super) fn link(&self) -> Option<Link> {
        self.link
    }

    /// The answer to the Connection question. No scanner skips the questions about it.
    pub(super) fn choose(&mut self, link: Link) {
        self.link = Some(link);
        self.question = match link {
            Link::Local => Question::Scanners,
            Link::Share => Question::Sharing,
            Link::Network => Question::Pairing,
            Link::NoScanner => Question::Output,
        };
    }

    /// The question after this one. Skip and each question's own buttons go here.
    pub(super) fn next(&mut self) {
        self.question = match self.question {
            Question::Notice => Question::Connection,
            Question::Connection => {
                // Skip on the Connection question: no scanner for now.
                self.link = Some(Link::NoScanner);
                Question::Output
            }
            // A network scanner gets the firmware from this computer too.
            Question::Scanners | Question::Pairing | Question::Sharing => Question::Firmware,
            Question::Firmware => Question::Output,
            Question::Output => Question::Files,
            Question::Files => Question::Extras,
            Question::Extras => Question::Appearance,
            Question::Appearance if !self.short() => Question::Logging,
            Question::Appearance | Question::Logging | Question::Done => Question::Done,
        };
    }

    pub(super) fn back(&mut self) {
        self.question = match self.question {
            Question::Notice | Question::Connection => Question::Notice,
            Question::Scanners | Question::Pairing | Question::Sharing => Question::Connection,
            Question::Firmware => match self.link {
                Some(Link::Network) => Question::Pairing,
                Some(Link::Share) => Question::Sharing,
                _ => Question::Scanners,
            },
            Question::Output => match self.link {
                Some(Link::Local | Link::Share | Link::Network) => Question::Firmware,
                _ => Question::Connection,
            },
            Question::Files => Question::Output,
            Question::Extras => Question::Files,
            Question::Appearance => Question::Extras,
            Question::Logging => Question::Appearance,
            Question::Done if self.short() => Question::Appearance,
            Question::Done => Question::Logging,
        };
    }

    /// Back shows on every page but the notice and the last page.
    pub(super) fn can_back(&self) -> bool {
        !matches!(self.question, Question::Notice | Question::Done)
    }

    /// Skip shows on every question. The notice needs its answer, and the last page only closes.
    pub(super) fn can_skip(&self) -> bool {
        !matches!(self.question, Question::Notice | Question::Done)
    }

    /// No scanner: the guide does not have the questions about it, so it counts less steps.
    fn short(&self) -> bool {
        self.link == Some(Link::NoScanner)
    }

    /// How many steps this path has: 8 with a scanner, 5 without.
    pub(super) fn steps(&self) -> usize {
        if self.short() {
            STEPS - SCANNER_STEPS - LOG_STEPS
        } else {
            STEPS
        }
    }

    /// The step number in "Step N of M" on this path, or `None` on the notice and the last page.
    pub(super) fn number(&self) -> Option<usize> {
        let n = self.question.number()?;
        Some(if self.short() && n > 1 {
            n - SCANNER_STEPS
        } else {
            n
        })
    }

    /// The segments of the progress bar, one for each step of this path: done, current, or
    /// to do.
    pub(super) fn segments(&self) -> Vec<Segment> {
        let steps = self.steps();
        if self.question == Question::Notice {
            return vec![Segment::ToDo; steps];
        }
        let at = self.number().map_or(steps, |n| n - 1);
        (0..steps)
            .map(|i| match i.cmp(&at) {
                std::cmp::Ordering::Less => Segment::Done,
                std::cmp::Ordering::Equal => Segment::Current,
                std::cmp::Ordering::Greater => Segment::ToDo,
            })
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Segment {
    Done,
    Current,
    ToDo,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The guide at its first question, after the notice.
    fn at_connection() -> SetupFlow {
        let mut f = SetupFlow::default();
        f.next();
        f
    }

    #[test]
    fn the_notice_comes_first_and_has_no_skip() {
        let mut f = SetupFlow::default();
        assert_eq!(f.question(), Question::Notice);
        assert_eq!((f.number(), f.steps()), (None, 8));
        assert_eq!(f.segments(), [Segment::ToDo; STEPS]);
        assert!(!f.can_skip() && !f.can_back());
        f.next();
        assert_eq!(f.question(), Question::Connection);
        assert_eq!(f.link(), None);
        assert!(f.can_skip() && f.can_back());
        f.back();
        assert_eq!(f.question(), Question::Notice);
    }

    #[test]
    fn the_answer_selects_the_next_questions() {
        for (link, q) in [
            (Link::Local, Question::Firmware),
            (Link::Network, Question::Firmware),
            (Link::Share, Question::Firmware),
            (Link::NoScanner, Question::Files),
        ] {
            let mut f = at_connection();
            f.choose(link);
            let second = match link {
                Link::NoScanner => Question::Output,
                Link::Local => Question::Scanners,
                // The host tells which scanner it has.
                Link::Network => Question::Pairing,
                Link::Share => Question::Sharing,
            };
            assert_eq!(f.question(), second);
            f.next();
            assert_eq!(f.question(), q);
            assert_eq!(f.link(), Some(link));
            f.back();
            assert_eq!(f.question(), second);
        }
    }

    #[test]
    fn next_walks_to_done_and_stops() {
        let mut f = at_connection();
        f.choose(Link::Local);
        let mut seen = vec![f.question()];
        for _ in 0..8 {
            f.next();
            seen.push(f.question());
        }
        assert_eq!(
            seen,
            [
                Question::Scanners,
                Question::Firmware,
                Question::Output,
                Question::Files,
                Question::Extras,
                Question::Appearance,
                Question::Logging,
                Question::Done,
                Question::Done
            ]
        );
        assert!(!f.can_skip() && !f.can_back());
    }

    #[test]
    fn skip_on_the_first_question_means_no_scanner() {
        let mut f = at_connection();
        f.next();
        assert_eq!(f.question(), Question::Output);
        assert_eq!(f.link(), Some(Link::NoScanner));
        f.back();
        assert_eq!(f.question(), Question::Connection);
    }

    #[test]
    fn back_returns_to_the_page_the_answer_selected() {
        let mut f = at_connection();
        f.choose(Link::Network);
        assert_eq!(f.question(), Question::Pairing);
        f.next();
        assert_eq!(f.question(), Question::Firmware);
        f.next();
        assert_eq!(f.question(), Question::Output);
        f.back();
        assert_eq!(f.question(), Question::Firmware);
        f.back();
        assert_eq!(f.question(), Question::Pairing);
        f.back();
        assert_eq!(f.question(), Question::Connection);
    }

    #[test]
    fn segments_follow_the_step_number() {
        use Segment::*;
        let mut f = at_connection();
        assert_eq!(
            f.segments(),
            [Current, ToDo, ToDo, ToDo, ToDo, ToDo, ToDo, ToDo]
        );
        f.choose(Link::Local);
        assert_eq!(
            f.segments(),
            [Done, Current, ToDo, ToDo, ToDo, ToDo, ToDo, ToDo]
        );
        f.next();
        assert_eq!(
            f.segments(),
            [Done, Done, Current, ToDo, ToDo, ToDo, ToDo, ToDo]
        );
        f.next();
        f.next();
        f.next();
        f.next();
        f.next();
        assert_eq!(f.question(), Question::Logging);
        assert_eq!(
            f.segments(),
            [Done, Done, Done, Done, Done, Done, Done, Current]
        );
        f.back();
        assert_eq!(f.question(), Question::Appearance);
        f.next();
        f.next();
        assert_eq!(f.question(), Question::Done);
        assert_eq!(f.segments(), [Done; STEPS]);
        f.back();
        assert_eq!(f.question(), Question::Logging);
    }

    #[test]
    fn no_scanner_counts_five_steps() {
        use Segment::*;
        let mut f = at_connection();
        assert_eq!((f.number(), f.steps()), (Some(1), 8));
        f.choose(Link::NoScanner);
        assert_eq!((f.number(), f.steps()), (Some(2), 5));
        assert_eq!(f.segments(), [Done, Current, ToDo, ToDo, ToDo]);
        f.next();
        f.next();
        f.next();
        assert_eq!(f.question(), Question::Appearance);
        assert_eq!(f.number(), Some(5));
        f.next();
        assert_eq!((f.number(), f.segments()), (None, vec![Done; 5]));
        f.back();
        assert_eq!(f.question(), Question::Appearance);
        // Back to the first question and a scanner: eight steps again.
        let mut f = at_connection();
        f.next();
        f.back();
        f.choose(Link::Local);
        assert_eq!((f.number(), f.steps()), (Some(2), 8));
    }
}
