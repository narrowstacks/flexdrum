//! When a scan batch starts a new roll (#320). A roll is one strip of film: a batch of another
//! film type or another film size cannot be on the roll the last batch was on, so it opens a new
//! one instead of carrying on the old roll's stock and frame numbers. A holder change alone keeps
//! the roll: the same film is often moved between holders.
//!
//! The first batch after the user picks or starts a roll never breaks it: picking the roll says
//! what is loaded.

use flexdrum_imaging::catalog::Roll;
use flexdrum_imaging::develop::Film;
use serde::{Deserialize, Serialize};

use super::film_name;

/// The film size a crop must be on, from its shorter side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Gauge {
    /// 35 mm and smaller.
    Small,
    /// 120 and 220 roll film.
    Medium,
    /// Sheet film and prints.
    Large,
}

impl Gauge {
    /// The gauge of a crop `short_cm` across its shorter side. 35 mm film is 3.5 cm wide and
    /// 120 film 6.1 cm, so a crop of a whole strip stays under each bound.
    pub fn of_short_side(short_cm: f32) -> Gauge {
        if short_cm < 3.8 {
            Gauge::Small
        } else if short_cm < 7.5 {
            Gauge::Medium
        } else {
            Gauge::Large
        }
    }

    /// The gauge of a batch: its largest crop's, so a detail crop does not read as smaller film.
    pub fn of_crops(sizes_cm: impl IntoIterator<Item = (f32, f32)>) -> Option<Gauge> {
        sizes_cm
            .into_iter()
            .map(|(w, h)| w.min(h))
            .reduce(f32::max)
            .map(Gauge::of_short_side)
    }

    pub fn label(self) -> &'static str {
        match self {
            Gauge::Small => "35 mm",
            Gauge::Medium => "medium format",
            Gauge::Large => "sheet film",
        }
    }
}

/// What a batch scanned onto a roll was: kept for the next batch to compare with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RollBatch {
    /// The roll's id.
    pub roll: String,
    /// The holder (frame) name: logged, not compared.
    pub holder: String,
    pub film: Film,
    pub gauge: Option<Gauge>,
}

/// Why a batch starts a new roll.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Film,
    Format,
}

/// What changed since `last`, the batch scanned onto the current roll before `next`: None keeps
/// `next` on the roll. No last batch, or one of another roll (the user picked this one since),
/// keeps it too.
pub fn roll_break(last: Option<&RollBatch>, next: &RollBatch) -> Option<Change> {
    let last = last.filter(|l| l.roll == next.roll)?;
    if last.film != next.film {
        Some(Change::Film)
    } else if last.gauge.is_some() && next.gauge.is_some() && last.gauge != next.gauge {
        Some(Change::Format)
    } else {
        None
    }
}

/// Clears from `roll`, opened after a break from `last` to `next`, what the new film does not
/// share: the stock and its speeds unless it suits `next`'s film type (an unknown stock stays
/// only when the film type did not change), and the camera, lens and format when the film size
/// changed. The user picks them for the new roll.
pub fn clear_unshared(
    roll: &mut Roll,
    last: &RollBatch,
    next: &RollBatch,
    stock_film: Option<Film>,
) {
    let keep_stock = match stock_film {
        Some(f) => f == next.film,
        None => last.film == next.film,
    };
    if !keep_stock {
        roll.stock = None;
        roll.iso_box = None;
        roll.ei = None;
    }
    if last.gauge != next.gauge {
        roll.camera = None;
        roll.lens = None;
        roll.format = None;
    }
}

/// The status line's note on a break.
pub fn break_note(change: Change, last: &RollBatch, next: &RollBatch) -> String {
    let what = match change {
        Change::Film => format!(
            "film type changed from {} to {}",
            film_name(last.film),
            film_name(next.film)
        ),
        Change::Format => format!(
            "film size changed from {} to {}",
            last.gauge.map_or("?", Gauge::label),
            next.gauge.map_or("?", Gauge::label)
        ),
    };
    format!("New roll: {what}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch(holder: &str, film: Film, gauge: Gauge) -> RollBatch {
        RollBatch {
            roll: "R1".into(),
            holder: holder.into(),
            film,
            gauge: Some(gauge),
        }
    }

    #[test]
    fn the_next_batch_in_the_same_holder_and_film_stays_on_the_roll() {
        let a = batch("60x60x3", Film::ColorNegative, Gauge::Medium);
        assert_eq!(roll_break(Some(&a), &a.clone()), None);
    }

    #[test]
    fn the_same_film_in_another_holder_stays_on_the_roll() {
        let a = batch("Custom holder 1-1", Film::Positive, Gauge::Small);
        let b = batch("135 strip", Film::Positive, Gauge::Small);
        assert_eq!(roll_break(Some(&a), &b), None);
    }

    #[test]
    fn a_holder_change_with_another_film_size_starts_a_roll() {
        let a = batch("Custom holder 1-1", Film::ColorNegative, Gauge::Small);
        let b = batch("60x60x3", Film::ColorNegative, Gauge::Medium);
        assert_eq!(roll_break(Some(&a), &b), Some(Change::Format));
    }

    #[test]
    fn a_film_type_change_starts_a_roll() {
        let neg = batch("60x60x3", Film::ColorNegative, Gauge::Medium);
        let pos = batch("60x60x3", Film::Positive, Gauge::Medium);
        let bw = batch("60x60x3", Film::BwNegative, Gauge::Medium);
        assert_eq!(roll_break(Some(&pos), &neg), Some(Change::Film));
        assert_eq!(roll_break(Some(&neg), &bw), Some(Change::Film));
    }

    #[test]
    fn a_film_size_change_starts_a_roll() {
        let a = batch("Universal", Film::ColorNegative, Gauge::Small);
        let b = batch("Universal", Film::ColorNegative, Gauge::Medium);
        assert_eq!(roll_break(Some(&a), &b), Some(Change::Format));
        let unknown = RollBatch { gauge: None, ..b };
        assert_eq!(roll_break(Some(&a), &unknown), None);
    }

    #[test]
    fn the_first_batch_on_a_picked_roll_never_breaks_it() {
        let a = batch("Custom holder 1-1", Film::Positive, Gauge::Small);
        let b = batch("60x60x3", Film::ColorNegative, Gauge::Medium);
        assert_eq!(roll_break(None, &b), None);
        let other = RollBatch {
            roll: "R0".into(),
            ..a
        };
        assert_eq!(roll_break(Some(&other), &b), None);
    }

    /// Issue #320: three 35 mm slides, then 645 color negatives in the 60x60x3 holder, then B&W.
    #[test]
    fn the_december_session_opens_three_rolls() {
        let slides = batch("Custom holder 1-1", Film::Positive, Gauge::Small);
        let neg = batch("60x60x3", Film::ColorNegative, Gauge::Medium);
        let bw = batch("60x60x3", Film::BwNegative, Gauge::Medium);
        assert!(roll_break(Some(&slides), &neg).is_some());
        assert!(roll_break(Some(&neg), &bw).is_some());
    }

    #[test]
    fn gauges_read_from_crop_sizes() {
        // The session's crops in cm: 35 mm slides, 645 and 6x9 frames.
        assert_eq!(Gauge::of_crops([(2.47, 3.75)]), Some(Gauge::Small));
        assert_eq!(Gauge::of_crops([(5.78, 4.51)]), Some(Gauge::Medium));
        assert_eq!(Gauge::of_crops([(5.76, 8.46)]), Some(Gauge::Medium));
        assert_eq!(Gauge::of_crops([(9.5, 12.0)]), Some(Gauge::Large));
        // A detail crop beside a whole frame reads as the frame.
        assert_eq!(
            Gauge::of_crops([(1.5, 2.0), (5.6, 5.6)]),
            Some(Gauge::Medium)
        );
        assert_eq!(Gauge::of_crops([]), None);
    }

    #[test]
    fn a_new_roll_drops_a_stock_that_does_not_suit_it() {
        let slides = batch("Custom holder 1-1", Film::Positive, Gauge::Small);
        let neg = batch("60x60x3", Film::ColorNegative, Gauge::Medium);
        let mut r = Roll::new("");
        r.stock = Some("Kodak Ektachrome E100".into());
        r.ei = Some(100);
        r.camera = Some("Nikon F3".into());
        r.photographer = Some("A".into());
        clear_unshared(&mut r, &slides, &neg, Some(Film::Positive));
        assert_eq!((r.stock, r.ei, r.camera), (None, None, None));
        assert_eq!(r.photographer.as_deref(), Some("A"));
    }

    #[test]
    fn a_new_roll_keeps_a_stock_that_suits_it() {
        let a = batch("Custom holder 1-1", Film::ColorNegative, Gauge::Small);
        let b = batch("135 strip", Film::ColorNegative, Gauge::Small);
        let mut r = Roll::new("");
        r.stock = Some("Kodak Gold 200".into());
        r.camera = Some("Nikon F3".into());
        clear_unshared(&mut r, &a, &b, Some(Film::ColorNegative));
        assert_eq!(r.stock.as_deref(), Some("Kodak Gold 200"));
        assert_eq!(r.camera.as_deref(), Some("Nikon F3"));
        // An unknown stock goes with a film type change.
        let bw = batch("135 strip", Film::BwNegative, Gauge::Small);
        let mut r = Roll::new("");
        r.stock = Some("Mystery 400".into());
        clear_unshared(&mut r, &b, &bw, None);
        assert_eq!(r.stock, None);
    }
}
