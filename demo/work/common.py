"""What the workloads share: pinned libraries, a loop that checks and counts its tasks, and a run of the same tasks
every time, for measuring."""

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
    """Keeps the code of these programs and of every library they load in memory, at one place: as long as Linux may
    drop a page, or move it, nobody can change it for all machines."""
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
            # Read and execute, shared: what atlas looks for.
            at = libc.mmap(None, ctypes.c_size_t(size), 5, 1, opened.fileno(), ctypes.c_long(0))
        if at in (None, 2**64 - 1) or libc.mlock(ctypes.c_void_p(at), ctypes.c_size_t(size)):
            raise OSError(ctypes.get_errno(), f"cannot pin {file}")
        KEPT.append(at)
    return sorted(files)


def run(*words, **more):
    """Runs a program as an agent would. A program that fails ends the task."""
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
    """Tasks picked by chance, by each machine its own. A task that raises, or gives False, is a wrong one."""
    done, wrong, last, units = 0, 0, "", 0
    while True:
        while (WORK / "pause").exists():
            time.sleep(0.2)
        # Forks of one point begin with the same memory: what they do next must come from what they are.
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
    """Every task `times` times, from the same chance. Prints the processor and wall seconds of each kind."""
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
