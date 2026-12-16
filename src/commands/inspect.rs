//! `open-bcif inspect`: summarize what a BinaryCIF file contains.

use crate::document::{normalize_name, read_path, ReadOptions};
use crate::encoding::Encoding;
use crate::streaming::{Category, File};
use serde_json::json;
use std::io::Write;

/// Print an overview of `input` to `out`: blocks and categories, or, with `category`,
/// that category's columns with their types, encodings, and missing-value counts.
pub fn inspect<W: Write>(
    input: &str,
    category: Option<&str>,
    as_json: bool,
    out: &mut W,
) -> anyhow::Result<()> {
    let options = match category {
        Some(name) => ReadOptions::default().categories([name]),
        None => ReadOptions::default(),
    };
    let file = read_path(input, &options)?;
    match category {
        Some(name) => {
            let found: Vec<_> = file
                .data_blocks
                .iter()
                .filter_map(|b| b.category(name).map(|c| (b.header.as_str(), c)))
                .collect();
            anyhow::ensure!(!found.is_empty(), "No category '{}' in {}", name, input);
            if as_json {
                let blocks: Vec<_> = found
                    .iter()
                    .map(|(header, c)| {
                        Ok(json!({ "block": header, "category": category_json(c, true)? }))
                    })
                    .collect::<anyhow::Result<_>>()?;
                writeln!(out, "{}", serde_json::to_string_pretty(&blocks)?)?;
            } else {
                for (header, c) in found {
                    write_columns(out, header, c)?;
                }
            }
        }
        None if as_json => {
            writeln!(out, "{}", serde_json::to_string_pretty(&file_json(&file)?)?)?;
        }
        None => write_overview(out, input, &file)?,
    }
    Ok(())
}

fn write_overview<W: Write>(out: &mut W, input: &str, file: &File) -> anyhow::Result<()> {
    writeln!(out, "{input}")?;
    writeln!(
        out,
        "BinaryCIF {}, written by {}",
        file.version, file.encoder
    )?;
    for block in &file.data_blocks {
        writeln!(
            out,
            "\nBlock {} ({} categories)\n",
            block.header,
            block.categories.len()
        )?;
        let width = block
            .categories
            .iter()
            .map(|c| normalize_name(&c.name).len())
            .max()
            .unwrap_or(0)
            .max("Category".len());
        writeln!(
            out,
            "  {:<width$}  {:>9}  {:>7}",
            "Category", "Rows", "Columns"
        )?;
        for c in &block.categories {
            writeln!(
                out,
                "  {:<width$}  {:>9}  {:>7}",
                normalize_name(&c.name),
                c.row_count,
                c.columns.len()
            )?;
        }
    }
    Ok(())
}

fn write_columns<W: Write>(out: &mut W, header: &str, category: &Category) -> anyhow::Result<()> {
    writeln!(
        out,
        "Block {header}, category {} ({} rows)\n",
        normalize_name(&category.name),
        category.row_count
    )?;
    let width = category
        .columns
        .iter()
        .map(|c| c.name.len())
        .max()
        .unwrap_or(0)
        .max("Column".len());
    writeln!(
        out,
        "  {:<width$}  {:<5}  {:>7}  Encoding",
        "Column", "Type", "Missing"
    )?;
    let rows = category.row_count as usize;
    for column in &category.columns {
        let missing = missing_count(column.decode_mask(rows)?);
        writeln!(
            out,
            "  {:<width$}  {:<5}  {:>7}  {}",
            column.name,
            column.value_kind()?.to_string(),
            missing,
            encoding_chain(&column.data.encoding)
        )?;
    }
    Ok(())
}

fn missing_count(mask: Option<Vec<u8>>) -> usize {
    mask.map_or(0, |m| m.iter().filter(|&&v| v != 0).count())
}

/// Encoding steps outermost first, e.g. `StringArray(data: Delta > RunLength > ByteArray)`.
fn encoding_chain(encoding: &[Encoding]) -> String {
    encoding
        .iter()
        .map(|e| match e {
            Encoding::StringArray { data_encoding, .. } => {
                format!("StringArray(indices: {})", encoding_chain(data_encoding))
            }
            Encoding::ByteArray { data_type } => format!("ByteArray({})", type_name(*data_type)),
            Encoding::IntegerPacking { byte_count, .. } => format!("IntegerPacking({byte_count})"),
            Encoding::Delta { .. } => "Delta".to_string(),
            Encoding::RunLength { .. } => "RunLength".to_string(),
            Encoding::FixedPoint { factor, .. } => format!("FixedPoint({factor})"),
            Encoding::IntervalQuantization { num_steps, .. } => {
                format!("IntervalQuantization({num_steps})")
            }
        })
        .collect::<Vec<_>>()
        .join(" > ")
}

fn type_name(data_type: i32) -> String {
    match data_type {
        1 => "int8".into(),
        2 => "int16".into(),
        3 => "int32".into(),
        4 => "uint8".into(),
        5 => "uint16".into(),
        6 => "uint32".into(),
        32 => "float32".into(),
        33 => "float64".into(),
        other => format!("type {other}"),
    }
}

fn file_json(file: &File) -> anyhow::Result<serde_json::Value> {
    let blocks = file
        .data_blocks
        .iter()
        .map(|b| {
            Ok(json!({
                "header": b.header,
                "categories": b.categories.iter()
                    .map(|c| category_json(c, false))
                    .collect::<anyhow::Result<Vec<_>>>()?,
            }))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(json!({ "version": file.version, "encoder": file.encoder, "blocks": blocks }))
}

fn category_json(category: &Category, with_columns: bool) -> anyhow::Result<serde_json::Value> {
    let mut value = json!({
        "name": normalize_name(&category.name),
        "rows": category.row_count,
    });
    if with_columns {
        let rows = category.row_count as usize;
        value["columns"] = category
            .columns
            .iter()
            .map(|c| {
                Ok(json!({
                    "name": c.name,
                    "type": c.value_kind()?.to_string(),
                    "missing": missing_count(c.decode_mask(rows)?),
                    "encoding": encoding_chain(&c.data.encoding),
                }))
            })
            .collect::<anyhow::Result<Vec<_>>>()?
            .into();
    } else {
        value["columns"] = category.column_names().collect::<Vec<_>>().into();
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(category: Option<&str>, as_json: bool) -> String {
        let mut out = Vec::new();
        inspect("tests/data/1crn.bcif", category, as_json, &mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn overview_lists_categories() {
        let text = run(None, false);
        assert!(text.contains("Block 1CRN (53 categories)"));
        assert!(text
            .lines()
            .any(|l| l.split_whitespace().collect::<Vec<_>>() == ["atom_site", "327", "21"]));
    }

    #[test]
    fn category_lists_columns_with_types_and_missing_values() {
        let text = run(Some("_atom_site"), false);
        let row = |name: &str| {
            text.lines()
                .find(|l| l.split_whitespace().next() == Some(name))
                .unwrap()
                .split_whitespace()
                .take(3)
                .collect::<Vec<_>>()
        };
        assert_eq!(row("Cartn_x"), ["Cartn_x", "float", "0"]);
        assert_eq!(row("id"), ["id", "int", "0"]);
        assert_eq!(
            row("pdbx_PDB_ins_code"),
            ["pdbx_PDB_ins_code", "str", "327"]
        );
    }

    #[test]
    fn json_output_parses() {
        let value: serde_json::Value = serde_json::from_str(&run(None, true)).unwrap();
        assert_eq!(value["blocks"][0]["header"], "1CRN");
        let detail: serde_json::Value =
            serde_json::from_str(&run(Some("atom_site"), true)).unwrap();
        assert_eq!(detail[0]["category"]["rows"], 327);
        assert_eq!(detail[0]["category"]["columns"][0]["name"], "group_PDB");
    }

    #[test]
    fn unknown_category_is_an_error() {
        let mut out = Vec::new();
        assert!(inspect("tests/data/1crn.bcif", Some("nope"), false, &mut out).is_err());
    }
}
