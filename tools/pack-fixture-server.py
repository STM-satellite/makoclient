#!/usr/bin/env python3
"""Offline-mode 1.21.11 (protocol 774) server that only does login and configuration and pushes
a server resource pack that it serves itself. The real client (oracle-1211 in pack-server mode)
or our client connects once per scenario; the server logs every packet the client sends.

    python3 tools/pack-fixture-server.py --scenarios S.json --zip PACK.zip --out OUT.json \
        [--port 25599] [--http-port 0] [--connections N]

A scenario is {"name", "url": "pack"|"bad", "hash": "good"|"bad"|"none", "forced", "prompt",
"pop": null|"one"|"all", "timeout": seconds}. The nth connection runs the nth scenario. After the
push the server reads until the client has sent a final status (loaded, declined, failed
download, invalid URL, failed reload, discarded), optionally pops the pack, reads a little more,
and ends the connection with a disconnect. OUT.json holds, per scenario, every client packet
(milliseconds since the push, packet id, hex body) and the Resource Pack Response statuses.

Play scenarios ("stage": "play") go on to a real join: configuration (registries replayed from
the recorded join in `--join`, default traces/1.21.11-sound/join.json, which needs the repo
root as working directory), then play with one empty chunk. "config" lists events sent in
configuration, "script" events sent "at" milliseconds after the player position, "end" is the
run time in milliseconds. "stall": {"at": "login"|"config", "seconds": N} keeps silent for N
seconds there ("keepalive": true sends configuration keep alives meanwhile), then goes on; OUT.json says how long it was quiet and whether the client left.
An event is {"kind": "payload", "channel", "data" (hex)},
{"kind": "links", "links": [{"known": id | "label": text, "url"}]},
{"kind": "pack", "id", "url", "hash", "forced", "prompt"}, {"kind": "pop", "id": N | null}, {"kind": "raw", "id", "hex"} (a play packet) or
{"kind": "disconnect", "text"}, {"kind": "chunk", "chunks", "floor"} (by default the empty chunk at 0,0) or
{"kind": "respawn", "keep": mask}. "no_chunk", "no_wait_event", "y", "game_mode" change the join, and
"all_frames" keeps the client's movement and tick packets. The same file drives the oracle (PackSession), whose "steps"
(tick since the world appeared; open, press, probe, shot) are ignored here.
"""
import argparse
import hashlib
import http.server
import io
import json
import os
import socket
import struct
import sys
import threading
import time
import zipfile

PROTOCOL = 774
FINAL = {0, 1, 2, 5, 6, 7}
PACK_ID = 0x6D616B6F5061636B  # "makoPack"


def varint(value):
    out = bytearray()
    while True:
        byte = value & 0x7F
        value >>= 7
        if value:
            out.append(byte | 0x80)
        else:
            out.append(byte)
            return bytes(out)


def string(text):
    data = text.encode()
    return varint(len(data)) + data


def frame(packet_id, body=b""):
    payload = varint(packet_id) + body
    return varint(len(payload)) + payload


def text_nbt(text):
    data = text.encode()
    return b"\x08" + struct.pack(">H", len(data)) + data


class Closed(Exception):
    pass


def read_exact(sock, count):
    buf = b""
    while len(buf) < count:
        chunk = sock.recv(count - len(buf))
        if not chunk:
            raise Closed()
        buf += chunk
    return buf


def read_varint(sock):
    value = 0
    for shift in range(0, 35, 7):
        byte = read_exact(sock, 1)[0]
        value |= (byte & 0x7F) << shift
        if not byte & 0x80:
            return value
    raise Closed()


def read_frame(sock):
    length = read_varint(sock)
    data = read_exact(sock, length)
    # packet id, body
    i = 0
    value = 0
    for shift in range(0, 35, 7):
        byte = data[i]
        i += 1
        value |= (byte & 0x7F) << shift
        if not byte & 0x80:
            break
    return value, data[i:]


def read_string(body, i):
    length = 0
    for shift in range(0, 35, 7):
        byte = body[i]
        i += 1
        length |= (byte & 0x7F) << shift
        if not byte & 0x80:
            break
    return body[i : i + length].decode(), i + length


def serve_http(zip_bytes, port):
    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path in ("/big.zip", "/nolength.zip"):
                return self.slowly(self.path == "/big.zip")
            if self.path != "/pack.zip":
                self.send_error(404)
                return
            self.send_response(200)
            self.send_header("Content-Type", "application/zip")
            self.send_header("Content-Length", str(len(zip_bytes)))
            self.end_headers()
            self.wfile.write(zip_bytes)

        def slowly(self, with_length):
            """The pack padded to 3 MiB and sent over 8 s, with or without saying how long."""
            padded = io.BytesIO(zip_bytes)
            with zipfile.ZipFile(padded, "a") as archive:
                archive.writestr("padding.bin", os.urandom(3_000_000))
            body = padded.getvalue()
            self.send_response(200)
            self.send_header("Content-Type", "application/zip")
            if with_length:
                self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            step = len(body) // 16 + 1
            for at in range(0, len(body), step):
                self.wfile.write(body[at : at + step])
                self.wfile.flush()
                time.sleep(0.5)

        def log_message(self, *args):
            pass

    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server.server_address[1]


def stall(sock, spec, log):
    """Says nothing for spec["seconds"], or until the client gives up; False when it did."""
    started = time.monotonic()
    sock.settimeout(0.25)
    gave_up = False
    beat = started
    while time.monotonic() - started < spec["seconds"]:
        try:
            # Configuration keep alives, for a server that is slow but says it is there.
            if spec.get("keepalive") and time.monotonic() - beat >= 10:
                beat = time.monotonic()
                sock.sendall(frame(0x04, struct.pack(">q", int(beat - started))))
            if not sock.recv(4096):
                gave_up = True
                break
        except socket.timeout:
            continue
        except OSError:
            gave_up = True
            break
    log["silent_ms"] = int((time.monotonic() - started) * 1000)
    log["closed_by_client"] = gave_up
    sock.settimeout(10)
    return not gave_up


def login(sock, pause=None, log=None):
    """Handshake and login; returns when the client acknowledged the login (configuration).
    A "stall" at "login" goes quiet before Login Success."""
    packet_id, body = read_frame(sock)
    if packet_id != 0:
        raise Closed()
    # protocol, host, port, intent
    value = 0
    i = 0
    for shift in range(0, 35, 7):
        byte = body[i]
        i += 1
        value |= (byte & 0x7F) << shift
        if not byte & 0x80:
            break
    _, i = read_string(body, i)
    i += 2
    intent = body[i]
    if intent == 1:
        read_frame(sock)  # status request
        status = json.dumps(
            {"version": {"name": "1.21.11", "protocol": PROTOCOL}, "players": {"max": 1, "online": 0},
             "description": "pack fixture"}
        )
        sock.sendall(frame(0, string(status)))
        packet_id, body = read_frame(sock)  # ping
        sock.sendall(frame(1, body))
        raise Closed()
    if value != PROTOCOL:
        raise Closed()
    packet_id, body = read_frame(sock)  # login start
    name, i = read_string(body, 0)
    uuid = body[i : i + 16]
    if pause and pause["at"] == "login" and not stall(sock, pause, log):
        raise Closed()
    sock.sendall(frame(0x02, uuid + string(name) + varint(0)))
    while True:
        packet_id, _ = read_frame(sock)
        if packet_id == 0x03:  # login acknowledged
            return name


def uuid_of(number):
    return struct.pack(">QQ", PACK_ID, number)


def nbt_text(text):
    return text_nbt(text)


def event_frame(event, play, url, sha1):
    """The packet for a scripted event, with the ids of configuration or play state."""
    kind = event["kind"]
    if kind == "payload":
        return frame(0x18 if play else 0x01, string(event["channel"]) + bytes.fromhex(event.get("data", "")))
    if kind == "links":
        body = varint(len(event["links"]))
        for link in event["links"]:
            if "known" in link:
                body += b"\x01" + varint(link["known"])
            else:
                body += b"\x00" + nbt_text(link["label"])
            body += string(link["url"])
        return frame(0x87 if play else 0x10, body)
    if kind == "pack":
        name = event.get("url", "pack")
        pack_url = url.replace("pack.zip", name + ".zip") if name in ("pack", "big", "nolength") else "not a url"
        pack_hash = {"good": sha1, "bad": "0123456789abcdef0123456789abcdef01234567", "none": ""}[
            event.get("hash", "good")
        ]
        body = uuid_of(event.get("id", 1)) + string(pack_url) + string(pack_hash)
        body += bytes([1 if event.get("forced") else 0])
        prompt = event.get("prompt")
        body += bytes([1]) + text_nbt(prompt) if prompt else bytes([0])
        return frame(0x4F if play else 0x09, body)
    if kind == "pop":
        body = bytes([0]) if event.get("id") is None else bytes([1]) + uuid_of(event["id"])
        return frame(0x4E if play else 0x08, body)
    if kind == "raw":
        # A packet of the play state by id and body, for chat fixtures (`tools/gen-chat-scenarios.py`).
        return frame(event["id"], bytes.fromhex(event["hex"]))
    if kind == "disconnect":
        return frame(0x20 if play else 0x02, text_nbt(event.get("text", "pack fixture done")))
    raise ValueError(kind)


NOISE = {0x0C, 0x1D, 0x1E, 0x1F, 0x20}


def registry_index(wire, wanted):
    """Index of `wanted` in a Registry Data body whose entries carry no inline data."""
    name, i = read_string(wire, 0)
    count = 0
    for shift in range(0, 35, 7):
        byte = wire[i]
        i += 1
        count |= (byte & 0x7F) << shift
        if not byte & 0x80:
            break
    for index in range(count):
        entry, i = read_string(wire, i)
        has_data = wire[i]
        i += 1
        if has_data:
            raise ValueError("registry entry with data")
        if entry == wanted:
            return index
    raise ValueError(wanted)


def chunk_batch(spec):
    """The chunks of a join or a "chunk" event: "chunks" (offsets, default just 0,0) with "floor"."""
    offsets = spec.get("chunks", [[0, 0]])
    body = frame(0x0C)
    for x, z in offsets:
        body += empty_chunk(x, z, spec.get("floor", False))
    return body + frame(0x0B, varint(len(offsets)))


def floor_section():
    """Section y 0 to 15 with stone in its bottom four layers: the player stands at y 4 inside it."""
    blocks = b"\x04\x02\x00\x01" + b"\x11" * 8 * 64 + bytes(8 * 192)
    return struct.pack(">h", 1024) + blocks + b"\x00\x00"


def empty_chunk(x, z, floor=False):
    if floor:
        section = struct.pack(">h", 0) + b"\x00\x00" + b"\x00\x00"
        data = section * 4 + floor_section() + section * 19
        body = struct.pack(">ii", x, z) + varint(0) + varint(len(data)) + data + varint(0)
        body += varint(0) * 4 + varint(0) * 2
        return frame(0x2C, body)
    section = b"\x00\x00" + b"\x00\x00\x00" + b"\x00\x00\x00"
    data = section * 24
    body = struct.pack(">ii", x, z) + varint(0) + varint(len(data)) + data + varint(0)
    body += varint(0) * 4 + varint(0) * 2  # four empty masks, no sky and no block light arrays
    return frame(0x2C, body)


def position_frame(y):
    return frame(0x46, varint(1) + struct.pack(">dddddd", 0.5, y, 0.5, 0, 0, 0) + struct.pack(">ff", 0.0, 0.0) + struct.pack(">i", 0))


def respawn_frames(event, dimensions):
    """Respawn into "dimension" (the overworld) with a data-kept mask, then the teleport and the
    wait event ("no_wait_event" leaves it out, so the loading screen stays)."""
    dimension = event.get("dimension", "minecraft:overworld")
    body = varint(dimensions[dimension]) + string(dimension) + struct.pack(">q", 0)
    body += struct.pack(">bBBB", 0, 255, 0, 0) + b"\x00" + varint(0) + varint(63) + bytes([event.get("keep", 0)])
    packets = frame(0x50, body) + position_frame(event.get("y", 4.0))
    if event.get("no_wait_event"):
        return packets
    return packets + frame(0x26, bytes([13]) + struct.pack(">f", 0.0))


def join_play(sock, scenario, join_path, url, sha1, log, t0):
    """Configuration (registries replayed from a recorded real join) and the start of play."""
    traffic = json.load(open(join_path))["traffic"]
    wires = {}
    for entry in traffic[:40]:
        if entry["dir"] == "clientbound" and "wire" in entry:
            wires.setdefault(entry["name"], []).append(bytes.fromhex(entry["wire"]))
    dimension_index = 0

    def ms():
        return int((time.monotonic() - t0) * 1000)

    def note(packet_id, data, state):
        if state == "play" and packet_id in NOISE and not scenario.get("all_frames"):
            return
        log["frames"].append({"ms": ms(), "state": state, "id": packet_id, "hex": data.hex()})
        if state == "config" and packet_id == 0x06 and len(data) >= 17 or state == "play" and packet_id == 0x30:
            log["statuses"].append({"ms": ms(), "state": state, "uuid": data[:16].hex(), "status": data[16]})

    def wait_for(packet_id, state, seconds=20):
        deadline = time.monotonic() + seconds
        sock.settimeout(0.5)
        while time.monotonic() < deadline:
            try:
                pid, data = read_frame(sock)
            except socket.timeout:
                continue
            note(pid, data, state)
            if pid == packet_id:
                return
        raise Closed()

    sock.sendall(frame(0x0C, wires["minecraft:update_enabled_features"][0]))
    sock.sendall(frame(0x0E, wires["minecraft:select_known_packs"][0]))
    wait_for(0x07, "config")
    for wire in wires["minecraft:registry_data"]:
        sock.sendall(frame(0x07, wire))
        if read_string(wire, 0)[0] == "minecraft:dimension_type":
            dimension_index = registry_index(wire, "minecraft:overworld")
            log["dimensions"] = {
                name: registry_index(wire, name)
                for name in ("minecraft:overworld", "minecraft:the_nether", "minecraft:the_end")
            }
    tags = os.path.join(os.path.dirname(join_path), "..", "..", "fixtures", "update-tags-1211.hex")
    if os.path.exists(tags):
        sock.sendall(frame(0x0D, bytes.fromhex(open(tags).read().strip())))
    else:
        sock.sendall(frame(0x0D, varint(0)))  # no tags: the client cannot finish loading its registries
    for event in scenario.get("config", []):
        sock.sendall(event_frame(event, False, url, sha1))
        log["config_events"] = log.get("config_events", 0) + 1
    # Let the client answer what config events ask for before configuration ends.
    settle = time.monotonic() + scenario.get("config_settle", 1.5)
    sock.settimeout(0.25)
    while time.monotonic() < settle:
        try:
            pid, data = read_frame(sock)
        except socket.timeout:
            continue
        note(pid, data, "config")
    sock.sendall(frame(0x03))
    wait_for(0x03, "config")
    t0 = time.monotonic()
    log["play_start"] = ms()
    login = struct.pack(">i", 1) + b"\x00" + varint(1) + string("minecraft:overworld")
    login += varint(1) + varint(8) + varint(8) + b"\x00\x01\x00"
    login += varint(dimension_index) + string("minecraft:overworld") + struct.pack(">q", 0)
    login += struct.pack(">bBBB", scenario.get("game_mode", 0), 255, 0, 0) + b"\x00" + varint(0) + varint(63)
    # The Login packet ends with the server's enforces-secure-chat flag (default on).
    login += b"\x01" if scenario.get("enforce_secure_chat", True) else b"\x00"
    sock.sendall(frame(0x30, login))
    if not scenario.get("no_wait_event"):
        sock.sendall(frame(0x26, bytes([13]) + struct.pack(">f", 0.0)))
    sock.sendall(frame(0x5C, varint(0) + varint(0)))
    if not scenario.get("no_chunk"):
        sock.sendall(chunk_batch(scenario))
    sock.sendall(position_frame(scenario.get("y", 4.0)))
    log["dimension_index"] = dimension_index
    return t0, note


def run_play_scenario(sock, scenario, url, sha1, join_path):
    log = {"name": scenario["name"], "stage": "play", "frames": [], "statuses": []}
    t0 = time.monotonic()
    try:
        t0, note = join_play(sock, scenario, join_path, url, sha1, log, t0)
        script = sorted(scenario.get("script", []), key=lambda e: e["at"])
        end = scenario.get("end", 12000)
        log["sent"] = []
        last_keepalive = time.monotonic()
        sock.settimeout(0.05)
        while int((time.monotonic() - t0) * 1000) < end:
            now_ms = int((time.monotonic() - t0) * 1000)
            while script and script[0]["at"] <= now_ms:
                event = script.pop(0)
                if event["kind"] == "chunk":
                    packet = chunk_batch(event)
                elif event["kind"] == "respawn":
                    packet = respawn_frames(event, log["dimensions"])
                else:
                    packet = event_frame(event, True, url, sha1)
                sock.sendall(packet)
                log["sent"].append({"ms": now_ms, "kind": event["kind"]})
            if time.monotonic() - last_keepalive > 10:
                sock.sendall(frame(0x2B, struct.pack(">q", now_ms)))
                last_keepalive = time.monotonic()
            try:
                pid, data = read_frame(sock)
            except socket.timeout:
                continue
            note(pid, data, "play")
        log["final"] = True
    except (Closed, OSError, ConnectionError, ValueError):
        log["closed_by_client"] = True
        log["final"] = False
    return log


def run_scenario(sock, scenario, url, sha1, started):
    log = {"name": scenario["name"], "frames": [], "statuses": []}
    pack_url = url if scenario.get("url", "pack") == "pack" else "not a url"
    pack_hash = {"good": sha1, "bad": "0123456789abcdef0123456789abcdef01234567", "none": ""}[
        scenario.get("hash", "good")
    ]
    uuid = struct.pack(">QQ", PACK_ID, 1)
    body = uuid + string(pack_url) + string(pack_hash) + bytes([1 if scenario.get("forced") else 0])
    prompt = scenario.get("prompt")
    body += bytes([1]) + text_nbt(prompt) if prompt else bytes([0])
    t0 = time.monotonic()
    log["push"] = body.hex()
    sock.sendall(frame(0x09, body))

    def ms():
        return int((time.monotonic() - t0) * 1000)

    def read_until(deadline, stop_on_final):
        sock.settimeout(0.25)
        while time.monotonic() < deadline:
            try:
                packet_id, data = read_frame(sock)
            except socket.timeout:
                continue
            log["frames"].append({"ms": ms(), "id": packet_id, "hex": data.hex()})
            if packet_id == 0x06 and len(data) >= 17:
                status = data[16]
                log["statuses"].append({"ms": ms(), "uuid": data[:16].hex(), "status": status})
                if stop_on_final and status in FINAL:
                    return True
            elif packet_id == 0x04:  # keep alive from the client side is never sent; ignore
                pass
        return False

    try:
        final = read_until(t0 + scenario.get("timeout", 40), True)
        log["final"] = final
        if scenario.get("pop") and final:
            pop = bytes([1]) + uuid if scenario["pop"] == "one" else bytes([0])
            sock.sendall(frame(0x08, pop))
            read_until(time.monotonic() + scenario.get("settle", 3), False)
        sock.settimeout(5)
        sock.sendall(frame(0x02, text_nbt("pack fixture done")))
        read_until(time.monotonic() + 1.0, False)
    except (Closed, OSError, ConnectionError):
        log["closed_by_client"] = True
        log["final"] = log.get("final", False)
    return log


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--scenarios", required=True)
    parser.add_argument("--zip", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--port", type=int, default=25599)
    parser.add_argument("--http-port", type=int, default=0)
    parser.add_argument("--join", default="crates/mako-difftest/traces/1.21.11-sound/join.json")
    args = parser.parse_args()
    scenarios = json.load(open(args.scenarios))
    zip_bytes = open(args.zip, "rb").read()
    sha1 = hashlib.sha1(zip_bytes).hexdigest()
    http_port = serve_http(zip_bytes, args.http_port)
    url = f"http://127.0.0.1:{http_port}/pack.zip"
    listener = socket.socket()
    listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    listener.bind(("127.0.0.1", args.port))
    listener.listen(4)
    print(f"pack fixture: listening on {args.port}, pack at {url} sha1 {sha1}", flush=True)
    results = []
    index = 0
    while index < len(scenarios):
        conn, _ = listener.accept()
        try:
            conn.settimeout(10)
            pause = scenarios[index].get("stall")
            waited = {}
            try:
                login(conn, pause, waited)
                if pause and pause["at"] == "config" and not stall(conn, pause, waited):
                    raise Closed()
            except (Closed, OSError, IndexError):
                conn.close()
                if "silent_ms" not in waited:
                    continue
                log = {"name": scenarios[index]["name"], "frames": [], "statuses": []}
            else:
                log = None
            if log is None and scenarios[index].get("stage") == "play":
                log = run_play_scenario(conn, scenarios[index], url, sha1, args.join)
            elif log is None:
                log = run_scenario(conn, scenarios[index], url, sha1, time.monotonic())
            log.update(waited)
            if waited:
                print(f"scenario {log['name']}: stall {waited}", flush=True)
            results.append(log)
            print(f"scenario {scenarios[index]['name']}: {[s['status'] for s in log['statuses']]}", flush=True)
            index += 1
            json.dump({"version": "1.21.11", "sha1": sha1, "scenarios": results}, open(args.out, "w"), indent=1)
        finally:
            conn.close()


if __name__ == "__main__":
    sys.exit(main())
