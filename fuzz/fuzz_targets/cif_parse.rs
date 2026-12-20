//! Fuzz the text mmCIF parser.
//!
//! Any input may be rejected with an error, but none may panic. Whatever the parser
//! accepts must encode to BinaryCIF that reads back and decodes cleanly.
#![no_main]

use libfuzzer_sys::fuzz_target;
use open_bcif::cif;
use open_bcif::document::{self, ReadOptions};

fuzz_target!(|data: &[u8]| {
    let Ok(file) = cif::read_bytes(data, &ReadOptions::default()) else {
        return;
    };
    let bytes = file.to_bytes().expect("a parsed file must serialize");
    let back = document::read_bytes(&bytes, &ReadOptions::default())
        .expect("our own BinaryCIF output must read back");
    assert_eq!(back.data_blocks.len(), file.data_blocks.len());
    for block in &back.data_blocks {
        for category in &block.categories {
            for column in &category.columns {
                column
                    .decode(category.row_count as usize)
                    .unwrap_or_else(|e| panic!("our own output failed to decode: {e:#}"));
            }
        }
    }
});
