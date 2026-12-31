//! What Find a Tool lists and how a search narrows it. No window here, so the rules are tested
//! alone.

use flexdrum_imaging::develop;
use flexdrum_imaging::knobs::{KNOBS, Knob, KnobId, Section};
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::workflow::EngineKind;
use gpui_kit::Action;

use super::super::selective_color;
use super::super::shortcut_editor::shortcut_matches;
use super::super::side_panel::SidePanel;
use super::super::tools::{TOOLS, Tool, WhyNot, why_not};
use crate::t;

/// Where a result brings the person.
pub enum Goal {
    Tool(Tool),
    /// Output levels: a section of a tool with a title of its own.
    Section(Tool, &'static str),
    Slider(Tool, KnobId),
    Panel(SidePanel),
    Command(Box<dyn Action>),
}

impl Goal {
    /// Listed before the person types, because they are the places of Edit.
    fn is_place(&self) -> bool {
        matches!(self, Goal::Tool(_) | Goal::Panel(_))
    }
}

/// One line of the list.
pub struct Entry {
    pub name: String,
    /// The tool of a slider, the menu of a command.
    pub place: String,
    /// Other names to find it by, with a comma between them.
    pub words: String,
    /// The keys as shown.
    pub keys: Vec<String>,
    /// Why it does nothing now.
    pub why: Option<String>,
    pub goal: Goal,
}

/// What of the picture decides which tools work.
pub enum Picture<'a> {
    /// Another mode than Edit: which picture Edit then shows is not known, so nothing is refused.
    Unknown(EngineKind),
    None(EngineKind),
    Open(&'a ImageSetting),
}

/// The tab of Levels with a slider of one channel: red, green and blue are 1 to 3, and 0 has the
/// sliders of all channels. None: the slider is not in a tab.
pub fn levels_tab(k: &Knob) -> Option<usize> {
    let tabs = matches!(k.section, Section::Levels | Section::OutputLevels);
    tabs.then(|| {
        let one = ["-r", "-g", "-b"]
            .iter()
            .position(|c| k.test_id.ends_with(c));
        one.map_or(0, |c| c + 1)
    })
}

/// Whether another slider of the same name stands for this one: that of all channels, or of red
/// for the neutral point, which each channel has for itself.
fn has_a_stand_in(k: &Knob) -> bool {
    match levels_tab(k) {
        Some(0) | None => false,
        Some(_) => k.id != KnobId::NeutralRed,
    }
}

fn why_no_slider(k: &Knob, tool: Tool, s: &ImageSetting) -> Option<String> {
    if let Some(why) = why_not(tool, Some(s)) {
        return Some(why.text());
    }
    // The strength of a LUT and of a match shows when there is one: the tool is where to add it.
    if k.shows(s) || matches!(k.id, KnobId::LutAmount | KnobId::MatchAmount) {
        return None;
    }
    let positives = matches!(k.id, KnobId::DarkDetail | KnobId::FadeRestore);
    Some(if k.color && develop::is_gray(s) {
        WhyNot::Gray.text()
    } else if positives && !develop::film(s).is_positive() {
        t!("find-only-positives")
    } else {
        t!("find-no-slider", engine = develop::engine(s).label())
    })
}

/// The tools, the panels of the toolbar and the sliders of Edit.
pub fn places(picture: &Picture) -> Vec<Entry> {
    let (engine, setting) = match picture {
        Picture::Unknown(e) | Picture::None(e) => (*e, None),
        Picture::Open(s) => (develop::engine(s), Some(*s)),
    };
    let known = !matches!(picture, Picture::Unknown(_));
    let text = |w: Option<WhyNot>| w.filter(|_| known).map(WhyNot::text);
    let entry = |name, place, words, why, goal| Entry {
        name,
        place,
        words,
        keys: Vec::new(),
        why,
        goal,
    };
    let mut out: Vec<Entry> = TOOLS
        .iter()
        .map(|d| {
            entry(
                d.tool.title(),
                t!("find-in-tools"),
                d.tool.other_names(),
                text(why_not(d.tool, setting)),
                Goal::Tool(d.tool),
            )
        })
        .collect();
    out.extend(SidePanel::ALL.map(|p| {
        entry(
            p.title(),
            t!("find-in-toolbar"),
            p.other_names(),
            None,
            Goal::Panel(p),
        )
    }));
    let no_output = match setting {
        Some(_) if engine != EngineKind::Classic => Some(WhyNot::OnlyFlexColor),
        Some(_) => None,
        None => Some(WhyNot::NoPicture),
    };
    out.push(entry(
        t!("section-output-levels"),
        Tool::Levels.title(),
        String::new(),
        text(no_output),
        Goal::Section(Tool::Levels, "OutputLevels"),
    ));
    let mut sliders: Vec<Entry> = Vec::new();
    for k in KNOBS.iter().filter(|k| !has_a_stand_in(k)) {
        let tool = Tool::of_knob(k, engine);
        let why = match setting {
            Some(s) => why_no_slider(k, tool, s),
            None => text(why_not(tool, None)),
        };
        let place = match k.id {
            KnobId::ColorCorr(n) => t!(
                "find-in-hue",
                tool = tool.title(),
                hue = selective_color::hue_of(n)
            ),
            _ => tool.title(),
        };
        let new = entry(
            k.label.to_string(),
            place,
            String::new(),
            why,
            Goal::Slider(tool, k.id),
        );
        // Two conversions can have a slider of the same name: the one that works here counts.
        match sliders
            .iter_mut()
            .find(|e| e.name == new.name && e.place == new.place)
        {
            Some(old) if old.why.is_some() && new.why.is_none() => *old = new,
            Some(_) => {}
            None => sliders.push(new),
        }
    }
    out.extend(sliders);
    out
}

/// How well an entry fits `query` (lowercase, trimmed, not empty): the lower the better. The
/// second number puts the exact name first, and the other names in their order.
fn rank(query: &str, e: &Entry) -> Option<(u8, usize)> {
    let name = e.name.to_lowercase();
    let starts_a_word = |text: &str| {
        text.match_indices(query).any(|(i, _)| {
            text[..i]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric())
        })
    };
    let words = e.words.to_lowercase();
    let other_name = words.split(',').position(&starts_a_word);
    if name.starts_with(query) {
        Some((0, usize::from(name != query)))
    } else if starts_a_word(&name) {
        Some((1, 0))
    } else if let Some(n) = other_name {
        Some((2, n))
    } else if shortcut_matches(query, &e.place, &e.name, &e.keys) {
        Some((3, 0))
    } else {
        // "levels shadow": each word fits somewhere.
        query
            .split_whitespace()
            .all(|w| words.contains(w) || shortcut_matches(w, &e.place, &e.name, &e.keys))
            .then_some((4, 0))
    }
}

/// The entries that fit what was typed, the best first. What works now comes before what does
/// not, and otherwise they keep their order. Without a search: the tools and the panels.
pub fn search(entries: &[Entry], typed: &str) -> Vec<usize> {
    let query = typed.trim().to_lowercase();
    if query.is_empty() {
        return (0..entries.len())
            .filter(|&i| entries[i].goal.is_place())
            .collect();
    }
    let mut hits: Vec<_> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| Some((rank(&query, e)?, e.why.is_some(), i)))
        .collect();
    hits.sort_unstable();
    hits.into_iter().map(|(_, _, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::{Entry, Goal, Picture, Tool, levels_tab, places, search};
    use flexdrum_imaging::develop;
    use flexdrum_imaging::image::Image;
    use flexdrum_imaging::knobs::{KnobId, knob};
    use flexdrum_imaging::settings::ImageSetting;
    use flexdrum_imaging::workflow::{self, EngineKind, Film};

    fn setting(film: Film, engine: EngineKind) -> ImageSetting {
        let image = Image::from_interleaved(64, vec![9000; 64 * 64 * 3]);
        develop::fit(workflow::default_setting(film), engine, &image, false).unwrap()
    }

    fn names(entries: &[Entry], typed: &str) -> Vec<String> {
        let hits = search(entries, typed);
        hits.iter().map(|&i| entries[i].name.clone()).collect()
    }

    #[test]
    fn flexcolor_names_find_the_tools() {
        let s = setting(Film::ColorNegative, EngineKind::Print);
        let e = places(&Picture::Open(&s));
        assert_eq!(names(&e, "Gradation")[0], "Curves");
        assert_eq!(names(&e, " texture ")[0], "Sharpening");
        assert_eq!(names(&e, "flextouch")[0], "Dust");
    }

    #[test]
    fn a_name_that_starts_with_the_search_is_first() {
        let s = setting(Film::ColorNegative, EngineKind::Print);
        let e = places(&Picture::Open(&s));
        assert_eq!(names(&e, "shadow")[..2], ["Shadow", "Shadows"]);
        assert_eq!(names(&e, "lev")[0], "Levels");
        // The words can be of the slider and of its tool.
        assert!(names(&e, "light contr").contains(&"Contrast".to_string()));
        assert!(names(&e, "zzz").is_empty());
    }

    #[test]
    fn an_empty_search_lists_the_tools_and_the_panels() {
        let e = places(&Picture::None(EngineKind::Print));
        let hits = search(&e, " ");
        assert_eq!(hits.len(), 13);
        assert!(hits.iter().all(|&i| e[i].goal.is_place()));
    }

    #[test]
    fn a_slider_is_listed_once_with_the_reason_when_it_does_nothing() {
        let s = setting(Film::ColorNegative, EngineKind::Print);
        let e = places(&Picture::Open(&s));
        let contrast: Vec<_> = e.iter().filter(|e| e.name == "Contrast").collect();
        assert_eq!(contrast.len(), 1);
        assert!(contrast[0].why.is_none());
        assert!(matches!(
            contrast[0].goal,
            Goal::Slider(_, KnobId::PrintContrast)
        ));
        let bright = e.iter().find(|e| e.name == "Brightness").unwrap();
        assert_eq!(
            bright.why.as_deref(),
            Some("The Print conversion does not have this slider.")
        );
    }

    #[test]
    fn a_slider_that_only_channels_have_is_listed_once() {
        let s = setting(Film::ColorNegative, EngineKind::Print);
        let e = places(&Picture::Open(&s));
        let found = search(&e, "neutral point");
        assert_eq!(found.len(), 1);
        assert!(matches!(
            e[found[0]].goal,
            Goal::Slider(Tool::Levels, KnobId::NeutralRed)
        ));
        assert_eq!(levels_tab(knob(KnobId::NeutralRed)), Some(1));
        assert_eq!(levels_tab(knob(KnobId::OutputShadow)), Some(0));
        assert_eq!(levels_tab(knob(KnobId::Exposure)), None);
        // No LUT is loaded: the tool is where to load one.
        let strength = e
            .iter()
            .find(|e| matches!(e.goal, Goal::Slider(Tool::Lut, _)));
        assert!(strength.unwrap().why.is_none());
    }

    #[test]
    fn nothing_is_refused_when_the_picture_is_not_known() {
        let e = places(&Picture::Unknown(EngineKind::Print));
        assert!(e.iter().all(|e| e.why.is_none()));
        let e = places(&Picture::None(EngineKind::Print));
        assert!(e.iter().any(|e| e.why.is_some()));
    }
}
