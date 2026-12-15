# Themes

Flexdrum's look is plain data: surfaces, text colors, an accent, status colors, corner radii, a
type scale and a style. The built-in themes (Black, Dark, Medium, Light) are written in the same model
(`crates/flexdrum/src/theme/builtin.rs`), and you can add your own as JSON files.

## Included themes

Flexdrum ships twelve themes made from well-known palettes: Catppuccin (Latte, Frappé,
Macchiato, Mocha), Dracula, Gruvbox Dark and Light, Nord, Rosé Pine, Solarized Dark and Light,
and Tokyo Night. Settings > Application > Theme lists them in its Included group.

- They are theme files like a user's, in `crates/flexdrum/assets/themes/`, embedded in the app
  (`crates/flexdrum/src/theme/included.rs`) and read with the same parser and validation.
- `tools/gen-themes.py` writes them from each palette's own colors. Where a palette's text or
  status color reads below 4.5:1 on the panel, the script moves it toward white (dark themes)
  or black (light themes) until it reaches 4.5:1, and prints what it moved.
- They set `surfaces` (app, panel, raised, hover, border), `text` (fg, muted, disabled), an
  `accent` and `semantic`. They never set `surfaces.viewer`, `surfaces.control` or `style`: the
  areas next to pictures stay the neutral gray of the base, so a theme never tints how a picture
  is judged. Unit tests check this, the contrast of every text color and the accent.
- A user file with the same `name` replaces the included theme, so a person can copy one and
  change it.
- The palettes are MIT licensed. The notices are in `crates/flexdrum/assets/themes/LICENSES.md`,
  and the help topic (`docs/help/themes.md`) links to them.

To add one, add its palette to `tools/gen-themes.py`, run it, list the new file in
`included.rs`, add it to `LICENSES.md` and the help topic.

## Where theme files go

Put `*.json` files in the `Themes` folder of the config folder:

- macOS: `~/Library/Application Support/Flexdrum/Themes/`
- Linux: `~/.config/Flexdrum/Themes/`
- Windows: `%APPDATA%\Flexdrum\Themes\`

`FLEXDRUM_CONFIG_DIR` moves the config folder; `FLEXDRUM_THEMES_DIR` points at a themes folder
directly. Settings > Application > Theme lists the built-in, included and custom themes in one menu;
the pointer on an item previews that theme until the menu closes or you click one. Custom
themes opens the folder and reloads it after you edit a file. The choice is saved with the other settings.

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
| `surfaces.viewer` | Behind thumbnails and the loupe. The main viewer uses Settings > Application > Viewer surround instead. |
| `surfaces.control` | Neutral fill of slider tracks. Keep it gray so it never tints how a picture looks. |
| `text.fg` | Main text. |
| `text.muted` | Help text and secondary values. |
| `text.disabled` | Labels of controls that cannot be used now. |
| `text.on_control` | Unused now (checkboxes take the accent); still read so older theme files load. |
| `accent` | The theme's own accent. When set, it replaces the accent chosen in Settings. |
| `on_accent` | Text and icons on the accent (primary buttons, toggled icon buttons). Left out, the better of near-black and white is used. |
| `accent_text` | The accent as text on panels (links, counts). Left out, the accent is lightened (dark themes) or darkened (light themes) until it reads at 4.5:1 on `panel`. |
| `style` | `"rich"` or `"flat"`. When set, it replaces the style chosen in Settings. The built-in themes leave it out and follow Settings. |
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
window comes back to the front).

Each accent has two values: a bright one for the dark themes and a deep one for Light, so the
accent reads in both. Text on the accent is near-black or white, whichever contrasts more (white
on every Light accent). If neither reaches 4.5:1 (macOS's own blue), the accent fill is lightened
or darkened until one does; in Light, System is darkened until white text reads on it and it
reads as text on the panel. Unit tests check every built-in theme and accent: text on the accent
and the accent as text on the panel both reach 4.5:1.

| Accent | Dark themes | Light |
| --- | --- | --- |
| Amber | `#f2a93b` | `#9a5608` |
| Orange | `#f0803c` | `#a8480f` |
| Red | `#ef5b5b` | `#b8352a` |
| Magenta | `#d9508a` | `#a8306a` |
| Purple | `#9d7bf0` | `#6c4bc8` |
| Blue | `#4a90e2` | `#1d66b8` |
| Teal | `#2db0b0` | `#0c7070` |
| Green | `#3fb27f` | `#1b744b` |
| Graphite | `#a3a3aa` | `#5f5f66` |

The accent marks selected options, checked checkboxes, primary buttons and toggled icon buttons (a solid accent tile
with the icon in `on_accent`). Crop rectangles on the image are a two-tone line, near-white on the
crop's edge with near-black just outside it, so they read on any picture in every theme; their
labels are light text on a dark chip. Focus and selection use the neutral `text.fg`. Slider tracks use the neutral `surfaces.control`; checked checkboxes are filled with the accent and draw their check in `on_accent`.
Hovered rows and cards take `surfaces.hover`, and in Flat so do selected ones (Rich tints them with the accent, see Style); muted text on them is lightened (dark
themes) or darkened until it reads at 4.5:1 there, which a unit test checks in every built-in theme.

## Style

Settings > Application > Style picks Flat (the default) or Rich, whatever the theme and accent. A theme file's `style` key overrides it. Shapes are the same in both styles. Every effect comes from
one module, `crates/flexdrum/src/theme/effects.rs`, which returns nothing in Flat, so no widget
checks the style itself.

Flat draws solid fills from the palette, 1 px `surfaces.border` lines and an opaque inspector: no
shadows, rings, translucency or pulsing. Both styles take exactly the same room:
Rich only adds paint (shadows, rings, outlines drawn over the edge), never padding,
insets or borders that take space, so switching the style moves and resizes nothing
(`tests/ui/style-geometry.txt`).

Rich is quiet depth: solid fills everywhere, see-through hairline edges, and shadows only under
what floats. Cards stand out from the window ground by their tone, not by a shadow. There are no
gradients, no grain and no glow at rest.

| Where | Rich |
| --- | --- |
| Window ground | `app`, solid. |
| Cards on the ground (viewer, filmstrip, library, the holder editor) | `panel`, solid, with a 1 px edge of white at 7.5% (black at 9% in Light) in place of `surfaces.border`. No shadow. |
| Inspector | Docked beside the viewer like Flat's. Its two cards are `panel` at 80% with `raised` at 45% over it, translucent over the window ground, with the same edge and a floating shadow, (0,12) blur 32 at 28% and (0,1) blur 2 at 20%. |
| Popovers and sheets | The same edge and shadows (0,16) blur 40 at 35% and (0,2) blur 6 at 20%. |
| Primary buttons | The solid accent with a 1 px top highlight of white at 14%. |
| Other buttons | Solid, as in Flat. |
| Selected rows and cards | The accent at 14% over `panel`, with no ring (Flat: `surfaces.hover` with a ring in the text color at 55%). |
| Scan progress | The ring on a filmstrip card glows (the accent, blur 3, and the accent at 45%, blur 12, over a dark disc). While a batch scans, a ring around the Scan button breathes from 1.5 px of the accent at 18% to 4 px at 32% over 2.4 s, unless Reduce motion is on (then it holds at 1.5 px). The ring is a view of its own, so it redraws nothing else. The Scan button has no glow when no batch runs. |

Shadow strengths are for dark themes; in Light they are 0.38 of these.

Rich never puts a glow, ring or tint on pictures: not in the viewer around an image, on
thumbnails, the histogram or color readouts.

The inspector's 80% and 45% are where they start: over a ground that would pull its
text (text, muted, disabled, status and accent colors) below 4.5:1, the panel is made more opaque
and the cards fainter until it all reads; the accent text is taken further from the ground if it
still needs to. A unit test checks every built-in theme, accent and surround.

GPUI has no backdrop blur, so the translucent inspector has no blur. GPUI also draws a drop shadow
under the whole element, so the inspector's shadow darkens its own fill a little; the contrast
check counts it.
