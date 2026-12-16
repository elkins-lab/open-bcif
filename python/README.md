# open-bcif for Python

Fast [BinaryCIF](https://github.com/molstar/BinaryCIF) reader for structural
biology, backed by the [open-bcif](https://github.com/elkins-lab/open-bcif) Rust
library. Columns decode straight to numpy arrays.

```bash
pip install open-bcif            # numpy only
pip install "open-bcif[pandas]"  # adds Category.to_pandas()
```

## Quick start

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

Download straight from the PDB:

```python
import urllib.request
data = urllib.request.urlopen("https://models.rcsb.org/1crn.bcif").read()
f = open_bcif.read(data)
```

## API

| Object | What it gives you |
|---|---|
| `open_bcif.read(source, categories=None)` | A `File`. Raises `OSError` if the file can't be opened, `ValueError` if it isn't valid BinaryCIF. |
| `File` | `.version`, `.encoder`, `.blocks`, `.block` (the first block), `file["HEADER"]` or `file[0]` |
| `Block` | `.header`, `.categories` (names), `block["atom_site"]`, `"atom_site" in block` |
| `Category` | `.name`, `.row_count`, `.columns`, `cat["col"]` (numpy array), `cat.column("col")`, `cat.decode_columns()` (several columns at once, in parallel), `.to_dict()`, `.to_pandas()` |
| `Column` | `.values`, `.mask` (`uint8` per row or `None`), `.present` (bool array), `.to_list()` (`None` for missing) |

Integer columns are `int64`, float columns `float64`, and text columns
`object` arrays of `str`. `cat["col"]` returns raw values. Use `cat.column("col")`
for the mask: `MASK_PRESENT` (0), `MASK_NOT_APPLICABLE` (1, `.` in CIF) or
`MASK_UNKNOWN` (2, `?` in CIF).

## License

MIT
