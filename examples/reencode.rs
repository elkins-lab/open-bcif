//! Decode every column of a BinaryCIF file and encode it again with open-bcif's
//! encoder.
//!
//! ```text
//! cargo run --example reencode -- input.bcif output.bcif
//! ```

use open_bcif::document::{read_path, ReadOptions};
use open_bcif::streaming::{Category, DataBlock, File};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output] = args.as_slice() else {
        anyhow::bail!("usage: reencode <input.bcif> <output.bcif>");
    };

    let original = read_path(input, &ReadOptions::default())?;
    let mut blocks = Vec::new();
    for block in &original.data_blocks {
        let mut categories = Vec::new();
        for category in &block.categories {
            let columns = category
                .column_names()
                .map(|name| Ok(category.decode_column(name)?.expect("column exists")))
                .collect::<anyhow::Result<Vec<_>>>()?;
            categories.push(Category::encode(&category.name, &columns)?);
        }
        blocks.push(DataBlock {
            header: block.header.clone(),
            categories,
        });
    }
    File::new(blocks).write_path(output)?;

    let size = |path: &str| std::fs::metadata(path).map(|m| m.len());
    println!(
        "{input}: {} bytes -> {output}: {} bytes",
        size(input)?,
        size(output)?
    );
    Ok(())
}
