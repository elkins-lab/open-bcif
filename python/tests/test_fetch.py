import gzip
import json
import threading
from http.server import BaseHTTPRequestHandler
from pathlib import Path
from socketserver import TCPServer

import pytest

import open_bcif

DATA = Path(__file__).resolve().parents[2] / "tests" / "data"
CRAMBIN = gzip.compress((DATA / "1crn.bcif").read_bytes())
MODEL = b"""data_AF-P69905-F1
loop_
_atom_site.id
_atom_site.label_atom_id
_atom_site.Cartn_x
_atom_site.B_iso_or_equiv
1 N 3.506 65.38
2 CA 2.296 65.38
"""


def alphafold_answer(entry, url):
    return json.dumps([{"entryId": "AF-OTHER-F1", "cifUrl": "x"}, {"entryId": entry, "cifUrl": url}]).encode()


# Answers that don't have what fetch() needs.
ANSWERS = {
    "/api/AF-Q00002-F1": b"<html>",
    "/api/AF-Q00003-F1": b"[]",
    "/api/AF-Q00004-F1": b'{"error": "?"}',
    "/api/AF-Q00005-F1": alphafold_answer("AF-Q00005-F1", "file:///etc/hosts"),
}


@pytest.fixture
def server(monkeypatch):
    """A local stand-in for RCSB's and AlphaFold DB's servers, so the tests don't need the network."""
    requests = []

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            requests.append(self.path)
            if self.path in ("/1crn.bcif.gz", "/pdb_00001crn.bcif.gz"):
                status, body, length = 200, CRAMBIN, len(CRAMBIN)
            elif self.path == "/2cut.bcif.gz":  # the connection drops halfway
                status, body, length = 200, CRAMBIN[: len(CRAMBIN) // 2], len(CRAMBIN)
            elif self.path == "/5err.bcif.gz":
                status, body, length = 500, b"", 0
            elif self.path in ("/api/AF-P69905-F1", "/api/AF-P04637-2-F1"):
                entry = self.path[5:]
                body = alphafold_answer(entry, f"{base}/files/{entry}-model_v6.cif")
                status, length = 200, len(body)
            elif self.path == "/files/AF-P69905-F1-model_v6.cif":  # sent compressed
                body = gzip.compress(MODEL)
                status, length = 200, len(body)
            elif self.path == "/files/AF-P04637-2-F1-model_v6.cif":  # sent as it is
                status, body, length = 200, MODEL, len(MODEL)
            elif self.path == "/api/AF-Q00001-F1":  # the connection drops after a full row
                body = alphafold_answer("AF-Q00001-F1", f"{base}/files/cut.cif")
                status, length = 200, len(body)
            elif self.path == "/files/cut.cif":
                status, body, length = 200, MODEL[: MODEL.index(b"2 CA")], len(MODEL)
            elif self.path in ANSWERS:
                body = ANSWERS[self.path]
                status, length = 200, len(body)
            else:
                status, body, length = 404, b"404 Not Found", 13
            self.send_response(status)
            self.send_header("Content-Length", str(length))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *args):
            pass

    # Not HTTPServer, which looks up the host name first. That can take 30 seconds.
    http = TCPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=http.serve_forever, args=(0.01,), daemon=True).start()
    monkeypatch.setenv("no_proxy", "127.0.0.1")
    base = f"http://127.0.0.1:{http.server_address[1]}"
    monkeypatch.setattr(open_bcif, "_FETCH_URL", base + "/{}.bcif.gz")
    monkeypatch.setattr(open_bcif, "_ALPHAFOLD_URL", base + "/api/{}")
    yield requests
    http.shutdown()
    http.server_close()


def test_fetch(server):
    f = open_bcif.fetch(" 1CRN ")
    assert f.block.header == "1CRN"
    assert len(f.block["atom_site"]) == 327
    assert open_bcif.fetch("PDB_00001CRN", ["entry"]).block.categories == ["entry"]
    assert server == ["/1crn.bcif.gz", "/pdb_00001crn.bcif.gz"]


def test_cache(server, tmp_path):
    cache = tmp_path / "new" / "folder"
    # The whole entry is saved, whatever was asked for the first time.
    open_bcif.fetch("1crn", ["entry"], cache_dir=cache)
    assert len(open_bcif.fetch("1CRN", cache_dir=str(cache)).block["atom_site"]) == 327
    assert len(server) == 1
    assert [p.name for p in cache.iterdir()] == ["1crn.bcif.gz"]
    with pytest.raises(ValueError, match="max_rows"):
        open_bcif.fetch("1crn", cache_dir=cache, max_rows=10)


def test_limits(server, tmp_path):
    for limit in ({"max_rows": 10}, {"max_bytes": 1000}, {"max_bytes": len(CRAMBIN)}):
        with pytest.raises(ValueError, match=next(iter(limit))):
            open_bcif.fetch("1crn", cache_dir=tmp_path, **limit)
    assert list(tmp_path.iterdir()) == []


def test_failed_downloads(server, tmp_path):
    with pytest.raises(FileNotFoundError, match="no entry '9zzz'"):
        open_bcif.fetch("9zzz", cache_dir=tmp_path)
    with pytest.raises(OSError, match="500"):
        open_bcif.fetch("5err", cache_dir=tmp_path)
    for limit in (None, 10_000_000):
        with pytest.raises((OSError, ValueError)):
            open_bcif.fetch("2cut", cache_dir=tmp_path, max_bytes=limit)
    assert list(tmp_path.iterdir()) == []


@pytest.mark.parametrize("bad", ["", "crn", "1crnx", "abcd", "../1crn", "1crn/..", "1crn?x", "pdb_1crn", "１crn",
                                 "P6990", "P69905-", "AF-P69905", "AF-1CRN-F1", "P69905/..", "P69905-F1", "HBA_HUMAN"])
def test_invalid_ids_are_not_requested(server, bad):
    with pytest.raises(ValueError, match="not a PDB ID"):
        open_bcif.fetch(bad)
    assert server == []


@pytest.mark.parametrize("name", ["P69905", " p69905 ", "AF-P69905-F1", "af-p69905-f1"])
def test_alphafold(server, name):
    atoms = open_bcif.fetch(name, ["atom_site"]).block["atom_site"]
    assert atoms["Cartn_x"].tolist() == [3.506, 2.296]  # numbers, not text
    assert atoms["B_iso_or_equiv"].dtype == "float64"
    assert server == ["/api/AF-P69905-F1", "/files/AF-P69905-F1-model_v6.cif"]


@pytest.mark.parametrize("name", ["P69905", "P04637-2"])
def test_alphafold_cache(server, tmp_path, name):
    for _ in range(2):
        f = open_bcif.fetch(name, cache_dir=tmp_path)
        assert len(f.block["atom_site"]) == 2
    assert len(server) == 2  # nothing the second time, not even the version
    (saved,) = tmp_path.iterdir()
    assert saved.name == f"AF-{name}-F1.cif.gz"
    assert gzip.decompress(saved.read_bytes()) == MODEL


def test_alphafold_limits(server, tmp_path):
    for limit in ({"max_rows": 1}, {"max_bytes": 20}, {"max_bytes": len(MODEL) - 1}):
        for name in ("P69905", "P04637-2"):
            with pytest.raises(ValueError, match=next(iter(limit))):
                open_bcif.fetch(name, cache_dir=tmp_path, **limit)
    assert list(tmp_path.iterdir()) == []


def test_alphafold_failures(server, tmp_path):
    with pytest.raises(FileNotFoundError, match="AlphaFold DB has no entry 'AF-Q99999-F1'"):
        open_bcif.fetch("Q99999", cache_dir=tmp_path)
    for limit in (None, 10_000_000):
        with pytest.raises(OSError, match="failed"):
            open_bcif.fetch("Q00001", cache_dir=tmp_path, max_bytes=limit)
    for name in ("Q00002", "Q00003", "Q00004", "Q00005"):
        with pytest.raises(OSError, match="Unexpected answer"):
            open_bcif.fetch(name, cache_dir=tmp_path)
    assert list(tmp_path.iterdir()) == []
