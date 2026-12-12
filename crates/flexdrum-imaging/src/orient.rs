//! Orientation: the quarter turns and left-right mirror of FlexColor's `Rotation`/`Mirror` keys
//! (the image description of a setting), as a value that composes, maps points and sizes, and
//! turns images. The one place those keys are read and written. Skew (fine rotation) is separate,
//! see `develop::skew` and `straighten`.

use crate::image::Image;
use crate::settings::ImageSetting;

/// A quarter-turn orientation: mirror (left to right), then `turns` quarter turns clockwise, as
/// FlexColor's `Mirror`/`Rotation` keys and `develop::orient_image` apply them. Maps film
/// (scanner) space to the space shown or written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Orient {
    pub turns: u8,
    pub mirror: bool,
}

impl Orient {
    pub const IDENTITY: Orient = Orient {
        turns: 0,
        mirror: false,
    };

    /// The orientation a FlexColor setting asks for.
    pub fn of_setting(s: &ImageSetting) -> Orient {
        let Some(d) = &s.description else {
            return Self::IDENTITY;
        };
        Orient {
            turns: d.rotation.unwrap_or(0).clamp(0, 3) as u8,
            mirror: d.mirror.unwrap_or(false),
        }
    }

    /// `s` with this orientation in FlexColor's `Rotation`/`Mirror` keys. A setting without an
    /// image description stays without one when there is nothing to store.
    pub fn apply_to(self, mut s: ImageSetting) -> ImageSetting {
        if s.description.is_none() && self == Orient::IDENTITY {
            return s;
        }
        let mut d = s.description.take().unwrap_or_default();
        d.rotation = Some(i64::from(self.turns % 4));
        d.mirror = Some(self.mirror);
        s.description = Some(d);
        s
    }

    /// Then `quarter` more quarter turns clockwise on screen (negative: counterclockwise).
    pub fn rotated(self, quarter: i64) -> Orient {
        Orient {
            turns: (i64::from(self.turns) + quarter).rem_euclid(4) as u8,
            ..self
        }
    }

    /// Then flipped left to right on screen. Mirroring first and rotating after, a screen flip
    /// toggles the mirror and reverses the turns.
    pub fn flipped(self) -> Orient {
        Orient {
            turns: (4 - self.turns % 4) % 4,
            mirror: !self.mirror,
        }
    }

    /// The orientation that undoes this one.
    pub fn inverse(self) -> Orient {
        Orient {
            turns: if self.mirror {
                self.turns % 4
            } else {
                (4 - self.turns % 4) % 4
            },
            mirror: self.mirror,
        }
    }

    /// `self` applied after `first`.
    pub fn after(self, first: Orient) -> Orient {
        // R^a M^m R^b M^n: moving R^b past a mirror reverses it.
        let b = i64::from(first.turns);
        let turns = i64::from(self.turns) + if self.mirror { -b } else { b };
        Orient {
            turns: turns.rem_euclid(4) as u8,
            mirror: self.mirror != first.mirror,
        }
    }

    /// Quarter turns that swap width and height.
    pub fn swaps(self) -> bool {
        self.turns % 2 == 1
    }

    /// A size in film orientation as it comes out.
    pub fn size<T>(self, (w, h): (T, T)) -> (T, T) {
        if self.swaps() { (h, w) } else { (w, h) }
    }

    /// A point in 0..1 film space (x across a row, y down the rows) to oriented space.
    pub fn point(self, (mut x, y): (f32, f32)) -> (f32, f32) {
        if self.mirror {
            x = 1.0 - x;
        }
        match self.turns % 4 {
            0 => (x, y),
            1 => (1.0 - y, x),
            2 => (1.0 - x, 1.0 - y),
            _ => (y, 1.0 - x),
        }
    }

    /// An image in film orientation, oriented.
    pub fn image(self, mut img: Image) -> Image {
        let turns = self.turns % 4;
        if img.width == 0 && !self.swaps() {
            return img;
        }
        // A mirror followed by a half turn is just a vertical flip.
        if turns == 2 {
            if self.mirror {
                let mut rows = img.data.chunks_exact_mut(img.width * 3);
                while let (Some(top), Some(bottom)) = (rows.next(), rows.next_back()) {
                    top.swap_with_slice(bottom);
                }
            } else {
                img.data.as_chunks_mut::<3>().0.reverse();
            }
            return img;
        }
        if self.mirror {
            for y in 0..img.height {
                img.row_mut(y).as_chunks_mut::<3>().0.reverse();
            }
        }
        if turns == 0 {
            img
        } else {
            img.rotate(u32::from(turns))
        }
    }

    /// "r1", "r3m": quarter turns and mirror, for state dumps.
    pub fn code(self) -> String {
        format!("r{}{}", self.turns % 4, if self.mirror { "m" } else { "" })
    }

    /// "90° right, flipped"; empty when upright.
    pub fn label(self) -> String {
        let turn = match self.turns % 4 {
            0 => "",
            1 => "90° right",
            2 => "180°",
            _ => "90° left",
        };
        match (turn, self.mirror) {
            ("", false) => String::new(),
            ("", true) => "flipped".into(),
            (t, false) => t.into(),
            (t, true) => format!("{t}, flipped"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_orients() -> Vec<Orient> {
        (0..8)
            .map(|k| Orient {
                turns: k % 4,
                mirror: k >= 4,
            })
            .collect()
    }

    #[test]
    fn orientation_preserves_pixels_and_reuses_non_transposed_storage() {
        for (w, h) in [(0, 3), (3, 0), (1, 5), (4, 3), (3, 4)] {
            for a in all_orients() {
                let mut img = Image::new(w, h);
                for (i, v) in img.data.iter_mut().enumerate() {
                    *v = i as u16;
                }
                let expected =
                    if a.mirror { img.mirror() } else { img.clone() }.rotate(u32::from(a.turns));
                let ptr = img.data.as_ptr();
                let out = a.image(img);
                assert_eq!(out, expected, "{a:?}");
                if !a.swaps() {
                    assert_eq!(out.data.as_ptr(), ptr);
                }
            }
        }
    }

    #[test]
    fn orientations_compose_invert_and_match_image_rotation() {
        let img = {
            let mut i = Image::new(3, 2);
            for (k, v) in i.data.iter_mut().enumerate() {
                *v = k as u16;
            }
            i
        };
        for a in all_orients() {
            assert_eq!(a.inverse().after(a), Orient::IDENTITY, "{a:?}");
            assert_eq!(a.after(a.inverse()), Orient::IDENTITY, "{a:?}");
            assert_eq!(a.rotated(1).rotated(-1), a);
            assert_eq!(a.flipped().flipped(), a);
            for b in all_orients() {
                // Composition agrees with doing the images one after the other.
                let two = b.image(a.image(img.clone()));
                assert_eq!(b.after(a).image(img.clone()).data, two.data, "{a:?} {b:?}");
                // And with mapping points.
                let p = (0.2, 0.7);
                let (x, y) = b.after(a).point(p);
                let (x2, y2) = b.point(a.point(p));
                assert!((x - x2).abs() < 1e-6 && (y - y2).abs() < 1e-6);
            }
            // Points map like the pixels of `Image::rotate` / `mirror`.
            let out = a.image(img.clone());
            for (px, py) in [(0usize, 0usize), (2, 0), (1, 1)] {
                let (u, v) = a.point(((px as f32 + 0.5) / 3.0, (py as f32 + 0.5) / 2.0));
                let (ox, oy) = (
                    (u * out.width as f32) as usize,
                    (v * out.height as f32) as usize,
                );
                assert_eq!(out.pixel(ox, oy), img.pixel(px, py), "{a:?}");
            }
        }
        // A screen flip of a quarter-turned output is still a left-right flip on screen.
        let q = Orient::IDENTITY.rotated(1);
        let f = q.flipped();
        assert_eq!(f.point((0.25, 0.5)).0, 1.0 - q.point((0.25, 0.5)).0);
        assert_eq!(f.point((0.25, 0.5)).1, q.point((0.25, 0.5)).1);
    }
}
