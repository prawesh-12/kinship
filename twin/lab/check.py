#!/usr/bin/env python3
"""Compare Rust kinship-twin lab output against expected C twin output."""

import json
import sys


def main() -> int:
    if len(sys.argv) != 3:
        print(f"Usage: {sys.argv[0]} <expected.json> <actual.json>", file=sys.stderr)
        return 2

    with open(sys.argv[1]) as f:
        expected = json.load(f)
    with open(sys.argv[2]) as f:
        actual = json.load(f)

    ok = True
    exp_cands = expected["candidates"]
    act_cands = actual["candidates"]

    for name, exp in exp_cands.items():
        if name not in act_cands:
            print(f"MISS {name}: missing from actual output")
            ok = False
            continue
        act = act_cands[name]
        fields = ("finished", "calls_that_differ", "first_difference_at_call")
        mismatches = [
            f"{k}: expected {exp.get(k)!r}, got {act.get(k)!r}"
            for k in fields
            if exp.get(k) != act.get(k)
        ]
        if mismatches:
            print(f"FAIL {name}: " + "; ".join(mismatches))
            ok = False
        else:
            print(
                f"OK   {name:16s} finished={act['finished']} "
                f"differ={act['calls_that_differ']} first={act['first_difference_at_call']}"
            )

    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
