//! Film type Auto: a guess at what film a preview shows, from its colors alone.
//!
//! - A color negative's orange mask holds back blue (and some green) everywhere on the film, so
//!   the typical film pixel transmits far less blue than red.
//! - Film whose pixels are nearly neutral is B&W. Negative is the guess: B&W slides are rare,
//!   and the colors cannot tell the two apart; the user picks B&W positive by hand.
//! - Anything else is a positive (slide).
//!
//! Works on the linear scan (0..16383). The holder mask (near black) and open light (near full
//! scale) are left out, so only film counts.

use crate::develop::Film;
use crate::helpers::median_high;
use crate::image::Image;

/// Long side of the work copy, pixels.
const WORK_SIDE: usize = 300;
/// Full scale of the linear scan.
const FULL: f32 = 16383.0;
/// Pixels darker than this in every channel are holder mask or opaque film, share of full scale.
const DARK: f32 = 0.01;
/// Pixels brighter than this in every channel are open light around the film.
const OPEN: f32 = 0.97;
/// Median blue over red below this is an orange mask.
const ORANGE_BLUE: f32 = 0.55;
/// Median chroma ((max - min) / max) below this is B&W film.
const GRAY_CHROMA: f32 = 0.06;
/// Fewest film pixels worth a guess.
const MIN_PIXELS: usize = 200;

/// Why Film type Auto picked a film, or why it made no guess. The app shows each one in the UI
/// language; [`Clue::as_str`] is the English for logs and `flexctl`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clue {
    /// The film shows an orange mask: color negative.
    OrangeBase,
    /// The film is nearly neutral: B&W negative.
    NeutralFilm,
    /// The film has color but no orange mask: positive.
    NoOrangeMask,
    /// Too little film showed to guess.
    TooLittleFilm,
}

impl Clue {
    pub fn as_str(self) -> &'static str {
        match self {
            Clue::OrangeBase => "orange film base",
            Clue::NeutralFilm => "neutral film",
            Clue::NoOrangeMask => "no orange mask",
            Clue::TooLittleFilm => "not enough film in view",
        }
    }
}

/// What Film type Auto picked, and why.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FilmGuess {
    pub film: Film,
    pub why: Clue,
    /// False when too little film showed to guess; `film` is then the fallback given.
    pub sure: bool,
}

/// Guesses the film on a linear scan, or returns `fallback` (not sure) when too little film
/// shows.
pub fn guess(image: &Image, fallback: Film) -> FilmGuess {
    let work = image.downscale(WORK_SIDE);
    let mut blue = Vec::new();
    let mut chroma = Vec::new();
    for px in work.data.as_chunks::<3>().0 {
        let [r, g, b] = px.map(|v| f32::from(v) / FULL);
        let (lo, hi) = (r.min(g).min(b), r.max(g).max(b));
        if hi < DARK || lo > OPEN || r < DARK {
            continue;
        }
        blue.push(b / r);
        chroma.push((hi - lo) / hi);
    }
    if blue.len() < MIN_PIXELS {
        return FilmGuess {
            film: fallback,
            why: Clue::TooLittleFilm,
            sure: false,
        };
    }
    let (Some(b), Some(c)) = (median_high(&mut blue), median_high(&mut chroma)) else {
        unreachable!("at least MIN_PIXELS samples");
    };
    let (film, why) = if b < ORANGE_BLUE {
        (Film::ColorNegative, Clue::OrangeBase)
    } else if c < GRAY_CHROMA {
        (Film::BwNegative, Clue::NeutralFilm)
    } else {
        (Film::Positive, Clue::NoOrangeMask)
    };
    FilmGuess {
        film,
        why,
        sure: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 200 x 150 scan: a black holder border 10 px wide around film filled by `film(x, y)`.
    fn scan(film: impl Fn(usize, usize) -> [f32; 3]) -> Image {
        let (w, h) = (200, 150);
        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let border = x < 10 || y < 10 || x >= w - 10 || y >= h - 10;
                let p = if border { [0.002; 3] } else { film(x, y) };
                let i = (y * w + x) * 3;
                for c in 0..3 {
                    img.data[i + c] = (p[c] * FULL) as u16;
                }
            }
        }
        img
    }

    /// A ramp of `k` from 0.2 to 0.8 across the frame.
    fn ramp(x: usize) -> f32 {
        0.2 + 0.6 * x as f32 / 200.0
    }

    #[test]
    fn an_orange_mask_is_a_color_negative() {
        let img = scan(|x, y| {
            let k = ramp(x) * (0.8 + 0.2 * (y % 7) as f32 / 7.0);
            [k, k * 0.6, k * 0.35]
        });
        let g = guess(&img, Film::Positive);
        assert_eq!((g.film, g.sure), (Film::ColorNegative, true));
    }

    #[test]
    fn neutral_film_is_a_bw_negative() {
        let img = scan(|x, _| {
            let k = ramp(x);
            [k, k * 0.99, k * 0.98]
        });
        assert_eq!(guess(&img, Film::Positive).film, Film::BwNegative);
    }

    #[test]
    fn colorful_film_without_a_mask_is_a_positive() {
        // Sky, foliage and skin: blue is not held back across the film.
        let img = scan(|x, y| match (x / 60 + y / 50) % 3 {
            0 => [0.3, 0.5, 0.8],
            1 => [0.2, 0.6, 0.25],
            _ => [0.7, 0.5, 0.4],
        });
        assert_eq!(guess(&img, Film::ColorNegative).film, Film::Positive);
    }

    #[test]
    fn an_empty_holder_keeps_the_fallback() {
        let img = scan(|_, _| [0.002; 3]);
        let g = guess(&img, Film::BwPositive);
        assert_eq!((g.film, g.sure), (Film::BwPositive, false));
    }
}
