#!/usr/bin/env python3
"""Rollouts as RL training makes them: a machine from the point, one task with a checked reward, and the machine is gone.
Runs in the lab VM, on the family of `family.sh 1 rl`.

Usage:
  rollouts.py [seconds] [at once]    (default: 60 seconds, 3 at once)
"""

import concurrent.futures
import json
import os
import pathlib
import statistics
import subprocess
import sys
import threading
import time

FAMILY = json.loads((pathlib.Path.home() / f"family-{os.environ.get('KINSHIP_FAMILY') or 'rl'}.json").read_text())
for line in subprocess.check_output(["bash", "-c", ". ~/env; env -0"]).split(b"\0"):
    name, _, value = line.decode().partition("=")
    if name.startswith("VIRTAX_") or name == "PATH":
        os.environ[name] = value


class NoAnswer(RuntimeError):
    """virtax did not do what it was asked: this says nothing about the task."""


def vx(*words, check=True):
    done = subprocess.run(["vx", *words], capture_output=True, text=True)
    if check and done.returncode:
        raise NoAnswer(f"vx {' '.join(words[:3])}: {done.stderr.strip()[-300:]}")
    return done.stdout


def rollout(number):
    """One rollout. Gives the seconds it took to make the machine, for the task, to remove the machine, and the processor
    seconds of the task."""
    name = f"rollout-{os.getpid()}-{number}"
    began = time.monotonic()
    disk = json.loads(vx("disk", "copy", FAMILY["frozen"], "--name", name, "--json"))["id"]
    vx("disk", "wait", disk)
    machine = json.loads(vx("machine", "create", disk, "--point", FAMILY["point"], "--name", name,
                            "--net", f"eth0={FAMILY['net']}", "--egress", "eth0=none", "--wait", "--json"))["id"]
    made = time.monotonic()
    try:
        said = vx("machine", "exec", machine, "--", "bash", "-c",
                  f"TIMEFORMAT='%U %S'; {{ time python3 /work/rl.py rollout {number}; }} 2>&1")
    finally:
        done = time.monotonic()
        vx("machine", "stop", machine, "--force", "--wait", check=False)
        vx("machine", "remove", machine, "--disks", "all", check=False)
    if "right" not in said:
        raise RuntimeError(f"rollout {number}: {said.strip()}")
    # bash writes 1.:00 for 1.9996 s: it rounds up, and carries nothing over.
    processor = sum(float(part.replace(".:00", ".999")) for part in said.split()[-2:])
    return made - began, done - made, time.monotonic() - done, processor


def these(numbers, at_once):
    """These rollouts, and what each took."""
    with concurrent.futures.ThreadPoolExecutor(at_once) as pool:
        return list(pool.map(rollout, numbers))


def rollouts(seconds, at_once):
    """As many as end within `seconds`. A wrong reward ends it all."""
    until = time.monotonic() + seconds
    numbers, lock, took = iter(range(10**9)), threading.Lock(), []

    def go_on():
        while time.monotonic() < until:
            with lock:
                number = next(numbers)
            one = rollout(number)
            if time.monotonic() <= until:
                took.append(one)

    with concurrent.futures.ThreadPoolExecutor(at_once) as pool:
        for one in [pool.submit(go_on) for _ in range(at_once)]:
            one.result()
    made, task, gone, _ = (round(statistics.median(part), 3) for part in zip(*took))
    return {"rollouts": len(took), "a_minute": round(len(took) * 60 / seconds, 1), "wrong": 0, "made_s": made, "task_s": task, "removed_s": gone}


if __name__ == "__main__":
    print(json.dumps(rollouts(float(sys.argv[1]) if len(sys.argv) > 1 else 60, int(sys.argv[2]) if len(sys.argv) > 2 else 3)))
