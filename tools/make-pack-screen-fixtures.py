"""Writes the small packs the resource pack screen scenarios use (our own content, no Mojang art).

    python3 -I tools/make-pack-screen-fixtures.py
"""
import json
import struct
import subprocess
import zipfile
import zlib
from pathlib import Path
root = Path(__file__).resolve().parent.parent / "crates/mako-difftest"
out = root / "scenarios/1.21.11-pack-screen"; (out / "packs").mkdir(parents=True, exist_ok=True); (out / "drop").mkdir(exist_ok=True)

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

# A pack for the sound recording (1.21.11-pack-sound): every kind of sounds.json entry, on quiet tones of our own.
def ogg(hz):
    return subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", f"sine=frequency={hz}:duration=0.2:sample_rate=44100", "-map_metadata", "-1", "-fflags", "+bitexact", "-flags:a", "+bitexact", "-c:a", "libvorbis", "-q:a", "0", "-f", "ogg", "-"], check=True, capture_output=True).stdout

a, b = "mako:a", "mako:b"
events = {
    "block.stone.break": {"replace": True, "sounds": [a]},
    "block.wool.break": {"sounds": [b]},
    "block.glass.break": {"replace": True, "sounds": [{"name": a, "weight": 3, "volume": 0.5, "pitch": 1.5}, b]},
    "block.sand.break": {"replace": True, "sounds": [{"name": "block.wood.break", "type": "event", "volume": 0.5}]},
    "block.gravel.break": {"replace": True, "sounds": []},
    "block.snow.break": {"replace": True, "sounds": [a, "mako:missing"]},
    "block.grass.break": {"replace": True, "sounds": [{"name": "mako:chime", "type": "event"}]},
    "mako.minecraft_event": {"sounds": [a]},
}
pack(root / "fixtures/mako-sound-pack.zip", dict(now, description="Sounds"), {
    "assets/minecraft/sounds.json": json.dumps(events).encode(),
    "assets/mako/sounds.json": json.dumps({"chime": {"sounds": [a, {"name": b, "attenuation_distance": 48}]}}).encode(),
    "assets/mako/sounds/a.ogg": ogg(440),
    "assets/mako/sounds/b.ogg": ogg(660),
})

played = [e if ":" in e else f"minecraft:{e}" for e in [*events, "mako:chime"]]
scenes = root / "scenarios/1.21.11-pack-sound"; scenes.mkdir(exist_ok=True)
base = {"wire": True, "received_wire": True, "start": {"x": 0.5, "y": 4.0, "z": 0.5, "yaw": 0.0, "pitch": 0.0},
        "blocks": [{"from": [-4, 3, -4], "to": [4, 3, 4], "state": "minecraft:stone"}], "cleanup": ["kill @e[type=!player]"]}
def scene(name, **rest):
    (scenes / f"{name}.json").write_text(json.dumps(dict(base, name=name.split("_", 1)[1], **rest), indent=1) + "\n")
scene("00_warmup", steps=[{"ticks": 30, "keys": ""}])
for i, event in enumerate(played):
    scene(f"{i + 1:02}_{event.split(':')[1].replace('.', '_')}",
          events=[{"tick": 5 + 2 * n, "commands": [f"playsound {event} master @p 3 5 3 1 1"]} for n in range(24)],
          steps=[{"ticks": 60, "keys": ""}])
