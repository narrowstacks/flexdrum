//! What the scanner's sense errors mean and what to do about them.
//!
//! FlexColor's `ReportSenseErrors` looks each code (`sense key << 8 | ASC`) up in `kKeyInfo` and
//! shows the matching string of its `SenseErrors` list; unknown codes are shown as "key/ASC"
//! (docs/re/scsi-commands.md, "Sense reporting"). Flexdrum keeps FlexColor's wording as the name
//! and adds what to do.

use std::fmt;

/// What a sense error asks of the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remedy {
    /// Nothing physical: try the same thing again.
    TryAgain,
    /// The scanner needs to be turned off and on (it is answering, but its hardware or code is
    /// in a bad state).
    PowerCycle,
    /// Something to look at in the scanner or the holder first.
    Check,
}

/// One known sense error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SenseError {
    /// FlexColor's code: sense key in the high byte, ASC in the low byte.
    pub code: u16,
    /// FlexColor's message (`SenseErrors` in messages.xml).
    pub name: &'static str,
    /// What to do, as a sentence.
    pub action: &'static str,
    pub remedy: Remedy,
}

const POWER_CYCLE: &str =
    "Turn the scanner off and on. If it happens again, the scanner needs service.";
const CAL_RETRY: &str = "Scan again. If it happens again, let the scanner warm up for a few \
     minutes, check that nothing blocks the light path, and turn it off and on.";

/// FlexColor's `kKeyInfo` table (0x4fbe00) in its order, which is also the order of the
/// `SenseErrors` strings.
pub const SENSE_ERRORS: &[SenseError] = &[
    SenseError {
        code: 0x0400,
        name: "FPGA - hardware error",
        action: POWER_CYCLE,
        remedy: Remedy::PowerCycle,
    },
    SenseError {
        code: 0x0401,
        name: "Flash - hardware error",
        action: POWER_CYCLE,
        remedy: Remedy::PowerCycle,
    },
    SenseError {
        code: 0x0525,
        name: "LUN not supported",
        action: "The scanner refused a command. Scan again; if it happens again, turn the scanner \
                 off and on and send the log (Settings > Developer) with a bug report.",
        remedy: Remedy::TryAgain,
    },
    SenseError {
        code: 0x0800,
        name: "Target aborted the command",
        action: "Scan again. If it happens again, turn the scanner off and on.",
        remedy: Remedy::TryAgain,
    },
    SenseError {
        code: 0x0900,
        name: "White calibration over exposed",
        action: CAL_RETRY,
        remedy: Remedy::TryAgain,
    },
    SenseError {
        code: 0x0901,
        name: "White calibration under exposed",
        action: CAL_RETRY,
        remedy: Remedy::TryAgain,
    },
    SenseError {
        code: 0x0902,
        name: "White calibration - value not found",
        action: CAL_RETRY,
        remedy: Remedy::TryAgain,
    },
    SenseError {
        code: 0x0910,
        name: "Black calibration - offset under limit",
        action: CAL_RETRY,
        remedy: Remedy::TryAgain,
    },
    SenseError {
        code: 0x0911,
        name: "Black calibration - offset over limit",
        action: CAL_RETRY,
        remedy: Remedy::TryAgain,
    },
    SenseError {
        code: 0x0912,
        name: "Black calibration - value not found",
        action: CAL_RETRY,
        remedy: Remedy::TryAgain,
    },
    SenseError {
        code: 0x0920,
        name: "Buffer almost full",
        action: "The computer did not read the scan fast enough. Quit other busy programs and \
                 scan again; a lower resolution sends less data.",
        remedy: Remedy::TryAgain,
    },
    SenseError {
        code: 0x0921,
        name: "Checksum error when downloading code",
        action: "The firmware did not arrive intact. Turn the scanner off and on so it loads \
                 again; if it happens again, import the firmware again (Settings > Scanning).",
        remedy: Remedy::PowerCycle,
    },
    SenseError {
        code: 0x0932,
        name: "Feeder can't find frame position",
        action: "Check the feeder and the slide in it, then scan again.",
        remedy: Remedy::Check,
    },
    SenseError {
        code: 0x09F0,
        name: "Scan cancelled",
        action: "The scan was stopped at the scanner.",
        remedy: Remedy::TryAgain,
    },
    SenseError {
        code: 0x0930,
        name: "Feeder can't find magazine position",
        action: "Check that the magazine is seated in the feeder, then scan again.",
        remedy: Remedy::Check,
    },
    SenseError {
        code: 0x0931,
        name: "Switch error",
        action: "Carefully remove the holder and look for a blockage. Then insert the holder \
                 and scan again. If it happens again, turn the scanner off and on.",
        remedy: Remedy::Check,
    },
];

/// The known error for `code`, if FlexColor knew it.
pub fn lookup(code: u16) -> Option<&'static SenseError> {
    SENSE_ERRORS.iter().find(|e| e.code == code)
}

/// Whether the scanner should be turned off and on after `code`.
pub fn needs_power_cycle(code: u16) -> bool {
    lookup(code).is_some_and(|e| e.remedy == Remedy::PowerCycle)
}

/// A sense error as the user reads it: what to do first, then FlexColor's name and the code.
/// What to do comes first so that a line cut short still shows it.
pub struct Describe(pub u16);

impl fmt::Display for Describe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = self.0;
        match lookup(code) {
            Some(e) => write!(f, "{} {} (scanner error {code:04X}).", e.action, e.name),
            // FlexColor shows unknown codes as "key/ASC" in decimal.
            None => write!(
                f,
                "Scan again. If it happens again, turn the scanner off and on. Scanner error \
                 {}/{} ({code:04X}).",
                code >> 8,
                code & 0xFF
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_has_flexcolors_sixteen_codes_once_each() {
        assert_eq!(SENSE_ERRORS.len(), 16);
        let mut codes: Vec<u16> = SENSE_ERRORS.iter().map(|e| e.code).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), 16);
    }

    #[test]
    fn known_codes_name_the_error_and_say_what_to_do() {
        let s = Describe(0x0900).to_string();
        assert!(s.starts_with("Scan again."), "{s}");
        assert!(s.ends_with("White calibration over exposed (scanner error 0900)."));
        let s = Describe(0x0931).to_string();
        assert!(s.starts_with("Carefully remove the holder"), "{s}");
        assert!(s.ends_with("Switch error (scanner error 0931)."), "{s}");
    }

    #[test]
    fn unknown_codes_read_like_flexcolors_key_and_asc() {
        let s = Describe(0x0B47).to_string();
        assert!(s.starts_with("Scan again."), "{s}");
        assert!(s.ends_with("Scanner error 11/71 (0B47)."), "{s}");
    }

    #[test]
    fn only_hardware_and_code_errors_ask_for_a_power_cycle() {
        let cycle: Vec<u16> = SENSE_ERRORS
            .iter()
            .filter(|e| needs_power_cycle(e.code))
            .map(|e| e.code)
            .collect();
        assert_eq!(cycle, [0x0400, 0x0401, 0x0921]);
        assert!(!needs_power_cycle(0x1234));
    }

    #[test]
    fn no_message_uses_an_em_dash() {
        for e in SENSE_ERRORS {
            assert!(!e.name.contains('\u{2014}') && !e.action.contains('\u{2014}'));
        }
    }
}
