#!/usr/bin/env python3
"""How much a whole job gains: the same tasks on the same machines, with the family's improvements given and taken by
turns. Run demo/vm/pin.sh on the computer first.

Usage:
  measure_work.py OUT agent|data|rl [rounds]    (default: 5 rounds)

Each round is with, without, without, with. The two neighbours without say how much two readings of the same differ.
Processor seconds count, not the wall clock's. For rl it is finished rollouts, of new machines each time, and the middle
of how long a task took in its machine, by the wall clock.
"""

import concurrent.futures
import json
import os
import pathlib
import statistics
import subprocess
import sys
import time

DEMO = pathlib.Path(__file__).resolve().parent
AT_ONCE = 3
# The clock of processor time ticks every 0.01 s: a turn has to take some seconds.
TIMES = {"agent": 3, "data": 20}


def run(*words):
    done = subprocess.run([str(one) for one in words], capture_output=True, text=True)
    if done.returncode:
        raise SystemExit(f"{words}: exit {done.returncode}: {done.stderr}")
    return done.stdout


def kinship(*words):
    return json.loads(run(DEMO / "vm/k", "--json", *words) or "null")


def main():
    if len(sys.argv) < 3 or sys.argv[2] not in ("agent", "data", "rl"):
        raise SystemExit(__doc__)
    out, work = pathlib.Path(sys.argv[1]), sys.argv[2]
    rounds = int(sys.argv[3]) if len(sys.argv) > 3 else 5
    os.environ["KINSHIP_FAMILY"] = work
    for line in subprocess.check_output(["bash", "-c", ". ~/env; env -0"]).split(b"\0"):
        name, _, value = line.decode().partition("=")
        if name.startswith("VIRTAX_") or name == "PATH":
            os.environ[name] = value
    family = json.loads((pathlib.Path.home() / f"family-{work}.json").read_text())
    machines = family["forks"][:AT_ONCE]
    # rl needs one relative awake, for the tool to look at.
    run("bash", "-c", f'. "{DEMO}/lib.sh"; only {1 if work == "rl" else AT_ONCE}')

    known = {one["id"]: one for one in kinship("status")}
    held = {one["id"]: one for one in kinship("machines")}
    chain = held[machines[0]]["chain"]
    ours = [one for one in known.values() if one["parent"] in chain and one["share"] > 0 and not one["counts"]["has_other"]]
    if not ours:
        raise SystemExit("this family has no improvement that is given out")
    ids = [one["id"] for one in ours]

    if work != "rl":
        for number, machine in enumerate(machines):
            vmm = run("pgrep", "-f", held[machine]["socket"]).split()
            for pid in vmm:
                run("sudo", "taskset", "-apc", str(number), pid)
            # The task that is running now ends, and says so.
            run("vx", "machine", "exec", machine, "--", "sh", "-c",
                "touch /work/pause; for i in $(seq 60); do [ /progress -nt /work/pause ] && break; sleep 1; done")

    def give(share):
        for one in reversed(ids) if share == 0 else ids:
            kinship("share", one, share)
        time.sleep(0.5)

    def job():
        """What every kind of task took on each machine."""
        if work == "rl":
            found = json.loads(run(DEMO / "rollouts.py", 60, AT_ONCE))
            return {"seconds of the task": [found["task_s"]], "rollouts a minute": [found["a_minute"]]}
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
        if work != "rl":
            for machine in machines:
                run("vx", "machine", "exec", machine, "--", "rm", "-f", "/work/pause")

    found = {"improvements": [{"id": one["id"], "author": one["author"]} for one in ours], "rounds": rounds, "machines": len(machines) if work != "rl" else AT_ONCE, "kinds": {}}
    for kind in turns[0]["with"]:
        def pairs(first, second):
            """How many times as much work `second` does as `first`, for each round and machine."""
            both = [(a, b) for turn in turns for a, b in zip(turn[first][kind], turn[second][kind])]
            return [b / a if kind == "rollouts a minute" else a / b for a, b in both]
        gain = pairs("without", "with") + pairs("without again", "with again")
        noise = [abs(one - 1) for one in pairs("without", "without again")]
        before = [value for turn in turns for name in ("without", "without again") for value in turn[name][kind]]
        after = [value for turn in turns for name in ("with", "with again") for value in turn[name][kind]]
        found["kinds"][kind] = {
            "before": round(statistics.median(before), 3), "after": round(statistics.median(after), 3),
            "faster_percent": round((statistics.median(gain) - 1) * 100, 1), "worst_percent": round((min(gain) - 1) * 100, 1),
            "best_percent": round((max(gain) - 1) * 100, 1), "same_against_same_percent": round(statistics.median(noise) * 100, 1),
        }
    out.mkdir(parents=True, exist_ok=True)
    kept = out / "work.json"
    results = json.loads(kept.read_text()) if kept.exists() else {}
    results[work] = found
    kept.write_text(json.dumps(results, indent=2) + "\n")
    print(json.dumps(found, indent=1))


if __name__ == "__main__":
    main()
