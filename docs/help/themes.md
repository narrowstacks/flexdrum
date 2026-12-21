---
title: Themes
description: Select a theme for the interface, or make your own theme file.
section: settings
order: 10
elements: pref-theme, pref-themes-open, pref-themes-reload
---
A theme sets the colors of the interface: the panels, the text, the lines and the accent color.

1. Go to **Settings > Application**.
2. Click the **Theme** menu.
3. Put the pointer on a theme, or press the Up Arrow or Down Arrow key to go to a theme. The window shows that theme, but Flexdrum does not keep it yet.
4. Click the theme that you want, or press Return (Enter). Flexdrum keeps your selection with the other settings.

If you close the menu and do not click a theme, the window goes back to your theme.

The menu has three groups:

- **Built-in**: **System**, **Black**, **Dark**, **Medium** and **Light**. These themes are neutral gray. **System** uses **Dark** or **Light**, as your computer does, and changes when your computer changes. A new installation starts with **System**.
- **Included**: themes that use the colors of known color palettes.
- **Custom**: the themes that you make.

## What a theme does not change

A theme never changes how your pictures look. This is important when you judge color.

- The area around the picture in the viewer comes from **Viewer surround**, not from the theme. Use **18% gray** when you judge color.
- The area behind thumbnails and the densitometer loupe stays neutral gray in all included themes.
- The color histogram, the densitometer values and the clipping overlays use fixed colors in all themes. The gray histogram of B&W film uses the text color of the theme, so you can see it on light and dark themes.
- Slider tracks stay neutral gray in all included themes.

A theme with a strong color in the panels can change how your eyes see the colors in the picture. Before you make color decisions, use a built-in theme.

## Included themes

These themes use the colors of known palettes. Some text and status colors are a little lighter or darker than in the palette. Thus all text has a contrast of 4.5:1 or more.

- **Catppuccin Latte**, **Catppuccin Frappé**, **Catppuccin Macchiato** and **Catppuccin Mocha**
- **Dracula**
- **Gruvbox Dark** and **Gruvbox Light**
- **Nord**
- **Rosé Pine**
- **Solarized Dark** and **Solarized Light**
- **Tokyo Night**

Each included theme sets its own accent color. When you select one, **Accent color** has no effect.

The palettes are by their authors and are used under the MIT License. Flexdrum is not made or approved by these authors. The full notices are in the Flexdrum source code.

[Palette credits and licenses](https://github.com/narrowstacks/flexdrum/blob/main/crates/flexdrum/assets/themes/LICENSES.md)

## Make your own theme

A theme file is a JSON file. It names a built-in theme as its base, and it changes only the colors that you give. All other values come from the base.

1. Go to **Settings > Application**.
2. Click **Show themes folder** next to **Custom themes**. Flexdrum makes the folder if it does not exist.
3. Put a theme file in the folder. The file name must end in `.json`.
4. Click **Reload themes**.
5. Select your theme in the **Custom** group of the **Theme** menu.

The themes folder is at these locations:

- macOS: `~/Library/Application Support/Flexdrum/Themes/`
- Linux: `~/.config/Flexdrum/Themes/`
- Windows: `%APPDATA%\Flexdrum\Themes\`

To start, copy an included theme from the Flexdrum source code and change its name. If your file has the same name as an included theme, your file replaces that theme.

[Included theme files](https://github.com/narrowstacks/flexdrum/tree/main/crates/flexdrum/assets/themes)

## The theme file

These are the most important keys. Write colors as `#rrggbb`.

- `name`: the name in Settings, at most 40 characters. It cannot be the name of a built-in theme.
- `base`: `Black`, `Dark`, `Medium` or `Light`. If you do not give a base, the base is `Dark`.
- `surfaces`: the backgrounds and lines. `app` is the window background, `panel` is the panels, `raised` is the controls, `hover` is the rows under the pointer and `border` is the lines.
- `text`: `fg` is the main text and `muted` is the secondary text. The theming reference has the other text keys.
- `accent`: the accent color. If you give it, it replaces the accent color in Settings.
- `semantic`: the status colors `danger`, `ok` and `warn`.

Do not set `surfaces.viewer` or `surfaces.control` to a color that is not gray. These colors are near your pictures.

The full list of keys is in the theming reference.

[Theming reference](https://github.com/narrowstacks/flexdrum/blob/main/docs/theming.md)

## If a theme does not load

- If a file is not correct JSON, has an unknown key or has a value that is not permitted, Flexdrum does not load it. **Settings > Application** shows the file name and the problem.
- If a text color or the warning color has a contrast of less than 4.5:1 on the panel, the theme loads. Settings shows a warning below the theme.
- If you remove the file of the theme that you use, Flexdrum uses your last built-in theme.
