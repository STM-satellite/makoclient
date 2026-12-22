#!/usr/bin/env python3
"""Turns the real client's answers (`entity-use-probe.json`, written by the 1.21.11 oracle for the
`1.21.11-entity-use-probe` scenario) into the client's table and the test's record.

    python3 -I tools/gen-entity-use-table.py <entity-use-probe.json>
"""
import json
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TABLE = ROOT / "crates/mako-physics-v774/data/entity_use.txt"
RECORD = ROOT / "crates/mako-difftest/traces/1.21.11-entity-use-probe/probe.txt"

# In bit order: when two overlays disagree on a state nobody probed, the later flag wins.
FLAGS = ["baby", "tame", "owned", "saddled", "body", "hurt", "ridden", "ridden_two", "sheared", "brown",
         "holding", "lying", "no_pumpkin", "sleeping", "sitting", "creative", "sneak", "other_leash",
         "led_by_other", "leashed"]
VARIANTS = {
    "adult": "", "tamed": "tame", "tame_other": "tame", "owned": "tame owned", "leashed_other": "led_by_other",
    "ridden_two": "ridden ridden_two", "other_leash_leashed": "other_leash leashed",
}
# States whose answers must equal the state without them.
INERT = {"chested", "angry", "weathered", "dancing"}


def flags_of(variant):
    words = []
    if variant in VARIANTS:
        words = VARIANTS[variant].split()
    else:
        rest = variant
        while rest:
            for name in ["tame_other", "other_leash", "ridden_two", "no_pumpkin", "led_by_other", *FLAGS,
                         *VARIANTS, *INERT]:
                if rest == name or rest.startswith(name + "_"):
                    words += VARIANTS.get(name, name).split()
                    rest = rest[len(name) + 1:]
                    break
            else:
                raise SystemExit(f"unknown variant {variant}")
    return sum(1 << FLAGS.index(w) for w in set(words) if w not in INERT)


def code(raw):
    return {"IC": "C", "IN": "N", "IS": "N", "AS": "A", "AN": "A", "F": "P"}[raw]


def line(kind, mask, default, entries):
    groups = {}
    for item, value in sorted(entries.items()):
        groups.setdefault(value, []).append(item)
    body = "".join(f"|{value} {' '.join(items)}" for value, items in sorted(groups.items()))
    return f"{kind}|{mask:x}|{default}{body}\n"


def main():
    probe = json.loads(Path(sys.argv[1]).read_text())
    results, states = probe["results"], probe["states"]
    items = sorted({i for r in results.values() for v in r.values() for i in v.split()} - {"air"} | {"empty_off"})
    assert any(i == "stick" for i in items) and "empty" in items
    all_eggs = [i for i in items if i.endswith("_spawn_egg")]
    items = sorted(set(items) - set(all_eggs) | {"spawn_egg"})

    def table(key):
        answers = {i: code(c) for c, names in results.get(key, {}).items() for i in names.split()}
        assert answers.get("air", "P") == answers.get("empty", "P"), key
        # An empty off hand is its own "item": the only one the hand changes the answer for.
        off = results.get(key + "|off")
        if off is not None:
            other = {i: code(c) for c, names in off.items() for i in names.split()}
            differ = {i for i in {*answers, *other} if answers.get(i, "P") != other.get(i, "P")}
            assert differ <= {"air", "empty"}, (key, differ)
            answers["empty_off"] = other.get("empty", "P")
        else:
            answers["empty_off"] = answers.get("empty", "P")
        # Every spawn egg gets the same answer everywhere, so they are one item.
        eggs = {answers.get(i, "P") for i in all_eggs}
        assert len(eggs) == 1, (key, eggs)
        answers["spawn_egg"] = eggs.pop()
        return {i: answers.get(i, "P") for i in items}

    probed, described = {}, {}
    for key in states:
        kind, variant = key.split("|")
        for sneak in (False, True):
            suffix = "|sneak" if sneak else ""
            mask = flags_of(variant) | (sneak << FLAGS.index("sneak"))
            answers = table(key + suffix)
            described[kind, mask] = states[key]
            previous = probed.setdefault(kind, {}).setdefault(mask, answers)
            assert previous == answers, (key, "differs from another variant with the same flags",
                                         [i for i in items if previous[i] != answers[i]][:5])

    out, record = [], []
    for kind, masks in sorted(probed.items()):
        overlays = []
        for mask in sorted(masks, key=lambda m: (bin(m).count("1"), m)):
            actual = masks[mask]
            composed = {i: "P" for i in items}
            for sub, default, entries in overlays:
                if sub & mask == sub:
                    for i in items:
                        composed[i] = entries.get(i, composed[i] if default == "-" else default)
            changed = {i: actual[i] for i in items if actual[i] != composed[i]}
            common = Counter(actual.values()).most_common(1)[0][0]
            if mask == 0 or changed:
                default, entries = "-", changed
                others = {i: v for i, v in actual.items() if v != common}
                if mask == 0 or len(others) < len(changed):
                    default, entries = common, others
                overlays.append((mask, default, entries))
                out.append(line(kind, mask, default, entries))
            default = Counter(actual.values()).most_common(1)[0][0]
            seen = json.dumps(described[kind, mask], separators=(",", ":"), sort_keys=True)
            record.append(f"state {kind}|{mask:x} {seen}\n")
            record.append(line(kind, mask, default, {i: v for i, v in actual.items() if v != default}))

    # The type's default maximum health, which holds until the server sends the attribute.
    for key, value in sorted(states.items()):
        kind, variant = key.split("|")
        if variant == "adult" and "max_health" in value:
            out.append(f"{kind}|max|{value['max_health']}\n")

    TABLE.parent.mkdir(parents=True, exist_ok=True)
    TABLE.write_text("".join(out))
    RECORD.parent.mkdir(parents=True, exist_ok=True)
    RECORD.write_text("flags " + " ".join(FLAGS) + "\nitems " + " ".join(items) + "\n" + "".join(record))
    print(len(probed), "types,", len(items), "items,", len(out), "lines,", len(record), "states")


if __name__ == "__main__":
    main()
