#!/usr/bin/env python3
"""Draws the consoles' badges Discord shows beside what's played (crates/rustyshelf/assets/discord/<id>.png): each
console's light, from crates/rustyshelf-core/data/looks.json, with its spine's short name lettered on it. Discord
crops a small picture to a circle, so the name stays inside the middle. Run again after looks.json changes:

    python scripts/discord-badges.py
"""
import json
import os

from PIL import Image, ImageDraw, ImageFont

ROOT = os.path.join(os.path.dirname(__file__), "..")
LOOKS = os.path.join(ROOT, "crates", "rustyshelf-core", "data", "looks.json")
FONT = os.path.join(ROOT, "crates", "rustyshelf-core", "assets", "fonts", "Lexend-ExtraBold.ttf")
OUT = os.path.join(ROOT, "crates", "rustyshelf", "assets", "discord")
SIZE = 512
# the shelves that aren't a console's
SKIP = {"home", "all", "media"}
# spine names too long for a circle
SHORT = {"psx": "PS1", "dreamcast": "DC", "psvita": "VITA", "gamecom": "COM"}


def rgb(hex_colour):
    h = hex_colour.lstrip("#")
    return tuple(int(h[i : i + 2], 16) for i in (0, 2, 4))


def badge(style_id, style):
    top, bottom = (rgb(c) for c in style["tint"])
    img = Image.new("RGB", (SIZE, SIZE))
    px = img.load()
    for y in range(SIZE):
        t = y / (SIZE - 1)
        row = tuple(round(a + (b - a) * t) for a, b in zip(top, bottom))
        for x in range(SIZE):
            px[x, y] = row
    spine = style.get("spineBand") or style.get("band") or {}
    label = SHORT.get(style_id) or spine.get("label") or style_id.upper()
    draw = ImageDraw.Draw(img)
    # as large as fits a third of the way in from each side, so a circle crop keeps it whole
    size = 220
    while size > 40:
        font = ImageFont.truetype(FONT, size)
        box = draw.textbbox((0, 0), label, font=font)
        if box[2] - box[0] <= SIZE * 0.6 and box[3] - box[1] <= SIZE * 0.42:
            break
        size -= 4
    box = draw.textbbox((0, 0), label, font=font)
    x = (SIZE - (box[2] - box[0])) / 2 - box[0]
    y = (SIZE - (box[3] - box[1])) / 2 - box[1]
    draw.text((x, y), label, font=font, fill=(255, 255, 255))
    return img


def main():
    styles = json.load(open(LOOKS, encoding="utf-8"))["style"]
    os.makedirs(OUT, exist_ok=True)
    made = []
    for style_id, style in styles.items():
        if style_id in SKIP or not style.get("tint"):
            continue
        badge(style_id, style).save(os.path.join(OUT, f"{style_id}.png"), optimize=True)
        made.append(style_id)
    print(f"{len(made)} badges: {' '.join(made)}")


if __name__ == "__main__":
    main()
