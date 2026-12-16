//! Settings > Application > Animations (issue 685): one switch for every animation in the app.
//! Off, the app draws as with the system's reduced motion, which every animation already
//! follows (the Scan pulse, spinners, the live scan, the Library's stacks). On, the system's
//! own choice stands.

use gpui_kit::*;

/// The system's reduced motion, as it was before the app first changed it.
struct System(bool);

impl Global for System {}

/// Whether motion is reduced when the user wants animations (`animations`) or not, and the
/// system asks for reduced motion (`system`) or not.
pub(super) fn reduced(animations: bool, system: bool) -> bool {
    system || !animations
}

/// Applies the Animations setting.
pub(super) fn apply(animations: bool, cx: &mut App) {
    if !cx.has_global::<System>() {
        let system = cx.reduce_motion();
        cx.set_global(System(system));
    }
    let system = cx.global::<System>().0;
    cx.set_reduce_motion(reduced(animations, system));
}

#[cfg(test)]
mod tests {
    use super::reduced;

    #[test]
    fn off_or_the_system_reduces_motion() {
        assert!(!reduced(true, false));
        assert!(reduced(false, false));
        assert!(reduced(true, true));
        assert!(reduced(false, true));
    }
}
