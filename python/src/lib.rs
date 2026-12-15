//! Low-level Python extension for open-bcif. The public API lives in the pure-Python
//! `open_bcif` package, which wraps these functions and builds numpy arrays from the
//! buffers they return.

use open_bcif::document::{self, normalize_name, ColumnValues, ReadOptions};
use open_bcif::streaming::{Category, File};
use pyo3::exceptions::{PyIndexError, PyKeyError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyByteArray, PyBytes, PyList};
use std::path::PathBuf;

/// `(kind, values, mask)` as returned by [`RawFile::decode`].
type DecodedTuple<'py> = (&'static str, Bound<'py, PyAny>, Option<Bound<'py, PyBytes>>);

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
    /// or "str"; `values` is a bytearray of native-endian int64/float64 for numeric
    /// columns or a list of str; and `mask` is bytes (one uint8 per row) or None.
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
        let row_count = category.row_count as usize;
        let decoded = py
            .detach(|| encoded.decode(row_count))
            .map_err(value_error)?;
        let (kind, values) = match decoded.values {
            ColumnValues::Int(v) => {
                let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_ne_bytes()).collect();
                ("int", PyByteArray::new(py, &bytes).into_any())
            }
            ColumnValues::Float(v) => {
                let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_ne_bytes()).collect();
                ("float", PyByteArray::new(py, &bytes).into_any())
            }
            ColumnValues::Str(v) => ("str", PyList::new(py, v)?.into_any()),
        };
        let mask = decoded.mask.map(|m| PyBytes::new(py, &m));
        Ok((kind, values, mask))
    }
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
