use crate::streaming::parser::{CategoryHeader, DataBlockHeader};
use crate::streaming::Column;
use std::io::Write;

/// Write the root map and begin its `dataBlocks` array.
pub fn write_file_start<W: Write>(
    writer: &mut W,
    version: &str,
    encoder: &str,
    blocks: u32,
) -> anyhow::Result<()> {
    rmp::encode::write_map_len(writer, 3)?;
    rmp::encode::write_str(writer, "version")?;
    rmp::encode::write_str(writer, version)?;
    rmp::encode::write_str(writer, "encoder")?;
    rmp::encode::write_str(writer, encoder)?;
    rmp::encode::write_str(writer, "dataBlocks")?;
    rmp::encode::write_array_len(writer, blocks)?;
    Ok(())
}

/// Begin a DataBlock whose category count is already known from the parser.
pub fn write_block_start<W: Write>(writer: &mut W, block: &DataBlockHeader) -> anyhow::Result<()> {
    rmp::encode::write_map_len(writer, 2)?;
    rmp::encode::write_str(writer, "header")?;
    rmp::encode::write_str(writer, &block.header)?;
    rmp::encode::write_str(writer, "categories")?;
    rmp::encode::write_array_len(writer, block.category_count)?;
    Ok(())
}

/// Begin a Category whose columns are then serialized individually.
pub fn write_category_start<W: Write>(
    writer: &mut W,
    category: &CategoryHeader,
) -> anyhow::Result<()> {
    rmp::encode::write_map_len(writer, 3)?;
    rmp::encode::write_str(writer, "name")?;
    rmp::encode::write_str(writer, &category.name)?;
    rmp::encode::write_str(writer, "rowCount")?;
    rmp::encode::write_u32(writer, category.row_count)?;
    rmp::encode::write_str(writer, "columns")?;
    rmp::encode::write_array_len(writer, category.column_count)?;
    Ok(())
}

pub fn write_column<W: Write>(writer: &mut W, column: &Column) -> anyhow::Result<()> {
    rmp_serde::encode::write_named(writer, column)?;
    Ok(())
}
