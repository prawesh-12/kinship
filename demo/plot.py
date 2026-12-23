#!/usr/bin/env python3
"""Render simple dependency-free SVG charts from Kinship results.json."""

import json
import sys
from pathlib import Path


def render_bars_svg(title: str, bars: list[tuple[str, float, str]], out_path: Path) -> None:
    width, height = 720, 320
    margin_l, margin_r, margin_t, margin_b = 70, 30, 50, 55
    plot_w = width - margin_l - margin_r
    plot_h = height - margin_t - margin_b
    max_val = max((v for _, v, _ in bars), default=1.0) or 1.0

    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}">',
        '<rect width="100%" height="100%" fill="#111827"/>',
        f'<text x="{width // 2}" y="30" fill="#f9fafb" font-family="sans-serif" font-size="18" text-anchor="middle">{title}</text>',
    ]

    bar_w = plot_w / max(len(bars), 1) * 0.6
    step = plot_w / max(len(bars), 1)
    for i, (label, val, color) in enumerate(bars):
        bh = (val / max_val) * plot_h
        x = margin_l + i * step + (step - bar_w) / 2
        y = margin_t + plot_h - bh
        parts.append(f'<rect x="{x:.1f}" y="{y:.1f}" width="{bar_w:.1f}" height="{bh:.1f}" fill="{color}" rx="4"/>')
        parts.append(
            f'<text x="{x + bar_w / 2:.1f}" y="{y - 6:.1f}" fill="#e5e7eb" '
            f'font-family="sans-serif" font-size="12" text-anchor="middle">{val:.1f}</text>'
        )
        parts.append(
            f'<text x="{x + bar_w / 2:.1f}" y="{height - 25}" fill="#d1d5db" '
            f'font-family="sans-serif" font-size="12" text-anchor="middle">{label}</text>'
        )

    parts.append("</svg>\n")
    out_path.write_text("\n".join(parts))


def main() -> int:
    if len(sys.argv) != 3:
        print(f"Usage: {sys.argv[0]} <results.json> <out_dir>", file=sys.stderr)
        return 2

    results_path = Path(sys.argv[1])
    out_dir = Path(sys.argv[2])
    out_dir.mkdir(parents=True, exist_ok=True)
    data = json.loads(results_path.read_text())

    delivery = data.get("delivery", {})
    bars = []
    for n in ("5", "10", "20"):
        if n in delivery:
            bars.append((f"delivery N={n}", float(delivery[n].get("apply_ms", 0)), "#22c55e"))
            bars.append((f"restart N={n}", float(delivery[n].get("restart_ms", 0)), "#ef4444"))
    if bars:
        render_bars_svg("Delivery vs Restart (ms)", bars, out_dir / "delivery-vs-restart.svg")

    speed = data.get("speed", {})
    if speed:
        sbars = [
            ("adler old", float(speed.get("adler_old", 0)), "#64748b"),
            ("adler new", float(speed.get("adler_new", 0)), "#22c55e"),
            ("crc old", float(speed.get("crc_old", 0)), "#64748b"),
            ("crc new", float(speed.get("crc_new", 0)), "#3b82f6"),
        ]
        render_bars_svg("Throughput (MB/s)", sbars, out_dir / "throughput.svg")

    return 0


if __name__ == "__main__":
    sys.exit(main())
