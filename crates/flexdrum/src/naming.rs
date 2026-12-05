//! Scan file names from a user template.

use flexdrum_imaging::workflow::Film;

/// A name as a file name: "60x60 / 60x45" -> "60x60-60x45", 4"x5" -> 4inx5in.
pub fn file_safe(name: &str) -> String {
    name.replace(" / ", "-")
        .replace('"', "in")
        .replace(['/', '\\', ':'], "_")
}

/// What a scan's file name can be built from.
pub struct NameFields<'a> {
    pub frame: &'a str,
    pub n: usize,
    pub film: Film,
    pub dpi: f32,
    pub now: chrono::DateTime<chrono::Local>,
}

pub const TOKENS: &str = "{frame} {n} {date} {time} {film} {dpi}";

/// Expands a file-name template: `{frame}`, `{n}` (crop number), `{date}`, `{time}`, `{film}`,
/// `{dpi}`. The result is made safe as a file name; an empty result becomes "scan".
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
        .replace("{dpi}", &format!("{:.0}", f.dpi));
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
            now,
        };
        assert_eq!(expand_template("{frame} {n}", &f), "60x60-60x45 3");
        assert_eq!(
            expand_template("roll-{film}-{dpi}-{n}", &f),
            "roll-neg-3200-3"
        );
        assert_eq!(expand_template("a/b:{n}", &f), "a_b_3");
        assert_eq!(expand_template("  ", &f), "scan");
        assert!(expand_template("{date}", &f).starts_with(&now.format("%Y").to_string()));
    }
}
