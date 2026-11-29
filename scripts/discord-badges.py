#!/usr/bin/env python3
"""Draws the consoles' badges Discord shows beside what's played (crates/rustyshelf/assets/discord/<id>.png): each
console's light from crates/rustyshelf-core/data/looks.json, with its logo on it in white, or its spine's short name
when it has no logo here. The logos are Public domain or CC0 files on Wikimedia Commons: their licence is checked
again on each run, a logo whose licence isn't one of those is left out, and SOURCES.md beside the badges lists each
file. Discord crops a small picture to a circle, so the logo stays inside the middle. Run again after looks.json or
the list below changes (needs the internet):

    python scripts/discord-badges.py
"""
import io
import json
import os
import time
import urllib.error
import urllib.parse
import urllib.request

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
# each console's logo: a file on Wikimedia Commons (NES, Famicom Disk System, Game Boy Advance, Mega Drive and Neo Geo
# are lettered: their logos come out as blots or too small in white)
LOGOS = {
    "gc": "Nintendo GameCube symbol logo.svg",
    "wii": "Wii.svg",
    "wiiu": "WiiU.svg",
    "sw": "Nintendo Switch Logo.svg",
    "sw2": "Nintendo Switch 2 logo.svg",
    "n3ds": "Nintendo 3DS logo.svg",
    "snes": "Super Nintendo Entertainment System logo.svg",
    "n64": "Nintendo 64 wordmark.svg",
    "gbc": "Game Boy Color logo.svg",
    "nds": "Nintendo DS Logo.svg",
    "ps2": "PlayStation 2 logo.svg",
    "ps3": "PlayStation 3 logo (2009).svg",
    "ps4": "PlayStation 4 - Logo.svg",
    "ps5": "PlayStation 5 logo and wordmark.svg",
    "psp": "PSP Logo.svg",
    "psvita": "PlayStation Vita logo.svg",
    "xbox": "Xbox 2001 (White).svg",
    "x360": "Xbox 360 logo.svg",
    "xboxone": "Xbox One logo wordmark.svg",
    "xone": "Xbox One logo wordmark.svg",
    "xsx": "Xbox Series X logo.svg",
    "dreamcast": "Dreamcast logo.svg",
    "saturn": "SEGA Saturn logo.png",
    "mastersystem": "Master System Logo.svg",
    "gamegear": "Game gear us-jp logo.svg",
    "segacd": "Sega CD Logo.svg",
    "sega32x": "Sega 32X logo.svg",
    "pcengine": "PC engine logo red.svg",
    "atari2600": "Logo Atari 2600.svg",
    "atarilynx": "Atari Lynx logo.svg",
    "wonderswan": "WonderSwan logo.svg",
    "ngp": "Neo Geo Pocket logo.svg",
    "ngpc": "Neo Geo Pocket Color logo.svg",
    "dos": "MS-DOS logo black.svg",
}
FREE = ("public domain", "cc0")
AGENT = "RustyShelf badge maker (personal emulator front end)"


def fetch(url, tries=4):
    for wait in (2, 8, 30, 60)[:tries]:
        time.sleep(wait)
        try:
            return urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": AGENT}), timeout=60).read()
        except urllib.error.HTTPError as e:
            if e.code != 429:
                raise
    raise RuntimeError(f"Wikimedia Commons kept refusing {url}")


def commons(title):
    """The file's 960-pixel render and its licence."""
    q = urllib.parse.urlencode({"action": "query", "titles": "File:" + title, "prop": "imageinfo", "iiprop": "url|extmetadata", "iiurlwidth": 960, "format": "json", "formatversion": 2})
    page = json.loads(fetch("https://commons.wikimedia.org/w/api.php?" + q))["query"]["pages"][0]
    info = (page.get("imageinfo") or [{}])[0]
    licence = ((info.get("extmetadata") or {}).get("LicenseShortName") or {}).get("value", "")
    return info.get("thumburl") or info.get("url"), licence, info.get("descriptionurl", "")


def rgb(hex_colour):
    h = hex_colour.lstrip("#")
    return tuple(int(h[i : i + 2], 16) for i in (0, 2, 4))


def background(style):
    top, bottom = (rgb(c) for c in style["tint"])
    img = Image.new("RGB", (SIZE, SIZE))
    px = img.load()
    for y in range(SIZE):
        t = y / (SIZE - 1)
        row = tuple(round(a + (b - a) * t) for a, b in zip(top, bottom))
        for x in range(SIZE):
            px[x, y] = row
    return img


def silhouette(logo):
    """The logo's shape as a white picture: its own transparency, or for one on a solid colour, what differs from it."""
    logo = logo.convert("RGBA")
    alpha = logo.getchannel("A")
    if sum(1 for a in alpha.tobytes() if a < 250) < logo.width * logo.height * 0.05:
        corner = logo.getpixel((0, 0))[:3]
        px = logo.tobytes()
        alpha = Image.frombytes("L", logo.size, bytes(min(255, sum(abs(px[i + c] - corner[c]) for c in range(3)) * 2) for i in range(0, len(px), 4)))
    box = alpha.point(lambda a: 255 if a > 24 else 0).getbbox()
    white = Image.new("RGBA", logo.size, (255, 255, 255, 0))
    white.putalpha(alpha)
    return white.crop(box) if box else white


def lettered(img, label):
    draw = ImageDraw.Draw(img)
    size = 220
    while size > 40:
        font = ImageFont.truetype(FONT, size)
        box = draw.textbbox((0, 0), label, font=font)
        if box[2] - box[0] <= SIZE * 0.6 and box[3] - box[1] <= SIZE * 0.42:
            break
        size -= 4
    box = draw.textbbox((0, 0), label, font=font)
    draw.text(((SIZE - (box[2] - box[0])) / 2 - box[0], (SIZE - (box[3] - box[1])) / 2 - box[1]), label, font=font, fill=(255, 255, 255))


def with_logo(img, logo):
    # inside the middle 64%: a circle crop keeps a wide logo whole
    room = SIZE * 0.64
    scale = min(room / logo.width, room * 0.72 / logo.height)
    logo = logo.resize((max(1, round(logo.width * scale)), max(1, round(logo.height * scale))), Image.LANCZOS)
    img.paste(logo, ((SIZE - logo.width) // 2, (SIZE - logo.height) // 2), logo)


def main():
    styles = json.load(open(LOOKS, encoding="utf-8"))["style"]
    os.makedirs(OUT, exist_ok=True)
    sources, lettered_ids = [], []
    for style_id, style in styles.items():
        if style_id in SKIP or not style.get("tint"):
            continue
        img = background(style)
        logo = None
        if style_id in LOGOS:
            url, licence, page = commons(LOGOS[style_id])
            if url and any(f in licence.lower() for f in FREE):
                logo = silhouette(Image.open(io.BytesIO(fetch(url))))
                sources.append(f"| {style_id} | [{LOGOS[style_id]}]({page}) | {licence} |")
            else:
                print(f"{style_id}: {LOGOS[style_id]} is {licence or 'without a licence'}, left out")
        if logo:
            with_logo(img, logo)
        else:
            spine = style.get("spineBand") or style.get("band") or {}
            lettered(img, SHORT.get(style_id) or spine.get("label") or style_id.upper())
            lettered_ids.append(style_id)
        img.save(os.path.join(OUT, f"{style_id}.png"), optimize=True)
    with open(os.path.join(OUT, "SOURCES.md"), "w", encoding="utf-8", newline="\n") as f:
        f.write("# Discord badges\n\nDrawn by `scripts/discord-badges.py`. The logos are Wikimedia Commons files, each Public domain or CC0 when drawn; the names and logos belong to their owners.\n\n")
        f.write("| Badge | Logo | Licence |\n|---|---|---|\n" + "\n".join(sources) + "\n\n")
        f.write("Lettered with their spine's name, no logo: " + ", ".join(lettered_ids) + ".\n")
    print(f"{len(sources)} with a logo, {len(lettered_ids)} lettered: {' '.join(lettered_ids)}")


if __name__ == "__main__":
    main()
