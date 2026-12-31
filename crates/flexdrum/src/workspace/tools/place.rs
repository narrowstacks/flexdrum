//! Where the tools of Edit are: in the inspector's group of tools, kept open at its top, or out
//! in a card over the picture. The rules, without GPUI.

use serde::{Deserialize, Deserializer, Serialize};

use super::Tool;

/// How much of a card stays in the picture area when the window gets small: its title.
const TITLE: f32 = 40.;
/// From the area's edges to a card.
const EDGE: f32 = 12.;
/// How far each new card is from the one before it.
const STEP: (f32, f32) = (28., 44.);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// With the other tools: it shows when its group does.
    Group,
    Kept,
    Card,
}

/// A tool in a card over the picture: the card's upper left corner in the picture area.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolCard {
    pub tool: Tool,
    pub x: f32,
    pub y: f32,
}

/// The tools that stay open, whatever group of tools shows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenTools {
    /// At the top of the inspector, in this order.
    #[serde(deserialize_with = "known")]
    pub kept: Vec<Tool>,
    /// The last one is in front. A tool can be here and in `kept`: its card wins, and it goes
    /// back to its kept place.
    #[serde(deserialize_with = "known")]
    pub cards: Vec<ToolCard>,
}

/// The entries of a list that this version knows, so a tool of a later version does not lose the
/// whole settings file.
fn known<'de, D: Deserializer<'de>, T: serde::de::DeserializeOwned>(
    d: D,
) -> Result<Vec<T>, D::Error> {
    let all = Vec::<serde_json::Value>::deserialize(d)?;
    Ok(all
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect())
}

impl OpenTools {
    pub fn place(&self, t: Tool) -> Place {
        if self.card(t).is_some() {
            Place::Card
        } else if self.kept.contains(&t) {
            Place::Kept
        } else {
            Place::Group
        }
    }

    pub fn card(&self, t: Tool) -> Option<ToolCard> {
        self.cards.iter().copied().find(|c| c.tool == t)
    }

    /// The tools at the top of the inspector now.
    pub fn at_top(&self) -> impl Iterator<Item = Tool> {
        self.kept
            .iter()
            .copied()
            .filter(|&t| self.place(t) == Place::Kept)
    }

    /// The pin in a tool's title: keeps it open, after the ones kept before it, or lets it go.
    pub fn toggle_kept(&mut self, t: Tool) {
        if self.kept.contains(&t) {
            self.kept.retain(|&k| k != t);
        } else {
            self.kept.push(t);
        }
    }

    /// A kept tool's title was dropped on the kept tool `on`: it takes that place.
    pub fn move_kept(&mut self, t: Tool, on: Tool) {
        let at = |x| self.kept.iter().position(|&k| k == x);
        if let (Some(from), Some(to)) = (at(t), at(on)) {
            let t = self.kept.remove(from);
            self.kept.insert(to, t);
        }
    }

    /// Takes a tool out into a card, right in an area this wide and in steps, so that its title
    /// and the titles of the other cards show.
    pub fn pop_out(&mut self, t: Tool, card_w: f32, area_w: f32) {
        if self.card(t).is_some() {
            return self.raise(t);
        }
        // The first step that no card is at.
        let n = (0..=self.cards.len())
            .find(|&n| {
                let at = EDGE + n as f32 * STEP.1;
                self.cards.iter().all(|c| (c.y - at).abs() > 1.)
            })
            .unwrap_or(0) as f32;
        self.cards.push(ToolCard {
            tool: t,
            x: (area_w - card_w - EDGE - n * STEP.0).max(EDGE),
            y: EDGE + n * STEP.1,
        });
    }

    pub fn put_back(&mut self, t: Tool) {
        self.cards.retain(|c| c.tool != t);
    }

    pub fn move_card(&mut self, t: Tool, (x, y): (f32, f32)) {
        if let Some(c) = self.cards.iter_mut().find(|c| c.tool == t) {
            (c.x, c.y) = (x, y);
        }
    }

    /// Brings a card to the front.
    pub fn raise(&mut self, t: Tool) {
        if let Some(n) = self.cards.iter().position(|c| c.tool == t) {
            let c = self.cards.remove(n);
            self.cards.push(c);
        }
    }
}

/// Where a card at (`x`, `y`) is drawn in an area of this size: whole from side to side, and with
/// at least its title above the lower edge.
pub fn fit((x, y): (f32, f32), card_w: f32, (w, h): (f32, f32)) -> (f32, f32) {
    (
        x.min(w - card_w - EDGE).max(EDGE),
        y.min(h - TITLE - EDGE).max(EDGE),
    )
}

#[cfg(test)]
mod tests {
    use super::{EDGE, OpenTools, Place, STEP, Tool, fit};

    #[test]
    fn nothing_is_open_until_asked() {
        let o = OpenTools::default();
        assert!(
            super::super::TOOLS
                .iter()
                .all(|d| o.place(d.tool) == Place::Group)
        );
    }

    #[test]
    fn kept_tools_stack_in_the_order_they_were_kept() {
        let mut o = OpenTools::default();
        o.toggle_kept(Tool::Curves);
        o.toggle_kept(Tool::Balance);
        assert_eq!(o.kept, [Tool::Curves, Tool::Balance]);
        o.toggle_kept(Tool::Curves);
        assert_eq!(o.kept, [Tool::Balance]);
        assert_eq!(o.place(Tool::Curves), Place::Group);
    }

    #[test]
    fn a_dropped_title_takes_the_place_it_lands_on() {
        let mut o = OpenTools {
            kept: vec![Tool::Light, Tool::Curves, Tool::Dust],
            ..Default::default()
        };
        o.move_kept(Tool::Light, Tool::Dust);
        assert_eq!(o.kept, [Tool::Curves, Tool::Dust, Tool::Light]);
        o.move_kept(Tool::Light, Tool::Curves);
        assert_eq!(o.kept, [Tool::Light, Tool::Curves, Tool::Dust]);
        // Only kept tools have a place to take.
        o.move_kept(Tool::Noise, Tool::Curves);
        assert_eq!(o.kept.len(), 3);
    }

    #[test]
    fn a_card_goes_back_to_where_its_tool_was() {
        let mut o = OpenTools::default();
        o.toggle_kept(Tool::Curves);
        o.pop_out(Tool::Curves, 300., 900.);
        assert_eq!(o.place(Tool::Curves), Place::Card);
        assert_eq!(o.at_top().count(), 0);
        o.put_back(Tool::Curves);
        assert_eq!(o.place(Tool::Curves), Place::Kept);
    }

    #[test]
    fn new_cards_do_not_hide_the_titles_of_the_others() {
        let mut o = OpenTools::default();
        o.pop_out(Tool::Curves, 300., 900.);
        o.pop_out(Tool::Balance, 300., 900.);
        assert_eq!(o.cards[0].y + STEP.1, o.cards[1].y);
        // The first place is free again, so the next card takes it.
        o.put_back(Tool::Curves);
        o.pop_out(Tool::Dust, 300., 900.);
        assert_eq!(o.cards[1].y, EDGE);
        o.raise(Tool::Balance);
        assert_eq!(o.cards[1].tool, Tool::Balance);
    }

    #[test]
    fn a_card_stays_in_reach() {
        assert_eq!(fit((800., 700.), 300., (900., 600.)), (588., 548.));
        assert_eq!(fit((-50., -50.), 300., (900., 600.)), (EDGE, EDGE));
        // An area with less room than a card keeps the card's left side.
        assert_eq!(fit((100., 20.), 300., (200., 600.)).0, EDGE);
    }

    #[test]
    fn a_tool_of_a_later_version_is_left_out() {
        let o: OpenTools = serde_json::from_str(
            r#"{"kept": ["Curves", "Hologram"], "cards": [{"tool": "Dust", "x": 1, "y": 2}, 7]}"#,
        )
        .unwrap();
        assert_eq!((o.kept.len(), o.cards.len()), (1, 1));
        let back: OpenTools = serde_json::from_str(&serde_json::to_string(&o).unwrap()).unwrap();
        assert_eq!(back, o);
    }
}
