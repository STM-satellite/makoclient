#!/usr/bin/env python3
"""Compare our 1.21.11 frames with the real client's, per HUD region.

The real frames come from the "Oracle traces" workflow (run it with oracle=oracle-1211,
scenarios=crates/mako-difftest/scenarios/1.21.11-shots and screenshots=true). They contain
Mojang textures: this script keeps them in a gitignored folder (default oracle-compare/) and
never in the repo. tools/check-no-oracle-shots.sh fails CI if one gets tracked.

    python3 -I tools/oracle-compare.py --run 49869682212 --client target/debug/mako-client
    python3 -I tools/oracle-compare.py --real some/folder --ours-only-existing

1.8.9 world frames: run the workflow with oracle=oracle-189, scenarios=crates/mako-difftest/scenarios/1.8.9-shots
and screenshots=true, render our side on the Proxmox container with tools/scene-shots-189.sh, copy its folder
back and pass --ours (frames are matched by file name; regions "crosshair box", "world view", "sky band", "hand").

Steps: download the artifact (gh), render our frame for every scenario with
`mako-client --game-version 1.21.11 --host` and the MAKO_SHOT_* variables (a dev build:
`cargo build -p mako-client --features dev`; it needs the 1.21.11 game files and a display, so
use --wrapper "xvfb-run -a" or "gamescope --backend headless --"), then print a table of the
difference per region and write side-by-side PNGs (real | ours | difference) to
oracle-compare/side/.
"""
import argparse
import json
import math
import os
import shlex
import subprocess
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageChops

ROOT = Path(__file__).resolve().parent.parent
SIZE = (854, 480)

# Regions in pixels at 854x480, GUI scale 2 (a 427x240 GUI): x, y, width, height.
REGIONS = {
    "hotbar": (245, 436, 364, 44),
    "furnace book": (45, 76, 355, 330),
    "furnace book grid": (126, 134, 262, 210),
    "smithing stand": (480, 120, 125, 125),
    "loom patterns": (366, 96, 150, 122),
    "loom banner": (528, 86, 48, 88),
    "loom inputs": (262, 100, 100, 110),
    "banner slot icon": (276, 126, 32, 32),
    "banner result icon": (536, 188, 32, 32),
    "creative panel": (210, 30, 430, 400),
    "overlay plate a": (130, 136, 216, 166),
    "overlay plate b": (180, 136, 216, 166),
    "hearts+armour": (245, 372, 200, 50),
    "food+air": (445, 372, 164, 50),
    "mount hearts": (520, 358, 89, 58),
    "jump bar": (244, 421, 364, 12),
    "effects": (654, 0, 200, 130),
    "chat": (0, 250, 640, 170),
    "title": (200, 80, 454, 130),
    "actionbar": (200, 330, 454, 40),
    "bossbar": (200, 0, 454, 60),
    "sidebar": (600, 120, 254, 240),
    "tablist": (150, 0, 554, 200),
    "four boss bars": (240, 0, 374, 150),
    "sidebar full": (560, 70, 294, 340),
    "tab rows": (150, 0, 554, 70),
    "chat full": (0, 60, 640, 350),
    "mobs": (0, 120, 854, 300),
    "whole frame": (0, 0, 854, 480),
    # Player scenarios (scenarios/1.21.11-shots-players): the tab list of seven players with header and
    # footer, the 80 row grid with the chat on top of it, and a bare strip of the same frames as baseline.
    "tab players": (326, 14, 202, 232),
    "tab columns": (112, 14, 630, 395),
    "tab baseline": (0, 0, 854, 12),
    "tab heads": (330, 56, 14, 150),
    # Screen panels at GUI scale 2 (a 427x240 GUI, panels centred with integer halves).
    "inventory panel": (250, 74, 352, 332),
    "chest panel": (250, 72, 352, 336),
    "furnace panel": (250, 74, 352, 332),
    # Enchanting table: the open book, the three offer rows with their galactic names and level numbers,
    # and a book-sized box of the world beside the panel as the baseline.
    "enchant book": (276, 104, 80, 62),
    "enchant offers": (368, 100, 220, 118),
    "enchant baseline": (100, 150, 80, 62),
    "enchant tooltip": (470, 80, 240, 170),
    "enchant tooltip baseline": (20, 80, 240, 170),
    # Cartography table: the map picture with its frame, the error mark over the arrow, and the world beside.
    "cartography preview": (380, 96, 140, 140),
    "cartography arrow": (320, 130, 60, 56),
    "map tooltip": (290, 90, 110, 80),
    "chest baseline": (20, 80, 200, 170),
    "creative panel": (232, 48, 390, 384),
    "trading panel": (150, 74, 552, 332),
    "large chest panel": (250, 18, 352, 444),
    "hopper panel": (250, 106, 352, 266),
    "lectern book": (180, 0, 494, 480),
    "toast": (534, 0, 320, 64),
    # Recipe book beside the crafting screens (scenarios b01 and b02 of 1.21.11-crafting): the book's
    # panel with its tabs, and its 5x4 grid with the page line.
    "book panel": (46, 74, 348, 332),
    "book list": (126, 132, 258, 210),
    # Sign, book and advancements screens (the baselines are text-free boxes of the same size in the same frame)
    "sign board": (332, 128, 190, 212),
    "sign baseline": (600, 128, 190, 212),
    "sign button": (226, 402, 400, 48),
    "quill sheet": (274, 0, 292, 364),
    "quill buttons": (226, 400, 400, 48),
    "quill baseline": (20, 0, 200, 364),
    # Hanging sign editor (scenarios/1.21.11-shots-screens2): the picture with its text, and a same-size box of the world
    "hang board": (340, 140, 174, 170),
    "hang baseline": (620, 140, 174, 170),
    "adv tree": (192, 136, 468, 226),
    "adv window": (172, 98, 508, 284),
    "adv tabs": (172, 40, 330, 62),
    "adv tooltip": (398, 224, 240, 76),
    "adv done": (226, 426, 400, 44),
    "adv title": (330, 14, 200, 36),
    "adv baseline": (20, 98, 140, 284),
    "dialog": (100, 0, 654, 480),
    # Menus (scenarios/1.21.11-shots-menus): the whole window and the button area of the Game Menu.
    "menu frame": (0, 0, 854, 480),
    "pause buttons": (222, 130, 410, 244),
    "links header": (300, 0, 260, 66),
    "links list": (110, 62, 650, 350),
    "links back": (220, 420, 420, 50),
    "links note text": (40, 125, 770, 175),
    "links note buttons": (110, 335, 630, 55),
    "pause title": (360, 70, 140, 36),
    # Text-free boxes of the same size in the same frame, the noise baseline of the title boxes
    # (blurred world and darkening only).
    "pause title baseline": (160, 70, 140, 36),
    "menu title baseline": (20, 0, 254, 40),
    "menu title": (300, 0, 254, 40),
    "menu list": (0, 40, 854, 380),
    "menu footer": (0, 420, 854, 60),
    "chat rows": (0, 230, 700, 190),
    # The open chat's input strip (scenarios/1.21.11-shots-menus2) and the world beside it as the baseline.
    "chat input": (0, 450, 244, 30),
    "chat input wide": (0, 450, 854, 30),
    "chat input baseline": (620, 300, 234, 30),
    "chat sent rows": (0, 330, 700, 80),
    # The "Loading terrain..." line of a dimension change (scenarios 1.21.11-dimension*).
    "loading text": (330, 135, 190, 30),
    # 1.8.9 world frames (854x480, GUI scale 2): the crosshair area, the world without the HUD
    # rows and toast, the sky band and the held hand.
    "crosshair box": (317, 130, 220, 220),
    "world view": (0, 60, 854, 310),
    "sky band": (0, 0, 530, 130),
    "hand": (600, 330, 254, 150),
    # 1.21.11 first-person hands: the right hand's corner, the left hand's corner and the middle
    # (an eaten or drunk item rises there).
    "right hand": (500, 250, 354, 230),
    "left hand": (0, 250, 354, 230),
    "centre hand": (250, 150, 354, 330),
    # Third person (scenarios/1.21.11-shots-view, f5-*): the player model stands in the middle.
    "player model": (277, 40, 300, 400),
    # Sign scenes (`g*`): three wall signs side by side; the middle one is under the crosshair, so its outline
    # and crosshair differ.
    "signs": (80, 190, 694, 122),
    "sign left": (84, 194, 225, 112),
    "sign middle": (311, 194, 233, 112),
    "sign right": (545, 194, 225, 112),
}

# Boxes around single entities, per frame: x, y, width, height (the mob scenario puts five in a row).
ENTITY_BOXES = {
    "mobs-a": {"pig": (60, 200, 150, 90), "spider": (190, 200, 150, 90), "creeper": (380, 170, 100, 110),
               "wither skeleton": (550, 120, 110, 160), "husk": (660, 140, 190, 140)},
    "mobs-b": {"iron golem": (0, 100, 170, 180), "enderman": (200, 90, 110, 190), "chicken": (390, 210, 80, 70),
               "sheep": (540, 180, 130, 100), "cow": (650, 170, 150, 120)},
    # Swimming mannequins (scenarios/1.21.11-shots-poses): crawling on land, level in water, pitched 40 and 75 degrees.
    "players_swim-full": {"crawl (land)": (0, 190, 300, 140), "swim level": (270, 290, 180, 110),
                          "swim 40 deg": (430, 270, 190, 130), "swim 75 deg": (640, 260, 200, 140)},
    "mobs-c": {"slime": (0, 190, 170, 100), "baby husk": (210, 190, 90, 90), "witch": (320, 110, 100, 170),
               "villager": (490, 140, 110, 140), "armour stand": (600, 150, 100, 140)},
}

# Display entities (scenarios/1.21.11-shots-displays): boxes around each display; the sky baseline is a bare sky box.
ENTITY_BOXES.update({
    "text_basic-a": {"Hello world": (575, 262, 115, 22), "Red text, green bg": (380, 262, 95, 22),
                     "Shadow": (180, 262, 85, 22), "Opaque bg, opacity 120": (170, 160, 105, 24),
                     "left aligned 2 lines": (560, 144, 145, 40), "right aligned 2 lines": (355, 144, 145, 40),
                     "sky baseline": (10, 20, 300, 100)},
    "text_scale-a": {"scale 2": (495, 245, 150, 32), "tilted 45deg": (285, 222, 50, 40),
                     "wrapped at 90": (365, 76, 125, 60), "sky baseline": (10, 20, 300, 100)},
    "text_billboard-a": {"fixed (yaw 40)": (440, 255, 40, 18), "vertical": (275, 262, 80, 20),
                         "horizontal": (0, 274, 100, 34), "sky baseline": (10, 20, 300, 100)},
    "block_basic-a": {"oak log, rotated": (125, 278, 115, 110), "gold, scale .5": (310, 314, 52, 50),
                      "diamond": (385, 276, 85, 90), "planks": (485, 276, 98, 90), "stone": (580, 276, 100, 70),
                      "sky baseline": (10, 20, 300, 100)},
    "item_basic-a": {"all items": (180, 90, 600, 250), "sky baseline": (10, 20, 150, 60)},
})

# Name tag lines of the nametags scenario (14): the tag boxes in the middle row, a, b and c share them.
TAG_BOXES = {"Bluey": (0, 114, 130, 24), "Reddy": (245, 114, 80, 24), "Zed": (545, 114, 60, 24),
             "Stand": (750, 114, 70, 24), "sky baseline": (330, 114, 100, 24), "Far Pig": (515, 180, 50, 20), "Farmer Cow": (260, 162, 100, 20)}
for _m in ("a", "b", "c"):
    ENTITY_BOXES[f"nametags-{_m}"] = TAG_BOXES

# Name tags of other players (scenario 17): Delta, Gamma (sneaking), Beta, Alpha from left to right, each with
# its below-name score line; the baseline is a tag-sized box of bare sky.
PLAYER_TAG_BOXES = {"Delta": (243, 108, 74, 36), "Gamma": (393, 138, 68, 40), "Beta": (526, 108, 90, 36),
                    "Alpha": (684, 108, 62, 36), "sky baseline": (330, 60, 74, 36)}
for _m in ("a", "b", "c"):
    ENTITY_BOXES[f"player_nametags-{_m}"] = PLAYER_TAG_BOXES

# Dinnerbone and Grumm (scenarios 21 and 25): players, a husk, a pig and an armour stand, and a sky baseline.
UPSIDE_BOXES = {"Charlie": (110, 112, 160, 215), "Bravo": (296, 112, 90, 215), "Grumm": (456, 112, 120, 215),
                "Dinnerbone": (620, 112, 150, 215), "husk": (255, 138, 70, 120), "pig": (402, 184, 50, 75),
                "sky baseline": (330, 30, 160, 80)}
for _m in ("a", "b"):
    ENTITY_BOXES[f"dinnerbone-{_m}"] = UPSIDE_BOXES
for _m in ("c", "d"):
    ENTITY_BOXES[f"dinnerbone-{_m}"] = {"tab heads": (344, 38, 20, 94), "tab list": (344, 14, 164, 118),
                                        "sky baseline": (0, 30, 160, 80)}
ENTITY_BOXES["dinnerbone_nocape-a"] = {"Bravo": (100, 112, 150, 215), "Grumm": (380, 112, 100, 215),
                                       "Dinnerbone": (530, 112, 150, 215), "sky baseline": (330, 30, 160, 80)}
ENTITY_BOXES["dinnerbone_nocape-b"] = {"tab list": (344, 14, 164, 118), "sky baseline": (0, 30, 160, 80)}
# Name tags in the light (scenario 22): the tag text and the body below it, from the dark end to the glowstone.
LIGHT_BOXES = {"Light04": (100, 126, 80, 170), "Light03": (315, 126, 80, 170), "Light02": (458, 126, 80, 170),
               "Light01": (670, 126, 80, 170), "Light04 tag": (100, 126, 80, 22), "Light03 tag": (315, 126, 80, 22),
               "Light02 tag": (458, 126, 80, 22), "Light01 tag": (670, 126, 80, 22)}
ENTITY_BOXES["tag_light-a"] = LIGHT_BOXES
# Name tags at night (scenario 23): Gamma, Beta, Alpha from left to right.
NIGHT_BOXES = {"Gamma": (160, 126, 110, 170), "Beta": (380, 126, 110, 170), "Alpha": (590, 126, 110, 170),
               "Gamma tag": (160, 126, 110, 22), "Beta tag": (380, 126, 110, 22), "Alpha tag": (590, 126, 110, 22),
               "sky baseline": (330, 20, 160, 80), "ground": (0, 330, 854, 60)}
for _m in ("a", "b", "c"):
    ENTITY_BOXES[f"tag_night-{_m}"] = NIGHT_BOXES
# The 18 default skins on bodies (scenario 24): the two rows of nine.
ENTITY_BOXES["default_skin_bodies-a"] = {"front row": (0, 190, 854, 150), "back row": (0, 140, 854, 90),
                                         "sky baseline": (330, 20, 160, 80)}
# The tab list with scores and hearts (scenario 20): the one column list (a, b) and the two column list (c to e).
for _m in ("a", "b"):
    ENTITY_BOXES[f"tab_scores-{_m}"] = {"scores list": (216, 16, 424, 312), "sky baseline": (0, 20, 200, 80)}
for _m in ("c", "d", "e"):
    ENTITY_BOXES[f"tab_scores-{_m}"] = {"hearts list": (92, 16, 670, 312), "left hearts": (216, 40, 180, 288),
                                        "right hearts": (550, 40, 190, 270), "sky baseline": (0, 20, 90, 80)}

# The tab list with long names, a wide header, a wide chat behind it and missing skins (scenario 26).
ENTITY_BOXES["tab_wide-a"] = {"chat": (0, 300, 330, 100), "sky baseline": (330, 20, 160, 80)}
ENTITY_BOXES["tab_wide-b"] = {"whole list": (32, 16, 790, 450), "header": (32, 16, 790, 52), "first column": (32, 72, 200, 360),
                              "last column": (630, 72, 160, 360), "left of list": (0, 200, 32, 120), "special rows": (32, 72, 200, 60),
                              "sky baseline": (0, 0, 854, 14)}
ENTITY_BOXES["tab_wide-c"] = {"chat": (0, 300, 330, 100), "sky baseline": (330, 20, 160, 80)}

# Name tags of players riding (scenario 28): the tags only, the vehicles and seats are the entity rows' business.
ENTITY_BOXES["tag_riding-a"] = {"Walker tag": (140, 140, 60, 18), "RidePig tag": (240, 126, 70, 18),
                                "RideHorse tag": (380, 96, 90, 18), "RideCart tag": (490, 162, 70, 18),
                                "RideBoat tag": (590, 162, 80, 18), "sky baseline": (330, 20, 160, 60)}
ENTITY_BOXES["tag_riding-b"] = ENTITY_BOXES["tag_riding-a"]

# Flipped players turned to five headings (scenarios 27 to 30): the five players side by side, and the single one in the middle.
YAW_BOXES = {"Delta": (160, 150, 80, 140), "Charlie": (270, 150, 80, 140), "Bravo": (385, 150, 80, 140),
             "Grumm": (495, 150, 90, 140), "Dinnerbone": (610, 150, 90, 140), "sky baseline": (330, 20, 160, 80)}
for _m in "abcde":
    ENTITY_BOXES[f"flip_yaws-{_m}"] = YAW_BOXES
for _scene in ("flip_center", "upright_center"):
    for _m in "abcdefgh":
        ENTITY_BOXES[f"{_scene}-{_m}"] = {"player": (364, 100, 128, 200), "sky baseline": (330, 20, 160, 60)}

# Boats, chest boats, rafts and minecarts (`1.21.11-shots-vehicles`): six vehicles in a row, the
# first (x -4.7) on the right of the frame, 2.6 blocks (127 px) apart.
_VEHICLE_GROUPS = {
    "a": ["oak boat", "spruce boat", "birch boat", "jungle boat", "acacia boat", "dark oak boat"],
    "b": ["mangrove boat", "cherry boat", "pale oak boat", "bamboo raft", "oak chest boat", "bamboo chest raft"],
    "c": ["spruce chest boat", "birch chest boat", "jungle chest boat", "acacia chest boat", "dark oak chest boat", "mangrove chest boat"],
    "d": ["cherry chest boat", "pale oak chest boat", "oak boat villager", "oak boat 2 riders", "raft villager", "chest boat villager"],
    "e": ["minecart", "chest minecart", "furnace minecart", "hopper minecart", "tnt minecart", "spawner minecart"],
    "f": ["command block minecart", "minecart villager", "minecart zombie", "chest minecart villager", "pumpkin minecart", "diamond minecart"],
}
for _g, _names in _VEHICLE_GROUPS.items():
    for _v in ("side", "front"):
        _boxes = {name: (682 - 127 * i - 62, 175, 124, 125) for i, name in enumerate(_names)}
        _boxes["ground baseline"] = (0, 380, 300, 80)
        ENTITY_BOXES[f"veh_{_g}_{_v}-a"] = _boxes

# The objects scenario (15): dropped items, arrows, the frame row and the big painting.
OBJECT_BOXES = {"oak logs x64": (150, 255, 85, 65), "diamond sword": (395, 255, 70, 65), "stone x5": (555, 255, 70, 65),
                "diamond": (725, 255, 70, 65), "arrow left": (345, 200, 50, 40), "arrow right": (580, 200, 65, 40),
                "frames": (310, 165, 290, 40), "painting": (110, 30, 160, 140), "orbs": (300, 225, 300, 25)}
for _m in ("a", "b"):
    ENTITY_BOXES[f"objects-{_m}"] = OBJECT_BOXES

# The block entity scenario (16): chests, ender chest, shulker box and bed in the front row.
ENTITY_BOXES["blockentities-a"] = {
    "double chest": (0, 170, 235, 100), "ender chest": (285, 170, 100, 100), "trapped chest": (385, 170, 90, 100),
    "shulker box": (530, 160, 150, 115), "bed": (680, 190, 174, 85), "back row": (100, 40, 640, 150)}

# Frozen-time shulker and banner scenarios (1.21.11-be-rest): the blue box in the middle of three, open to
# every tenth of its swing (s00 shut, s10 fully open), and the five banners edge on, waving (w00 to w30).
# The baseline is bare wall.
for _i in range(21):
    ENTITY_BOXES[f"shulkers-s{_i:02d}"] = {"blue shulker box": (330, 100, 200, 260), "wall baseline": (300, 40, 400, 60)}
for _i in range(31):
    ENTITY_BOXES[f"banner_wave-w{_i:02d}"] = {"banners": (220, 220, 400, 120), "wall baseline": (300, 40, 400, 80)}

# The sign scenario (34): standing, wall and hanging signs of every wood with text.
ENTITY_BOXES["signs-a"] = {
    "standing signs": (30, 150, 824, 85), "standing text": (30, 152, 824, 45), "wall signs": (105, 100, 700, 40),
    "hanging signs": (0, 0, 854, 90), "stone wall baseline": (0, 95, 100, 40)}

# The banners and heads scenario (35).
ENTITY_BOXES["banners_heads-a"] = {
    "standing banners": (80, 90, 700, 130), "heads": (0, 190, 854, 90), "wall banners": (170, 50, 500, 80),
    "hanging signs left over": (0, 0, 854, 90)}

# Hanging sign chains (36): the top of the signs, where the chains are (a ceiling row of three straight and three
# attached signs), the wall hanging signs at the back and a bare stone baseline.
ENTITY_BOXES["hanging_chains-a"] = {
    "straight chains": (110, 0, 330, 70), "attached chains": (420, 0, 330, 70), "signs": (110, 60, 640, 90),
    "wall hanging signs": (150, 140, 560, 80), "stone wall baseline": (0, 240, 100, 40)}

# Player and piglin heads (37): two plain and two skinned player heads, three piglin heads seen from the left,
# behind and the right, and the wall heads at the back.
ENTITY_BOXES["head_skins-a"] = {
    "plain player head": (90, 250, 110, 110), "skinned player heads": (230, 250, 250, 110),
    "piglin heads": (460, 250, 394, 110), "wall heads": (150, 120, 560, 100), "stone wall baseline": (0, 100, 100, 40)}

# Maps (scenarios/1.21.11-map-shots): the palette map in three frames (turned 0, 1 and 2 quarter turns) and a glow
# frame above, held with both hands looking at the horizon and 45 degrees down, held with the off hand busy, and
# a bare stone wall baseline.
ENTITY_BOXES["map_frames-frames"] = {
    "map turned 1": (150, 175, 90, 88), "map plain": (385, 175, 84, 88), "map turned 2": (615, 175, 90, 88),
    "map in glow frame": (383, 10, 88, 94), "all frames": (140, 5, 580, 265), "stone wall baseline": (0, 100, 100, 40)}
ENTITY_BOXES["map_held-held"] = {"held map and arms": (240, 360, 400, 120)}
ENTITY_BOXES["map_held_down-held"] = {"held map and arms": (200, 20, 460, 460), "map picture": (250, 50, 360, 355)}
ENTITY_BOXES["map_held_offhand-held"] = {"one handed map": (600, 225, 254, 255), "right arm": (660, 410, 120, 70)}
ENTITY_BOXES["map_held_offhand_down-held"] = {"one handed map": (560, 200, 294, 280), "right arm": (660, 410, 120, 70)}
ENTITY_BOXES["map_held_offhand_up-held"] = {"one handed map": (560, 200, 294, 280), "right arm": (660, 410, 120, 70)}
# Markers: a red X, a white banner, a target X and a woodland mansion on the palette map, in a plain frame (right)
# and a glow frame (left), and held in both hands; then frames whose map has no data (shown as the item).
ENTITY_BOXES["map_icons_frame-frames"] = {
    "map with markers": (615, 175, 90, 88), "glow map with markers": (150, 175, 90, 88),
    "stone wall baseline": (0, 100, 100, 40)}
ENTITY_BOXES["map_icons_held-held"] = {"held map and markers": (240, 360, 400, 120)}
ENTITY_BOXES["map_empty_frame-frames"] = {
    "frame without data": (385, 175, 84, 88), "glow frame without data": (150, 175, 90, 88),
    "frame with data": (615, 175, 90, 88), "stone wall baseline": (0, 100, 100, 40)}

# Dragon heads with the jaw shut and open, a banner on each side, then the same frame 3 ticks later (38).
for _m in "abcdefg":
    ENTITY_BOXES[f"dragon_wave-{_m}"] = {
        "dragon heads": (100, 230, 650, 150), "dragon wall head": (500, 120, 300, 110),
        "left banner": (0, 60, 330, 200), "right banner": (560, 60, 294, 200), "stone wall baseline": (0, 20, 100, 30)}

# Drowned, stray, enderman, spider and cave spider facing the camera (scenarios/1.21.11-shots-mobs: day, and
# under a stone roof where the mobs are dark and only glowing eyes stay bright). Eye boxes are the heads of the
# spider, cave spider and enderman.
for _n in ("mobs_more", "mobs_dark"):
    ENTITY_BOXES[f"{_n}-a"] = {
        "drowned": (100, 160, 90, 130), "stray": (240, 160, 90, 130), "enderman": (370, 95, 110, 190),
        "spider": (545, 225, 110, 60), "cave spider": (700, 250, 80, 40),
        "enderman head": (385, 95, 80, 50), "spider head": (575, 230, 50, 35), "stone baseline": (0, 300, 100, 60)}

# Roofed scenes (mobs_dark_more: creaking, breeze, phantom and warden under a stone roof, harness_gamma 0.5) and the
# layer scenes (scenarios/1.21.11-shots-mobs-layers): rows of five mobs with the sky behind and stone below.
ENTITY_BOXES["mobs_dark_more-a"] = {
    "creaking": (30, 90, 150, 190), "breeze": (210, 130, 150, 160), "phantom": (320, 200, 120, 50),
    "warden": (500, 80, 220, 200), "stone baseline": (0, 300, 100, 60)}
for _n in ("zv_layers_a", "zv_layers_b", "held_items_a", "held_items_b"):
    ENTITY_BOXES[f"{_n}-t00"] = {"mob row": (0, 130, 854, 160), "stone baseline": (0, 330, 200, 80), "sky baseline": (0, 0, 400, 80)}
ENTITY_BOXES["zv_layers_a-t00"]["armorer"] = (205, 100, 90, 90)
# Hostile layers 3 (scenarios/1.21.11-shots-mobs-layers3): close-ups of one mob, camera 2.4 to 3.5 blocks away.
for _n in ("vex_close-t03", "vex_close-t04", "vex_close-t08"):
    ENTITY_BOXES[_n] = {"vex": (335, 290, 190, 100), "stone baseline": (0, 200, 200, 60)}
for _n in ("breeze_close-t00", "breeze_close-t05"):
    ENTITY_BOXES[_n] = {"breeze": (330, 230, 230, 190), "wind rings": (340, 270, 190, 140), "stone baseline": (0, 300, 200, 60)}
for _n in ("creaking_front-t00", "creaking_side-t00"):
    ENTITY_BOXES[_n] = {"creaking": (330, 120, 230, 320), "stone baseline": (0, 300, 200, 60)}
# Plain backgrounds (scenarios/1.21.11-shots-mobs-white and -mobs-black: white or black concrete floor and wall).
for _n in ("creaking_front-t00", "creaking_side-t00", "creaking_back-t00"):
    ENTITY_BOXES[_n] = {"creaking": (330, 60, 230, 250), "background": (0, 200, 150, 60)}
for _n in ("guardian_front-t05", "guardian_front-t12", "guardian_back-t05", "guardian_back-t12"):
    ENTITY_BOXES[_n] = {"guardian": (340, 90, 200, 220), "background": (0, 200, 150, 60)}
for _n in ("vex_front-t05", "vex_front-t12"):
    ENTITY_BOXES[_n] = {"vex": (335, 290, 190, 100), "background": (0, 200, 150, 60)}
for _n in ("breeze_front-t05", "breeze_front-t12"):
    ENTITY_BOXES[_n] = {"breeze": (350, 170, 160, 190), "background": (0, 200, 150, 60)}
# Burning entities (scenarios/1.21.11-shots-fire).
ENTITY_BOXES["01_burning-a"] = {"cow": (73, 120, 125, 165), "pig": (240, 147, 95, 150), "zombie": (527, 87, 100, 210),
                                "skeleton": (688, 100, 62, 175), "sky baseline": (0, 20, 300, 80)}
ENTITY_BOXES["02_baby-a"] = {"baby pig": (245, 205, 85, 95), "zombie": (385, 70, 95, 230), "baby zombie": (535, 185, 60, 110),
                             "sky baseline": (0, 20, 300, 80)}
ENTITY_BOXES["03_more-a"] = {"enderman": (173, 27, 85, 270), "sheep": (354, 154, 48, 100), "creeper": (400, 113, 56, 181),
                             "villager": (491, 120, 52, 134), "spider": (574, 53, 155, 247), "sky baseline": (0, 20, 300, 80)}

ENTITY_BOXES["pillager_crossbow-t00"] = {"pillagers": (150, 130, 530, 170), "stone baseline": (0, 330, 200, 80)}

# Passive and neutral mobs (scenarios/1.21.11-shots-passive): groups of mobs in a row facing the camera (front),
# turned sideways (side) or seen from above (top). Each mob gets a box from the projected size of its hitbox
# (plus a margin), and "stone baseline" is empty ground of the same frame.
_PASSIVE_VIEWS = {"front": (4.0, 10.0, 0.0), "side": (4.0, 10.0, 0.0), "top": (10.0, 45.0, -2.0)}


def _passive_boxes(group, view):
    z, spacing, mobs, base_y = PASSIVE_GROUPS[group]
    cam_y, pitch, z_shift = _PASSIVE_VIEWS[view]
    if group in PASSIVE_WATER and view != "top":
        pitch = 0.0
    sin_p, cos_p = math.sin(math.radians(pitch)), math.cos(math.radians(pitch))
    focal = 240 / math.tan(math.radians(35))
    eye = cam_y + 1.62
    boxes = {}
    for i, (label, width, height) in enumerate(mobs):
        x = (i - (len(mobs) - 1) / 2) * spacing
        pts = []
        for dx in (-width / 2, width / 2):
            for y in (base_y, base_y + height):
                for dz in (-width / 2, width / 2):
                    rel_z = z + z_shift + dz - 0.5
                    rel_y = y - eye
                    depth = rel_z * cos_p - rel_y * sin_p
                    up = rel_y * cos_p + rel_z * sin_p
                    pts.append((427 + focal * (x + dx) / depth, 240 - focal * up / depth))
        x0 = max(0, int(min(p[0] for p in pts)) - 6)
        x1 = min(854, int(max(p[0] for p in pts)) + 6)
        y0 = max(0, int(min(p[1] for p in pts)) - 6)
        y1 = min(480, int(max(p[1] for p in pts)) + 6)
        if x1 > x0 and y1 > y0:
            boxes[label] = (x0, y0, x1 - x0, y1 - y0)
    boxes["stone baseline"] = (0, 400, 100, 40)
    return boxes


# group: (mob distance, spacing, [(label, width, height)], feet y). Sizes are hitbox sizes in blocks.
PASSIVE_GROUPS = {
    "horses": (7.0, 2.6, [("horse", 1.4, 1.6), ("donkey", 1.4, 1.5), ("mule", 1.4, 1.6), ("skeleton horse", 1.4, 1.6), ("zombie horse", 1.4, 1.6)], 4.0),
    "horsev": (7.0, 2.6, [("horse a", 1.4, 1.6), ("horse b", 1.4, 1.6), ("horse c", 1.4, 1.6), ("horse d", 1.4, 1.6), ("baby horse", 0.8, 0.9)], 4.0),
    "llamas": (7.0, 2.6, [("llama creamy", 0.9, 1.9), ("llama white", 0.9, 1.9), ("llama brown", 0.9, 1.9), ("llama gray", 0.9, 1.9), ("trader llama", 0.9, 1.9)], 4.0),
    "cats": (4.5, 1.3, [(f"cat {n}", 0.6, 0.7) for n in "123456"], 4.0),
    "cats2": (4.5, 1.3, [(f"cat {n}", 0.6, 0.7) for n in "12345"] + [("ocelot", 0.6, 0.7)], 4.0),
    "canids": (4.5, 1.4, [("fox red", 0.6, 0.7), ("fox snow", 0.6, 0.7), ("wolf", 0.6, 0.85), ("wolf tame", 0.6, 0.85), ("rabbit brown", 0.4, 0.5), ("rabbit white", 0.4, 0.5)], 4.0),
    "small": (4.0, 1.2, [("bee", 0.7, 0.6), ("parrot red", 0.5, 0.9), ("parrot grey", 0.5, 0.9), ("bat", 0.5, 0.9), ("allay", 0.35, 0.6), ("tadpole", 0.4, 0.3)], 4.0),
    "amph": (4.5, 1.5, [("turtle", 1.2, 0.4), ("frog a", 0.5, 0.5), ("frog b", 0.5, 0.5), ("axolotl a", 0.75, 0.42), ("axolotl b", 0.75, 0.42), ("goat", 0.9, 1.3)], 4.0),
    "big": (7.5, 3.0, [("panda", 1.3, 1.25), ("polar bear", 1.4, 1.4), ("camel", 1.7, 2.4), ("sniffer", 1.9, 1.75)], 4.0),
    "big2": (7.5, 2.6, [("armadillo", 0.7, 0.65), ("strider", 0.9, 1.7), ("mooshroom red", 0.9, 1.4), ("mooshroom brown", 0.9, 1.4), ("snow golem", 0.7, 1.9)], 4.0),
    "folk": (6.0, 2.0, [("wandering trader", 0.6, 1.95), ("copper golem", 0.5, 0.5), ("iron golem", 1.4, 2.7), ("baby villager", 0.6, 1.0), ("baby armadillo", 0.4, 0.4)], 4.0),
    "fish": (5.0, 1.3, [("cod", 0.5, 0.3), ("salmon", 0.7, 0.4), ("puffer small", 0.35, 0.35), ("puffer mid", 0.5, 0.5), ("puffer big", 0.7, 0.7), ("tropical a", 0.5, 0.4), ("tropical b", 0.5, 0.4)], 5.0),
    "sea": (7.5, 2.6, [("squid", 0.8, 0.8), ("glow squid", 0.8, 0.8), ("dolphin", 0.9, 0.6), ("turtle", 1.2, 0.4), ("axolotl", 0.75, 0.42)], 5.0),
}
PASSIVE_WATER = {"fish", "sea"}
for _g in PASSIVE_GROUPS:
    for _v in ("front", "side", "top"):
        ENTITY_BOXES[f"passive_{_g}_{_v}-a"] = _passive_boxes(_g, _v)

# Passive part 2 frames (scenarios/1.21.11-shots-passive2): six mobs per frame at world x = -4.7 + 2.6 i (camera x 0.5), z = 7.5, feet y 4.
# Same projection as above; riders add the seat height plus the rider's body above it.
_P2_SEAT = {"horse": 1.444, "donkey": 1.113, "mule": 1.213, "skeleton horse": 1.319, "zombie horse": 1.319, "camel": 2.0,
            "camel husk": 2.0, "llama": 1.37, "trader llama": 1.37, "pig": 0.869, "strider": 1.7}
_P2_SIZE = {"horse": (1.4, 1.6), "donkey": (1.4, 1.5), "mule": (1.4, 1.6), "skeleton horse": (1.4, 1.6),
            "zombie horse": (1.4, 1.6), "llama": (0.9, 1.9), "trader llama": (0.9, 1.9), "pig": (0.9, 0.9),
            "strider": (0.9, 1.7), "camel": (1.7, 2.4), "camel husk": (1.7, 2.4), "cat": (0.6, 0.7),
            "wolf": (0.6, 0.85), "fox": (0.6, 0.7), "parrot": (0.5, 0.9), "goat": (0.9, 1.3), "frog": (0.5, 0.5),
            "turtle": (1.2, 0.4), "axolotl": (0.75, 0.42), "bat": (0.5, 0.9), "tropical": (0.5, 0.4),
            "panda": (1.3, 1.25), "baby panda": (0.7, 0.7), "sniffer": (1.9, 1.75), "baby sniffer": (1.0, 0.9),
            "allay": (0.35, 0.6), "copper golem": (0.5, 0.98), "snow golem": (0.7, 1.9)}
_P2 = {
    "saddle1": ["horse", "horse", "horse", "horse", "horse", "zombie horse"],
    "saddle2": ["donkey", "mule", "llama", "llama", "trader llama", "skeleton horse"],
    "saddle3": ["pig", "strider", "camel", "horse", "horse", "donkey"],
    "rider1": ["horse+", "camel+", "llama+", "pig+", "strider+", "donkey+"],
    "rider2": ["horse+", "horse+", "camel+", "llama+", "pig+", "strider+"],
    "rider3": ["donkey+", "mule+", "skeleton horse+", "zombie horse+", "trader llama+", "camel husk+"],
    "amph2": ["frog", "frog", "frog", "goat", "turtle", "goat"],
    "axo": ["axolotl"] * 5 + ["bat"],
    "trop": ["tropical"] * 6,
    "panda1": ["panda"] * 6,
    "panda2": ["panda", "panda", "baby panda", "sniffer", "baby sniffer", "allay"],
    "pose": ["cat", "wolf", "fox", "fox", "camel", "parrot"],
    "golem": ["copper golem"] * 4 + ["snow golem"] * 2,
}


def _p2_boxes(group, view):
    cam_y, pitch = 4.0, 10.0
    sin_p, cos_p = math.sin(math.radians(pitch)), math.cos(math.radians(pitch))
    focal = 240 / math.tan(math.radians(35))
    eye = cam_y + 1.62
    boxes = {}
    for i, label in enumerate(_P2[group]):
        rider = label.endswith("+")
        name = label.rstrip("+")
        width, height = _P2_SIZE[name]
        if rider:
            height = max(height, _P2_SEAT[name] + 1.3)
        x = 5.2 - 2.6 * i  # yaw 0 faces +z, so screen right is -x
        pts = []
        for dx in (-width / 2, width / 2):
            for y in (4.0, 4.0 + height):
                for dz in (-width / 2, width / 2):
                    rel_z = 7.0 + dz
                    rel_y = y - eye
                    depth = rel_z * cos_p - rel_y * sin_p
                    up = rel_y * cos_p + rel_z * sin_p
                    pts.append((427 + focal * (x + dx) / depth, 240 - focal * up / depth))
        x0 = max(0, int(min(p[0] for p in pts)) - 6)
        x1 = min(854, int(max(p[0] for p in pts)) + 6)
        y0 = max(0, int(min(p[1] for p in pts)) - 6)
        y1 = min(480, int(max(p[1] for p in pts)) + 6)
        if x1 > x0 and y1 > y0:
            boxes[f"{i + 1} {name}{' rider' if rider else ''}"] = (x0, y0, x1 - x0, y1 - y0)
    boxes["stone baseline"] = (0, 400, 100, 40)
    return boxes


for _g in _P2:
    for _v in ("front", "side"):
        ENTITY_BOXES[f"p2_{_g}_{_v}-a"] = _p2_boxes(_g, _v)

# Passive close-ups (scenarios/1.21.11-shots-passive3, written by tools/gen_passive3.py): one mob in the middle of the
# frame, front / side / back. The box is the projected hitbox plus a margin of 14 px.
_P3 = ROOT / "crates/mako-difftest/scenarios/1.21.11-shots-passive3"
if _P3.exists():
    import importlib.util as _ilu
    _spec = _ilu.spec_from_file_location("gen_passive3", ROOT / "tools/gen_passive3.py")
    _gen = _ilu.module_from_spec(_spec)
    _spec.loader.exec_module(_gen)
    for _group, _mobs in _gen.GROUPS.items():
        _water = _group in _gen.WATER
        _sin, _cos = math.sin(math.radians(0.0 if _water else 10.0)), math.cos(math.radians(0.0 if _water else 10.0))
        _focal = 240 / math.tan(math.radians(35))
        for _key, (_t, _n, _z, _w, _wd, _ht) in _mobs.items():
            _y0 = 5.0 if _water else 4.0
            _pts = []
            for _dx in (-_wd / 2, _wd / 2):
                for _y in (_y0, _y0 + _ht):
                    for _dz in (-_wd / 2, _wd / 2):
                        _rz, _ry = _z - 0.5 + _dz, _y - 5.62
                        _d = _rz * _cos - _ry * _sin
                        _u = _ry * _cos + _rz * _sin
                        _pts.append((427 + _focal * _dx / _d, 240 - _focal * _u / _d))
            _bx = (max(0, int(min(p[0] for p in _pts)) - 14), max(0, int(min(p[1] for p in _pts)) - 14))
            _ex = (min(854, int(max(p[0] for p in _pts)) + 14), min(480, int(max(p[1] for p in _pts)) + 14))
            for _view in ("front", "side", "back"):
                ENTITY_BOXES[f"p3_{_group}-{_key}_{_view}"] = {
                    "mob": (_bx[0], _bx[1], _ex[0] - _bx[0], _ex[1] - _bx[1]),
                    "stone baseline": (0, 400, 100, 40) if not _water else (0, 400, 100, 40),
                    "sky baseline": (0, 0, 100, 60)}

# Hostile mob close-ups (scenarios/1.21.11-shots-mobs-hostile): one mob in the middle of the frame, front, side and
# back. The mob box is the middle of the frame above the hand; the baselines are empty stone and empty sky.
_HOSTILE = ROOT / "crates/mako-difftest/scenarios/1.21.11-shots-mobs-hostile"
_WIDE = {"ghast": (127, 0, 600, 330), "elder_guardian": (127, 20, 600, 380), "ravager": (127, 20, 600, 400),
         "phantom": (127, 120, 600, 220), "wither": (127, 60, 600, 360), "warden": (177, 20, 500, 400)}
for _file in sorted(_HOSTILE.glob("*.json")) if _HOSTILE.exists() else []:
    _sc = json.loads(_file.read_text())
    for _step in _sc["steps"]:
        _shot = _step.get("screenshot")
        if not _shot:
            continue
        _mob = _shot.rsplit("_", 1)[0].removesuffix("_s0") if _shot.rsplit("_", 1)[-1] in ("front", "side", "back") else _shot
        ENTITY_BOXES[f"{_sc['name']}-{_shot}"] = {
            "mob": _WIDE.get(_mob, (227, 60, 400, 340)),
            "stone baseline": (0, 380, 120, 80), "sky baseline": (0, 0, 120, 100)}

# Which regions each frame is about; the others are printed too but marked as context.
FOCUS = {
    "hud_basics": ["hotbar", "hearts+armour", "food+air", "effects"],
    "chat_title": ["chat", "title", "actionbar"],
    "bossbar_sidebar_tab-boss-sidebar": ["bossbar", "sidebar"],
    "bossbar_sidebar_tab-tab": ["tablist"],
    "effect_order-durations": ["effects"],
    "effect_order_tie-ties-a": ["effects"],
    "effect_order_tie_b-ties-b": ["effects"],
    "actionbar_chat-chat": ["actionbar", "chat"],
    "actionbar_chat-title": ["actionbar", "title"],
    "underwater-t30": ["whole frame", "food+air"],
    "underwater-t90": ["whole frame", "food+air"],
    "underwater-t240": ["whole frame", "food+air"],
    "damage-command": ["hearts+armour"],
    "damage-effect": ["hearts+armour"],
    "damage-flash": ["hearts+armour"],
}
for _scenario in ("to_end", "to_nether"):
    for _m in ("t2", "t4", "t6", "t10", "t20", "t30", "t50", "t80", "t140"):
        FOCUS[f"{_scenario}-{_m}"] = ["loading text", "whole frame"]
for _m in ("idle", "charge2", "charge5", "charge8", "charge12", "charge32", "released", "charge4"):
    FOCUS[f"mount_horse-{_m}"] = ["mount hearts", "jump bar"]
    FOCUS[f"mount_camel-{_m}"] = ["mount hearts", "jump bar"]
    FOCUS[f"mount_pig-{_m}"] = ["mount hearts", "jump bar"]
for _n in ("hearts_effects", "hearts_frozen", "hearts_hardcore", "hunger_food", "armour_bar"):
    FOCUS[_n] = ["hearts+armour", "food+air"]
FOCUS.update({"effect_blink": ["effects"], "ambient_effect": ["effects"], "air_bubbles": ["food+air"]})
for _m in ("a", "b"):
    FOCUS[f"bossbar_all-{_m}"] = ["four boss bars"]
for _m in ("number", "blank", "fixed", "styled"):
    FOCUS[f"sidebar_rows-{_m}"] = ["sidebar full"]
for _m in ("a", "b"):
    FOCUS[f"tab_players-{_m}"] = ["tab players", "tab baseline"]
for _m in ("c25", "c81"):
    FOCUS[f"tab_columns-{_m}"] = ["tab columns", "tab baseline"]
for _m in ("hearts", "score", "spectator"):
    FOCUS[f"tab_list-{_m}"] = ["tab rows"]
for _m in ("a", "b", "c", "d"):
    FOCUS[f"mobs-{_m}"] = ["mobs"]
for _n in ("mobs_more", "mobs_dark"):
    FOCUS[f"{_n}-a"] = ["mobs"]
for _g in PASSIVE_GROUPS:
    for _v in ("front", "side", "top"):
        FOCUS[f"passive_{_g}_{_v}-a"] = [k for k in ENTITY_BOXES[f"passive_{_g}_{_v}-a"]]
FOCUS.update({
    "pack_scene-scene": ["whole frame", "hotbar"],
    "screen_inventory-inventory": ["inventory panel"],
    "screen_chest-chest": ["chest panel"],
    "screen_furnace-furnace": ["furnace panel"],
    "screen_creative-creative": ["creative panel"],
    "screen_trading-trading": ["trading panel"],
    "screen_trading_level-level": ["trading panel"],
    "screen_items-items": ["inventory panel"],
    "screen_ender_chest-ender": ["chest panel"],
    "screen_chest_large-large": ["large chest panel"],
    "screen_hopper-hopper": ["hopper panel"],
    "screen_dispenser-dispenser": ["furnace panel"],
    "screen_furnace_burning-burning": ["furnace panel"],
    "screen_furnace_low-low": ["furnace panel"],
    "screen_blast_furnace-blast": ["furnace panel"],
    "screen_smoker-smoker": ["furnace panel"],
    "screen_brewing-brewing": ["furnace panel"],
    "screen_brewing_idle-idle": ["furnace panel"],
    "screen_enchanting-enchant": ["furnace panel", "enchant book", "enchant offers", "enchant baseline"],
    "screen_enchanting_poor-poor": ["furnace panel", "enchant book", "enchant offers", "enchant baseline"],
    "e01_book_anim-a03": ["enchant book", "enchant baseline"],
    "e01_book_anim-a07": ["enchant book", "enchant baseline"],
    "e01_book_anim-a11": ["enchant book", "enchant baseline"],
    "e02_seed_0-shot": ["enchant offers", "enchant baseline"],
    "e03_seed_1-shot": ["enchant offers", "enchant baseline"],
    "e04_seed_77777-shot": ["enchant offers", "enchant baseline"],
    "map_cartography-cartography": ["furnace panel", "cartography preview", "cartography arrow", "chest baseline"],
    "lm10_banner_dye-lm10_banner_dye": ["loom patterns", "loom banner", "loom inputs", "banner slot icon", "banner result icon", "chest baseline"],
    "lm11_banner_only-lm11_banner_only": ["loom patterns", "loom banner", "loom inputs", "banner slot icon", "banner result icon", "chest baseline"],
    "lm12_empty-lm12_empty": ["loom patterns", "loom banner", "loom inputs", "banner slot icon", "banner result icon", "chest baseline"],
    "lm13_pick-lm13_pick": ["loom patterns", "loom banner", "loom inputs", "banner slot icon", "banner result icon", "chest baseline"],
    "lm14_pattern_item-lm14_pattern_item": ["loom patterns", "loom banner", "loom inputs", "banner slot icon", "banner result icon", "chest baseline"],
    "ov21_one-ov21_cell0": ["overlay plate a"],
    "ov22_one-ov22_cell2": ["overlay plate b"],
    "fb10_furnace_closed-fb10_furnace_closed": ["furnace panel", "chest baseline"],
    "fb11_furnace_open-fb11_furnace_open": ["furnace book", "furnace book grid", "furnace panel", "chest baseline"],
    "fb12_blast_open-fb12_blast_open": ["furnace book", "furnace book grid", "furnace panel", "chest baseline"],
    "fb13_smoker_open-fb13_smoker_open": ["furnace book", "furnace book grid", "furnace panel", "chest baseline"],
    "fb14_furnace_place-fb14_furnace_place": ["furnace book", "furnace book grid", "furnace panel", "chest baseline"],
    "map_tooltip_unlocked-tip": ["chest panel", "map tooltip", "chest baseline"],
    "map_tooltip_unlocked_scale2-tip": ["chest panel", "map tooltip", "chest baseline"],
    "sm10_netherite_chest-sm10_netherite_chest": ["smithing stand", "furnace panel", "chest baseline"],
    "cr10_saved_hotbars-cr10_saved_hotbars": ["creative panel", "chest baseline"],
    "cr11_operator-cr11_operator": ["creative panel", "chest baseline"],
    "cr15_search_potion-cr15_search_potion": ["creative panel", "chest baseline"],
    "cr16_search_book-cr16_search_book": ["creative panel", "chest baseline"],
    "cr17_search_arrow-cr17_search_arrow": ["creative panel", "chest baseline"],
    "cr12_survival-cr12_survival": ["creative panel", "chest baseline"],
    "cr13_tools-cr13_tools": ["creative panel", "chest baseline"],
    "fb15_overlay_0-fb15_overlay_0": ["furnace book", "furnace book grid", "furnace panel", "chest baseline"],
    "fb15_overlay_1-fb15_overlay_1": ["furnace book", "furnace book grid", "furnace panel", "chest baseline"],
    "fb15_overlay_2-fb15_overlay_2": ["furnace book", "furnace book grid", "furnace panel", "chest baseline"],
    "fb15_overlay_3-fb15_overlay_3": ["furnace book", "furnace book grid", "furnace panel", "chest baseline"],
    "fb15_overlay_4-fb15_overlay_4": ["furnace book", "furnace book grid", "furnace panel", "chest baseline"],
    "fb15_overlay_5-fb15_overlay_5": ["furnace book", "furnace book grid", "furnace panel", "chest baseline"],
    "fb15_overlay_6-fb15_overlay_6": ["furnace book", "furnace book grid", "furnace panel", "chest baseline"],
    "sm21_arms_a-sm21_arms_a": ["smithing stand"],
    "sm21_arms_b-sm21_arms_b": ["smithing stand"],
    "sm21_arms_c-sm21_arms_c": ["smithing stand"],
    "sm21_arms_d-sm21_arms_d": ["smithing stand"],
    "sm21_arms_e-sm21_arms_e": ["smithing stand"],
    "sm21_arms_f-sm21_arms_f": ["smithing stand"],
    "sm21_arms_g-sm21_arms_g": ["smithing stand"],
    "sm21_arms_h-sm21_arms_h": ["smithing stand"],
    "sm11_trim-sm11_trim": ["smithing stand", "furnace panel", "chest baseline"],
    "sm12_trim_coast_copper-sm12_trim_coast_copper": ["smithing stand", "furnace panel", "chest baseline"],
    "sm13_dyed_leather-sm13_dyed_leather": ["smithing stand", "furnace panel", "chest baseline"],
    "sm14_trim_diamond_on_diamond-sm14_trim_diamond_on_diamond": ["smithing stand", "furnace panel", "chest baseline"],
    "map_tooltip-tip": ["chest panel", "map tooltip", "chest baseline"],
    "t01_tip_ok-shot": ["enchant tooltip", "enchant offers", "enchant tooltip baseline"],
    "t02_tip_xp-shot": ["enchant tooltip", "enchant offers", "enchant tooltip baseline"],
    "t03_tip_lapis-shot": ["enchant tooltip", "enchant offers", "enchant tooltip baseline"],
    "t04_tip_noclue-shot": ["enchant tooltip", "enchant offers", "enchant tooltip baseline"],
    "screen_anvil-anvil": ["furnace panel"],
    "screen_anvil_poor-poor": ["furnace panel"],
    "screen_smithing-smithing": ["furnace panel"],
    "screen_smithing_empty-empty": ["furnace panel"],
    "screen_lectern-lectern": ["lectern book"],
    "screen_dialog_notice-notice": ["dialog"],
    "screen_dialog_inputs-inputs": ["dialog"],
    "screen_dialog_confirm-confirm": ["dialog"],
    "screen_toast-toast": ["toast"],
    "screen_sign-sign": ["sign board", "sign button", "sign baseline"],
    "sign_typed-sign": ["sign board", "sign button", "sign baseline"],
    "screen_book-book": ["lectern book", "quill buttons", "quill baseline"],
    "book_quill-quill": ["quill sheet", "quill buttons", "quill baseline"],
    "book_quill-quillb": ["quill sheet", "quill baseline"],
    "book_quill_open-quill": ["quill sheet", "quill buttons", "quill baseline"],
    "book_quill_done-quill": ["quill sheet", "quill buttons", "quill baseline"],
    "advancements-adv": ["adv window", "adv done", "adv title", "adv baseline"],
    "advancements_done-adv": ["adv window", "adv tooltip", "adv done", "adv title", "adv baseline"],
    "advancements_tabs-adv": ["adv window", "adv tabs", "adv tooltip", "adv done", "adv title", "adv baseline"],
})
for _w in ("spruce", "crimson", "cherry"):
    FOCUS[f"sign_{_w}"] = ["sign board", "sign button", "sign baseline"]
for _w in ("oak", "spruce", "crimson", "bamboo"):
    FOCUS[f"sign_hanging_{_w}"] = ["hang board", "sign button", "hang baseline"]
for _n in ("book_sign", "book_sign_cancel", "book_sign_esc", "book_sign_enter"):
    FOCUS[_n] = ["quill sheet", "quill buttons", "quill baseline"]
FOCUS["adv_fade"] = ["adv tree", "adv window", "adv tooltip", "adv done", "adv baseline"]
FOCUS["adv_tabs_click"] = ["adv tree", "adv window", "adv tabs", "adv tooltip", "adv done", "adv baseline"]
FOCUS["adv_tree"] = ["adv tree", "adv window", "adv tabs", "adv tooltip", "adv done", "adv baseline"]
FOCUS["adv_tooltips"] = ["adv tree", "adv window", "adv tooltip", "adv baseline"]
for _i in range(0, 34):
    FOCUS[f"screen_toast_exit-x{_i:02d}"] = ["toast"]
for _i in range(7, 22):
    FOCUS[f"screen_toast_slide-s{_i}"] = ["toast"]
for _t in (8, 10, 14, 20, 30, 50, 80, 110, 140, 170):
    FOCUS[f"screen_toast_time-t{_t}"] = ["toast"]
for _n in ("pause", "options", "chat", "language", "controls", "keybinds"):
    for _p in ("screen_pause", "screen_options", "screen_chat_options", "screen_language", "screen_controls", "screen_keybinds",
               "screen_pause_czech", "screen_chat_options_czech"):
        FOCUS[f"{_p}-{_n}"] = ["menu frame", "menu title", "menu title baseline", "menu list", "menu footer"]
FOCUS["screen_pause-pause"] = ["menu frame", "pause title", "pause title baseline", "pause buttons"]
FOCUS["screen_pause_czech-pause"] = ["menu frame", "pause title", "pause title baseline", "pause buttons"]
for _shot in ("open", "ghost", "tab_equipment", "craftable", "placed", "page2"):
    FOCUS[f"b01_book_inventory-{_shot}"] = ["book panel", "book list"]
    FOCUS[f"b02_book_table-{_shot}"] = ["book panel", "book list"]
FOCUS["server_links-pause"] = ["pause buttons"]
FOCUS["server_links-screen"] = ["links header", "links list", "links back"]
FOCUS["server_links-confirm"] = ["dialog"]
FOCUS["server_links_info-info"] = ["links note text", "links note buttons"]
for _m in ("base", "early", "late"):
    FOCUS[f"chat_delay-{_m}"] = ["chat rows"]
for _s in ("chat_scale", "chat_look", "chat_size", "chat_default"):
    for _m in ("closed", "open"):
        FOCUS[f"{_s}-{_m}"] = ["chat rows"]
for _m in ("empty", "typed", "long"):
    FOCUS[f"chat_input-{_m}"] = ["chat input wide", "chat input baseline"]
for _m in ("a012", "a150", "a170", "a180", "a184", "a188", "a192", "a196", "a200"):
    FOCUS[f"chat_fade-{_m}"] = ["chat rows"]
FOCUS["chat_send-typed"] = ["chat input wide", "chat input baseline"]
FOCUS["chat_send-sent"] = ["chat sent rows", "chat rows"]
FOCUS["chat_command-sent"] = ["chat rows"]
for _m in ("a", "b"):
    FOCUS[f"players-{_m}"] = ["mobs"]
# 1.21.11 off hand, use poses and the F5 views (scenarios/1.21.11-shots-view).
for _f in ("base", "apple", "torch", "shield"):
    FOCUS[f"offhand-{_f}"] = ["left hand", "right hand"]
for _f in ("base", "eat8", "eat18", "eat26"):
    FOCUS[f"eat-{_f}"] = ["centre hand", "right hand"]
for _f in ("base", "drink8", "drink18"):
    FOCUS[f"drink-{_f}"] = ["centre hand", "right hand"]
for _f in ("base", "lowered", "raised"):
    FOCUS[f"shield_main-{_f}"] = ["right hand", "centre hand"]
for _f in ("base", "raised"):
    FOCUS[f"shield_off-{_f}"] = ["left hand", "centre hand"]
for _f in ("base", "draw10", "draw22"):
    FOCUS[f"bow-{_f}"] = ["right hand", "left hand", "centre hand"]
for _f in ("first", "back", "front", "first2", "sneak_back", "sneak_front"):
    FOCUS[f"f5-{_f}"] = ["player model", "whole frame"]
for _f in ("walk_start", "run", "swing", "stopped"):
    FOCUS[f"f5_swing-{_f}"] = ["player model", "whole frame"]
for _f in ("calm", "burn_back", "burn_front", "burn_first"):
    FOCUS[f"f5_fire-{_f}"] = ["player model", "whole frame"]
for _f in ("before", "hurt2", "hurt5", "after"):
    FOCUS[f"f5_hurt-{_f}"] = ["player model", "whole frame"]
FOCUS["players_swim-full"] = ["world view"]
FOCUS["players_swim-ramp"] = ["world view"]
for _s in ("01_stroke_back", "02_stroke_front", "03_pitch_up_back", "04_pitch_down_back", "05_attack_gear_back", "06_crawl_land_back"):
    FOCUS[_s] = ["player model"]
for _n in ("n1", "n5", "n10", "n18"):
    for _s in ("closed", "open"):
        FOCUS[f"chat_lines-{_n}-{_s}"] = ["chat full"]
for _t in ("t5", "t20", "t40", "t55", "t65", "t85"):
    FOCUS[f"actionbar-{_t}"] = ["actionbar"]
# 1.8.9 frames (scenarios/1.8.9-shots) are matched by the first letter of the scenario name.
PREFIX_FOCUS = {
    "o": ["crosshair box", "world view"],
    "m": ["crosshair box", "world view"],
    "p": ["world view"],
    "a": ["world view"],
    "b": ["world view", "sky band"],
    "s": ["sky band", "world view"],
    "w": ["sky band", "world view"],
    "g": ["signs", "sign left", "sign middle", "sign right"],
}
DIFFERS_ABOVE = 32  # a pixel counts as different when a channel moves by more than this


def run(cmd, **kw):
    print("+", " ".join(shlex.quote(str(c)) for c in cmd), file=sys.stderr)
    return subprocess.run(cmd, check=True, **kw)


def download(run_id, real_dir):
    real_dir.mkdir(parents=True, exist_ok=True)
    tmp = real_dir / "_download"
    run(["gh", "run", "download", str(run_id), "-R", "makoclient/makoclient", "-D", str(tmp)])
    shots = list(tmp.glob("*/screenshots")) or list(tmp.glob("screenshots"))
    if not shots:
        sys.exit("the artifact has no screenshots folder (was the workflow run with screenshots=true?)")
    for f in shots[0].iterdir():
        f.replace(real_dir / f.name)


def render_ours(scenarios, client, ours_dir, real_dir, wrapper):
    ours_dir.mkdir(parents=True, exist_ok=True)
    for scenario in sorted(Path(scenarios).glob("*.json")):
        env = dict(os.environ)
        env["MAKO_SHOT_SCENARIO"] = str(scenario)
        env["MAKO_SHOT_DIR"] = str(ours_dir)
        env["MAKO_SHOT_STATE"] = str(real_dir)
        cmd = shlex.split(wrapper) + [str(client), "--game-version", "1.21.11", "--host", "--name", player_name(real_dir)]
        try:
            subprocess.run(cmd, env=env, check=True, timeout=300)
        except subprocess.CalledProcessError as error:
            print(f"{scenario.name}: our client exited with {error.returncode}", file=sys.stderr)
        except subprocess.TimeoutExpired:
            print(f"{scenario.name}: our client did not finish in 5 minutes", file=sys.stderr)


def player_name(real_dir):
    """The real client's player name, so name text matches (the oracle's is random)."""
    for state in sorted(Path(real_dir).glob("*.state.json")):
        name = json.loads(state.read_text()).get("name")
        if name:
            return name
    return "Player135"


def crop(image, box):
    x, y, w, h = box
    return image.crop((x, y, x + w, y + h))


def measure(real, ours, box):
    a, b = crop(real, box), crop(ours, box)
    diff = ImageChops.difference(a, b)
    pixels = list(diff.getdata())
    total = len(pixels)
    mean = sum(sum(p) for p in pixels) / (total * 3 * 255) * 100
    different = sum(1 for p in pixels if max(p) > DIFFERS_ABOVE) / total * 100
    return mean, different


def fit_vignette(real, ours):
    """Our frame darkened like the real frame's join-time vignette.

    The real menu frames carry the HUD vignette that is still fading when the oracle opens the
    menu: the corners are darker by an amount that differs per frame (0.09 to 0.28 of the squared
    distance from the centre) and does not change with time. We draw none, so the menu frames
    would differ by it everywhere. This fits real / ours = r0 - k (tx^2 + ty^2) on the left and
    right margins of the frame (no widgets there) and multiplies our frame by it.
    """
    a = np.asarray(real, dtype=float)
    b = np.asarray(ours, dtype=float)
    height, width = a.shape[:2]
    ys, xs = np.mgrid[0:height, 0:width]
    tx = (xs - width / 2) / (width / 2)
    ty = (ys - height / 2) / (height / 2)
    margin = ((xs < 80) | (xs > width - 54)) & (ys > 8) & (ys < height - 70)
    margin &= ~(((ys > 58) & (ys < 80)) | ((ys > 366) & (ys < 384)) | ((ys > 408) & (ys < 424)))
    ratio = a.sum(axis=2)[margin] / np.maximum(b.sum(axis=2)[margin], 1.0)
    design = np.stack([np.ones(ratio.size), tx[margin] ** 2 + ty[margin] ** 2], axis=1)
    (r0, k), *_ = np.linalg.lstsq(design, ratio, rcond=None)
    factor = np.clip(r0 + k * (tx ** 2 + ty ** 2), 0.2, 1.5)
    return Image.fromarray(np.clip(b * factor[..., None], 0, 255).astype(np.uint8)), (float(r0), float(k))


def side_by_side(real, ours, path):
    diff = ImageChops.difference(real, ours).point(lambda v: min(255, v * 4))
    sheet = Image.new("RGB", (SIZE[0] * 3 + 20, SIZE[1]), (30, 30, 30))
    for i, image in enumerate((real, ours, diff)):
        sheet.paste(image, (i * (SIZE[0] + 10), 0))
    path.parent.mkdir(parents=True, exist_ok=True)
    sheet.save(path)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--run", help="workflow run id to download the real frames from")
    parser.add_argument("--real", help="folder with the real frames (default <out>/real)")
    parser.add_argument("--client", help="a mako-client built with --features dev; omit to compare existing frames")
    parser.add_argument("--scenarios", default=str(ROOT / "crates/mako-difftest/scenarios/1.21.11-shots"))
    parser.add_argument("--wrapper", default="", help='command that gives the client a display, e.g. "xvfb-run -a"')
    parser.add_argument("--ours", help="folder with our frames, e.g. copied from tools/scene-shots-189.sh (default <out>/ours)")
    parser.add_argument("--out", default=str(ROOT / "oracle-compare"), help="gitignored work folder")
    args = parser.parse_args()

    out = Path(args.out)
    real_dir = Path(args.real) if args.real else out / "real"
    ours_dir = Path(args.ours) if args.ours else out / "ours"
    if args.run:
        download(args.run, real_dir)
    if args.client:
        render_ours(args.scenarios, args.client, ours_dir, real_dir, args.wrapper)

    rows = []
    for real_path in sorted(real_dir.glob("*.png")):
        ours_path = ours_dir / real_path.name
        if not ours_path.exists():
            print(f"{real_path.name}: we rendered no frame for it", file=sys.stderr)
            continue
        real = Image.open(real_path).convert("RGB")
        ours = Image.open(ours_path).convert("RGB")
        if real.size != SIZE or ours.size != SIZE:
            print(f"{real_path.name}: sizes {real.size} and {ours.size}, expected {SIZE}", file=sys.stderr)
            continue
        stem = real_path.stem
        entity_boxes = ENTITY_BOXES.get(stem, {})
        scenario = stem.split("-")[0]
        focus = FOCUS.get(stem) or FOCUS.get(scenario) or PREFIX_FOCUS.get(stem[:1], [])
        for name, box in REGIONS.items():
            mean, different = measure(real, ours, box)
            rows.append(
                {"frame": stem, "region": name, "mean_diff_percent": round(mean, 2),
                 "pixels_different_percent": round(different, 2), "focus": name in focus}
            )
        for name, box in entity_boxes.items():
            mean, different = measure(real, ours, box)
            rows.append(
                {"frame": stem, "region": name, "mean_diff_percent": round(mean, 2),
                 "pixels_different_percent": round(different, 2), "focus": True}
            )
        if stem.startswith("screen_pause") or stem.startswith("screen_options") or stem.startswith("screen_chat_options") \
                or stem.startswith(("screen_language", "screen_controls", "screen_keybinds")):
            fitted, (r0, k) = fit_vignette(real, ours)
            for name in ("menu frame", "menu title", "menu title baseline", "menu list", "menu footer", "pause title", "pause title baseline", "pause buttons"):
                mean, different = measure(real, fitted, REGIONS[name])
                rows.append(
                    {"frame": stem, "region": name + " (vignette fitted)", "mean_diff_percent": round(mean, 2),
                     "pixels_different_percent": round(different, 2), "focus": name in focus}
                )
            print(f"{stem}: fitted vignette ratio {r0:.3f} {k:+.3f} (tx^2+ty^2)", file=sys.stderr)
        side_by_side(real, ours, out / "side" / f"{stem}.png")

    if not rows:
        sys.exit("nothing to compare: need frames of the same name in the real and ours folders")
    (out / "report.json").write_text(json.dumps(rows, indent=1))
    print(f"{'frame':44} {'region':15} {'mean diff %':>11} {'pixels off %':>12}")
    for r in rows:
        if r["focus"] or r["region"] == "whole frame":
            mark = "" if r["focus"] else "  (whole)"
            print(f"{r['frame']:44} {r['region']:15} {r['mean_diff_percent']:11.2f} {r['pixels_different_percent']:12.2f}{mark}")
    print(f"\nside by side (real | ours | difference x4): {out / 'side'}")
    print(f"all regions: {out / 'report.json'}")


if __name__ == "__main__":
    main()
