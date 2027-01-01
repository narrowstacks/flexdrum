//! Named sets of open tools: which tools are pinned or in cards, for one job. The rules, without
//! GPUI. A set knows nothing of a picture.

use serde::{Deserialize, Serialize};

use super::Tool;
use super::place::{OpenTools, ToolCard, known};
use crate::t;

/// The name of a set. A starting set keeps what it is, not its words, so its name follows the
/// language.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SetName {
    Color,
    Cleanup,
    Own(String),
}

impl SetName {
    pub fn text(&self) -> String {
        match self {
            SetName::Color => t!("tool-set-color"),
            SetName::Cleanup => t!("tool-set-cleanup"),
            SetName::Own(name) => name.clone(),
        }
    }
}

/// Tools that open together.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolSet {
    pub name: SetName,
    /// At the top of the inspector, in this order.
    #[serde(default, deserialize_with = "known")]
    pub kept: Vec<Tool>,
    #[serde(default, deserialize_with = "known")]
    pub cards: Vec<ToolCard>,
}

impl ToolSet {
    /// The tools that are open now: the one from the rail too, after the kept ones. None when no
    /// tool is open.
    pub fn of(name: SetName, open: &OpenTools) -> Option<Self> {
        let cards = open.cards.clone();
        let mut kept = open.kept.clone();
        kept.extend(open.in_inspector().filter(|t| !open.kept.contains(t)));
        (!kept.is_empty() || !cards.is_empty()).then_some(ToolSet { name, kept, cards })
    }

    /// What is open after the set is applied: its tools and no others.
    pub fn open(&self) -> OpenTools {
        OpenTools {
            current: None,
            kept: self.kept.clone(),
            cards: self.cards.clone(),
        }
    }

    /// Whether `open` shows the tools of this set. Where the cards are does not matter.
    pub fn is_open(&self, open: &OpenTools) -> bool {
        let own = self.open();
        own.in_inspector().eq(open.in_inspector())
            && own.cards.len() == open.cards.len()
            && own.cards.iter().all(|c| open.card(c.tool).is_some())
    }
}

/// Why a set can't be saved under a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadName {
    Empty,
    Taken,
    /// The tools were closed while the name was typed.
    NoTools,
}

/// The sets, in the order of the menu.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ToolSets(#[serde(deserialize_with = "known")] Vec<ToolSet>);

impl Default for ToolSets {
    fn default() -> Self {
        let set = |name, kept: &[Tool]| ToolSet {
            name,
            kept: kept.to_vec(),
            cards: Vec::new(),
        };
        ToolSets(vec![
            set(SetName::Color, &[Tool::Curves, Tool::Balance]),
            set(
                SetName::Cleanup,
                &[Tool::Dust, Tool::Noise, Tool::Sharpening],
            ),
        ])
    }
}

impl ToolSets {
    pub fn get(&self, n: usize) -> Option<&ToolSet> {
        self.0.get(n)
    }

    pub fn iter(&self) -> impl Iterator<Item = &ToolSet> {
        self.0.iter()
    }

    /// The name that was typed, when set `n` (none: a new one) can have it. Two sets with one
    /// name would look the same in the menu.
    fn name(&self, typed: &str, n: Option<usize>) -> Result<SetName, BadName> {
        let typed = typed.trim();
        if typed.is_empty() {
            return Err(BadName::Empty);
        }
        let same = |s: &ToolSet| s.name.text().to_lowercase() == typed.to_lowercase();
        if (self.0.iter().enumerate()).any(|(k, s)| Some(k) != n && same(s)) {
            return Err(BadName::Taken);
        }
        Ok(SetName::Own(typed.to_string()))
    }

    /// Adds what is open as a set at the end.
    pub fn add(&mut self, typed: &str, open: &OpenTools) -> Result<(), BadName> {
        let name = self.name(typed, None)?;
        self.0
            .push(ToolSet::of(name, open).ok_or(BadName::NoTools)?);
        Ok(())
    }

    /// A starting set whose name did not change still follows the language.
    pub fn rename(&mut self, n: usize, typed: &str) -> Result<(), BadName> {
        let name = self.name(typed, Some(n))?;
        if let Some(s) = self.0.get_mut(n)
            && s.name.text() != name.text()
        {
            s.name = name;
        }
        Ok(())
    }

    /// Gives set `n` the tools that are open now.
    pub fn replace(&mut self, n: usize, open: &OpenTools) {
        if let Some(s) = self.0.get_mut(n)
            && let Some(new) = ToolSet::of(s.name.clone(), open)
        {
            *s = new;
        }
    }

    pub fn delete(&mut self, n: usize) {
        if n < self.0.len() {
            self.0.remove(n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BadName, OpenTools, SetName, Tool, ToolSet, ToolSets};

    fn open(current: Option<Tool>, kept: &[Tool]) -> OpenTools {
        OpenTools {
            current,
            kept: kept.to_vec(),
            cards: Vec::new(),
        }
    }

    #[test]
    fn the_first_two_sets_are_color_and_cleanup() {
        let sets = ToolSets::default();
        let tools: Vec<_> = sets.iter().map(|s| s.kept.clone()).collect();
        assert_eq!(
            tools,
            [
                vec![Tool::Curves, Tool::Balance],
                vec![Tool::Dust, Tool::Noise, Tool::Sharpening]
            ]
        );
    }

    #[test]
    fn a_set_opens_its_tools_and_no_others() {
        let sets = ToolSets::default();
        let color = sets.get(0).unwrap();
        let now = color.open();
        assert_eq!(
            now.in_inspector().collect::<Vec<_>>(),
            [Tool::Curves, Tool::Balance]
        );
        assert!(color.is_open(&now) && !sets.get(1).unwrap().is_open(&now));
        let mut more = now.clone();
        more.open(Tool::Dust);
        assert!(!color.is_open(&more));
    }

    #[test]
    fn a_new_set_has_the_tool_from_the_rail_and_the_cards_too() {
        let mut o = open(Some(Tool::Light), &[Tool::Curves, Tool::Dust]);
        o.pop_out(Tool::Curves, 300., (0., 900.));
        let mut sets = ToolSets::default();
        sets.add("  Portrait ", &o).unwrap();
        let s = sets.get(2).unwrap();
        assert_eq!(s.name, SetName::Own("Portrait".into()));
        // The tool in the card goes back to its pinned place.
        assert_eq!(s.kept, [Tool::Curves, Tool::Dust, Tool::Light]);
        assert_eq!(s.cards, o.cards);
        assert!(s.is_open(&o));
        // A card that moved is still the same set.
        o.move_card(Tool::Curves, (20., 30.));
        assert!(s.is_open(&o));
    }

    #[test]
    fn no_open_tool_is_no_set() {
        let none = open(None, &[]);
        assert_eq!(ToolSet::of(SetName::Color, &none), None);
        let mut sets = ToolSets::default();
        assert_eq!(sets.add("Night", &none), Err(BadName::NoTools));
        assert_eq!(sets, ToolSets::default());
    }

    #[test]
    fn a_name_is_not_empty_and_not_used_twice() {
        let now = open(Some(Tool::Light), &[]);
        let mut sets = ToolSets::default();
        assert_eq!(sets.add("  ", &now), Err(BadName::Empty));
        let color = sets.get(0).unwrap().name.text();
        assert_eq!(sets.add(&color.to_uppercase(), &now), Err(BadName::Taken));
        assert_eq!(sets.rename(1, &color), Err(BadName::Taken));
        assert_eq!(sets.iter().count(), 2);
        // Its own name is free, and a starting set keeps following the language.
        assert_eq!(sets.rename(0, &color), Ok(()));
        assert_eq!(sets.get(0).unwrap().name, SetName::Color);
        sets.rename(0, "Farbe").unwrap();
        assert_eq!(sets.get(0).unwrap().name.text(), "Farbe");
    }

    #[test]
    fn a_set_takes_the_tools_that_are_open_and_keeps_its_name() {
        let mut sets = ToolSets::default();
        sets.replace(0, &open(Some(Tool::Light), &[]));
        let s = sets.get(0).unwrap();
        assert_eq!(
            (&s.name, &s.kept[..]),
            (&SetName::Color, &[Tool::Light][..])
        );
        sets.replace(0, &open(None, &[]));
        assert_eq!(sets.get(0).unwrap().kept, [Tool::Light]);
    }

    #[test]
    fn deleted_sets_stay_away_and_unknown_tools_are_left_out() {
        let mut sets = ToolSets::default();
        sets.delete(0);
        sets.delete(0);
        sets.delete(0);
        let text = serde_json::to_string(&sets).unwrap();
        assert_eq!(serde_json::from_str::<ToolSets>(&text).unwrap(), sets);
        assert_eq!(sets.iter().count(), 0);
        let sets: ToolSets = serde_json::from_str(
            r#"[{"name": "Color", "kept": ["Curves", "Hologram"]}, {"name": "Space"},
                {"name": {"Own": "Mine"}, "cards": [{"tool": "Dust", "x": 1, "y": 2}]}]"#,
        )
        .unwrap();
        assert_eq!(sets.iter().count(), 2);
        assert_eq!(sets.get(0).unwrap().kept, [Tool::Curves]);
        assert_eq!(sets.get(1).unwrap().cards.len(), 1);
    }
}
