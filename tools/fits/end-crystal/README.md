# End crystal fits

The scripts that fitted the numbers in `crates/mako-render/src/v774/end_crystal.rs` to frames of the
real 1.21.11 client. They are a record to continue from, not maintained tools. They need numpy and
Pillow and are run from this folder.

Inputs, none of which belong in the repository:

- `spin/000.png` to `059.png`: the 60 frames of `1.21.11-shots-refit/10_spin` in order (ages 22, 24,
  ... 140), from the artifact of oracle run 51048237972.
- `beam/00.png` to `11.png`: the frames of `1.21.11-shots-refit/21_long` in order, same run, and
  `beam/ages.txt` holding `22 23 24 25 28 31 34 40 46 60 90 120`.
- `end_crystal.png` and `beam/end_crystal_beam.png`: the two entity textures from your own game jar.

| Script | Fits | Its output |
|---|---|---|
| `outer.py` | the outer cube's orientation, height and size from silhouettes | `outer.log`, `outer.json` |
| `light.py` | the light on the faces, which `inner.py` needs | `light.npy` |
| `inner.py` | the inner cube and the core | `inner.log`, `inner.json` |
| `core2.py` | the core's size | `core.log`, `core.json` |
| `beamfit.py` | the beam's shape, then sides, texture length, turn and scroll from one frame | `beam.log` |
| `refine.py`, `refine2.py` | the side count again, three frames at once | `refine.log`, `refine2.log` |

`refine2.py` was stopped by hand after 6, 8, 10, 12 and 16 sides; 8 was clearly ahead (overlap 0.790,
next best 0.725), and 14, 24 and 32 were not run. A single frame (`beamfit.py`) could not tell the
side counts apart (0.48 to 0.50 for 8 to 16). Run `outer.py` first. `inner.py` found nothing until the faces' light was
fitted first, and a plain brightness threshold could not mask the sky because of the vignette.
