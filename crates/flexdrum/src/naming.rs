//! Scan file names: `flexdrum_imaging::naming` (templates, presets, conflict policies, counters,
//! the codes variables expand to).

pub use flexdrum_imaging::naming::*;

#[cfg(test)]
mod tests {
    use super::*;

    // Also guards issue #131: a new #[test] in this crate's lib target must compile.
    #[test]
    fn reexports_the_imaging_naming_api() {
        assert_eq!(safe_component("a/b:c"), "a_b_c");
        assert!(Conflict::from_id(Conflict::ALL[0].id()).is_some());
    }
}
