#!/usr/bin/env python3
"""Measures Kinship in the lab. Each part adds its numbers to OUT/results.json and rewrites OUT/table.md.

Usage:
  measure.py OUT [part ...]      (default: all parts except judge)

The judge part needs a family without improvements, because the wrong versions that it judges need free space. All other
parts need adler32_z and crc32_z at share 100.
"""

import concurrent.futures
import datetime
import json
import os
import pathlib
import re
import statistics
import subprocess
import sys
import tempfile
import time

DEMO = pathlib.Path(__file__).resolve().parent
FUNCTIONS = DEMO.parent / "functions/libz.so.1"
FAMILY = json.loads((pathlib.Path.home() / "family.json").read_text())
FORKS = FAMILY["forks"]
for line in subprocess.check_output(["bash", "-c", ". ~/env; env -0"]).split(b"\0"):
    name, _, value = line.decode().partition("=")
    if name.startswith("VIRTAX_") or name == "PATH":
        os.environ[name] = value


def run(*words, ok=(0,), text=None):
    done = subprocess.run([str(one) for one in words], capture_output=True, text=True, input=text)
    if done.returncode not in ok:
        raise SystemExit(f"{words}: exit {done.returncode}: {done.stderr}")
    return done.stdout


def vx(*words, **more):
    return run("vx", *words, **more)


def kinship(*words, **more):
    return json.loads(run(DEMO / "vm/k", "--json", *words, **more) or "null")


def lib(call):
    return run("bash", "-c", f'. "{DEMO}/lib.sh"; {call}').split()


def middle(all_of_them):
    return {"middle": round(statistics.median(all_of_them), 3), "worst": round(max(all_of_them), 3), "runs": len(all_of_them)}


def status():
    return kinship("status")


def newest(function):
    """The active improvement of this function."""
    found = [one for one in status() if one["share"] > 0 and one["id"].startswith(function + "-") and not one["counts"]["has_other"]]
    if not found:
        raise SystemExit(f"there is no active improvement of {function}")
    return found[-1]["id"]


def progress(machine):
    words = vx("machine", "exec", machine, "--", "cat", "/progress").split()
    return {key: int(value) for key, value in (word.split("=") for word in words)}


def rates(machines, times=10):
    """The median of `times` readings of each of these machines."""
    seen = {"adler": [], "crc": [], "unpack": []}
    for _ in range(times):
        for machine in machines:
            now = progress(machine)
            for key, all_of_them in seen.items():
                all_of_them.append(now[key])
        time.sleep(1)
    return {key: round(statistics.median(all_of_them)) for key, all_of_them in seen.items()}


def lower():
    """The improvement that the other one rests on. Withdrawing it withdraws both."""
    records = status()
    ids = [newest("adler32_z"), newest("crc32_z")]
    rests = {one["id"]: one["rests_on"] for one in records}
    return ids if ids[0] in rests[ids[1]] else ids[::-1]


def delivery():
    found = {}
    first, second = lower()
    for count in (n for n in (5, 10, 20) if n <= len(FORKS)):
        lib(f"only {count}")
        took, back = [], []
        for _ in range(5):
            began = time.monotonic()
            said = subprocess.run([DEMO / "vm/k", "share", first, "0"], capture_output=True, text=True, check=True).stderr
            # The command also waits until the record is on disk. If that is slow, it reports separately when the doors
            # closed.
            closed = re.search(r"doors were closed after ([0-9.]+) s", said)
            back.append(float(closed[1]) if closed else time.monotonic() - began)
            took.append(kinship("share", first, 100)["seconds"])
        found[count] = {"given_s": middle(took), "taken_s": middle(back)}
    kinship("share", second, 100)
    return found


def restart():
    """The alternative to Kinship: a new point of a machine that has the faster library, and new forks of it."""
    lib("only 1")
    found = {}
    for count in (n for n in (5, 10) if n <= len(FORKS)):
        took = []
        for turn in range(5):
            began = time.monotonic()
            point = json.loads(vx("machine", "capture", FORKS[0], "--name", f"measure-{os.getpid()}-{count}-{turn}", "--json"))["id"]
            vx("point", "wait", point)
            disk = lib(f"frozen_disk {point}")[0]
            with concurrent.futures.ThreadPoolExecutor(5) as pool:
                names = [f"measure-{os.getpid()}-{count}-{turn}-{n}" for n in range(count)]
                forks = list(pool.map(lambda name: lib(f"fork_of {point} {disk} {name}")[0], names))
                took.append(time.monotonic() - began)
                list(pool.map(lambda fork: lib(f"remove {fork} || true"), forks))
            vx("point", "remove", point)
        found[count] = {"made_s": middle(took)}
    return found


def insert():
    """The time between inserting the code layer and the door layer, from the worker's log. It covers one insert and its
    bookkeeping."""
    log = run("sudo", "journalctl", "-u", "virtax-worker", "--no-pager", "-o", "cat")
    code, took = {}, []
    for line in re.sub(r"\x1b\[[0-9;]*m", "", log).splitlines():
        found = re.match(r'(\S+) .*changed as it runs id=(\S+) .*Insert { layer: "\S+\.(code|door)"', line)
        if not found:
            continue
        at = datetime.datetime.fromisoformat(found[1])
        if found[3] == "code":
            code[found[2]] = at
        elif found[2] in code:
            took.append((at - code.pop(found[2])).total_seconds() * 1000)
    return {"insert_ms": middle(took)}


def pause():
    """The longest pause of a program in the machine, with and without improvements coming and going."""
    machines = FORKS[:5]
    lib("only 5")
    first, second = lower()
    for machine in machines:
        vx("machine", "fs", "write", machine, "/tmp/gap.py", text=(DEMO / "gap.py").read_text())
    found = {}
    for kind in ("without", "with"):
        with concurrent.futures.ThreadPoolExecutor(5) as pool:
            asked = [pool.submit(vx, "machine", "exec", machine, "--", "python3", "/tmp/gap.py", "25") for machine in machines]
            changes = 0
            while kind == "with" and not all(one.done() for one in asked):
                kinship("share", first, 0)
                kinship("share", first, 100)
                kinship("share", second, 100)
                changes += 3
            seen = [json.loads(one.result()) for one in asked]
        found[kind] = {
            "middle_ms": round(statistics.median(one["middle"] for one in seen), 3),
            "longest_ms": middle([one["largest"][0] for one in seen]),
            "changes": changes,
        }
    return found


def speed():
    lib("only 5")
    first, second = lower()
    after = rates(FORKS[:5])
    kinship("share", first, 0)
    time.sleep(3)
    before = rates(FORKS[:5])
    kinship("share", first, 100)
    kinship("share", second, 100)
    return {"before": before, "after": after}


def memory():
    records = [json.loads(run("sudo", "cat", path)) for path in run("sudo", "find", "/var/lib/virtax/worker/kinship", "-name", "*.json").split()]
    records = [one for one in records if one["parent"].startswith(FAMILY["parent"])]
    pages = sum(len({(edit["layer"], edit["page"]) for edit in one["edits"] + one.get("stones", [])}) for one in records if one["share"] > 0)
    return {"shared_kib": pages * 4, "written_into_each_kib": pages * 4 * len(FORKS), "machines": len(FORKS)}


JUDGEMENTS = {"adler32_z": 30, "crc32_z": 10}
JUDGED_CALLS = 1000


def judge():
    """How many live calls it takes to catch each wrong version, judged at different moments of the family's work. Also
    how often a shorter judgement would have missed it."""
    lib("only 3")
    found = {}
    with tempfile.TemporaryDirectory() as made:
        for function in ("adler32_z", "crc32_z"):
            card = FUNCTIONS / function / "card.json"
            wrong = sorted((FUNCTIONS / function / "versions").glob("wrong-*.c"))
            for source in wrong:
                # Create the folder as this user, so that files written there by root can be deleted.
                (pathlib.Path(made) / source.stem).mkdir()
                kinship("gate", card, source, "-o", pathlib.Path(made) / source.stem)
            bins = [pathlib.Path(made) / source.stem / "new.bin" for source in wrong]
            shown = {source.stem: [] for source in wrong}
            turn = 0
            while len(shown[wrong[0].stem]) < JUDGEMENTS[function]:
                turn += 1
                verdicts = kinship("judge", card, *bins, "--from", FORKS[turn % 3], "--calls", JUDGED_CALLS, ok=(0, 1))
                if not verdicts and turn < 3 * JUDGEMENTS[function]:
                    print("no verdict, so judging again", file=sys.stderr)
                    continue
                for source, verdict in zip(wrong, verdicts):
                    shown[source.stem].append(sorted(one["call"] for one in verdict["different"] + verdict["not_finished"]))
                print(function, turn, {name: len(calls[-1]) for name, calls in shown.items()}, file=sys.stderr, flush=True)
            for name, all_of_them in shown.items():
                first = [calls[0] if calls else None for calls in all_of_them]
                caught = [one for one in first if one is not None]
                missed = {}
                for calls in (100, 300, 1000):
                    windows = [(shows, at) for shows in all_of_them for at in range(0, JUDGED_CALLS, calls) if at + calls <= JUDGED_CALLS]
                    missed[f"{calls}_calls"] = [sum(not any(at <= one < at + calls for one in shows) for shows, at in windows), len(windows)]
                found[f"{function} {name}"] = {"judgements": len(all_of_them), "calls_each": JUDGED_CALLS, "first_wrong_call": middle(caught) if caught else None,
                                               "wrong_calls": sum(map(len, all_of_them)), "missed_of": missed}
    return found


def verdicts():
    paths = run("sudo", "find", "/var/lib/kinship", "-name", "verdict*.json").split()
    return [json.loads(run("sudo", "cat", path)) for path in paths]


def control():
    every = verdicts()
    return {"verdicts": len(every), "calls": sum(one["judged"] for one in every),
            "old_against_old_different": sum(one["old_against_old_different"] for one in every)}


def stop():
    every = [one for one in verdicts() if one["judged"] >= 100]
    return {"middle_ms": middle([one["median_stop_ms"] for one in every]), "longest_ms": middle([one["max_stop_ms"] for one in every])}


def observer():
    """The work of five machines with `top` running and without it, in turns."""
    lib("only 5")
    without, with_it, same = [], [], []
    for _ in range(5):
        before = rates(FORKS[:5])
        sampling = subprocess.Popen([DEMO / "vm/k", "top", "--seconds", "20"], stdout=subprocess.DEVNULL)
        time.sleep(1)
        with_it.append(rates(FORKS[:5]))
        sampling.wait()
        after = rates(FORKS[:5])
        without += [before, after]
        same.append(after["unpack"] / before["unpack"])
    middle_of = lambda turns: {key: round(statistics.median(turn[key] for turn in turns)) for key in turns[0]}
    return {"without": middle_of(without), "with": middle_of(with_it),
            "same_against_same_percent": round(statistics.median(abs(one - 1) for one in same) * 100, 1)}


def tries():
    found = {}
    for path in run("sudo", "find", "/var/lib/kinship/tries", "-name", "reason.txt").split():
        folder = pathlib.Path(path).parent
        author = run("sudo", "cat", folder / "author.txt", ok=(0, 1)).strip()
        kept = found.setdefault(f"{folder.parent.name} by {author}", {"accepted": 0, "refused": 0})
        kept["accepted" if run("sudo", "cat", path).startswith("accepted") else "refused"] += 1
    return found


def watch():
    lines = run("sudo", "find", "/var/lib/kinship", "-name", "log.txt", "-exec", "cat", "{}", "+").splitlines()
    mine = [one for one in map(json.loads, lines) if one["by"] == "watch"]
    return {"rounds": len(mine), "calls": sum(one.get("calls", 0) for one in mine), "withdrawn": sum(one["what"] == "withdrawn" for one in mine)}


def scout():
    lib("only 3")
    card = FUNCTIONS / "adler32_z/card.json"
    found = {}
    for kind, origin in (("of_the_point", []), ("of_a_running_relative", ["--from", FORKS[0]])):
        took = []
        for _ in range(5):
            began = time.monotonic()
            kinship("capture", card, "--calls", 1, "--check", *origin)
            took.append(time.monotonic() - began)
        found[kind + "_s"] = middle(took)
    vx("machine", "fs", "write", FORKS[0], "/tmp/gap.py", text=(DEMO / "gap.py").read_text())
    with concurrent.futures.ThreadPoolExecutor(1) as pool:
        asked = pool.submit(vx, "machine", "exec", FORKS[0], "--", "python3", "/tmp/gap.py", "20")
        time.sleep(2)
        kinship("capture", card, "--calls", 1, "--check", "--from", FORKS[0])
        found["relative_stood_still_ms"] = json.loads(asked.result())["largest"][0]
    return found


def timeline():
    """The decompression speed of each running fork, second by second, while the improvements reach one fork and then
    all."""
    lib("only 5")
    machines = FORKS[:5]
    first, second = lower()
    kinship("share", first, 0)
    time.sleep(3)
    began, points, marks = time.monotonic(), [], []

    def look(until):
        while time.monotonic() - began < until:
            at = round(time.monotonic() - began, 1)
            with concurrent.futures.ThreadPoolExecutor(5) as pool:
                for machine, now in zip(machines, pool.map(progress, machines)):
                    points.append([at, machines.index(machine) + 1, now["unpack"], now["total"], now["wrong"]])
            time.sleep(1)

    look(12)
    few = next(share for share in range(1, 100) if kinship("share", first, share)["has_it"] > 0)
    kinship("share", second, few)
    marks.append([round(time.monotonic() - began, 1), "some forks get it"])
    look(marks[-1][0] + 14)
    marks.append([round(time.monotonic() - began, 1), "all forks get it"])
    kinship("share", first, 100)
    kinship("share", second, 100)
    look(marks[-1][0] + 16)
    return {"points": points, "marks": marks}


PARTS = {one.__name__: one for one in (delivery, restart, timeline, insert, pause, speed, memory, judge, control, stop, observer, tries, watch, scout)}


def rows(name, value, before=""):
    """One table row per number, including nested ones."""
    if isinstance(value, dict) and "runs" in value:
        yield f"| {name} | {before} | {value['middle']} | {value['worst']} | {value['runs']} |"
    elif isinstance(value, dict):
        for key, inner in value.items():
            yield from rows(name, inner, f"{before} {key}".strip().replace("_", " "))
    else:
        yield f"| {name} | {before} | {value} | | |"


def main():
    if len(sys.argv) < 2 or any(part not in PARTS for part in sys.argv[2:]):
        raise SystemExit(f"{__doc__}\nparts: {' '.join(PARTS)}")
    out = pathlib.Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    kept = out / "results.json"
    results = json.loads(kept.read_text()) if kept.exists() else {}
    for part in sys.argv[2:] or [one for one in PARTS if one != "judge"]:
        began = time.monotonic()
        results[part] = PARTS[part]()
        results["made_on"] = {
            "processor": next(line.split(":")[1].strip() for line in open("/proc/cpuinfo") if line.startswith("model name")),
            "processors": os.cpu_count(), "linux": os.uname().release, "forks": len(FORKS), "date": time.strftime("%Y-%m-%d"),
        }
        kept.write_text(json.dumps(results, indent=2) + "\n")
        print(f"{part}: {time.monotonic() - began:.0f} s  {json.dumps(results[part])[:600]}", flush=True)
    made_on = results["made_on"]
    text = [
        "# What was measured", "",
        f"{made_on['processor']}, {made_on['processors']} processors, Linux {made_on['linux']}, {made_on['forks']} forks, {made_on['date']}.",
        "All of it ran in a VM inside a laptop. Machines inside a VM are slower than on a server.", "",
        "| Part | What | Middle or value | Worst | Runs |", "|---|---|---|---|---|",
        *(line for part in PARTS if part in results and part != "timeline" for line in rows(part, results[part])),
    ]
    (out / "table.md").write_text("\n".join(text) + "\n")


if __name__ == "__main__":
    main()
