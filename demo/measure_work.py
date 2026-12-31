#!/usr/bin/env python3
"""Measures how much faster whole jobs get. The same machines run the same tasks, with and without the family's
improvements. Run demo/vm/pin.sh on the host computer first.

Usage:
  measure_work.py OUT agent|data [rounds]    (default: 8 rounds)
  measure_work.py OUT rl [rounds]            (default: 60 rounds)

Each round has four turns: with, without, without, with. The two turns without improvements show how much two equal
measurements differ. All results are CPU time, not wall-clock time.

For rl, a turn is the same six rollouts every time, each in a new machine. A single rollout varies by more than the
gain, so there are many rounds, and the result is a confidence interval.

The summary goes to OUT/work.json. Every single time in seconds goes to OUT/rounds-agent.jsonl, rounds-data.jsonl, or
rounds-rl.jsonl, one line per round. For agent and data, each list has one value per machine. For rl, it has one entry
per rollout.
"""

import concurrent.futures
import json
import os
import pathlib
import random
import statistics
import subprocess
import sys
import time

DEMO = pathlib.Path(__file__).resolve().parent
# The lab server has room for two busy machines at a time. Rollouts are small.
AT_ONCE = 2
ROLLOUTS_AT_ONCE = 3
# The CPU time counter has steps of 0.01 s, so each turn must take a few seconds.
TIMES = {"agent": 3, "data": 20}


def run(*words):
    done = subprocess.run([str(one) for one in words], capture_output=True, text=True)
    if done.returncode:
        raise SystemExit(f"{words}: exit {done.returncode}: {done.stderr}")
    return done.stdout


def kinship(*words):
    return json.loads(run(DEMO / "vm/k", "--json", *words) or "null")


def keep(out, work, found, turns):
    out.mkdir(parents=True, exist_ok=True)
    rounds = out / f"rounds-{work}.jsonl"
    rounds.write_text("".join(json.dumps({"round": number, **turn}) + "\n" for number, turn in enumerate(turns, 1)))
    found["measured_at"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    found["rounds_file"] = rounds.name
    kept = out / "work.json"
    results = json.loads(kept.read_text()) if kept.exists() else {}
    results[work] = found
    kept.write_text(json.dumps(results, indent=2) + "\n")
    print(json.dumps(found, indent=1))


def in_range(ratios):
    """The mean gain in percent, with its 95% confidence interval from bootstrapping over the rounds."""
    draw = random.Random(1)
    means = sorted(statistics.fmean(draw.choices(ratios, k=len(ratios))) for _ in range(4000))
    return [round((one - 1) * 100, 2) for one in (statistics.fmean(ratios), means[100], means[-101])]


def many_rollouts(give, rounds):
    """Each round runs the same six rollouts four times: with, without, without, with."""
    from rollouts import NoAnswer, these
    turns, left_out = [], 0
    these(range(6), ROLLOUTS_AT_ONCE)
    try:
        while len(turns) < rounds:
            turn = {}
            try:
                for name, share in (("with", 100), ("without", 0), ("without again", 0), ("with again", 100)):
                    give(share)
                    turn[name] = [{"clock_s": task, "processor_s": processor} for _, task, _, processor in these(range(6), ROLLOUTS_AT_ONCE)]
            except NoAnswer as why:
                # Discard the whole round, even if its other turns succeeded.
                left_out += 1
                print(f"skipped a round: {why}", flush=True)
                if left_out > rounds // 10:
                    raise
                continue
            turns.append(turn)
            print(f"round {len(turns)}: { {name: round(sum(one['processor_s'] for one in each), 2) for name, each in turn.items()} }", flush=True)
    finally:
        give(100)
    found = {"rounds": rounds, "rounds_left_out": left_out, "rollouts": rounds * 24, "machines": ROLLOUTS_AT_ONCE, "kinds": {}}
    for kind, at in (("one rollout", "processor_s"), ("one rollout, by the clock", "clock_s")):
        def total(turn, *names):
            return sum(one[at] for name in names for one in turn[name])
        gain, low, high = in_range([total(turn, "without", "without again") / total(turn, "with", "with again") for turn in turns])
        same, same_low, same_high = in_range([total(turn, "without") / total(turn, "without again") for turn in turns])
        found["kinds"][kind] = {
            "before": round(sum(total(turn, "without", "without again") for turn in turns) / rounds / 12, 3),
            "after": round(sum(total(turn, "with", "with again") for turn in turns) / rounds / 12, 3),
            "faster_percent": gain, "low_percent": low, "high_percent": high,
            "same_against_same_percent": same, "same_low_percent": same_low, "same_high_percent": same_high,
        }
    return found, turns


def main():
    if len(sys.argv) < 3 or sys.argv[2] not in ("agent", "data", "rl"):
        raise SystemExit(__doc__)
    out, work = pathlib.Path(sys.argv[1]), sys.argv[2]
    rounds = int(sys.argv[3]) if len(sys.argv) > 3 else 60 if work == "rl" else 8
    os.environ["KINSHIP_FAMILY"] = work
    for line in subprocess.check_output(["bash", "-c", ". ~/env; env -0"]).split(b"\0"):
        name, _, value = line.decode().partition("=")
        if name.startswith("VIRTAX_") or name == "PATH":
            os.environ[name] = value
    family = json.loads((pathlib.Path.home() / f"family-{work}.json").read_text())
    machines = family["forks"][:AT_ONCE]
    # For rl, one machine must be awake, because the tool inspects it.
    run("bash", "-c", f'. "{DEMO}/lib.sh"; only {1 if work == "rl" else AT_ONCE}')

    known = {one["id"]: one for one in kinship("status")}
    held = {one["id"]: one for one in kinship("machines")}
    chain = held[machines[0]]["chain"]
    ours = [one for one in known.values() if one["parent"] in chain and one["share"] > 0 and not one["counts"]["has_other"]]
    if not ours:
        raise SystemExit("this family has no active improvement")
    ids = [one["id"] for one in ours]

    if work != "rl":
        for number, machine in enumerate(machines):
            vmm = run("pgrep", "-f", held[machine]["socket"]).split()
            for pid in vmm:
                run("sudo", "taskset", "-apc", str(number), pid)
            # Wait until the current task ends.
            run("vx", "machine", "exec", machine, "--", "sh", "-c",
                "touch /work/pause; for i in $(seq 60); do [ /progress -nt /work/pause ] && break; sleep 1; done")

    def give(share):
        for one in reversed(ids) if share == 0 else ids:
            kinship("share", one, share)
        time.sleep(0.5)

    if work == "rl":
        found, turns = many_rollouts(give, rounds)
        found["improvements"] = [{"id": one["id"], "author": one["author"]} for one in ours]
        keep(out, work, found, turns)
        return

    def job():
        """The CPU time of each kind of task on each machine."""
        def one(machine):
            return json.loads(run("vx", "machine", "exec", machine, "--", "python3", f"/work/{work}.py", "same", TIMES[work]))
        with concurrent.futures.ThreadPoolExecutor(AT_ONCE) as pool:
            took = list(pool.map(one, machines))
        kinds = {kind: [each[kind]["processor_s"] for each in took] for kind in took[0]}
        return {**kinds, "whole job": [round(sum(all_of_one), 3) for all_of_one in zip(*kinds.values())]}

    turns = []
    try:
        for number in range(rounds):
            turn = {}
            for name, share in (("with", 100), ("without", 0), ("without again", 0), ("with again", 100)):
                give(share)
                turn[name] = job()
            turns.append(turn)
            whole = {name: round(sum(list(each.values())[-1]), 2) for name, each in turn.items()}
            print(f"round {number + 1}: {whole}", flush=True)
    finally:
        give(100)
        for machine in machines:
            run("vx", "machine", "exec", machine, "--", "rm", "-f", "/work/pause")

    found = {"improvements": [{"id": one["id"], "author": one["author"]} for one in ours], "rounds": rounds, "machines": len(machines), "kinds": {}}
    for kind in turns[0]["with"]:
        def pairs(first, second):
            """How much more work `second` does than `first` in the same time, for each round and machine."""
            both = [(a, b) for turn in turns for a, b in zip(turn[first][kind], turn[second][kind])]
            return [a / b for a, b in both]
        gain = pairs("without", "with") + pairs("without again", "with again")
        noise = [abs(one - 1) for one in pairs("without", "without again")]
        before = [value for turn in turns for name in ("without", "without again") for value in turn[name][kind]]
        after = [value for turn in turns for name in ("with", "with again") for value in turn[name][kind]]
        found["kinds"][kind] = {
            "before": round(statistics.median(before), 3), "after": round(statistics.median(after), 3),
            "faster_percent": round((statistics.median(gain) - 1) * 100, 1), "worst_percent": round((min(gain) - 1) * 100, 1),
            "best_percent": round((max(gain) - 1) * 100, 1), "same_against_same_percent": round(statistics.median(noise) * 100, 1),
        }
    keep(out, work, found, turns)


if __name__ == "__main__":
    main()
