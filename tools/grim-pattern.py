#!/usr/bin/env python3
"""Says whether every Grim flag of one 1.8.9 player starts with one of two proven Grim gaps.

Exit 0: all of them do, and why is printed. Exit 1: something else flagged.
The patterns and their proof: docs/anticheat-testing.md, "Flags that come and go".
"""
import argparse
import re
import sys

FLAG = re.compile(r"^\[(\d\d):(\d\d):(\d\d)\] \[[^\]]*\]: .*? (\w+) failed (\w+) \(x\d+\) *([0-9.]*)")
TRACE = re.compile(r"T(\d\d):(\d\d):(\d\d)Z .*tick trace (\d+) (.*)")
TICK = re.compile(r"^input .* pos \S+ (\S+) \S+ motion .* sent \S+ \S+ (\w+)")

SPRINT_GAP = 0.0294
DRAGS = {"water": 0.8, "air": 0.98}
TOLERANCE = 2e-6
LARGEST = 0.06


def seconds(h, m, s):
    return int(h) * 3600 + int(m) * 60 + int(s)


def triggers(lines):
    resets, velocities = [], []
    previous_y = sent_y = None
    skipped = False
    velocity_due = None
    for line in lines:
        found = TRACE.search(line)
        if not found:
            continue
        at, text = seconds(*found.group(1, 2, 3)), found.group(5)
        if text.startswith("recv SprintFlag(false)"):
            resets.append(at)
        elif text.startswith("recv SetMotion"):
            velocity_due = at
        elif tick := TICK.match(text):
            y, has_position = float(tick.group(1)), tick.group(2) in ("Position", "PositionLook")
            if velocity_due is not None and skipped and sent_y is not None and previous_y != sent_y:
                velocities.append((velocity_due, abs(previous_y - sent_y)))
            velocity_due = None
            previous_y, skipped = y, not has_position
            if has_position:
                sent_y = y
    return resets, velocities


def explain(at, offset, resets, velocities):
    for when, unsent in velocities:
        for name, drag in DRAGS.items():
            if when <= at <= when + 1 and abs(unsent * drag - offset) <= TOLERANCE:
                return f"knockback right after an unsent tick: {unsent:.6f} up or down x {name} drag {drag}"
    if abs(offset - SPRINT_GAP) <= TOLERANCE and any(when <= at <= when + 1 for when in resets):
        return "sprint speed against walk speed right after the server cleared the sprint flag"
    return None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--player", required=True)
    parser.add_argument("--trace", required=True, help="client log of that player with tick trace")
    parser.add_argument("--grim", required=True, help="server log lines of this scenario")
    args = parser.parse_args()
    with open(args.trace, errors="replace") as trace:
        resets, velocities = triggers(trace)
    flags = []
    with open(args.grim, errors="replace") as grim:
        for line in grim:
            found = FLAG.match(line)
            if found and found.group(4) == args.player:
                offset = float(found.group(6)) if found.group(6) else None
                flags.append((seconds(*found.group(1, 2, 3)), found.group(5), offset))
    if not flags:
        sys.exit(1)
    last_at, last_offset = None, 0.0
    for at, check, offset in flags:
        if check != "Simulation" or offset is None or offset > LARGEST:
            print(f"{args.player}: not a known pattern: {check} {offset}")
            sys.exit(1)
        carried = last_at is not None and at - last_at <= 1 and offset <= last_offset + SPRINT_GAP
        why = explain(at, offset, resets, velocities)
        if why:
            print(f"{args.player}: offset {offset:.6f}: {why}")
        elif not carried:
            print(f"{args.player}: not a known pattern: offset {offset:.6f} starts a burst of its own")
            sys.exit(1)
        last_at, last_offset = at, offset


if __name__ == "__main__":
    main()
