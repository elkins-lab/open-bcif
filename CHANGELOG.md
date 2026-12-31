# Changelog

## [0.7.1] - 2026-12-31

### Fixed
- On Python 3.14, NumPy 2.3.2 or later is now required. Older versions do not support Python 3.14 and can silently overwrite arrays that are still in use, giving wrong results ([numpy/numpy#28681](https://github.com/numpy/numpy/issues/28681)).

## [0.7.0] - 2026-12-29

### Added

- `open_bcif.fetch("P69905")` in Python: download the latest AlphaFold DB model of a protein by its UniProt accession, isoform (`P04637-2`), or AlphaFold DB ID (`AF-P69905-F1`). It reads the text mmCIF file, because AlphaFold DB's BinaryCIF files store coordinates and pLDDT as text rather than numbers.

### Fixed

- `open_bcif.fetch()` with `max_bytes=` always reports a download cut short by a dropped connection as an `OSError`.

## [0.6.1] - 2026-12-29

Documentation only; the code is the same as 0.6.0.

### Changed

- The READMEs on GitHub, crates.io, and PyPI open with moving off legacy PDB files, which entries deposited after July 21, 2027 won't have: before-and-after code, the new column names, and a link to the [migration guide](https://elkins-lab.github.io/open-bcif/from-pdb.html). The PyPI summary matches.

### Fixed

- The text mmCIF example in the Python README and guide overwrote `1crn.bcif` with only `atom_site`, which broke a later README example.

## [0.6.0] - 2026-12-28

### Added

- `max_bytes=` on `open_bcif.read()` and `open_bcif.read_cif()` in Python and `ReadOptions::max_bytes(n)` in Rust: refuse input of more than `n` bytes, before or after decompression. A gzip file can expand a thousandfold, which `max_rows` doesn't catch; reading stops as soon as the limit is passed. Use both limits for files you did not make.
- `open_bcif.fetch("4hhb")` in Python: download a PDB entry from RCSB PDB by its ID and read it. Takes the same options as `read()`, and `cache_dir=` keeps downloaded files. It uses only the standard library.
- `Block.to_biotite()` in Python: the atoms as a biotite `AtomArray`, or an `AtomArrayStack` of all models, with options for alternate locations, author numbering, extra annotations, and bonds. Needs biotite 1.0 or later (`pip install "open-bcif[biotite]"`).
- A [quick-start notebook](notebooks/quickstart.ipynb) that runs in Google Colab: download a structure, draw a contact map, and save part of it as BinaryCIF.
- `cif::read_from` in Rust: read text mmCIF from any reader, like `document::read_from`.

## [0.5.2] - 2026-12-28

### Added

- `open-bcif validate`, `split`, `merge`, and `convert -f cif` accept gzip-compressed BinaryCIF, as `inspect` and `get` already did.
- Writing numpy masked arrays from Python: masked entries become missing values (`?`). The mask used to be ignored, so hidden values were written as if present.

### Changed

- Reading a text CIF file as BinaryCIF now fails with an error that says so and points to `read_cif()`, instead of a MessagePack error.
- `open_bcif.write()` and `encode()` raise `ValueError` if a mapping names the same category twice, with and without the leading underscore.

### Fixed

- `open-bcif convert -f cif` wrote categories with no rows as loops without values, which CIF parsers reject. They are now left out.
- `open-bcif merge`, `split`, and `convert -f cif` could report success when the end of the output could not be written, for example on a full disk, leaving a truncated or empty file. They now fail with the error.
- Writing a pandas `uint64` or `UInt64` Series from Python stored values of 2^63 or more as negative numbers when the result fit in int32 (2^64 - 1 became -1). They now raise `ValueError`, as numpy arrays already did.

## [0.5.1] - 2026-12-20

### Added

- `ReadOptions::max_rows(n)` in Rust and `max_rows=` on `open_bcif.read()` and `open_bcif.read_cif()` in Python: refuse files with a category of more than `n` rows. Run-length encoding can describe billions of rows in a few bytes, so set a limit when reading files you did not make. For BinaryCIF, declared `RunLength` sizes are checked too, so an over-limit file fails while reading, before anything is decoded. Only kept categories are checked.
- Fuzz targets for both parsers (`fuzz/`, see `fuzz/README.md`): `bcif_read` reads and decodes BinaryCIF and checks that decoded columns re-encode to the same values; `cif_parse` parses text mmCIF and checks that the result writes BinaryCIF that reads back. CI fuzzes each for 2 minutes on pull requests and 20 minutes weekly.

### Fixed

- The text mmCIF parser looped forever, using memory until it ran out, on a form feed character outside a quoted value. Whitespace is now only space, tab, CR, and LF, as CIF defines it, so a form feed is part of a value.
- Reading BinaryCIF no longer reserves memory for counts and lengths declared in the file (data blocks, categories, columns, string lengths, `RunLength` and `IntegerPacking` `srcSize`) before the data is checked. A file of a few bytes could ask for hundreds of gigabytes, which aborts the process where the system refuses the reservation.

## [0.5.0] - 2026-12-20

### Added

- Converting text mmCIF to BinaryCIF: `open-bcif convert in.cif -o out.bcif -f bcif` (plain or `.cif.gz` input), `open_bcif.read_cif()` in Python (returning the same `File` as `read()`, so `write()` saves it as BinaryCIF), and `open_bcif::cif::{read_path, read_bytes, parse}` in Rust, which take the same `ReadOptions` as `document::read_path` to keep only some categories. Columns are typed by the PDBx/mmCIF dictionary (version 5.420), plus the integer overrides RCSB applies for Mol*, so the result has the same column types and values as RCSB's BinaryCIF files; a numeric column with a non-numeric value is kept as text. Unquoted `.` and `?` become masks, quoted ones stay text. CR, LF, and CRLF line endings give the same result. 3J3Q (2.4 million atoms) converts in about 3.8 s.
- `open_bcif::cif::item_kind`: the BinaryCIF type of an mmCIF item. `scripts/gen_mmcif_types.py` regenerates its table from a new dictionary release.
- Test fixtures `tests/data/1crn.cif` and `tests/data/1ubq.cif`: RCSB's text files for the BinaryCIF fixtures.
- Writing BinaryCIF from Python: `open_bcif.write(target, data, header=...)` writes to a path (gzip-compressed if it ends in `.gz`) or binary file object, and `open_bcif.encode(...)` returns the bytes. `data` is a `File` or `Block` from `read()`, or a mapping `{category: table}` where a table is a pandas DataFrame, a mapping of numpy arrays, lists, Series, or `Column`s, or a `Category` from `read()` (copied without decoding). Missing values come from masks, pandas NA, and `None`, which is written as `?`. Writing the `atom_site` of 3J3Q (2.4 million atoms) from numpy takes about 1.2 s.
- `encoders::encode_string_table` in Rust: encode a string column given as distinct strings plus row indices, without expanding it.
- `Clone` for `File`, `DataBlock`, `Category`, `Column`, `EncodedData`, and `Encoding`.
- BinaryCIF encoder (`open_bcif::encoding::encoders`): picks a compact, lossless encoding chain for each column, as Mol* does. Integers try `Delta`, `RunLength`, both, or neither, with `IntegerPacking` when smaller. Floats use `FixedPoint` with the fewest decimal digits that reproduce every value exactly, or raw `Float64`. Strings use `StringArray`. Masks are omitted when every value is present.
- Writing in Rust: `Category::encode` and `Column::encode` turn `DecodedColumn`s into encoded columns, and `File::new`, `File::write_to`, `File::write_path`, and `File::to_bytes` write the file. Values in rows the mask marks missing are stored as `0`, `0.0`, or `""`.
- `examples/reencode.rs`: decode and re-encode a whole file. On the three test entries, the output is about 30% smaller than the RCSB and PDBe originals, and biotite, python-mmcif, and Mol* read the same values from it as from the originals.

### Changed

- The CLI's dependencies (`clap`, `env_logger`, `indicatif`, `serde_json`, `csv`) are now behind a default `cli` feature, which also gates the `open-bcif` binary and the `commands` module. Rust users who only need `document`, `streaming`, and `encoding` can set `default-features = false` to skip them. The Python package now builds this way: its extension dropped from 78 dependency crates to 40.
- Removed the unused `log` dependency.
- CI also runs Clippy and the tests with `--no-default-features`.

### Fixed

- `open-bcif convert -f cif` wrote multi-line values with the opening `;` in the middle of a line, which made the output unreadable by CIF parsers, and added a newline at the start of each such value. The `;` now starts a line and the value follows it directly.
- The compliance tests passed silently when a fixture file was missing. They now fail, and they also validate the PDBe-encoded `1crn_pdbe.bcif`.

## [0.4.0] - 2026-12-15

### Added

- `open-bcif inspect`: list blocks and categories (row and column counts), or one category's columns with type, missing-value count, and encoding chain; `--json` for machine-readable output.
- `open-bcif get`: export a category as CSV, TSV, JSON, or JSON Lines, with optional block and column selection. Missing values are empty (CSV/TSV) or `null` (JSON). Exporting 3J3Q `atom_site` (2.4 million rows) takes about 1.7 s.
- `Column::value_kind()` and `ValueKind` in Rust: a column's type, read from its encoding without decoding.
- `inspect` and `get` accept gzip-compressed input.
- `Category.decode_columns()` in Python decodes several columns at once on all CPU cores; `to_dict()` and `to_pandas()` use it.
- `Column::decode_string_table` and `Column::decode_mask` in Rust: decode a string column as its distinct strings plus per-row indices, without expanding it.
- `packaging/conda/meta.yaml`: a conda recipe (for bioconda) that builds the Python package from the PyPI sdist.
- PyPI badges in the README.
- `benchmarks/`: a reproducible comparison of Python BinaryCIF readers on 100 random PDB entries plus three large ones, covering time, peak memory, and agreement of decoded values.

### Changed

- Much faster decoding. Reading `atom_site` of 3J3Q (2.4 million atoms) from Python went from 2.9 s to about 0.25 s:
  - string columns go to Python as BinaryCIF's table of distinct strings plus indices, and numpy expands them, instead of one Python `str` per row;
  - integer columns decode as integers through `ByteArray`, `IntegerPacking`, `Delta`, and `RunLength`, instead of through `f64`;
  - numeric results are written straight into the Python buffer.

## [0.3.0] - 2026-12-15

### Added

- Python package (`pip install open-bcif`, in `python/`): `open_bcif.read()` loads BinaryCIF from a path, bytes, or file object into numpy arrays, with `Category.to_pandas()`, masks for `.`/`?` values, and a category filter. Built with PyO3 as an abi3 wheel for Python 3.9+.
- `open_bcif::document` Rust module: read a whole file or selected categories (`read_path`, `read_bytes`, `read_from`) and decode columns to typed values (`ColumnValues::Int`/`Float`/`Str`) with their masks.
- Gzip-compressed BinaryCIF input is detected automatically by the `document` reader.
- Test fixture encoded by Mol* (PDBe), with a test that it decodes to the same values as the RCSB-encoded file.
- `CITATION.cff`, so GitHub shows a "Cite this repository" button, plus the Zenodo DOI ([10.5281/zenodo.21014222](https://doi.org/10.5281/zenodo.21014222)) in the citation file, README badge, and BibTeX.
- CI checks for formatting, Clippy, rustdoc warnings, and benchmark compilation, with tests on Linux, macOS, and Windows.

### Changed

- The `cli` and `test_utils` modules are hidden from the public API docs. They stay public for the binary and integration tests.

### Fixed

- The crates.io documentation link pointed to a nonexistent site; it now points to docs.rs, and all repository links use `elkins-lab/open-bcif`.
- README and docs now describe what the tool does: split works per data block, convert outputs text CIF only, validation does not check mmCIF dictionaries, and memory is bounded by the largest category. Removed claims about zero-copy parsing and `rayon`.

## [0.2.0] - 2026-12-06

### Breaking changes

- `decode_run_length`, `decode_interval_quantization`, and `decode_string_array` now return `anyhow::Result` so malformed encoded data is reported instead of being silently accepted or panicking. Callers must handle decoding errors.

### Added

- Validation now checks complete encoding chains, decoded column and mask lengths, mask values, and trailing bytes.
- Split and merge stream BinaryCIF data one category at a time; merge rejects incompatible BinaryCIF versions and output paths that overwrite an input.
- Conversion applies supported encoding chains and masks, checks column lengths, and quotes CIF values safely.

### Fixed

- MessagePack parsing now respects declared map lengths and accepts category fields in different orders.
- ByteArray, IntegerPacking, RunLength, StringArray, and IntervalQuantization decoding now rejects malformed inputs and follows the BinaryCIF decoding rules.
- The integer-packing benchmark now uses valid packed data.
