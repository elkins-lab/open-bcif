//! Converting text mmCIF to BinaryCIF. The fixtures are the text and BinaryCIF
//! files RCSB distributes for the same entries, so the conversion should give the
//! same columns, types, and values as RCSB's own encoder.

use open_bcif::document::{ColumnValues, DecodedColumn, ReadOptions, ValueKind};
use open_bcif::streaming::File;

const ENTRIES: [&str; 2] = ["1crn", "1ubq"];

fn converted(entry: &str) -> File {
    open_bcif::cif::read_path(format!("tests/data/{entry}.cif"), &ReadOptions::default()).unwrap()
}

fn rcsb(entry: &str) -> File {
    open_bcif::document::read_path(format!("tests/data/{entry}.bcif"), &ReadOptions::default())
        .unwrap()
}

fn kind(values: &ColumnValues) -> ValueKind {
    match values {
        ColumnValues::Int(_) => ValueKind::Int,
        ColumnValues::Float(_) => ValueKind::Float,
        ColumnValues::Str(_) => ValueKind::Str,
    }
}

/// Values in present rows, plus which rows are present.
fn present(column: &DecodedColumn) -> (Vec<String>, Vec<bool>) {
    let rows = column.values.len();
    let text = |i: usize| match &column.values {
        ColumnValues::Int(v) => v[i].to_string(),
        ColumnValues::Float(v) => v[i].to_bits().to_string(),
        ColumnValues::Str(v) => v[i].clone(),
    };
    (
        (0..rows)
            .filter(|&i| column.is_present(i))
            .map(text)
            .collect(),
        (0..rows).map(|i| column.is_present(i)).collect(),
    )
}

#[test]
fn matches_rcsb_binary_cif() {
    for entry in ENTRIES {
        let ours = converted(entry);
        let theirs = rcsb(entry);
        assert_eq!(ours.data_blocks.len(), theirs.data_blocks.len());
        for (a, b) in ours.data_blocks.iter().zip(&theirs.data_blocks) {
            assert_eq!(a.header, b.header);
            let names = |block: &open_bcif::streaming::DataBlock| {
                block
                    .categories
                    .iter()
                    .map(|c| c.name.clone())
                    .collect::<Vec<_>>()
            };
            assert_eq!(names(a), names(b), "{entry}");
            for (ca, cb) in a.categories.iter().zip(&b.categories) {
                assert_eq!(ca.row_count, cb.row_count, "{entry} {}", ca.name);
                let columns: Vec<_> = cb.column_names().collect();
                assert_eq!(ca.column_names().collect::<Vec<_>>(), columns);
                for name in columns {
                    let x = ca.decode_column(name).unwrap().unwrap();
                    let y = cb.decode_column(name).unwrap().unwrap();
                    let at = format!("{entry} {}.{name}", ca.name);
                    assert_eq!(kind(&x.values), kind(&y.values), "{at}");
                    // RCSB sometimes records a `.` in the text as `?`, so only
                    // whether a value is present is compared, not which mask.
                    assert_eq!(present(&x), present(&y), "{at}");
                }
            }
        }
    }
}

#[test]
fn line_endings_do_not_matter() {
    // CIF treats CR, LF, and CRLF alike, so a file saved with Windows or classic
    // Mac line endings converts to the same BinaryCIF.
    let text = std::fs::read_to_string("tests/data/1crn.cif").unwrap();
    assert!(!text.contains('\r'), "fixture should have LF line endings");
    let lf = open_bcif::cif::parse(&text, &ReadOptions::default())
        .unwrap()
        .to_bytes()
        .unwrap();
    for ending in ["\r\n", "\r"] {
        let other = text.replace('\n', ending);
        let converted = open_bcif::cif::parse(&other, &ReadOptions::default())
            .unwrap()
            .to_bytes()
            .unwrap();
        assert!(
            converted == lf,
            "{ending:?} line endings changed the output"
        );
    }
}

#[test]
fn coordinates_are_exact_and_compact() {
    let file = converted("1crn");
    let atoms = file.data_blocks[0].category("atom_site").unwrap();
    let x = atoms.decode_column("Cartn_x").unwrap().unwrap();
    let ColumnValues::Float(x) = x.values else {
        panic!("Cartn_x should be float")
    };
    assert_eq!(x[0], 17.047);
    let size = file.to_bytes().unwrap().len();
    let rcsb = std::fs::metadata("tests/data/1crn.bcif").unwrap().len() as usize;
    assert!(size < rcsb, "{size} bytes, RCSB's file has {rcsb}");
}

/// Text -> BinaryCIF -> text -> BinaryCIF gives the same values and masks.
#[cfg(feature = "cli")]
#[test]
fn text_round_trip() {
    let dir = std::env::temp_dir().join(format!("open-bcif-cif-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for entry in ENTRIES {
        let first = converted(entry);
        let bcif = dir.join(format!("{entry}.bcif"));
        let text = dir.join(format!("{entry}.cif"));
        first.write_path(&bcif).unwrap();
        open_bcif::commands::convert::convert(
            bcif.to_str().unwrap(),
            text.to_str().unwrap(),
            "cif",
        )
        .unwrap();
        let second = open_bcif::cif::read_path(&text, &ReadOptions::default()).unwrap();
        for (a, b) in first.data_blocks[0]
            .categories
            .iter()
            .zip(&second.data_blocks[0].categories)
        {
            assert_eq!(a.name, b.name);
            for name in a.column_names() {
                let x = a.decode_column(name).unwrap().unwrap();
                let y = b.decode_column(name).unwrap().unwrap();
                assert_eq!(present(&x), present(&y), "{entry} {}.{name}", a.name);
                assert_eq!(x.mask, y.mask, "{entry} {}.{name}", a.name);
            }
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn max_rows_limits_loops() {
    let read = |options: ReadOptions| open_bcif::cif::read_path("tests/data/1crn.cif", &options);
    assert!(read(ReadOptions::default().max_rows(327)).is_ok());
    let err = read(ReadOptions::default().max_rows(326)).unwrap_err();
    assert!(
        format!("{err:#}").contains("atom_site has 327 rows"),
        "{err:#}"
    );
}
