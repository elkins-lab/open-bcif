# Fuzzing

Two [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) targets cover the parsers
that read untrusted input:

| Target | Input | Checks |
|---|---|---|
| `bcif_read` | BinaryCIF bytes | Reading and decoding never panic; every column that decodes re-encodes and decodes to the same values |
| `cif_parse` | Text mmCIF bytes | Parsing never panics or hangs; every file it accepts writes BinaryCIF that reads back and decodes |

Both may reject any input with an error. A panic, hang, or out-of-memory is a bug.

## Running

```bash
cargo install cargo-fuzz
cd fuzz
cargo +nightly fuzz run cif_parse corpus/cif_parse seeds/cif_parse ../tests/data -- -dict=cif.dict -max_len=8192
cargo +nightly fuzz run bcif_read corpus/bcif_read seeds/bcif_read ../tests/data -- -max_len=8192
```

Add `-max_total_time=<seconds>` to stop after a while. Without nightly Rust, use
`RUSTC_BOOTSTRAP=1 cargo fuzz run -s none ...` on stable (no AddressSanitizer).

`seeds/` holds small hand-written inputs and is checked in. `corpus/` grows as the
fuzzer finds new paths and is not. A failing input is saved under `artifacts/`;
replay it with `cargo fuzz run <target> <file>`, then add a unit test for it.

CI fuzzes each target for 2 minutes on pull requests that touch the library, and
for 20 minutes every Monday.

## Row limit

Run-length encoding can legitimately expand a few bytes into gigabytes (a file
can declare billions of identical rows). `bcif_read` reads with
`ReadOptions::max_rows(1 << 20)`, as a service reading untrusted files should, so
such files are rejected before decoding.
