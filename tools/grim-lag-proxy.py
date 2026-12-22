#!/usr/bin/env python3
"""TCP proxy for one offline 1.8.9 player that delays server packets at chosen moments.

It only delays; it never drops, reorders or changes a byte.

attr:     hold the player's own Entity Properties for --delay ms, so it reaches the client one
          tick after the packets sent before it.
flag:     the same for the player's own Entity Metadata (the sprint flag).
velocity: hold the player's own Entity Velocity until the client, rising or sinking slowly, sends
          a movement packet without a position (a tick below the 0.03 send threshold).
"""
import argparse
import collections
import socket
import struct
import threading
import time
import zlib


def read_varint(data, at):
    value = shift = 0
    while True:
        if at >= len(data):
            return None, at
        byte = data[at]
        at += 1
        value |= (byte & 0x7F) << shift
        if not byte & 0x80:
            return value, at
        shift += 7


class Frames:
    def __init__(self):
        self.buffer = b""

    def feed(self, data):
        self.buffer += data
        while True:
            length, at = read_varint(self.buffer, 0)
            if length is None or len(self.buffer) < at + length:
                return
            raw, body = self.buffer[: at + length], self.buffer[at : at + length]
            self.buffer = self.buffer[at + length :]
            yield raw, body


class Session:
    def __init__(self, client, server, args):
        self.client = client
        self.server = server
        self.args = args
        self.compressed = False
        self.play = False
        self.entity = None
        self.queue = collections.deque()
        self.ready = threading.Condition()
        self.closed = False
        self.had_position = False
        self.positions = []
        self.skips = 0
        self.skip_seen = threading.Event()
        self.started = time.monotonic()

    def log(self, text):
        print(f"proxy {time.monotonic() - self.started:9.3f} {text}", flush=True)

    def payload(self, body):
        if self.compressed:
            size, at = read_varint(body, 0)
            body = zlib.decompress(body[at:]) if size else body[at:]
        packet, at = read_varint(body, 0)
        return packet, body[at:]

    def hold_of(self, packet, data):
        if not self.play:
            if packet == 0x03:
                self.compressed = True
            elif packet == 0x02:
                self.play = True
            return None
        if packet == 0x01:
            self.entity = struct.unpack(">i", data[:4])[0]
        elif packet in (0x12, 0x1C, 0x20) and read_varint(data, 0)[0] == self.entity:
            if packet == {"attr": 0x20, "flag": 0x1C}.get(self.args.mode):
                return "late"
            if packet == 0x12 and self.args.mode == "velocity":
                return "velocity"
        return None

    def from_server(self):
        frames = Frames()
        try:
            while True:
                data = self.server.recv(65536)
                if not data:
                    break
                arrived = time.monotonic()
                for raw, body in frames.feed(data):
                    hold = self.hold_of(*self.payload(body))
                    with self.ready:
                        self.queue.append((raw, hold, arrived))
                        self.ready.notify()
        except OSError:
            pass
        with self.ready:
            self.closed = True
            self.ready.notify()

    def to_client(self):
        try:
            while True:
                with self.ready:
                    while not self.queue and not self.closed:
                        self.ready.wait()
                    if not self.queue:
                        break
                    raw, hold, arrived = self.queue.popleft()
                if hold == "late":
                    time.sleep(max(0.0, arrived + self.args.delay / 1000 - time.monotonic()))
                    self.log("released a late packet")
                elif hold == "velocity" and time.monotonic() - arrived < 0.05:
                    self.skip_seen.clear()
                    met = self.skip_seen.wait(self.args.timeout / 1000)
                    self.log(f"released velocity after {(time.monotonic() - arrived) * 1000:.0f} ms, skipped tick {met}")
                self.client.sendall(raw)
        except OSError:
            pass
        self.close()

    def observe_client(self, packet, data):
        if not self.play or packet not in (0x03, 0x04, 0x05, 0x06):
            return
        if packet in (0x04, 0x06):
            self.positions = (self.positions + [struct.unpack(">ddd", data[:24])])[-2:]
            self.skips = 0
            return
        self.skips += 1
        if self.skips == 1 and len(self.positions) == 2 and 0 < abs(self.positions[1][1] - self.positions[0][1]) < 0.07:
            self.skip_seen.set()

    def from_client(self):
        frames = Frames()
        try:
            while True:
                data = self.client.recv(65536)
                if not data:
                    break
                self.server.sendall(data)
                for _, body in frames.feed(data):
                    self.observe_client(*self.payload(body))
        except OSError:
            pass
        self.close()

    def close(self):
        for sock in (self.client, self.server):
            try:
                sock.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--listen", type=int, default=25572)
    parser.add_argument("--to", type=int, default=25571)
    parser.add_argument("--mode", choices=["attr", "flag", "velocity"], required=True)
    parser.add_argument("--delay", type=int, default=60)
    parser.add_argument("--timeout", type=int, default=1500)
    args = parser.parse_args()
    listener = socket.create_server(("127.0.0.1", args.listen))
    while True:
        client, _ = listener.accept()
        server = socket.create_connection(("127.0.0.1", args.to))
        for sock in (client, server):
            sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        session = Session(client, server, args)
        for run in (session.from_server, session.to_client, session.from_client):
            threading.Thread(target=run, daemon=True).start()


if __name__ == "__main__":
    main()
