# Themes

Flexdrum's look is plain data: surfaces, text colors, an accent, status colors, corner radii and
a type scale. The built-in themes (Black, Dark, Medium, Light) are written in the same model
(`crates/flexdrum/src/theme/builtin.rs`), and you can add your own as JSON files.

## Where theme files go

Put `*.json` files in the `Themes` folder of the config folder:

- macOS: `~/Library/Application Support/Flexdrum/Themes/`
- Linux: `~/.config/Flexdrum/Themes/`
- Windows: `%APPDATA%\Flexdrum\Themes\`

`FLEXDRUM_CONFIG_DIR` moves the config folder; `FLEXDRUM_THEMES_DIR` points at a themes folder
directly. Settings > Appearance > Custom themes lists the themes, opens the folder and reloads it
after you edit a file. The choice is saved with the other settings.

## Format

A theme file names a built-in `base` (Dark when left out) and overrides any part of it. Only the
keys you give change; everything else comes from the base. Colors are `#rrggbb` (or `#rgb`).

```json
{
  "name": "Graphite Blue",
  "base": "Dark",
  "surfaces": { "app": "#121316", "panel": "#1e2024", "raised": "#292c31", "border": "#363a40" },
  "text": { "muted": "#a3a7ae" },
  "accent": "#5b9bf0",
  "radius": { "control": 4, "card": 8 },
  "type": { "body": 13 }
}
```

This file is in the repo as [`themes/example.json`](themes/example.json), and a unit test loads it.

| Key | Meaning |
| --- | --- |
| `name` | Shown in Settings; the file name when left out. Must not be a built-in name. At most 40 characters. |
| `base` | `Black`, `Dark`, `Medium` or `Light`. |
| `dark` | `true` for dark themes (components fall back to their dark defaults). Taken from the base. |
| `surfaces.app` | The window's ground behind the panels; keep it darker (or, in light themes, dimmer) than `panel`. |
| `surfaces.panel` | Panels and cards. |
| `surfaces.raised` | Controls and popovers on a panel. |
| `surfaces.hover` | Hovered rows and buttons. |
| `surfaces.border` | Lines between areas and around controls. |
| `surfaces.viewer` | Behind thumbnails and the loupe. The main viewer uses Settings > Appearance > Viewer surround instead. |
| `surfaces.control` | Neutral fill of checked checkboxes and slider tracks. Keep it gray so it never tints how a picture looks. |
| `text.fg` | Main text. |
| `text.muted` | Help text and secondary values. |
| `text.disabled` | Labels of controls that cannot be used now. |
| `text.on_control` | The check mark on `surfaces.control`. |
| `accent` | The theme's own accent. When set, it replaces the accent chosen in Settings. |
| `on_accent` | Text on the accent. Left out, the better of near-black and white is used. |
| `semantic.danger`, `semantic.ok`, `semantic.warn` | Status colors, also used as text on panels. |
| `radius.control`, `radius.card` | Corner radii in pixels, 0 to 24. |
| `type.caption`, `type.body`, `type.label`, `type.title`, `type.header` | Text sizes in pixels at the Normal text size, 8 to 24. Settings > Text size scales them. |

## Validation

- A file that is not valid JSON, has an unknown key (a typo such as `"pannel"`), a bad color, a
  radius or size out of range, or a name another file already uses is not loaded. Settings lists
  the file and the reason, and the app keeps the built-in theme.
- A theme whose text, muted text, disabled text or warnings fall below 4.5:1 contrast on `panel`
  still loads. Settings shows a warning under it.
- If the chosen theme's file is removed or breaks, the app uses the built-in theme chosen last and
  says so in Settings.

## Accents

Settings offers Amber (the default), Orange, Red, Magenta, Purple, Blue, Teal, Green, Graphite,
and on macOS System, which follows the accent color in System Settings (it is read again when the
window comes back to the front). Text on the accent is near-black or white, whichever contrasts
more. If neither reaches 4.5:1 (macOS's own blue), the accent fill is lightened or darkened until
one does.

The accent marks selected options, focus rings and primary buttons. Slider tracks and checkboxes
use the neutral `surfaces.control`.
