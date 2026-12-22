"""Writes the small packs the resource pack screen scenarios use (our own content, no Mojang art).

    python3 -I tools/make-pack-screen-fixtures.py
"""
import json
import struct
import zipfile
import zlib
from pathlib import Path
out = Path(__file__).resolve().parent.parent / "crates/mako-difftest/scenarios/1.21.11-pack-screen"; (out / "packs").mkdir(parents=True, exist_ok=True); (out / "drop").mkdir(exist_ok=True)

def png(w, h, pixel):
    raw = b"".join(b"\0" + b"".join(bytes(pixel(x, y)) for x in range(w)) for y in range(h))
    def chunk(k, d):
        return struct.pack(">I", len(d)) + k + d + struct.pack(">I", zlib.crc32(k + d))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")

def pack(path, meta, files={}):
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        for name, data in [("pack.mcmeta", json.dumps({"pack": meta}).encode())] + sorted(files.items()):
            z.writestr(zipfile.ZipInfo(name, (2020, 1, 1, 0, 0, 0)), data)

now = {"min_format": 75, "max_format": 75}
pack(out / "packs/old_pack.zip", {"pack_format": 34, "description": "Made long ago"})
pack(out / "packs/new_pack.zip", {"min_format": 99, "max_format": 99, "description": "From the future"})
for i in range(1, 7):
    pack(out / f"packs/filler_{i}.zip", dict(now, description=f"Filler number {i}"))
glyph = lambda x, y: (255, 255, 255, 255) if x % 8 < 6 and y < 7 and ((x // 8 == 0 and (x % 8 + y) % 2 == 0) or (x // 8 == 1 and y % 2 == 0)) else (0, 0, 0, 0)
pack(out / "packs/zz_words.zip", dict(now, description="Language and font"), {
    "assets/minecraft/lang/en_us.json": json.dumps({"menu.returnToGame": "Pack words BOB", "menu.options": "Pack options..."}).encode(),
    "assets/minecraft/font/default.json": json.dumps({"providers": [{"type": "bitmap", "file": "mako:font/ab.png", "ascent": 7, "height": 8, "chars": ["BO"]}]}).encode(),
    "assets/mako/textures/font/ab.png": png(16, 8, glyph),
})
pack(out / "drop/dropped_pack.zip", dict(now, description="Dropped on the window"))
(out / "drop/not_a_pack.txt").write_text("not a pack\n")
