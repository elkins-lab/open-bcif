"""Render benchmark results as an SVG bar chart (no plotting library needed).

Usage: python plot.py [--results results/results.json] [--out ../docs/src/benchmark.svg]
"""

from __future__ import annotations

import argparse
import json
from html import escape
from pathlib import Path

HERE = Path(__file__).resolve().parent

# Reference palette, categorical slot 1, with its own light and dark steps.
STYLE = """
.surface { fill: #ffffff; }
.bar { fill: #257de0; }
.label { fill: #191919; }
.muted { fill: #666666; }
.axis { stroke: #d9d9d9; }
@media (prefers-color-scheme: dark) {
  .surface { fill: #191919; }
  .bar { fill: #338ced; }
  .label { fill: #efefef; }
  .muted { fill: #9c9c9c; }
  .axis { stroke: #444444; }
}
text { font-family: -apple-system, "Segoe UI", Helvetica, Arial, sans-serif; font-size: 13px; }
.title { font-size: 15px; font-weight: 600; }
"""


def bar_path(x: float, y: float, width: float, height: float, radius: float = 4) -> str:
    """A bar square at the baseline with a rounded data end."""
    r = min(radius, width / 2, height / 2)
    return (
        f"M{x:.1f},{y:.1f} h{width - r:.1f} a{r},{r} 0 0 1 {r},{r} "
        f"v{height - 2 * r:.1f} a{r},{r} 0 0 1 {-r},{r} h{-(width - r):.1f} z"
    )


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--results", type=Path, default=HERE / "results" / "results.json")
    parser.add_argument("--out", type=Path, default=HERE.parent / "docs" / "src" / "benchmark.svg")
    args = parser.parse_args()

    results = json.loads(args.results.read_text())
    sample = [f for f in results["files"].values() if f["group"] == "sample"]
    readers = list(sample[0]["readers"])
    rows = []
    for reader in readers:
        runs = [f["readers"][reader] for f in sample]
        failed = sum("ms" not in r for r in runs)
        total_s = sum(r["ms"] for r in runs if "ms" in r) / 1000
        rows.append((reader, total_s, failed))

    machine = results["machine"]
    width, label_w, bar_h, gap, top = 720, 170, 22, 14, 62
    plot_w = width - label_w - 120
    # Readers measured under a different numpy than the main run get a footnote.
    envs = results.get("environments", {})
    notes = [
        f"{r} measured with NumPy {e['numpy']} (it fails on NumPy 2)"
        for r, e in envs.items()
        if r in readers and e["numpy"] != machine["numpy"]
    ]
    height = top + len(rows) * (bar_h + gap) + 24 + 18 * len(notes)
    longest = max((t for _, t, failed in rows if failed == 0), default=1)

    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" '
        f'viewBox="0 0 {width} {height}" role="img" aria-labelledby="t d">',
        f"<style>{STYLE}</style>",
        f'<title id="t">Time to decode atom_site for {len(sample)} random PDB entries</title>',
        '<desc id="d">'
        + escape(
            "; ".join(
                f"{r}: {'fails on %d files' % failed if failed else '%.2f s' % t}"
                for r, t, failed in rows
            )
        )
        + "</desc>",
        f'<rect class="surface" width="{width}" height="{height}" rx="6"/>',
        f'<text class="label title" x="16" y="28">Decode atom_site from '
        f"{len(sample)} random PDB entries (total time, lower is better)</text>",
        f'<text class="muted" x="16" y="48">{escape(machine["cpu"])}, '
        f'{machine["cpu_count"]} cores, Python {machine["python"]}</text>',
    ]
    x0 = label_w
    for i, (reader, total_s, failed) in enumerate(rows):
        y = top + i * (bar_h + gap)
        mid = y + bar_h / 2 + 4.5
        parts.append(
            f'<text class="label" x="{x0 - 10}" y="{mid:.1f}" text-anchor="end">{escape(reader)}</text>'
        )
        if failed:
            parts.append(
                f'<text class="muted" x="{x0 + 6}" y="{mid:.1f}">'
                f"fails on {failed} of {len(sample)} files</text>"
            )
            continue
        w = max(plot_w * total_s / longest, 2)
        parts.append(f'<path class="bar" d="{bar_path(x0, y, w, bar_h)}"/>')
        parts.append(f'<text class="label" x="{x0 + w + 8:.1f}" y="{mid:.1f}">{total_s:.2f} s</text>')
    axis_bottom = top + len(rows) * (bar_h + gap) - gap + 6
    parts.append(f'<line class="axis" x1="{x0}" x2="{x0}" y1="{top - 6}" y2="{axis_bottom}" stroke-width="1"/>')
    for i, note in enumerate(notes):
        parts.append(
            f'<text class="muted" x="16" y="{axis_bottom + 24 + 18 * i}">{escape(note)}</text>'
        )
    parts.append("</svg>")
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text("\n".join(parts) + "\n")
    print(f"Wrote {args.out}")


if __name__ == "__main__":
    main()
