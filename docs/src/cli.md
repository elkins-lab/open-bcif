# CLI Reference

Run `open-bcif --help` or `open-bcif <COMMAND> --help` for the built-in help.
Set `RUST_LOG=debug` for more detailed logging.

Every command reads BinaryCIF either plain or gzip-compressed (`.bcif.gz`).

## `inspect`

Lists a file's data blocks and categories with row and column counts. With
`--category`, lists that category's columns instead: value type, number of missing
values (`.` or `?`), and encoding chain.

```bash
open-bcif inspect <INPUT> [-c, --category <NAME>] [--json]
```

```text
$ open-bcif inspect 1crn_pdbe.bcif -c atom_site   # PDBe copy, written by Mol*
Block 1CRN, category atom_site (327 rows)

  Column           Type   Missing  Encoding
  group_PDB        str          0  StringArray(indices: RunLength > IntegerPacking(1) > ByteArray(uint8))
  id               int          0  Delta > RunLength > IntegerPacking(1) > ByteArray(uint8)
  Cartn_x          float        0  FixedPoint(1000) > Delta > IntegerPacking(2) > ByteArray(int16)
  ...
```

## `get`

Exports one category as CSV (default), TSV, JSON (an array of row objects), or
JSON Lines. Missing values are empty cells in CSV/TSV and `null` in JSON. Output
goes to standard output unless `--output` is given, so it can be piped.

```bash
open-bcif get <INPUT> <CATEGORY> [-b, --block <HEADER>] [-c, --columns <A,B,...>]
              [-f, --format csv|tsv|json|jsonl] [-o, --output <FILE>]
```

```bash
# Coordinates of every atom, as CSV
open-bcif get 1crn.bcif atom_site -c label_atom_id,label_comp_id,Cartn_x,Cartn_y,Cartn_z

# Entity descriptions as JSON Lines
open-bcif get 4hhb.bcif.gz entity -f jsonl
```

## `validate`

Checks the structural integrity and encodings of a BinaryCIF file: the
MessagePack structure, every encoding chain, decoded column and mask lengths,
mask values, and trailing bytes. Exits with a non-zero status if the file is
invalid.

```bash
open-bcif validate <INPUT>
```

## `split`

Writes each data block of a BinaryCIF file to its own file, named
`block_<index>_<header>.bcif`.

```bash
open-bcif split <INPUT> [-o, --output-dir <DIR>]   # default: current directory
```

## `merge`

Combines the data blocks of several BinaryCIF files into one file. All inputs
must use the same BinaryCIF version, and the output path must not be one of
the inputs.

```bash
open-bcif merge <INPUTS>... -o, --output <OUTPUT>
```

## `convert`

Converts between BinaryCIF and text CIF. With `-f cif`, decodes a BinaryCIF file
to text CIF, leaving out categories with no rows (CIF can't express them). With
`-f bcif`, encodes a text mmCIF file (plain or `.cif.gz`) as BinaryCIF.

```bash
open-bcif convert <INPUT> -o, --output <OUTPUT> -f, --format <cif|bcif>
open-bcif convert 1crn.cif.gz -o 1crn.bcif -f bcif
```

Text CIF doesn't say which values are numbers, so `-f bcif` types each column by
the [PDBx/mmCIF dictionary](https://mmcif.wwpdb.org/), as RCSB does: `int` and
`float` items are stored as numbers and everything else as text. If a value in a
numeric column isn't a number, that column is stored as text, so nothing is lost.
An unquoted `.` or `?` is stored as a missing value; a quoted `'.'` stays text.
