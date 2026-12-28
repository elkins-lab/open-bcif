use assert_cmd::prelude::*;
use predicates::prelude::*;
use std::fs;
use std::process::Command;

#[test]
fn test_cli_help() {
    let mut cmd = Command::cargo_bin("open-bcif").unwrap();
    cmd.arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("open-bcif"));
}

#[test]
fn test_validate_success() {
    let path = "test_valid.bcif";
    open_bcif::test_utils::create_sample_bcif(path).unwrap();

    let mut cmd = Command::cargo_bin("open-bcif").unwrap();
    cmd.arg("validate").arg(path).assert().success();

    fs::remove_file(path).unwrap();
}

#[test]
fn test_split_success() {
    let path = "test_split.bcif";
    let out_dir = "test_split_out";
    open_bcif::test_utils::create_sample_bcif(path).unwrap();
    let _ = fs::remove_dir_all(out_dir);

    let mut cmd = Command::cargo_bin("open-bcif").unwrap();
    cmd.arg("split")
        .arg(path)
        .arg("--output-dir")
        .arg(out_dir)
        .assert()
        .success();

    // Verify files were created
    let entries: Vec<_> = fs::read_dir(out_dir).unwrap().collect();
    assert!(!entries.is_empty());

    fs::remove_file(path).unwrap();
    fs::remove_dir_all(out_dir).unwrap();
}

#[test]
fn test_merge_success() {
    let in1 = "test_m1.bcif";
    let in2 = "test_m2.bcif";
    let out = "test_merged_cli.bcif";
    open_bcif::test_utils::create_sample_bcif(in1).unwrap();
    open_bcif::test_utils::create_sample_bcif(in2).unwrap();

    let mut cmd = Command::cargo_bin("open-bcif").unwrap();
    cmd.arg("merge")
        .arg(in1)
        .arg(in2)
        .arg("--output")
        .arg(out)
        .assert()
        .success();

    assert!(fs::metadata(out).is_ok());

    fs::remove_file(in1).unwrap();
    fs::remove_file(in2).unwrap();
    fs::remove_file(out).unwrap();
}

#[test]
fn test_convert_success() {
    let path = "test_conv.bcif";
    let out = "test_conv.cif";
    open_bcif::test_utils::create_sample_bcif(path).unwrap();

    let mut cmd = Command::cargo_bin("open-bcif").unwrap();
    cmd.arg("convert")
        .arg(path)
        .arg("--output")
        .arg(out)
        .arg("--format")
        .arg("cif")
        .assert()
        .success();

    let content = fs::read_to_string(out).unwrap();
    assert!(content.contains("data_TEST_BLOCK_1"));

    fs::remove_file(path).unwrap();
    fs::remove_file(out).unwrap();
}

#[test]
fn test_validate_missing_file() {
    let mut cmd = Command::cargo_bin("open-bcif").unwrap();
    cmd.arg("validate")
        .arg("non_existent_file.bcif")
        .assert()
        .failure();
}

#[test]
fn test_validate_corrupted_file() {
    let path = "test_corrupt_cli.bcif";
    fs::write(path, vec![0x93, 0x01, 0x02, 0x03]).unwrap(); // Random bytes

    let mut cmd = Command::cargo_bin("open-bcif").unwrap();
    cmd.arg("validate").arg(path).assert().failure();

    fs::remove_file(path).unwrap();
}

#[test]
fn test_convert_invalid_format() {
    let path = "test_fmt.bcif";
    open_bcif::test_utils::create_sample_bcif(path).unwrap();

    let mut cmd = Command::cargo_bin("open-bcif").unwrap();
    cmd.arg("convert")
        .arg(path)
        .arg("--output")
        .arg("out.txt")
        .arg("--format")
        .arg("yaml") // Unsupported
        .assert()
        .failure();

    fs::remove_file(path).unwrap();
}

#[test]
fn test_inspect_lists_categories() {
    Command::cargo_bin("open-bcif")
        .unwrap()
        .args(["inspect", "tests/data/1crn.bcif"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Block 1CRN (53 categories)"))
        .stdout(predicate::str::is_match(r"atom_site\s+327\s+21").unwrap());
}

#[test]
fn test_inspect_category_json() {
    let output = Command::cargo_bin("open-bcif")
        .unwrap()
        .args([
            "inspect",
            "tests/data/1crn.bcif",
            "-c",
            "atom_site",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value[0]["category"]["name"], "atom_site");
}

#[test]
fn test_get_writes_csv_file_from_gzip_input() {
    let dir = std::env::temp_dir().join(format!("open-bcif-get-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let gz = dir.join("1crn.bcif.gz");
    let out = dir.join("atoms.csv");
    {
        use std::io::Write;
        let mut encoder = flate2::write::GzEncoder::new(
            fs::File::create(&gz).unwrap(),
            flate2::Compression::default(),
        );
        encoder
            .write_all(&fs::read("tests/data/1crn.bcif").unwrap())
            .unwrap();
        encoder.finish().unwrap();
    }
    Command::cargo_bin("open-bcif")
        .unwrap()
        .args([
            "get",
            gz.to_str().unwrap(),
            "atom_site",
            "-c",
            "id,Cartn_x",
            "-o",
        ])
        .arg(&out)
        .assert()
        .success()
        .stdout(predicate::str::is_empty());
    let text = fs::read_to_string(&out).unwrap();
    assert!(text.starts_with("id,Cartn_x\n1,17.047\n"));
    assert_eq!(text.lines().count(), 328);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn test_get_unknown_category_fails() {
    Command::cargo_bin("open-bcif")
        .unwrap()
        .args(["get", "tests/data/1crn.bcif", "not_a_category"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("No category 'not_a_category'"));
}

#[test]
fn test_convert_cif_to_bcif() {
    let out = std::env::temp_dir().join(format!("open-bcif-cli-{}.bcif", std::process::id()));
    Command::cargo_bin("open-bcif")
        .unwrap()
        .args([
            "convert",
            "tests/data/1crn.cif",
            "--format",
            "bcif",
            "--output",
        ])
        .arg(&out)
        .assert()
        .success();
    Command::cargo_bin("open-bcif")
        .unwrap()
        .arg("validate")
        .arg(&out)
        .assert()
        .success();
    Command::cargo_bin("open-bcif")
        .unwrap()
        .args(["inspect", "-c", "atom_site"])
        .arg(&out)
        .assert()
        .success()
        .stdout(
            predicates::str::contains("Cartn_x").and(predicates::str::contains("FixedPoint(1000)")),
        );
    fs::remove_file(out).unwrap();
}

/// Commands must fail when their output can't be written, even if it is small enough
/// to sit in the write buffer until the end. A file size limit of 0 makes every write
/// to a file fail, as a full disk would.
#[cfg(unix)]
#[test]
fn write_failures_are_reported() {
    let dir = std::env::temp_dir().join(format!("open-bcif-full-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let input = dir.join("in.bcif");
    open_bcif::test_utils::create_sample_bcif(input.to_str().unwrap()).unwrap();
    assert!(
        fs::metadata(&input).unwrap().len() < 4096,
        "the input must fit in the write buffer"
    );

    for args in [
        &["merge", "in.bcif", "-o", "merged.bcif"][..],
        &["split", "in.bcif", "-o", "blocks"],
        &["convert", "in.bcif", "-f", "cif", "-o", "out.cif"],
        &["convert", "in.cif", "-f", "bcif", "-o", "out.bcif"],
    ] {
        fs::write(dir.join("in.cif"), "data_A\n_a.b 1\n").unwrap();
        let run = |setup: &str| {
            let mut cmd = Command::new("sh");
            cmd.current_dir(&dir)
                .arg("-c")
                .arg(format!("{setup} exec \"$0\" \"$@\""))
                .arg(assert_cmd::cargo::cargo_bin("open-bcif"))
                .args(args);
            cmd.assert()
        };
        // The same command works without the limit, so only the limit makes it fail.
        run("").success();
        // Ignoring SIGXFSZ turns the limit into a write error instead of a signal.
        run("trap '' XFSZ; ulimit -f 0;")
            .failure()
            .stderr(predicate::str::contains("os error"));
    }
    fs::remove_dir_all(dir).unwrap();
}

/// Every command that reads BinaryCIF accepts it gzip-compressed, with the same result.
#[test]
fn commands_read_gzip_input() {
    use std::io::Write;
    let dir = std::env::temp_dir().join(format!("open-bcif-gz-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let plain = fs::read("tests/data/1crn.bcif").unwrap();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&plain).unwrap();
    fs::write(dir.join("a.bcif"), &plain).unwrap();
    fs::write(dir.join("b.bcif.gz"), gz.finish().unwrap()).unwrap();
    let run = |args: &[&str]| {
        Command::cargo_bin("open-bcif")
            .unwrap()
            .current_dir(&dir)
            .args(args)
            .assert()
            .success();
    };
    let same = |a: &str, b: &str| {
        assert!(
            fs::read(dir.join(a)).unwrap() == fs::read(dir.join(b)).unwrap(),
            "{a} and {b} differ"
        );
    };

    run(&["validate", "b.bcif.gz"]);
    run(&["convert", "a.bcif", "-f", "cif", "-o", "a.cif"]);
    run(&["convert", "b.bcif.gz", "-f", "cif", "-o", "b.cif"]);
    same("a.cif", "b.cif");
    run(&["split", "a.bcif", "-o", "a"]);
    run(&["split", "b.bcif.gz", "-o", "b"]);
    same("a/block_0_1CRN.bcif", "b/block_0_1CRN.bcif");
    run(&["merge", "a.bcif", "a.bcif", "-o", "aa.bcif"]);
    run(&["merge", "a.bcif", "b.bcif.gz", "-o", "ab.bcif"]);
    same("aa.bcif", "ab.bcif");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn text_cif_given_as_bcif_is_explained() {
    for command in ["validate", "inspect"] {
        Command::cargo_bin("open-bcif")
            .unwrap()
            .args([command, "tests/data/1crn.cif"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("text CIF, not BinaryCIF"));
    }
}

/// CIF can't express a loop without values, so empty categories are left out.
#[test]
fn convert_leaves_out_empty_categories() {
    use open_bcif::document::{ColumnValues, DecodedColumn, ReadOptions};
    use open_bcif::streaming::{Category, DataBlock, File};
    let dir = std::env::temp_dir().join(format!("open-bcif-empty-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let category = |name: &str, values: Vec<i64>| {
        let column = DecodedColumn {
            name: "x".into(),
            values: ColumnValues::Int(values),
            mask: None,
        };
        Category::encode(name, &[column]).unwrap()
    };
    File::new(vec![DataBlock {
        header: "A".into(),
        categories: vec![category("empty", vec![]), category("full", vec![1, 2])],
    }])
    .write_path(dir.join("in.bcif"))
    .unwrap();
    Command::cargo_bin("open-bcif")
        .unwrap()
        .current_dir(&dir)
        .args(["convert", "in.bcif", "-f", "cif", "-o", "out.cif"])
        .assert()
        .success();
    let text = fs::read_to_string(dir.join("out.cif")).unwrap();
    assert!(!text.contains("_empty"), "{text}");
    assert_eq!(text.matches("loop_").count(), 1, "{text}");
    let back = open_bcif::cif::parse(&text, &ReadOptions::default()).unwrap();
    assert_eq!(back.data_blocks[0].categories.len(), 1);
    fs::remove_dir_all(dir).unwrap();
}
