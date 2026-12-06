use crate::streaming::parser::StreamingParser;
use indicatif::{ProgressBar, ProgressStyle};
use std::fs::File;
use std::io::BufReader;

pub fn validate(input_path: &str) -> anyhow::Result<()> {
    let file = File::open(input_path)?;
    let reader = BufReader::new(file);
    let mut parser = StreamingParser::new(reader);

    println!("Parsing BinaryCIF file: {}", input_path);
    let (version, encoder, block_count) = parser.parse_file_metadata()?;

    println!("File version: {}", version);
    println!("Encoder: {}", encoder);
    println!("Data blocks: {}", block_count);

    let pb = ProgressBar::new(block_count as u64);
    pb.set_style(ProgressStyle::default_bar()
        .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} ({eta}) {msg}")?
        .progress_chars("#>-"));

    for i in 0..block_count {
        pb.set_message(format!("Block {}", i));
        let block = parser.next_data_block_header()?;
        for _ in 0..block.category_count {
            let category = parser.next_category_header()?;
            for _ in 0..category.column_count {
                let column = parser.next_column()?;
                let values = crate::encoding::decoders::decode_encoded(
                    &column.data.data,
                    &column.data.encoding,
                )?;
                anyhow::ensure!(
                    values.len() == category.row_count as usize,
                    "Block '{}' category '{}' column '{}' has {} values, expected {}",
                    block.header,
                    category.name,
                    column.name,
                    values.len(),
                    category.row_count
                );
                if let Some(mask) = &column.mask {
                    let masks =
                        crate::encoding::decoders::decode_encoded(&mask.data, &mask.encoding)?;
                    anyhow::ensure!(
                        masks.len() == category.row_count as usize,
                        "Block '{}' category '{}' column '{}' mask length does not match rowCount",
                        block.header,
                        category.name,
                        column.name
                    );
                    anyhow::ensure!(
                        masks.iter().all(|m| matches!(m.as_str(), "0" | "1" | "2")),
                        "Block '{}' category '{}' column '{}' contains an invalid mask value",
                        block.header,
                        category.name,
                        column.name
                    );
                }
            }
        }

        pb.inc(1);
    }

    parser.ensure_eof()?;

    pb.finish_with_message("Validation complete");
    println!("Validation successful.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_utils::create_sample_bcif;
    use std::fs;

    #[test]
    fn test_validate_functional() {
        let path = "test_validate.bcif";
        create_sample_bcif(path).unwrap();

        let res = validate(path);
        assert!(res.is_ok());

        fs::remove_file(path).unwrap();
    }

    #[test]
    fn test_validate_large() {
        let path = "test_validate_large.bcif";
        crate::test_utils::create_large_bcif(path, 100).unwrap();

        let res = validate(path);
        assert!(res.is_ok());

        fs::remove_file(path).unwrap();
    }

    #[test]
    fn test_validate_rejects_trailing_bytes() {
        let path = "test_validate_trailing.bcif";
        create_sample_bcif(path).unwrap();
        use std::io::Write;
        std::fs::OpenOptions::new()
            .append(true)
            .open(path)
            .unwrap()
            .write_all(&[0])
            .unwrap();
        assert!(validate(path).is_err());
        fs::remove_file(path).unwrap();
    }
}
