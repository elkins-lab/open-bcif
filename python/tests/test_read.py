import gzip
import io
from pathlib import Path

import numpy as np
import pytest

import open_bcif

DATA = Path(__file__).resolve().parents[2] / "tests" / "data"
RCSB = DATA / "1crn.bcif"  # python-mmcif encoder
PDBE = DATA / "1crn_pdbe.bcif"  # Mol* ciftools encoder


@pytest.fixture(scope="module")
def crn():
    return open_bcif.read(PDBE)


def test_metadata(crn):
    assert crn.version == "0.3.0"
    assert "cif2bcif" in crn.encoder
    assert len(crn) == 1
    assert crn.block.header == "1CRN"
    assert crn["1CRN"] is crn.block
    assert crn[0] is crn.block


def test_category_lookup(crn):
    block = crn.block
    assert "atom_site" in block
    assert "_atom_site" in block
    assert block["_atom_site"] is block["atom_site"]
    assert "not_a_category" not in block
    assert block.get("not_a_category") is None
    with pytest.raises(KeyError):
        block["not_a_category"]


def test_typed_columns(crn):
    atoms = crn.block["atom_site"]
    assert atoms.row_count == len(atoms) == 327
    x = atoms["Cartn_x"]
    assert x.dtype == np.float64
    assert x[0] == pytest.approx(17.047)
    ids = atoms["id"]
    assert ids.dtype == np.int64
    np.testing.assert_array_equal(ids, np.arange(1, 328))
    names = atoms["label_atom_id"]
    assert names.dtype == object
    assert list(names[:3]) == ["N", "CA", "C"]
    with pytest.raises(KeyError):
        atoms["not_a_column"]


def test_arrays_are_writable(crn):
    x = crn.block["atom_site"]["Cartn_x"]
    x[0] = 0.0  # each access decodes a fresh copy
    assert crn.block["atom_site"]["Cartn_x"][0] == pytest.approx(17.047)


def test_encoders_agree():
    rcsb = open_bcif.read(RCSB, categories=["atom_site"]).block["atom_site"]
    pdbe = open_bcif.read(PDBE, categories=["atom_site"]).block["atom_site"]
    for name in ["Cartn_x", "Cartn_y", "Cartn_z", "B_iso_or_equiv", "occupancy"]:
        np.testing.assert_allclose(rcsb[name], pdbe[name], atol=1e-3)
    for name in ["id", "label_seq_id", "label_atom_id", "label_comp_id"]:
        np.testing.assert_array_equal(rcsb[name], pdbe[name])


def test_category_filter():
    f = open_bcif.read(RCSB, categories=["_atom_site", "cell"])
    assert sorted(f.block.categories) == ["atom_site", "cell"]


@pytest.mark.parametrize(
    "make_source",
    [
        lambda p: str(p),
        lambda p: p,
        lambda p: p.read_bytes(),
        lambda p: bytearray(p.read_bytes()),
        lambda p: memoryview(p.read_bytes()),
        lambda p: io.BytesIO(p.read_bytes()),
        lambda p: gzip.compress(p.read_bytes()),
    ],
    ids=["str", "path", "bytes", "bytearray", "memoryview", "filelike", "gzip"],
)
def test_sources(make_source):
    f = open_bcif.read(make_source(RCSB), categories=["atom_site"])
    assert f.block["atom_site"].row_count == 327


def test_gzip_file(tmp_path):
    path = tmp_path / "1crn.bcif.gz"
    path.write_bytes(gzip.compress(RCSB.read_bytes()))
    assert open_bcif.read(path).block.header == "1CRN"


def test_masks():
    # pdbx_PDB_ins_code is "?" for every atom in 1CRN.
    column = open_bcif.read(RCSB).block["atom_site"].column("pdbx_PDB_ins_code")
    assert column.mask is not None
    assert (column.mask == open_bcif.MASK_UNKNOWN).all()
    assert not column.present.any()
    assert column.to_list() == [None] * 327


def test_errors(tmp_path):
    with pytest.raises(FileNotFoundError):
        open_bcif.read(tmp_path / "missing.bcif")
    with pytest.raises(ValueError):
        open_bcif.read(b"not binarycif")
    with pytest.raises(ValueError):
        open_bcif.read(RCSB.read_bytes()[:1000])


def test_to_pandas():
    pd = pytest.importorskip("pandas")
    df = open_bcif.read(RCSB).block["atom_site"].to_pandas()
    assert len(df) == 327
    assert df["Cartn_x"].dtype == np.float64
    assert df["pdbx_PDB_ins_code"].isna().all()
    assert df["label_atom_id"].iloc[1] == "CA"
    assert isinstance(df, pd.DataFrame)


def test_version():
    assert open_bcif.__version__


def test_decode_columns_matches_single_column_decode():
    atoms = open_bcif.read(RCSB).block["atom_site"]
    bulk = atoms.decode_columns()
    assert list(bulk) == atoms.columns
    for name in atoms.columns:
        single = atoms.column(name)
        np.testing.assert_array_equal(bulk[name].values, single.values)
        if single.mask is None:
            assert bulk[name].mask is None
        else:
            np.testing.assert_array_equal(bulk[name].mask, single.mask)
    subset = atoms.decode_columns(["Cartn_x", "id"])
    assert list(subset) == ["Cartn_x", "id"]
    with pytest.raises(KeyError):
        atoms.decode_columns(["not_a_column"])


def test_every_category_decodes():
    for path in [RCSB, PDBE, DATA / "1ubq.bcif"]:
        for category in open_bcif.read(path).block:
            for name, column in category.decode_columns().items():
                assert len(column) == category.row_count, (category.name, name)


def test_max_rows():
    path = DATA / "1crn.bcif"  # atom_site, the largest category, has 327 rows
    assert open_bcif.read(path, max_rows=327).block["atom_site"].row_count == 327
    with pytest.raises(ValueError, match="atom_site has 327 rows"):
        open_bcif.read(path.read_bytes(), max_rows=326)
    # Only the kept categories are checked.
    assert open_bcif.read(path, ["entry"], max_rows=1).block.categories == ["entry"]


def test_max_bytes_stops_gzip_bombs(tmp_path):
    # 20 MB of one repeated letter, in about 20 kB of gzip.
    plain = open_bcif.encode({"a": {"x": ["A" * 20_000_000]}}, header="X")
    bomb = gzip.compress(plain)
    assert len(bomb) < 100_000
    path = tmp_path / "bomb.bcif.gz"
    path.write_bytes(bomb)
    for source in (path, bomb, io.BytesIO(bomb), plain, io.BytesIO(plain)):
        with pytest.raises(ValueError, match="max_bytes"):
            open_bcif.read(source, max_rows=10, max_bytes=1_000_000)
    with pytest.raises(ValueError) as error:
        open_bcif.read(bomb, max_bytes=1_000_000)
    assert str(error.value) == "Input is larger than the limit of 1000000 bytes (max_bytes)"
    assert open_bcif.read(bomb, max_bytes=len(plain)).block["a"].row_count == 1


def test_max_bytes_stops_reading_streams():
    class Endless(io.RawIOBase):
        served = 0

        def readable(self):
            return True

        def readinto(self, buffer):
            self.served += len(buffer)
            buffer[:] = bytes(len(buffer))
            return len(buffer)

    for read in (open_bcif.read, open_bcif.read_cif):
        stream = Endless()
        with pytest.raises(ValueError):
            read(stream, max_bytes=5_000_000)
        assert stream.served <= 6_000_000
