"""Download the BinaryCIF files listed in entries.txt from RCSB.

Usage: python download.py [--data DIR]
"""

from __future__ import annotations

import argparse
import sys
import time
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
URL = "https://models.rcsb.org/{}.bcif"


def read_entries(path: Path = HERE / "entries.txt") -> dict[str, list[str]]:
    groups: dict[str, list[str]] = {}
    current = None
    for line in path.read_text().splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("[") and line.endswith("]"):
            current = line[1:-1]
            groups[current] = []
        elif current is not None:
            groups[current].append(line.upper())
    return groups


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--data", type=Path, default=HERE / "data")
    args = parser.parse_args()
    args.data.mkdir(parents=True, exist_ok=True)
    entries = [e for group in read_entries().values() for e in group]
    for i, entry in enumerate(entries, 1):
        target = args.data / f"{entry.lower()}.bcif"
        if target.exists() and target.stat().st_size > 0:
            continue
        request = urllib.request.Request(
            URL.format(entry.lower()), headers={"User-Agent": "open-bcif-benchmark"}
        )
        for attempt in range(3):
            try:
                with urllib.request.urlopen(request, timeout=120) as response:
                    data = response.read()
                break
            except OSError as error:
                if attempt == 2:
                    sys.exit(f"Failed to download {entry}: {error}")
                time.sleep(2 * (attempt + 1))
        target.write_bytes(data)
        print(f"[{i}/{len(entries)}] {entry}: {len(data) / 1e6:.1f} MB")
    total = sum((args.data / f"{e.lower()}.bcif").stat().st_size for e in entries)
    print(f"{len(entries)} files, {total / 1e6:.0f} MB in {args.data}")


if __name__ == "__main__":
    main()
