# Architecture

`open-bcif` is built on several key layers:

1. **Streaming MessagePack Parser**: Incremental reading of the BCIF hierarchy.
2. **Encoding Chain**: A modular system for applying and reversing transformations like Delta, RunLength, and IntegerPacking.
3. **Command Layer**: CLI subcommands that orchestrate the streaming engine.

## Memory Management

Validation, splitting, and merging stream one category at a time. Their working memory is bounded by the largest category being processed (including its columns). Conversion also buffers one category because CIF rows combine values from multiple columns. Memory therefore grows with the largest category, rather than with the full file.

## Key Design Principles

- **Hybrid Parsing**: Uses a custom streaming MessagePack parser to traverse the BCIF hierarchy (`DataBlock` -> `Category` -> `Column`) incrementally.
- **Full Encoding Support**: Supports all standard BCIF encodings, including `ByteArray`, `Delta`, `RunLength`, `FixedPoint`, `IntegerPacking`, `IntervalQuantization`, and `StringArray`.
- **Validation Engine**: Single-pass, streaming validation of file structure, encoding chains, decoded column and mask lengths, mask values, and trailing bytes.
- **Robust Testing**: Comprehensive test suite including unit tests with parameterized matrices (via `rstest`) and end-to-end integration tests.
