//! The app's look: neutral grays so the UI never tints how a picture is judged, one accent color,
//! and a few custom controls (segmented buttons, panel headers, tool buttons) drawn the same way
//! everywhere. The user picks the UI brightness, accent and text size in Preferences.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{Icon, Sizable, StyledExt, Theme, ThemeMode};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::icons::IconName;
use crate::workspace::testid::{Tagged, tid};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Brightness {
    Black,
    Dark,
    Medium,
    Light,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Accent {
    /// Darkroom safelight amber.
    Amber,
    Blue,
    Green,
    Magenta,
    Graphite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TextSize {
    Small,
    Normal,
    Large,
}

impl Brightness {
    pub const ALL: [Brightness; 4] = [
        Brightness::Black,
        Brightness::Dark,
        Brightness::Medium,
        Brightness::Light,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Brightness::Black => "Black",
            Brightness::Dark => "Dark",
            Brightness::Medium => "Medium",
            Brightness::Light => "Light",
        }
    }
}

impl Accent {
    pub const ALL: [Accent; 5] = [
        Accent::Amber,
        Accent::Blue,
        Accent::Green,
        Accent::Magenta,
        Accent::Graphite,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Accent::Amber => "Amber",
            Accent::Blue => "Blue",
            Accent::Green => "Green",
            Accent::Magenta => "Magenta",
            Accent::Graphite => "Graphite",
        }
    }
    pub fn rgb(self) -> u32 {
        match self {
            Accent::Amber => 0xf2a93b,
            Accent::Blue => 0x4a90e2,
            Accent::Green => 0x3fb27f,
            Accent::Magenta => 0xd9508a,
            Accent::Graphite => 0xa3a3aa,
        }
    }
    fn foreground(self) -> u32 {
        match self {
            Accent::Blue | Accent::Magenta => 0xffffff,
            _ => 0x17171a,
        }
    }
}

impl TextSize {
    pub const ALL: [TextSize; 3] = [TextSize::Small, TextSize::Normal, TextSize::Large];
    pub fn label(self) -> &'static str {
        match self {
            TextSize::Small => "Small",
            TextSize::Normal => "Normal",
            TextSize::Large => "Large",
        }
    }
    fn px(self) -> f32 {
        match self {
            TextSize::Small => 13.0,
            TextSize::Normal => 14.0,
            TextSize::Large => 16.0,
        }
    }
}

/// The colors the app's own drawing uses; the component theme is set from the same values.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub app: Hsla,
    pub panel: Hsla,
    pub raised: Hsla,
    pub hover: Hsla,
    pub border: Hsla,
    pub viewer: Hsla,
    pub fg: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub accent_fg: Hsla,
    pub accent_soft: Hsla,
    pub danger: Hsla,
    pub ok: Hsla,
    pub warn: Hsla,
    pub dark: bool,
}

impl Global for Palette {}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

impl Palette {
    pub fn new(b: Brightness, a: Accent) -> Palette {
        //          app       panel     raised    hover     border    viewer    fg        muted
        let g = match b {
            Brightness::Black => [
                0x0e0e0f, 0x161618, 0x202023, 0x2a2a2e, 0x2a2a2e, 0x09090a, 0xe4e4e6, 0x8a8a91,
            ],
            Brightness::Dark => [
                0x1b1b1d, 0x232326, 0x2e2e32, 0x38383d, 0x37373c, 0x141415, 0xe8e8ea, 0x9b9ba2,
            ],
            Brightness::Medium => [
                0x383838, 0x424242, 0x4e4e4e, 0x5a5a5a, 0x2c2c2c, 0x303030, 0xf0f0f0, 0xb8b8b8,
            ],
            Brightness::Light => [
                0xd4d4d6, 0xe6e6e8, 0xf6f6f7, 0xdcdcdf, 0xb9b9be, 0xbdbdc0, 0x1c1c1f, 0x5c5c63,
            ],
        };
        let accent = c(a.rgb());
        Palette {
            app: c(g[0]),
            panel: c(g[1]),
            raised: c(g[2]),
            hover: c(g[3]),
            border: c(g[4]),
            viewer: c(g[5]),
            fg: c(g[6]),
            muted: c(g[7]),
            accent,
            accent_fg: c(a.foreground()),
            accent_soft: accent.opacity(0.18),
            danger: c(0xe5484d),
            ok: c(0x46a758),
            warn: c(0xf5b83d),
            dark: b != Brightness::Light,
        }
    }
}

/// Applies a look to the component theme and stores the palette for the app's own drawing.
pub fn apply(b: Brightness, a: Accent, t: TextSize, cx: &mut App) {
    let p = Palette::new(b, a);
    Theme::change(
        if p.dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    Theme::update(cx, |th| {
        th.font_size = px(t.px());
        th.radius = px(5.);
        th.radius_lg = px(8.);
        th.shadow = false;
        let k = &mut th.colors;
        k.background = p.app;
        k.foreground = p.fg;
        k.border = p.border;
        k.muted = p.raised;
        k.muted_foreground = p.muted;
        k.sidebar = p.panel;
        k.sidebar_border = p.border;
        k.sidebar_foreground = p.fg;
        k.accent = p.accent_soft;
        k.accent_foreground = p.fg;
        k.primary = p.accent;
        k.primary_hover = p.accent.opacity(0.88);
        k.primary_active = p.accent.opacity(0.75);
        k.primary_foreground = p.accent_fg;
        k.secondary = p.raised;
        k.secondary_hover = p.hover;
        k.secondary_active = p.hover;
        k.secondary_foreground = p.fg;
        // Default buttons: a raised surface that reads against the panel, a clear hover, and
        // the accent's soft tint while pressed or selected.
        k.button = p.raised;
        k.button_hover = p.hover;
        k.button_active = p.accent_soft;
        k.button_foreground = p.fg;
        k.button_primary = p.accent;
        k.button_primary_hover = p.accent.opacity(0.88);
        k.button_primary_active = p.accent.opacity(0.75);
        k.button_primary_foreground = p.accent_fg;
        k.ring = p.accent;
        k.selection = p.accent.opacity(0.35);
        k.caret = p.accent;
        k.slider_bar = p.accent;
        k.slider_thumb = p.fg;
        k.switch = p.accent;
        k.input = p.border;
        k.popover = p.raised;
        k.popover_foreground = p.fg;
        k.list_active = p.accent_soft;
        k.list_active_border = p.accent;
        k.list_hover = p.hover;
        k.scrollbar = p.panel.opacity(0.0);
        k.scrollbar_thumb = p.hover;
        k.scrollbar_thumb_hover = p.muted;
        k.progress_bar = p.accent;
        k.danger = p.danger;
        k.warning = p.warn;
        k.success = p.ok;
        k.title_bar = p.panel;
        k.status_bar = p.panel;
        k.overlay = c(0x000000).opacity(0.55);
    });
    cx.set_global(p);
}

pub fn palette(cx: &App) -> Palette {
    *cx.global::<Palette>()
}

pub fn icon(name: IconName) -> Icon {
    Icon::new(name)
}

/// A square icon-only button for toolbars, with a tooltip.
pub fn tool_button(id: impl Into<ElementId>, name: IconName, tooltip: &str) -> Button {
    Button::new(id)
        .icon(icon(name))
        .ghost()
        .small()
        .tooltip(tooltip.to_string())
}

/// A rounded group of mutually exclusive options; add `segment`s as children.
pub fn segmented(cx: &App) -> Div {
    let p = palette(cx);
    div()
        .h_flex()
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(7.))
        .bg(p.app)
        .border_1()
        .border_color(p.border)
}

/// One option of a [`segmented`] control.
pub fn segment(
    id: impl Into<ElementId>,
    label: &str,
    icon_name: Option<IconName>,
    selected: bool,
    disabled: bool,
    cx: &App,
) -> Tagged<Stateful<Div>> {
    let p = palette(cx);
    let id = id.into();
    tid(
        &id,
        div()
            .id(id.clone())
            .flex_1()
            .h_flex()
            .justify_center()
            .gap_1()
            .px_2()
            .py(px(3.))
            .rounded(px(5.))
            .text_xs()
            .whitespace_nowrap()
            .when(selected, |d| d.bg(p.accent).text_color(p.accent_fg))
            .when(!selected && !disabled, |d| {
                d.text_color(p.fg).cursor_pointer().hover(|d| d.bg(p.hover))
            })
            .when(disabled && !selected, |d| {
                d.text_color(p.muted.opacity(0.5))
            })
            .when_some(icon_name, |d, n| d.child(icon(n).xsmall()))
            .child(label.to_string()),
    )
}

/// A panel section title: small caps, optional icon, a chevron when it can collapse.
pub fn section_header(
    id: impl Into<ElementId>,
    title: &str,
    icon_name: Option<IconName>,
    collapsed: Option<bool>,
    cx: &App,
) -> Tagged<Stateful<Div>> {
    let p = palette(cx);
    let id = id.into();
    tid(
        &id,
        div()
            .id(id.clone())
            .h_flex()
            .gap_1p5()
            .pt_3()
            .pb_1p5()
            .text_xs()
            .font_semibold()
            .text_color(p.muted)
            .when(collapsed.is_some(), |d| {
                d.cursor_pointer().hover(|d| d.text_color(p.fg))
            })
            .when_some(collapsed, |d, c| {
                d.child(
                    icon(if c {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    })
                    .xsmall(),
                )
            })
            .when_some(icon_name, |d, n| d.child(icon(n).xsmall()))
            .child(title.to_uppercase()),
    )
}

/// A small rounded label, e.g. a count or a state.
pub fn badge(text: impl Into<SharedString>, bg: Hsla, fg: Hsla) -> Div {
    div()
        .px(px(5.))
        .rounded(px(4.))
        .bg(bg)
        .text_color(fg)
        .text_xs()
        .child(text.into())
}
