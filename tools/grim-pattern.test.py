#!/usr/bin/env python3
"""python3 tools/grim-pattern.test.py"""
import os
import subprocess
import sys
import tempfile
import unittest

TOOL = os.path.join(os.path.dirname(os.path.abspath(__file__)), "grim-pattern.py")


def tick(n, second, y, sent):
    return f"[2026-12-22T12:00:{second:02}Z INFO  mako_client::headless] tick trace {n} input Input {{}} pos 1.0 {y} 2.0 motion 0 0 0 sent None None {sent}\n"


def recv(n, second, what):
    return f"[2026-12-22T12:00:{second:02}Z INFO  mako_client::headless] tick trace {n} recv {what}\n"


def flag(second, offset, check="Simulation", player="Bot"):
    return f"[12:00:{second:02}] [Netty Server IO #1/INFO]: Grim \u00bb {player} failed {check} (x1) {offset} /gl 1\n"


KNOCKBACK = [
    tick(281, 10, 129.843014, "Position"),
    tick(282, 10, 129.854140, "Ground"),
    recv(283, 10, "SetMotion([0.39, 0.35, 0.0])"),
    tick(283, 10, 130.211390, "Position"),
]
SPRINT = [recv(80, 20, "SprintFlag(false)"), tick(80, 20, 131.0, "PositionLook")]


class Patterns(unittest.TestCase):
    def run_tool(self, trace, flags):
        with tempfile.TemporaryDirectory() as folder:
            paths = []
            for name, lines in (("trace", trace), ("grim", flags)):
                paths.append(os.path.join(folder, name))
                with open(paths[-1], "w") as out:
                    out.writelines(lines)
            args = [sys.executable, TOOL, "--player", "Bot", "--trace", paths[0], "--grim", paths[1]]
            return subprocess.run(args, capture_output=True, text=True).returncode

    def test_unsent_tick_before_knockback(self):
        self.assertEqual(self.run_tool(KNOCKBACK, [flag(10, ".008901"), flag(10, ".007121")]), 0)

    def test_sprint_reset(self):
        self.assertEqual(self.run_tool(SPRINT, [flag(20, ".029400"), flag(20, ".045452")]), 0)

    def test_other_offset(self):
        self.assertEqual(self.run_tool(KNOCKBACK, [flag(10, ".016918")]), 1)

    def test_no_trigger(self):
        self.assertEqual(self.run_tool([tick(1, 10, 131.0, "Position")], [flag(10, ".029400")]), 1)

    def test_other_check(self):
        self.assertEqual(self.run_tool(SPRINT, [flag(20, ".029400"), flag(20, "", "Reach")]), 1)

    def test_second_burst_of_its_own(self):
        self.assertEqual(self.run_tool(SPRINT, [flag(20, ".029400"), flag(40, ".012000")]), 1)


if __name__ == "__main__":
    unittest.main()
