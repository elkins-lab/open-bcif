# Changelog

## [Unreleased]

### Fixed

- The crates.io documentation link pointed to a nonexistent site; it now points to docs.rs, and all repository links use `elkins-lab/open-bcif`.
- README and docs now describe what the tool does: split works per data block, convert outputs text CIF only, validation does not check mmCIF dictionaries, and memory is bounded by the largest category. Removed claims about zero-copy parsing and `rayon`.

### Added

- `CITATION.cff`, so GitHub shows a "Cite this repository" button, plus the Zenodo DOI ([10.5281/zenodo.21014222](https://doi.org/10.5281/zenodo.21014222)) in the citation file, README badge, and BibTeX.
- CI checks for formatting, Clippy, rustdoc warnings, and benchmark compilation, with tests on Linux, macOS, and Windows.

### Changed

- The `cli` and `test_utils` modules are hidden from the public API docs. They stay public for the binary and integration tests.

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
