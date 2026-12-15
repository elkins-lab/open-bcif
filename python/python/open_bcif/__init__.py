"""Fast BinaryCIF reader for Python, backed by the open-bcif Rust library.

>>> import open_bcif
>>> f = open_bcif.read("1crn.bcif")
>>> atoms = f.block["atom_site"]
>>> atoms["Cartn_x"][:3]
array([17.047, 16.967, 15.685])
"""

from __future__ import annotations

import os
from typing import TYPE_CHECKING, Any, BinaryIO, Iterable, Iterator, Union

import numpy as np

from . import _core

if TYPE_CHECKING:
    import pandas

__all__ = [
    "read",
    "File",
    "Block",
    "Category",
    "Column",
    "MASK_PRESENT",
    "MASK_NOT_APPLICABLE",
    "MASK_UNKNOWN",
    "__version__",
]

__version__: str = _core.__version__

#: Mask value for a present value.
MASK_PRESENT = 0
#: Mask value for a value that is not applicable (``.`` in text CIF).
MASK_NOT_APPLICABLE = 1
#: Mask value for a value that is unknown (``?`` in text CIF).
MASK_UNKNOWN = 2

Source = Union[str, "os.PathLike[str]", bytes, bytearray, memoryview, BinaryIO]


def read(source: Source, categories: Iterable[str] | None = None) -> File:
    """Read a BinaryCIF file.

    Parameters
    ----------
    source
        A path, the file's bytes, or a binary file-like object. Gzip-compressed
        input is detected automatically.
    categories
        If given, keep only these categories (for example ``["atom_site"]``).
        Others are skipped while reading, which saves memory. The leading
        underscore is optional.

    Raises
    ------
    OSError
        If the file cannot be opened.
    ValueError
        If the data is not valid BinaryCIF.
    """
    names = None if categories is None else [str(c) for c in categories]
    if isinstance(source, (bytes, bytearray, memoryview)):
        raw = _core.read_bytes(bytes(source), names)
    elif hasattr(source, "read"):
        raw = _core.read_bytes(source.read(), names)
    else:
        raw = _core.read_path(os.fspath(source), names)
    return File(raw)


def _strip(name: str) -> str:
    return name[1:] if name.startswith("_") else name


class File:
    """A BinaryCIF file: version metadata and one or more data blocks."""

    def __init__(self, raw: Any) -> None:
        self._raw = raw
        self.blocks: list[Block] = [
            Block(raw, i, header) for i, header in enumerate(raw.block_headers())
        ]

    @property
    def version(self) -> str:
        """BinaryCIF format version."""
        return self._raw.version

    @property
    def encoder(self) -> str:
        """Name of the program that wrote the file."""
        return self._raw.encoder

    @property
    def block(self) -> Block:
        """The first data block (most files have exactly one)."""
        if not self.blocks:
            raise IndexError("file has no data blocks")
        return self.blocks[0]

    def __getitem__(self, key: int | str) -> Block:
        if isinstance(key, int):
            return self.blocks[key]
        for block in self.blocks:
            if block.header == key:
                return block
        raise KeyError(key)

    def __len__(self) -> int:
        return len(self.blocks)

    def __iter__(self) -> Iterator[Block]:
        return iter(self.blocks)

    def __repr__(self) -> str:
        headers = ", ".join(b.header for b in self.blocks)
        return f"<open_bcif.File version={self.version!r} blocks=[{headers}]>"


class Block:
    """A data block (``data_`` in text CIF): a collection of categories."""

    def __init__(self, raw: Any, index: int, header: str) -> None:
        self.header = header
        self._categories = {
            name: Category(raw, index, i, name, rows, columns)
            for i, (name, rows, columns) in enumerate(raw.categories(index))
        }

    @property
    def categories(self) -> list[str]:
        """Category names, without the leading underscore."""
        return list(self._categories)

    def __getitem__(self, name: str) -> Category:
        try:
            return self._categories[_strip(name)]
        except KeyError:
            raise KeyError(name) from None

    def get(self, name: str, default: Any = None) -> Category | Any:
        return self._categories.get(_strip(name), default)

    def __contains__(self, name: object) -> bool:
        return isinstance(name, str) and _strip(name) in self._categories

    def __len__(self) -> int:
        return len(self._categories)

    def __iter__(self) -> Iterator[Category]:
        return iter(self._categories.values())

    def __repr__(self) -> str:
        return f"<open_bcif.Block {self.header!r} categories={len(self)}>"


class Category:
    """A table of columns, such as ``atom_site``. Columns are decoded on access.

    ``category["Cartn_x"]`` returns the decoded values as a numpy array:
    ``int64``, ``float64``, or ``object`` (Python ``str``) for text columns.
    Values that are ``.`` or ``?`` in the file are not marked in that array; use
    :meth:`column` for the mask, or :meth:`to_pandas` to get them as missing values.
    """

    def __init__(
        self, raw: Any, block: int, index: int, name: str, rows: int, columns: list[str]
    ) -> None:
        self._raw = raw
        self._block = block
        self._index = index
        self.name = name
        self.row_count = rows
        self.columns = columns

    def column(self, name: str) -> Column:
        """Decode a column, including its mask."""
        if name not in self.columns:
            raise KeyError(name)
        return _make_column(name, *self._raw.decode(self._block, self._index, name))

    def decode_columns(self, names: Iterable[str] | None = None) -> dict[str, Column]:
        """Decode several columns (default: all) at once, in parallel.

        For large categories this is faster than calling :meth:`column` in a loop.
        """
        names = list(self.columns if names is None else names)
        for name in names:
            if name not in self.columns:
                raise KeyError(name)
        decoded = self._raw.decode_many(self._block, self._index, names)
        return {name: _make_column(name, *d) for name, d in zip(names, decoded)}

    def __getitem__(self, name: str) -> np.ndarray:
        return self.column(name).values

    def __contains__(self, name: object) -> bool:
        return name in self.columns

    def __len__(self) -> int:
        return self.row_count

    def __iter__(self) -> Iterator[str]:
        return iter(self.columns)

    def to_dict(self) -> dict[str, np.ndarray]:
        """All columns as ``{name: numpy array}``, without masks."""
        return {name: c.values for name, c in self.decode_columns().items()}

    def to_pandas(self) -> pandas.DataFrame:
        """All columns as a pandas DataFrame, with ``.`` and ``?`` as missing values.

        Masked values become ``NaN`` in float columns, ``<NA>`` in integer
        columns (pandas ``Int64``), and ``None`` in text columns.
        """
        import pandas as pd

        data = {}
        for name, column in self.decode_columns().items():
            values = column.values
            if column.mask is None or not column.mask.any():
                data[name] = values
                continue
            missing = column.mask != MASK_PRESENT
            if values.dtype == np.int64:
                data[name] = pd.arrays.IntegerArray(values.copy(), missing)
            elif values.dtype == np.float64:
                data[name] = np.where(missing, np.nan, values)
            else:
                filled = values.copy()
                filled[missing] = None
                data[name] = filled
        return pd.DataFrame(data)

    def __repr__(self) -> str:
        return (
            f"<open_bcif.Category {self.name!r} rows={self.row_count} "
            f"columns={len(self.columns)}>"
        )


def _make_column(name: str, kind: str, values: Any, mask: bytes | None) -> Column:
    """Build a Column from the extension's ``(kind, values, mask)`` tuple."""
    if kind == "int":
        array = np.frombuffer(values, dtype=np.int64)
    elif kind == "float":
        array = np.frombuffer(values, dtype=np.float64)
    else:
        # Strings arrive as BinaryCIF's table of distinct values plus row indices.
        strings, indices = values
        table = np.empty(len(strings), dtype=object)
        table[:] = strings
        array = table[np.frombuffer(indices, dtype=np.uint32)]
    mask_array = None if mask is None else np.frombuffer(mask, dtype=np.uint8)
    return Column(name, array, mask_array)


class Column:
    """A decoded column with its values and optional mask."""

    def __init__(self, name: str, values: np.ndarray, mask: np.ndarray | None) -> None:
        self.name = name
        #: Decoded values (``int64``, ``float64``, or ``object`` array of ``str``).
        self.values = values
        #: ``uint8`` array with one of the ``MASK_*`` constants per row, or ``None``
        #: if every value is present.
        self.mask = mask

    @property
    def present(self) -> np.ndarray:
        """Boolean array: True where the value is present (not ``.`` or ``?``)."""
        if self.mask is None:
            return np.ones(len(self.values), dtype=bool)
        return self.mask == MASK_PRESENT

    def to_list(self) -> list[Any]:
        """Values as a Python list, with ``None`` for ``.`` and ``?``."""
        values = self.values.tolist()
        if self.mask is None:
            return values
        return [v if m == MASK_PRESENT else None for v, m in zip(values, self.mask)]

    def __len__(self) -> int:
        return len(self.values)

    def __repr__(self) -> str:
        return f"<open_bcif.Column {self.name!r} dtype={self.values.dtype} len={len(self)}>"
