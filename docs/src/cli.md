# CLI Reference

Run `open-bcif --help` or `open-bcif <COMMAND> --help` for the built-in help.
Set `RUST_LOG=debug` for more detailed logging.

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

Decodes a BinaryCIF file to text CIF. `cif` is currently the only supported
output format.

```bash
open-bcif convert <INPUT> -o, --output <OUTPUT> -f, --format cif
```
