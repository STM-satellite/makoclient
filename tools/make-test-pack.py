#!/usr/bin/env python3
"""Writes the 1.21.11 test resource pack used by the resource pack rows of docs/19.

Everything in it is drawn here from simple colours (no Mojang art). It overrides a few block
and item textures, one block model, one language string and the font's first glyph sheet is left
alone. Output: crates/mako-difftest/fixtures/mako-test-pack/ (folder pack) and
crates/mako-difftest/fixtures/mako-test-pack.zip (the same files, fixed timestamps, so the
SHA-1 never changes).

    python3 -I tools/make-test-pack.py
"""
import json
import struct
import zlib
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "crates/mako-difftest/fixtures"
NAME = "mako-test-pack"


def png(width, height, pixel):
    raw = bytearray()
    for y in range(height):
        raw.append(0)
        for x in range(width):
            raw.extend(pixel(x, y))

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(bytes(raw), 9))
        + chunk(b"IEND", b"")
    )


def checker(a, b, size=4):
    return lambda x, y: (a if ((x // size) + (y // size)) % 2 == 0 else b) + (255,)


def stripes(a, b):
    return lambda x, y: (a if (x + y) % 8 < 4 else b) + (255,)


def ring(inner, outer):
    def pixel(x, y):
        edge = x in (0, 15) or y in (0, 15)
        return (outer if edge else inner) + (255,)

    return pixel


def item(x, y):
    dx, dy = x - 7.5, y - 7.5
    if dx * dx + dy * dy <= 36:
        return (255, 215, 0, 255) if (x + y) % 2 == 0 else (200, 40, 40, 255)
    return (0, 0, 0, 0)


FILES = {
    "pack.mcmeta": b'{"pack":{"min_format":75,"max_format":75,"description":"Mako test pack"}}\n',
    "pack.png": png(64, 64, checker((255, 0, 255), (0, 255, 255), 8)),
    "assets/minecraft/textures/block/stone.png": png(16, 16, checker((255, 0, 255), (60, 0, 60))),
    "assets/minecraft/textures/block/dirt.png": png(16, 16, stripes((0, 200, 80), (0, 90, 40))),
    "assets/minecraft/textures/block/oak_planks.png": png(16, 16, ring((255, 140, 0), (120, 50, 0))),
    "assets/minecraft/textures/item/apple.png": png(16, 16, item),
    "assets/minecraft/models/block/oak_planks.json": (
        b'{"parent":"minecraft:block/cube_column",'
        b'"textures":{"end":"minecraft:block/stone","side":"minecraft:block/dirt"}}\n'
    ),
    "assets/minecraft/lang/en_us.json": (
        b'{"item.minecraft.apple":"Mako Test Apple","menu.singleplayer":"Mako Pack Singleplayer"}\n'
    ),
}


def glyph(x, y):
    """One 8x8 cell per character: a box whose width and dots follow the character code."""
    code, u, v = (y // 8) * 16 + x // 8, x % 8, y % 8
    width = 3 + code % 4
    if u >= width or v == 7:
        return (0, 0, 0, 0)
    edge = v == 0 or u == 0 or u == width - 1
    dot = v >= 2 and v <= 5 and (code >> (v - 2)) & 1 and u == 1 + (v % 2)
    return (255, 255, 255, 255) if edge or dot else (0, 0, 0, 0)


def cube_column(x0, z0, x1, z1):
    faces = {side: {"texture": "#a"} for side in ("up", "down", "north", "south", "east", "west")}
    model = {
        "parent": "minecraft:block/block",
        "textures": {"a": "minecraft:block/dirt", "particle": "minecraft:block/dirt"},
        "elements": [{"from": [x0, 0, z0], "to": [x1, 16, z1], "faces": faces}],
    }
    return json.dumps(model).encode()


# The second pack: what a screenshot can show of a pack's language, font and item models.
LOOK = {
    "pack.mcmeta": b'{"pack":{"min_format":75,"max_format":75,"description":"Mako look pack"}}\n',
    "pack.png": png(64, 64, checker((255, 255, 0), (0, 0, 255), 16)),
    "assets/minecraft/textures/font/ascii.png": png(128, 128, glyph),
    "assets/minecraft/textures/block/dirt.png": FILES["assets/minecraft/textures/block/dirt.png"],
    "assets/minecraft/textures/block/oak_planks.png": FILES["assets/minecraft/textures/block/oak_planks.png"],
    "assets/minecraft/models/item/apple.json": (
        b'{"parent":"minecraft:block/cube_all","textures":{"all":"minecraft:block/oak_planks"}}\n'
    ),
    "assets/minecraft/models/item/stick.json": cube_column(5, 5, 11, 11),
    "assets/minecraft/lang/en_us.json": (
        b'{"menu.returnToGame":"Mako Pack Back","item.minecraft.apple":"Mako Look Apple"}\n'
    ),
}
# Packs with nothing in them, so the pack screen has more entries than fit.
FILLERS = 5


def write_zip(path, files):
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as zf:
        for name in sorted(files):
            info = zipfile.ZipInfo(name, (2026, 12, 18, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = 0o644 << 16
            zf.writestr(info, files[name])


def main():
    write_zip(OUT / "mako-look-pack.zip", LOOK)
    for index in range(1, FILLERS + 1):
        meta = '{"pack":{"min_format":75,"max_format":75,"description":"Filler %d"}}\n' % index
        write_zip(OUT / f"mako-filler-{index}.zip", {"pack.mcmeta": meta.encode()})
    folder = OUT / NAME
    for name, data in FILES.items():
        path = folder / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    write_zip(OUT / f"{NAME}.zip", FILES)


if __name__ == "__main__":
    main()
