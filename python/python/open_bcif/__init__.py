"""Fast BinaryCIF reader for Python, backed by the open-bcif Rust library.

>>> import open_bcif
>>> f = open_bcif.read("1crn.bcif")
>>> atoms = f.block["atom_site"]
>>> atoms["Cartn_x"][:3]
array([17.047, 16.967, 15.685])
>>> open_bcif.write("ca_only.bcif", {"atom_site": {"Cartn_x": atoms["Cartn_x"]}}, header="1CRN")
"""

from __future__ import annotations

import gzip
import json
import numbers
import os
import re
import sys
import tempfile
from collections.abc import Mapping
from typing import TYPE_CHECKING, Any, BinaryIO, Iterable, Iterator, Union

import numpy as np

from . import _core

if TYPE_CHECKING:
    import pandas
    from biotite.structure import AtomArray, AtomArrayStack

__all__ = [
    "read",
    "read_cif",
    "fetch",
    "write",
    "encode",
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


def read(
    source: Source,
    categories: Iterable[str] | None = None,
    *,
    max_rows: int | None = None,
    max_bytes: int | None = None,
) -> File:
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
    max_rows
        If given, raise ``ValueError`` for a file with a category of more than
        this many rows. Run-length encoding can describe billions of rows in a
        few bytes, so set a limit when reading files you did not make, such as
        uploads; over-limit files fail before anything is decoded.
    max_bytes
        If given, raise ``ValueError`` for input of more than this many bytes,
        before or after decompression. A small gzip file can expand a
        thousandfold; reading stops as soon as the limit is passed.

    Raises
    ------
    OSError
        If the file cannot be opened.
    ValueError
        If the data is not valid BinaryCIF.
    """
    names = None if categories is None else [str(c) for c in categories]
    if isinstance(source, (bytes, bytearray, memoryview)):
        raw = _core.read_bytes(bytes(source), names, max_rows, max_bytes)
    elif hasattr(source, "read"):
        raw = _core.read_bytes(_read_stream(source, max_bytes), names, max_rows, max_bytes)
    else:
        raw = _core.read_path(os.fspath(source), names, max_rows, max_bytes)
    return File(raw)


def _read_stream(source: BinaryIO, max_bytes: int | None) -> bytes:
    """The rest of a file object, or just enough of it to be over ``max_bytes``."""
    if max_bytes is None:
        return source.read()
    chunks = []
    size = 0
    while size <= max_bytes:
        # In pieces, as some file objects reserve memory for the size asked for.
        chunk = source.read(min(max_bytes + 1 - size, 1 << 20))
        if not chunk:
            break
        chunks.append(chunk)
        size += len(chunk)
    return b"".join(chunks)


def read_cif(
    source: Source,
    categories: Iterable[str] | None = None,
    *,
    max_rows: int | None = None,
    max_bytes: int | None = None,
) -> File:
    """Read a text mmCIF file, such as the ``.cif`` files the PDB distributes.

    The result is the same kind of :class:`File` that :func:`read` returns, so
    columns decode to numpy arrays and :func:`write` saves it as BinaryCIF.
    Columns are typed by the PDBx/mmCIF dictionary, as in the PDB's own
    BinaryCIF files: ``int`` and ``float`` items become ``int64`` and
    ``float64`` arrays, everything else text. A numeric column holding a value
    that isn't a number is kept as text, so nothing is lost. An unquoted ``.``
    or ``?`` is a missing value; a quoted ``'.'`` is the string ``"."``.

    Parameters
    ----------
    source
        A path, the file's bytes, or a binary file-like object. Gzip-compressed
        input (``.cif.gz``) is detected automatically.
    categories
        If given, keep only these categories (for example ``["atom_site"]``).
        Others are skipped, which is faster. The leading underscore is optional.
    max_rows
        If given, raise ``ValueError`` for a file with a category of more than
        this many rows.
    max_bytes
        If given, raise ``ValueError`` for input of more than this many bytes,
        before or after decompression. A small gzip file can expand a
        thousandfold; reading stops as soon as the limit is passed.

    Raises
    ------
    OSError
        If the file cannot be opened.
    ValueError
        If the data is not valid mmCIF.
    """
    names = None if categories is None else [str(c) for c in categories]
    if isinstance(source, (bytes, bytearray, memoryview)):
        raw = _core.read_cif_bytes(bytes(source), names, max_rows, max_bytes)
    elif hasattr(source, "read"):
        raw = _core.read_cif_bytes(_read_stream(source, max_bytes), names, max_rows, max_bytes)
    else:
        raw = _core.read_cif_path(os.fspath(source), names, max_rows, max_bytes)
    return File(raw)


#: Where :func:`fetch` downloads entries from.
_FETCH_URL = "https://models.rcsb.org/{}.bcif.gz"

#: ``4hhb`` or the extended form ``pdb_00004hhb``.
_PDB_ID = re.compile(r"[0-9][a-z0-9]{3}|pdb_[a-z0-9]{8}")

#: Where :func:`fetch` asks for the current version of an AlphaFold DB model.
_ALPHAFOLD_URL = "https://alphafold.ebi.ac.uk/api/prediction/{}"

#: A UniProt accession, with an isoform number or not (``P69905``, ``P04637-2``),
#: or the AlphaFold DB ID made from it (``AF-P69905-F1``). Accessions start with a
#: letter and PDB IDs with a digit or ``pdb_``, so an ID can't be both.
_UNIPROT = r"(?:[OPQ][0-9][A-Z0-9]{3}[0-9]|[A-NR-Z][0-9](?:[A-Z][A-Z0-9]{2}[0-9]){1,2})(?:-[0-9]+)?"
_ALPHAFOLD_ID = re.compile(rf"({_UNIPROT})|AF-{_UNIPROT}-F[0-9]+")


def fetch(
    pdb_id: str,
    categories: Iterable[str] | None = None,
    *,
    cache_dir: str | os.PathLike[str] | None = None,
    max_rows: int | None = None,
    max_bytes: int | None = None,
    timeout: float = 60,
) -> File:
    """Download a PDB entry or an AlphaFold DB model by its ID, and read it.

    >>> atoms = open_bcif.fetch("4hhb").block["atom_site"]
    >>> model = open_bcif.fetch("P69905").block["atom_site"]
    >>> plddt = model["B_iso_or_equiv"]

    PDB entries come from RCSB PDB as BinaryCIF. AlphaFold models come from
    AlphaFold DB, in their latest version, as text mmCIF: its BinaryCIF files
    store coordinates and pLDDT as text rather than numbers.

    Parameters
    ----------
    pdb_id
        A PDB ID such as ``"4hhb"``, or in the extended form ``"pdb_00004hhb"``.
        Or, for an AlphaFold model, a UniProt accession such as ``"P69905"``
        (``"P04637-2"`` for an isoform) or an AlphaFold DB ID such as
        ``"AF-P69905-F1"``. Upper and lower case are the same.
    categories
        If given, keep only these categories, as in :func:`read`. The whole
        entry is still downloaded (and cached).
    cache_dir
        If given, a folder to keep downloaded files in (created if needed). An
        entry already there is read without a download, so delete its file to
        get a newer revision. By default nothing is saved.
    max_rows, max_bytes
        Limits on what to accept, as in :func:`read`.
    timeout
        Seconds to wait for the server before giving up.

    Raises
    ------
    ValueError
        If ``pdb_id`` is not one of these IDs, or the file is over a limit.
    FileNotFoundError
        If RCSB PDB or AlphaFold DB has no such entry.
    OSError
        If the download fails.
    """
    entry = str(pdb_id).strip().lower()
    alphafold = _ALPHAFOLD_ID.fullmatch(entry.upper())
    if alphafold:
        entry = f"AF-{alphafold[1]}-F1" if alphafold[1] else alphafold[0]
        reader, name = read_cif, f"{entry}.cif.gz"
    elif _PDB_ID.fullmatch(entry):
        reader, name = read, f"{entry}.bcif.gz"
    else:
        raise ValueError(
            f"{pdb_id!r} is not a PDB ID such as '4hhb' or 'pdb_00004hhb', "
            "or a UniProt accession such as 'P69905'"
        )
    path = None if cache_dir is None else os.path.join(os.fspath(cache_dir), name)
    if path is not None and os.path.exists(path):
        return reader(path, categories, max_rows=max_rows, max_bytes=max_bytes)
    if alphafold:
        url, source = _alphafold_file(entry, timeout), "AlphaFold DB"
    else:
        url, source = _FETCH_URL.format(entry), "RCSB PDB"
    data = _download(url, entry, source, max_bytes, timeout)
    file = reader(data, categories, max_rows=max_rows, max_bytes=max_bytes)
    # Only save what could be read, so a broken download is not kept.
    if path is not None:
        # AlphaFold DB, or a proxy on the way, may send the file uncompressed.
        _save(path, data if data.startswith(b"\x1f\x8b") else gzip.compress(data))
    return file


def _alphafold_file(entry: str, timeout: float) -> str:
    """The URL of a model's text mmCIF file, which has the version in its name."""
    url = _ALPHAFOLD_URL.format(entry)
    answer = _download(url, entry, "AlphaFold DB", None, timeout)
    try:
        if answer.startswith(b"\x1f\x8b"):
            answer = gzip.decompress(answer)
        found = next(model["cifUrl"] for model in json.loads(answer) if model["entryId"] == entry)
        if not found.startswith(("https://", "http://")):
            raise ValueError(f"not a web address: {found!r}")
    except (ValueError, LookupError, TypeError, AttributeError, StopIteration, EOFError) as error:
        raise OSError(f"Unexpected answer from AlphaFold DB ({url}): {error!r}") from error
    return found


def _download(url: str, entry: str, source: str, max_bytes: int | None, timeout: float) -> bytes:
    # Imported here because they are slow to import and only fetch() needs them.
    import http.client
    import urllib.error
    import urllib.request

    headers = {"User-Agent": f"open-bcif/{__version__}", "Accept-Encoding": "gzip"}
    request = urllib.request.Request(url, headers=headers)
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            data = _read_stream(response, max_bytes)
            # Reading in pieces doesn't report a dropped connection, and text cut
            # short can still be valid mmCIF.
            if response.length and (max_bytes is None or len(data) <= max_bytes):
                raise OSError(f"Download of {url} failed: the connection was dropped")
            return data
    except urllib.error.HTTPError as error:
        if error.code == 404:
            raise FileNotFoundError(f"{source} has no entry {entry!r} ({url})") from None
        raise
    except http.client.HTTPException as error:
        raise OSError(f"Download of {url} failed: {error!r}") from error


def _save(path: str, data: bytes) -> None:
    """Write a file in one step, so another process never sees part of it."""
    folder = os.path.dirname(path) or "."
    os.makedirs(folder, exist_ok=True)
    handle, temporary = tempfile.mkstemp(dir=folder, prefix=".download-")
    try:
        with os.fdopen(handle, "wb") as f:
            f.write(data)
        os.replace(temporary, path)
    except BaseException:
        os.unlink(temporary)
        raise


Data = Union["File", "Block", Mapping[str, Any]]


def write(target: Union[str, "os.PathLike[str]", BinaryIO], data: Data, *, header: str | None = None) -> None:
    """Write BinaryCIF to a path or a binary file object.

    A path ending in ``.gz`` is gzip-compressed (``read()`` detects this
    automatically). See :func:`encode` for what ``data`` and ``header`` can be.

    Raises
    ------
    TypeError
        If ``data`` or a column has an unsupported type.
    ValueError
        If the data can't be stored as BinaryCIF (for example, columns of
        different lengths, or integers outside the int32/uint32 range).
    """
    content = encode(data, header=header)
    if hasattr(target, "write"):
        target.write(content)  # type: ignore[union-attr]
        return
    path = os.fspath(target)  # type: ignore[arg-type]
    if os.fsdecode(path).endswith(".gz"):
        content = gzip.compress(content, compresslevel=6)
    with open(path, "wb") as f:
        f.write(content)


def encode(data: Data, *, header: str | None = None) -> bytes:
    """Encode data as BinaryCIF bytes.

    Each column gets a compact, lossless encoding chosen automatically: reading
    the result gives back exactly the values written.

    Parameters
    ----------
    data
        One of:

        - a :class:`File` or :class:`Block` from :func:`read`, to write all of
          its blocks, or that block;
        - a mapping ``{category_name: table}``, written as one data block named
          ``header``.

        A table is a :class:`Category` from :func:`read` (copied without
        decoding), a pandas ``DataFrame``, or a mapping ``{column_name: values}``
        where values are a numpy array, list, pandas ``Series``, or
        :class:`Column`.
    header
        The data block's name (``data_1CRN`` in text CIF has header ``1CRN``).
        Required for a mapping, optional for a :class:`Block` (to rename it),
        and not allowed for a :class:`File`.

    Notes
    -----
    Integer columns must fit in int32 or uint32. Floats are stored exactly.
    Missing values (``.`` or ``?`` in CIF) come from a :class:`Column`'s mask,
    from pandas missing values, from masked entries of numpy masked arrays, and
    from ``None`` in lists or object arrays; all but the first are written as
    ``?``. ``NaN`` in a numpy float array is
    stored as a value, not as missing.
    """
    writer = _core.Writer()
    if isinstance(data, File):
        if header is not None:
            raise TypeError("header= can't be used when writing a File (each block keeps its own)")
        for block in data:
            _add_block(writer, block.header, block)
    elif isinstance(data, Block):
        _add_block(writer, data.header if header is None else header, data)
    elif isinstance(data, Mapping):
        if header is None:
            raise TypeError(
                "header= is required when writing a mapping of categories; it names the "
                "data block (data_1CRN in text CIF has header '1CRN')"
            )
        _add_block(writer, header, data)
    else:
        raise TypeError(
            f"expected a File, Block, or mapping of categories, got {type(data).__name__}"
        )
    return writer.finish()


def _add_block(writer: Any, header: str, categories: Block | Mapping[str, Any]) -> None:
    writer.add_block(str(header))
    if isinstance(categories, Block):
        items: Iterable[tuple[str, Any]] = ((c.name, c) for c in categories)
    else:
        items = categories.items()
    seen = set()
    for name, table in items:
        name = _strip(str(name))
        if name in seen:
            raise ValueError(f"category {name!r} is given twice (the leading underscore is optional)")
        seen.add(name)
        _add_category(writer, name, table)


def _add_category(writer: Any, name: str, table: Any) -> None:
    if isinstance(table, Category):
        writer.copy_category(name, table._raw, table._block, table._index)
        return
    if _is_pandas(table, "DataFrame"):
        if table.columns.has_duplicates:
            raise ValueError(f"category {name!r}: DataFrame has duplicate column names")
        columns: Mapping[Any, Any] = {c: table[c] for c in table.columns}
    elif isinstance(table, Mapping):
        columns = table
    else:
        raise TypeError(
            f"category {name!r}: expected a Category, DataFrame, or mapping of columns, "
            f"got {type(table).__name__}"
        )
    if not columns:
        raise ValueError(f"category {name!r} has no columns")
    specs = []
    rows = None
    for column_name, values in columns.items():
        spec = _column_spec(str(column_name), values)
        if rows is None:
            rows, first = spec[-1], str(column_name)
        elif spec[-1] != rows:
            raise ValueError(
                f"category {name!r}: column {str(column_name)!r} has {spec[-1]} rows, "
                f"but {first!r} has {rows}"
            )
        specs.append(spec[:-1])
    writer.add_category(_strip(name), specs)


def _is_pandas(value: Any, cls: str) -> bool:
    pd = sys.modules.get("pandas")
    return pd is not None and isinstance(value, getattr(pd, cls))


def _missing_mask(missing: np.ndarray) -> np.ndarray | None:
    if not missing.any():
        return None
    return np.where(missing, MASK_UNKNOWN, MASK_PRESENT).astype(np.uint8)


def _fill_masked(array: np.ma.MaskedArray) -> tuple[np.ndarray, np.ndarray | None]:
    """A masked array's values, with hidden ones blanked, and its mask."""
    missing = np.ma.getmaskarray(array)
    values = np.array(array.data)  # a copy: the caller's array must not change
    values[missing] = None if values.dtype == object else np.zeros((), values.dtype)
    return values, _missing_mask(missing)


def _column_spec(name: str, value: Any) -> tuple[str, str, Any, bytes | None, int]:
    """``(name, kind, payload, mask, rows)`` for the extension's ``add_category``."""
    mask: np.ndarray | None = None
    if isinstance(value, Column):
        if isinstance(value.values, np.ma.MaskedArray):
            values, mask = _fill_masked(value.values)
        else:
            values = np.asarray(value.values)
        if value.mask is not None:
            own = np.asarray(value.mask, dtype=np.uint8)
            # The column's own mask wins, as it can tell "." from "?".
            if mask is None or own.shape != mask.shape:
                mask = own
            else:
                mask = np.where(own == MASK_PRESENT, mask, own)
    elif isinstance(value, np.ma.MaskedArray):
        values, mask = _fill_masked(value)
    elif _is_pandas(value, "Series"):
        mask = _missing_mask(value.isna().to_numpy(dtype=bool))
        kind = value.dtype.kind
        if kind == "u":
            # Not int64: values over its maximum would wrap around. Checked below.
            values = value.to_numpy(dtype=np.uint64, na_value=0)
        elif kind in "bi":
            values = value.to_numpy(dtype=np.int64, na_value=0)
        elif kind == "f":
            values = value.to_numpy(dtype=np.float64, na_value=0.0)
        else:
            values = value.to_numpy(dtype=object, na_value=None)
    elif isinstance(value, (list, tuple)):
        # Typed by their items below: np.asarray would silently turn ["x", 1] into
        # strings.
        values = np.array(value, dtype=object)
    else:
        values = np.asarray(value)

    if values.ndim != 1:
        raise ValueError(f"column {name!r} must be one-dimensional, got shape {values.shape}")
    if mask is not None and len(mask) != len(values):
        raise ValueError(f"column {name!r} has {len(values)} rows but its mask has {len(mask)}")
    if values.dtype == object:
        values, mask = _from_objects(name, values, mask)

    kind = values.dtype.kind
    if kind in "biu":
        if kind == "u" and values.size and values.max() > np.iinfo(np.int64).max:
            raise ValueError(f"column {name!r} has integers too large for BinaryCIF")
        payload: Any = np.ascontiguousarray(values, dtype=np.int64).tobytes()
        kind_name = "int"
    elif kind == "f":
        payload = np.ascontiguousarray(values, dtype=np.float64).tobytes()
        kind_name = "float"
    elif kind in "UO":
        payload = values.tolist()
        kind_name = "str"
    else:
        raise TypeError(f"column {name!r}: unsupported dtype {values.dtype}")
    mask_bytes = None if mask is None else mask.tobytes()
    return name, kind_name, payload, mask_bytes, len(values)


def _from_objects(
    name: str, values: np.ndarray, mask: np.ndarray | None
) -> tuple[np.ndarray, np.ndarray | None]:
    """Type an object array by its non-``None`` items; ``None`` becomes missing."""
    items = values.tolist()
    if _core.is_text(items):
        # The common case, checked in Rust, which also marks None rows missing.
        return values, mask
    missing = np.fromiter((v is None for v in items), dtype=bool, count=len(items))
    if missing.any():
        if mask is None:
            mask = np.full(len(items), MASK_PRESENT, dtype=np.uint8)
        else:
            mask = mask.copy()
        mask[missing & (mask == MASK_PRESENT)] = MASK_UNKNOWN
    present = [v for v in items if v is not None]
    if all(isinstance(v, str) for v in present):
        typed = np.empty(len(items), dtype=object)
        typed[:] = ["" if v is None else v for v in items]
        return typed, mask
    if all(isinstance(v, numbers.Integral) for v in present):
        return np.array([0 if v is None else v for v in items], dtype=np.int64), mask
    if all(isinstance(v, numbers.Real) for v in present):
        return np.array([0.0 if v is None else v for v in items], dtype=np.float64), mask
    kinds = sorted({type(v).__name__ for v in present})
    raise TypeError(
        f"column {name!r} mixes value types ({', '.join(kinds)}); convert it to one type first"
    )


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

    def to_biotite(
        self,
        model: int | None = 1,
        *,
        altloc: str = "first",
        extra_fields: Iterable[str] | None = None,
        use_author_fields: bool = False,
        include_bonds: bool = False,
    ) -> AtomArray | AtomArrayStack:
        """The atoms as a biotite structure. Needs ``open-bcif[biotite]``.

        >>> atoms = open_bcif.fetch("4hhb").block.to_biotite()

        The columns are passed to biotite's own ``get_structure()``, so the result is
        what biotite reads from the same file.

        Parameters
        ----------
        model
            The model to return as an ``AtomArray``: 1 for the first, -1 for the
            last. ``None`` returns every model as an ``AtomArrayStack``, which
            needs all models to have the same atoms.
        altloc
            Which alternate locations to keep in each residue: ``"first"``,
            ``"occupancy"`` (the highest), or ``"all"``.
        extra_fields
            More annotations to add, such as ``"b_factor"``, ``"occupancy"``,
            ``"charge"``, ``"atom_id"``, or any ``atom_site`` column.
        use_author_fields
            Use the authors' chain IDs and residue numbers (``auth_*``), as in PDB
            files, instead of the ``label_*`` ones.
        include_bonds
            Add a ``BondList``.
        """
        from biotite.structure.io import pdbx

        if "atom_site" not in self:
            raise ValueError(f"block {self.header!r} has no atom_site category")
        # The only categories get_structure() uses.
        names = ["atom_site", "cell"]
        if include_bonds:
            names += ["chem_comp_bond", "struct_conn"]
        block = pdbx.BinaryCIFBlock()
        for name in names:
            if name in self and len(self[name]):
                # Assigned one by one: biotite 1.0 needs that to find them by name.
                block[name] = pdbx.BinaryCIFCategory(
                    {
                        column: pdbx.BinaryCIFColumn(values, mask)
                        for column, (values, mask) in self[name]._fixed_width_columns().items()
                    }
                )
        return pdbx.get_structure(
            block,
            model=model,
            altloc=altloc,
            extra_fields=None if extra_fields is None else list(extra_fields),
            use_author_fields=use_author_fields,
            include_bonds=include_bonds,
        )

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

    def _fixed_width_columns(self) -> dict[str, tuple[np.ndarray, np.ndarray | None]]:
        """``{name: (values, mask)}``, with text as numpy ``<U`` arrays, not objects."""
        decoded = self._raw.decode_many(self._block, self._index, self.columns)
        return {
            name: _make_arrays(*column, text_dtype=str)
            for name, column in zip(self.columns, decoded)
        }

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
    return Column(name, *_make_arrays(kind, values, mask, text_dtype=object))


def _make_arrays(
    kind: str, values: Any, mask: bytes | None, text_dtype: type
) -> tuple[np.ndarray, np.ndarray | None]:
    """The ``(values, mask)`` arrays of a decoded column, with text as ``text_dtype``."""
    if kind == "int":
        array = np.frombuffer(values, dtype=np.int64)
    elif kind == "float":
        array = np.frombuffer(values, dtype=np.float64)
    else:
        # Strings arrive as BinaryCIF's table of distinct values plus row indices.
        strings, indices = values
        table = np.array(strings, dtype=text_dtype)
        array = table[np.frombuffer(indices, dtype=np.uint32)]
    mask_array = None if mask is None else np.frombuffer(mask, dtype=np.uint8)
    return array, mask_array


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
