//! `open-bcif get`: export one category as CSV, TSV, JSON, or JSON Lines.

use crate::document::{read_path, ColumnValues, ReadOptions, StringTable, MASK_PRESENT};
use crate::streaming::{Category, Column};
use std::fmt::Write as _;
use std::io::Write;

/// Output formats for [`get`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Format {
    Csv,
    Tsv,
    /// A JSON array with one object per row.
    Json,
    /// One JSON object per line.
    Jsonl,
}

/// Write `category` from `input` to `out`. Missing values (`.` and `?` in CIF) are
/// empty cells in CSV/TSV and `null` in JSON.
pub fn get<W: Write>(
    input: &str,
    category: &str,
    block: Option<&str>,
    columns: Option<&[String]>,
    format: Format,
    out: W,
) -> anyhow::Result<()> {
    let file = read_path(input, &ReadOptions::default().categories([category]))?;
    let data_block = match block {
        Some(header) => file
            .block(header)
            .ok_or_else(|| anyhow::anyhow!("No data block '{}' in {}", header, input))?,
        None => file
            .data_blocks
            .iter()
            .find(|b| b.category(category).is_some())
            .ok_or_else(|| anyhow::anyhow!("No category '{}' in {}", category, input))?,
    };
    let cat = data_block.category(category).ok_or_else(|| {
        anyhow::anyhow!(
            "No category '{}' in block '{}'",
            category,
            data_block.header
        )
    })?;
    let names: Vec<&str> = match columns {
        Some(names) => names.iter().map(String::as_str).collect(),
        None => cat.column_names().collect(),
    };
    let decoded = names
        .iter()
        .map(|name| {
            let column = cat.column(name).ok_or_else(|| {
                anyhow::anyhow!("No column '{}' in category '{}'", name, category)
            })?;
            ExportColumn::decode(cat, column)
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let rows = cat.row_count as usize;
    match format {
        Format::Csv => write_delimited(out, &decoded, rows, b','),
        Format::Tsv => write_delimited(out, &decoded, rows, b'\t'),
        Format::Json => write_json(out, &decoded, rows, false),
        Format::Jsonl => write_json(out, &decoded, rows, true),
    }
}

/// A decoded column ready for export. String columns stay as BinaryCIF's table of
/// distinct strings, so a large category is not expanded into one `String` per row.
struct ExportColumn {
    name: String,
    values: Values,
    mask: Option<Vec<u8>>,
}

enum Values {
    Int(Vec<i64>),
    Float(Vec<f64>),
    Str(StringTable),
}

impl ExportColumn {
    fn decode(category: &Category, column: &Column) -> anyhow::Result<Self> {
        let rows = category.row_count as usize;
        let context = || format!("Category '{}' column '{}'", category.name, column.name);
        let (values, mask) = match column
            .decode_string_table(rows)
            .map_err(|e| e.context(context()))?
        {
            Some(table) => (Values::Str(table), column.decode_mask(rows)?),
            None => {
                let decoded = column.decode(rows).map_err(|e| e.context(context()))?;
                let values = match decoded.values {
                    ColumnValues::Int(v) => Values::Int(v),
                    ColumnValues::Float(v) => Values::Float(v),
                    ColumnValues::Str(_) => unreachable!("string columns are decoded as tables"),
                };
                (values, decoded.mask)
            }
        };
        Ok(Self {
            name: column.name.clone(),
            values,
            mask,
        })
    }

    fn is_present(&self, row: usize) -> bool {
        self.mask.as_ref().is_none_or(|m| m[row] == MASK_PRESENT)
    }
}

fn write_delimited<W: Write>(
    out: W,
    columns: &[ExportColumn],
    rows: usize,
    delimiter: u8,
) -> anyhow::Result<()> {
    let mut writer = csv::WriterBuilder::new()
        .delimiter(delimiter)
        .from_writer(out);
    writer.write_record(columns.iter().map(|c| c.name.as_str()))?;
    let mut number = String::new();
    for row in 0..rows {
        for column in columns {
            if !column.is_present(row) {
                writer.write_field("")?;
                continue;
            }
            match &column.values {
                Values::Str(table) => {
                    writer.write_field(&table.strings[table.indices[row] as usize])?
                }
                Values::Int(v) => {
                    number.clear();
                    write!(number, "{}", v[row])?;
                    writer.write_field(&number)?;
                }
                Values::Float(v) => {
                    number.clear();
                    write!(number, "{}", v[row])?;
                    writer.write_field(&number)?;
                }
            }
        }
        writer.write_record(None::<&[u8]>)?;
    }
    writer.flush()?;
    Ok(())
}

fn write_json<W: Write>(
    mut out: W,
    columns: &[ExportColumn],
    rows: usize,
    lines: bool,
) -> anyhow::Result<()> {
    // Keys are escaped once, as `"name":`.
    let keys = columns
        .iter()
        .map(|c| Ok(format!("{}:", serde_json::to_string(&c.name)?)))
        .collect::<anyhow::Result<Vec<_>>>()?;
    if !lines {
        out.write_all(b"[")?;
    }
    for row in 0..rows {
        if !lines {
            out.write_all(if row == 0 { b"\n  " } else { b",\n  " })?;
        }
        out.write_all(b"{")?;
        for (i, (column, key)) in columns.iter().zip(&keys).enumerate() {
            if i > 0 {
                out.write_all(b",")?;
            }
            out.write_all(key.as_bytes())?;
            if !column.is_present(row) {
                out.write_all(b"null")?;
                continue;
            }
            match &column.values {
                Values::Int(v) => write!(out, "{}", v[row])?,
                // serde_json writes non-finite floats as null.
                Values::Float(v) => serde_json::to_writer(&mut out, &v[row])?,
                Values::Str(table) => {
                    serde_json::to_writer(&mut out, &table.strings[table.indices[row] as usize])?
                }
            }
        }
        out.write_all(if lines { b"}\n" } else { b"}" })?;
    }
    if !lines {
        out.write_all(if rows == 0 { b"]\n" } else { b"\n]\n" })?;
    }
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(columns: Option<&[String]>, format: Format) -> String {
        let mut out = Vec::new();
        get(
            "tests/data/1crn.bcif",
            "atom_site",
            None,
            columns,
            format,
            &mut out,
        )
        .unwrap();
        String::from_utf8(out).unwrap()
    }

    fn cols(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn csv_has_header_and_one_line_per_row() {
        let text = run(
            Some(&cols(&[
                "id",
                "label_atom_id",
                "Cartn_x",
                "pdbx_PDB_ins_code",
            ])),
            Format::Csv,
        );
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 328);
        assert_eq!(lines[0], "id,label_atom_id,Cartn_x,pdbx_PDB_ins_code");
        // pdbx_PDB_ins_code is "?" for every atom: an empty cell.
        assert_eq!(lines[1], "1,N,17.047,");
    }

    #[test]
    fn tsv_uses_tabs() {
        let text = run(Some(&cols(&["id", "label_atom_id"])), Format::Tsv);
        assert_eq!(text.lines().nth(2), Some("2\tCA"));
    }

    #[test]
    fn json_formats_use_typed_values_and_null() {
        let columns = cols(&["id", "Cartn_x", "label_atom_id", "pdbx_PDB_ins_code"]);
        let array: serde_json::Value =
            serde_json::from_str(&run(Some(&columns), Format::Json)).unwrap();
        assert_eq!(array.as_array().unwrap().len(), 327);
        assert_eq!(
            array[0],
            serde_json::json!({"id": 1, "Cartn_x": 17.047, "label_atom_id": "N", "pdbx_PDB_ins_code": null})
        );
        let lines = run(Some(&columns), Format::Jsonl);
        let first: serde_json::Value = serde_json::from_str(lines.lines().next().unwrap()).unwrap();
        assert_eq!(first, array[0]);
        assert_eq!(lines.lines().count(), 327);
    }

    #[test]
    fn values_with_commas_and_quotes_are_quoted() {
        // pdbx_description-like text in another category contains commas/spaces.
        let mut out = Vec::new();
        get(
            "tests/data/1crn.bcif",
            "citation",
            None,
            Some(&cols(&["title"])),
            Format::Csv,
            &mut out,
        )
        .unwrap();
        let mut reader = csv::Reader::from_reader(out.as_slice());
        let records: Vec<_> = reader.records().collect::<Result<_, _>>().unwrap();
        assert!(!records.is_empty());
    }

    #[test]
    fn unknown_names_are_errors() {
        let mut out = Vec::new();
        assert!(get(
            "tests/data/1crn.bcif",
            "nope",
            None,
            None,
            Format::Csv,
            &mut out
        )
        .is_err());
        assert!(get(
            "tests/data/1crn.bcif",
            "atom_site",
            None,
            Some(&cols(&["nope"])),
            Format::Csv,
            &mut out
        )
        .is_err());
        assert!(get(
            "tests/data/1crn.bcif",
            "atom_site",
            Some("NOPE"),
            None,
            Format::Csv,
            &mut out
        )
        .is_err());
    }
}
