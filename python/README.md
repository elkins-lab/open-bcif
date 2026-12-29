# open-bcif for Python

**Still parsing `.pdb` files? Entries deposited in the PDB after July 21, 2027 [won't have them](https://www.rcsb.org/docs/general-help/structures-without-legacy-pdb-format-files).** `open-bcif` gets you the same atoms from [BinaryCIF](https://github.com/molstar/BinaryCIF), the compact binary form of the PDB's main format (PDBx/mmCIF), as numpy arrays, pandas DataFrames or biotite structures. It's backed by the [open-bcif](https://github.com/elkins-lab/open-bcif) Rust library.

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

## Reading BinaryCIF

```python
import open_bcif

f = open_bcif.read("1crn.bcif")          # path, bytes, file object; .gz works too
atoms = f.block["atom_site"]             # leading underscore optional
x, y, z = atoms["Cartn_x"], atoms["Cartn_y"], atoms["Cartn_z"]  # float64 arrays
names = atoms["label_atom_id"]           # object array of str

df = atoms.to_pandas()                   # "." and "?" become missing values
```

Read only the categories you need, and skip the rest while streaming:

```python
f = open_bcif.read("big_entry.bcif", categories=["atom_site"])
```

Download an entry straight from RCSB PDB by its ID:

```python
atoms = open_bcif.fetch("4hhb").block["atom_site"]
f = open_bcif.fetch("4hhb", cache_dir="pdb_files")   # keeps the file for next time
```

Or the latest [AlphaFold DB](https://alphafold.ebi.ac.uk/) model of a protein, by its
UniProt accession. The B-factor column holds the confidence score, pLDDT:

```python
model = open_bcif.fetch("P69905").block["atom_site"].to_pandas()
confident = model[model["B_iso_or_equiv"] > 70]
```

The model's `ma_` categories, which aren't in the PDB's dictionary, are read as text.

When reading files you didn't make, such as uploads, set both limits. A small file
can take far more memory than its size suggests, because gzip can expand a
thousandfold and run-length encoding can describe billions of rows in a few bytes.
A file over either limit raises `ValueError`:

```python
f = open_bcif.read(upload, max_bytes=500_000_000, max_rows=10_000_000)
```

`max_bytes` limits the size of the file, before and after decompression, and stops
reading as soon as it is passed. `max_rows` limits the rows of each category you
read, and is checked before anything is decoded.

## Reading text mmCIF

`open_bcif.read_cif()` reads the text `.cif` files the PDB distributes (plain or
`.cif.gz`) into the same `File` that `read()` returns:

```python
f = open_bcif.read_cif("1crn.cif.gz", categories=["atom_site"])
atoms = f.block["atom_site"]
x = atoms["Cartn_x"]                       # float64, as in the PDB's BinaryCIF files
open_bcif.write("1crn_atoms.bcif", f)      # save as BinaryCIF
```

Text CIF doesn't say which values are numbers, so columns are typed by the
PDBx/mmCIF dictionary, as in the PDB's own BinaryCIF files: `int` and `float`
items become `int64` and `float64` arrays, and everything else is text. A numeric
column holding a value that isn't a number is kept as text, so nothing is lost.
An unquoted `.` or `?` is a missing value; a quoted `'.'` is the string `"."`.

## Structures in biotite

`Block.to_biotite()` returns the atoms as a [biotite](https://www.biotite-python.org/)
`AtomArray`, ready for its analysis functions:

```python
import biotite.structure as struc

atoms = open_bcif.fetch("4hhb").block.to_biotite()
backbone = atoms[struc.filter_peptide_backbone(atoms)]
models = open_bcif.fetch("1l2y").block.to_biotite(model=None)  # every model, as a stack
```

Options choose the model, alternate locations, author or label numbering, extra
annotations such as `b_factor`, and bonds. The columns go through biotite's own
`get_structure()`, so the result is what biotite reads from the same file.

## Writing

`open_bcif.write()` saves BinaryCIF. Each column gets a compact encoding chosen
automatically, and reading the file back gives exactly the values written:

```python
import numpy as np
import open_bcif

f = open_bcif.read("1crn.bcif")
atoms = f.block["atom_site"].to_pandas()
backbone = atoms[(atoms["group_PDB"] == "ATOM") & atoms["label_atom_id"].isin(["N", "CA", "C", "O"])]

open_bcif.write("1crn_backbone.bcif", {"atom_site": backbone}, header="1CRN")
open_bcif.write("1crn_backbone.bcif.gz", {"atom_site": backbone}, header="1CRN")  # gzip
```

What you can write:

- a `File` or `Block` from `read()`, to save it (or one block) again;
- a mapping `{category: table}`, written as one data block named `header`.

A table is a pandas `DataFrame`, a mapping `{column: values}` (numpy arrays, lists,
pandas `Series`, or `Column` objects), or a `Category` from `read()`. A
`Category` is copied without decoding, so picking categories out of a file is
fast and exact:

```python
open_bcif.write("1crn_small.bcif", {"atom_site": f.block["atom_site"],
                                    "entity": f.block["entity"]}, header="1CRN")
```

`open_bcif.encode(data, header=...)` returns the bytes instead of writing a file.

Integer columns must fit in int32 (or uint32), the largest integers BinaryCIF
stores. Missing values come from a `Column`'s mask, pandas missing values, masked
entries of numpy masked arrays, and `None` in lists or object arrays; all but the
first are written as `?`. `NaN` in a
numpy float array is a value, not a missing one.

## API

| Object | What it gives you |
|---|---|
| `open_bcif.read(source, categories=None, *, max_rows=None, max_bytes=None)` | A `File`. Raises `OSError` if the file can't be opened, `ValueError` if it isn't valid BinaryCIF or is over `max_rows` or `max_bytes`. |
| `open_bcif.read_cif(source, categories=None, *, max_rows=None, max_bytes=None)` | A `File` from text mmCIF (`.cif` or `.cif.gz`), typed by the PDBx/mmCIF dictionary. Raises `OSError` or `ValueError` like `read()`. |
| `open_bcif.fetch(pdb_id, categories=None, *, cache_dir=None, max_rows=None, max_bytes=None, timeout=60)` | A `File` downloaded from RCSB PDB by PDB ID, or from AlphaFold DB by UniProt accession. Raises `ValueError` if the ID isn't valid, `FileNotFoundError` if there is no such entry, `OSError` if the download fails. |
| `open_bcif.write(target, data, header=None)` | Writes to a path (gzip if it ends in `.gz`) or binary file object. Raises `TypeError` for unsupported data, `ValueError` for data BinaryCIF can't store. |
| `open_bcif.encode(data, header=None)` | The same, as `bytes`. |
| `File` | `.version`, `.encoder`, `.blocks`, `.block` (the first block), `file["HEADER"]` or `file[0]` |
| `Block` | `.header`, `.categories` (names), `block["atom_site"]`, `"atom_site" in block`, `.to_biotite(model=1, *, altloc="first", extra_fields=None, use_author_fields=False, include_bonds=False)` |
| `Category` | `.name`, `.row_count`, `.columns`, `cat["col"]` (numpy array), `cat.column("col")`, `cat.decode_columns()` (several columns at once, in parallel), `.to_dict()`, `.to_pandas()` |
| `Column` | `.values`, `.mask` (`uint8` per row or `None`), `.present` (bool array), `.to_list()` (`None` for missing) |

Integer columns are `int64`, float columns `float64`, and text columns
`object` arrays of `str`. `cat["col"]` returns raw values. Use `cat.column("col")`
for the mask: `MASK_PRESENT` (0), `MASK_NOT_APPLICABLE` (1, `.` in CIF) or
`MASK_UNKNOWN` (2, `?` in CIF).

## License

MIT
