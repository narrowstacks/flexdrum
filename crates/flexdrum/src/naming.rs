//! Scan file names from a user template.

use crate::batch::Orient;
use flexdrum_imaging::workflow::Film;

/// A name as a file name: "60x60 / 60x45" -> "60x60-60x45", 4"x5" -> 4inx5in.
pub fn file_safe(name: &str) -> String {
    name.replace(" / ", "-")
        .replace('"', "in")
        .replace(['/', '\\', ':'], "_")
}

/// The output orientation for a file name: degrees clockwise after "r", "m" when flipped left to
/// right first, empty when upright: "", "r90", "r180", "r270", "m", "r90m".
pub fn rotation_code(o: Orient) -> String {
    let turn = match o.turns % 4 {
        0 => String::new(),
        t => format!("r{}", u32::from(t) * 90),
    };
    format!("{turn}{}", if o.mirror { "m" } else { "" })
}

/// What a scan's file name can be built from.
pub struct NameFields<'a> {
    pub frame: &'a str,
    pub n: usize,
    pub film: Film,
    pub dpi: f32,
    /// The crop's output orientation.
    pub orient: Orient,
    pub now: chrono::DateTime<chrono::Local>,
}

pub const TOKENS: &str = "{frame} {n} {date} {time} {film} {dpi} {rotation}";

/// Expands a file-name template: `{frame}`, `{n}` (crop number), `{date}`, `{time}`, `{film}`,
/// `{dpi}`, `{rotation}` (see [`rotation_code`]). The result is made safe as a file name; an empty result becomes "scan".
pub fn expand_template(template: &str, f: &NameFields) -> String {
    let film = match f.film {
        Film::Positive => "pos",
        Film::ColorNegative => "neg",
        Film::BwNegative => "bw",
        Film::BwPositive => "bwpos",
    };
    let s = template
        .replace("{frame}", f.frame)
        .replace("{n}", &f.n.to_string())
        .replace("{date}", &f.now.format("%Y-%m-%d").to_string())
        .replace("{time}", &f.now.format("%H%M%S").to_string())
        .replace("{film}", film)
        .replace("{dpi}", &format!("{:.0}", f.dpi))
        .replace("{rotation}", &rotation_code(f.orient));
    let s = file_safe(&s).trim().trim_start_matches('.').to_string();
    if s.is_empty() { "scan".into() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_expand_and_stay_file_safe() {
        let now = chrono::Local::now();
        let f = NameFields {
            frame: "60x60 / 60x45",
            n: 3,
            film: Film::ColorNegative,
            dpi: 3200.4,
            orient: Orient::IDENTITY,
            now,
        };
        assert_eq!(expand_template("{frame} {n}", &f), "60x60-60x45 3");
        assert_eq!(
            expand_template("roll-{film}-{dpi}-{n}", &f),
            "roll-neg-3200-3"
        );
        assert_eq!(expand_template("a/b:{n}", &f), "a_b_3");
        assert_eq!(expand_template("  ", &f), "scan");
        assert_eq!(expand_template("{n}-{rotation}", &f), "3-");
        let turned = |o| NameFields { orient: o, ..f };
        let r1 = Orient::IDENTITY.rotated(1);
        assert_eq!(expand_template("{n}{rotation}", &turned(r1)), "3r90");
        assert_eq!(
            expand_template("{n}_{rotation}", &turned(r1.rotated(1))),
            "3_r180"
        );
        assert_eq!(
            expand_template("{rotation}", &turned(r1.rotated(2))),
            "r270"
        );
        assert_eq!(
            expand_template("{rotation}", &turned(Orient::IDENTITY.flipped())),
            "m"
        );
        assert_eq!(
            expand_template(
                "{rotation}",
                &turned(Orient {
                    turns: 1,
                    mirror: true
                })
            ),
            "r90m"
        );
        assert_eq!(rotation_code(Orient::IDENTITY.rotated(-1)), "r270");
        assert!(expand_template("{date}", &f).starts_with(&now.format("%Y").to_string()));
    }
}
