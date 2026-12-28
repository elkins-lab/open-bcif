use crate::document::Input;
use crate::streaming::parser::StreamingParser;
use crate::streaming::writer::{
    write_block_start, write_category_start, write_column, write_file_start,
};
use anyhow::Context;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

pub fn merge(inputs: &[String], output_path: &str) -> anyhow::Result<()> {
    if inputs.is_empty() {
        anyhow::bail!("No input files provided for merge");
    }
    let output = Path::new(output_path);
    let output_identity = if output.exists() {
        output.canonicalize()?
    } else {
        let parent = output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        parent
            .canonicalize()?
            .join(output.file_name().context("Output path has no file name")?)
    };
    for input in inputs {
        anyhow::ensure!(
            File::open(input)?.metadata()?.is_file(),
            "Merge input is not a regular file: {}",
            input
        );
        anyhow::ensure!(
            Path::new(input).canonicalize()? != output_identity,
            "Merge output must not overwrite an input file: {}",
            input
        );
    }

    println!("Merging {} files into {}", inputs.len(), output_path);

    // Read metadata first so the output array length is known before streaming blocks.
    let mut metadata = Vec::with_capacity(inputs.len());
    let mut final_version: Option<String> = None;
    let mut total_blocks = 0u32;

    for input_path in inputs {
        let file = File::open(input_path)
            .with_context(|| format!("Failed to open input file: {}", input_path))?;
        let input =
            Input::new(file, None).with_context(|| format!("Failed to read {}", input_path))?;
        let mut parser = StreamingParser::new(input);

        let (version, encoder, block_count) = parser.parse_file_metadata()?;

        if let Some(expected) = &final_version {
            anyhow::ensure!(
                expected == &version,
                "Cannot merge BinaryCIF versions {} and {}",
                expected,
                version
            );
        } else {
            final_version = Some(version.clone());
        }
        total_blocks = total_blocks
            .checked_add(block_count)
            .context("Merged block count overflow")?;
        metadata.push((version, encoder, block_count));

        println!("  Reading {} blocks from {}", block_count, input_path);
    }

    let out_file = File::create(output_path).context("Failed to create output file")?;
    let mut writer = BufWriter::new(out_file);

    let encoder = metadata
        .first()
        .map(|(_, e, _)| e.as_str())
        .unwrap_or("open-bcif");
    write_file_start(
        &mut writer,
        final_version.as_deref().unwrap_or(""),
        &format!("{} (merged)", encoder),
        total_blocks,
    )?;
    for (input_path, (version, _, block_count)) in inputs.iter().zip(metadata.iter()) {
        let file = File::open(input_path)
            .with_context(|| format!("Failed to reopen input file: {}", input_path))?;
        let mut parser = StreamingParser::new(Input::new(file, None)?);
        let (actual_version, _, actual_count) = parser.parse_file_metadata()?;
        anyhow::ensure!(
            actual_version == *version && actual_count == *block_count,
            "Input changed while merge was running: {}",
            input_path
        );
        for _ in 0..*block_count {
            let block = parser.next_data_block_header()?;
            write_block_start(&mut writer, &block)?;
            for _ in 0..block.category_count {
                let category = parser.next_category_header()?;
                write_category_start(&mut writer, &category)?;
                for _ in 0..category.column_count {
                    write_column(&mut writer, &parser.next_column()?)?;
                }
            }
        }
        parser.ensure_eof()?;
    }
    // Dropping a BufWriter ignores write errors, so flush it explicitly.
    writer.flush().context("Failed to write output file")?;
    println!("Merge successful.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_utils::create_sample_bcif;
    use std::fs;
    use std::io::BufReader;

    #[test]
    fn test_merge_functional() {
        let in1 = "test_merge_1.bcif";
        let in2 = "test_merge_2.bcif";
        let out = "test_merged.bcif";

        create_sample_bcif(in1).unwrap();
        create_sample_bcif(in2).unwrap();

        merge(&[in1.to_string(), in2.to_string()], out).unwrap();

        // Verify output
        let file = File::open(out).unwrap();
        let reader = BufReader::new(file);
        let mut parser = StreamingParser::new(reader);
        let (_, _, block_count) = parser.parse_file_metadata().unwrap();
        assert_eq!(block_count, 4); // 2 from each sample

        // Clean up
        fs::remove_file(in1).unwrap();
        fs::remove_file(in2).unwrap();
        fs::remove_file(out).unwrap();
    }
    #[test]
    fn test_merge_empty_inputs() {
        let out = "test_merged_empty.bcif";
        let result = merge(&[], out);
        assert!(result.is_err());
        assert_eq!(
            result.unwrap_err().to_string(),
            "No input files provided for merge"
        );
    }

    #[test]
    fn test_merge_rejects_output_that_is_an_input() {
        let input = "test_merge_same_path.bcif";
        create_sample_bcif(input).unwrap();
        let result = merge(&[input.to_string()], input);
        assert!(result.is_err());
        assert!(File::open(input).is_ok());
        fs::remove_file(input).unwrap();
    }

    #[test]
    fn test_merge_rejects_incompatible_versions() {
        let input_a = "test_merge_version_a.bcif";
        let input_b = "test_merge_version_b.bcif";
        let output = "test_merge_version_output.bcif";
        create_sample_bcif(input_a).unwrap();
        let mut different_version = crate::test_utils::create_complex_sample();
        different_version.version = "incompatible-version".to_string();
        let file = File::create(input_b).unwrap();
        rmp_serde::encode::write_named(&mut BufWriter::new(file), &different_version).unwrap();

        let result = merge(&[input_a.into(), input_b.into()], output);
        assert!(result.is_err());
        assert!(!Path::new(output).exists());
        fs::remove_file(input_a).unwrap();
        fs::remove_file(input_b).unwrap();
    }
}
