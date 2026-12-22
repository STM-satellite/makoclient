#!/usr/bin/env python3
"""Cuts the real client's per-position answers out of `block-probe.json` (written by the 1.21.11
oracle for the `1.21.11-entity-use-probe` scenario) into the record `block_probe_1211.rs` reads.

    python3 -I tools/gen-block-probe.py <block-probe.json>
"""
import json
import re
import struct
import sys
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "crates/mako-difftest/traces/1.21.11-block-probe"


def stone_index(quads):
    """Where in stone's blockstate list the drawn model is, from how its top face is turned."""
    up = next(q for q in quads.split("|") if q.startswith("up "))
    u0, u1, v0, v1 = map(float, re.search(r"sprite:minecraft:block/stone (\S+) (\S+) (\S+) (\S+)", up).groups())
    packed = int(re.search(r"packedUV0=(\d+)", up).group(1))
    u, v = (struct.unpack("f", struct.pack("I", half))[0] for half in (packed >> 32, packed & 0xFFFFFFFF))
    return {(0, 0): 0, (1, 0): 1, (1, 1): 2, (0, 1): 3}[round((u - u0) / (u1 - u0)), round((v - v0) / (v1 - v0))]


def main():
    probe = json.loads(Path(sys.argv[1]).read_text())
    lines = []
    for seed in probe["seeds"]:
        lines.append("seed " + seed)
    for name, values in sorted(probe["offsets"].items()):
        lines.append(f"offset {name} " + ",".join(v.replace(" ", ":") for v in values))
    for name, model in sorted(probe["variants"].items()):
        picks = model["picks"]
        if name == "stone":
            picks = [stone_index(model["quads"][p]) for p in picks]
        lines.append(f"picks {name} {len(model['quads'])} " + " ".join(map(str, picks)))
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "position.txt").write_text("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
