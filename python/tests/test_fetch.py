import gzip
import threading
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

import pytest

import open_bcif

DATA = Path(__file__).resolve().parents[2] / "tests" / "data"
CRAMBIN = gzip.compress((DATA / "1crn.bcif").read_bytes())


@pytest.fixture
def server(monkeypatch):
    """A local stand-in for RCSB's server, so the tests don't need the network."""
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
            else:
                status, body, length = 404, b"404 Not Found", 13
            self.send_response(status)
            self.send_header("Content-Length", str(length))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *args):
            pass

    http = HTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=http.serve_forever, args=(0.01,), daemon=True).start()
    monkeypatch.setenv("no_proxy", "127.0.0.1")
    monkeypatch.setattr(open_bcif, "_FETCH_URL", f"http://127.0.0.1:{http.server_port}/{{}}.bcif.gz")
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


@pytest.mark.parametrize("bad", ["", "crn", "1crnx", "abcd", "../1crn", "1crn/..", "1crn?x", "pdb_1crn", "１crn"])
def test_invalid_ids_are_not_requested(server, bad):
    with pytest.raises(ValueError, match="not a PDB ID"):
        open_bcif.fetch(bad)
    assert server == []
