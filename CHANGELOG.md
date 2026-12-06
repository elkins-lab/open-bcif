# Changelog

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
