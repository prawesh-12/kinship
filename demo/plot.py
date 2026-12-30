#!/usr/bin/env python3
"""Draws the README's charts as SVG files, from results.json of measure.py or work.json of measure_work.py.

Usage:
  plot.py results.json|work.json OUT
"""

import json
import pathlib
import sys

INK, QUIET, GRID, SURFACE = "#191919", "#666666", "#e4e4e4", "#ffffff"
BLUE, ORANGE = "#257de0", "#f47230"
WIDTH, HEIGHT = 960, 480
LEFT, RIGHT, TOP, BOTTOM = 76, 40, 84, 56


def text(x, y, words, size=15, ink=QUIET, anchor="start", weight="400"):
    return f'<text x="{x:.1f}" y="{y:.1f}" font-size="{size}" fill="{ink}" text-anchor="{anchor}" font-weight="{weight}">{words}</text>'


def steps(most):
    """Round axis values from 0 to just above `most`."""
    for step in (n * 10**power for power in range(-2, 7) for n in (1, 2, 5)):
        if most / step <= 5:
            return [step * n for n in range(int(most / step) + 2)]
    raise SystemExit("nothing to draw")


def frame(title, under, ticks):
    """Draws the background, the title, and the grid with its labels. Also returns a function that maps a value to its
    position."""
    top = ticks[-1]
    digits = 1 if ticks[1] < 1 else 0

    def at(value):
        return HEIGHT - BOTTOM - value / top * (HEIGHT - TOP - BOTTOM)

    parts = [f'<rect width="{WIDTH}" height="{HEIGHT}" fill="{SURFACE}"/>', text(24, 34, title, 20, INK, weight="600"), text(24, 58, under)]
    for tick in ticks:
        parts.append(f'<line x1="{LEFT}" x2="{WIDTH - RIGHT}" y1="{at(tick):.1f}" y2="{at(tick):.1f}" stroke="{GRID}"/>')
        parts.append(text(LEFT - 10, at(tick) + 5, f"{tick:,.{digits}f}", 14, anchor="end"))
    return parts, at


def save(path, parts, says, tall=HEIGHT):
    path.write_text(
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {WIDTH} {tall}" font-family="system-ui, sans-serif" role="img">'
        f"<title>{says}</title>" + "\n".join(parts) + "</svg>\n"
    )
    print(path)


def work(timeline, path):
    points, marks = timeline["points"], timeline["marks"]
    forks = sorted({point[1] for point in points})
    end = max(point[0] for point in points)
    parts, y = frame(
        f"{len(forks)} running machines get a faster function at once",
        "What each machine unzips, in MB/s. One line is one machine. None was restarted.",
        steps(max(point[2] for point in points)),
    )

    def x(seconds):
        return LEFT + seconds / end * (WIDTH - LEFT - RIGHT)

    for at, words in marks:
        parts.append(f'<line x1="{x(at):.1f}" x2="{x(at):.1f}" y1="{TOP}" y2="{HEIGHT - BOTTOM}" stroke="{QUIET}" stroke-width="1.5" stroke-dasharray="6 4"/>')
        parts.append(text(x(at) + 8, TOP + 14, words, 15, INK))
    for fork in forks:
        line = " ".join(f"{x(point[0]):.1f},{y(point[2]):.1f}" for point in points if point[1] == fork)
        parts.append(f'<polyline points="{line}" fill="none" stroke="{BLUE}" stroke-width="2" stroke-linejoin="round" stroke-linecap="round" stroke-opacity="0.75"/>')
    for second in range(0, int(end) + 1, 10):
        parts.append(text(x(second), HEIGHT - BOTTOM + 24, f"{second} s", 14, anchor="middle"))
    save(path, parts, "Unzipping speed of each running machine over time, rising as the improvement arrives")


def bars(delivery, restart, path):
    counts = sorted(set(delivery) & set(restart), key=int)
    kinds = [("Kinship, into running machines", BLUE, [delivery[count]["given_s"]["middle"] for count in counts]),
             ("New machines from a new point", ORANGE, [restart[count]["made_s"]["middle"] for count in counts])]
    parts, y = frame(
        "Until the last machine has the faster function",
        "Seconds, the middle of 5 runs. New machines lose the work of the old ones.",
        steps(max(value for _, _, values in kinds for value in values)),
    )
    wide = (WIDTH - LEFT - RIGHT) / len(counts)
    for place, count in enumerate(counts):
        middle = LEFT + wide * (place + 0.5)
        parts.append(text(middle, HEIGHT - BOTTOM + 24, f"{count} machines", 15, INK, "middle"))
        for (_, color, values), left in zip(kinds, (middle - 25, middle + 1)):
            top, base = y(values[place]), y(0)
            round_by = min(4, base - top)
            parts.append(f'<path d="M{left} {base:.1f}V{top + round_by:.1f}q0 {-round_by:.1f} {round_by:.1f} {-round_by:.1f}h{24 - 2 * round_by:.1f}'
                         f'q{round_by:.1f} 0 {round_by:.1f} {round_by:.1f}V{base:.1f}z" fill="{color}"/>')
            outside = left - 6 if left < middle - 1 else left + 30
            parts.append(text(outside, top + 5, f"{values[place]:.2f}", 15, INK, "end" if left < middle - 1 else "start"))
    for place, (words, color, _) in enumerate(kinds):
        parts.append(f'<rect x="{WIDTH - 260}" y="{24 + 22 * place}" width="12" height="12" rx="3" fill="{color}"/>')
        parts.append(text(WIDTH - 240, 35 + 22 * place, words, 14))
    save(path, parts, "Seconds until 5, and 10, machines have the faster function, by Kinship and by making new machines")


def jobs(results, path):
    """One row per kind of work: the median gain, and a line from the worst round to the best."""
    names = {"agent": "AI agents", "data": "Data preparation", "rl": "RL rollouts"}
    kinds = {"clone": "git clone, checkout, fsck", "test": "clone and run the tests", "unpack": "unpack archives", "install": "pip install",
             "whole job": "whole job", "one rollout": "one rollout"}
    rows = [(names[work], kinds[kind], found) for work in names if work in results for kind in ("whole job", *kinds)
            if (found := results[work]["kinds"].get(kind))]
    for _, _, found in rows:
        # RL has many short rounds. It shows a confidence interval for the mean instead of the worst and best rounds.
        found.setdefault("worst_percent", found.get("low_percent"))
        found.setdefault("best_percent", found.get("high_percent"))
    # The data family has only one kind of task, so that task is the whole job.
    rows = list(dict.fromkeys((work, kind, json.dumps(found)) for work, kind, found in rows))
    rows = [(work, kind, json.loads(found)) for work, kind, found in rows]
    values = [found[key] for _, _, found in rows for key in ("worst_percent", "best_percent")]
    low, high = min(-5, 5 * (min(values) // 5)), 5 * (max(values) // 5 + 1)
    left, line, top = 330, 40, 100
    tall = top + line * len(rows) + 44

    def x(percent):
        return left + (percent - low) / (high - low) * (WIDTH - left - 90)

    parts = [f'<rect width="{WIDTH}" height="{tall}" fill="{SURFACE}"/>',
             text(24, 34, "How much more work the same processor does", 20, INK, weight="600"),
             text(24, 58, "In percent. A dot is the median, a line goes from the worst round to the best. For RL: the mean, and its 95% range.")]
    for tick in range(int(low), int(high) + 1, 5):
        parts.append(f'<line x1="{x(tick):.1f}" x2="{x(tick):.1f}" y1="{top - 16}" y2="{tall - 40}" stroke="{QUIET if tick == 0 else GRID}"/>')
        if tick % (10 if high - low > 50 else 5) == 0:
            parts.append(text(x(tick), tall - 18, f"{tick}%", 14, anchor="middle"))
    before = ""
    for place, (work, kind, found) in enumerate(rows):
        y = top + line * place + 8
        whole = kind in ("whole job", "one rollout")
        if work != before:
            parts.append(text(24, y + 5, work, 15, INK, weight="600"))
            before = work
        parts.append(text(left - 14, y + 5, kind, 15, INK if whole else QUIET, "end", "600" if whole else "400"))
        parts.append(f'<line x1="{x(found["worst_percent"]):.1f}" x2="{x(found["best_percent"]):.1f}" y1="{y}" y2="{y}" stroke="{BLUE}" stroke-width="{4 if whole else 2}" stroke-linecap="round" stroke-opacity="0.45"/>')
        parts.append(f'<circle cx="{x(found["faster_percent"]):.1f}" cy="{y}" r="{7 if whole else 5}" fill="{BLUE}"/>')
        parts.append(text(WIDTH - 24, y + 5, f'{found["faster_percent"]:+.1f}%'.replace("-", "\u2212"), 15, INK, "end", "600" if whole else "400"))
    save(path, parts, "How much more work each workload does, from the worst round to the best", tall)


def main():
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    results = json.loads(pathlib.Path(sys.argv[1]).read_text())
    out = pathlib.Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    if "agent" in results:
        jobs(results, out / "whole-jobs.svg")
    if "timeline" in results:
        work(results["timeline"], out / "work-over-time.svg")
    if "delivery" in results and "restart" in results:
        bars(results["delivery"], results["restart"], out / "delivery-against-restart.svg")


if __name__ == "__main__":
    main()
