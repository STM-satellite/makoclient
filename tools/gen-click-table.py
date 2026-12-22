#!/usr/bin/env python3
"""Turns what the real client did on a right click on every block (`block-use-probe.json`, written
by the 1.21.11 oracle for the `1.21.11-block-use-probe` scenario) into the client's table of the
clicks the block or the held item takes, so nothing is placed. `block-probe.json` names the states.

    python3 -I tools/gen-click-table.py <block-use-probe.json> <block-probe.json>
"""
import json
import re
import sys
from pathlib import Path

sys.path.append(str(Path(__file__).resolve().parent))
from gen_table_common import by_property  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
TABLE = ROOT / "crates/mako-physics-v774/data/clicks.txt"
SAMPLE = ROOT / "crates/mako-difftest/traces/1.21.11-block-probe/clicks.txt"
SAMPLE_EVERY = 997
# S: the client swings. C: consumed. V: the server swings.
TAKEN = {"S": "S", "C": "C", "SS": "V"}


def codes(line, count):
    state, face, common, rest = line.split("|", 3)
    out = [common] * count
    for part in rest.split(";"):
        if part:
            code, indices = part.split(" ")
            for index in indices.split(","):
                out[int(index)] = code
    return int(state), face, out


def ranges(indices):
    out, start = [], None
    for at, index in enumerate(indices):
        start = index if start is None else start
        if at + 1 == len(indices) or indices[at + 1] != index + 1:
            out.append(str(start) if start == index else f"{start}-{index}")
            start = None
    return ",".join(out)


def main():
    use = json.loads(Path(sys.argv[1]).read_text())
    probe = json.loads(Path(sys.argv[2]).read_text())
    items, few = use["items"], use["few"]
    names, props, replaceable = {}, {}, {}
    for line in probe["states"]:
        state, _, _, _, replace, text = line.split(" ", 5)
        name, text = re.match(r"Block\{minecraft:([a-z0-9_]+)\}(?:\[(.*)\])?$", text).groups()
        names[int(state)] = name
        props[int(state)] = dict(p.split("=") for p in text.split(",")) if text else {}
        replaceable[int(state)] = replace == "1"

    def taken(state, item, code):
        match = re.match(r"(SS|S|C)(?:t(\d+))?$", code)
        if not match:
            return ""
        kind, after = match.groups()
        if after is not None:
            name, new = names[state], names[int(after)]
            placed = replaceable[state] and new != name
            merged = item == name and new == name and (name == "snow" or name.endswith("_slab"))
            if placed or merged:
                return ""
        return TAKEN[kind]

    defaults = {}
    for line in use["blocks"]:
        state, face, row = codes(line, len(items))
        if face == "north":
            defaults[names[state]] = (state, [taken(state, items[i], c) for i, c in enumerate(row)])

    few_index = [items.index(name) if name else 0 for name in few]
    stick = few.index("stick")
    by_state = {}
    for line in use["states"]:
        state, _, row = codes(line, len(few))
        by_state[state] = [taken(state, few[i], c) for i, c in enumerate(row)]

    maps, per_block = {}, {}
    for state, row in sorted(by_state.items()):
        name = names[state]
        base_state, base = defaults[name]
        first = by_state[base_state]
        full = list(base)
        # An item outside the few follows the stick where the stick's answer changed.
        if row[stick] != first[stick]:
            full = [row[stick] if kind == first[stick] else kind for kind in full]
        for at, index in enumerate(few_index):
            if row[at] != first[at]:
                full[index] = row[at]
        described = " ".join(
            f"{kind}{ranges([i for i, k in enumerate(full) if k == kind])}"
            for kind in "SCV"
            if kind in full
        )
        number = maps.setdefault(described, len(maps))
        per_block.setdefault(name, []).append((props[state], number))

    lines = [" ".join(name or "-" for name in items)]
    lines += [f"={described}" for described in maps]
    for name, states in sorted(per_block.items()):
        described, picked = by_property(states)
        lines.append(f"{name}|{described}|{' '.join(map(str, picked))}")
    TABLE.write_text("\n".join(lines) + "\n")

    sample = []
    for state in sorted(by_state)[::SAMPLE_EVERY]:
        for at, item in enumerate(few):
            described = ",".join(f"{k}={v}" for k, v in sorted(props[state].items()))
            sample.append(f"{names[state]}|{described}|{item or '-'}|{by_state[state][at]}")
    SAMPLE.write_text("\n".join(sample) + "\n")
    print(len(per_block), "blocks,", len(maps), "maps,", len(sample), "sampled clicks")


if __name__ == "__main__":
    main()
