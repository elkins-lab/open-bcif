//! Low-level Python extension for open-bcif. The public API lives in the pure-Python
//! `open_bcif` package, which wraps these functions and builds numpy arrays from the
//! buffers they return.

use open_bcif::document::{
    self, normalize_name, ColumnValues, DecodedColumn, ReadOptions, StringTable, MASK_PRESENT,
    MASK_UNKNOWN,
};
use open_bcif::encoding::encoders;
use open_bcif::streaming::{Category, Column, DataBlock, File};
use pyo3::exceptions::{PyIndexError, PyKeyError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyByteArray, PyBytes, PyList, PyString};
use rayon::prelude::*;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::PathBuf;

/// `(kind, values, mask)` as returned by [`RawFile::decode`].
type DecodedTuple<'py> = (&'static str, Bound<'py, PyAny>, Option<Bound<'py, PyBytes>>);

/// Copy values into a new bytearray in native byte order, without an intermediate buffer.
fn native_bytes<'py, T: Copy, const N: usize>(
    py: Python<'py>,
    values: &[T],
    to_bytes: fn(T) -> [u8; N],
) -> PyResult<Bound<'py, PyByteArray>> {
    PyByteArray::new_with(py, values.len() * N, |buf| {
        for (out, &value) in buf.as_chunks_mut::<N>().0.iter_mut().zip(values) {
            *out = to_bytes(value);
        }
        Ok(())
    })
}

fn value_error(err: anyhow::Error) -> PyErr {
    PyValueError::new_err(format!("{err:#}"))
}

fn options(
    categories: Option<Vec<String>>,
    max_rows: Option<u32>,
    max_bytes: Option<u64>,
) -> ReadOptions {
    let mut options = ReadOptions::default();
    if let Some(names) = categories {
        options = options.categories(names);
    }
    if let Some(limit) = max_rows {
        options = options.max_rows(limit);
    }
    if let Some(limit) = max_bytes {
        options = options.max_bytes(limit);
    }
    options
}

/// A parsed BinaryCIF file whose columns are decoded on request.
#[pyclass(frozen, module = "open_bcif._core")]
struct RawFile {
    inner: File,
}

impl RawFile {
    fn category(&self, block: usize, category: usize) -> PyResult<&Category> {
        self.inner
            .data_blocks
            .get(block)
            .and_then(|b| b.categories.get(category))
            .ok_or_else(|| PyIndexError::new_err("category index out of range"))
    }
}

#[pymethods]
impl RawFile {
    #[getter]
    fn version(&self) -> &str {
        &self.inner.version
    }

    #[getter]
    fn encoder(&self) -> &str {
        &self.inner.encoder
    }

    /// Header of each data block, in file order.
    fn block_headers(&self) -> Vec<String> {
        self.inner
            .data_blocks
            .iter()
            .map(|b| b.header.clone())
            .collect()
    }

    /// `(name, row_count, column_names)` for each category of a block. Names have no
    /// leading underscore.
    fn categories(&self, block: usize) -> PyResult<Vec<(String, u32, Vec<String>)>> {
        let block = self
            .inner
            .data_blocks
            .get(block)
            .ok_or_else(|| PyIndexError::new_err("block index out of range"))?;
        Ok(block
            .categories
            .iter()
            .map(|c| {
                (
                    normalize_name(&c.name).to_string(),
                    c.row_count,
                    c.column_names().map(str::to_string).collect(),
                )
            })
            .collect())
    }

    /// Decode one column. Returns `(kind, values, mask)` where `kind` is "int", "float",
    /// or "str". For numeric columns `values` is a bytearray of native-endian
    /// int64/float64; for strings it is `(distinct_strings, indices)` with indices a
    /// bytearray of native-endian uint32. `mask` is bytes (one uint8 per row) or None.
    fn decode<'py>(
        &self,
        py: Python<'py>,
        block: usize,
        category: usize,
        column: &str,
    ) -> PyResult<DecodedTuple<'py>> {
        let category = self.category(block, category)?;
        let encoded = category
            .column(column)
            .ok_or_else(|| PyKeyError::new_err(column.to_string()))?;
        let rows = category.row_count as usize;
        let decoded = py
            .detach(|| decode_column(encoded, rows))
            .map_err(value_error)?;
        to_python(py, decoded)
    }

    /// Decode several columns of one category in parallel. Returns a list of
    /// `(kind, values, mask)` tuples in the order of `columns`.
    fn decode_many<'py>(
        &self,
        py: Python<'py>,
        block: usize,
        category: usize,
        columns: Vec<String>,
    ) -> PyResult<Vec<DecodedTuple<'py>>> {
        let category = self.category(block, category)?;
        let encoded = columns
            .iter()
            .map(|name| {
                category
                    .column(name)
                    .ok_or_else(|| PyKeyError::new_err(name.clone()))
            })
            .collect::<PyResult<Vec<_>>>()?;
        let rows = category.row_count as usize;
        // Decode one batch per round (a column per thread) and convert it to Python
        // before the next, so at most one batch of Rust buffers is alive alongside the
        // Python arrays.
        let batch = rayon::current_num_threads().max(1);
        let mut out = Vec::with_capacity(encoded.len());
        for chunk in encoded.chunks(batch) {
            let decoded = py
                .detach(|| {
                    chunk
                        .par_iter()
                        .map(|column| decode_column(column, rows))
                        .collect::<anyhow::Result<Vec<_>>>()
                })
                .map_err(value_error)?;
            for d in decoded {
                out.push(to_python(py, d)?);
            }
        }
        Ok(out)
    }
}

/// A decoded column, before conversion to Python objects (so it can be built
/// without the GIL).
enum Decoded {
    /// String columns keep BinaryCIF's table layout; numpy expands it. Creating one
    /// Python str per row is far slower.
    Strings(StringTable, Option<Vec<u8>>),
    Other(DecodedColumn),
}

fn decode_column(column: &Column, rows: usize) -> anyhow::Result<Decoded> {
    Ok(match column.decode_string_table(rows)? {
        Some(table) => Decoded::Strings(table, column.decode_mask(rows)?),
        None => Decoded::Other(column.decode(rows)?),
    })
}

fn to_python(py: Python<'_>, decoded: Decoded) -> PyResult<DecodedTuple<'_>> {
    let (kind, values, mask) = match decoded {
        Decoded::Strings(table, mask) => {
            let values = (
                PyList::new(py, table.strings)?,
                native_bytes(py, &table.indices, u32::to_ne_bytes)?,
            )
                .into_pyobject(py)?
                .into_any();
            ("str", values, mask)
        }
        Decoded::Other(column) => {
            let (kind, values) = match column.values {
                ColumnValues::Int(v) => ("int", native_bytes(py, &v, i64::to_ne_bytes)?.into_any()),
                ColumnValues::Float(v) => {
                    ("float", native_bytes(py, &v, f64::to_ne_bytes)?.into_any())
                }
                ColumnValues::Str(_) => unreachable!("string columns are decoded as tables"),
            };
            (kind, values, column.mask)
        }
    };
    Ok((kind, values, mask.map(|m| PyBytes::new(py, &m))))
}

/// Builds a BinaryCIF file block by block. Each category is either copied, still
/// encoded, from a file that was read, or encoded from column buffers.
#[pyclass(module = "open_bcif._core")]
struct Writer {
    blocks: Vec<DataBlock>,
}

/// `(name, kind, values, mask)` for one column passed to [`Writer::add_category`].
type ColumnTuple<'py> = (
    String,
    String,
    Bound<'py, PyAny>,
    Option<Bound<'py, PyBytes>>,
);

/// One column's values, taken out of Python so it can be encoded without the GIL.
enum ColumnInput {
    Int(Vec<i64>),
    Float(Vec<f64>),
    /// Distinct strings plus one index per row.
    Str(Vec<String>, Vec<u32>),
}

impl ColumnInput {
    fn len(&self) -> usize {
        match self {
            ColumnInput::Int(v) => v.len(),
            ColumnInput::Float(v) => v.len(),
            ColumnInput::Str(_, indices) => indices.len(),
        }
    }
}

impl Writer {
    fn current_block(&mut self) -> PyResult<&mut DataBlock> {
        self.blocks.last_mut().ok_or_else(|| {
            PyValueError::new_err("add_block must be called before adding categories")
        })
    }
}

#[pymethods]
impl Writer {
    #[new]
    fn new() -> Self {
        Writer { blocks: Vec::new() }
    }

    /// Start a new data block; later categories go into it.
    fn add_block(&mut self, header: String) {
        self.blocks.push(DataBlock {
            header,
            categories: Vec::new(),
        });
    }

    /// Copy a category from a file that was read, without decoding it, under `name`.
    fn copy_category(
        &mut self,
        name: &str,
        raw: &RawFile,
        block: usize,
        category: usize,
    ) -> PyResult<()> {
        let mut copied = raw.category(block, category)?.clone();
        copied.name = format!("_{}", normalize_name(name));
        self.current_block()?.categories.push(copied);
        Ok(())
    }

    /// Encode a category from `(name, kind, values, mask)` tuples. `kind` is "int" or
    /// "float" with `values` as bytes of native-endian int64/float64, or "str" with
    /// `values` a list of str. `mask` is bytes (one uint8 per row) or None.
    fn add_category(
        &mut self,
        py: Python<'_>,
        name: &str,
        columns: Vec<ColumnTuple<'_>>,
    ) -> PyResult<()> {
        let mut inputs = Vec::with_capacity(columns.len());
        for (column, kind, values, mask) in columns {
            let input = match kind.as_str() {
                "int" => ColumnInput::Int(numbers(&values, &column, i64::from_ne_bytes)?),
                "float" => ColumnInput::Float(numbers(&values, &column, f64::from_ne_bytes)?),
                "str" => {
                    let table = string_table(values.cast::<PyList>()?, &column)?;
                    let mut mask = mask.map(|m| m.as_bytes().to_vec());
                    // None rows are missing: "?" unless the mask already marks them.
                    if !table.none_rows.is_empty() {
                        let mask =
                            mask.get_or_insert_with(|| vec![MASK_PRESENT; table.indices.len()]);
                        for &row in &table.none_rows {
                            if let Some(m) = mask.get_mut(row).filter(|m| **m == MASK_PRESENT) {
                                *m = MASK_UNKNOWN;
                            }
                        }
                    }
                    inputs.push((column, ColumnInput::Str(table.strings, table.indices), mask));
                    continue;
                }
                other => {
                    return Err(PyValueError::new_err(format!(
                        "unknown column kind {other:?}"
                    )))
                }
            };
            inputs.push((column, input, mask.map(|m| m.as_bytes().to_vec())));
        }
        let category = py
            .detach(|| encode_category(name, inputs))
            .map_err(value_error)?;
        self.current_block()?.categories.push(category);
        Ok(())
    }

    /// The finished file as BinaryCIF bytes. The writer is empty afterwards.
    fn finish<'py>(&mut self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        let file = File::new(std::mem::take(&mut self.blocks));
        let bytes = py.detach(|| file.to_bytes()).map_err(value_error)?;
        Ok(PyBytes::new(py, &bytes))
    }
}

/// Native-endian 8-byte numbers from a bytes object.
fn numbers<T>(values: &Bound<'_, PyAny>, column: &str, from: fn([u8; 8]) -> T) -> PyResult<Vec<T>> {
    let bytes = values.cast::<PyBytes>()?.as_bytes();
    let (chunks, rest) = bytes.as_chunks::<8>();
    if !rest.is_empty() {
        return Err(PyValueError::new_err(format!(
            "column '{column}': buffer length {} is not a multiple of 8",
            bytes.len()
        )));
    }
    Ok(chunks.iter().map(|c| from(*c)).collect())
}

/// A string column read from a Python list.
struct ListTable {
    strings: Vec<String>,
    indices: Vec<u32>,
    /// Rows that were `None`. They point at an empty string.
    none_rows: Vec<usize>,
}

/// The distinct strings of a list of `str` or `None`, plus one index per row. Rows
/// holding the same Python object (common: arrays from `read()` share one str per
/// distinct value) are matched by identity, without reading the string again.
fn string_table(list: &Bound<'_, PyList>, column: &str) -> PyResult<ListTable> {
    let mut by_object: HashMap<usize, u32> = HashMap::new();
    let mut by_value: HashMap<String, u32> = HashMap::new();
    let mut strings = Vec::new();
    let mut indices = Vec::with_capacity(list.len());
    let mut none_rows = Vec::new();
    for (row, item) in list.iter().enumerate() {
        if item.is_none() {
            none_rows.push(row);
        }
        let key = item.as_ptr() as usize;
        if let Some(&index) = by_object.get(&key) {
            indices.push(index);
            continue;
        }
        let text = if item.is_none() {
            Cow::Borrowed("")
        } else {
            item.cast::<PyString>()
                .map_err(|_| {
                    PyTypeError::new_err(format!(
                        "column '{column}' row {row}: expected str, got {}",
                        item.get_type()
                            .name()
                            .map_or_else(|_| "?".into(), |n| n.to_string())
                    ))
                })?
                .to_cow()?
        };
        let index = match by_value.get(text.as_ref()) {
            Some(&index) => index,
            None => {
                let index = u32::try_from(strings.len()).map_err(|_| {
                    PyValueError::new_err(format!(
                        "column '{column}' has too many distinct strings"
                    ))
                })?;
                strings.push(text.to_string());
                by_value.insert(text.into_owned(), index);
                index
            }
        };
        by_object.insert(key, index);
        indices.push(index);
    }
    Ok(ListTable {
        strings,
        indices,
        none_rows,
    })
}

/// True if every item of the list is a `str` or `None`.
#[pyfunction]
fn is_text(list: &Bound<'_, PyList>) -> bool {
    list.iter()
        .all(|item| item.is_none() || item.is_instance_of::<PyString>())
}

/// Encode a category's columns in parallel.
fn encode_category(
    name: &str,
    inputs: Vec<(String, ColumnInput, Option<Vec<u8>>)>,
) -> anyhow::Result<Category> {
    let Some((first, input, _)) = inputs.first() else {
        anyhow::bail!("Category '{name}' has no columns")
    };
    let rows = input.len();
    for (i, (column, input, mask)) in inputs.iter().enumerate() {
        anyhow::ensure!(
            input.len() == rows,
            "Category '{name}': column '{column}' has {} rows, but '{first}' has {rows}",
            input.len()
        );
        anyhow::ensure!(
            !inputs[..i].iter().any(|(c, _, _)| c == column),
            "Category '{name}' has two columns named '{column}'"
        );
        if let Some(mask) = mask {
            anyhow::ensure!(
                mask.len() == rows,
                "Column '{column}' has {rows} rows but its mask has {}",
                mask.len()
            );
        }
    }
    let columns = inputs
        .into_par_iter()
        .map(|(column, input, mask)| encode_column(column, input, mask))
        .collect::<anyhow::Result<Vec<_>>>()
        .map_err(|e| e.context(format!("Category '{name}'")))?;
    Ok(Category {
        name: format!("_{}", normalize_name(name)),
        row_count: u32::try_from(rows)?,
        columns,
    })
}

fn encode_column(
    name: String,
    input: ColumnInput,
    mask: Option<Vec<u8>>,
) -> anyhow::Result<Column> {
    let values = match input {
        ColumnInput::Int(v) => ColumnValues::Int(v),
        ColumnInput::Float(v) => ColumnValues::Float(v),
        ColumnInput::Str(mut strings, mut indices) => {
            // Rows marked missing store "", as `Column::encode` does for strings.
            if let Some(mask) = &mask {
                let mut blank = None;
                for (index, &m) in indices.iter_mut().zip(mask) {
                    if m != MASK_PRESENT {
                        *index = *blank.get_or_insert_with(|| {
                            strings.push(String::new());
                            (strings.len() - 1) as u32
                        });
                    }
                }
            }
            let data = encoders::encode_string_table(&strings, &indices)
                .map_err(|e| e.context(format!("Column '{name}'")))?;
            let mask = mask
                .as_deref()
                .map(encoders::encode_mask)
                .transpose()
                .map_err(|e| e.context(format!("Column '{name}' mask")))?
                .flatten();
            return Ok(Column { name, data, mask });
        }
    };
    Column::encode(&DecodedColumn { name, values, mask })
}

/// Read a BinaryCIF file (plain or gzip-compressed) from disk.
#[pyfunction]
#[pyo3(signature = (path, categories=None, max_rows=None, max_bytes=None))]
fn read_path(
    py: Python<'_>,
    path: PathBuf,
    categories: Option<Vec<String>>,
    max_rows: Option<u32>,
    max_bytes: Option<u64>,
) -> PyResult<RawFile> {
    // Open first so a missing or unreadable file raises the matching OSError subclass.
    let file = std::fs::File::open(&path)?;
    let options = options(categories, max_rows, max_bytes);
    let inner = py
        .detach(|| document::read_from(file, &options))
        .map_err(|e| value_error(e.context(format!("Failed to read {}", path.display()))))?;
    Ok(RawFile { inner })
}

/// Read a BinaryCIF file (plain or gzip-compressed) from bytes.
#[pyfunction]
#[pyo3(signature = (data, categories=None, max_rows=None, max_bytes=None))]
fn read_bytes(
    py: Python<'_>,
    data: &[u8],
    categories: Option<Vec<String>>,
    max_rows: Option<u32>,
    max_bytes: Option<u64>,
) -> PyResult<RawFile> {
    let options = options(categories, max_rows, max_bytes);
    let inner = py
        .detach(|| document::read_bytes(data, &options))
        .map_err(value_error)?;
    Ok(RawFile { inner })
}

/// Read a text mmCIF file (plain or gzip-compressed) from disk, encoded as BinaryCIF.
#[pyfunction]
#[pyo3(signature = (path, categories=None, max_rows=None, max_bytes=None))]
fn read_cif_path(
    py: Python<'_>,
    path: PathBuf,
    categories: Option<Vec<String>>,
    max_rows: Option<u32>,
    max_bytes: Option<u64>,
) -> PyResult<RawFile> {
    // Open first so a missing or unreadable file raises the matching OSError subclass.
    let file = std::fs::File::open(&path)?;
    let options = options(categories, max_rows, max_bytes);
    let inner = py
        .detach(|| open_bcif::cif::read_from(file, &options))
        .map_err(|e| value_error(e.context(format!("Failed to read {}", path.display()))))?;
    Ok(RawFile { inner })
}

/// Read text mmCIF (plain or gzip-compressed) from bytes, encoded as BinaryCIF.
#[pyfunction]
#[pyo3(signature = (data, categories=None, max_rows=None, max_bytes=None))]
fn read_cif_bytes(
    py: Python<'_>,
    data: &[u8],
    categories: Option<Vec<String>>,
    max_rows: Option<u32>,
    max_bytes: Option<u64>,
) -> PyResult<RawFile> {
    let options = options(categories, max_rows, max_bytes);
    let inner = py
        .detach(|| open_bcif::cif::read_bytes(data, &options))
        .map_err(value_error)?;
    Ok(RawFile { inner })
}

#[pymodule]
fn _core(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<RawFile>()?;
    m.add_class::<Writer>()?;
    m.add_function(wrap_pyfunction!(read_path, m)?)?;
    m.add_function(wrap_pyfunction!(read_bytes, m)?)?;
    m.add_function(wrap_pyfunction!(is_text, m)?)?;
    m.add_function(wrap_pyfunction!(read_cif_path, m)?)?;
    m.add_function(wrap_pyfunction!(read_cif_bytes, m)?)?;
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    Ok(())
}
