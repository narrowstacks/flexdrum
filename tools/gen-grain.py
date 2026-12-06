#!/usr/bin/env python3
"""Writes the Rich style's grain texture (docs/theming.md, Rich and Flat).

Tileable grayscale fractal noise around mean grey, with its 3.5% opacity baked into the alpha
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
# The tile is 256 points; the @2x file holds it at 512 pixels.
SIZE_2X = 512
# Lattice cells across the tile per octave, coarse to fine, and each octave's weight: mostly
# fine grain with a little clumping.
OCTAVES = [(32, 0.25), (64, 0.45), (128, 0.75), (256, 1.0), (512, 0.9)]
# 3.5% of 255, rounded: 9 (3.53%).
ALPHA = round(0.035 * 255)
# Spread of the grey values around 128 (one standard deviation).
SPREAD = 46.0

OUT = os.path.join(os.path.dirname(__file__), "..", "crates", "flexdrum", "assets", "textures")


def smooth(t):
    return t * t * (3.0 - 2.0 * t)


def octave(rng, cells, size):
    """Value noise with `cells` lattice cells across a `size` pixel tile; the lattice wraps, so
    the tile does too."""
    lattice = [[rng.random() * 2.0 - 1.0 for _ in range(cells)] for _ in range(cells)]
    step = cells / size
    out = [0.0] * (size * size)
    for y in range(size):
        fy = y * step
        y0 = int(fy)
        ty = smooth(fy - y0)
        r0 = lattice[y0 % cells]
        r1 = lattice[(y0 + 1) % cells]
        row = y * size
        for x in range(size):
            fx = x * step
            x0 = int(fx)
            tx = smooth(fx - x0)
            x1 = (x0 + 1) % cells
            x0 %= cells
            top = r0[x0] + (r0[x1] - r0[x0]) * tx
            bottom = r1[x0] + (r1[x1] - r1[x0]) * tx
            out[row + x] = top + (bottom - top) * ty
    return out


def grain(size):
    rng = random.Random(SEED)
    total = [0.0] * (size * size)
    for cells, weight in OCTAVES:
        layer = octave(rng, min(cells, size), size)
        for i, v in enumerate(layer):
            total[i] += v * weight
    mean = sum(total) / len(total)
    sd = (sum((v - mean) ** 2 for v in total) / len(total)) ** 0.5
    return [max(0, min(255, round(128 + (v - mean) / sd * SPREAD))) for v in total]


def downsample(px, size):
    """Halves a tile by averaging 2 x 2 blocks (the 1x file from the @2x one)."""
    half = size // 2
    out = []
    for y in range(half):
        for x in range(half):
            i = 2 * y * size + 2 * x
            out.append(round((px[i] + px[i + 1] + px[i + size] + px[i + size + 1]) / 4))
    return out, half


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
    big = grain(SIZE_2X)
    write_png(os.path.join(OUT, "grain@2x.png"), big, SIZE_2X)
    small, half = downsample(big, SIZE_2X)
    write_png(os.path.join(OUT, "grain.png"), small, half)


if __name__ == "__main__":
    main()
