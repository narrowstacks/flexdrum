//! The app's look: neutral grays so the UI never tints how a picture is judged, and one accent
//! color. The user picks the theme, accent, text size and viewer surround in Settings. The
//! controls drawn from these tokens are in `widgets`.
//!
//! Themes are plain data (`model`): the built-in ones (`builtin`), the included palettes
//! (`included`) and the user's files (`user_themes`, docs/theming.md).

pub mod accent;
pub mod builtin;
pub mod effects;
pub mod included;
pub mod model;
pub mod surround;
pub mod type_scale;
pub mod user_themes;

use gpui_kit::component::{Icon, Theme, ThemeMode};
use gpui_kit::*;

use crate::icons::IconName;

pub use accent::Accent;
pub use builtin::Brightness;
pub use model::{Color, Style, ThemeSpec};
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

    /// The size's name as shown; [`TextSize::label`] stays the English id.
    pub fn name(self) -> String {
        match self {
            TextSize::Small => crate::t!("appearance-text-small"),
            TextSize::Normal => crate::t!("appearance-text-normal"),
            TextSize::Large => crate::t!("appearance-text-large"),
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
    /// Around the picture in the viewer (Settings > Application > Viewer surround).
    pub surround: Hsla,
    pub fg: Hsla,
    pub muted: Hsla,
    pub disabled: Hsla,
    /// Neutral fill of slider tracks and switches.
    pub control: Hsla,
    pub accent: Hsla,
    /// Text and icons on the accent fill.
    pub accent_fg: Hsla,
    /// The accent as text on panels (4.5:1 on `panel`).
    pub accent_text: Hsla,
    /// The accent as text on a selected segment chip (4.5:1 on its tinted fill).
    pub accent_selected_text: Hsla,
    pub accent_soft: Hsla,
    pub danger: Hsla,
    pub ok: Hsla,
    pub warn: Hsla,
    pub dark: bool,
    /// Rich or Flat; read only by `effects`.
    pub style: Style,
    /// The floating inspector's panel and card opacity in Rich (`effects::inspector_opacity`).
    pub inspector_alpha: (f32, f32),
    pub radius: model::Radii,
    /// Text role sizes at the chosen text size.
    pub type_scale: TypeScale,
}

impl Global for Palette {}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

impl Palette {
    pub fn new(spec: &ThemeSpec, look: &Look) -> Palette {
        let (s, tx, sem) = (&spec.surfaces, &spec.text, &spec.semantic);
        let fill = spec
            .accent
            .unwrap_or_else(|| look.accent.fill(spec.dark, s.panel));
        let ac = model::accent_colors(spec, fill);
        let accent = ac.fill.hsla();
        let mut p = Palette {
            app: s.app.hsla(),
            panel: s.panel.hsla(),
            raised: s.raised.hsla(),
            hover: s.hover.hsla(),
            border: s.border.hsla(),
            viewer: s.viewer.hsla(),
            surround: c(look.surround.rgb()),
            fg: tx.fg.hsla(),
            muted: tx.muted.hsla(),
            disabled: tx.disabled.hsla(),
            control: s.control.hsla(),
            accent,
            accent_fg: ac.on_fill.hsla(),
            accent_text: ac.text.hsla(),
            accent_selected_text: ac.selected_text.hsla(),
            accent_soft: accent.opacity(0.18),
            danger: sem.danger.hsla(),
            ok: sem.ok.hsla(),
            warn: sem.warn.hsla(),
            dark: spec.dark,
            style: spec.style.unwrap_or(look.style),
            inspector_alpha: (1., 1.),
            radius: spec.radius,
            type_scale: spec
                .type_scale
                .scaled(look.text_size.px() / TextSize::Normal.px()),
        };
        effects::settle(&mut p);
        p
    }
}

/// Everything the user chose about the look (kept in settings).
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub brightness: Brightness,
    /// System: Dark or Light as the OS appearance is ([`SystemAppearance`]), in place of
    /// `brightness`.
    pub follow_system: bool,
    /// A user or included theme by name; the built-in `brightness` is used when it is None or
    /// not found.
    pub user_theme: Option<String>,
    pub accent: Accent,
    pub text_size: TextSize,
    pub surround: ViewerSurround,
    /// Rich or Flat; a user theme's own style wins.
    pub style: Style,
}

/// Whether the OS shows dark windows, as the main window last told it. Dark until a window or
/// the app sets it ([`set_system_dark`]).
#[derive(Clone, Copy, Debug)]
pub struct SystemAppearance {
    pub dark: bool,
}

impl Global for SystemAppearance {}

/// Keeps the OS appearance for the System theme. Returns whether it changed.
pub fn set_system_dark(appearance: WindowAppearance, cx: &mut App) -> bool {
    let dark = matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    let changed = system_dark(cx) != dark;
    cx.set_global(SystemAppearance { dark });
    changed
}

/// Whether the OS shows dark windows (dark when not known).
pub fn system_dark(cx: &App) -> bool {
    cx.try_global::<SystemAppearance>().is_none_or(|s| s.dark)
}

impl Look {
    /// The built-in theme this look uses when it names no user theme: System follows the OS.
    pub fn built_in(&self, cx: &App) -> Brightness {
        match (self.follow_system, system_dark(cx)) {
            (false, _) => self.brightness,
            (true, true) => Brightness::Dark,
            (true, false) => Brightness::Light,
        }
    }
}

/// The theme `look` names: its user theme when that loaded, else the built-in one.
pub fn spec_for(look: &Look, cx: &App) -> ThemeSpec {
    look.user_theme
        .as_deref()
        .and_then(|name| cx.try_global::<UserThemes>()?.find(name))
        .map(|t| t.spec.clone())
        .unwrap_or_else(|| look.built_in(cx).spec())
}

/// Applies a look to the component theme and stores the palette for the app's own drawing.
/// User themes come from the [`UserThemes`] global (`load_user_themes`).
pub fn apply(look: &Look, cx: &mut App) {
    let spec = spec_for(look, cx);
    let p = Palette::new(&spec, look);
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
        // Depth comes from `effects` alone, never from the component library's own shadows.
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
        // `primary` colors checked checkboxes: the accent with its own check mark color, so a
        // checked box never reads as unchecked.
        k.primary = p.accent;
        k.primary_hover = p.accent.opacity(0.88);
        k.primary_active = p.accent.opacity(0.75);
        k.primary_foreground = p.accent_fg;
        k.secondary = p.raised;
        k.secondary_hover = p.hover;
        k.secondary_active = p.hover;
        k.secondary_foreground = p.fg;
        // Buttons, switches and the focus ring: `widgets::component_colors` below. Default
        // buttons take the accent's soft tint while pressed or selected.
        k.button_active = p.accent_soft;
        k.selection = p.accent.opacity(0.35);
        k.caret = p.accent;
        k.slider_bar = p.control;
        k.slider_thumb = p.fg;
        k.popover = p.raised;
        k.popover_foreground = p.fg;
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
        crate::widgets::component_colors(k, &p);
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
