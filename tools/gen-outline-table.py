#!/usr/bin/env python3
"""Turns the real client's outline shape of every block state (`block-probe.json`, written by the
1.21.11 oracle for the `1.21.11-entity-use-probe` scenario) into the client's tables of outlines and of the faces
that hold another block, and a sample record for `outlines_1211.rs`.

    python3 -I tools/gen-outline-table.py <block-probe.json>
"""
import json
import re
import sys
from pathlib import Path

sys.path.append(str(Path(__file__).resolve().parent))
from gen_table_common import by_property  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
TABLE = ROOT / "crates/mako-physics-v774/data/outlines.txt"
STURDY = ROOT / "crates/mako-physics-v774/data/sturdy-faces.txt"
SAMPLE = ROOT / "crates/mako-difftest/traces/1.21.11-block-probe/outlines.txt"
SAMPLE_EVERY = 17


def boxes(shape, offsets_blocks):
    parsed = [[float(v) for v in box.split(",")] for box in shape.split(";")[:-1]]
    back = [0.0, 0.0, 0.0]
    if offsets_blocks and parsed:
        # The probe took the block's offset off the shape. A shape that is now off centre by a
        # quarter never had it: grasses, roots and tall plants keep their outline still.
        centre = (min(b[0] for b in parsed) + max(b[3] for b in parsed)) / 2
        if abs(centre - 0.75) < 1e-6:
            down = min(b[1] for b in parsed) if min(b[1] for b in parsed) <= 0.2 + 1e-6 else 0.0
            if offsets_blocks == "hanging_roots":
                down = 0.0
            back = [0.25, down, 0.25]
    return ";".join(
        ",".join(f"{round(v - back[i % 3], 9):g}" for i, v in enumerate(box)) for box in parsed
    )


def main():
    probe = json.loads(Path(sys.argv[1]).read_text())
    offsets = {name.removeprefix("minecraft:") for name in probe["offsets"]}
    shapes, seen_shapes = [], {}
    blocks, sturdy, ids = {}, {}, {}
    for line in probe["states"]:
        state, shape, faces, _, _, text = line.split(" ", 5)
        name, props = re.match(r"Block\{minecraft:([a-z0-9_]+)\}(?:\[(.*)\])?$", text).groups()
        props = dict(p.split("=") for p in props.split(",")) if props else {}
        fixed = boxes(probe["shapes"][int(shape)], name if name in offsets else None)
        shape = seen_shapes.setdefault(fixed, len(seen_shapes))
        if shape == len(shapes):
            shapes.append(fixed)
        blocks.setdefault(name, []).append((props, shape))
        sturdy.setdefault(name, []).append((props, int(faces)))
        ids[int(state)] = (name, props, int(shape))

    used, lines = {}, []
    for name, states in sorted(blocks.items()):
        described, picked = by_property(states)
        picked = [used.setdefault(shapes[s], len(used)) for s in picked]
        lines.append(f"{name}|{described}|{' '.join(map(str, picked))}")
    faces = []
    for name, states in sorted(sturdy.items()):
        described, picked = by_property(states)
        faces.append(f"{name}|{described}|{' '.join(map(str, picked))}")
    STURDY.write_text("\n".join(faces) + "\n")

    header = [f"={shape}" for shape in used]
    TABLE.parent.mkdir(parents=True, exist_ok=True)
    TABLE.write_text("\n".join(header + lines) + "\n")

    sample = []
    for state in sorted(ids)[::SAMPLE_EVERY]:
        name, props, shape = ids[state]
        described = ",".join(f"{k}={v}" for k, v in sorted(props.items()))
        sample.append(f"{name}|{described}|{shapes[shape]}")
    SAMPLE.parent.mkdir(parents=True, exist_ok=True)
    SAMPLE.write_text("\n".join(sample) + "\n")
    print(len(lines), "blocks,", len(used), "shapes,", len(sample), "sampled states")


if __name__ == "__main__":
    main()
