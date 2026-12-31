//! Length units for numbers the user reads and types (FlexColor's Units menu): crop place and
//! size, and the grid spacing. Everything is stored in millimetres or cm; units only convert at
//! the edges.

/// A length unit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Units {
    #[default]
    Mm,
    Cm,
    Inch,
    /// Pixels of the finished scan (needs the scan's resolution).
    Pixels,
}

impl Units {
    pub const ALL: [Units; 4] = [Units::Mm, Units::Cm, Units::Inch, Units::Pixels];

    /// Abbreviation shown after a number ("12.5 mm").
    pub fn label(self) -> String {
        match self {
            Units::Mm => crate::t!("units-mm"),
            Units::Cm => crate::t!("units-cm"),
            Units::Inch => crate::t!("units-inch"),
            Units::Pixels => crate::t!("units-pixels"),
        }
    }

    /// Name for Settings.
    pub fn name(self) -> String {
        match self {
            Units::Mm => crate::t!("units-mm-name"),
            Units::Cm => crate::t!("units-cm-name"),
            Units::Inch => crate::t!("units-inch-name"),
            Units::Pixels => crate::t!("units-pixels-name"),
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Units::Mm => "mm",
            Units::Cm => "cm",
            Units::Inch => "in",
            Units::Pixels => "px",
        }
    }

    fn decimals(self) -> usize {
        match self {
            Units::Mm => 1,
            Units::Cm => 2,
            Units::Inch => 3,
            Units::Pixels => 0,
        }
    }

    /// This unit in millimetres; pixels need `px_per_mm`.
    fn mm_per_unit(self, px_per_mm: Option<f32>) -> Option<f32> {
        match self {
            Units::Mm => Some(1.0),
            Units::Cm => Some(10.0),
            Units::Inch => Some(25.4),
            Units::Pixels => px_per_mm.filter(|p| *p > 0.0).map(|p| 1.0 / p),
        }
    }

    /// The unit to show lengths in: pixels fall back to millimetres when the resolution is
    /// not known.
    pub fn usable(self, px_per_mm: Option<f32>) -> Units {
        match self.mm_per_unit(px_per_mm) {
            Some(_) => self,
            None => Units::Mm,
        }
    }

    /// `mm` in this unit.
    pub fn from_mm(self, mm: f32, px_per_mm: Option<f32>) -> f32 {
        mm / self.mm_per_unit(px_per_mm).unwrap_or(1.0)
    }

    /// `mm` as text in this unit, without the unit's name.
    pub fn format(self, mm: f32, px_per_mm: Option<f32>) -> String {
        let u = self.usable(px_per_mm);
        format!("{:.*}", u.decimals(), u.from_mm(mm, px_per_mm))
    }

    /// A length of `mm` for a label, without the unit's name: about 0.1 mm exact, so that it is
    /// short. A field shows more ([`Self::format`]).
    pub fn show(self, mm: f32, px_per_mm: Option<f32>) -> String {
        let u = self.usable(px_per_mm);
        let places = match u {
            Units::Inch | Units::Cm => 2,
            Units::Mm => 1,
            Units::Pixels => 0,
        };
        crate::i18n::decimal(u.from_mm(mm, px_per_mm).into(), places)
    }

    /// A width and a height in millimetres, for the screen: "24.0 × 36.0 mm".
    pub fn show_size(self, (w, h): (f32, f32), px_per_mm: Option<f32>) -> String {
        crate::t!(
            "units-size",
            width = self.show(w, px_per_mm),
            height = self.show(h, px_per_mm),
            unit = self.usable(px_per_mm).label()
        )
    }

    /// Text typed in a length field, in millimetres. A bare number is in this unit; a suffix
    /// (mm, cm, in, ", px) names another. The decimal mark can be a comma (`4,5`), except for
    /// pixels, where a comma can only be a thousands separator.
    pub fn parse(self, text: &str, px_per_mm: Option<f32>) -> Option<f32> {
        let t = text.trim().to_lowercase();
        let (num, unit) = [
            ("mm", Units::Mm),
            ("cm", Units::Cm),
            ("in", Units::Inch),
            ("\"", Units::Inch),
            ("px", Units::Pixels),
        ]
        .iter()
        .find_map(|(s, u)| t.strip_suffix(s).map(|n| (n, *u)))
        .unwrap_or((&t, self.usable(px_per_mm)));
        let num = num.trim();
        let num = match unit {
            Units::Pixels => num.to_owned(),
            _ => num.replacen(',', ".", 1),
        };
        let v: f32 = num.parse().ok()?;
        v.is_finite().then_some(())?;
        Some(v * unit.mm_per_unit(px_per_mm)?)
    }
}

/// Grid spacings offered for a unit, in millimetres (pixels: in image pixels, see
/// [`grid_choices_px`]).
pub fn grid_choices_mm(units: Units) -> [f32; 4] {
    match units {
        Units::Mm | Units::Pixels => [1.0, 2.0, 5.0, 10.0],
        Units::Cm => [5.0, 10.0, 20.0, 50.0],
        Units::Inch => [6.35, 12.7, 25.4, 50.8],
    }
}

/// Grid spacings in image pixels when the unit is pixels.
pub const GRID_CHOICES_PX: [u32; 4] = [100, 250, 500, 1000];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_between_units() {
        assert_eq!(Units::Inch.format(25.4, None), "1.000");
        assert_eq!(Units::Cm.format(36.0, None), "3.60");
        // 6350 dpi: 250 px per mm.
        assert_eq!(Units::Pixels.format(2.0, Some(250.0)), "500");
        assert_eq!(Units::Pixels.format(2.0, None), "2.0");
    }

    #[test]
    fn a_size_names_its_unit() {
        let size = |u: Units, ppm| u.show_size((24.0, 36.0), ppm);
        assert_eq!(size(Units::Mm, None), "24.0 × 36.0 mm");
        assert_eq!(size(Units::Inch, None), "0.94 × 1.42 in");
        assert_eq!(size(Units::Pixels, Some(100.0)), "2400 × 3600 px");
        // Without a resolution there are no pixels to count.
        assert_eq!(size(Units::Pixels, None), "24.0 × 36.0 mm");
    }

    #[test]
    fn parses_bare_numbers_and_suffixes() {
        assert_eq!(Units::Cm.parse("2.5", None), Some(25.0));
        assert_eq!(Units::Mm.parse("1 in", None), Some(25.4));
        assert_eq!(Units::Mm.parse("1\"", None), Some(25.4));
        assert_eq!(Units::Inch.parse("30mm", None), Some(30.0));
        assert_eq!(Units::Pixels.parse("500", Some(250.0)), Some(2.0));
        assert_eq!(Units::Mm.parse("500px", None), None);
        assert_eq!(Units::Mm.parse("abc", None), None);
        assert_eq!(Units::Cm.parse("2,5", None), Some(25.0));
        assert_eq!(Units::Mm.parse("1,5 cm", None), Some(15.0));
        assert_eq!(Units::Mm.parse("1,234.5", None), None);
        assert_eq!(Units::Pixels.parse("1,234", Some(250.0)), None);
        assert_eq!(Units::Mm.parse("nan", None), None);
    }
}
