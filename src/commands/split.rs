use crate::document::Input;
use crate::streaming::parser::StreamingParser;
use crate::streaming::writer::{
    write_block_start, write_category_start, write_column, write_file_start,
};
use anyhow::Context;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

pub fn split(input_path: &str, output_dir: &str) -> anyhow::Result<()> {
    let file = File::open(input_path).context("Failed to open input file")?;
    let mut parser = StreamingParser::new(Input::new(file, None)?);

    println!("Splitting BinaryCIF file: {}", input_path);
    let (version, encoder, block_count) = parser.parse_file_metadata()?;

    // Create output directory if it doesn't exist
    std::fs::create_dir_all(output_dir).context("Failed to create output directory")?;

    for i in 0..block_count {
        let block = parser.next_data_block_header()?;
        let output_filename = format!("block_{}_{}.bcif", i, sanitize_filename(&block.header));
        let output_path = Path::new(output_dir).join(output_filename);

        println!(
            "  Writing Block {}: {} -> {:?}",
            i, block.header, output_path
        );

        let out_file = File::create(&output_path)?;
        let mut writer = BufWriter::new(out_file);

        write_file_start(&mut writer, &version, &format!("{} (split)", encoder), 1)?;
        write_block_start(&mut writer, &block)?;
        for _ in 0..block.category_count {
            let category = parser.next_category_header()?;
            write_category_start(&mut writer, &category)?;
            for _ in 0..category.column_count {
                write_column(&mut writer, &parser.next_column()?)?;
            }
        }
        // Dropping a BufWriter ignores write errors, so flush it explicitly.
        writer
            .flush()
            .with_context(|| format!("Failed to write {}", output_path.display()))?;
    }

    println!(
        "Split complete. Created {} files in {}",
        block_count, output_dir
    );
    Ok(())
}

fn sanitize_filename(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_utils::create_sample_bcif;
    use std::fs;
    use std::io::BufReader;

    #[test]
    fn test_split_functional() {
        let input = "test_split_input.bcif";
        let out_dir = "test_split_dir";
        create_sample_bcif(input).unwrap();

        split(input, out_dir).unwrap();

        let paths: Vec<_> = fs::read_dir(out_dir)
            .unwrap()
            .map(|r| r.unwrap().path())
            .collect();
        assert_eq!(paths.len(), 2);
        for path in &paths {
            let parsed = File::open(path).unwrap();
            let mut parser = StreamingParser::new(BufReader::new(parsed));
            assert_eq!(parser.parse_file_metadata().unwrap().2, 1);
            let block = parser.next_data_block_header().unwrap();
            for _ in 0..block.category_count {
                let category = parser.next_category_header().unwrap();
                for _ in 0..category.column_count {
                    parser.next_column().unwrap();
                }
            }
            parser.ensure_eof().unwrap();
        }

        // Clean up
        fs::remove_file(input).unwrap();
        fs::remove_dir_all(out_dir).unwrap();
    }
}
