//! What a scan does differently on each protocol 2 model, in one table that the scan path, the
//! optics and the simulator read (docs/re/supporting-other-models.md section 4). Addresses are
//! FlexColor 4.8.13's. Only the 848's row has been checked on hardware.

use crate::model::{Model, Protocol, f848};

/// (CCD, optic) carriage positions of the four film focus points, in FlexColor's slot order
/// {3, 16, 7, 18}.
pub type FocusPoints = [(u32, u32); 4];

/// How a protocol 2 model scans film.
#[derive(Clone, Debug, PartialEq)]
pub struct ScanTraits {
    /// Raw lines per delivered line in a final film scan: the drum turns slower and the host
    /// averages the lines back (`StartScanSetup` 0x3a3484). 1 = one to one.
    pub line_factor: f64,
    /// Shortest and longest integration time auto-exposure may end with, in µs at take 1,
    /// divided by the take (`ForcedIntegrationTime` 0x39d440).
    pub integration: (u32, u32),
    /// What the integration time is divided by for the electronic shutter, per take
    /// (`SetCCDShutterTime` 0x392350).
    pub shutter_divisors: [f32; 4],
    /// Lowest take-one dpi each take can expose film at: the lamp is too bright below it
    /// (`ResetResolutionBoundries` 0x3919a8, `NoOfTakes` 0x390738).
    pub take_min_dpi: [f32; 4],
    /// Autofocus runs before the white calibration below this take-one dpi, and that scan never
    /// reuses a calibration (`PerformAutoFocusBeforeWhite` 0x394814). 0 = always after it.
    pub focus_before_white_below: f32,
    /// Dark and white are never reused below this take-one dpi (`ReuseBlackAndWhite` 0x39fce2).
    pub no_reuse_below: f32,
    /// Points on the Focus page: 0 without carriage optics, 8 with a flatbed, whose own four
    /// follow the film's (`FocusPositions` 0x395602).
    pub focus_points: u8,
    /// FlexColor's default for those points (`gDefaultMotorPos` 0x9095a0), and their dpi x 100.
    pub default_points: FocusPoints,
    pub default_points_dpi: [u32; 4],
    /// Drum position of the first film line, and of the long (category 1) holders' first line
    /// (`ReadFlashPositions` 0x3aaf7e).
    pub drum_start: u32,
    pub drum_start_long: u32,
    /// Whether the status page must say "slide mode, table up, no feeder" before a scan: FlexColor
    /// refuses the scan otherwise (`StartScanPrepare` 0x3a6d5c). None = not checked here.
    pub slide_state: Option<bool>,
    /// Main and CCD FPGA versions of the model's bitstreams, as the simulator reports them.
    pub fpga: (u8, u8),
}

/// The 848. FlexColor reads the status page for it too, but this driver never has, and the
/// commands an 848 gets stay the ones checked on hardware.
const F848: ScanTraits = ScanTraits {
    line_factor: 1.0,
    integration: (0, f848::MAX_AUTO_INTEGRATION),
    shutter_divisors: [1.0, 1.2, 1.3, 1.5],
    take_min_dpi: [0.0; 4],
    focus_before_white_below: 0.0,
    no_reuse_below: 0.0,
    focus_points: 4,
    default_points: [
        (289000, 980000),
        (458000, 816000),
        (309000, 514000),
        (51000, 203000),
    ],
    default_points_dpi: [576000, 280000, 144000, 96000],
    drum_start: 15500,
    drum_start_long: 15500,
    slide_state: None,
    fpga: (10, 3),
};

const F646: ScanTraits = ScanTraits {
    line_factor: 2.0,
    slide_state: Some(true),
    ..F848
};

const X1: ScanTraits = ScanTraits {
    line_factor: 5.0 / 3.0,
    focus_before_white_below: 3000.0,
    slide_state: Some(false),
    ..F848
};

const F949: ScanTraits = ScanTraits {
    integration: (0, 12000),
    shutter_divisors: [0.6, 0.6, 0.8, 1.0],
    take_min_dpi: [1500.0, 1900.0, 2300.0, 2900.0],
    focus_before_white_below: 3000.0,
    no_reuse_below: 3000.0,
    slide_state: Some(false),
    fpga: (13, 5),
    ..F848
};

const X5: ScanTraits = ScanTraits {
    integration: (0, 8000),
    take_min_dpi: [1940.0, 2300.0, 2700.0, 3100.0],
    ..F949
};

/// Its optics do not move. FlexColor still works out carriage positions from points it does not
/// have; this driver sends 0.
const F343: ScanTraits = ScanTraits {
    integration: (50000, 90000),
    focus_points: 0,
    default_points: [(0, 0); 4],
    default_points_dpi: [0; 4],
    drum_start: 48500,
    drum_start_long: 20500,
    ..F848
};

/// Film only: the flatbed is another scan path.
const F2848: ScanTraits = ScanTraits {
    focus_points: 8,
    default_points: [
        (131500, 713624),
        (302000, 552500),
        (236400, 375200),
        (154200, 252600),
    ],
    default_points_dpi: [576000, 280000, 180000, 144000],
    drum_start: 16000,
    drum_start_long: 16000,
    slide_state: Some(false),
    ..F848
};

impl ScanTraits {
    /// Raw lines per delivered line of this kind of scan: [`ScanTraits::line_factor`] for final
    /// film scans, else 1.
    pub fn line_factor_for(&self, preview: bool, reflective: bool) -> f64 {
        if preview || reflective {
            1.0
        } else {
            self.line_factor
        }
    }

    /// The integration limits at `take`.
    pub fn integration_at(&self, take: u8) -> (u32, u32) {
        let t = u32::from(take.max(1));
        (self.integration.0 / t, self.integration.1 / t)
    }

    /// First step of the electronic shutter, in percent, when the shortest integration still
    /// saturates (`AdjustIntegrationTime` 0x39e2fe): more the wider the field is.
    pub fn first_shutter(&self, take_one_dpi: f32) -> u8 {
        let min = self.take_min_dpi[0];
        if take_one_dpi <= 0.0 || min <= take_one_dpi {
            5
        } else {
            ((min - take_one_dpi) * 20.0 / min + 1.0) as u8 * 5
        }
    }
}

impl Model {
    /// How this model scans. Protocol 1 has its own scan path, and the RF no scan path yet: both
    /// give the 848's.
    pub fn scan_traits(self) -> &'static ScanTraits {
        match self {
            Model::F646 => &F646,
            Model::X1 => &X1,
            Model::F949 => &F949,
            Model::X5 => &X5,
            Model::F343 => &F343,
            Model::F2848 => &F2848,
            _ => &F848,
        }
    }

    /// The takes usable for a frame whose field is `take_one_dpi` across: all of them, or only
    /// the finer ones where the model's lamp is too bright for the wider bins.
    pub fn takes_at(self, take_one_dpi: f32, reflective: bool) -> &'static [u8] {
        let all = self.takes();
        if self.protocol() == Protocol::One || reflective {
            return all;
        }
        let n = self
            .scan_traits()
            .take_min_dpi
            .iter()
            .rposition(|min| *min <= take_one_dpi + 0.5)
            .map_or(1, |i| i + 1);
        &all[..n]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_field_leaves_the_bright_scanners_fewer_takes() {
        // 4x5 is 2040 dpi, 60x60 is 3200.
        assert_eq!(Model::F848.takes_at(2040.0, false), [1, 2, 3, 4]);
        assert_eq!(Model::F949.takes_at(2040.0, false), [1, 2]);
        assert_eq!(Model::X5.takes_at(2040.0, false), [1]);
        assert_eq!(Model::F949.takes_at(3200.0, false), [1, 2, 3, 4]);
        assert_eq!(Model::X5.takes_at(960.0, true), [1, 2, 3, 4]);
        assert_eq!(Model::X5.takes_at(960.0, false), [1]);
    }

    #[test]
    fn the_shutter_starts_further_closed_on_a_field_too_wide() {
        assert_eq!(Model::F848.scan_traits().first_shutter(960.0), 5);
        assert_eq!(Model::F949.scan_traits().first_shutter(3200.0), 5);
        assert_eq!(Model::F949.scan_traits().first_shutter(960.0), 40);
    }
}
