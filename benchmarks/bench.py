"""Compare Python BinaryCIF readers on real PDB entries.

Task: read a .bcif file and decode every column of `atom_site` into arrays (or the
library's native column type). This is what most structure-analysis code does first.

Usage:
    python download.py                  # fetch the entries in entries.txt
    python bench.py                     # time every reader, write results/results.json
    python bench.py --memory            # also measure peak memory on the large entries
"""

from __future__ import annotations

import argparse
import gc
import importlib.metadata
import json
import os
import platform
import statistics
import subprocess
import sys
import time
import warnings
from pathlib import Path
from typing import Any, Callable

import numpy as np

from download import read_entries

HERE = Path(__file__).resolve().parent

# Columns compared between readers to make sure everyone decodes the same values.
CHECK_FLOAT = ["Cartn_x", "Cartn_y", "Cartn_z", "occupancy", "B_iso_or_equiv"]
CHECK_EXACT = ["id", "label_atom_id", "label_comp_id", "type_symbol"]


def read_open_bcif(path: str) -> dict[str, Any]:
    import open_bcif

    return open_bcif.read(path, categories=["atom_site"]).block["atom_site"].to_dict()


def read_open_bcif_serial(path: str) -> dict[str, Any]:
    import open_bcif

    atoms = open_bcif.read(path, categories=["atom_site"]).block["atom_site"]
    return {name: atoms[name] for name in atoms.columns}


def read_biotite(path: str) -> dict[str, Any]:
    import biotite.structure.io.pdbx as pdbx

    atoms = pdbx.BinaryCIFFile.read(path).block["atom_site"]
    return {name: atoms[name].as_array() for name in atoms.keys()}


def read_mmcif(path: str) -> dict[str, Any]:
    from mmcif.io.BinaryCifReader import BinaryCifReader

    atoms = BinaryCifReader(storeStringsAsBytes=False).deserialize(path)[0].getObj("atom_site")
    return {name: atoms.getAttributeValueList(name) for name in atoms.getAttributeList()}


def read_ciftools(path: str) -> dict[str, Any]:
    from ciftools.serialization import loads

    with open(path, "rb") as f:
        atoms = loads(f.read(), lazy=True).data_blocks[0]["atom_site"]
    return {name: atoms[name].as_ndarray() for name in atoms.field_names}


READERS: dict[str, tuple[str, Callable[[str], dict[str, Any]]]] = {
    "open-bcif": ("open-bcif", read_open_bcif),
    "open-bcif (1 thread)": ("open-bcif", read_open_bcif_serial),
    "biotite": ("biotite", read_biotite),
    "python-mmcif": ("mmcif", read_mmcif),
    "ciftools": ("ciftools", read_ciftools),
}


def time_reader(fn: Callable[[str], Any], path: str, repeat: int) -> float:
    """Best of `repeat` runs after one warm-up, in milliseconds."""
    fn(path)
    best = float("inf")
    for _ in range(repeat):
        gc.collect()
        start = time.perf_counter()
        fn(path)
        best = min(best, time.perf_counter() - start)
    return best * 1000


def same_values(reference: dict[str, Any], other: dict[str, Any]) -> str | None:
    """Return a description of the first mismatch, or None if the columns agree."""
    for name in CHECK_FLOAT + CHECK_EXACT:
        if name not in reference:
            continue
        if name not in other:
            return f"missing column {name}"
        a = np.asarray(reference[name])
        b = np.asarray(other[name])
        if a.shape != b.shape:
            return f"{name}: {a.shape} vs {b.shape} values"
        if name in CHECK_FLOAT:
            if not np.allclose(a.astype(float), b.astype(float), atol=1e-4):
                return f"{name}: values differ"
        elif not np.array_equal(a.astype(str), b.astype(str)):
            return f"{name}: values differ"
    return None


# Imported before the memory baseline, so library import cost is not counted.
IMPORTS = {
    "open-bcif": "import open_bcif",
    "biotite": "import biotite.structure.io.pdbx",
    "mmcif": "from mmcif.io.BinaryCifReader import BinaryCifReader",
    "ciftools": "from ciftools.serialization import loads",
}


def peak_memory_mb(reader: str, path: str) -> float:
    """Peak RSS added by reading `path`, measured in a fresh interpreter."""
    code = "\n".join(
        [
            "import resource, sys, warnings",
            "warnings.filterwarnings('ignore')",
            f"sys.path.insert(0, {str(HERE)!r})",
            "import bench",
            IMPORTS[READERS[reader][0]],
            "before = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss",
            f"bench.READERS[{reader!r}][1]({path!r})",
            "after = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss",
            "scale = 1 if sys.platform == 'darwin' else 1024  # bytes on macOS, KiB on Linux",
            "print((after - before) * scale / 1e6)",
        ]
    )
    result = subprocess.run(
        [sys.executable, "-c", code], capture_output=True, text=True, timeout=1800
    )
    if result.returncode != 0:
        raise RuntimeError(result.stderr.strip().splitlines()[-1])
    return float(result.stdout.strip().splitlines()[-1])


def version_of(distribution: str) -> str:
    try:
        return importlib.metadata.version(distribution)
    except importlib.metadata.PackageNotFoundError:
        return "not installed"


def machine_info() -> dict[str, Any]:
    cpu = platform.processor() or platform.machine()
    if sys.platform == "darwin":
        brand = subprocess.run(
            ["sysctl", "-n", "machdep.cpu.brand_string"], capture_output=True, text=True
        ).stdout.strip()
        cpu = brand or cpu
    return {
        "platform": platform.platform(),
        "cpu": cpu,
        "cpu_count": os.cpu_count(),
        "python": platform.python_version(),
        "numpy": np.__version__,
        "versions": {d: version_of(d) for d in ["open-bcif", "biotite", "mmcif", "ciftools"]},
    }


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--data", type=Path, default=HERE / "data")
    parser.add_argument("--out", type=Path, default=HERE / "results" / "results.json")
    parser.add_argument("--repeat", type=int, default=3)
    parser.add_argument("--readers", nargs="+", default=list(READERS))
    parser.add_argument("--memory", action="store_true", help="measure peak memory (slow)")
    parser.add_argument(
        "--append",
        action="store_true",
        help="add these readers to an existing --out file (e.g. from another environment)",
    )
    parser.add_argument(
        "--skip-slow-over-mb",
        type=float,
        default=50,
        help="skip python-mmcif on files larger than this (it takes minutes)",
    )
    args = parser.parse_args()
    warnings.filterwarnings("ignore")  # ciftools emits overflow warnings

    groups = read_entries()
    environment = {"python": platform.python_version(), "numpy": np.__version__}
    if args.append:
        results = json.loads(args.out.read_text())
    else:
        results = {"machine": machine_info(), "files": {}, "environments": {}}
    for reader in args.readers:
        results.setdefault("environments", {})[reader] = environment
    total = sum(len(g) for g in groups.values())
    done = 0
    for group, entries in groups.items():
        for entry in entries:
            done += 1
            path = str(args.data / f"{entry.lower()}.bcif")
            size_mb = os.path.getsize(path) / 1e6
            record: dict[str, Any] = results["files"].get(entry) or {
                "group": group,
                "size_mb": size_mb,
                "readers": {},
            }
            reference = read_open_bcif(path)
            record["atoms"] = len(reference["id"])
            for reader in args.readers:
                fn = READERS[reader][1]
                record["readers"].pop(reader, None)
                if reader == "python-mmcif" and size_mb > args.skip_slow_over_mb:
                    record["readers"][reader] = {"skipped": f"file over {args.skip_slow_over_mb} MB"}
                    continue
                try:
                    mismatch = same_values(reference, fn(path))
                    entry_result: dict[str, Any] = {"ms": time_reader(fn, path, args.repeat)}
                    if mismatch:
                        entry_result["mismatch"] = mismatch
                except Exception as error:  # noqa: BLE001 - report any reader failure
                    entry_result = {"error": f"{type(error).__name__}: {error}"[:200]}
                if args.memory and group == "large" and "error" not in entry_result:
                    entry_result["peak_mb"] = peak_memory_mb(reader, path)
                record["readers"][reader] = entry_result
            results["files"][entry] = record
            summary = ", ".join(
                f"{r}={v['ms']:.1f}ms" if "ms" in v else f"{r}=" + next(iter(v))
                for r, v in record["readers"].items()
                if r in args.readers
            )
            print(f"[{done}/{total}] {entry} ({size_mb:.1f} MB, {record['atoms']} atoms): {summary}")

    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(results, indent=2))
    print(f"\nWrote {args.out}\n")
    print(summarize(results))


def summarize(results: dict[str, Any]) -> str:
    files = results["files"]
    readers = list(next(iter(files.values()))["readers"])
    lines = []
    sample = [f for f in files.values() if f["group"] == "sample"]
    lines.append(f"Random sample: {len(sample)} entries\n")
    lines.append("| Reader | Total time | Median per file | Relative to open-bcif | Failed files |")
    lines.append("|---|---|---|---|---|")
    base = None
    for reader in readers:
        ok = [f["readers"][reader] for f in sample if "ms" in f["readers"][reader]]
        failed = len(sample) - len(ok)
        if not ok:
            lines.append(f"| {reader} | n/a | n/a | n/a | {failed} |")
            continue
        times = [r["ms"] for r in ok]
        total_ms = sum(times)
        if base is None:
            base = total_ms
        relative = f"{total_ms / base:.2f}x" if failed == 0 else "n/a"
        lines.append(
            f"| {reader} | {total_ms / 1000:.2f} s | {statistics.median(times):.1f} ms "
            f"| {relative} | {failed} |"
        )
    mismatches = [
        (entry, reader, r["mismatch"])
        for entry, f in files.items()
        for reader, r in f["readers"].items()
        if "mismatch" in r
    ]
    lines.append("")
    lines.append(
        f"Value mismatches against open-bcif: {len(mismatches)}"
        + "".join(f"\n- {e} {r}: {m}" for e, r, m in mismatches[:10])
    )
    lines.append("\nLarge entries\n")
    lines.append("| Entry | Atoms | Size | " + " | ".join(readers) + " |")
    lines.append("|---|---|---|" + "---|" * len(readers))
    for entry, f in files.items():
        if f["group"] != "large":
            continue
        cells = []
        for reader in readers:
            r = f["readers"][reader]
            if "ms" in r:
                cell = f"{r['ms']:.0f} ms" if r["ms"] >= 10 else f"{r['ms']:.1f} ms"
                if "peak_mb" in r:
                    cell += f" / {r['peak_mb']:.0f} MB"
            elif "error" in r:
                cell = "fails"
            else:
                cell = "skipped"
            cells.append(cell)
        lines.append(
            f"| {entry} | {f['atoms']:,} | {f['size_mb']:.0f} MB | " + " | ".join(cells) + " |"
        )
    return "\n".join(lines)


if __name__ == "__main__":
    main()
