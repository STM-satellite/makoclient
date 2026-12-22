#!/usr/bin/env python3
"""Packs an oracle run of the `1.21.11-relight-dimension` scenarios (the chunk packets the real
client got, and the block states and light it held in each box after every step) into the text
records `relight_1211.rs` replays.

    python3 -I tools/gen-relight-fixture.py <artifact dir>
"""
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCENARIOS = ROOT / "crates/mako-difftest/scenarios/1.21.11-relight-dimension"
OUT = ROOT / "crates/mako-difftest/traces/1.21.11-relight"


def runs(values):
    out, start = [], 0
    for end in range(1, len(values) + 1):
        if end == len(values) or values[end] != values[start]:
            out.append(f"{values[start]}*{end - start}")
            start = end
    return ",".join(out)


def main():
    artifact = Path(sys.argv[1])
    OUT.mkdir(parents=True, exist_ok=True)
    for file in sorted(SCENARIOS.glob("*.json")):
        scenario = json.loads(file.read_text())
        trace = json.loads((artifact / f"{scenario['name']}.json").read_text())
        lines = []
        for packet in trace["light_wire"]:
            if packet["type"] == "chunk":
                lines.append("chunk 2c" + packet["wire"])
        for step in scenario["steps"]:
            name = step["screenshot"]
            state = json.loads((artifact / "screenshots" / f"{scenario['name']}-{name}.state.json").read_text())
            lines.append(f"step {name}")
            for box in state["light_boxes"]:
                lines.append("box " + " ".join(map(str, box["box"])))
                lines.append("states " + runs(box["states"]))
                lines.append("sky " + runs([int(c, 16) for c in box["sky"]]))
                lines.append("block " + runs([int(c, 16) for c in box["block"]]))
        (OUT / f"{scenario['name']}.txt").write_text("\n".join(lines) + "\n")
        print(scenario["name"], len(lines), "lines")


if __name__ == "__main__":
    main()
