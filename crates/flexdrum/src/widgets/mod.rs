//! The app's controls and surfaces, each drawn in one place from the theme's tokens: buttons,
//! checkboxes and switches, segmented controls, tabs, section headers, badges, sliders, cards,
//! popovers and sheets. Call sites pick a widget and its kind; how it looks (fill, border,
//! radius, shadow) lives here, so a restyle changes one function per widget.

pub mod badge;
pub mod button;
pub mod card;
pub mod checkbox;
pub mod popover;
pub mod section_header;
pub mod segmented;
pub mod sheet;
pub mod slider;
pub mod tabs;

pub use badge::badge;
pub use button::{ButtonKind, ButtonSize, ToggleOn, button, tool_button};
pub use card::{CARD_RADIUS, card};
pub use checkbox::{checkbox, switch};
pub use popover::{float, popover_surface};
pub use section_header::section_header;
pub use segmented::{segment, segmented};
pub use sheet::{sheet_header, sheet_surface};
pub use slider::{Fill, slider, slider_row};
pub use tabs::{tab, tabs};
