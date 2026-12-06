//! The app's look: neutral grays so the UI never tints how a picture is judged, one accent color,
//! and a few custom controls (segmented buttons, panel headers, tool buttons) drawn the same way
//! everywhere. The user picks the theme, accent, text size and viewer surround in Settings.
//!
//! Themes are plain data (`model`): the built-in ones (`builtin`) and the user's files
//! (`user_themes`, docs/theming.md).

pub mod accent;
pub mod builtin;
pub mod model;
pub mod surround;
pub mod type_scale;
pub mod user_themes;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{Icon, Sizable, StyledExt, Theme, ThemeMode};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::icons::IconName;
use crate::workspace::testid::{Tagged, tid};

pub use accent::Accent;
pub use builtin::Brightness;
pub use model::{Color, ThemeSpec};
pub use surround::ViewerSurround;
pub use type_scale::{TextRole, TextRoleExt, TypeScale};
pub use user_themes::UserThemes;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TextSize {
    Small,
    Normal,
    Large,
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

/// The colors and sizes the app's own drawing uses; the component theme is set from the same
/// values.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub app: Hsla,
    pub panel: Hsla,
    pub raised: Hsla,
    pub hover: Hsla,
    pub border: Hsla,
    /// Behind thumbnails and the loupe.
    pub viewer: Hsla,
    /// Around the picture in the viewer (Settings > Appearance > Viewer surround).
    pub surround: Hsla,
    pub fg: Hsla,
    pub muted: Hsla,
    pub disabled: Hsla,
    /// Neutral fill of checked boxes and slider tracks.
    pub control: Hsla,
    pub control_fg: Hsla,
    pub accent: Hsla,
    pub accent_fg: Hsla,
    pub accent_soft: Hsla,
    pub danger: Hsla,
    pub ok: Hsla,
    pub warn: Hsla,
    pub dark: bool,
    pub radius: model::Radii,
    /// Text role sizes at the chosen text size.
    pub type_scale: TypeScale,
}

impl Global for Palette {}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

impl Palette {
    pub fn new(spec: &ThemeSpec, a: Accent, t: TextSize, surround: ViewerSurround) -> Palette {
        let (s, tx, sem) = (&spec.surfaces, &spec.text, &spec.semantic);
        let (accent, accent_fg) =
            model::accent_pair(spec.accent.unwrap_or(Color(a.rgb())), spec.on_accent);
        let accent = accent.hsla();
        Palette {
            app: s.app.hsla(),
            panel: s.panel.hsla(),
            raised: s.raised.hsla(),
            hover: s.hover.hsla(),
            border: s.border.hsla(),
            viewer: s.viewer.hsla(),
            surround: c(surround.rgb()),
            fg: tx.fg.hsla(),
            muted: tx.muted.hsla(),
            disabled: tx.disabled.hsla(),
            control: s.control.hsla(),
            control_fg: tx.on_control.hsla(),
            accent,
            accent_fg: accent_fg.hsla(),
            accent_soft: accent.opacity(0.18),
            danger: sem.danger.hsla(),
            ok: sem.ok.hsla(),
            warn: sem.warn.hsla(),
            dark: spec.dark,
            radius: spec.radius,
            type_scale: spec.type_scale.scaled(t.px() / TextSize::Normal.px()),
        }
    }
}

/// Everything the user chose about the look (kept in settings).
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub brightness: Brightness,
    /// A user theme by name; the built-in `brightness` is used when it is None or not found.
    pub user_theme: Option<String>,
    pub accent: Accent,
    pub text_size: TextSize,
    pub surround: ViewerSurround,
}

/// The theme `look` names: its user theme when that loaded, else the built-in one.
pub fn spec_for(look: &Look, cx: &App) -> ThemeSpec {
    look.user_theme
        .as_deref()
        .and_then(|name| cx.try_global::<UserThemes>()?.find(name))
        .map(|t| t.spec.clone())
        .unwrap_or_else(|| look.brightness.spec())
}

/// Applies a look to the component theme and stores the palette for the app's own drawing.
/// User themes come from the [`UserThemes`] global (`load_user_themes`).
pub fn apply(look: &Look, cx: &mut App) {
    let spec = spec_for(look, cx);
    let p = Palette::new(&spec, look.accent, look.text_size, look.surround);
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
        th.font_size = px(look.text_size.px());
        th.radius = px(p.radius.control);
        th.radius_lg = px(p.radius.card);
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
        // `primary` colors checkboxes (and switches): neutral, like the slider tracks.
        k.primary = p.control;
        k.primary_hover = p.control.opacity(0.88);
        k.primary_active = p.control.opacity(0.75);
        k.primary_foreground = p.control_fg;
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
        k.slider_bar = p.control;
        k.slider_thumb = p.fg;
        k.switch = p.control;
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

/// Reads the user themes from `dir` (`$FLEXDRUM_THEMES_DIR` instead when set) into the
/// [`UserThemes`] global; call [`apply`] after it.
pub fn load_user_themes(dir: std::path::PathBuf, cx: &mut App) {
    let dir = std::env::var_os(user_themes::THEMES_DIR_ENV)
        .map(std::path::PathBuf::from)
        .unwrap_or(dir);
    cx.set_global(user_themes::load(&dir));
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
            .when(disabled && !selected, |d| d.text_color(p.disabled))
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
