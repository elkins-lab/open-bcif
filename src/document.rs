//! Typed, in-memory access to BinaryCIF files.
//!
//! The [`streaming`](crate::streaming) module walks a file one category at a time and
//! hands back still-encoded columns. This module builds on it to load a whole file (or
//! only the categories you ask for) and decode columns into typed values:
//!
//! ```no_run
//! use open_bcif::document::{read_path, ColumnValues, ReadOptions};
//!
//! fn main() -> anyhow::Result<()> {
//!     // Keep only `atom_site`; every other category is skipped while streaming.
//!     let options = ReadOptions::default().categories(["atom_site"]);
//!     let file = read_path("1crn.bcif", &options)?;
//!
//!     let atom_site = file.data_blocks[0].category("atom_site").unwrap();
//!     let x = atom_site.decode_column("Cartn_x")?.unwrap();
//!     if let ColumnValues::Float(coords) = &x.values {
//!         println!("first x coordinate: {}", coords[0]);
//!     }
//!     Ok(())
//! }
//! ```
//!
//! Category names can be given with or without the leading underscore used in the file
//! (`atom_site` and `_atom_site` are equivalent). Gzip-compressed input is detected
//! automatically.
//!
//! To write BinaryCIF, encode columns with [`Category::encode`], which picks a compact,
//! lossless encoding for each one, and write the [`File`]:
//!
//! ```no_run
//! use open_bcif::document::{ColumnValues, DecodedColumn, MASK_PRESENT, MASK_UNKNOWN};
//! use open_bcif::streaming::{Category, DataBlock, File};
//!
//! fn main() -> anyhow::Result<()> {
//!     let columns = [
//!         DecodedColumn {
//!             name: "id".into(),
//!             values: ColumnValues::Int(vec![1, 2, 3]),
//!             mask: None,
//!         },
//!         DecodedColumn {
//!             name: "B_iso_or_equiv".into(),
//!             values: ColumnValues::Float(vec![13.79, 10.8, 0.0]),
//!             mask: Some(vec![MASK_PRESENT, MASK_PRESENT, MASK_UNKNOWN]), // "?" in row 3
//!         },
//!     ];
//!     let block = DataBlock {
//!         header: "EXAMPLE".into(),
//!         categories: vec![Category::encode("atom_site", &columns)?],
//!     };
//!     File::new(vec![block]).write_path("example.bcif")?;
//!     Ok(())
//! }
//! ```
//!
//! The whole encoded file is held in memory until it is written. Encoded data is
//! usually several times smaller than the decoded values.

use crate::encoding::decoders::decode_encoded;
use crate::encoding::encoders;
use crate::encoding::typed::decode_typed;
use crate::encoding::{EncodedData, Encoding};
use crate::streaming::parser::StreamingParser;
use crate::streaming::{Category, Column, DataBlock, File};
use anyhow::Context;
use flate2::bufread::MultiGzDecoder;
use std::borrow::Cow;
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::path::Path;

/// Mask value for a present value.
pub const MASK_PRESENT: u8 = 0;
/// Mask value for a value that is not applicable (`.` in text CIF).
pub const MASK_NOT_APPLICABLE: u8 = 1;
/// Mask value for a value that is unknown (`?` in text CIF).
pub const MASK_UNKNOWN: u8 = 2;

/// The decoded values of one column, in the type its encoding declares.
#[derive(Debug, Clone, PartialEq)]
pub enum ColumnValues {
    /// Integer columns (any of the BinaryCIF integer types).
    Int(Vec<i64>),
    /// Floating-point columns (`Float32` values are widened to `f64`).
    Float(Vec<f64>),
    /// String columns (`StringArray` encoding).
    Str(Vec<String>),
}

impl ColumnValues {
    /// Number of values in the column.
    pub fn len(&self) -> usize {
        match self {
            ColumnValues::Int(v) => v.len(),
            ColumnValues::Float(v) => v.len(),
            ColumnValues::Str(v) => v.len(),
        }
    }

    /// True if the column has no values.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The type of a column's values, matching the [`ColumnValues`] variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    Int,
    Float,
    Str,
}

impl std::fmt::Display for ValueKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ValueKind::Int => "int",
            ValueKind::Float => "float",
            ValueKind::Str => "str",
        })
    }
}

/// A fully decoded column.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedColumn {
    pub name: String,
    pub values: ColumnValues,
    /// One entry per row: [`MASK_PRESENT`], [`MASK_NOT_APPLICABLE`], or [`MASK_UNKNOWN`].
    /// `None` means every value is present.
    pub mask: Option<Vec<u8>>,
}

impl DecodedColumn {
    /// True if the value in `row` is present (not `.` or `?`).
    pub fn is_present(&self, row: usize) -> bool {
        self.mask
            .as_ref()
            .is_none_or(|mask| mask.get(row) == Some(&MASK_PRESENT))
    }
}

/// Options for [`read_path`], [`read_bytes`], and [`read_from`].
#[derive(Debug, Clone, Default)]
pub struct ReadOptions {
    categories: Option<Vec<String>>,
    max_rows: Option<u32>,
    max_bytes: Option<u64>,
}

impl ReadOptions {
    /// Keep only these categories. Names may include or omit the leading underscore.
    pub fn categories<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.categories = Some(
            names
                .into_iter()
                .map(|n| normalize_name(n.as_ref()).to_string())
                .collect(),
        );
        self
    }

    /// Refuse files with a category of more than `max_rows` rows.
    ///
    /// BinaryCIF's run-length encoding can describe billions of rows in a few bytes,
    /// so a small file can decode to far more memory than it occupies. Set a limit
    /// when reading files you did not make, such as uploads. For BinaryCIF, each
    /// column's declared `RunLength` sizes are also checked against the limit, so an
    /// over-limit file fails while reading, before anything is decoded. Only the
    /// categories kept by [`ReadOptions::categories`] are checked.
    ///
    /// This does not limit how far gzip-compressed input expands: use
    /// [`ReadOptions::max_bytes`] for that, and both for untrusted files.
    pub fn max_rows(mut self, limit: u32) -> Self {
        self.max_rows = Some(limit);
        self
    }

    /// Refuse input of more than `max_bytes` bytes, before or after decompression.
    ///
    /// A small gzip file can expand a thousandfold. Reading stops as soon as the limit
    /// is passed, so such a file is never expanded in full. The whole file counts,
    /// including categories that [`ReadOptions::categories`] skips. Decoding columns
    /// can take more memory than this: limit that with [`ReadOptions::max_rows`].
    pub fn max_bytes(mut self, limit: u64) -> Self {
        self.max_bytes = Some(limit);
        self
    }

    pub(crate) fn byte_limit(&self) -> Option<u64> {
        self.max_bytes
    }

    /// Fail if `rows` is over the [`ReadOptions::max_rows`] limit.
    pub(crate) fn check_rows(&self, category: &str, rows: usize) -> anyhow::Result<()> {
        if let Some(limit) = self.max_rows {
            anyhow::ensure!(
                rows <= limit as usize,
                "Category {} has {rows} rows, more than the limit of {limit} (max_rows)",
                normalize_name(category)
            );
        }
        Ok(())
    }

    /// Fail if a `RunLength` step in `column` would expand past the row limit.
    fn check_column(&self, category: &str, column: &Column) -> anyhow::Result<()> {
        let Some(limit) = self.max_rows else {
            return Ok(());
        };
        // A string column's offsets hold one more entry than it has strings.
        fn largest(chain: &[Encoding], limit: i64, worst: &mut Option<(i32, i64)>) {
            for step in chain {
                match step {
                    Encoding::RunLength { src_size, .. } if i64::from(*src_size) > limit => {
                        *worst = Some((*src_size, limit));
                    }
                    Encoding::StringArray {
                        data_encoding,
                        offset_encoding,
                        ..
                    } => {
                        largest(data_encoding, limit, worst);
                        largest(offset_encoding, limit + 1, worst);
                    }
                    _ => {}
                }
            }
        }
        let mut worst = None;
        largest(&column.data.encoding, limit.into(), &mut worst);
        if let Some(mask) = &column.mask {
            largest(&mask.encoding, limit.into(), &mut worst);
        }
        if let Some((size, _)) = worst {
            anyhow::bail!(
                "Column {}.{} declares {size} values, more than the limit of {limit} (max_rows)",
                normalize_name(category),
                column.name
            );
        }
        Ok(())
    }

    pub(crate) fn keeps(&self, category: &str) -> bool {
        self.categories
            .as_ref()
            .is_none_or(|keep| keep.iter().any(|k| k == normalize_name(category)))
    }
}

/// Strip the leading underscore that BinaryCIF category names usually carry.
pub fn normalize_name(name: &str) -> &str {
    name.strip_prefix('_').unwrap_or(name)
}

/// Read a BinaryCIF file (plain or gzip-compressed) from disk.
pub fn read_path(path: impl AsRef<Path>, options: &ReadOptions) -> anyhow::Result<File> {
    let path = path.as_ref();
    let file = std::fs::File::open(path)?;
    read_from(file, options).with_context(|| format!("Failed to read {}", path.display()))
}

/// Read a BinaryCIF file (plain or gzip-compressed) from memory.
pub fn read_bytes(data: &[u8], options: &ReadOptions) -> anyhow::Result<File> {
    read_from(data, options)
}

/// Read a BinaryCIF file (plain or gzip-compressed) from any reader.
pub fn read_from<R: Read>(reader: R, options: &ReadOptions) -> anyhow::Result<File> {
    // Match once here rather than on each of the parser's many small reads.
    let file = Input::new(reader, options.max_bytes).and_then(|input| match input {
        Input::Plain(reader) => read_uncompressed(reader, options),
        Input::Gzip(reader) => read_uncompressed(reader, options),
    });
    file.map_err(|err| match options.max_bytes.map(over_byte_limit) {
        // Drop the MessagePack errors that wrap it, which repeat the message.
        Some(limit) if err.root_cause().to_string() == limit.to_string() => limit.into(),
        _ => err,
    })
}

/// Boxed because the decoder's state is large.
type GzipDecoder<R> = Box<MultiGzDecoder<BufReader<Limited<R>>>>;

/// Buffered BinaryCIF input that is decompressed if it is gzip.
pub(crate) enum Input<R: Read> {
    Plain(BufReader<Limited<R>>),
    Gzip(BufReader<Limited<GzipDecoder<R>>>),
}

impl<R: Read> Input<R> {
    /// Detects gzip from the first bytes. Reading fails past `max_bytes`, which
    /// applies to the input both as given and after decompression.
    pub(crate) fn decompress(reader: R, max_bytes: Option<u64>) -> std::io::Result<Self> {
        let mut reader = BufReader::new(Limited::new(reader, max_bytes));
        let is_gzip = reader.fill_buf()?.starts_with(&[0x1f, 0x8b]);
        Ok(if is_gzip {
            let decoder = Box::new(MultiGzDecoder::new(reader));
            Input::Gzip(BufReader::new(Limited::new(decoder, max_bytes)))
        } else {
            Input::Plain(reader)
        })
    }

    /// Like [`Input::decompress`], but fails if the content is text CIF, which would
    /// otherwise give an obscure MessagePack error.
    pub(crate) fn new(reader: R, max_bytes: Option<u64>) -> anyhow::Result<Self> {
        let mut input = Self::decompress(reader, max_bytes)?;
        let start = match &mut input {
            Input::Plain(r) => r.fill_buf()?,
            Input::Gzip(r) => r.fill_buf()?,
        };
        anyhow::ensure!(
            !looks_like_text_cif(start),
            "Input is text CIF, not BinaryCIF. Read it with read_cif() in Python or \
             cif::read_path in Rust, or convert it with `open-bcif convert -f bcif`"
        );
        Ok(input)
    }
}

impl<R: Read> Read for Input<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Input::Plain(r) => r.read(buf),
            Input::Gzip(r) => r.read(buf),
        }
    }

    // Forwarded because BufReader's version is faster than the default for the many
    // small reads of MessagePack parsing.
    fn read_exact(&mut self, buf: &mut [u8]) -> std::io::Result<()> {
        match self {
            Input::Plain(r) => r.read_exact(buf),
            Input::Gzip(r) => r.read_exact(buf),
        }
    }
}

/// Fails when more than `limit` bytes are read, instead of ending early as
/// [`Read::take`] does, which would look like a truncated file.
pub(crate) struct Limited<R> {
    inner: R,
    limit: Option<u64>,
    read: u64,
}

impl<R: Read> Limited<R> {
    fn new(inner: R, limit: Option<u64>) -> Self {
        Limited {
            inner,
            limit,
            read: 0,
        }
    }
}

impl<R: Read> Read for Limited<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        // `read` stays over the limit once passed, so every later read fails too.
        if self.limit.is_none_or(|limit| self.read <= limit) {
            let n = self.inner.read(buf)?;
            self.read += n as u64;
            if self.limit.is_none_or(|limit| self.read <= limit) {
                return Ok(n);
            }
        }
        Err(over_byte_limit(self.limit.unwrap_or_default()))
    }
}

/// The error for input over the [`ReadOptions::max_bytes`] limit.
pub(crate) fn over_byte_limit(limit: u64) -> std::io::Error {
    std::io::Error::other(format!(
        "Input is larger than the limit of {limit} bytes (max_bytes)"
    ))
}

/// True if data starts, after whitespace, with a comment or `data_`. BinaryCIF starts
/// with a MessagePack map, whose first byte is never ASCII.
fn looks_like_text_cif(start: &[u8]) -> bool {
    let start = start.trim_ascii_start();
    start.starts_with(b"#")
        || start
            .get(..5)
            .is_some_and(|word| word.eq_ignore_ascii_case(b"data_"))
}

fn read_uncompressed<R: Read>(reader: R, options: &ReadOptions) -> anyhow::Result<File> {
    let mut parser = StreamingParser::new(reader);
    let (version, encoder, block_count) = parser.parse_file_metadata()?;
    let mut data_blocks =
        Vec::with_capacity((block_count as usize).min(crate::encoding::MAX_PREALLOC));
    for _ in 0..block_count {
        let block = parser.next_data_block_header()?;
        let mut categories = Vec::new();
        for _ in 0..block.category_count {
            let header = parser.next_category_header()?;
            let mut columns = Vec::with_capacity(
                (header.column_count as usize).min(crate::encoding::MAX_PREALLOC),
            );
            for _ in 0..header.column_count {
                columns.push(parser.next_column()?);
            }
            if options.keeps(&header.name) {
                options.check_rows(&header.name, header.row_count as usize)?;
                for column in &columns {
                    options.check_column(&header.name, column)?;
                }
                categories.push(Category {
                    name: header.name,
                    row_count: header.row_count,
                    columns,
                });
            }
        }
        data_blocks.push(DataBlock {
            header: block.header,
            categories,
        });
    }
    parser.ensure_eof()?;
    Ok(File {
        version,
        encoder,
        data_blocks,
    })
}

/// The BinaryCIF format version that [`File::new`] declares.
pub const BCIF_VERSION: &str = "0.3.0";

impl File {
    /// A new file holding these data blocks, marked as written by open-bcif.
    pub fn new(data_blocks: Vec<DataBlock>) -> File {
        File {
            version: BCIF_VERSION.to_string(),
            encoder: format!("open-bcif {}", env!("CARGO_PKG_VERSION")),
            data_blocks,
        }
    }

    /// The data block with this header, if any.
    pub fn block(&self, header: &str) -> Option<&DataBlock> {
        self.data_blocks.iter().find(|b| b.header == header)
    }

    /// Write the file as (uncompressed) BinaryCIF.
    pub fn write_to<W: Write>(&self, mut writer: W) -> anyhow::Result<()> {
        rmp_serde::encode::write_named(&mut writer, self)?;
        writer.flush()?;
        Ok(())
    }

    /// The file as (uncompressed) BinaryCIF bytes.
    pub fn to_bytes(&self) -> anyhow::Result<Vec<u8>> {
        Ok(rmp_serde::to_vec_named(self)?)
    }

    /// Write the file to disk as (uncompressed) BinaryCIF.
    pub fn write_path(&self, path: impl AsRef<Path>) -> anyhow::Result<()> {
        let path = path.as_ref();
        let file = std::fs::File::create(path)
            .with_context(|| format!("Failed to create {}", path.display()))?;
        self.write_to(BufWriter::new(file))
            .with_context(|| format!("Failed to write {}", path.display()))
    }
}

impl DataBlock {
    /// The category with this name. The leading underscore is optional.
    pub fn category(&self, name: &str) -> Option<&Category> {
        let name = normalize_name(name);
        self.categories
            .iter()
            .find(|c| normalize_name(&c.name) == name)
    }
}

impl Category {
    /// Encode columns into a category, choosing a compact encoding for each.
    ///
    /// Every column must have the same number of rows. A leading underscore is added
    /// to `name` if it has none, as BinaryCIF category names carry one. Values in rows
    /// that the mask marks as missing are not stored: they decode as `0`, `0.0`, or
    /// `""`. Everything else decodes to exactly the values given.
    pub fn encode(name: &str, columns: &[DecodedColumn]) -> anyhow::Result<Category> {
        let Some(first) = columns.first() else {
            anyhow::bail!("Category '{name}' has no columns")
        };
        let row_count = first.values.len();
        for (i, column) in columns.iter().enumerate() {
            anyhow::ensure!(
                column.values.len() == row_count,
                "Category '{name}': column '{}' has {} rows, but '{}' has {}",
                column.name,
                column.values.len(),
                first.name,
                row_count
            );
            anyhow::ensure!(
                !columns[..i].iter().any(|c| c.name == column.name),
                "Category '{name}' has two columns named '{}'",
                column.name
            );
        }
        Ok(Category {
            name: format!("_{}", normalize_name(name)),
            row_count: u32::try_from(row_count)
                .with_context(|| format!("Category '{name}' has too many rows"))?,
            columns: columns
                .iter()
                .map(Column::encode)
                .collect::<anyhow::Result<_>>()
                .with_context(|| format!("Category '{name}'"))?,
        })
    }

    /// The (still encoded) column with this name.
    pub fn column(&self, name: &str) -> Option<&Column> {
        self.columns.iter().find(|c| c.name == name)
    }

    /// Names of the columns, in file order.
    pub fn column_names(&self) -> impl Iterator<Item = &str> {
        self.columns.iter().map(|c| c.name.as_str())
    }

    /// Decode the column with this name. Returns `Ok(None)` if there is no such column.
    pub fn decode_column(&self, name: &str) -> anyhow::Result<Option<DecodedColumn>> {
        self.column(name)
            .map(|c| {
                c.decode(self.row_count as usize)
                    .with_context(|| format!("Category '{}' column '{}'", self.name, name))
            })
            .transpose()
    }
}

impl Column {
    /// Encode a decoded column, choosing a compact encoding. See [`Category::encode`].
    pub fn encode(column: &DecodedColumn) -> anyhow::Result<Column> {
        let rows = column.values.len();
        let mask = column.mask.as_deref();
        if let Some(mask) = mask {
            anyhow::ensure!(
                mask.len() == rows,
                "Column '{}' has {} rows but its mask has {}",
                column.name,
                rows,
                mask.len()
            );
        }
        let data = match &column.values {
            ColumnValues::Int(v) => encoders::encode_int(&blank_missing(v, mask, 0)),
            ColumnValues::Float(v) => Ok(encoders::encode_float(&blank_missing(v, mask, 0.0))),
            ColumnValues::Str(v) => encoders::encode_str(&blank_missing(v, mask, String::new())),
        }
        .with_context(|| format!("Column '{}'", column.name))?;
        let mask = mask
            .map(encoders::encode_mask)
            .transpose()
            .with_context(|| format!("Column '{}' mask", column.name))?
            .flatten();
        Ok(Column {
            name: column.name.clone(),
            data,
            mask,
        })
    }

    /// Decode this column, checking that values and mask both have `row_count` entries.
    pub fn decode(&self, row_count: usize) -> anyhow::Result<DecodedColumn> {
        let values = decode_values(&self.data)?;
        anyhow::ensure!(
            values.len() == row_count,
            "Column '{}' decoded to {} values, expected {}",
            self.name,
            values.len(),
            row_count
        );
        let mask = self
            .mask
            .as_ref()
            .map(|mask| decode_mask(mask, row_count))
            .transpose()
            .with_context(|| format!("Column '{}' mask", self.name))?;
        Ok(DecodedColumn {
            name: self.name.clone(),
            values,
            mask,
        })
    }

    /// The type of this column's values, read from its encoding without decoding.
    pub fn value_kind(&self) -> anyhow::Result<ValueKind> {
        if matches!(
            self.data.encoding.first(),
            Some(Encoding::StringArray { .. })
        ) {
            return Ok(ValueKind::Str);
        }
        Ok(match numeric_kind(&self.data.encoding)? {
            NumericKind::Int => ValueKind::Int,
            NumericKind::Float => ValueKind::Float,
        })
    }

    /// Decode only this column's mask. `Ok(None)` means every value is present.
    pub fn decode_mask(&self, row_count: usize) -> anyhow::Result<Option<Vec<u8>>> {
        self.mask
            .as_ref()
            .map(|mask| decode_mask(mask, row_count))
            .transpose()
            .with_context(|| format!("Column '{}' mask", self.name))
    }

    /// Decode a `StringArray` column without expanding it: the distinct strings plus
    /// one index per row. Returns `Ok(None)` if this is not a string column.
    ///
    /// This is much cheaper than [`Column::decode`] for large string columns, because
    /// BinaryCIF stores each distinct string once.
    pub fn decode_string_table(&self, row_count: usize) -> anyhow::Result<Option<StringTable>> {
        let Some(Encoding::StringArray {
            data_encoding,
            string_data,
            offset_encoding,
            offsets,
        }) = self.data.encoding.first()
        else {
            return Ok(None);
        };
        let table = decode_string_table(
            &self.data.data,
            data_encoding,
            string_data,
            offsets,
            offset_encoding,
        )
        .with_context(|| format!("Column '{}'", self.name))?;
        anyhow::ensure!(
            table.indices.len() == row_count,
            "Column '{}' decoded to {} values, expected {}",
            self.name,
            table.indices.len(),
            row_count
        );
        Ok(Some(table))
    }
}

/// A string column in BinaryCIF's own layout: each distinct string once, plus the
/// index of each row's string. Row `i` is `strings[indices[i] as usize]`.
#[derive(Debug, Clone, PartialEq)]
pub struct StringTable {
    pub strings: Vec<String>,
    pub indices: Vec<u32>,
}

impl StringTable {
    /// Expand to one `String` per row.
    pub fn expand(&self) -> Vec<String> {
        self.indices
            .iter()
            .map(|&i| self.strings[i as usize].clone())
            .collect()
    }
}

fn decode_string_table(
    data: &[u8],
    data_encoding: &[Encoding],
    string_data: &str,
    offsets: &[u8],
    offset_encoding: &[Encoding],
) -> anyhow::Result<StringTable> {
    let offsets = decode_typed(offsets, offset_encoding)?.into_i64("StringArray offsets")?;
    anyhow::ensure!(!offsets.is_empty(), "StringArray offsets are empty");
    let mut strings = Vec::with_capacity(offsets.len() + 1);
    for pair in offsets.windows(2) {
        let [start, end] = [pair[0], pair[1]].map(|v| {
            usize::try_from(v).with_context(|| format!("StringArray offset {v} is invalid"))
        });
        let (start, end) = (start?, end?);
        anyhow::ensure!(
            start <= end && end <= string_data.len(),
            "StringArray offsets are out of bounds"
        );
        strings.push(
            string_data
                .get(start..end)
                .context("StringArray offset is not on a UTF-8 boundary")?
                .to_string(),
        );
    }
    let indices = decode_typed(data, data_encoding)?.into_i64("StringArray indices")?;
    let distinct = strings.len() as i64;
    // Fast path: every index points into the table (no "." or "?" placeholders).
    let indices = if indices.iter().all(|&v| (0..distinct).contains(&v)) {
        indices.into_iter().map(|v| v as u32).collect()
    } else {
        // Indices -1 and -2 stand for "." and "?"; give them table entries only if used.
        let mut placeholder = [None::<u32>; 2];
        indices
            .into_iter()
            .map(|v| {
                if v == -1 || v == -2 {
                    let slot = (-v) as usize - 1;
                    return Ok(*placeholder[slot].get_or_insert_with(|| {
                        strings.push(if slot == 0 { "." } else { "?" }.to_string());
                        (strings.len() - 1) as u32
                    }));
                }
                anyhow::ensure!(
                    (0..distinct).contains(&v),
                    "StringArray index {} is out of range",
                    v
                );
                Ok(v as u32)
            })
            .collect::<anyhow::Result<Vec<_>>>()?
    };
    Ok(StringTable { strings, indices })
}

/// Replace values in rows the mask marks as missing with `blank`, so they don't
/// affect the encoding (a stray NaN would otherwise rule out `FixedPoint`).
fn blank_missing<'a, T: Clone>(values: &'a [T], mask: Option<&[u8]>, blank: T) -> Cow<'a, [T]> {
    match mask {
        Some(mask) if mask.iter().any(|&m| m != MASK_PRESENT) => values
            .iter()
            .zip(mask)
            .map(|(v, &m)| {
                if m == MASK_PRESENT {
                    v.clone()
                } else {
                    blank.clone()
                }
            })
            .collect(),
        _ => Cow::Borrowed(values),
    }
}

enum NumericKind {
    Int,
    Float,
}

/// The outermost encoding step determines the type of the decoded values.
fn numeric_kind(encoding: &[Encoding]) -> anyhow::Result<NumericKind> {
    let type_code = match encoding.first() {
        Some(Encoding::ByteArray { data_type }) => *data_type,
        Some(Encoding::Delta { src_type, .. }) | Some(Encoding::RunLength { src_type, .. }) => {
            *src_type
        }
        Some(Encoding::FixedPoint { .. }) | Some(Encoding::IntervalQuantization { .. }) => {
            return Ok(NumericKind::Float)
        }
        Some(Encoding::IntegerPacking { .. }) => return Ok(NumericKind::Int),
        Some(Encoding::StringArray { .. }) => anyhow::bail!("StringArray is not numeric"),
        None => anyhow::bail!("Encoding chain is empty"),
    };
    match type_code {
        1..=6 => Ok(NumericKind::Int),
        32 | 33 => Ok(NumericKind::Float),
        other => anyhow::bail!("Unsupported data type: {}", other),
    }
}

fn decode_values(data: &EncodedData) -> anyhow::Result<ColumnValues> {
    if matches!(data.encoding.first(), Some(Encoding::StringArray { .. })) {
        return Ok(ColumnValues::Str(decode_encoded(
            &data.data,
            &data.encoding,
        )?));
    }
    let kind = numeric_kind(&data.encoding)?;
    let numbers = decode_typed(&data.data, &data.encoding)?;
    Ok(match kind {
        NumericKind::Float => ColumnValues::Float(numbers.into_f64()),
        NumericKind::Int => ColumnValues::Int(numbers.into_i64("Integer column")?),
    })
}

fn decode_mask(mask: &EncodedData, row_count: usize) -> anyhow::Result<Vec<u8>> {
    let values = decode_typed(&mask.data, &mask.encoding)?.into_i64("Mask")?;
    anyhow::ensure!(
        values.len() == row_count,
        "Mask has {} values, expected {}",
        values.len(),
        row_count
    );
    values
        .into_iter()
        .map(|v| match v {
            0 => Ok(MASK_PRESENT),
            1 => Ok(MASK_NOT_APPLICABLE),
            2 => Ok(MASK_UNKNOWN),
            other => anyhow::bail!("Invalid mask value {}", other),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_utils::create_complex_sample;

    fn sample_bytes() -> Vec<u8> {
        rmp_serde::to_vec_named(&create_complex_sample()).unwrap()
    }

    /// A root map whose `dataBlocks` array holds `blocks` (MessagePack bytes).
    fn root_with(blocks: &[u8]) -> Vec<u8> {
        let mut buf = Vec::new();
        rmp::encode::write_map_len(&mut buf, 3).unwrap();
        rmp::encode::write_str(&mut buf, "version").unwrap();
        rmp::encode::write_str(&mut buf, "0.3.0").unwrap();
        rmp::encode::write_str(&mut buf, "encoder").unwrap();
        rmp::encode::write_str(&mut buf, "test").unwrap();
        rmp::encode::write_str(&mut buf, "dataBlocks").unwrap();
        buf.extend_from_slice(blocks);
        buf
    }

    #[test]
    fn max_rows_limits_kept_categories() {
        let data = std::fs::read("tests/data/1crn.bcif").unwrap();
        let limit = |n| ReadOptions::default().max_rows(n);
        // atom_site, the largest category, has 327 rows.
        assert!(read_bytes(&data, &limit(327)).is_ok());
        let err = read_bytes(&data, &limit(326)).unwrap_err();
        assert!(
            format!("{err:#}").contains("atom_site has 327 rows"),
            "{err:#}"
        );
        // Categories that are skipped are not checked.
        assert!(read_bytes(&data, &limit(1).categories(["entry"])).is_ok());
    }

    #[test]
    fn max_bytes_limits_plain_and_gzip_input() {
        use flate2::{write::GzEncoder, Compression};
        let plain = std::fs::read("tests/data/1crn.bcif").unwrap();
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&plain).unwrap();
        let gz = encoder.finish().unwrap();
        assert!(gz.len() < plain.len());
        let limit = |n: usize| ReadOptions::default().max_bytes(n as u64);
        for data in [&plain, &gz] {
            // The limit is on the decompressed size, and a file of exactly that is fine.
            assert!(read_bytes(data, &limit(plain.len())).is_ok());
            for n in [plain.len() - 1, plain.len() / 2, 10, 0] {
                // Skipped categories count too.
                let options = limit(n).categories(["entry"]);
                let err = read_bytes(data, &options).unwrap_err();
                assert!(format!("{err:#}").contains("(max_bytes)"), "{n}: {err:#}");
            }
        }
    }

    #[test]
    fn max_bytes_stops_decompressing_at_the_limit() {
        struct Endless(u64);
        impl Read for Endless {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                buf.fill(0);
                self.0 += buf.len() as u64;
                Ok(buf.len())
            }
        }
        let mut limited = Limited::new(Endless(0), Some(1000));
        let mut out = Vec::new();
        assert!(limited.read_to_end(&mut out).is_err());
        assert!(limited.inner.0 < 100_000, "read {} bytes", limited.inner.0);
        // It keeps failing, rather than looking like the end of the file.
        assert!(limited.read(&mut [0; 8]).is_err());
    }

    #[test]
    fn max_rows_rejects_run_length_before_decoding() {
        // One row that run-length encoding would expand to a billion values.
        let column = Column {
            name: "x".into(),
            data: EncodedData {
                encoding: vec![
                    Encoding::RunLength {
                        src_size: 1 << 30,
                        src_type: 3,
                    },
                    Encoding::ByteArray { data_type: 3 },
                ],
                data: serde_bytes::ByteBuf::from([7i32, 1 << 30].map(i32::to_le_bytes).concat()),
            },
            mask: None,
        };
        let file = File::new(vec![DataBlock {
            header: "A".into(),
            categories: vec![Category {
                name: "_a".into(),
                row_count: 1,
                columns: vec![column],
            }],
        }]);
        let data = file.to_bytes().unwrap();
        let err = read_bytes(&data, &ReadOptions::default().max_rows(1000)).unwrap_err();
        assert!(
            format!("{err:#}").contains("a.x declares 1073741824 values"),
            "{err:#}"
        );
        // Without a limit the file reads; decoding it is the caller's choice.
        assert!(read_bytes(&data, &ReadOptions::default()).is_ok());
    }

    #[test]
    fn huge_declared_sizes_fail_without_reserving_them() {
        // Found by fuzzing: counts and lengths come from the file, so a few bytes
        // could ask for hundreds of gigabytes before any data was checked.
        let mut blocks = Vec::new();
        rmp::encode::write_array_len(&mut blocks, u32::MAX).unwrap();
        assert!(read_bytes(&root_with(&blocks), &ReadOptions::default()).is_err());

        let mut header = Vec::new();
        rmp::encode::write_array_len(&mut header, 1).unwrap();
        rmp::encode::write_map_len(&mut header, 2).unwrap();
        rmp::encode::write_str(&mut header, "header").unwrap();
        rmp::encode::write_str_len(&mut header, u32::MAX).unwrap();
        header.extend_from_slice(b"short");
        let err = read_bytes(&root_with(&header), &ReadOptions::default()).unwrap_err();
        assert!(format!("{err:#}").contains("truncated"), "{err:#}");

        let mut columns = Vec::new();
        rmp::encode::write_array_len(&mut columns, 1).unwrap();
        rmp::encode::write_map_len(&mut columns, 2).unwrap();
        rmp::encode::write_str(&mut columns, "header").unwrap();
        rmp::encode::write_str(&mut columns, "A").unwrap();
        rmp::encode::write_str(&mut columns, "categories").unwrap();
        rmp::encode::write_array_len(&mut columns, 1).unwrap();
        rmp::encode::write_map_len(&mut columns, 3).unwrap();
        rmp::encode::write_str(&mut columns, "name").unwrap();
        rmp::encode::write_str(&mut columns, "_a").unwrap();
        rmp::encode::write_str(&mut columns, "rowCount").unwrap();
        rmp::encode::write_u32(&mut columns, 1).unwrap();
        rmp::encode::write_str(&mut columns, "columns").unwrap();
        rmp::encode::write_array_len(&mut columns, u32::MAX).unwrap();
        assert!(read_bytes(&root_with(&columns), &ReadOptions::default()).is_err());
    }

    #[test]
    fn decodes_typed_columns() {
        let file = read_bytes(&sample_bytes(), &ReadOptions::default()).unwrap();
        let category = file.data_blocks[0].category("test_category").unwrap();
        assert_eq!(
            category
                .decode_column("delta_data")
                .unwrap()
                .unwrap()
                .values,
            ColumnValues::Int(vec![11, 12, 14])
        );
        assert!(category.decode_column("missing").unwrap().is_none());
    }

    #[test]
    fn category_filter_skips_other_categories() {
        let options = ReadOptions::default().categories(["_nothing_here"]);
        let file = read_bytes(&sample_bytes(), &options).unwrap();
        assert_eq!(file.data_blocks.len(), 2);
        assert!(file.data_blocks[0].categories.is_empty());
    }

    #[test]
    fn reads_gzip_input() {
        use flate2::{write::GzEncoder, Compression};
        use std::io::Write;
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&sample_bytes()).unwrap();
        let file = read_bytes(&encoder.finish().unwrap(), &ReadOptions::default()).unwrap();
        assert_eq!(file.data_blocks[0].header, "TEST_BLOCK_1");
    }

    #[test]
    fn rejects_trailing_bytes() {
        let mut bytes = sample_bytes();
        bytes.push(0);
        assert!(read_bytes(&bytes, &ReadOptions::default()).is_err());
    }

    #[test]
    fn mask_values_are_checked() {
        let mask = EncodedData {
            encoding: vec![Encoding::ByteArray { data_type: 4 }],
            data: serde_bytes::ByteBuf::from(vec![0, 1, 2]),
        };
        assert_eq!(decode_mask(&mask, 3).unwrap(), vec![0, 1, 2]);
        assert!(decode_mask(&mask, 2).is_err());
        let bad = EncodedData {
            encoding: vec![Encoding::ByteArray { data_type: 4 }],
            data: serde_bytes::ByteBuf::from(vec![3]),
        };
        assert!(decode_mask(&bad, 1).is_err());
    }

    #[test]
    fn output_type_follows_outermost_encoding() {
        assert!(matches!(
            numeric_kind(&[
                Encoding::FixedPoint {
                    factor: 1000.0,
                    src_type: 33
                },
                Encoding::ByteArray { data_type: 3 }
            ])
            .unwrap(),
            NumericKind::Float
        ));
        assert!(matches!(
            numeric_kind(&[Encoding::ByteArray { data_type: 6 }]).unwrap(),
            NumericKind::Int
        ));
    }
}
