//! The app's controls and surfaces, each drawn in one place from the theme's tokens: buttons,
//! checkboxes and switches, info cards, segmented controls, tabs, section headers, badges, sliders, cards,
//! popovers, sheets and the viewer's docked bar. Call sites pick a widget and its kind; how it
//! looks (fill, border, radius) lives here, so a restyle changes one function per widget. This is
//! the flat look: solid palette fills and 1 px borders. Spacing and heights come from `density`.

pub mod badge;
pub mod button;
pub mod card;
pub mod checkbox;
pub mod color_pad;
pub mod density;
pub mod dock;
pub mod drag_ghost;
pub mod follow;
pub mod glow;
pub mod info;
pub mod lazy;
pub mod popover;
pub mod progress_bar;
pub mod rail;
pub mod resize_edge;
pub mod section_header;
pub mod segmented;
pub mod selection;
pub mod sheet;
pub mod slider;
pub mod spinner;
pub mod status;
pub mod switch;
pub mod tabs;
pub mod tone;

pub use badge::badge;
pub use button::{ButtonKind, ButtonSize, ToggleOn, Unavailable, button, tool_button};
pub use card::{card, inspector_card};
pub use checkbox::checkbox;
pub use color_pad::{PadEvent, color_pad};
pub use density::{Density, density};
pub use dock::docked_bar;
pub use drag_ghost::DragGhost;
pub use follow::{Follow, follow_pointer};
pub use glow::{Glow, ScanGlow};
pub use info::info_button;
pub use lazy::{GridPlace, lazy_cell, lazy_grid, stacked_height};
pub use popover::{float, over_picture, popover_surface, select_chrome, select_content};
pub use progress_bar::progress_bar;
pub use rail::{
    RAIL_W, RailEntry, RailNext, RailPress, RailPrevious, bind_rail_keys, rail, rail_entry,
    rail_step,
};
pub use resize_edge::{EdgeEvent, resize_edge};
pub use section_header::section_header;
pub use segmented::{segment, segmented};
pub use selection::SelectionExt;
pub use sheet::{sheet_header, sheet_surface};
pub use slider::{Fill, Lead, slider, slider_row, slider_tinted};
pub use spinner::{BusySpinner, ScanSpinner};
pub use status::{Status, status_caption, status_line};
pub use switch::switch;
pub use tabs::{compact_tabs, tab};

use gpui_kit::component::ThemeColor;

use crate::theme::Palette;

/// The widgets' colors in the component theme: buttons, switches, and the neutral focus ring
/// and list selection.
pub fn component_colors(k: &mut ThemeColor, p: &Palette) {
    button::button_colors(k, p);
    switch::switch_colors(k, p);
    // Keyboard focus and selection are neutral: the text color, never the accent.
    k.ring = p.fg;
    k.list_active = tone::selection_fill(p);
    k.list_active_border = tone::selection_ring(p);
}
