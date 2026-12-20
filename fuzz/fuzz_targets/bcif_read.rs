//! Fuzz the BinaryCIF reader and decoders.
//!
//! Any input may be rejected with an error, but none may panic. Every column that
//! decodes must also survive a re-encode and decode with the same values.
//!
//! Run-length encoding can legitimately turn a few bytes into gigabytes, so columns
//! whose run-length steps declare more than `MAX_RUN_LENGTH` values are skipped.
#![no_main]

use libfuzzer_sys::fuzz_target;
use open_bcif::document::{self, ColumnValues, DecodedColumn, ReadOptions};
use open_bcif::encoding::decoders::decode_encoded;
use open_bcif::encoding::{EncodedData, Encoding};
use open_bcif::streaming::Column;

const MAX_RUN_LENGTH: i32 = 1 << 20;

fuzz_target!(|data: &[u8]| {
    let Ok(file) = document::read_bytes(data, &ReadOptions::default()) else {
        return;
    };
    for block in &file.data_blocks {
        for category in &block.categories {
            let rows = category.row_count as usize;
            for column in &category.columns {
                if expands(&column.data) || column.mask.as_ref().is_some_and(expands) {
                    continue;
                }
                let _ = column.value_kind();
                // The command-line `validate` and `convert` commands decode this way.
                let _ = decode_encoded(&column.data.data, &column.data.encoding);
                let _ = column.decode_mask(rows);
                if let Ok(Some(table)) = column.decode_string_table(rows) {
                    assert_eq!(table.indices.len(), rows);
                    let _ = table.expand();
                }
                if let Ok(decoded) = column.decode(rows) {
                    round_trip(&decoded, rows);
                }
            }
        }
    }
});

fn round_trip(decoded: &DecodedColumn, rows: usize) {
    let encoded = Column::encode(decoded).expect("a decoded column must re-encode");
    let again = encoded
        .decode(rows)
        .expect("a re-encoded column must decode");
    // A mask with every row present is written as no mask, so compare row by row.
    let mask = |column: &DecodedColumn, row: usize| {
        column
            .mask
            .as_ref()
            .map_or(document::MASK_PRESENT, |m| m[row])
    };
    for row in 0..rows {
        assert_eq!(mask(&again, row), mask(decoded, row), "mask of row {row}");
    }
    for row in (0..rows).filter(|&row| decoded.is_present(row)) {
        match (&decoded.values, &again.values) {
            (ColumnValues::Int(a), ColumnValues::Int(b)) => assert_eq!(a[row], b[row]),
            (ColumnValues::Float(a), ColumnValues::Float(b)) => {
                assert_eq!(a[row].to_bits(), b[row].to_bits())
            }
            (ColumnValues::Str(a), ColumnValues::Str(b)) => assert_eq!(a[row], b[row]),
            (a, b) => panic!("type changed from {a:?} to {b:?}"),
        }
    }
}

fn expands(data: &EncodedData) -> bool {
    fn chain(encoding: &[Encoding]) -> bool {
        encoding.iter().any(|step| match step {
            Encoding::RunLength { src_size, .. } => *src_size > MAX_RUN_LENGTH,
            Encoding::StringArray {
                data_encoding,
                offset_encoding,
                ..
            } => chain(data_encoding) || chain(offset_encoding),
            _ => false,
        })
    }
    chain(&data.encoding)
}
