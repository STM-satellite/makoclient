#!/usr/bin/env python3
import argparse
import json
import math
import re
import sys
from pathlib import Path

SIM_FAMILY = (0.029400, 0.045452, 0.054217)
SPRINT_BOOST_LIMIT = 0.12
CHAIN_LOW = 0.30
CHAIN_HIGH = 0.75


def empty_counts():
    return {
        "ticks": 0,
        "velocity_ticks": 0,
        "attack_ticks": 0,
        "sprint_attack_ticks": 0,
        "velocity_attack_ticks": 0,
        "velocity_attack_ground_sprint_ticks": 0,
        "sprint_without_boost_ticks": 0,
    }


def tally(counts, vel, atk, sprint_before, ground_before, forward, sprint_key, sprint_after, speed_after):
    counts["ticks"] += 1
    if vel:
        counts["velocity_ticks"] += 1
    if atk:
        counts["attack_ticks"] += 1
        if sprint_before:
            counts["sprint_attack_ticks"] += 1
        if vel:
            counts["velocity_attack_ticks"] += 1
            if ground_before and forward and sprint_key:
                counts["velocity_attack_ground_sprint_ticks"] += 1
    if sprint_after and speed_after < SPRINT_BOOST_LIMIT:
        counts["sprint_without_boost_ticks"] += 1


def read_vanilla(path):
    counts = empty_counts()
    pattern = re.compile(
        r"ctl tick (\d+) t_us (\d+) vel (\d) atk (\d+) fwd (\d) sprintkey (\d) ground0 (\d) sprinting0 (\d) "
        r"ground1 (\d) sprinting1 (\d) speed0 (\S+) speed1 (\S+)"
    )
    done = False
    for line in Path(path).read_text(errors="replace").splitlines():
        if line.startswith("ctl done"):
            done = True
        m = pattern.match(line)
        if not m:
            continue
        g = m.groups()
        tally(
            counts,
            g[2] == "1",
            int(g[3]) > 0,
            g[7] == "1",
            g[6] == "1",
            g[4] == "1",
            g[5] == "1",
            g[9] == "1",
            float(g[11]),
        )
    counts["route_finished"] = done
    return counts


def read_mako(path):
    counts = empty_counts()
    motion = re.compile(r"knockback at route tick \d+: set motion")
    attack = re.compile(r"tick trace attack entity")
    tick = re.compile(
        r"tick trace (\d+) input Input \{(.*?)\} click \w+ sprint (\w+) sneak \w+ ground (\w+) speed (\S+)"
    )
    vel = False
    atk = False
    prev_sprint = False
    prev_ground = False
    for line in Path(path).read_text(errors="replace").splitlines():
        if motion.search(line):
            vel = True
            continue
        if attack.search(line):
            atk = True
            continue
        m = tick.search(line)
        if not m:
            continue
        fields = dict(
            (k.strip(), v.strip() == "true") for k, v in (p.split(":") for p in m.group(2).split(",") if ":" in p)
        )
        sprint_after = m.group(3) == "true"
        ground_after = m.group(4) == "true"
        tally(
            counts,
            vel,
            atk,
            prev_sprint,
            prev_ground,
            fields.get("forward", False),
            fields.get("sprint", False),
            sprint_after,
            float(m.group(5)),
        )
        vel = False
        atk = False
        prev_sprint = sprint_after
        prev_ground = ground_after
    return counts


def read_flags(path, player):
    flags = []
    if not path or not Path(path).exists():
        return flags
    pattern = re.compile(r"(\S+) failed (\w+) \(x(\d+)\) ?(\S*)")
    for line in Path(path).read_text(errors="replace").splitlines():
        m = pattern.search(line)
        if not m or m.group(1) != player:
            continue
        offset = None
        try:
            offset = float(m.group(4))
        except ValueError:
            pass
        flags.append({"check": m.group(2), "offset": offset, "time": line[1:9]})
    return flags


def incidents(flags):
    count = 0
    previous = None
    for flag in flags:
        if flag["check"] != "Simulation" or flag["offset"] is None:
            continue
        chained = previous is not None and previous > 0 and CHAIN_LOW <= flag["offset"] / previous <= CHAIN_HIGH
        if not chained:
            count += 1
        previous = flag["offset"]
    return count


def session(args):
    counts = read_vanilla(args.vanilla_log) if args.kind == "vanilla" else read_mako(args.client_log)
    flags = read_flags(args.grim_log, args.player)
    by_check = {}
    for flag in flags:
        by_check[flag["check"]] = by_check.get(flag["check"], 0) + 1
    sims = [f["offset"] for f in flags if f["check"] == "Simulation" and f["offset"] is not None]
    result = {
        "kind": args.kind,
        "scenario": args.scenario,
        "shard": args.shard,
        "counts": counts,
        "flags": by_check,
        "simulation_offsets": sims,
        "simulation_incidents": incidents(flags),
        "family_flags": sum(1 for o in sims if any(abs(o - f) < 2e-6 for f in SIM_FAMILY)),
    }
    Path(args.out).write_text(json.dumps(result, indent=1) + "\n")
    print(json.dumps(result))


def poisson_cdf(k, lam):
    if lam <= 0:
        return 1.0
    total = 0.0
    for i in range(k + 1):
        total += math.exp(-lam + i * math.log(lam) - math.lgamma(i + 1))
    return min(total, 1.0)


def poisson_ci(k):
    def solve(f):
        low, high = 0.0, 1.0
        while f(high) > 0:
            high *= 2
            if high > 1e9:
                break
        for _ in range(200):
            mid = (low + high) / 2
            if f(mid) > 0:
                low = mid
            else:
                high = mid
        return (low + high) / 2

    lower = 0.0 if k == 0 else solve(lambda lam: 0.025 - (1.0 - poisson_cdf(k - 1, lam)))
    upper = solve(lambda lam: poisson_cdf(k, lam) - 0.025)
    return lower, upper


def binom_pmf(n, k, p):
    if p <= 0 or p >= 1:
        return 1.0 if (k == 0 and p <= 0) or (k == n and p >= 1) else 0.0
    return math.exp(
        math.lgamma(n + 1) - math.lgamma(k + 1) - math.lgamma(n - k + 1) + k * math.log(p) + (n - k) * math.log(1 - p)
    )


def equal_rate_p(k1, n1, k2, n2):
    total = k1 + k2
    if total == 0 or n1 + n2 == 0:
        return 1.0
    p = n1 / (n1 + n2)
    observed = binom_pmf(total, k1, p)
    return min(1.0, sum(binom_pmf(total, i, p) for i in range(total + 1) if binom_pmf(total, i, p) <= observed * (1 + 1e-9)))


PRIMARY = {"control-two-attackers": "velocity_attack_ticks", "control-hit-sprint": "sprint_attack_ticks"}
PRIMARY_NAME = {
    "control-two-attackers": "knockback ticks with an attack",
    "control-hit-sprint": "attack ticks while sprinting",
}


def rate_text(k, n):
    if n == 0:
        return "n/a"
    lo, hi = poisson_ci(k)
    return f"{100.0 * k / n:.2f} ({100.0 * lo / n:.2f} to {100.0 * hi / n:.2f})"


def merge(args):
    groups = {}
    for directory in args.dirs:
        for path in sorted(Path(directory).rglob("stats-*.json")):
            data = json.loads(path.read_text())
            key = (data["scenario"], data["kind"])
            group = groups.setdefault(
                key,
                {"counts": empty_counts(), "incidents": 0, "flags": {}, "offsets": [], "family": 0, "sessions": 0, "unfinished": 0},
            )
            group["sessions"] += 1
            for name, value in data["counts"].items():
                if name == "route_finished":
                    if not value and data["kind"] == "vanilla":
                        group["unfinished"] += 1
                    continue
                group["counts"][name] += value
            group["incidents"] += data["simulation_incidents"]
            group["family"] += data["family_flags"]
            group["offsets"] += data["simulation_offsets"]
            for check, n in data["flags"].items():
                group["flags"][check] = group["flags"].get(check, 0) + n
    lines = ["## Grim vanilla control", ""]
    for scenario in sorted({s for s, _ in groups}):
        primary = PRIMARY.get(scenario, "attack_ticks")
        name = PRIMARY_NAME.get(scenario, "attack ticks")
        lines += [f"### {scenario}", "", f"Event: {name}. Rate: Simulation incidents per 100 events (95 % Poisson interval).", ""]
        lines += [
            "| client | sessions | ticks | events | Simulation incidents | per 100 events | all Grim flags | 0.0294 family flags | sprint without boost ticks |",
            "|---|---|---|---|---|---|---|---|---|",
        ]
        arms = {}
        for kind in ("vanilla", "mako"):
            g = groups.get((scenario, kind))
            if not g:
                continue
            events = g["counts"][primary]
            arms[kind] = (g["incidents"], events)
            lines.append(
                f"| {kind} | {g['sessions']} | {g['counts']['ticks']} | {events} | {g['incidents']} | "
                f"{rate_text(g['incidents'], events)} | {sum(g['flags'].values())} {g['flags']} | {g['family']} | "
                f"{g['counts']['sprint_without_boost_ticks']} |"
            )
        if "vanilla" in arms and "mako" in arms:
            (k1, n1), (k2, n2) = arms["vanilla"], arms["mako"]
            lines += ["", f"Equal-rate exact test (vanilla {k1}/{n1}, mako {k2}/{n2}): p = {equal_rate_p(k1, n1, k2, n2):.3f}"]
        for kind in ("vanilla", "mako"):
            g = groups.get((scenario, kind))
            if g:
                c = g["counts"]
                lines.append(
                    f"- {kind}: velocity ticks {c['velocity_ticks']}, attack ticks {c['attack_ticks']}, "
                    f"sprint attack ticks {c['sprint_attack_ticks']}, velocity+attack ticks {c['velocity_attack_ticks']}, "
                    f"of those on ground with sprint input {c['velocity_attack_ground_sprint_ticks']}; "
                    f"sessions whose route did not finish: {g['unfinished']}; Simulation offsets: "
                    f"{', '.join(f'{o:.6f}' for o in sorted(g['offsets'])) or 'none'}"
                )
        lines.append("")
    Path(args.out).write_text("\n".join(lines) + "\n")
    print("\n".join(lines))


def main():
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="command", required=True)
    one = sub.add_parser("session")
    one.add_argument("--kind", choices=["vanilla", "mako"], required=True)
    one.add_argument("--scenario", required=True)
    one.add_argument("--shard", default="1")
    one.add_argument("--client-log")
    one.add_argument("--vanilla-log")
    one.add_argument("--grim-log")
    one.add_argument("--player", default="Bot")
    one.add_argument("--out", required=True)
    many = sub.add_parser("merge")
    many.add_argument("--out", required=True)
    many.add_argument("dirs", nargs="+")
    args = parser.parse_args()
    if args.command == "session":
        session(args)
    else:
        merge(args)


if __name__ == "__main__":
    sys.exit(main())
