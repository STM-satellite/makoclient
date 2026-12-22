#!/usr/bin/env python3
"""Turn an oracle trace's entity move packets into a harness replay scenario.

usage: trace-replay.py <oracle scenario.json> <oracle trace.json> <out.json> [offset]

The first entity added in the trace is summoned (far away) during a warm-up so its textures
load, put at its spawn position when the trace saw it appear, then driven with `rawmove` events
(the server's own relative-move packets, so our smoothing runs once like the real client's).
Event tick = trace tick + offset (default 150); the screenshot steps are copied from the oracle
scenario, so frame `tNN` lines up with the real client's frame `tNN`.
"""
import json, struct, sys

def varint(b, i):
    v = s = 0
    while True:
        c = b[i]; i += 1
        v |= (c & 0x7F) << s; s += 7
        if not c & 0x80: return v, i

scen = json.load(open(sys.argv[1])); trace = json.load(open(sys.argv[2]))
out_path = sys.argv[3]; off = int(sys.argv[4]) if len(sys.argv) > 4 else 150
import re
summon = next(c for e in scen["events"] for c in e["commands"] if c.startswith("summon"))
summon = re.sub(r"Motion:\[[^\]]*\],?", "", summon)
parts = summon.split()
spawn = [float(parts[2]), float(parts[3]), float(parts[4])]
events = {}
def add(tick, cmd): events.setdefault(tick, []).append(cmd)
first_id = None; spawn_tick = None
for t in trace["ticks"]:
    for p in t.get("packets") or []:
        w = bytes.fromhex(p.get("wire", ""))
        if p["type"] == "recv_add_entity" and first_id is None:
            first_id, i = varint(w, 0); spawn_tick = t["tick"]
            # The oracle's flat world lies below the scenario's: the kind's varint, then x y z.
            _, i = varint(w, i + 16)
            lift = spawn[1] - struct.unpack(">d", w[i + 8:i + 16])[0]
        elif p["type"] == "recv_move_entity" and first_id is not None:
            eid, i = varint(w, 0)
            if eid != first_id: continue
            dx, dy, dz = struct.unpack(">hhh", w[i:i + 6]); i += 6
            if p["class"] == "PosRot":
                yaw, pitch = struct.unpack(">bb", w[i:i + 2])
                add(t["tick"] + off, f"rawmove 0 {dx} {dy} {dz} {yaw} {pitch}")
            elif p["class"] == "Pos":
                add(t["tick"] + off, f"rawmove 0 {dx} {dy} {dz}")
        elif p["type"] == "recv_entity_position_sync" and first_id is not None:
            eid, i = varint(w, 0)
            if eid != first_id: continue
            x, y, z = struct.unpack(">ddd", w[i:i + 24])
            yaw, pitch = struct.unpack(">ff", w[i + 48:i + 56])
            add(t["tick"] + off, f"move 0 {round(x, 6)} {round(y + lift, 6)} {round(z, 6)} {round(yaw, 3)} {round(pitch, 3)}")
        elif p["type"].startswith("recv_") and "entity" in p["type"] and p["type"] not in ("recv_set_entity_data", "recv_add_entity"):
            print("unhandled", t["tick"], p["type"], p.get("class"), file=sys.stderr)
sp = spawn_tick + off
m = re.search(r"Rotation:\[([-\d.]+)f", summon)
yaw = (float(m.group(1)) + 180) % 360 - 180 if m else 0.0
add(0, summon)
add(sp - 14, f"move 0 {spawn[0]} {spawn[1]} {spawn[2] + 300} {yaw} 0")
add(sp - 1, f"move 0 {spawn[0]} {spawn[1]} {spawn[2]} {yaw} 0")
evs = [{"tick": k, "commands": v} for k, v in sorted(events.items())]
evs[0]["commands"] = ["time set noon", "tp @e[type=!minecraft:player] 0 -60 0"] + evs[0]["commands"]
steps = scen["steps"]
o = {k: v for k, v in scen.items() if k not in ("events", "steps", "remote_motion")}
o["harness_tick_clock"] = True
o["events"] = evs
o["steps"] = [dict(steps[0], ticks=off + steps[0]["ticks"])] + steps[1:]
json.dump(o, open(out_path, "w"), indent=1)
