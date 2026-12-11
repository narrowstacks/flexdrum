//! When a scan batch starts a new roll (#320). A roll is one strip of film: a batch of another
//! film type or another film size cannot be on the roll the last batch was on, so it opens a new
//! one instead of carrying on the old roll's stock and frame numbers. A holder change alone keeps
//! the roll: the same film is often moved between holders.
//!
//! The first batch after the user picks or starts a roll never breaks it: picking the roll says
//! what is loaded.

use flexdrum_imaging::catalog::Roll;
use flexdrum_imaging::develop::Film;
use flexdrum_imaging::stocks::{Stock, StockDb};
use serde::{Deserialize, Serialize};

use super::film_name;
use super::roll::successor;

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

    pub fn label(self) -> String {
        match self {
            Gauge::Small => crate::t!("gauge-small"),
            Gauge::Medium => crate::t!("gauge-medium"),
            Gauge::Large => crate::t!("gauge-large"),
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

/// What a batch about to scan does to the current roll.
#[derive(Debug)]
pub struct BatchStart {
    /// The roll it opens instead of `current` (a [`successor`] with [`clear_unshared`] applied),
    /// when it cannot be on the current roll's film.
    pub new_roll: Option<Roll>,
    /// For the status line: the break, and a roll stock that does not suit the batch's film type.
    pub note: Option<String>,
}

/// Whether the batch `next` stays on `current` (the batch before it on that roll was `last`),
/// and what the status line says about it. `stocks` names the film types of the rolls' stocks.
pub fn start_batch(
    current: &Roll,
    last: Option<&RollBatch>,
    next: &RollBatch,
    stocks: &StockDb,
) -> BatchStart {
    let stock = |r: &Roll| -> Option<&Stock> { stocks.find(r.stock.as_deref()?) };
    let mut new_roll = None;
    let mut note = None;
    if let Some(change) = roll_break(last, next)
        && let Some(last) = last
    {
        let mut roll = successor(current);
        clear_unshared(&mut roll, last, next, stock(current).map(Stock::film));
        log::info!(
            "roll {} -> {}: {:?} ({:?} -> {:?})",
            current.id,
            roll.id,
            change,
            last,
            next
        );
        note = Some(format!(
            "{} ({}).",
            break_note(change, last, next),
            roll.title()
        ));
        new_roll = Some(roll);
    }
    // A stock for another film type (a slide stock on a negative setting) is not stamped
    // silently.
    if let Some(stock) = stock(new_roll.as_ref().unwrap_or(current))
        && stock.film() != next.film
    {
        log::warn!(
            "roll stock {} is {:?}, batch is {:?}",
            stock.name,
            stock.film(),
            next.film
        );
        let warn = crate::t!(
            "roll-film-mismatch",
            stock = stock.name.as_str(),
            kind = crate::labels::stock_type_inline(stock.kind),
            film = film_name(next.film).to_lowercase()
        );
        note = Some(match note {
            Some(n) => format!("{n} {warn}"),
            None => warn,
        });
    }
    BatchStart { new_roll, note }
}

/// The status line's note on a break.
pub fn break_note(change: Change, last: &RollBatch, next: &RollBatch) -> String {
    let what = match change {
        Change::Film => crate::t!(
            "roll-break-film",
            from = film_name(last.film),
            to = film_name(next.film)
        ),
        Change::Format => crate::t!(
            "roll-break-size",
            from = last.gauge.map_or_else(|| "?".into(), Gauge::label),
            to = next.gauge.map_or_else(|| "?".into(), Gauge::label)
        ),
    };
    crate::t!("roll-break", what = what)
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

    fn roll(stock: &str) -> Roll {
        let mut r = Roll::new("2026-040");
        r.id = "R1".into();
        r.stock = Some(stock.into());
        r.camera = Some("Nikon F3".into());
        r
    }

    #[test]
    fn a_batch_on_the_same_film_keeps_the_roll_without_a_note() {
        let db = StockDb::built_in();
        let a = batch("135 strip", Film::ColorNegative, Gauge::Small);
        let start = start_batch(&roll("Portra 400"), Some(&a), &a.clone(), &db);
        assert!(start.new_roll.is_none());
        assert_eq!(start.note, None);
    }

    #[test]
    fn a_break_opens_the_next_roll_and_says_why() {
        let db = StockDb::built_in();
        let slides = batch("Custom holder 1-1", Film::Positive, Gauge::Small);
        let neg = batch("60x60x3", Film::ColorNegative, Gauge::Medium);
        let start = start_batch(&roll("Portra 400"), Some(&slides), &neg, &db);
        let new = start.new_roll.expect("a new roll");
        assert_ne!(new.id, "R1");
        assert_eq!(new.label, "2026-041");
        // The stock suits the new film type; the camera went with the film size.
        assert_eq!(new.stock.as_deref(), Some("Portra 400"));
        assert_eq!(new.camera, None);
        assert_eq!(
            start.note.as_deref(),
            Some("New roll: film type changed from Positive to Color negative (2026-041).")
        );
    }

    #[test]
    fn a_stock_of_another_film_type_is_noted() {
        let db = StockDb::built_in();
        let stock = db.find("Portra 400").unwrap();
        let bw = batch("135 strip", Film::BwNegative, Gauge::Small);
        // No last batch: the roll stays, the stock does not suit the scans.
        let start = start_batch(&roll("Portra 400"), None, &bw, &db);
        assert!(start.new_roll.is_none());
        assert_eq!(
            start.note,
            Some(format!(
                "The roll's film {} is {}, the scans are set to b&w negative.",
                stock.name,
                stock.kind.label().to_lowercase()
            ))
        );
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
