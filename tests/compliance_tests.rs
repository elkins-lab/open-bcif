//! Real PDB entries must pass strict validation. The fixtures are checked in, so a
//! missing file fails the test instead of skipping it.

use rstest::rstest;
use std::path::Path;

#[rstest]
#[case::rcsb_1crn("tests/data/1crn.bcif")]
#[case::pdbe_1crn("tests/data/1crn_pdbe.bcif")]
#[case::rcsb_1ubq("tests/data/1ubq.bcif")]
fn real_pdb_entry_validates(#[case] path: &str) {
    assert!(Path::new(path).is_file(), "test fixture missing: {path}");
    if let Err(e) = open_bcif::commands::validate::validate(path) {
        panic!("validation failed for {path}: {e:?}");
    }
}
