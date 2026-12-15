use open_bcif::document::{read_path, ColumnValues, ReadOptions};
use open_bcif::streaming::File;

const RCSB: &str = "tests/data/1crn.bcif"; // python-mmcif encoder (RCSB)
const PDBE: &str = "tests/data/1crn_pdbe.bcif"; // Mol* ciftools encoder (PDBe)

fn atom_site(path: &str) -> File {
    read_path(path, &ReadOptions::default().categories(["atom_site"])).unwrap()
}

fn column(file: &File, name: &str) -> ColumnValues {
    file.data_blocks[0]
        .category("atom_site")
        .unwrap()
        .decode_column(name)
        .unwrap()
        .unwrap_or_else(|| panic!("missing column {name}"))
        .values
}

fn floats(v: ColumnValues) -> Vec<f64> {
    match v {
        ColumnValues::Float(v) => v,
        other => panic!("expected floats, got {other:?}"),
    }
}

#[test]
fn every_column_of_real_files_decodes() {
    for path in [RCSB, PDBE, "tests/data/1ubq.bcif"] {
        let file = read_path(path, &ReadOptions::default()).unwrap();
        for block in &file.data_blocks {
            for category in &block.categories {
                for name in category.column_names() {
                    let column = category.decode_column(name).unwrap().unwrap();
                    assert_eq!(column.values.len(), category.row_count as usize);
                }
            }
        }
    }
}

#[test]
fn category_filter_keeps_only_requested_categories() {
    let file = atom_site(RCSB);
    let names: Vec<_> = file.data_blocks[0]
        .categories
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(names, ["_atom_site"]);
}

#[test]
fn atom_site_has_expected_types_and_values() {
    let file = atom_site(PDBE);
    let x = floats(column(&file, "Cartn_x"));
    assert_eq!(x.len(), 327);
    assert!((x[0] - 17.047).abs() < 1e-9);
    assert_eq!(
        column(&file, "id"),
        ColumnValues::Int((1..=327).collect::<Vec<_>>())
    );
    match column(&file, "label_atom_id") {
        ColumnValues::Str(v) => assert_eq!(&v[..3], ["N", "CA", "C"]),
        other => panic!("expected strings, got {other:?}"),
    }
}

/// The same entry encoded by two different producers must decode to the same values.
#[test]
fn rcsb_and_pdbe_encodings_agree() {
    let rcsb = atom_site(RCSB);
    let pdbe = atom_site(PDBE);
    for name in [
        "Cartn_x",
        "Cartn_y",
        "Cartn_z",
        "B_iso_or_equiv",
        "occupancy",
    ] {
        let a = floats(column(&rcsb, name));
        let b = floats(column(&pdbe, name));
        assert_eq!(a.len(), b.len(), "{name}");
        for (i, (a, b)) in a.iter().zip(&b).enumerate() {
            assert!((a - b).abs() < 1e-3, "{name}[{i}]: {a} != {b}");
        }
    }
    for name in [
        "id",
        "label_seq_id",
        "label_atom_id",
        "label_comp_id",
        "type_symbol",
    ] {
        assert_eq!(column(&rcsb, name), column(&pdbe, name), "{name}");
    }
}

/// The compact string-table decode must expand to exactly what `decode` returns.
#[test]
fn string_tables_match_full_decode() {
    let mut checked = 0;
    for path in [RCSB, PDBE, "tests/data/1ubq.bcif"] {
        let file = read_path(path, &ReadOptions::default()).unwrap();
        for category in &file.data_blocks[0].categories {
            let rows = category.row_count as usize;
            for column in &category.columns {
                let table = column.decode_string_table(rows).unwrap();
                match (table, column.decode(rows).unwrap()) {
                    (Some(table), decoded) => {
                        assert_eq!(ColumnValues::Str(table.expand()), decoded.values);
                        assert_eq!(column.decode_mask(rows).unwrap(), decoded.mask);
                        checked += 1;
                    }
                    (None, decoded) => {
                        assert!(!matches!(decoded.values, ColumnValues::Str(_)))
                    }
                }
            }
        }
    }
    assert!(checked > 1000, "only {checked} string columns checked");
}
