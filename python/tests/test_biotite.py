from pathlib import Path

import numpy as np
import pytest

import open_bcif

pdbx = pytest.importorskip("biotite.structure.io.pdbx")
struc = pytest.importorskip("biotite.structure")

DATA = Path(__file__).resolve().parents[2] / "tests" / "data"

# Two models of the same atoms, with an alternate location, an insertion code, a
# charged ion, and author numbering that differs from the label numbering.
TEXT = b"""data_TEST
_cell.length_a 10.0
_cell.length_b 20.0
_cell.length_c 30.0
_cell.angle_alpha 90
_cell.angle_beta 90
_cell.angle_gamma 90
loop_
_atom_site.group_PDB
_atom_site.id
_atom_site.type_symbol
_atom_site.label_atom_id
_atom_site.label_alt_id
_atom_site.label_comp_id
_atom_site.label_asym_id
_atom_site.label_entity_id
_atom_site.label_seq_id
_atom_site.pdbx_PDB_ins_code
_atom_site.Cartn_x
_atom_site.Cartn_y
_atom_site.Cartn_z
_atom_site.occupancy
_atom_site.B_iso_or_equiv
_atom_site.pdbx_formal_charge
_atom_site.auth_seq_id
_atom_site.auth_comp_id
_atom_site.auth_asym_id
_atom_site.auth_atom_id
_atom_site.pdbx_PDB_model_num
ATOM   1 N  N  . GLY A 1 1 ? 1.5 2.5 3.5 1.0 10.0 ? 52 GLY H N  1
ATOM   2 C  CA A GLY A 1 1 ? 2.5 2.5 3.5 0.3 11.0 ? 52 GLY H CA 1
ATOM   3 C  CA B GLY A 1 1 ? 2.6 2.5 3.5 0.7 12.0 ? 52 GLY H CA 1
ATOM   4 N  N  . ALA A 1 2 A 3.5 2.5 3.5 1.0 13.0 ? 52 ALA H N  1
HETATM 5 ZN ZN . ZN  B 2 . ? 9.5 9.5 9.5 1.0 14.0 2 90 ZN  H ZN 1
ATOM   6 N  N  . GLY A 1 1 ? 1.6 2.5 3.5 1.0 10.0 ? 52 GLY H N  2
ATOM   7 C  CA A GLY A 1 1 ? 2.6 2.5 3.5 0.3 11.0 ? 52 GLY H CA 2
ATOM   8 C  CA B GLY A 1 1 ? 2.7 2.5 3.5 0.7 12.0 ? 52 GLY H CA 2
ATOM   9 N  N  . ALA A 1 2 A 3.6 2.5 3.5 1.0 13.0 ? 52 ALA H N  2
HETATM 10 ZN ZN . ZN  B 2 . ? 9.6 9.5 9.5 1.0 14.0 2 90 ZN  H ZN 2
"""

OPTIONS = [
    {"model": 1},
    {"model": -1, "altloc": "occupancy"},
    {"model": None},
    {"model": 1, "use_author_fields": True},
    {"model": 1, "altloc": "all", "extra_fields": ["b_factor", "occupancy", "charge", "atom_id"]},
    {"model": 1, "include_bonds": True},
]


def assert_same(a, b):
    assert type(a) is type(b)
    assert np.array_equal(a.coord, b.coord)
    assert set(a.get_annotation_categories()) == set(b.get_annotation_categories())
    for name in a.get_annotation_categories():
        x, y = a.get_annotation(name), b.get_annotation(name)
        assert x.dtype == y.dtype, name
        assert np.array_equal(x, y), name
    assert (a.box is None) == (b.box is None)
    assert a.box is None or np.array_equal(a.box, b.box)
    assert a.bonds == b.bonds


@pytest.mark.parametrize("options", OPTIONS)
@pytest.mark.parametrize("name", ["1crn", "1crn_pdbe", "1ubq", "TEST"])
def test_matches_biotites_reader(name, options, tmp_path):
    if name == "TEST":
        path = tmp_path / "test.bcif"
        open_bcif.write(path, open_bcif.read_cif(TEXT))
    else:
        path = DATA / f"{name}.bcif"
    # biotite used author fields by default before 2.0; to_biotite() never does.
    explicit = {"use_author_fields": False, **options}
    expected = pdbx.get_structure(pdbx.BinaryCIFFile.read(path), **explicit)
    assert_same(open_bcif.read(path).block.to_biotite(**options), expected)


def test_values():
    block = open_bcif.read_cif(TEXT).block
    atoms = block.to_biotite(extra_fields=["charge"])
    assert isinstance(atoms, struc.AtomArray)
    assert atoms.atom_name.tolist() == ["N", "CA", "N", "ZN"]
    assert atoms.coord[1].tolist() == [2.5, 2.5, 3.5]
    assert atoms.charge.tolist() == [0, 0, 0, 2]
    assert atoms.hetero.tolist() == [False, False, False, True]
    author = block.to_biotite(use_author_fields=True, altloc="occupancy")
    assert author.res_id.tolist() == [52, 52, 52, 90]
    assert author.ins_code.tolist() == ["", "", "A", ""]
    assert author.chain_id.tolist() == ["H"] * 4
    assert author.coord[1, 0] == np.float32(2.6)
    assert block.to_biotite(model=None).coord.shape == (2, 4, 3)


def test_errors():
    with pytest.raises(ValueError, match="atom_site"):
        open_bcif.read(DATA / "1crn.bcif", ["entry"]).block.to_biotite()
    with pytest.raises(ValueError, match="model"):
        open_bcif.read(DATA / "1crn.bcif").block.to_biotite(model=2)
