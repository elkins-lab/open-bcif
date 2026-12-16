# Benchmarks

How fast do Python BinaryCIF readers decode real PDB entries, and do they agree?

![Decode atom_site from 100 random PDB entries](benchmark.svg)

## Task

Read a `.bcif` file and decode every column of `atom_site` into arrays (or the
library's own column type). That's the first step in most structure-analysis code.
Each reader uses its usual API:

| Reader | Code |
|---|---|
| open-bcif | `open_bcif.read(path, categories=["atom_site"]).block["atom_site"].to_dict()` (decodes columns in parallel) |
| open-bcif (1 thread) | the same, but `atoms[name]` for each column in turn |
| [biotite](https://www.biotite-python.org/) | `BinaryCIFFile.read(path).block["atom_site"][name].as_array()` |
| [python-mmcif](https://github.com/rcsb/py-mmcif) (RCSB) | `BinaryCifReader().deserialize(path)[0].getObj("atom_site")` |
| [ciftools](https://github.com/molstar/ciftools-python) (Mol*) | `loads(data, lazy=True).data_blocks[0]["atom_site"][name].as_ndarray()` |

Times are the best of 3 runs after a warm-up, with the file in the OS cache. Peak
memory is the extra resident memory used by one read in a fresh interpreter,
after the library is imported.

**Correctness check:** for every file, the coordinates, occupancy, B-factors, atom
IDs, atom names, residue names and elements from every reader are compared with
open-bcif's. All readers agreed on every file.

## Data

[`entries.txt`](https://github.com/elkins-lab/open-bcif/blob/main/benchmarks/entries.txt) lists:
- 100 entries picked at random (seeded) from the 264,460 entries in the PDB on 2026-12-15
- three large entries: 1AON (GroEL/GroES, 58,870 atoms), 4V6X (ribosome, 237,685 atoms) and 3J3Q (HIV-1 capsid, 2,440,800 atoms)

The files come from `https://models.rcsb.org/<id>.bcif`: 222 MB in total.

## Results

Apple M1 Max (10 cores), macOS, Python 3.12.10, NumPy 2.5.5. open-bcif is the
development version after 0.3.0, with the decoding speedups listed under
"Unreleased" in the [changelog](https://github.com/elkins-lab/open-bcif/blob/main/CHANGELOG.md). Library versions: biotite 2.0.0,
mmcif 1.2.1, ciftools 0.2.1. Raw numbers: [`results/results.json`](https://github.com/elkins-lab/open-bcif/blob/main/benchmarks/results/results.json).

### 100 random entries

| Reader | Total time | Median per file | Relative to open-bcif |
|---|---|---|---|
| open-bcif | 0.42 s | 3.6 ms | 1.00× |
| open-bcif (1 thread) | 0.42 s | 3.5 ms | 1.00× |
| biotite | 0.43 s | 3.6 ms | 1.04× |
| python-mmcif | 4.97 s | 24.5 ms | 11.9× |
| ciftools* | 15.61 s | 69.8 ms | 37.4× |

### Large entries (time / peak memory)

| Entry | Atoms | File | open-bcif | open-bcif (1 thread) | biotite | python-mmcif | ciftools* |
|---|---|---|---|---|---|---|---|
| 1AON | 58,870 | 3 MB | 9.4 ms / 28 MB | 11 ms / 14 MB | 11 ms / 14 MB | 187 ms / 63 MB | 710 ms / 17 MB |
| 4V6X | 237,685 | 12 MB | 29 ms / 113 MB | 31 ms / 57 MB | 37 ms / 64 MB | 908 ms / 261 MB | 2.9 s / 71 MB |
| 3J3Q | 2,440,800 | 113 MB | 246 ms / 692 MB | 350 ms / 586 MB | 329 ms / 609 MB | not run** | 29 s / 599 MB |

\* ciftools 0.2.1 does not work with NumPy 2: under NumPy 2.5.5 it failed on 68
of the 100 entries and returned wrongly sized columns for 7 more. Its numbers
here were measured in a separate environment with NumPy 1.26.4, where it read
every file correctly.

\*\* python-mmcif is skipped on files over 50 MB because it takes minutes.

### Reading the results

- **Typical entries:** open-bcif and biotite take the same time. At about 3.5 ms
  per file, most of the time goes on fixed costs (opening and parsing the file,
  Python overhead), not on decoding.
- **Large entries:** decoding columns in parallel makes open-bcif 1.3–1.4×
  faster than biotite. The cost is higher peak memory, because each thread holds
  its own temporary buffers. Decoding one column at a time uses less memory than
  biotite but is slightly slower.
- **python-mmcif and ciftools** are pure Python and 12–37× slower on typical
  entries. python-mmcif also needs 4× more memory on large ones.

## Reproduce

```bash
cd benchmarks
pip install open-bcif biotite mmcif numpy   # plus ciftools "numpy<2" in a second env
python download.py                          # 222 MB into benchmarks/data/
python bench.py --memory --readers open-bcif "open-bcif (1 thread)" biotite python-mmcif
/path/to/numpy1-env/bin/python bench.py --memory --append --readers ciftools
python plot.py                              # writes docs/src/benchmark.svg
```
