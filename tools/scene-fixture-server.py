#!/usr/bin/env python3
"""Offline 1.8.9 server that builds a screenshot scenario's world, for our side of the comparison.

It reads a scenario from `crates/mako-difftest/scenarios/1.8.9-shots` (blocks, start pose, time,
weather), sends the chunks (sky light 15 and block light 0, except the cells of "light_probe"), the time of day, the weather
and the start position, and then only keeps the connection open.

    python3 tools/scene-fixture-server.py PORT scenario.json
    mako-client --connect 127.0.0.1:PORT --capture out.png --capture-after 120
"""
import importlib.util
import json
import os
import socket
import struct
import sys
import threading
import time

here = os.path.dirname(os.path.abspath(__file__))
port = int(sys.argv[1])
scenario = json.load(open(sys.argv[2]))
sys.argv = [sys.argv[0], str(port)]
spec = importlib.util.spec_from_file_location("fixture", os.path.join(here, "ui-fixture-server.py"))
fx = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fx)
frame, varint = fx.frame, fx.varint
RADIUS = 5


def world_blocks():
    blocks = {}
    # Signs are placed after the boxes, as the real client's oracle does.
    for sign in scenario.get("signs", []):
        blocks[(sign["x"], sign["y"], sign["z"])] = (sign["id"] << 4) | sign["meta"]
    for box in scenario["blocks"]:
        (x0, y0, z0), (x1, y1, z1) = box["from"], box["to"]
        for x in range(min(x0, x1), max(x0, x1) + 1):
            for y in range(min(y0, y1), max(y0, y1) + 1):
                for z in range(min(z0, z1), max(z0, z1) + 1):
                    blocks[(x, y, z)] = (box["id"] << 4) | box["meta"]
    return blocks


# Biome of every column: the SCENE_BIOME environment variable, plains (1) when absent.
BIOME = int(os.environ.get("SCENE_BIOME", "1"))


def probed_light():
    """Sky and block light the real client held in the scenario's "light_probe" cells."""
    path = os.environ.get("SCENE_STATE", "")
    if not path or "light_probe" not in scenario:
        return {}
    with open(path) as trace:
        light = [tick["light"] for tick in json.load(trace)["ticks"] if "light" in tick][-1]
    return {tuple(at): pair for at, pair in zip(scenario["light_probe"], light)}


LIGHT = probed_light()


def light_nibbles(cx, sy, cz, kind, default):
    out = bytearray([default * 0x11]) * 2048
    for (x, y, z), pair in LIGHT.items():
        if (x >> 4, y >> 4, z >> 4) == (cx, sy, cz):
            index = ((y & 15) * 16 + (z & 15)) * 16 + (x & 15)
            shift = (index & 1) * 4
            out[index >> 1] = (out[index >> 1] & ~(15 << shift) & 255) | (pair[kind] << shift)
    return bytes(out)


def chunk(cx, cz, blocks):
    sections = {}
    for (x, y, z), state in blocks.items():
        if x >> 4 == cx and z >> 4 == cz:
            sections.setdefault(y >> 4, bytearray(8192))
            index = (((y & 15) * 16 + (z & 15)) * 16 + (x & 15)) * 2
            struct.pack_into("<H", sections[y >> 4], index, state)
    mask = 0
    data = b""
    for sy in sorted(sections):
        mask |= 1 << sy
        data += bytes(sections[sy])
    data += b"".join(light_nibbles(cx, sy, cz, 1, 0) for sy in sorted(sections))
    data += b"".join(light_nibbles(cx, sy, cz, 0, 15) for sy in sorted(sections))
    data += bytes([BIOME]) * 256
    return frame(0x21, struct.pack(">ii?H", cx, cz, True, mask) + varint(len(data)) + data)


def serve(sock):
    handshake = fx.read_frame(sock)
    if handshake[-1] != 2:
        return
    fx.read_frame(sock)
    sock.sendall(frame(0x02, fx.string("00000000-0000-3000-8000-000000000001") + fx.string("MakoDev")))
    sock.sendall(fx.join_game())
    time_of_day = scenario.get("time", 6000)
    sock.sendall(frame(0x03, struct.pack(">qq", 0, -time_of_day)))
    sock.sendall(frame(0x05, struct.pack(">q", 0)))
    start = scenario["start"]
    sock.sendall(fx.position_look(start["x"], start["y"], start["z"], start["yaw"], start["pitch"]))
    blocks = world_blocks()
    for cx in range(-RADIUS, RADIUS + 1):
        for cz in range(-RADIUS, RADIUS + 1):
            sock.sendall(chunk(cx, cz, blocks))
    for sign in scenario.get("signs", []):
        x, y, z = sign["x"], sign["y"], sign["z"]
        position = struct.pack(">Q", ((x & 0x3FFFFFF) << 38) | ((y & 0xFFF) << 26) | (z & 0x3FFFFFF))
        body = position + b"".join(
            fx.string(json.dumps({"text": line}, ensure_ascii=False)) for line in sign["lines"]
        )
        sock.sendall(frame(0x33, body))
    weather = scenario.get("weather", "clear")
    if weather != "clear":
        sock.sendall(frame(0x2B, struct.pack(">Bf", 2, 0.0)))
        sock.sendall(frame(0x2B, struct.pack(">Bf", 7, 1.0)))
        if weather == "thunder":
            sock.sendall(frame(0x2B, struct.pack(">Bf", 8, 1.0)))
    stop = threading.Event()

    def drain():
        try:
            while not stop.is_set():
                fx.read_frame(sock)
        except (ConnectionError, OSError):
            stop.set()

    threading.Thread(target=drain, daemon=True).start()
    while not stop.is_set():
        time.sleep(0.5)


def main():
    listener = socket.socket()
    listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    listener.bind(("127.0.0.1", port))
    listener.listen(1)
    conn, _ = listener.accept()
    try:
        serve(conn)
    except (ConnectionError, OSError) as error:
        print(f"connection ended: {error}", flush=True)
    finally:
        conn.close()


if __name__ == "__main__":
    main()
