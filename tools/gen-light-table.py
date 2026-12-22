#!/usr/bin/env python3
"""Turns what the real client's light engine asks of every block state (`light-states.json`,
written by the 1.21.11 oracle for the `1.21.11-relight-dimension` scenarios) into the client's
table in `crates/mako-world-v774/data/light.txt`.

    python3 -I tools/gen-light-table.py <light-states.json>

Lines: `S` a face shape as sixteen rows of sixteen bits, `P` emission, dampening and the face
shapes in the order down, up, north, south, west, east, `R` a count of consecutive states and
their profile.
"""
import json
import sys
from pathlib import Path

TABLE = Path(__file__).resolve().parent.parent / "crates/mako-world-v774/data/light.txt"
# The two axes a face spans, per direction.
PLANES = [(0, 2), (0, 2), (0, 1), (0, 1), (2, 1), (2, 1)]


def mask(shape, direction):
    rows = [0] * 16
    u, v = PLANES[direction]
    for box in shape.split(";")[:-1]:
        values = [float(x) for x in box.split(",")]
        for row in range(round(values[v] * 16), round(values[v + 3] * 16)):
            for column in range(round(values[u] * 16), round(values[u + 3] * 16)):
                rows[row] |= 1 << column
    return "".join(f"{row:04x}" for row in rows)


def main():
    probe = json.loads(Path(sys.argv[1]).read_text())
    shapes = {"0" * 64: 0}
    profiles = {}
    states = []
    for expected, line in enumerate(probe["states"]):
        state, emission, dampening, _, *faces = (int(x) for x in line.split())
        assert state == expected, "states must be dense"
        picked = tuple(
            shapes.setdefault(mask(probe["shapes"][face], direction), len(shapes))
            for direction, face in enumerate(faces)
        )
        states.append(profiles.setdefault((emission, dampening, *picked), len(profiles)))
    assert len(profiles) <= 256 and len(shapes) <= 256
    lines = [f"S {shape}" for shape in shapes]
    lines += ["P " + " ".join(map(str, profile)) for profile in profiles]
    start = 0
    for end in range(1, len(states) + 1):
        if end == len(states) or states[end] != states[start]:
            lines.append(f"R {end - start} {states[start]}")
            start = end
    TABLE.parent.mkdir(parents=True, exist_ok=True)
    TABLE.write_text("\n".join(lines) + "\n")
    print(f"{len(states)} states, {len(profiles)} profiles, {len(shapes)} shapes")


if __name__ == "__main__":
    main()
