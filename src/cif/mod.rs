//! Converting text mmCIF to BinaryCIF.
//!
//! ```no_run
//! fn main() -> anyhow::Result<()> {
//!     use open_bcif::document::ReadOptions;
//!     // Plain or gzip-compressed. Options can keep only some categories.
//!     let file = open_bcif::cif::read_path("1crn.cif.gz", &ReadOptions::default())?;
//!     file.write_path("1crn.bcif")?;
//!     Ok(())
//! }
//! ```
//!
//! Text CIF doesn't say which values are numbers, so columns are typed by the
//! PDBx/mmCIF dictionary (see [`item_kind`]), as RCSB's python-mmcif does. If a
//! value in a numeric column isn't a number (or is an integer too large for
//! BinaryCIF), the whole column is stored as strings instead, so no value is lost.
//! An unquoted `.` or `?` becomes a missing value with that mask; a quoted `'.'` is
//! the literal string.
//!
//! Each loop's columns are built as it is read, so memory use is about the size of
//! the input text plus the decoded values of one category.

mod lexer;
mod types;

pub use types::DICTIONARY_VERSION;

use crate::document::{
    normalize_name, over_byte_limit, Input, ReadOptions, ValueKind, MASK_PRESENT,
};
use crate::encoding::encoders;
use crate::streaming::{Category, Column, DataBlock, File};
use anyhow::Context;
use lexer::{Lexer, Token};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

/// The type the PDBx/mmCIF dictionary gives `_category.item`, as BinaryCIF stores
/// it: `int` and `positive_int` items are integers, `float` items floats, and
/// everything else (including items not in the dictionary) strings. A few items
/// that Mol* reads as integers, such as `atom_site.id`, are integers too, as in
/// RCSB's files. Names are case-insensitive and the leading underscore is optional.
pub fn item_kind(category: &str, item: &str) -> ValueKind {
    let key = format!("{}.{}", normalize_name(category), item).to_ascii_lowercase();
    let contains = |table: &[&str]| table.binary_search(&key.as_str()).is_ok();
    if contains(types::INT_ITEMS) {
        ValueKind::Int
    } else if contains(types::FLOAT_ITEMS) {
        ValueKind::Float
    } else {
        ValueKind::Str
    }
}

/// Read a text mmCIF file (plain or gzip-compressed) and encode it as BinaryCIF.
///
/// With a category filter in `options`, other categories are skipped: read, but not
/// typed or encoded.
pub fn read_path(path: impl AsRef<Path>, options: &ReadOptions) -> anyhow::Result<File> {
    let path = path.as_ref();
    let file =
        std::fs::File::open(path).with_context(|| format!("Failed to read {}", path.display()))?;
    read_from(file, options).with_context(|| format!("Failed to convert {}", path.display()))
}

/// Encode text mmCIF (plain or gzip-compressed) from any reader as BinaryCIF. See
/// [`read_path`].
pub fn read_from<R: Read>(reader: R, options: &ReadOptions) -> anyhow::Result<File> {
    let mut data = Vec::new();
    Input::decompress(reader, options.byte_limit())?.read_to_end(&mut data)?;
    parse_bytes(&data, options)
}

/// Encode text mmCIF (plain or gzip-compressed bytes) as BinaryCIF. See [`read_path`].
pub fn read_bytes(data: &[u8], options: &ReadOptions) -> anyhow::Result<File> {
    if data.starts_with(&[0x1f, 0x8b]) {
        return read_from(data, options);
    }
    if let Some(limit) = options.byte_limit().filter(|&n| data.len() as u64 > n) {
        return Err(over_byte_limit(limit).into());
    }
    parse_bytes(data, options)
}

fn parse_bytes(data: &[u8], options: &ReadOptions) -> anyhow::Result<File> {
    let text = std::str::from_utf8(data).map_err(|e| {
        let line = data[..e.valid_up_to()]
            .iter()
            .filter(|&&b| b == b'\n')
            .count()
            + 1;
        anyhow::anyhow!("Input is not valid UTF-8 text (line {line})")
    })?;
    parse(text, options)
}

/// Encode text mmCIF as BinaryCIF. See [`read_path`].
pub fn parse(text: &str, options: &ReadOptions) -> anyhow::Result<File> {
    // CIF treats CR, LF, and CRLF alike as line breaks. Normalize them so values in
    // text fields don't depend on how the file was saved.
    let normalized;
    let text = if text.contains('\r') {
        normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        normalized.as_str()
    } else {
        text
    };
    let mut lexer = Lexer::new(text);
    let mut blocks = Vec::new();
    let mut block: Option<BlockBuilder> = None;
    let mut pending: Option<Token> = None;
    loop {
        let token = match pending.take() {
            Some(token) => token,
            None => match lexer.next_token()? {
                Some(token) => token,
                None => break,
            },
        };
        let line = lexer.line();
        match token {
            Token::Data(header) => {
                if let Some(done) = block.take() {
                    blocks.push(done.finish()?);
                }
                block = Some(BlockBuilder::new(header));
            }
            Token::Loop => {
                let current = block
                    .as_mut()
                    .with_context(|| format!("line {line}: loop_ before any data_ block"))?;
                let (category, next) = read_loop(&mut lexer, options)?;
                if let Some(category) = category {
                    current.add_loop(category)?;
                }
                pending = next;
            }
            Token::Tag(tag) => {
                let current = block
                    .as_mut()
                    .with_context(|| format!("line {line}: {tag} before any data_ block"))?;
                let value = match lexer.next_token()? {
                    Some(value @ (Token::Value(_) | Token::Missing(_))) => value,
                    _ => anyhow::bail!("line {line}: {tag} has no value"),
                };
                let (name, _) = split_tag(tag).with_context(|| format!("line {line}"))?;
                if options.keeps(name) {
                    current.add_pair(tag, value)?;
                }
            }
            Token::Value(_) | Token::Missing(_) => {
                anyhow::bail!("line {line}: value without a tag")
            }
            Token::Unsupported(word) => anyhow::bail!(
                "line {line}: {word} is not supported (only mmCIF data files can be converted)"
            ),
        }
    }
    if let Some(done) = block {
        blocks.push(done.finish()?);
    }
    anyhow::ensure!(!blocks.is_empty(), "Input has no data_ block");
    Ok(File::new(blocks))
}

/// Split `_category.item` into its parts.
fn split_tag(tag: &str) -> anyhow::Result<(&str, &str)> {
    tag[1..]
        .split_once('.')
        .filter(|(category, item)| !category.is_empty() && !item.is_empty())
        .with_context(|| format!("{tag} is not an mmCIF tag (expected _category.item)"))
}

/// Read a loop after its `loop_`. Returns the encoded category (`None` if `options`
/// skips it) and the token that ended the loop, if any.
#[allow(clippy::manual_is_multiple_of)] // Keep compatibility with Rust versions before is_multiple_of stabilized.
fn read_loop<'a>(
    lexer: &mut Lexer<'a>,
    options: &ReadOptions,
) -> anyhow::Result<(Option<Category>, Option<Token<'a>>)> {
    let line = lexer.line();
    let mut category = None;
    let mut columns: Vec<ColumnBuilder> = Vec::new();
    // Position before the token after the last tag: the first value, if any.
    let mut values_start = lexer.clone();
    let mut next = lexer.next_token()?;
    while let Some(Token::Tag(tag)) = next {
        let (name, item) = split_tag(tag).with_context(|| format!("line {}", lexer.line()))?;
        match category {
            None => category = Some(name),
            Some(first) => anyhow::ensure!(
                first.eq_ignore_ascii_case(name),
                "line {}: loop mixes categories {first} and {name}",
                lexer.line()
            ),
        }
        columns.push(ColumnBuilder::new(item, item_kind(name, item)));
        values_start = lexer.clone();
        next = lexer.next_token()?;
    }
    let Some(category) = category else {
        anyhow::bail!("line {line}: loop_ has no tags");
    };

    let keep = options.keeps(category);
    let width = columns.len();
    let mut count = 0usize;
    while let Some(value @ (Token::Value(_) | Token::Missing(_))) = next {
        if keep {
            columns[count % width].push(value);
        }
        count += 1;
        next = lexer.next_token()?;
    }
    anyhow::ensure!(
        count % width == 0,
        "line {line}: loop of {category} has {count} values, not a multiple of its {width} columns"
    );
    if !keep {
        return Ok((None, next));
    }
    options.check_rows(category, count / width)?;

    // Columns with a value their type can't hold become strings: read their values
    // again from the start of the loop.
    let failed: Vec<usize> = (0..columns.len())
        .filter(|&i| columns[i].failed())
        .collect();
    if !failed.is_empty() {
        for &i in &failed {
            columns[i] = ColumnBuilder::new(columns[i].name, ValueKind::Str);
        }
        let mut again = values_start;
        for n in 0..count {
            let value = again.next_token()?.expect("loop values were read before");
            if failed.contains(&(n % width)) {
                columns[n % width].push(value);
            }
        }
    }
    Ok((Some(encode_category(category, columns)?), next))
}

fn encode_category(name: &str, columns: Vec<ColumnBuilder>) -> anyhow::Result<Category> {
    let rows = columns.first().map_or(0, |c| c.mask.len());
    for (i, column) in columns.iter().enumerate() {
        anyhow::ensure!(
            !columns[..i]
                .iter()
                .any(|c| c.name.eq_ignore_ascii_case(column.name)),
            "Category {name} has two columns named {}",
            column.name
        );
    }
    Ok(Category {
        name: format!("_{name}"),
        row_count: u32::try_from(rows).with_context(|| format!("Category {name} is too large"))?,
        columns: columns
            .into_iter()
            .map(ColumnBuilder::encode)
            .collect::<anyhow::Result<_>>()
            .with_context(|| format!("Category {name}"))?,
    })
}

/// A column's values as they are read, in the type the dictionary gives it.
struct ColumnBuilder<'a> {
    name: &'a str,
    values: Values<'a>,
    mask: Vec<u8>,
}

enum Values<'a> {
    Int(Vec<i64>),
    Float(Vec<f64>),
    Str {
        index_of: HashMap<&'a str, u32>,
        strings: Vec<&'a str>,
        indices: Vec<u32>,
    },
    /// A value didn't fit the column's numeric type.
    Failed,
}

impl<'a> ColumnBuilder<'a> {
    fn new(name: &'a str, kind: ValueKind) -> Self {
        let values = match kind {
            ValueKind::Int => Values::Int(Vec::new()),
            ValueKind::Float => Values::Float(Vec::new()),
            ValueKind::Str => Values::Str {
                index_of: HashMap::new(),
                strings: Vec::new(),
                indices: Vec::new(),
            },
        };
        ColumnBuilder {
            name,
            values,
            mask: Vec::new(),
        }
    }

    fn failed(&self) -> bool {
        match &self.values {
            Values::Failed => true,
            // BinaryCIF stores int32 or uint32, not both.
            Values::Int(v) => v.iter().any(|&x| x < 0) && v.iter().any(|&x| x > i32::MAX as i64),
            _ => false,
        }
    }

    fn push(&mut self, token: Token<'a>) {
        let (text, mask) = match token {
            Token::Value(text) => (text, MASK_PRESENT),
            Token::Missing(mask) => ("", mask),
            _ => unreachable!("only values are pushed"),
        };
        self.mask.push(mask);
        let present = mask == MASK_PRESENT;
        match &mut self.values {
            Values::Int(v) => match text.parse::<i64>() {
                Ok(x) if (i32::MIN as i64..=u32::MAX as i64).contains(&x) => v.push(x),
                _ if !present => v.push(0),
                _ => self.values = Values::Failed,
            },
            Values::Float(v) => match text.parse::<f64>() {
                Ok(x) => v.push(x),
                _ if !present => v.push(0.0),
                _ => self.values = Values::Failed,
            },
            Values::Str {
                index_of,
                strings,
                indices,
            } => {
                let index = *index_of.entry(text).or_insert_with(|| {
                    strings.push(text);
                    (strings.len() - 1) as u32
                });
                indices.push(index);
            }
            Values::Failed => {}
        }
    }

    fn encode(self) -> anyhow::Result<Column> {
        let data = match self.values {
            Values::Int(v) => encoders::encode_int(&v)?,
            Values::Float(v) => encoders::encode_float(&v),
            Values::Str {
                strings, indices, ..
            } => encoders::encode_string_table(&strings, &indices)?,
            Values::Failed => unreachable!("failed columns are read again as strings"),
        };
        Ok(Column {
            name: self.name.to_string(),
            data,
            mask: encoders::encode_mask(&self.mask)?,
        })
    }
}

/// A data block as it is read. Categories given as `_category.item value` pairs
/// rather than loops are collected until the end of the block.
struct BlockBuilder<'a> {
    header: &'a str,
    /// Categories in order of first appearance.
    entries: Vec<Entry<'a>>,
    /// Lowercase category name -> index in `entries`.
    index: HashMap<String, usize>,
}

enum Entry<'a> {
    Loop(Category),
    Pairs {
        name: &'a str,
        items: Vec<(&'a str, Token<'a>)>,
    },
}

impl<'a> BlockBuilder<'a> {
    fn new(header: &'a str) -> Self {
        BlockBuilder {
            header,
            entries: Vec::new(),
            index: HashMap::new(),
        }
    }

    fn add_loop(&mut self, category: Category) -> anyhow::Result<()> {
        let name = normalize_name(&category.name).to_ascii_lowercase();
        anyhow::ensure!(
            !self.index.contains_key(&name),
            "Category {} appears twice in block {}",
            normalize_name(&category.name),
            self.header
        );
        self.index.insert(name, self.entries.len());
        self.entries.push(Entry::Loop(category));
        Ok(())
    }

    fn add_pair(&mut self, tag: &'a str, value: Token<'a>) -> anyhow::Result<()> {
        let (name, item) = split_tag(tag)?;
        let key = name.to_ascii_lowercase();
        let index = match self.index.get(&key) {
            Some(&index) => index,
            None => {
                self.index.insert(key, self.entries.len());
                self.entries.push(Entry::Pairs {
                    name,
                    items: Vec::new(),
                });
                self.entries.len() - 1
            }
        };
        match &mut self.entries[index] {
            Entry::Pairs { items, .. } => items.push((item, value)),
            Entry::Loop(_) => anyhow::bail!(
                "{tag}: category {name} appears twice in block {}",
                self.header
            ),
        }
        Ok(())
    }

    fn finish(self) -> anyhow::Result<DataBlock> {
        let categories = self
            .entries
            .into_iter()
            .map(|entry| match entry {
                Entry::Loop(category) => Ok(category),
                Entry::Pairs { name, items } => {
                    let columns = items
                        .into_iter()
                        .map(|(item, value)| {
                            let mut column = ColumnBuilder::new(item, item_kind(name, item));
                            column.push(value);
                            if column.failed() {
                                column = ColumnBuilder::new(item, ValueKind::Str);
                                column.push(value);
                            }
                            column
                        })
                        .collect();
                    encode_category(name, columns)
                }
            })
            .collect::<anyhow::Result<_>>()
            .with_context(|| format!("Block {}", self.header))?;
        Ok(DataBlock {
            header: self.header.to_string(),
            categories,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{ColumnValues, MASK_NOT_APPLICABLE, MASK_UNKNOWN};

    fn decode(file: &File, category: &str, column: &str) -> crate::document::DecodedColumn {
        file.data_blocks[0]
            .category(category)
            .unwrap()
            .decode_column(column)
            .unwrap()
            .unwrap()
    }

    #[test]
    fn types_follow_the_dictionary() {
        assert_eq!(item_kind("atom_site", "Cartn_x"), ValueKind::Float);
        assert_eq!(item_kind("_ATOM_SITE", "cartn_x"), ValueKind::Float);
        assert_eq!(item_kind("atom_site", "label_seq_id"), ValueKind::Int);
        assert_eq!(item_kind("atom_site", "id"), ValueKind::Int); // Mol* override
        assert_eq!(item_kind("atom_site", "label_entity_id"), ValueKind::Str);
        assert_eq!(item_kind("not_a_category", "x"), ValueKind::Str);
        for table in [types::INT_ITEMS, types::FLOAT_ITEMS] {
            assert!(
                table.windows(2).all(|w| w[0] < w[1]),
                "tables must be sorted"
            );
        }
    }

    #[test]
    fn converts_loops_and_pairs() {
        let text = "data_TEST\n_cell.length_a 10.5\n_cell.entry_id TEST\nloop_\n_atom_site.id\n_atom_site.Cartn_x\n_atom_site.label_atom_id\n_atom_site.label_seq_id\n1 1.5 N 1\n2 . CA ?\n3 -2.25 '.' 2\n";
        let file = parse(text, &ReadOptions::default()).unwrap();
        assert_eq!(file.data_blocks[0].header, "TEST");
        let names: Vec<_> = file.data_blocks[0]
            .categories
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(names, ["_cell", "_atom_site"]);
        assert_eq!(
            decode(&file, "cell", "length_a").values,
            ColumnValues::Float(vec![10.5])
        );
        let x = decode(&file, "atom_site", "Cartn_x");
        assert_eq!(x.values, ColumnValues::Float(vec![1.5, 0.0, -2.25]));
        assert_eq!(x.mask, Some(vec![0, MASK_NOT_APPLICABLE, 0]));
        let names = decode(&file, "atom_site", "label_atom_id");
        assert_eq!(
            names.values,
            ColumnValues::Str(vec!["N".into(), "CA".into(), ".".into()])
        );
        assert_eq!(names.mask, None); // the quoted '.' is a value
        let seq = decode(&file, "atom_site", "label_seq_id");
        assert_eq!(seq.values, ColumnValues::Int(vec![1, 0, 2]));
        assert_eq!(seq.mask, Some(vec![0, MASK_UNKNOWN, 0]));
    }

    #[test]
    fn non_numeric_values_keep_the_column_as_text() {
        let text = "data_T\nloop_\n_cell.length_a\n_cell.length_b\n1.5 7\n'2.0(3)' 8\n_refine.ls_R_factor_obs 0.2(1)\n";
        let file = parse(text, &ReadOptions::default()).unwrap();
        assert_eq!(
            decode(&file, "cell", "length_a").values,
            ColumnValues::Str(vec!["1.5".into(), "2.0(3)".into()])
        );
        assert_eq!(
            decode(&file, "cell", "length_b").values,
            ColumnValues::Float(vec![7.0, 8.0])
        );
        assert_eq!(
            decode(&file, "refine", "ls_R_factor_obs").values,
            ColumnValues::Str(vec!["0.2(1)".into()])
        );
    }

    #[test]
    fn integers_outside_bcif_range_become_text() {
        let text = "data_T\nloop_\n_atom_site.id\n-1\n3000000000\n";
        let file = parse(text, &ReadOptions::default()).unwrap();
        assert_eq!(
            decode(&file, "atom_site", "id").values,
            ColumnValues::Str(vec!["-1".into(), "3000000000".into()])
        );
    }

    #[test]
    fn category_filter_skips_other_categories() {
        let text = "data_T\n_cell.length_a 1\n_entry.id T\nloop_\n_atom_site.id\n1\n2\nloop_\n_atom_type.symbol\nC\n";
        let options = ReadOptions::default().categories(["atom_site", "_entry"]);
        let file = parse(text, &options).unwrap();
        let names: Vec<_> = file.data_blocks[0]
            .categories
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(names, ["_entry", "_atom_site"]);
        // Skipped loops are still checked for well-formed values.
        let bad = "data_T\nloop_\n_x.a\n_x.b\n1 2 3\n";
        assert!(parse(bad, &ReadOptions::default().categories(["y"])).is_err());
    }

    #[test]
    fn multiple_blocks() {
        let file = parse("data_A\n_x.y 1\ndata_B\n_x.y 2\n", &ReadOptions::default()).unwrap();
        let headers: Vec<_> = file.data_blocks.iter().map(|b| b.header.as_str()).collect();
        assert_eq!(headers, ["A", "B"]);
    }

    #[test]
    fn rejects_malformed_input() {
        for (text, message) in [
            ("_x.y 1\n", "before any data_"),
            ("data_A\nloop_\n_x.a\n_x.b\n1 2 3\n", "not a multiple"),
            ("data_A\nloop_\n_x.a\n_y.b\n1 2\n", "mixes categories"),
            ("data_A\n_cell_length_a 1\n", "not an mmCIF tag"),
            ("data_A\n_x.a 1\nloop_\n_x.b\n2\n", "appears twice"),
            ("data_A\nsave_frame\n", "not supported"),
            ("data_A\n1\n", "without a tag"),
            ("data_A\n_x.a\n", "has no value"),
            ("data_A\nloop_\n_x.a\n_x.a\n1 2\n", "two columns"),
            ("", "no data_ block"),
        ] {
            let error = format!("{:#}", parse(text, &ReadOptions::default()).unwrap_err());
            assert!(error.contains(message), "{text:?}: {error}");
        }
    }

    #[test]
    fn reads_gzip() {
        use flate2::{write::GzEncoder, Compression};
        use std::io::Write;
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(b"data_GZ\n_x.y 1\n").unwrap();
        let file = read_bytes(&encoder.finish().unwrap(), &ReadOptions::default()).unwrap();
        assert_eq!(file.data_blocks[0].header, "GZ");
    }
    #[test]
    fn max_bytes_limits_text_input() {
        use flate2::{write::GzEncoder, Compression};
        use std::io::Write;
        let text = b"data_A\n_x.y 1\n";
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        // Comments compress well, so the .gz is far smaller than the text.
        let long = [&text[..], &b"#".repeat(100_000), b"\n"].concat();
        encoder.write_all(&long).unwrap();
        let gz = encoder.finish().unwrap();
        let limit = |n: usize| ReadOptions::default().max_bytes(n as u64);
        for (data, size) in [(&text[..], text.len()), (&gz, long.len())] {
            assert!(read_bytes(data, &limit(size)).is_ok());
            assert!(read_from(data, &limit(size)).is_ok());
            for err in [
                read_bytes(data, &limit(size - 1)).unwrap_err(),
                read_from(data, &limit(size - 1)).unwrap_err(),
            ] {
                assert!(format!("{err:#}").contains("(max_bytes)"), "{err:#}");
            }
        }
    }
}
