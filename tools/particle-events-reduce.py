#!/usr/bin/env python3
"""Reduces oracle particle traces to what each level event, entity event or explosion made.

usage: particle-events-reduce.py SCENARIO_DIR TRACE_DIR... -o fixture.json

For every event of a scenario the particles born in the three ticks after it are grouped by
class: how many, and the ranges of their place (relative to the event's block or entity),
velocity, lifetime and half size at birth. A later trace directory wins over an earlier one.
"""
import json
import os
import re
import sys

WINDOW = 3
SUMMON = re.compile(r'summon minecraft:(\w+) (\S+) (\S+) (\S+) .*Tags:\["(\w+)"\]')


def block_at(scenario, pos):
    found = "minecraft:air"
    for box in scenario.get("blocks", []):
        lo = [min(a, b) for a, b in zip(box["from"], box["to"])]
        hi = [max(a, b) for a, b in zip(box["from"], box["to"])]
        if all(l <= p <= h for l, p, h in zip(lo, pos, hi)):
            found = box["state"]
    return found


def events_of(scenario):
    mobs = {}
    for event in scenario.get("events", []):
        for command in event.get("commands", []):
            match = SUMMON.search(command)
            if match:
                kind, x, y, z, tag = match.groups()
                mobs[tag] = (kind, [float(x), float(y), float(z)])
        if "level_event" in event:
            spec = event["level_event"]
            yield event["tick"], {
                "level_event": spec["type"],
                "data": spec.get("data", 0),
                "block": block_at(scenario, spec["pos"]),
            }, spec["pos"]
        if "entity_event" in event:
            spec = event["entity_event"]
            if spec.get("tag") in mobs:
                kind, at = mobs[spec["tag"]]
                yield event["tick"], {"status": spec["status"], "entity": kind}, at


def born(trace):
    seen = set()
    out = []
    for state in trace["ticks"]:
        for particle in state.get("particles") or []:
            if particle["uid"] not in seen:
                seen.add(particle["uid"])
                out.append((state["tick"], particle))
    return out


def span(values):
    return [round(min(values), 4), round(max(values), 4)]


def group(particles, origin):
    out = {"n": len(particles)}
    for name, axis, base in (("x", "x", origin[0]), ("y", "y", origin[1]), ("z", "z", origin[2]),
                             ("xd", "xd", 0), ("yd", "yd", 0), ("zd", "zd", 0),
                             ("life", "lifetime", 0), ("size", "quadSize", 0)):
        out[name] = span([p.get(axis, 0) - base for p in particles])
    return out


def main(args):
    out_path = args[args.index("-o") + 1]
    dirs = args[: args.index("-o")]
    scenario_dir, trace_dirs = dirs[0], dirs[1:]
    fixture = {}
    for file in sorted(os.listdir(scenario_dir)):
        traces = [os.path.join(d, file) for d in trace_dirs if os.path.exists(os.path.join(d, file))]
        if not file.endswith(".json") or not traces:
            continue
        with open(os.path.join(scenario_dir, file)) as handle:
            scenario = json.load(handle)
        with open(traces[-1]) as handle:
            particles = born(json.load(handle))
        rows = []
        for tick, event, origin in events_of(scenario):
            classes = {}
            for at, particle in particles:
                if tick < at <= tick + WINDOW:
                    classes.setdefault(particle["class"].rsplit(".", 1)[-1], []).append(particle)
            event["tick"] = tick
            event["made"] = {name: group(made, origin) for name, made in sorted(classes.items())}
            rows.append(event)
        if rows:
            fixture[file[:-5]] = rows
    with open(out_path, "w") as handle:
        json.dump(fixture, handle, indent=1, sort_keys=True)
        handle.write("\n")


if __name__ == "__main__":
    main(sys.argv[1:])
