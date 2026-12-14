#!/usr/bin/env python3
"""Writes the included themes (docs/theming.md, Included themes) from well-known palettes:

    crates/flexdrum/assets/themes/<id>.json

Each theme maps a palette's own colors onto Flexdrum's theme keys. Text and status colors must
read at 4.5:1 on the panel; where a palette color does not, it is moved toward white (dark
themes) or black (light themes) in small steps until it does, and the script says so. The
viewer and slider-track colors are never set: they come from the neutral built-in base, so a
theme never tints how a picture looks.

The palettes are MIT licensed; crates/flexdrum/assets/themes/LICENSES.md has the notices.
Standard library only:

    python3 tools/gen-themes.py
"""

import json
import os

OUT = os.path.join(os.path.dirname(__file__), "..", "crates", "flexdrum", "assets", "themes")


def channels(hex_):
    v = int(hex_[1:], 16)
    return [((v >> s) & 0xFF) / 255 for s in (16, 8, 0)]


def from_channels(c):
    r, g, b = (round(min(max(x, 0.0), 1.0) * 255) for x in c)
    return f"#{r:02x}{g:02x}{b:02x}"


def luminance(hex_):
    def lin(c):
        return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4

    r, g, b = (lin(c) for c in channels(hex_))
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def contrast(a, b):
    la, lb = luminance(a), luminance(b)
    return (max(la, lb) + 0.05) / (min(la, lb) + 0.05)


def shade(hex_, t):
    """Same as Color::shade: t > 0 toward white, t < 0 toward black."""
    return from_channels(
        [c + (1 - c) * t if t >= 0 else c * (1 + t) for c in channels(hex_)]
    )


def readable(hex_, panel, dark, what, theme):
    """`hex_` moved until it reads at 4.5:1 on `panel` (with a little margin for rounding)."""
    d = 1 if dark else -1
    for i in range(0, 101):
        c = shade(hex_, d * 0.01 * i)
        if contrast(c, panel) >= 4.55:
            if i:
                print(f"  {theme}: {what} {hex_} -> {c} ({contrast(c, panel):.2f}:1)")
            return c
    raise SystemExit(f"{theme}: {what} {hex_} cannot reach 4.5:1 on {panel}")


# Each theme: (file id, name, base, attribution key, surfaces, text, accent, semantic).
# surfaces: app, panel, raised, hover, border. text: fg, muted, disabled.
# semantic: danger, ok, warn.
THEMES = [
    # Catppuccin: https://catppuccin.com/palette (crust, mantle/base, surface0-2, text,
    # subtext0, overlay, mauve, red, green, yellow).
    ("catppuccin-latte", "Catppuccin Latte", "Light", "catppuccin",
     ["#dce0e8", "#e6e9ef", "#eff1f5", "#ccd0da", "#acb0be"],
     ["#4c4f69", "#5c5f77", "#6c6f85"],
     "#8839ef", ["#d20f39", "#40a02b", "#df8e1d"]),
    ("catppuccin-frappe", "Catppuccin Frappé", "Dark", "catppuccin",
     ["#232634", "#303446", "#414559", "#51576d", "#51576d"],
     ["#c6d0f5", "#a5adce", "#838ba7"],
     "#ca9ee6", ["#e78284", "#a6d189", "#e5c890"]),
    ("catppuccin-macchiato", "Catppuccin Macchiato", "Dark", "catppuccin",
     ["#181926", "#24273a", "#363a4f", "#494d64", "#494d64"],
     ["#cad3f5", "#a5adcb", "#8087a2"],
     "#c6a0f6", ["#ed8796", "#a6da95", "#eed49f"]),
    ("catppuccin-mocha", "Catppuccin Mocha", "Dark", "catppuccin",
     ["#11111b", "#1e1e2e", "#313244", "#45475a", "#45475a"],
     ["#cdd6f4", "#a6adc8", "#7f849c"],
     "#cba6f7", ["#f38ba8", "#a6e3a1", "#f9e2af"]),
    # Dracula: https://draculatheme.com/spec
    ("dracula", "Dracula", "Dark", "dracula",
     ["#191a21", "#282a36", "#343746", "#44475a", "#44475a"],
     ["#f8f8f2", "#c4c7d6", "#6272a4"],
     "#bd93f9", ["#ff5555", "#50fa7b", "#f1fa8c"]),
    # Nord: https://www.nordtheme.com/docs/colors-and-palettes (nord0-15; the ground is nord0
    # made darker, so the panels stand out from it).
    ("nord", "Nord", "Dark", "nord",
     ["#242933", "#2e3440", "#3b4252", "#434c5e", "#4c566a"],
     ["#eceff4", "#d8dee9", "#a3abbb"],
     "#88c0d0", ["#bf616a", "#a3be8c", "#ebcb8b"]),
    # Gruvbox: https://github.com/morhetz/gruvbox
    ("gruvbox-dark", "Gruvbox Dark", "Dark", "gruvbox",
     ["#1d2021", "#282828", "#3c3836", "#504945", "#504945"],
     ["#ebdbb2", "#a89984", "#928374"],
     "#fabd2f", ["#fb4934", "#b8bb26", "#fe8019"]),
    ("gruvbox-light", "Gruvbox Light", "Light", "gruvbox",
     ["#ebdbb2", "#fbf1c7", "#f9f5d7", "#f2e5bc", "#bdae93"],
     ["#3c3836", "#665c54", "#7c6f64"],
     "#af3a03", ["#9d0006", "#79740e", "#b57614"]),
    # Solarized: https://ethanschoonover.com/solarized/ (base03-base3 and the accents).
    ("solarized-dark", "Solarized Dark", "Dark", "solarized",
     ["#00212b", "#002b36", "#073642", "#0d4350", "#0d4350"],
     ["#93a1a1", "#839496", "#657b83"],
     "#268bd2", ["#dc322f", "#859900", "#b58900"]),
    ("solarized-light", "Solarized Light", "Light", "solarized",
     ["#e4ddc8", "#eee8d5", "#fdf6e3", "#e4ddc8", "#93a1a1"],
     ["#073642", "#586e75", "#657b83"],
     "#268bd2", ["#dc322f", "#859900", "#b58900"]),
    # Tokyo Night: https://github.com/enkia/tokyo-night-vscode-theme
    ("tokyo-night", "Tokyo Night", "Dark", "tokyo-night",
     ["#16161e", "#1a1b26", "#24283b", "#292e42", "#292e42"],
     ["#c0caf5", "#a9b1d6", "#787c99"],
     "#7aa2f7", ["#f7768e", "#9ece6a", "#e0af68"]),
    # Rosé Pine: https://rosepinetheme.com/palette
    ("rose-pine", "Rosé Pine", "Dark", "rose-pine",
     ["#191724", "#1f1d2e", "#26233a", "#403d52", "#403d52"],
     ["#e0def4", "#908caa", "#6e6a86"],
     "#c4a7e7", ["#eb6f92", "#9ccfd8", "#f6c177"]),
]


def main():
    os.makedirs(OUT, exist_ok=True)
    for fid, name, base, _src, s, t, accent, sem in THEMES:
        dark = base != "Light"
        panel = s[1]
        fix = lambda c, what: readable(c, panel, dark, what, name)  # noqa: E731
        theme = {
            "name": name,
            "base": base,
            "surfaces": dict(zip(["app", "panel", "raised", "hover", "border"], s)),
            "text": {
                "fg": fix(t[0], "text"),
                "muted": fix(t[1], "muted"),
                "disabled": fix(t[2], "disabled"),
            },
            "accent": accent,
            "semantic": {
                "danger": fix(sem[0], "danger"),
                "ok": fix(sem[1], "ok"),
                "warn": fix(sem[2], "warn"),
            },
        }
        path = os.path.join(OUT, f"{fid}.json")
        with open(path, "w", encoding="utf-8") as f:
            json.dump(theme, f, indent=2, ensure_ascii=False)
            f.write("\n")
    print(f"wrote {len(THEMES)} themes to {os.path.normpath(OUT)}")


if __name__ == "__main__":
    main()
