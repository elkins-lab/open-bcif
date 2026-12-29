# open-bcif

[![Crates.io Version](https://img.shields.io/crates/v/open-bcif)](https://crates.io/crates/open-bcif)
[![Crates.io Downloads](https://img.shields.io/crates/d/open-bcif)](https://crates.io/crates/open-bcif)
[![PyPI Version](https://img.shields.io/pypi/v/open-bcif)](https://pypi.org/project/open-bcif/)
[![Python Versions](https://img.shields.io/pypi/pyversions/open-bcif)](https://pypi.org/project/open-bcif/)
[![docs.rs](https://img.shields.io/docsrs/open-bcif)](https://docs.rs/open-bcif)
[![CI](https://github.com/elkins-lab/open-bcif/actions/workflows/rust.yml/badge.svg)](https://github.com/elkins-lab/open-bcif/actions/workflows/rust.yml)
[![DOI](https://zenodo.org/badge/DOI/10.5281/zenodo.21014222.svg)](https://doi.org/10.5281/zenodo.21014222)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://opensource.org/licenses/MIT)

`open-bcif` reads BinaryCIF (BCIF), the binary MessagePack encoding of mmCIF that the PDB distributes, straight into numpy arrays and pandas DataFrames, and writes them back. It also includes a command-line tool and Rust library for validating, splitting, merging, and converting BCIF files. It reads files one category at a time, so memory use is bounded by the largest category rather than by the whole file.

## Quick Start (Python)

```bash
pip install open-bcif            # numpy only
pip install "open-bcif[pandas]"  # adds Category.to_pandas()
pip install "open-bcif[biotite]" # adds Block.to_biotite()
```

Fetch any PDB entry by its ID and read its atoms:

```python
import open_bcif

atoms = open_bcif.fetch("4hhb").block["atom_site"]
print(len(atoms))                                           # 4779
xyz = atoms["Cartn_x"], atoms["Cartn_y"], atoms["Cartn_z"]  # float64 numpy arrays
df = atoms.to_pandas()                                      # one row per atom
structure = open_bcif.fetch("4hhb").block.to_biotite()       # biotite AtomArray
```

Local files work the same way. Pass `categories` to skip everything else while reading:

```python
f = open_bcif.read("1crn.bcif.gz", categories=["atom_site"])  # .bcif or .bcif.gz
f = open_bcif.read_cif("1crn.cif.gz")                         # text mmCIF works too
```

Write BinaryCIF from a DataFrame, numpy arrays, or categories of a file you read.
Encoding is lossless and usually smaller than the PDB's own files:

```python
backbone = df[(df["group_PDB"] == "ATOM") & df["label_atom_id"].isin(["N", "CA", "C", "O"])]
open_bcif.write("4hhb_backbone.bcif", {"atom_site": backbone}, header="4HHB")
```

See the [Python guide](https://elkins-lab.github.io/open-bcif/python.html) for the full API, or try it in
your browser, from a PDB ID to a contact map: [![Open In Colab](https://colab.research.google.com/assets/colab-badge.svg)](https://colab.research.google.com/github/elkins-lab/open-bcif/blob/main/notebooks/quickstart.ipynb)

Still parsing `.pdb` files? Entries deposited after July 21, 2027 won't have them. See
[Moving from PDB Files to BinaryCIF](https://elkins-lab.github.io/open-bcif/from-pdb.html).

---

### 🧪 For Structural Biologists
*   **Modern Data Standards:** Work directly with the BinaryCIF files the PDB distributes, without a round trip through text mmCIF.
*   **Strict Validation:** Checks the file structure, every encoding chain, decoded column and mask lengths, mask values, and trailing bytes, and reports malformed data instead of silently accepting it.

### ⚙️ For Systems Engineers
*   **Fast:** Written in Rust. From Python, it reads PDB entries as fast as biotite, 1.3–1.4× faster on very large structures, and about 12× faster than RCSB's python-mmcif ([benchmarks](benchmarks/README.md)).
*   **Memory Efficient:** Validation, split, merge, and conversion hold one category in memory at a time. (The largest category, usually `_atom_site`, still sets the peak.)

---

## Features

- **Python**: `pip install open-bcif` reads BinaryCIF straight into numpy arrays and pandas DataFrames, and writes them back losslessly.
- **Inspect**: List a file's blocks and categories, or one category's columns with their types and encodings.
- **Get**: Export a category as CSV, TSV, JSON, or JSON Lines.
- **Validate**: Check the structural integrity and encodings of a BCIF file.
- **Split**: Write each data block of a BCIF file to its own file.
- **Merge**: Combine the data blocks of several BCIF files into one file.
- **Convert**: Decode BCIF to text CIF, or encode text mmCIF (`.cif` or `.cif.gz`) as BCIF, typing columns by the PDBx/mmCIF dictionary.
- **Rust library**: Typed column access and lossless BinaryCIF writing (`open_bcif::document`), plus the streaming parser (see [docs.rs](https://docs.rs/open-bcif)).

## Performance

![Decode atom_site from 100 random PDB entries](docs/src/benchmark.svg)

Decoding `atom_site` from 100 random PDB entries, plus three large ones up to 2.4
million atoms. All readers decode identical values. Methodology, memory use, and
how to reproduce: [benchmarks/](benchmarks/README.md).

## Command-Line Tool

### Installation

Download a pre-built binary for Linux, macOS, or Windows from the [GitHub Releases](https://github.com/elkins-lab/open-bcif/releases) page:

1.  Download the binary for your platform.
2.  Make it executable (Linux/macOS): `chmod +x open-bcif-*`
3.  Move it to your PATH (e.g., `/usr/local/bin`).

Or, if you have [Rust](https://rustup.rs/) installed, install it from [crates.io](https://crates.io/crates/open-bcif):

```bash
cargo install open-bcif
```

To build from source:

```bash
git clone https://github.com/elkins-lab/open-bcif.git
cd open-bcif
cargo install --path .
```

### Usage

#### Inspect a File
```bash
open-bcif inspect structure.bcif                # blocks, categories, row counts
open-bcif inspect structure.bcif -c atom_site   # columns, types, missing values, encodings
```

#### Export a Category
```bash
open-bcif get structure.bcif atom_site > atoms.csv
open-bcif get structure.bcif.gz entity -f json
```

#### Validate a File
```bash
open-bcif validate structure.bcif
```

#### Split a File
```bash
open-bcif split large_entry.bcif --output-dir ./parts
```

#### Merge Files
```bash
open-bcif merge part1.bcif part2.bcif --output merged.bcif
```

#### Convert Between Text CIF and BinaryCIF
```bash
open-bcif convert structure.bcif --output structure.cif --format cif     # BinaryCIF to text
open-bcif convert structure.cif.gz --output structure.bcif --format bcif # text mmCIF to BinaryCIF
```

## Rust Library

```bash
cargo add open-bcif
```

```rust
use open_bcif::document::{read_path, ColumnValues, ReadOptions};

let file = read_path("1crn.bcif", &ReadOptions::default().categories(["atom_site"]))?;
let atoms = file.data_blocks[0].category("atom_site").unwrap();
if let ColumnValues::Float(x) = atoms.decode_column("Cartn_x")?.unwrap().values {
    println!("{} atoms, first x = {}", x.len(), x[0]);
}
```

Write BinaryCIF from decoded columns. Each column gets a compact encoding chosen
automatically, and decoding gives back exactly the values written:

```rust
use open_bcif::streaming::{Category, DataBlock, File};

let x = atoms.decode_column("Cartn_x")?.unwrap();
let block = DataBlock {
    header: "1CRN".into(),
    categories: vec![Category::encode("atom_site", &[x])?],
};
File::new(vec![block]).write_path("x_only.bcif")?;
```

[`examples/reencode.rs`](examples/reencode.rs) re-encodes a whole file this way. On the test
entries, the output is about 30% smaller than the RCSB and PDBe originals.

## Architecture

`open-bcif` is written in Rust for maximum performance and memory safety. It utilizes a custom streaming MessagePack parser to traverse the BCIF hierarchy (`DataBlock` -> `Category` -> `Column`) incrementally.

For more details, see the [Documentation](https://elkins-lab.github.io/open-bcif/).

## Contributing

Bug reports, questions and pull requests are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md) to get started.

## Citation

If you use `open-bcif` in your research, please cite it. GitHub's "Cite this repository" button (from [CITATION.cff](CITATION.cff)) gives APA and BibTeX, or use the BibTeX below. The DOI [10.5281/zenodo.21014222](https://doi.org/10.5281/zenodo.21014222) covers all versions; each release also has its own DOI on [Zenodo](https://doi.org/10.5281/zenodo.21014222).

```bibtex
@software{elkins2026openbcif,
  author = {Elkins, George},
  title = {open-bcif: High-performance streaming toolkit for BinaryCIF},
  year = {2026},
  url = {https://github.com/elkins-lab/open-bcif},
  doi = {10.5281/zenodo.21014222},
  version = {0.6.0}
}
```

## License

This project is licensed under the MIT License - see the [LICENSE](LICENSE) file for details.
