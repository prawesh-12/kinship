"""Shared code of the workloads: pinned libraries, a loop that checks and counts tasks, and a fixed run of the same
tasks for measurements."""

import ctypes
import json
import os
import pathlib
import random
import re
import shutil
import socket
import subprocess
import sys
import time

WORK = pathlib.Path("/work")
SCRATCH = pathlib.Path("/scratch")
KEPT = []


def pin(programs):
    """Pins the code of these programs, and of every library that they load, in memory. If Linux could drop or move a
    page, it would no longer be the same page in every machine, and Kinship could not change it for all of them."""
    files = set()
    for program in programs:
        files.add(os.path.realpath(program))
        said = subprocess.run(["ldd", program], capture_output=True, text=True).stdout
        files.update(os.path.realpath(found) for found in re.findall(r"(/\S+) \(0x", said))
    libc = ctypes.CDLL(None, use_errno=True)
    libc.mmap.restype = ctypes.c_void_p
    for file in sorted(files):
        size = os.path.getsize(file)
        with open(file, "rb") as opened:
            # Shared mappings with read and execute permission, which is what atlas looks for.
            at = libc.mmap(None, ctypes.c_size_t(size), 5, 1, opened.fileno(), ctypes.c_long(0))
        if at in (None, 2**64 - 1) or libc.mlock(ctypes.c_void_p(at), ctypes.c_size_t(size)):
            raise OSError(ctypes.get_errno(), f"cannot pin {file}")
        KEPT.append(at)
    return sorted(files)


def run(*words, **more):
    """Runs a program as an agent would. If the program fails, the task fails."""
    done = subprocess.run([str(word) for word in words], capture_output=True, text=True, **more)
    if done.returncode:
        raise RuntimeError(f"{words[0]} {words[1] if len(words) > 1 else ''}: exit {done.returncode}: {done.stderr[-300:]}")
    return done.stdout


def scratch(name):
    path = SCRATCH / name
    shutil.rmtree(path, ignore_errors=True)
    path.mkdir(parents=True)
    return path


def processor_seconds():
    now = os.times()
    return now.user + now.system + now.children_user + now.children_system


def go_on_for_ever(tasks, pick):
    """Runs random tasks, in a different order on each machine. A task that raises an exception or returns False counts
    as wrong."""
    done, wrong, last, units = 0, 0, "", 0
    while True:
        while (WORK / "pause").exists():
            time.sleep(0.2)
        # All forks of a point start with the same memory, so the random seed must come from the machine's own identity.
        chance = random.Random(f"{socket.gethostname()} {time.time_ns()}")
        name = pick(chance)
        try:
            found = tasks[name](chance)
        except Exception as why:
            found = False
            with open("/work/wrong.txt", "a") as said:
                said.write(f"{name}: {why}\n")
        done += 1
        wrong += found is False
        units += found if type(found) is int else 1
        last = name
        with open("/progress.new", "w") as out:
            out.write(f"total={done} units={units} last={last} wrong={wrong}\n")
        os.rename("/progress.new", "/progress")


def the_same_every_time(tasks, times):
    """Runs every task `times` times with the same random seed. Prints the CPU and wall-clock seconds of each kind."""
    took = {}
    for turn in range(times):
        for name, task in tasks.items():
            chance = random.Random(f"{name} {turn}")
            wall, own = time.monotonic(), processor_seconds()
            if task(chance) is False:
                sys.exit(f"{name}: a wrong result")
            kept = took.setdefault(name, [0.0, 0.0])
            kept[0] += processor_seconds() - own
            kept[1] += time.monotonic() - wall
    print(json.dumps({name: {"processor_s": round(own, 3), "wall_s": round(wall, 3)} for name, (own, wall) in took.items()}))


def main(tasks, pick, programs):
    if sys.argv[1:2] == ["same"]:
        the_same_every_time(tasks, int(sys.argv[2]))
        return
    if sys.argv[1:2] == ["one"]:
        found = tasks[sys.argv[2]](random.Random(sys.argv[3]))
        print("wrong" if found is False else "right")
        return
    print("\n".join(pin(programs)))
    go_on_for_ever(tasks, pick)
