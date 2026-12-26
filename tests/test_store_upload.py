"""scripts/ci/stores.py against a stand-in for the three stores on this computer."""

from __future__ import annotations

import base64
import hashlib
import hmac
import importlib.util
import json
import shutil
import subprocess
import sys
import threading
import zipfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("ci_stores", ROOT / "scripts" / "ci" / "stores.py")
stores = importlib.util.module_from_spec(spec)
spec.loader.exec_module(stores)

GUID = "{c0b88fe3-0dc1-4ce8-81df-15c9c6d3f976}"
SECRET = "not-a-real-secret"


@pytest.fixture
def web(monkeypatch):
    """`answers`: what each "METHOD path" says, in turn (the last one stays). `asked`: what came in."""
    answers, asked = {}, []

    class Handler(BaseHTTPRequestHandler):
        def do(self):
            body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
            what = f"{self.command} {self.path}"
            asked.append((what, dict(self.headers), body))
            turns = answers.get(what) or [(404, {"detail": "Not found."})]
            code, said, *more = turns.pop(0) if len(turns) > 1 else turns[0]
            data = said if isinstance(said, bytes) else json.dumps(said).encode()
            self.send_response(code)
            for name, value in (more[0] if more else {}).items():
                self.send_header(name, value)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        do_GET = do_POST = do_PUT = do

        def log_message(self, *args):
            pass

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    root = f"http://127.0.0.1:{server.server_port}"
    for name in ("MOZILLA", "GOOGLE", "TOKENS", "EDGE"):
        monkeypatch.setattr(stores, name, f"{root}/{name.lower()}")
    monkeypatch.setattr(stores, "PAUSE_S", 0)
    monkeypatch.setattr(stores.urllib.request, "getproxies", dict)
    monkeypatch.setenv("no_proxy", "127.0.0.1")
    yield type("Web", (), {"answers": answers, "asked": asked, "root": root})
    server.shutdown()
    server.server_close()


@pytest.fixture
def package(tmp_path):
    path = tmp_path / "x.zip"
    with zipfile.ZipFile(path, "w") as z:
        m = {"version": "2.0.0", "browser_specific_settings": {"gecko": {"id": GUID}}}
        z.writestr("manifest.json", json.dumps(m))
    return path


def requests(web):
    return [what for what, _, _ in web.asked]


def test_a_missing_key_stops_it_before_anything_is_sent(web, package, monkeypatch, capsys):
    for name in ("AMO_API_KEY", "CHROME_PUBLISHER_ID", "EDGE_API_KEY"):
        monkeypatch.delenv(name, raising=False)
    monkeypatch.setenv("AMO_API_SECRET", SECRET)
    for args in (
        ["firefox", str(package), "out", "https://example.com/x"],
        ["chrome", str(package)],
        ["edge", str(package)],
    ):
        assert stores.main(["x", *args]) == 1
    assert not web.asked and capsys.readouterr().out.count("is not set") == 3


@pytest.fixture
def amo(web, monkeypatch):
    monkeypatch.setenv("AMO_API_KEY", "user:1:2")
    monkeypatch.setenv("AMO_API_SECRET", SECRET)
    signed = b"signed file"
    page = f"/mozilla/addon/{stores.urllib.parse.quote(GUID)}/"
    file = {"status": "public", "url": f"{web.root}/file", "hash": f"sha256:{hashlib.sha256(signed).hexdigest()}"}
    web.answers |= {
        "POST /mozilla/upload/": [(201, {"uuid": "u1"})],
        "GET /mozilla/upload/u1/": [(200, {"processed": False}), (200, {"processed": True, "valid": True})],
        f"PUT {page}": [(200, {})],
        f"GET {page}versions/v2.0.0/": [
            (404, {}),
            (200, {"file": file | {"status": "unreviewed"}}),
            (200, {"file": file}),
        ],
        "GET /file": [(302, {}, {"Location": f"{web.root}/store/x.xpi"})],
        "GET /store/x.xpi": [(200, signed)],
    }
    web.page, web.file = page, file
    return web


def test_firefox_signs_once_and_writes_what_installed_copies_look_for(amo, package, tmp_path, capsys):
    run = ["x", "firefox", str(package), str(tmp_path / "out"), "https://example.com/new.xpi"]
    assert stores.main(run) == 0
    assert (tmp_path / "out/falling-fast-firefox.xpi").read_bytes() == b"signed file"
    (update,) = json.loads((tmp_path / "out/firefox-updates.json").read_text())["addons"][GUID]["updates"]
    assert update == {"version": "2.0.0", "update_link": "https://example.com/new.xpi", "update_hash": amo.file["hash"]}
    upload = next(body for what, _, body in amo.asked if what == "POST /mozilla/upload/")
    assert b'name="channel"\r\n\r\nunlisted\r\n' in upload and package.read_bytes() in upload
    # Signed with the secret, which itself goes nowhere; and a redirect does not get the key.
    head, claims, mark = amo.asked[0][1]["Authorization"].removeprefix("JWT ").split(".")
    assert mark == stores.b64(hmac.digest(SECRET.encode(), f"{head}.{claims}".encode(), "sha256"))
    c = json.loads(base64.urlsafe_b64decode(claims + "=="))
    assert c["iss"] == "user:1:2" and 0 < c["exp"] - c["iat"] <= 300
    assert "Authorization" not in amo.asked[-1][1]
    assert SECRET not in capsys.readouterr().out + repr(amo.asked)
    # Again: the signed one is there, so nothing is sent.
    amo.asked.clear()
    assert stores.main(run) == 0
    assert not [r for r in requests(amo) if not r.startswith("GET")]


def test_firefox_says_what_mozilla_did_not_like(amo, package, tmp_path, capsys):
    amo.answers["GET /mozilla/upload/u1/"] = [(200, {"processed": True, "valid": False, "validation": "too big"})]
    assert stores.main(["x", "firefox", str(package), str(tmp_path / "out"), "https://example.com/x"]) == 1
    assert "too big" in capsys.readouterr().out and not (tmp_path / "out").exists()
    assert not [r for r in requests(amo) if r.startswith("PUT")]


def test_firefox_refuses_a_file_that_changed_on_the_way(amo, package, tmp_path):
    amo.answers["GET /store/x.xpi"] = [(200, b"something else")]
    assert stores.main(["x", "firefox", str(package), str(tmp_path / "out"), "https://example.com/x"]) == 1
    assert not (tmp_path / "out").exists()


def test_waiting_ends(amo, package, tmp_path, monkeypatch, capsys):
    monkeypatch.setattr(stores, "WAIT_S", 0)
    amo.answers["GET /mozilla/upload/u1/"] = [(200, {"processed": False})]
    assert stores.main(["x", "firefox", str(package), str(tmp_path / "out"), "https://example.com/x"]) == 1
    assert "run this job again" in capsys.readouterr().out


ITEM = "/google/v2/publishers/p/items/e"
SEND = "POST /google/upload/v2/publishers/p/items/e:upload"


@pytest.fixture
def google(web, monkeypatch):
    if sys.platform == "win32" or not shutil.which("openssl"):  # the job runs on Linux
        pytest.skip("needs openssl")
    made = subprocess.run(["openssl", "genrsa", "2048"], capture_output=True, check=True, text=True).stdout
    account = {"client_email": "robot", "private_key": made}
    monkeypatch.setenv("CHROME_SERVICE_ACCOUNT", json.dumps(account))
    monkeypatch.setenv("CHROME_PUBLISHER_ID", "p")
    monkeypatch.setenv("CHROME_EXTENSION_ID", "e")
    web.answers |= {
        "POST /tokens": [(200, {"access_token": "short-lived"})],
        f"GET {ITEM}:fetchStatus": [(200, {}), (200, {"lastAsyncUploadState": "SUCCEEDED"})],
        SEND: [(200, {"uploadState": "IN_PROGRESS"})],
        f"POST {ITEM}:publish": [(200, {"state": "PENDING_REVIEW"})],
    }
    web.private = made
    return web


def test_chrome_uploads_waits_and_hands_in(google, package, capsys):
    assert stores.main(["x", "chrome", str(package)]) == 0
    assert requests(google) == [
        "POST /tokens",
        f"GET {ITEM}:fetchStatus",
        SEND,
        f"GET {ITEM}:fetchStatus",
        f"POST {ITEM}:publish",
    ]
    assert google.asked[2][2] == package.read_bytes()
    assert google.asked[2][1]["Authorization"] == "Bearer short-lived"
    out = capsys.readouterr().out
    assert "PENDING_REVIEW" in out and google.private[40:80] not in out
    assert [line for line in out.splitlines() if "short-lived" in line] == ["::add-mask::short-lived"]


def test_chrome_does_not_send_a_version_twice_unless_it_was_refused(google, package):
    there = {"state": "PUBLISHED", "distributionChannels": [{"crxVersion": "2.0.0"}]}
    google.answers[f"GET {ITEM}:fetchStatus"] = [(200, {"publishedItemRevisionStatus": there})]
    assert stores.main(["x", "chrome", str(package)]) == 0
    assert SEND not in requests(google)
    refused = {"submittedItemRevisionStatus": there | {"state": "REJECTED"}, "lastAsyncUploadState": "SUCCEEDED"}
    google.answers[f"GET {ITEM}:fetchStatus"] = [(200, refused)]
    assert stores.main(["x", "chrome", str(package)]) == 0
    assert SEND in requests(google)


def test_chrome_stops_when_the_upload_failed(google, package, capsys):
    google.answers[SEND] = [(200, {"uploadState": "FAILED"})]
    assert stores.main(["x", "chrome", str(package)]) == 1
    assert f"POST {ITEM}:publish" not in requests(google) and "did not take" in capsys.readouterr().out


@pytest.mark.parametrize(
    "end, code, says",
    [
        ({"status": "Succeeded"}, 0, "handed in"),
        ({"status": "Failed", "errorCode": "NoModulesUpdated"}, 0, "there already"),
        ({"status": "Failed", "errorCode": "InProgressSubmission", "message": "Try later"}, 1, "Try later"),
    ],
)
def test_edge(web, package, monkeypatch, capsys, end, code, says):
    for name, value in {"EDGE_API_KEY": SECRET, "EDGE_CLIENT_ID": "c", "EDGE_PRODUCT_ID": "p"}.items():
        monkeypatch.setenv(name, value)
    root = "/edge/p/submissions"
    web.answers |= {
        f"POST {root}/draft/package": [(202, b"", {"Location": "one"})],
        f"GET {root}/draft/package/operations/one": [(200, {"status": "InProgress"}), (200, {"status": "Succeeded"})],
        f"POST {root}": [(202, b"", {"Location": "two"})],
        f"GET {root}/operations/two": [(200, end)],
    }
    assert stores.main(["x", "edge", str(package)]) == code
    out = capsys.readouterr().out
    assert says in out and SECRET not in out
    assert {(h.get("Authorization"), h.get("X-Clientid") or h.get("X-ClientID")) for _, h, _ in web.asked} == {
        (f"ApiKey {SECRET}", "c")
    }
