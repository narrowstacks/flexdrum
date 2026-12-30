//! Stacks in the Library grid (#685): a scan's virtual copies sit under it as one cell with
//! paper edges and a count. A click opens the stack over the grid, with the scan and its
//! copies; Unstack puts the copies back in the grid as cells of their own. The stack opens
//! with a short fade, drawn by [`StackReveal`] (a view of its own, so the fade redraws only
//! itself); with Animations off or reduced motion it opens at once.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use flexdrum_library::ScanRow;
use gpui_kit::*;

use super::{
    ButtonKind, ButtonSize, GRID_GAP, IconName, LibraryUi, TextRole, TextRoleExt, Workspace,
    button, icon, lazy_grid, tid,
};
use crate::t;
use crate::workspace::help_panel::help_area;
use gpui_kit::component::StyledExt;

/// How long the stack takes to open.
const OPEN_MS: u64 = 220;

/// One cell of the grid: a scan, or a scan with the copies stacked under it. The numbers are
/// indexes in the results.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::workspace) enum Cell {
    Scan(usize),
    Stack { master: usize, copies: Vec<usize> },
}

impl Cell {
    /// The scan the cell shows, as an index in the results.
    pub fn row(&self) -> usize {
        match self {
            Cell::Scan(k) => *k,
            Cell::Stack { master, .. } => *master,
        }
    }

    /// The copies stacked under it.
    pub fn copies(&self) -> usize {
        match self {
            Cell::Scan(_) => 0,
            Cell::Stack { copies, .. } => copies.len(),
        }
    }
}

/// The grid's cells, in the results' order: copies whose scan is shown (and not unstacked)
/// go in its stack; a copy whose scan the filter hides stays a cell of its own.
pub(in crate::workspace) fn cells(results: &[ScanRow], unstacked: &HashSet<i64>) -> Vec<Cell> {
    let mut copies: HashMap<i64, Vec<usize>> = HashMap::new();
    for (k, r) in results.iter().enumerate() {
        if let Some(m) = r.copy_of.filter(|m| !unstacked.contains(m)) {
            copies.entry(m).or_default().push(k);
        }
    }
    if copies.is_empty() {
        return (0..results.len()).map(Cell::Scan).collect();
    }
    let shown: HashSet<i64> = results.iter().map(|r| r.id).collect();
    let stacked = |r: &ScanRow| {
        r.copy_of
            .is_some_and(|m| shown.contains(&m) && copies.contains_key(&m))
    };
    results
        .iter()
        .enumerate()
        .filter(|(_, r)| !stacked(r))
        .map(|(k, r)| match copies.get(&r.id) {
            Some(c) => Cell::Stack {
                master: k,
                copies: c.clone(),
            },
            None => Cell::Scan(k),
        })
        .collect()
}

/// The open stack and the scans unstacked in the grid.
#[derive(Default)]
pub(in crate::workspace) struct StackUi {
    /// The scan whose stack is open.
    pub open: Option<i64>,
    pub unstacked: HashSet<i64>,
    /// The fade over the open stack; made again each time a stack opens.
    pub reveal: Option<Entity<StackReveal>>,
}

/// The fade that shows an opened stack: a cover in the panel's color that goes clear. Once a
/// frame draws it with reduced motion it stays clear (the UI harness settles motion that way).
#[derive(Default)]
pub(in crate::workspace) struct StackReveal {
    done: bool,
}

impl StackReveal {
    /// The style the cached view is laid out at: over the stack panel.
    pub fn layout() -> StyleRefinement {
        StyleRefinement::default()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
    }
}

impl Render for StackReveal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = crate::theme::palette(cx);
        let cover = div().size_full().rounded(px(8.));
        if self.done || cx.reduce_motion() {
            self.done = true;
            return cover.into_any_element();
        }
        cover
            .bg(p.panel)
            .with_animation(
                "stack-reveal",
                Animation::new(Duration::from_millis(OPEN_MS)).with_easing(ease_out_quint()),
                |d, t| d.opacity(1. - t),
            )
            .into_any_element()
    }
}

impl LibraryUi {
    /// The scan `master` and its copies, as indexes in the results.
    pub(super) fn stack_members(&self, master: i64) -> Vec<usize> {
        let of = |is: fn(&ScanRow, i64) -> bool| {
            (self.results.iter().enumerate())
                .filter(move |(_, r)| is(r, master))
                .map(|(k, _)| k)
        };
        of(|r, m| r.id == m)
            .chain(of(|r, m| r.copy_of == Some(m)))
            .collect()
    }

    /// Whether `scan` shows in the grid as a stack that is not open.
    pub(super) fn is_closed_stack(&self, scan: i64) -> bool {
        let stacked = |c: &Cell| c.copies() > 0 && self.results[c.row()].id == scan;
        self.stack.open.is_none() && self.cells.iter().any(stacked)
    }
}

impl Workspace {
    /// Opens the stack of `master` over the grid and selects the scan.
    pub(in crate::workspace) fn open_stack(&mut self, master: i64, cx: &mut Context<Self>) {
        self.library.stack.open = Some(master);
        // The scroll position of the stack before this one is not for this one.
        self.library.stack_grid = Default::default();
        self.library.stack.reveal = Some(cx.new(|_| StackReveal::default()));
        self.select_library_scan(master, false, cx);
    }

    /// Closes the open stack; false when none was open.
    pub(in crate::workspace) fn close_stack(&mut self, cx: &mut Context<Self>) -> bool {
        let master = self.library.stack.open.take();
        self.library.stack.reveal = None;
        if let Some(master) = master {
            // Copies selected in it do not show any more, so no key may act on them.
            let ui = &mut self.library;
            ui.picked.clear();
            if (ui.selected).is_some_and(|s| !ui.shown_scans().contains(&s)) {
                ui.keep_selected(master);
                ui.anchor = Some(master);
            }
            cx.notify();
        }
        master.is_some()
    }

    /// Shows the copies of `master` as cells of their own and closes the stack.
    pub(in crate::workspace) fn unstack(&mut self, master: i64, cx: &mut Context<Self>) {
        self.library.stack.unstacked.insert(master);
        self.library.restack();
        self.close_stack(cx);
        cx.notify();
    }

    /// The open stack over the grid: the scan and its copies, Unstack and Close. A click on
    /// the dimmed grid closes it.
    pub(in crate::workspace) fn stack_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = crate::theme::palette(cx);
        let ui = &self.library;
        let master = ui.stack.open?;
        let k = ui.results.iter().position(|r| r.id == master)?;
        let members = ui.stack_members(master);
        let count = members.len();
        let (ws, seen) = (cx.weak_entity(), cx.weak_entity());
        let scans: Vec<i64> = members.iter().map(|&m| ui.results[m].id).collect();
        let cells = lazy_grid(
            count,
            GRID_GAP,
            &ui.stack_grid,
            self.scan_cell_size(cx),
            move |i, _, cx| {
                ws.update(cx, |this, cx| {
                    let r = this.library.results.get(members[i])?;
                    let cell = this.scan_cell(r, ("stack-scan", i).into(), 0, cx);
                    Some(tid(format_args!("stack-scan-{i}"), div().child(cell)).into_any_element())
                })
                .ok()
                .flatten()
                .unwrap_or_else(|| div().into_any_element())
            },
            move |_, _, _, cx| {
                let _ = seen.update(cx, |this, cx| this.want_thumbs(&scans, cx));
            },
        );
        let head = div()
            .h_flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .v_flex()
                    .child(
                        div()
                            .truncate()
                            .text_role(TextRole::Title, cx)
                            .child(ui.results[k].title()),
                    )
                    .child(
                        div()
                            .text_role(TextRole::Caption, cx)
                            .text_color(p.muted)
                            .child(t!("library-stack-count", count = (count - 1))),
                    ),
            )
            .children(self.survey_button(cx))
            .child(tid(
                "stack-unstack",
                help_area(
                    "stack-unstack",
                    button(
                        "stack-unstack",
                        ButtonKind::Secondary,
                        ButtonSize::XSmall,
                        cx,
                    )
                    .icon(icon(IconName::Layers))
                    .label(t!("library-stack-unstack"))
                    .tooltip(t!("library-stack-unstack-tip"))
                    .on_click(cx.listener(move |this, _, _, cx| this.unstack(master, cx))),
                ),
            ))
            .child(tid(
                "stack-close",
                button("stack-close", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                    .icon(icon(IconName::X))
                    .tooltip(t!("library-stack-close"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_stack(cx);
                    })),
            ));
        let card = div()
            .id("stack-panel")
            .relative()
            .max_w(px(760.))
            .max_h_full()
            .v_flex()
            .gap_3()
            .p_4()
            .rounded(px(8.))
            .border_1()
            .border_color(p.border)
            .bg(p.panel)
            .shadow_lg()
            .overflow_y_scroll()
            .track_scroll(&ui.stack_grid.scroll)
            // Clicks in the card stay in it.
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(head)
            .child(cells)
            .children(
                ui.stack
                    .reveal
                    .clone()
                    .map(|r| r.cached(StackReveal::layout())),
            );
        Some(
            div()
                .id("stack-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .p_6()
                .flex()
                .items_start()
                .justify_center()
                .bg(gpui_kit::black().opacity(0.45))
                .occlude()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_stack(cx);
                }))
                .child(card)
                .into_any_element(),
        )
    }

    /// The stack line of the debug state.
    pub(in crate::workspace) fn stack_state(&self) -> String {
        let cells = &self.library.cells;
        let stacks: Vec<String> = cells
            .iter()
            .filter_map(|c| match c {
                Cell::Stack { master, copies } => Some(format!(
                    "{}+{}",
                    self.library.results[*master].id,
                    copies.len()
                )),
                Cell::Scan(_) => None,
            })
            .collect();
        format!(
            "stacks: cells={} [{}] open={}\n",
            cells.len(),
            stacks.join(" "),
            self.library
                .stack
                .open
                .map_or("none".into(), |s| s.to_string())
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Cell, cells};
    use flexdrum_library::ScanRow;
    use std::collections::HashSet;

    fn row(id: i64, copy_of: Option<i64>) -> ScanRow {
        ScanRow {
            id,
            copy_of,
            ..Default::default()
        }
    }

    #[test]
    fn copies_stack_under_their_scan() {
        let rows = [row(1, None), row(2, Some(1)), row(3, None), row(4, Some(1))];
        assert_eq!(
            cells(&rows, &HashSet::new()),
            [
                Cell::Stack {
                    master: 0,
                    copies: vec![1, 3]
                },
                Cell::Scan(2)
            ]
        );
    }

    #[test]
    fn a_copy_without_its_scan_stands_alone() {
        let rows = [row(2, Some(1)), row(3, None)];
        assert_eq!(
            cells(&rows, &HashSet::new()),
            [Cell::Scan(0), Cell::Scan(1)]
        );
    }

    #[test]
    fn unstacked_copies_are_cells() {
        let rows = [row(1, None), row(2, Some(1))];
        assert_eq!(
            cells(&rows, &HashSet::from([1])),
            [Cell::Scan(0), Cell::Scan(1)]
        );
    }
}
