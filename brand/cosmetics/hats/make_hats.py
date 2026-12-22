#!/usr/bin/env python3
"""Builds the six hat cosmetics: geometry.json, texture.png, item.json and preview.png per hat.

Run: py -I brand/cosmetics/hats/make_hats.py   (needs Pillow)

Geometry is Bedrock format 1.12.0 in the Bedrock player's space: y up, feet at 0, head cube at y 24..32, front at -z.
Every cube uses box UV into one 64 x 64 texture. Cubes of the same size may share a texture region (`like`).
Textures are shaded by hand-made colour ramps: light from the top left, a darker underside, dark lines where parts
meet, and single bright pixels on metal and gems.
"""

import json
import math
import os
import random

from PIL import Image, ImageDraw

HERE = os.path.dirname(os.path.abspath(__file__))
FACES = ("north", "south", "west", "east", "up", "down")
SIDES = ("north", "south", "west", "east")
SIZE = 64


def rgb(text):
    text = text.lstrip("#")
    return (int(text[0:2], 16), int(text[2:4], 16), int(text[4:6], 16), 255)


def ramp(*texts):
    return [rgb(t) for t in texts]


def mul(color, factor):
    return tuple(min(255, max(0, round(c * factor))) for c in color[:3]) + (255,)


def mix(a, b, t):
    return tuple(round(a[i] + (b[i] - a[i]) * t) for i in range(3)) + (255,)


def num(value):
    return int(value) if float(value).is_integer() else round(float(value), 4)


GOLD = ramp("#3d2200", "#7a4a00", "#bf8206", "#f2b91c", "#ffdf66", "#fff4b8")
BLUE = ramp("#0a2048", "#133a74", "#1f5fae", "#3a8fe6", "#86c6ff")
WHITE = ramp("#6f84a6", "#a9bad3", "#dbe6f4", "#f6faff", "#ffffff")
RUBY = ramp("#3d040e", "#7e0f22", "#c82640", "#ff6478", "#ffd2d8")
SAPPHIRE = ramp("#071440", "#12318c", "#2c62dc", "#6ea4ff", "#d4e6ff")
FELT = ramp("#07070d", "#12121b", "#1e1e2b", "#323246", "#54546f")
BROWN_FELT = ramp("#0f0b09", "#1d1612", "#2e231c", "#46372c", "#6a5646")
RED = ramp("#3a0a14", "#6e1422", "#a82434", "#d44858", "#f58a94")
CREAM = ramp("#6b5c42", "#a79773", "#d6c9a4", "#f0e6c8", "#fffbea")
SATIN = ramp("#0b1d4a", "#153f8f", "#2a68d0", "#5a9cf2", "#cfe6ff")

BAYER = ((0.125, 0.625), (0.875, 0.375))
LIGHT = {"up": 0.86, "north": 0.62, "west": 0.54, "east": 0.36, "south": 0.28, "down": 0.08}


class Atlas:
    def __init__(self):
        self.img = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
        self.x = self.y = self.row = 0

    def box(self, w, h, d):
        bw, bh = 2 * (d + w), d + h
        if self.x + bw > SIZE:
            self.x, self.y, self.row = 0, self.y + self.row, 0
        if self.x + bw > SIZE or self.y + bh > SIZE:
            raise ValueError("the texture is full")
        pos = (self.x, self.y)
        self.x += bw
        self.row = max(self.row, bh)
        return pos


class Cube:
    def __init__(self, atlas, origin, size, inflate=0.0, like=None):
        self.origin, self.size, self.inflate = origin, size, inflate
        self.atlas, self.like = atlas, like
        assert all(float(v).is_integer() for v in size), size
        w, h, d = (int(v) for v in size)
        if like is not None:
            assert tuple(like.size) == tuple(size), (like.size, size)
            self.uv = like.uv
        else:
            self.uv = atlas.box(w, h, d)

    def region(self, face):
        u, v = self.uv
        w, h, d = (int(s) for s in self.size)
        return {
            "west": (u, v + d, d, h),
            "north": (u + d, v + d, w, h),
            "east": (u + d + w, v + d, d, h),
            "south": (u + 2 * d + w, v + d, w, h),
            "up": (u + d, v, w, d),
            "down": (u + d + w, v, w, d),
        }[face]

    def put(self, face, i, j, color):
        x0, y0, w, h = self.region(face)
        if 0 <= i < w and 0 <= j < h:
            self.atlas.img.putpixel((x0 + i, y0 + j), color)

    def rect(self, face, i, j, w, h, color):
        for b in range(h):
            for a in range(w):
                self.put(face, i + a, j + b, color)

    def json(self):
        out = {"origin": [num(v) for v in self.origin], "size": [num(v) for v in self.size]}
        if self.inflate:
            out["inflate"] = num(self.inflate)
        out["uv"] = list(self.uv)
        return out


def pick(colors, level, x, y):
    n = len(colors)
    v = min(max(level, 0.0), 1.0) * (n - 1)
    return colors[min(n - 1, round(v))]


def mat(cube, colors, pattern=None, ao=True, rim=True, shift=0.0):
    """Shades every face with a colour ramp: top left lit, bottom and right dark, dark line along the lower edge."""
    if cube.like is not None:
        return
    for face in FACES:
        x0, y0, w, h = cube.region(face)
        for j in range(h):
            for i in range(w):
                fx = i / max(1, w - 1)
                fy = j / max(1, h - 1)
                level = LIGHT[face] + shift
                if face in ("up", "down"):
                    level += 0.16 * (1 - fx) * (1 - fy)
                    if face == "up" and (i == 0 or j == 0):
                        level += 0.08
                    if i == w - 1 or j == h - 1:
                        level -= 0.1
                else:
                    level += 0.16 * (1 - fy) + 0.08 * (1 - fx)
                    if rim and j == 0:
                        level += 0.14
                    if ao and h > 1 and j == h - 1:
                        level -= 0.26
                    if w > 1 and i == w - 1:
                        level -= 0.08
                if pattern is not None:
                    result = pattern(face, i, j, w, h, level)
                    if isinstance(result, tuple):
                        cube.atlas.img.putpixel((x0 + i, y0 + j), result)
                        continue
                    level = result
                cube.atlas.img.putpixel((x0 + i, y0 + j), pick(colors, level, i, j))


def rib(delta=0.2):
    def fn(face, i, j, w, h, level):
        if face in ("up", "down"):
            return level
        return level + (delta if i % 2 == 0 else -delta * 0.7)

    return fn


def knit(delta=0.12):
    def fn(face, i, j, w, h, level):
        if face in ("up", "down"):
            return level + (delta * 0.5 if (i + j) % 2 == 0 else -delta * 0.5)
        v = (i + j) % 2
        return level + (delta if v == 0 else -delta) - (0.05 if j % 2 else 0)

    return fn


def cable(delta=0.16):
    def fn(face, i, j, w, h, level):
        if face in ("up", "down"):
            return level + (delta * 0.5 if (i + j) % 2 == 0 else -delta * 0.5)
        x, y = i % 4, j % 4
        if x == 3:
            return level - 0.3
        strand = (x - y) % 4 in (0, 1)
        return level + (delta if strand else -delta * 0.6)

    return fn


def fluff(seed, spread=0.28):
    rng = random.Random(seed)

    def fn(face, i, j, w, h, level):
        return level + rng.uniform(-spread, spread)

    return fn


def gem(cube, face, x, y, w, h, colors):
    cube.rect(face, x, y, w, h, colors[2])
    cube.rect(face, x, y + h - 1, w, 1, colors[1])
    cube.rect(face, x, y, w, 1, colors[3])
    cube.put(face, x, y, colors[4])
    cube.put(face, x + w - 1, y + h - 1, colors[0])
    for a in range(-1, w + 1):
        cube.put(face, x + a, y - 1, GOLD[4])
        cube.put(face, x + a, y + h, GOLD[1])
    for b in range(h):
        cube.put(face, x - 1, y + b, GOLD[3])
        cube.put(face, x + w, y + b, GOLD[1])


def save_hat(folder, atlas, cubes, item, bone):
    os.makedirs(folder, exist_ok=True)
    atlas.img.save(os.path.join(folder, "texture.png"), optimize=True)
    geometry = {
        "format_version": "1.12.0",
        "minecraft:geometry": [
            {
                "description": {
                    "identifier": "geometry.mako." + item["item"],
                    "texture_width": SIZE,
                    "texture_height": SIZE,
                    "visible_bounds_width": 3,
                    "visible_bounds_height": 3,
                    "visible_bounds_offset": [0, 1.5, 0],
                },
                "bones": [{"name": bone, "pivot": [0, 32, 0], "cubes": [c.json() for c in cubes]}],
            }
        ],
    }
    with open(os.path.join(folder, "geometry.json"), "w", newline="\n") as f:
        json.dump(geometry, f, indent=2)
        f.write("\n")
    item = dict(item)
    item.update({"category": "hat", "attach": "head", "added": "2026-12-04"})
    with open(os.path.join(folder, "item.json"), "w", newline="\n") as f:
        json.dump(item, f, indent=2)
        f.write("\n")


def shark_beanie():
    a = Atlas()
    cuff = Cube(a, (-4, 29, -4), (8, 3, 8), 0.9)
    body = Cube(a, (-4, 32, -4), (8, 3, 8), 0.65)
    mid = Cube(a, (-3, 35, -3), (6, 1, 6), 0.5)
    top = Cube(a, (-2, 36, -2), (4, 1, 4), 0.35)
    fins = [
        Cube(a, (-1, 36.5, -3), (2, 2, 7)),
        Cube(a, (-1, 38.5, -1), (2, 2, 5)),
        Cube(a, (-1, 40.5, 1), (2, 2, 3)),
        Cube(a, (-1, 42.5, 3), (2, 1, 2)),
    ]
    mat(cuff, BLUE, rib(0.22))

    def teeth(face, i, j, w, h, level):
        if face == "north":
            if j == h - 2 or (j == h - 1 and i % 2 == 0):
                return pick(WHITE, level + 0.2, i, j)
            if j == h - 1:
                return pick(BLUE, level - 0.15, i, j)
        return rib(0.22)(face, i, j, w, h, level)

    mat(cuff, BLUE, teeth)
    mat(body, BLUE, knit(0.07), ao=True)
    mat(mid, BLUE, knit(0.06), shift=0.05)
    mat(top, BLUE, knit(0.05), shift=0.1)
    for n, fin in enumerate(fins):
        def skin(face, i, j, w, h, level, n=n):
            if face in ("west", "east"):
                level += 0.14
                if i == 0:
                    level += 0.2
                if j in (3, 4) and i in (2, 3) and n == 0:
                    level -= 0.45
                if j == 4 and i in (4, 5) and n == 0:
                    level -= 0.45
            return level

        mat(fin, BLUE, skin, shift=0.08)
    fins[0].put("west", 0, 0, WHITE[4])
    fins[3].put("up", 0, 0, WHITE[4])
    body.put("north", 1, 0, WHITE[3])
    item = {
        "item": "hat_shark_beanie",
        "label": "Shark Fin Beanie",
        "hint": "The Mako shark fin, on your head",
        "locked": "Buy it in the Store",
        "about": "A blue ribbed beanie with a folded cuff, white teeth along the edge and a curved shark fin on top. Mako is a shark, after all.",
        "order": 100,
        "tags": ["mako", "blue"],
        "source": "coins",
        "price_coins": 700,
    }
    return a, [cuff, body, mid, top, *fins], item


def gold_crown():
    a = Atlas()
    front = Cube(a, (-5, 29, -5), (10, 4, 1))
    back = Cube(a, (-5, 29, 4), (10, 4, 1))
    left = Cube(a, (4, 29, -4), (1, 4, 8))
    right = Cube(a, (-5, 29, -4), (1, 4, 8))
    tall_fb = [Cube(a, (-1, 33, -5), (2, 3, 1)), Cube(a, (-1, 33, 4), (2, 3, 1), like=None)]
    tall_lr = [Cube(a, (4, 33, -1), (1, 3, 2)), Cube(a, (-5, 33, -1), (1, 3, 2), like=None)]
    corner0 = Cube(a, (-5, 33, -5), (1, 2, 1))
    corners = [
        corner0,
        Cube(a, (4, 33, -5), (1, 2, 1), like=corner0),
        Cube(a, (-5, 33, 4), (1, 2, 1), like=corner0),
        Cube(a, (4, 33, 4), (1, 2, 1), like=corner0),
    ]
    ruby = Cube(a, (-0.5, 36, -5), (1, 1, 1))
    sapphire = Cube(a, (-0.5, 36, 4), (1, 1, 1))
    pearls = [Cube(a, (x, 35, z), (1, 1, 1)) for x, z in ((-5, -5), (4, -5), (-5, 4), (4, 4))]

    def engraved(face, i, j, w, h, level):
        if face in SIDES and j == 1 and i % 3 == 1:
            return level - 0.3
        return level

    for wall in (front, back, left, right):
        mat(wall, GOLD, engraved)
    for cube in (*tall_fb, *tall_lr, *corners):
        mat(cube, GOLD, rim=True, ao=False)
    mat(ruby, RUBY, ao=False, shift=-0.1)
    mat(sapphire, SAPPHIRE, ao=False, shift=-0.1)
    for pearl in pearls:
        mat(pearl, WHITE, ao=False, shift=-0.1)
    gem(front, "north", 3, 1, 4, 2, RUBY)
    gem(back, "south", 3, 1, 4, 2, RUBY)
    gem(left, "east", 2, 1, 4, 2, SAPPHIRE)
    gem(right, "west", 2, 1, 4, 2, SAPPHIRE)
    for wall in (front, back):
        for face in ("north", "south"):
            wall.put(face, 0, 1, GOLD[5])
            wall.put(face, 9, 1, GOLD[5])
    ruby.put("north", 0, 0, RUBY[4])
    sapphire.put("south", 0, 0, SAPPHIRE[4])
    corner0.put("north", 0, 0, GOLD[5])
    item = {
        "item": "hat_gold_crown",
        "label": "Gold Crown",
        "hint": "Small, shiny and very royal",
        "locked": "Buy it in the Store",
        "about": "A gold crown with a band, eight points, a ruby and sapphires set into it and pearl tips.",
        "order": 110,
        "tags": ["gold", "royal"],
        "source": "coins",
        "price_coins": 900,
    }
    return a, [front, back, left, right, *tall_fb, *tall_lr, *corners, ruby, sapphire, *pearls], item


def top_hat():
    a = Atlas()
    # The crown is a shell around the head (half width 5, the skin's hat layer is 4.5); the brim sits above the eyes.
    brim = Cube(a, (-7, 29, -7), (14, 1, 14))
    buckle = Cube(a, (-1.5, 30.1, -5.8), (3, 2, 1))
    crown = Cube(a, (-5, 29.5, -5), (10, 7, 10))
    lip_lr = Cube(a, (6, 30, -6), (1, 1, 6))
    lips_lr = [Cube(a, (x, 30, z), (1, 1, 6), like=lip_lr) for x, z in ((6, 0), (-7, -6), (-7, 0))]
    flare = Cube(a, (-5, 36.5, -5), (10, 2, 10), 0.35)
    lip_fb = Cube(a, (-7, 30, -7), (7, 1, 1))
    lips_fb = [Cube(a, (x, 30, z), (7, 1, 1), like=lip_fb) for x, z in ((0, -7), (-7, 6), (0, 6))]
    band = Cube(a, (-5, 30.1, -5), (10, 2, 10), 0.3)

    def sheen(face, i, j, w, h, level):
        if face in ("up", "down"):
            return level
        if (i + 3 * j) % 9 in (0, 1):
            return level + 0.12
        return level

    mat(brim, FELT, sheen, shift=-0.16)
    for lip in (lip_fb, lip_lr):
        mat(lip, FELT, shift=-0.08)
    mat(crown, FELT, sheen, shift=-0.1)
    mat(flare, FELT, shift=-0.1)

    def satin(face, i, j, w, h, level):
        if face in ("up", "down"):
            return level
        if (2 * i + 3 * j) % 11 in (0, 1):
            return level + 0.42
        return level + 0.05

    mat(band, SATIN, satin, ao=True)
    mat(buckle, GOLD)
    buckle.rect("north", 1, 0, 1, 2, GOLD[0])
    buckle.put("north", 0, 0, GOLD[5])
    buckle.put("north", 2, 1, GOLD[1])
    item = {
        "item": "hat_top_hat",
        "label": "Top Hat",
        "hint": "Very fancy. A blue band, of course",
        "locked": "Buy it in the Store",
        "about": "A tall black top hat with a flared brim, a satin blue band and a gold buckle.",
        "order": 120,
        "tags": ["fancy", "blue"],
        "source": "coins",
        "price_coins": 600,
    }
    cubes = [brim, lip_fb, *lips_fb, lip_lr, *lips_lr, crown, flare, band, buckle]
    return a, cubes, item


def halo():
    a = Atlas()
    y = 35
    front = Cube(a, (-3, y, -6), (6, 2, 1))
    back = Cube(a, (-3, y, 5), (6, 2, 1), like=front)
    left = Cube(a, (5, y, -3), (1, 2, 6))
    right = Cube(a, (-6, y, -3), (1, 2, 6), like=left)
    step = Cube(a, (3, y, -5), (2, 2, 1))
    knee = Cube(a, (5, y, -4), (1, 2, 1))
    ring = [front, back, left, right]
    for sx in (1, -1):
        for sz in (1, -1):
            x0 = 3 if sx > 0 else -5
            z0 = -5 if sz < 0 else 4
            kx = 5 if sx > 0 else -6
            kz = -4 if sz < 0 else 3
            ring.append(Cube(a, (x0, y, z0), (2, 2, 1), like=step))
            ring.append(Cube(a, (kx, y, kz), (1, 2, 1), like=knee))
    spark = Cube(a, (-0.5, y + 3, -7), (1, 1, 1))
    sparks = [spark]
    for x, z in ((6.5, 0), (-7.5, 1), (0, 6.5)):
        sparks.append(Cube(a, (x, y + 2.5, z), (1, 1, 1), like=spark))

    def glow(face, i, j, w, h, level):
        if face in SIDES and j == 0:
            level += 0.08
        return level

    for cube in (front, left, step, knee):
        mat(cube, GOLD, glow, ao=True, rim=True, shift=-0.12)
    front.put("north", 1, 0, GOLD[5])
    front.put("north", 2, 0, GOLD[5])
    left.put("west", 5, 0, GOLD[5])
    step.put("north", 0, 0, GOLD[5])
    mat(spark, GOLD, ao=False, shift=0.15)
    item = {
        "item": "hat_halo",
        "label": "Halo",
        "hint": "A glowing ring above your head",
        "locked": "Buy it in the Store",
        "about": "A ring of golden segments that floats above your head, with four little sparks. It does not fall off when you do.",
        "order": 130,
        "tags": ["gold", "glow", "floating"],
        "source": "coins",
        "price_coins": 800,
    }
    return a, [*ring, *sparks], item


def tricorn():
    a = Atlas()
    # The crown is a shell around the head; the brim stands one pixel off it and turns up, low in front, high behind.
    crown = Cube(a, (-4, 30.1, -4), (8, 5, 8), 0.9)
    slab = Cube(a, (-7, 29.1, -4), (14, 1, 11))
    slab2 = Cube(a, (-5, 29.1, -6), (10, 1, 2))
    slab3 = Cube(a, (-2, 29.1, -7.9), (4, 1, 2))
    side = Cube(a, (6, 30.1, -2), (1, 4, 9))
    side2 = Cube(a, (-7, 30.1, -2), (1, 4, 9), like=side)
    back = Cube(a, (-6, 30.1, 6), (12, 4, 1))
    peak = Cube(a, (6, 34.1, 4), (1, 1, 3))
    peak2 = Cube(a, (-7, 34.1, 4), (1, 1, 3), like=peak)
    cheek = Cube(a, (6, 30.1, -4), (1, 2, 2))
    cheek2 = Cube(a, (-7, 30.1, -4), (1, 2, 2), like=cheek)
    front = Cube(a, (2, 30.1, -6), (3, 1, 1))
    front2 = Cube(a, (-5, 30.1, -6), (3, 1, 1), like=front)
    tip = Cube(a, (-2, 30.1, -7.9), (4, 1, 1))
    band_gold = GOLD[1:5]

    def hatband(face, i, j, w, h, level):
        if face in SIDES and j >= h - 1:
            return pick(band_gold, level + 0.05, i, j)
        return level

    mat(crown, BROWN_FELT, hatband, ao=False)
    white, black = WHITE[3], BROWN_FELT[0]
    skull = {0: {2, 3, 4, 5}, 1: {2, 4, 5}, 2: {3, 4}}
    for j, cols in skull.items():
        for i in cols:
            crown.put("north", i, j, white)
    crown.put("north", 3, 1, black)
    crown.put("north", 5, 1, black)
    crown.put("north", 2, 0, WHITE[2])
    crown.put("north", 1, 3, band_gold[3])
    crown.put("north", 6, 3, band_gold[3])
    for cube in (slab, slab2, slab3):
        mat(cube, BROWN_FELT, shift=-0.05)

    def trim(face, i, j, w, h, level):
        if face in SIDES and j == 0:
            return pick(band_gold, level, i, j)
        return level

    for cube in (side, back, peak, cheek, front, tip):
        mat(cube, BROWN_FELT, trim, shift=-0.05)
    side.put("east", 3, 2, RED[3])
    side.put("east", 4, 2, RED[2])
    side.put("east", 3, 3, band_gold[2])
    side.put("east", 4, 3, band_gold[2])
    item = {
        "item": "hat_tricorn",
        "label": "Pirate Tricorn",
        "hint": "Three corners, one skull",
        "locked": "Buy it in the Store",
        "about": "A dark tricorn with the brim folded up on three sides, a gold hatband and trim, and a skull on the front. Parrot not included.",
        "order": 140,
        "tags": ["pirate"],
        "source": "coins",
        "price_coins": 700,
    }
    cubes = [crown, slab, slab2, slab3, tip, side, side2, back, peak, peak2, cheek, cheek2, front, front2]
    return a, cubes, item


def winter_hat():
    a = Atlas()
    cuff = Cube(a, (-4, 29, -4), (8, 3, 8), 0.9)
    body = Cube(a, (-4, 32, -4), (8, 4, 8), 0.65)
    mid = Cube(a, (-3, 36, -3), (6, 2, 6), 0.4)
    knot = Cube(a, (-2, 38, -2), (4, 1, 4), 0.2)
    pom = Cube(a, (-2, 39, -2), (4, 4, 4), 0.5)
    bump = Cube(a, (2, 40, -1), (2, 2, 2))
    bumps = [
        bump,
        Cube(a, (-4, 40, -1), (2, 2, 2), like=bump),
        Cube(a, (-1, 40, 2), (2, 2, 2), like=bump),
        Cube(a, (-1, 40, -4), (2, 2, 2), like=bump),
        Cube(a, (-1, 43, -1), (2, 2, 2), like=bump),
    ]
    flap = Cube(a, (4.4, 26, -1.5), (1, 5, 3))
    flaps = [flap, Cube(a, (-5.4, 26, -1.5), (1, 5, 3), like=flap)]
    tie = Cube(a, (4.4, 24.2, -0.5), (1, 2, 1))
    ties = [tie, Cube(a, (-5.4, 24.2, -0.5), (1, 2, 1), like=tie)]

    def cuff_fn(face, i, j, w, h, level):
        if face in ("up", "down"):
            return level
        level = rib(0.2)(face, i, j, w, h, level)
        if j == 1 and i % 4 in (1, 2):
            return pick(RED, level + 0.05, i, j)
        return level

    mat(cuff, CREAM, cuff_fn)
    mat(body, RED, cable(0.1), shift=-0.08)
    mat(mid, RED, cable(0.08), shift=-0.04)
    mat(knot, RED, knit(0.06), shift=0.0)
    mat(pom, CREAM, fluff(3), ao=False, rim=False, shift=0.18)
    mat(bump, CREAM, fluff(4), ao=False, rim=False, shift=0.22)
    mat(flap, RED, knit(0.07), shift=-0.05)
    mat(tie, CREAM, rib(0.15), shift=0.05)
    for i in (1, 3, 5):
        body.put("north", i, 3, CREAM[3])
    item = {
        "item": "hat_winter",
        "label": "Cozy Winter Hat",
        "hint": "Warm ears, big pompom",
        "locked": "Buy it in the Store",
        "about": "A red cable-knit hat with a cream folded cuff, ear flaps with ties and a fluffy pompom.",
        "order": 150,
        "tags": ["winter", "cozy"],
        "source": "coins",
        "price_coins": 500,
    }
    return a, [cuff, body, mid, knot, pom, *bumps, *flaps, *ties], item


SHADE = {"up": 1.0, "down": 0.7, "north": 0.96, "south": 0.84, "west": 0.9, "east": 0.88}
NORMALS = {
    "north": (0, 0, -1),
    "south": (0, 0, 1),
    "west": (-1, 0, 0),
    "east": (1, 0, 0),
    "up": (0, 1, 0),
    "down": (0, -1, 0),
}


def face_point(cube, face, a, b):
    x0, y0, z0 = (v - cube.inflate for v in cube.origin)
    x1, y1, z1 = (o + s + cube.inflate for o, s in zip(cube.origin, cube.size))
    w, h, d = x1 - x0, y1 - y0, z1 - z0
    if face == "north":
        return (x0 + a * w, y1 - b * h, z0)
    if face == "south":
        return (x1 - a * w, y1 - b * h, z1)
    if face == "west":
        return (x0, y1 - b * h, z1 - a * d)
    if face == "east":
        return (x1, y1 - b * h, z0 + a * d)
    if face == "up":
        return (x0 + a * w, y1, z1 - b * d)
    return (x0 + a * w, y0, z0 + b * d)


def turn(p, yaw, pitch):
    x, y, z = p
    cy, sy, cp, sp = math.cos(yaw), math.sin(yaw), math.cos(pitch), math.sin(pitch)
    xr = x * cy + z * sy
    zr = -x * sy + z * cy
    return xr, y * cp + zr * sp, zr * cp - y * sp


def quads_of(models, yaw, pitch):
    out = []
    for cubes, img in models:
        for cube in cubes:
            for face in FACES:
                if turn(NORMALS[face], yaw, pitch)[2] >= 0:
                    continue
                x0, y0, w, h = cube.region(face)
                for j in range(h):
                    for i in range(w):
                        color = img.getpixel((x0 + i, y0 + j))
                        if color[3] == 0:
                            continue
                        pts = [
                            turn(face_point(cube, face, a / w, b / h), yaw, pitch)
                            for a, b in ((i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1))
                        ]
                        depth = sum(p[2] for p in pts) / 4
                        out.append((depth, pts, mul(color, SHADE[face])))
    out.sort(key=lambda q: -q[0])
    return out


def mannequin():
    atlas = Atlas()
    head = Cube(atlas, (-4, 24, -4), (8, 8, 8))
    head.uv = (0, 0)
    body = Cube(atlas, (-4, 12, -2), (8, 12, 4))
    body.uv = (16, 16)
    skin, hair, shirt = rgb("#c98f6b"), rgb("#3b2a1a"), rgb("#2a8fb0")

    def head_fn(face, i, j, w, h):
        if face == "up":
            return hair
        if face == "down":
            return mul(skin, 0.7)
        if face == "south":
            return hair if j < 6 else skin
        if face in ("west", "east"):
            return hair if (j < 3 or i >= w // 2) and j < 6 else mul(skin, 0.9)
        if j < 2:
            return hair
        if j == 4 and i in (1, 6):
            return rgb("#ffffff")
        if j == 4 and i in (2, 5):
            return rgb("#3a4fa0")
        if j == 6 and i in (3, 4):
            return rgb("#8a4a3a")
        return skin

    for face in FACES:
        x0, y0, w, h = head.region(face)
        for j in range(h):
            for i in range(w):
                atlas.img.putpixel((x0 + i, y0 + j), head_fn(face, i, j, w, h))
        x0, y0, w, h = body.region(face)
        for j in range(h):
            for i in range(w):
                atlas.img.putpixel((x0 + i, y0 + j), mul(shirt, 1.0 if j < 11 else 0.8))
    return [head, body], atlas.img


def draw_view(models, yaw, pitch, size, fit=None, center_y=30.0, scale=11.0):
    width, height = size
    sup = 2
    quads = quads_of(models, math.radians(yaw), math.radians(pitch))
    if fit:
        xs = [p[0] for _, pts, _ in quads for p in pts]
        ys = [p[1] for _, pts, _ in quads for p in pts]
        scale = min(width * 0.78 / (max(xs) - min(xs)), height * 0.78 / (max(ys) - min(ys)))
        cx, center_y = (max(xs) + min(xs)) / 2, (max(ys) + min(ys)) / 2
    else:
        cx = 0.0
    img = Image.new("RGBA", (width * sup, height * sup))
    draw = ImageDraw.Draw(img)
    for y in range(img.height):
        t = y / img.height
        draw.line([(0, y), (img.width, y)], fill=mix(rgb("#16213a"), rgb("#2d4570"), t))
    for _, pts, color in quads:
        poly = [
            (width * sup / 2 + (x - cx) * scale * sup, height * sup / 2 - (y - center_y) * scale * sup)
            for x, y, _ in pts
        ]
        draw.polygon(poly, fill=color, outline=color)
    return img.resize((width, height), Image.BOX)


def render_preview(path, atlas, cubes):
    dummy = mannequin()
    alone = [(cubes, atlas.img)]
    on_head = [(dummy[0], dummy[1]), (cubes, atlas.img)]
    panels = [
        draw_view(alone, 35, 30, (360, 360), fit=True),
        draw_view(alone, -50, 24, (360, 360), fit=True),
        draw_view(on_head, 35, 20, (360, 360), center_y=31.0, scale=14.0),
        draw_view(on_head, 90, 14, (360, 360), center_y=31.0, scale=14.0),
    ]
    sheet = Image.new("RGBA", (360 * len(panels), 360))
    for n, panel in enumerate(panels):
        sheet.paste(panel, (360 * n, 0))
    sheet.convert("RGB").save(path, optimize=True)


def main():
    for build in (shark_beanie, gold_crown, top_hat, halo, tricorn, winter_hat):
        atlas, cubes, item = build()
        folder = os.path.join(HERE, item["item"])
        save_hat(folder, atlas, cubes, item, "hat")
        render_preview(os.path.join(folder, "preview.png"), atlas, cubes)
        print(item["item"], len(cubes), "cubes")


if __name__ == "__main__":
    main()
