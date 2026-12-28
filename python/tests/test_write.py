import gzip
import io
from pathlib import Path

import numpy as np
import pytest

import open_bcif
from open_bcif import MASK_NOT_APPLICABLE, MASK_PRESENT, MASK_UNKNOWN, Column

DATA = Path(__file__).resolve().parents[2] / "tests" / "data"
RCSB = DATA / "1crn.bcif"
PDBE = DATA / "1crn_pdbe.bcif"


def round_trip(categories, header="TEST"):
    return open_bcif.read(open_bcif.encode(categories, header=header))


def test_numpy_columns_round_trip():
    ids = np.arange(1, 1001)
    x = np.round(np.random.default_rng(0).normal(size=1000) * 50, 3)
    names = np.array(["CA", "N", "C", "O"] * 250)
    f = round_trip({"atom_site": {"id": ids, "Cartn_x": x, "label_atom_id": names}})
    assert f.block.header == "TEST"
    atoms = f.block["atom_site"]
    assert atoms.columns == ["id", "Cartn_x", "label_atom_id"]
    np.testing.assert_array_equal(atoms["id"], ids)
    assert atoms["id"].dtype == np.int64
    np.testing.assert_array_equal(atoms["Cartn_x"], x)  # exact, not approximate
    assert list(atoms["label_atom_id"]) == list(names)


def test_lists_and_none_become_missing():
    f = round_trip(
        {"c": {"i": [1, None, 3], "x": [1.5, None, 2], "s": ["a", None, "b"], "e": [None, None, None]}}
    )
    c = f.block["c"]
    assert c.column("i").to_list() == [1, None, 3]
    assert c["i"].dtype == np.int64
    assert c.column("x").to_list() == [1.5, None, 2.0]
    assert c.column("s").to_list() == ["a", None, "b"]
    assert c.column("e").to_list() == [None, None, None]
    np.testing.assert_array_equal(c.column("s").mask, [MASK_PRESENT, MASK_UNKNOWN, MASK_PRESENT])


def test_nan_in_numpy_floats_is_a_value():
    c = round_trip({"c": {"x": np.array([1.0, np.nan])}}).block["c"]
    assert c.column("x").mask is None
    assert np.isnan(c["x"][1])


def test_column_masks_are_kept():
    mask = np.array([MASK_PRESENT, MASK_NOT_APPLICABLE, MASK_UNKNOWN], dtype=np.uint8)
    values = Column("v", np.array(["a", "ignored", "also ignored"], dtype=object), mask)
    c = round_trip({"c": {"v": values}}).block["c"]
    np.testing.assert_array_equal(c.column("v").mask, mask)
    assert c.column("v").to_list() == ["a", None, None]


def test_read_columns_write_back_unchanged():
    atoms = open_bcif.read(RCSB).block["atom_site"]
    columns = atoms.decode_columns()
    c = round_trip({"atom_site": columns}).block["atom_site"]
    for name, original in columns.items():
        again = c.column(name)
        np.testing.assert_array_equal(again.present, original.present, err_msg=name)
        np.testing.assert_array_equal(
            again.values[again.present], original.values[original.present], err_msg=name
        )


def test_whole_file_is_copied():
    original = open_bcif.read(PDBE)
    copy = open_bcif.read(open_bcif.encode(original))
    assert [b.header for b in copy] == [b.header for b in original]
    assert copy.block.categories == original.block.categories
    for category in original.block:
        again = copy.block[category.name]
        assert again.row_count == category.row_count
        for name in category.columns:
            a, b = category.column(name), again.column(name)
            assert a.to_list() == b.to_list(), (category.name, name)


def test_block_and_category_selection():
    f = open_bcif.read(RCSB)
    renamed = open_bcif.read(open_bcif.encode(f.block, header="RENAMED"))
    assert renamed.block.header == "RENAMED"
    subset = round_trip({"atoms": f.block["atom_site"], "entity": f.block["entity"]}, header="1CRN")
    assert subset.block.categories == ["atoms", "entity"]
    np.testing.assert_array_equal(subset.block["atoms"]["Cartn_x"], f.block["atom_site"]["Cartn_x"])


def test_pandas_round_trip():
    pd = pytest.importorskip("pandas")
    df = open_bcif.read(RCSB).block["atom_site"].to_pandas()
    again = round_trip({"atom_site": df}).block["atom_site"].to_pandas()
    pd.testing.assert_frame_equal(again, df)


def test_pandas_dtypes():
    pd = pytest.importorskip("pandas")
    df = pd.DataFrame(
        {
            "i": pd.array([1, None, 3], dtype="Int64"),
            "f": [1.5, np.nan, 3.0],
            "s": pd.array(["a", None, "c"], dtype="string"),
            "cat": pd.Categorical(["x", "y", "x"]),
            "b": [True, False, True],
            "u8": np.array([1, 2, 255], dtype=np.uint8),
        }
    )
    c = round_trip({"t": df}).block["t"]
    assert c.column("i").to_list() == [1, None, 3]
    assert c.column("f").to_list() == [1.5, None, 3.0]
    assert c.column("s").to_list() == ["a", None, "c"]
    assert c.column("cat").to_list() == ["x", "y", "x"]
    assert c.column("b").to_list() == [1, 0, 1]
    assert c.column("u8").to_list() == [1, 2, 255]


def test_write_to_path_gzip_and_file(tmp_path):
    data = {"c": {"v": [1, 2, 3]}}
    plain, packed = tmp_path / "out.bcif", tmp_path / "out.bcif.gz"
    open_bcif.write(plain, data, header="H")
    open_bcif.write(str(packed), data, header="H")
    assert gzip.decompress(packed.read_bytes()) == plain.read_bytes()
    assert list(open_bcif.read(packed).block["c"]["v"]) == [1, 2, 3]
    buffer = io.BytesIO()
    open_bcif.write(buffer, data, header="H")
    assert buffer.getvalue() == plain.read_bytes()


def test_header_rules():
    with pytest.raises(TypeError, match="header"):
        open_bcif.encode({"c": {"v": [1]}})
    with pytest.raises(TypeError, match="header"):
        open_bcif.encode(open_bcif.read(RCSB), header="X")
    with pytest.raises(TypeError):
        open_bcif.encode([1, 2, 3], header="X")


@pytest.mark.parametrize(
    "table, error, match",
    [
        ({"a": [1, 2], "b": [1]}, ValueError, "rows"),
        ({}, ValueError, "no columns"),
        ({"a": np.zeros((2, 2))}, ValueError, "one-dimensional"),
        ({"a": ["x", 1]}, TypeError, "mixes"),
        ({"a": np.array(["2020-01-01"], dtype="datetime64[D]")}, TypeError, "dtype"),
        ({"a": [2**40]}, ValueError, "int32"),
        ({"a": Column("a", np.array([1, 2]), np.array([0, 7], dtype=np.uint8))}, ValueError, "mask"),
        ({"a": Column("a", np.array([1, 2]), np.array([0], dtype=np.uint8))}, ValueError, "mask"),
        ("not a table", TypeError, "Category, DataFrame"),
    ],
)
def test_invalid_input(table, error, match):
    with pytest.raises(error, match=match):
        open_bcif.encode({"c": table}, header="X")


@pytest.mark.parametrize("dtype", ["uint64", "UInt64"])
def test_large_unsigned_series_is_rejected(dtype):
    # These used to wrap around to negative numbers.
    pd = pytest.importorskip("pandas")
    for value in (2**63, 2**64 - 1):
        with pytest.raises(ValueError, match="too large"):
            open_bcif.encode({"c": {"v": pd.Series([value, 3], dtype=dtype)}}, header="X")


def test_unsigned_series_in_range_round_trips():
    pd = pytest.importorskip("pandas")
    table = {
        "plain": pd.Series([0, 7, 2**32 - 1], dtype="uint64"),
        "nullable": pd.Series([0, None, 2**32 - 1], dtype="UInt64"),
    }
    category = open_bcif.read(open_bcif.encode({"c": table}, header="X")).block["c"]
    assert category.column("plain").to_list() == [0, 7, 2**32 - 1]
    assert category.column("nullable").to_list() == [0, None, 2**32 - 1]


def test_masked_arrays_keep_their_mask():
    objects = np.ma.array(["x", "y", "z"], dtype=object, mask=[False, True, False])
    table = {
        # Hidden values must not matter, even if BinaryCIF can't store them.
        "i": np.ma.array([1, 2**40, 3], mask=[False, True, False]),
        "u": np.ma.array([1, 2**64 - 1, 3], dtype=np.uint64, mask=[False, True, False]),
        "f": np.ma.array([1.5, 2.5, 3.5], mask=[False, True, False]),
        "s": np.ma.array(["a", "b", "c"], mask=[False, True, False]),
        "o": objects,
        "none_masked": np.ma.array([1, 2, 3]),
        "column": Column(
            "column",
            np.ma.array([1, 2, 3], mask=[False, True, True]),
            np.array([MASK_PRESENT, MASK_NOT_APPLICABLE, MASK_PRESENT], dtype=np.uint8),
        ),
    }
    category = open_bcif.read(open_bcif.encode({"c": table}, header="X")).block["c"]
    assert category.column("i").to_list() == [1, None, 3]
    assert category.column("i").mask.tolist() == [MASK_PRESENT, MASK_UNKNOWN, MASK_PRESENT]
    assert category.column("u").to_list() == [1, None, 3]
    assert category.column("f").to_list() == [1.5, None, 3.5]
    assert category.column("s").to_list() == ["a", None, "c"]
    assert category.column("o").to_list() == ["x", None, "z"]
    assert category.column("none_masked").mask is None
    assert category.column("column").mask.tolist() == [
        MASK_PRESENT,
        MASK_NOT_APPLICABLE,
        MASK_UNKNOWN,
    ]
    assert objects.data.tolist() == ["x", "y", "z"]  # the caller's array is untouched


def test_duplicate_category_names_are_rejected():
    with pytest.raises(ValueError, match="twice"):
        open_bcif.encode({"a": {"x": [1]}, "_a": {"x": [2]}}, header="X")
