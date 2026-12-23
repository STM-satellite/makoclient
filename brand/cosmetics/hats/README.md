# Hats

The first model cosmetics. Each folder is one hat in the form the cosmetic catalog takes:

| File | What it is |
| --- | --- |
| `geometry.json` | Bedrock geometry (`minecraft:geometry`, format 1.12.0), the file Blockbench exports |
| `texture.png` | The texture, at most 64 × 64, the same size as `texture_width` × `texture_height` in the geometry |
| `item.json` | Catalog entry: `item`, `label`, `hint`, `locked`, `about`, `order`, `category` (`hat`), `attach` (`head`), `tags`, `source`, `price_coins`, optional `over_armour` |
| `preview.png` | The hat alone (three-quarter view from above, and another angle) and on a plain head (three-quarter and side), rendered by `make_hats.py` |

| Hat | Item id | Cubes | Texture | Price (coins) |
| --- | --- | --- | --- | --- |
| Shark Fin Beanie (Mako blue, white teeth, stepped fin) | `hat_shark_beanie` | 8 | 64 × 64 | 700 |
| Gold Crown (ruby and sapphires) | `hat_gold_crown` | 18 | 64 × 64 | 900 |
| Top Hat (blue band, gold buckle) | `hat_top_hat` | 13 | 64 × 64 | 600 |
| Halo (floating ring) | `hat_halo` | 16 | 64 × 64 | 800 |
| Pirate Tricorn (gold trim, skull) | `hat_tricorn` | 14 | 64 × 64 | 700 |
| Cozy Winter Hat (ear flaps, pompom) | `hat_winter` | 14 | 64 × 64 | 500 |

All six are our own designs. The prices are placeholders for the founder to change in `item.json`. Nothing here is uploaded: publishing is a separate step (`tools\publish-cosmetics.ps1 brand\cosmetics\hats\hat_halo -DryRun`, then without `-DryRun`).

`py -I brand/cosmetics/hats/make_hats.py` rebuilds every file (needs Pillow).

## Making a hat in Blockbench

1. New model, format **Bedrock Entity**, format version 1.12 or newer. Use a 64 × 64 texture; boxes of the same size can share one texture region.
2. Build on the standard player: the head cube sits at y 24 to 32, the model faces north (-z). A hat is a bone with a few cubes around and above the head. The head goes into the hat: start it at about y 29, just above the eyes (y 27 to 28), and make it wider than the head, so it does not sit on top. Put cubes that wrap the head at least 0.6 outside it (`inflate`), so they do not share a plane with the skin's hat layer (0.5).
3. Paint the texture. Cube faces may use box UV or per-face UV; every face must stay inside the texture.
4. Export the Bedrock geometry as `geometry.json`, save the texture as `texture.png`, and add `item.json` (copy one from this folder).
5. Check it: `tools\publish-cosmetics.ps1 <folder> -DryRun`. The game checks the same limits again when it loads the item.

Limits: geometry file 256 KiB, 64 bones, 256 cubes, bones nested at most 8 deep, texture at most 64 × 64, coordinates within 512. A file that breaks a limit drops only its own item.

`attach` is one of `head`, `body`, `back`, `left_shoulder`, `right_shoulder`, `waist`, `feet`. The model follows that part of the player (head turn, sneaking, arm and leg swing, sleeping, riding). Coordinates are those of the standard player, so a shoulder pad is modelled at the shoulder, not at the origin. `feet` cubes go to the left or right leg by the side they are on. A `head` item replaces the helmet: the helmet is not drawn (the player can turn this off, then the helmet is drawn and the item hidden). A chestplate hides a `body` item and boots a `feet` item. An item whose `item.json` sets `"over_armour": true` is drawn together with the armour.

## Animation

A geometry file may carry `"mako_animation"` next to `"minecraft:geometry"`. Blockbench does not keep it on export, so add it by hand afterwards. Everything is optional; values outside the range are clamped.

| Key | Meaning | Range |
| --- | --- | --- |
| `loop_seconds` | Length of the loop, 8 if missing | 1 to 60 |
| `bob`, `bob_cycles` | Float up and down, in pixels | 0 to 4 |
| `turns` | Whole turns around the vertical axis in one loop | -4 to 4 |
| `tilt`, `tilt_cycles` | Sway, in degrees | 0 to 20 |
| `glow`, `glow_cycles` | Full brightness with an aura; the number is how deep the pulse goes | 0 to 0.5 |
| `sparkles`, `sparkle_cycles` | Small sparks rising from the middle of the model | 0 to 16 |

`_cycles` is how often the part repeats in one loop (at most twice a second). The halo (`hat_halo`) has a built-in animation in the client.

Rotations on bones and cubes are read in the Bedrock way (degrees, about the pivot, bones nest through `parent`). These six hats use none; check a rotated cube in the game before relying on it.
