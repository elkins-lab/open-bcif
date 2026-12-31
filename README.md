# open-bcif

[![Crates.io Version](https://img.shields.io/crates/v/open-bcif)](https://crates.io/crates/open-bcif)
[![Crates.io Downloads](https://img.shields.io/crates/d/open-bcif)](https://crates.io/crates/open-bcif)
[![PyPI Version](https://img.shields.io/pypi/v/open-bcif)](https://pypi.org/project/open-bcif/)
[![Python Versions](https://img.shields.io/pypi/pyversions/open-bcif)](https://pypi.org/project/open-bcif/)
[![docs.rs](https://img.shields.io/docsrs/open-bcif)](https://docs.rs/open-bcif)
[![CI](https://github.com/elkins-lab/open-bcif/actions/workflows/rust.yml/badge.svg)](https://github.com/elkins-lab/open-bcif/actions/workflows/rust.yml)
[![DOI](https://zenodo.org/badge/DOI/10.5281/zenodo.21014222.svg)](https://doi.org/10.5281/zenodo.21014222)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://opensource.org/licenses/MIT)

**Still parsing `.pdb` files? Entries deposited in the PDB after July 21, 2027 [won't have them](https://www.rcsb.org/docs/general-help/structures-without-legacy-pdb-format-files).** `open-bcif` gets you the same atoms from BinaryCIF, the compact binary form of the PDB's main format (PDBx/mmCIF), as numpy arrays, pandas DataFrames or biotite structures.

```bash
pip install "open-bcif[pandas,biotite]"   # or just open-bcif, which needs only numpy
```

## Moving from PDB Files

**Before:** slicing columns out of a PDB file you downloaded.

```python
coords = []
with open("4hhb.pdb") as f:
    for line in f:
        if line.startswith("ATOM") and line[12:16].strip() == "CA" and line[21] == "A":
            coords.append([float(line[30:38]), float(line[38:46]), float(line[46:54])])
```

**After:** selecting named columns, straight from the PDB entry ID.

```python
import open_bcif

atoms = open_bcif.fetch("4hhb").block["atom_site"].to_pandas()
ca = atoms[(atoms["group_PDB"] == "ATOM")
           & (atoms["auth_atom_id"] == "CA")
           & (atoms["auth_asym_id"] == "A")]
coords = ca[["Cartn_x", "Cartn_y", "Cartn_z"]].to_numpy()
```

Both give the same coordinates. The fields you know have new names:

| PDB file | `atom_site` column |
|---|---|
| Atom name | `auth_atom_id` |
| Residue name | `auth_comp_id` |
| Chain | `auth_asym_id` |
| Residue number | `auth_seq_id` |
| x, y, z | `Cartn_x`, `Cartn_y`, `Cartn_z` |
| B-factor | `B_iso_or_equiv` |

Use the `auth_` columns to match PDB files. The similar `label_` columns number chains and residues differently, and mixing the two selects the wrong atoms without an error.

**[Read the full migration guide](https://elkins-lab.github.io/open-bcif/from-pdb.html)** for every `ATOM` field, where records such as `SEQRES` and `HELIX` went, other traps, and what to do when a program still needs a `.pdb` file. Or [try it in Colab](https://colab.research.google.com/github/elkins-lab/open-bcif/blob/main/notebooks/quickstart.ipynb), with nothing to install.

## More in Python

Prefer a structure object to a table? Get a [biotite](https://www.biotite-python.org/) `AtomArray`:

```python
structure = open_bcif.fetch("4hhb").block.to_biotite(use_author_fields=True)
```

AlphaFold models work the same way, by UniProt accession, with pLDDT in the B-factor column:

```python
model = open_bcif.fetch("P69905").block["atom_site"].to_pandas()
```

Read local files, and pass `categories` to skip everything you don't need:

```python
f = open_bcif.read("1crn.bcif.gz", categories=["atom_site"])  # .bcif or .bcif.gz
f = open_bcif.read_cif("1crn.cif.gz")                         # text mmCIF works too
x = f.block["atom_site"]["Cartn_x"]                           # float64 numpy array
```

Write BinaryCIF from a DataFrame, numpy arrays, or categories of a file you read.
Encoding is lossless and usually smaller than the PDB's own files:

```python
open_bcif.write("4hhb_chain_a_ca.bcif", {"atom_site": ca}, header="4HHB")
```

See the [Python guide](https://elkins-lab.github.io/open-bcif/python.html) for the full API.

## Features

- **Python**: Read BinaryCIF and text mmCIF into numpy, pandas or biotite, and write BinaryCIF back losslessly.
- **Inspect**: List a file's blocks and categories, or one category's columns with their types and encodings.
- **Get**: Export a category as CSV, TSV, JSON, or JSON Lines.
- **Validate**: Check a BCIF file's structure, encodings, column and mask lengths, and trailing bytes, and report malformed data instead of silently accepting it.
- **Split**: Write each data block of a BCIF file to its own file.
- **Merge**: Combine the data blocks of several BCIF files into one file.
- **Convert**: Decode BCIF to text CIF, or encode text mmCIF (`.cif` or `.cif.gz`) as BCIF, typing columns by the PDBx/mmCIF dictionary.
- **Rust library**: Typed column access and lossless BinaryCIF writing (`open_bcif::document`), plus the streaming parser (see [docs.rs](https://docs.rs/open-bcif)).

## Performance

![Decode atom_site from 100 random PDB entries](docs/src/benchmark.svg)

From Python, `open-bcif` reads typical PDB entries as fast as biotite, very large ones
1.3–1.4× faster, and is about 12× faster than RCSB's python-mmcif. Measured by decoding
`atom_site` from 100 random PDB entries, plus three large ones up to 2.4 million atoms.
All readers decode identical values. Methodology, memory use, and how to reproduce:
[benchmarks/](benchmarks/README.md).

The command-line tool holds one category in memory at a time when it validates, splits,
merges or converts BinaryCIF, so the largest category (usually `_atom_site`) sets the peak.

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
  version = {0.7.1}
}
```

## License

This project is licensed under the MIT License - see the [LICENSE](LICENSE) file for details.
