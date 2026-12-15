//! Low-level Python extension for open-bcif. The public API lives in the pure-Python
//! `open_bcif` package, which wraps these functions and builds numpy arrays from the
//! buffers they return.

use open_bcif::document::{
    self, normalize_name, ColumnValues, DecodedColumn, ReadOptions, StringTable,
};
use open_bcif::streaming::{Category, Column, File};
use pyo3::exceptions::{PyIndexError, PyKeyError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyByteArray, PyBytes, PyList};
use rayon::prelude::*;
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

fn options(categories: Option<Vec<String>>) -> ReadOptions {
    match categories {
        Some(names) => ReadOptions::default().categories(names),
        None => ReadOptions::default(),
    }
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

/// Read a BinaryCIF file (plain or gzip-compressed) from disk.
#[pyfunction]
#[pyo3(signature = (path, categories=None))]
fn read_path(py: Python<'_>, path: PathBuf, categories: Option<Vec<String>>) -> PyResult<RawFile> {
    // Open first so a missing or unreadable file raises the matching OSError subclass.
    let file = std::fs::File::open(&path)?;
    let options = options(categories);
    let inner = py
        .detach(|| document::read_from(file, &options))
        .map_err(|e| value_error(e.context(format!("Failed to read {}", path.display()))))?;
    Ok(RawFile { inner })
}

/// Read a BinaryCIF file (plain or gzip-compressed) from bytes.
#[pyfunction]
#[pyo3(signature = (data, categories=None))]
fn read_bytes(py: Python<'_>, data: &[u8], categories: Option<Vec<String>>) -> PyResult<RawFile> {
    let options = options(categories);
    let inner = py
        .detach(|| document::read_bytes(data, &options))
        .map_err(value_error)?;
    Ok(RawFile { inner })
}

#[pymodule]
fn _core(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<RawFile>()?;
    m.add_function(wrap_pyfunction!(read_path, m)?)?;
    m.add_function(wrap_pyfunction!(read_bytes, m)?)?;
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    Ok(())
}
