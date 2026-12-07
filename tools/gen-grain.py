#!/usr/bin/env python3
"""Writes the Rich style's grain texture (docs/theming.md, Rich and Flat).

Tileable grayscale white noise, one independent grey value per device pixel, around mean grey, with its 3.5% opacity baked into the alpha
channel, as 8-bit grey + alpha PNGs:

    crates/flexdrum/assets/textures/grain.png      256 x 256 (1x displays)
    crates/flexdrum/assets/textures/grain@2x.png   512 x 512 (2x displays)

The seed is fixed, so running it again writes the same files. Standard library only:

    python3 tools/gen-grain.py
"""

import os
import random
import struct
import zlib

SEED = 848
# The tile is 256 points; the @2x file holds it at 512 pixels. Each file is its own noise at
# one cell per pixel (never a downsample or an upscale), so the grain is crisp at either scale.
SIZE_1X = 256
SIZE_2X = 512
# 3.5% of 255, rounded: 9 (3.53%).
ALPHA = round(0.035 * 255)
# Spread of the grey values around 128 (one standard deviation).
SPREAD = 46.0

OUT = os.path.join(os.path.dirname(__file__), "..", "crates", "flexdrum", "assets", "textures")


def grain(size, seed):
    """White noise: one value per pixel, scaled to SPREAD around 128. Per-pixel noise has no
    lattice, so it wraps by construction."""
    rng = random.Random(seed)
    total = [rng.gauss(0.0, 1.0) for _ in range(size * size)]
    mean = sum(total) / len(total)
    sd = (sum((v - mean) ** 2 for v in total) / len(total)) ** 0.5
    return [max(0, min(255, round(128 + (v - mean) / sd * SPREAD))) for v in total]


def write_png(path, px, size):
    raw = bytearray()
    for y in range(size):
        raw.append(0)  # no filter
        for v in px[y * size : (y + 1) * size]:
            raw += bytes((v, ALPHA))

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    # 8-bit grey + alpha.
    ihdr = struct.pack(">IIBBBBB", size, size, 8, 4, 0, 0, 0)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr)
    png += chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b"")
    with open(path, "wb") as f:
        f.write(png)


def main():
    os.makedirs(OUT, exist_ok=True)
    write_png(os.path.join(OUT, "grain@2x.png"), grain(SIZE_2X, SEED), SIZE_2X)
    write_png(os.path.join(OUT, "grain.png"), grain(SIZE_1X, SEED + 1), SIZE_1X)


if __name__ == "__main__":
    main()
