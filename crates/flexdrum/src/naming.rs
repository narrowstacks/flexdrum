//! Scan file names: the app's side of `flexdrum_imaging::naming` (templates, presets, conflict
//! policies, counters), with the codes the app's own types give.

use crate::batch::Orient;

pub use flexdrum_imaging::naming::*;

/// The output orientation for a file name: degrees clockwise after "r", "m" when flipped left to
/// right first, empty when upright: "", "r90", "r180", "r270", "m", "r90m".
pub fn rotation_code(o: Orient) -> String {
    let turn = match o.turns % 4 {
        0 => String::new(),
        t => format!("r{}", u32::from(t) * 90),
    };
    format!("{turn}{}", if o.mirror { "m" } else { "" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use flexdrum_imaging::develop::{EngineKind, Film};

    #[test]
    fn rotation_codes() {
        assert_eq!(rotation_code(Orient::IDENTITY), "");
        let r1 = Orient::IDENTITY.rotated(1);
        assert_eq!(rotation_code(r1), "r90");
        assert_eq!(rotation_code(r1.rotated(1)), "r180");
        assert_eq!(rotation_code(r1.rotated(2)), "r270");
        assert_eq!(rotation_code(Orient::IDENTITY.flipped()), "m");
        assert_eq!(
            rotation_code(Orient {
                turns: 1,
                mirror: true
            }),
            "r90m"
        );
        assert_eq!(rotation_code(Orient::IDENTITY.rotated(-1)), "r270");
        assert_eq!(film_code(Film::BwPositive), "bwpos");
        assert_eq!(engine_code(EngineKind::Print), "print");
    }
}
