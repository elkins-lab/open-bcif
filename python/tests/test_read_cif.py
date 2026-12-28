import gzip
import io
from pathlib import Path

import numpy as np
import pytest

import open_bcif
from open_bcif import MASK_NOT_APPLICABLE, MASK_UNKNOWN

DATA = Path(__file__).resolve().parents[2] / "tests" / "data"
TEXT = DATA / "1crn.cif"  # RCSB's text file for the same entry as RCSB
RCSB = DATA / "1crn.bcif"


@pytest.fixture(scope="module")
def crn():
    return open_bcif.read_cif(TEXT)


def test_same_as_rcsb_binary_cif(crn):
    rcsb = open_bcif.read(RCSB)
    assert crn.block.header == rcsb.block.header
    assert crn.block.categories == rcsb.block.categories
    for category in rcsb.block:
        ours = crn.block[category.name]
        assert ours.columns == category.columns
        for name in category.columns:
            a, b = ours.column(name), category.column(name)
            assert a.values.dtype == b.values.dtype, (category.name, name)
            np.testing.assert_array_equal(a.present, b.present, err_msg=f"{category.name}.{name}")
            np.testing.assert_array_equal(
                a.values[a.present], b.values[b.present], err_msg=f"{category.name}.{name}"
            )


def test_typed_columns(crn):
    atoms = crn.block["atom_site"]
    assert atoms["Cartn_x"].dtype == np.float64
    assert atoms["Cartn_x"][0] == 17.047
    assert atoms["id"].dtype == np.int64
    assert atoms["label_entity_id"].dtype == object  # "code" in the dictionary


def test_sources_and_gzip(tmp_path):
    data = TEXT.read_bytes()
    packed = tmp_path / "1crn.cif.gz"
    packed.write_bytes(gzip.compress(data))
    for source in (TEXT, str(TEXT), data, io.BytesIO(data), packed):
        f = open_bcif.read_cif(source)
        assert f.block["atom_site"].row_count == 327


def test_category_filter():
    f = open_bcif.read_cif(TEXT, categories=["_atom_site", "entity"])
    assert f.block.categories == ["entity", "atom_site"]


def test_missing_values_and_quoted_dots():
    text = b"""data_T
loop_
_atom_site.id
_atom_site.label_alt_id
_atom_site.pdbx_formal_charge
_atom_site.auth_atom_id
1 . ? '.'
2 A 1 CA
"""
    c = open_bcif.read_cif(text).block["atom_site"]
    assert c.column("label_alt_id").mask.tolist() == [MASK_NOT_APPLICABLE, 0]
    assert c.column("pdbx_formal_charge").mask.tolist() == [MASK_UNKNOWN, 0]
    assert c.column("pdbx_formal_charge").to_list() == [None, 1]
    assert c.column("auth_atom_id").to_list() == [".", "CA"]  # quoted: a value


def test_write_as_binary_cif(tmp_path, crn):
    out = tmp_path / "1crn.bcif"
    open_bcif.write(out, crn)
    again = open_bcif.read(out)
    np.testing.assert_array_equal(again.block["atom_site"]["Cartn_x"], crn.block["atom_site"]["Cartn_x"])
    assert out.stat().st_size < RCSB.stat().st_size


def test_errors(tmp_path):
    with pytest.raises(OSError):
        open_bcif.read_cif(tmp_path / "missing.cif")
    with pytest.raises(ValueError, match="no data_ block"):
        open_bcif.read_cif(b"")
    with pytest.raises(ValueError, match="not a multiple"):
        open_bcif.read_cif(b"data_T\nloop_\n_x.a\n_x.b\n1 2 3\n")


def test_max_rows():
    assert open_bcif.read_cif(TEXT, max_rows=327).block["atom_site"].row_count == 327
    with pytest.raises(ValueError, match="atom_site has 327 rows"):
        open_bcif.read_cif(TEXT.read_bytes(), max_rows=326)


def test_read_points_to_read_cif_for_text(tmp_path):
    text = b"# comment\ndata_X\n_a.b 1\n"
    path = tmp_path / "x.cif.gz"
    path.write_bytes(gzip.compress(text))
    for source in (text, b"\n  data_X\n_a.b 1\n", path):
        with pytest.raises(ValueError, match="read_cif"):
            open_bcif.read(source)


def test_max_bytes(tmp_path):
    text = TEXT.read_bytes()
    path = tmp_path / "1crn.cif.gz"
    path.write_bytes(gzip.compress(text))
    for source in (TEXT, text, path, path.read_bytes(), io.BytesIO(text)):
        assert open_bcif.read_cif(source, max_bytes=len(text)).block.header == "1CRN"
        if hasattr(source, "seek"):
            source.seek(0)
        with pytest.raises(ValueError, match="max_bytes"):
            open_bcif.read_cif(source, max_bytes=len(text) - 1)
