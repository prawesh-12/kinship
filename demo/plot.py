#!/usr/bin/env python3
"""Draw the two pictures of the README from measure.py's results.json, as SVG.

Usage:
  plot.py results.json OUT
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
    """Round values for an axis from 0 to a little over `most`."""
    for step in (n * 10**power for power in range(-2, 7) for n in (1, 2, 5)):
        if most / step <= 5:
            return [step * n for n in range(int(most / step) + 2)]
    raise SystemExit("nothing to draw")


def frame(title, under, ticks, unit):
    """The surface, the title, and a grid with its values. Also gives where a value lies."""
    top = ticks[-1]

    def at(value):
        return HEIGHT - BOTTOM - value / top * (HEIGHT - TOP - BOTTOM)

    parts = [f'<rect width="{WIDTH}" height="{HEIGHT}" fill="{SURFACE}"/>', text(24, 34, title, 20, INK, weight="600"), text(24, 58, under)]
    for tick in ticks:
        parts.append(f'<line x1="{LEFT}" x2="{WIDTH - RIGHT}" y1="{at(tick):.1f}" y2="{at(tick):.1f}" stroke="{GRID}"/>')
        parts.append(text(LEFT - 10, at(tick) + 5, f"{tick:,.0f}{unit if tick == top else ''}", 14, anchor="end"))
    return parts, at


def save(path, parts, says):
    path.write_text(
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {WIDTH} {HEIGHT}" font-family="system-ui, sans-serif" role="img">'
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
        steps(max(point[2] for point in points)), "",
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
        "Seconds, the middle of 5 runs. New machines also lose what the old ones had in memory.",
        steps(max(value for _, _, values in kinds for value in values)), "",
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
            parts.append(text(outside, top + 5, f"{values[place]:.1f}", 15, INK, "end" if left < middle - 1 else "start"))
    for place, (words, color, _) in enumerate(kinds):
        parts.append(f'<rect x="{WIDTH - 300}" y="{24 + 22 * place}" width="12" height="12" rx="3" fill="{color}"/>')
        parts.append(text(WIDTH - 280, 35 + 22 * place, words, 14))
    save(path, parts, "Seconds until 5 and 10 machines have the faster function, by Kinship and by making new machines")


def main():
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    results = json.loads(pathlib.Path(sys.argv[1]).read_text())
    out = pathlib.Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    if "timeline" in results:
        work(results["timeline"], out / "work-over-time.svg")
    if "delivery" in results and "restart" in results:
        bars(results["delivery"], results["restart"], out / "delivery-against-restart.svg")


if __name__ == "__main__":
    main()
