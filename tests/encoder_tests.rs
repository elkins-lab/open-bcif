//! Encoding must be lossless: writing columns to BinaryCIF and reading them back
//! gives the same values and masks.

use open_bcif::document::{read_bytes, ColumnValues, DecodedColumn, ReadOptions, MASK_PRESENT};
use open_bcif::streaming::{Category, DataBlock, File};
use proptest::prelude::*;

const FIXTURES: [&str; 3] = [
    "tests/data/1crn.bcif",
    "tests/data/1crn_pdbe.bcif",
    "tests/data/1ubq.bcif",
];

/// Write one category to BinaryCIF bytes, read it back, and decode it.
fn round_trip(columns: &[DecodedColumn]) -> Vec<DecodedColumn> {
    let category = Category::encode("test", columns).unwrap();
    let file = File::new(vec![DataBlock {
        header: "TEST".into(),
        categories: vec![category],
    }]);
    let read = read_bytes(&file.to_bytes().unwrap(), &ReadOptions::default()).unwrap();
    let category = read.data_blocks[0].category("test").unwrap();
    columns
        .iter()
        .map(|c| category.decode_column(&c.name).unwrap().unwrap())
        .collect()
}

/// The values a reader sees: missing rows are blanked, floats compared by bits.
#[derive(Debug, PartialEq)]
enum Seen {
    Int(Vec<i64>),
    Float(Vec<u64>),
    Str(Vec<String>),
}

fn seen(column: &DecodedColumn) -> (Seen, Option<Vec<u8>>) {
    let present = |row: usize| column.is_present(row);
    let values = match &column.values {
        ColumnValues::Int(v) => Seen::Int(
            (0..v.len())
                .map(|i| if present(i) { v[i] } else { 0 })
                .collect(),
        ),
        ColumnValues::Float(v) => Seen::Float(
            (0..v.len())
                .map(|i| if present(i) { v[i] } else { 0.0 }.to_bits())
                .collect(),
        ),
        ColumnValues::Str(v) => Seen::Str(
            (0..v.len())
                .map(|i| {
                    if present(i) {
                        v[i].clone()
                    } else {
                        String::new()
                    }
                })
                .collect(),
        ),
    };
    // A mask with every value present is the same as no mask.
    let mask = column
        .mask
        .clone()
        .filter(|m| m.iter().any(|&v| v != MASK_PRESENT));
    (values, mask)
}

fn assert_lossless(columns: &[DecodedColumn]) {
    for (before, after) in columns.iter().zip(round_trip(columns)) {
        assert_eq!(seen(before), seen(&after), "column {}", before.name);
    }
}

fn column(name: &str, values: ColumnValues, mask: Option<Vec<u8>>) -> DecodedColumn {
    DecodedColumn {
        name: name.into(),
        values,
        mask,
    }
}

fn int_values() -> impl Strategy<Value = Vec<i64>> {
    prop_oneof![
        prop::collection::vec(any::<i32>().prop_map(i64::from), 0..200),
        prop::collection::vec(-300i64..300, 0..200),
        // Sorted with repeats, like sequence and residue IDs.
        prop::collection::vec((0i64..3, 1usize..20), 0..30).prop_map(|steps| {
            let mut v = Vec::new();
            let mut current = 0;
            for (step, repeat) in steps {
                current += step;
                v.extend(std::iter::repeat_n(current, repeat));
            }
            v
        }),
        prop::collection::vec(0..=u32::MAX as i64, 0..50),
    ]
}

fn float_values() -> impl Strategy<Value = Vec<f64>> {
    prop_oneof![
        // Decimal values like coordinates, which should use FixedPoint.
        (
            0u32..5,
            prop::collection::vec(-1_000_000i64..1_000_000, 0..200)
        )
            .prop_map(|(digits, v)| {
                let factor = 10f64.powi(digits as i32);
                v.into_iter().map(|x| x as f64 / factor).collect()
            }),
        // Any bit pattern, including NaN, infinities, and -0.0.
        prop::collection::vec(any::<u64>().prop_map(f64::from_bits), 0..50),
    ]
}

fn str_values() -> impl Strategy<Value = Vec<String>> {
    prop::collection::vec(
        prop_oneof![
            prop::sample::select(vec!["A", "B", "CA", "HOH", "", ".", "?"]).prop_map(String::from),
            ".{0,8}",
        ],
        0..100,
    )
}

/// Values together with a mask of the same length (or none).
fn with_mask<T: std::fmt::Debug + Clone>(
    values: impl Strategy<Value = Vec<T>>,
) -> impl Strategy<Value = (Vec<T>, Option<Vec<u8>>)> {
    values.prop_flat_map(|v| {
        let n = v.len();
        (
            Just(v),
            prop::option::of(prop::collection::vec(
                prop::sample::select(vec![0u8, 0, 0, 1, 2]),
                n,
            )),
        )
    })
}

proptest! {
    #[test]
    fn ints_round_trip((values, mask) in with_mask(int_values())) {
        assert_lossless(&[column("v", ColumnValues::Int(values), mask)]);
    }

    #[test]
    fn floats_round_trip((values, mask) in with_mask(float_values())) {
        assert_lossless(&[column("v", ColumnValues::Float(values), mask)]);
    }

    #[test]
    fn strings_round_trip((values, mask) in with_mask(str_values())) {
        assert_lossless(&[column("v", ColumnValues::Str(values), mask)]);
    }
}

#[test]
fn real_pdb_entries_round_trip() {
    for path in FIXTURES {
        let original = open_bcif::document::read_path(path, &ReadOptions::default()).unwrap();
        for block in &original.data_blocks {
            for category in &block.categories {
                let columns: Vec<DecodedColumn> = category
                    .column_names()
                    .map(|name| category.decode_column(name).unwrap().unwrap())
                    .collect();
                for (before, after) in columns.iter().zip(round_trip(&columns)) {
                    assert_eq!(
                        seen(before),
                        seen(&after),
                        "{path}: {}.{}",
                        category.name,
                        before.name
                    );
                }
            }
        }
    }
}

#[test]
fn coordinates_use_fixed_point() {
    let file = open_bcif::document::read_path(FIXTURES[0], &ReadOptions::default()).unwrap();
    let atoms = file.data_blocks[0].category("atom_site").unwrap();
    let x = atoms.decode_column("Cartn_x").unwrap().unwrap();
    let encoded = Category::encode("atom_site", &[x]).unwrap();
    let kind = encoded.columns[0].data.encoding.first().unwrap();
    assert!(
        matches!(kind, open_bcif::encoding::Encoding::FixedPoint { factor, .. } if *factor == 1000.0),
        "{kind:?}"
    );
}

#[test]
fn encode_rejects_inconsistent_columns() {
    let a = column("a", ColumnValues::Int(vec![1, 2]), None);
    let short = column("b", ColumnValues::Int(vec![1]), None);
    assert!(Category::encode("c", &[a.clone(), short]).is_err());
    assert!(Category::encode("c", &[a.clone(), a.clone()]).is_err());
    assert!(Category::encode("c", &[]).is_err());
    let bad_mask = column("m", ColumnValues::Int(vec![1, 2]), Some(vec![0]));
    assert!(Category::encode("c", &[bad_mask]).is_err());
    assert_eq!(
        Category::encode("_c", std::slice::from_ref(&a))
            .unwrap()
            .name,
        "_c"
    );
    assert_eq!(Category::encode("c", &[a]).unwrap().name, "_c");
}
