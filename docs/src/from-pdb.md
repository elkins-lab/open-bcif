# Moving from PDB Files to BinaryCIF

New PDB entries will soon stop coming with legacy PDB files. According to
[RCSB PDB](https://www.rcsb.org/docs/general-help/structures-without-legacy-pdb-format-files),
entries deposited after July 21, 2027 won't have a `.pdb` file. Some entries already
don't, including those with more than 62 chains or more than 99,999 atoms.

If your Python code reads `ATOM` lines, this guide shows how to get the same data from
BinaryCIF, the compact binary form of the PDB's main format, PDBx/mmCIF. The numbers
are the same. What changes is how you ask for them, plus a few traps described below.

```bash
pip install "open-bcif[pandas,biotite]"
```

## The short version

Code that slices columns out of a PDB file:

```python
coords = []
with open("4hhb.pdb") as f:
    for line in f:
        if line.startswith("ATOM") and line[12:16].strip() == "CA" and line[21] == "A":
            coords.append([float(line[30:38]), float(line[38:46]), float(line[46:54])])
```

becomes a selection on named columns:

```python
import open_bcif

atoms = open_bcif.fetch("4hhb").block["atom_site"].to_pandas()
ca = atoms[(atoms["group_PDB"] == "ATOM")
           & (atoms["auth_atom_id"] == "CA")
           & (atoms["auth_asym_id"] == "A")]
coords = ca[["Cartn_x", "Cartn_y", "Cartn_z"]].to_numpy()
```

`fetch()` downloads the entry from RCSB PDB. For a file you already have, use
`open_bcif.read("4hhb.bcif.gz")`, or `open_bcif.read_cif("4hhb.cif.gz")` for text mmCIF.

If you would rather work with a structure object than a table, get a
[biotite](https://www.biotite-python.org/) `AtomArray`:

```python
structure = open_bcif.fetch("4hhb").block.to_biotite(use_author_fields=True)
ca = structure[(structure.atom_name == "CA") & (structure.chain_id == "A") & ~structure.hetero]
```

`use_author_fields=True` keeps the chain names and residue numbers you know from PDB files.

## Where each ATOM field went

All of these are columns of the `atom_site` category, with one row per atom.

| PDB columns | Field | `atom_site` column |
|---|---|---|
| 1–6 | `ATOM` or `HETATM` | `group_PDB` |
| 7–11 | Serial number | `id` ([numbered differently](#serial-numbers-are-different)) |
| 13–16 | Atom name | `auth_atom_id` |
| 17 | Alternate location | `label_alt_id` |
| 18–20 | Residue name | `auth_comp_id` |
| 22 | Chain | `auth_asym_id` |
| 23–26 | Residue number | `auth_seq_id` |
| 27 | Insertion code | `pdbx_PDB_ins_code` |
| 31–54 | x, y, z | `Cartn_x`, `Cartn_y`, `Cartn_z` |
| 55–60 | Occupancy | `occupancy` |
| 61–66 | B-factor | `B_iso_or_equiv` |
| 77–78 | Element | `type_symbol` |
| 79–80 | Charge | `pdbx_formal_charge` |
| `MODEL` record | Model number | `pdbx_PDB_model_num` |

Names have no padding, so compare with `"CA"`, not `" CA "`.

## Things that can catch you out

### There are two sets of chain names and residue numbers

Columns starting with `auth_` hold the values chosen by the authors, which are the ones
in PDB files and usually in papers. Columns starting with `label_` are assigned by the PDB:

- `label_seq_id` counts from 1 along the full sequence, including residues that weren't
  observed. Ligands and water have no value.
- `label_asym_id` gives each ligand, and each group of waters, a chain name of its own.

In 4HHB, the heme in author chain `A` is `label_asym_id` `E`. To match a PDB file, use
the `auth_` columns throughout. Mixing the two sets selects the wrong atoms without an error.

### Missing numbers read as 0

A missing value still occupies its place in a numpy array, as `0` in a number column and
as `"."` or `"?"` in a text column. pandas is the easy way around this, because
`to_pandas()` turns them into proper missing values. With numpy, check `present`:

```python
block = open_bcif.fetch("4hhb").block
seq = block["atom_site"].column("label_seq_id")
in_polymer = seq.values[seq.present]     # without the ligands and water
```

### Residue numbers aren't always unique

As in PDB files, residues such as 52 and 52A share a number and differ only in the
insertion code. Use both when grouping atoms by residue:

```python
df = open_bcif.fetch("1igy").block["atom_site"].to_pandas()
residue = ["auth_asym_id", "auth_seq_id", "pdbx_PDB_ins_code"]
mean_b = df.groupby(residue, dropna=False)["B_iso_or_equiv"].mean()
```

`dropna=False` matters: most residues have no insertion code, and pandas would
otherwise leave them out.

### Every model is in the same table

There are no `MODEL` and `ENDMDL` lines to stop at. For an NMR entry, choose a model or
you will get all of them:

```python
df = open_bcif.fetch("1l2y").block["atom_site"].to_pandas()
first = df[df["pdbx_PDB_model_num"] == 1]
```

### Chain names can be longer than one character

Large entries use names such as `L5` and `LA`. Code that stores a chain as a single
character, or splits a string like `"AB"` into chains A and B, needs changing.

### Serial numbers are different

PDB files give each `TER` line a serial number, and mmCIF has no such line, so the
numbers drift apart after the first chain. Identify atoms by chain, residue and name
instead.

## Where the other records went

| PDB record | Category | Useful columns |
|---|---|---|
| `HEADER` | `struct_keywords`, `pdbx_database_status` | `pdbx_keywords`, `recvd_initial_deposition_date` |
| `TITLE` | `struct` | `title` |
| `EXPDTA` | `exptl` | `method` |
| `REMARK 2` (resolution, X-ray) | `refine` | `ls_d_res_high` |
| `REMARK 2` (resolution, EM) | `em_3d_reconstruction` | `resolution` |
| `REMARK 350` (assemblies) | `pdbx_struct_assembly_gen`, `pdbx_struct_oper_list` | |
| `SEQRES` | `entity_poly`, `entity_poly_seq` | `pdbx_seq_one_letter_code_can`, `pdbx_strand_id` |
| `HELIX` | `struct_conf` | `beg_auth_seq_id`, `end_auth_seq_id` |
| `SHEET` | `struct_sheet_range` | `beg_auth_seq_id`, `end_auth_seq_id` |
| `SSBOND`, `LINK` | `struct_conn` | `conn_type_id` (`disulf`, `covale`, `metalc`) |
| `CRYST1` | `cell`, `symmetry` | `length_a`, `angle_alpha`, `space_group_name_H-M` |
| `ANISOU` | `atom_site_anisotrop` | `U[1][1]`, `U[1][2]` |

A category is left out when it doesn't apply, so check before reading it. An NMR entry,
for example, has no `refine`:

```python
block = open_bcif.fetch("4hhb").block
title = block["struct"]["title"][0]
resolution = block["refine"]["ls_d_res_high"][0] if "refine" in block else None
for chains, sequence in zip(block["entity_poly"]["pdbx_strand_id"],
                            block["entity_poly"]["pdbx_seq_one_letter_code_can"]):
    print(chains, sequence.replace("\n", ""))    # long sequences contain line breaks
```

The wwPDB publishes the
[full list of correspondences](https://mmcif.wwpdb.org/docs/pdb_to_pdbx_correspondences.html).

## Converting PDB files you already have

For PDB entries, download the BinaryCIF file rather than converting: it contains more
than the PDB file does. For your own files, such as models or simulation output,
open-bcif doesn't read the PDB format, but [gemmi](https://gemmi.readthedocs.io/) can
turn them into mmCIF first (`pip install gemmi`):

```python
import gemmi
import open_bcif

s = gemmi.read_structure("model.pdb")
s.setup_entities()
s.assign_label_seq_id()
s.make_mmcif_document().write_file("model.cif")
open_bcif.write("model.bcif.gz", open_bcif.read_cif("model.cif"))
```

Files made this way have no `auth_atom_id` or `auth_comp_id` columns. Use
`label_atom_id` and `label_comp_id`, which hold the same names. Ligands and water may
also move next to the chain they belong to.

## When a program still needs a PDB file

biotite can write one from the structure:

```python
import open_bcif
from biotite.structure.io.pdb import PDBFile

atoms = open_bcif.fetch("4hhb").block.to_biotite(
    use_author_fields=True, extra_fields=["occupancy", "b_factor"])
pdb = PDBFile()
pdb.set_structure(atoms)
pdb.write("4hhb_from_bcif.pdb")
```

This writes the atoms of the first model, without the header records. It only works for
structures that fit the format: one with longer chain names raises an error, so select
the chains you need and rename them first.

To find out whether the PDB provides a legacy file for an entry, look at
`block["pdbx_database_status"]["pdb_format_compatible"][0]`, which is `Y` or `N`.

## Next steps

- [Python guide](./python.md): reading, writing and the full API
- [Quick-start notebook](https://colab.research.google.com/github/elkins-lab/open-bcif/blob/main/notebooks/quickstart.ipynb):
  try it in your browser
