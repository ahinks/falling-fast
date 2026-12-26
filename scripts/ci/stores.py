"""Send the browser extension to the stores. Stdlib and the openssl program only.

    python3 scripts/ci/stores.py firefox <zip> <out-dir> <download-url>
    python3 scripts/ci/stores.py chrome <zip>
    python3 scripts/ci/stores.py edge <zip>

firefox: Mozilla signs the zip for handing out ourselves (it is not listed
anywhere). Leaves falling-fast-firefox.xpi and firefox-updates.json, which
tells an installed copy where the newest one is, in <out-dir>.
chrome, edge: a new version of an extension that is in the store already. The
first one goes in by hand: neither store lets a script do that.

Keys come from the environment (docs/publishing.md) and are never printed.
Each command can be run again: what is there already is not sent twice.
"""

from __future__ import annotations

import base64
import hashlib
import hmac
import json
import os
import secrets
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
import zipfile
from pathlib import Path

MOZILLA = "https://addons.mozilla.org/api/v5/addons"
GOOGLE = "https://chromewebstore.googleapis.com"
TOKENS = "https://oauth2.googleapis.com/token"
EDGE = "https://api.addons.microsoftedge.microsoft.com/v1/products"
PAUSE_S = 10
WAIT_S = 20 * 60


class Failed(Exception):
    """What to tell whoever reads the log."""


def call(method: str, url: str, headers: dict, body: bytes | None = None, ok404: bool = False):
    """(answer, headers) of one request: JSON when it is JSON. A redirect does not get the key."""
    request = urllib.request.Request(url, data=body, method=method)
    for name, value in headers.items():
        (request.add_unredirected_header if name in KEYS else request.add_header)(name, value)
    try:
        with urllib.request.urlopen(request, timeout=120) as r:
            data, got = r.read(), r.headers
    except urllib.error.HTTPError as e:
        if ok404 and e.code == 404:
            return None, e.headers
        said = e.read(2000).decode("utf-8", "replace")
        raise Failed(f"{method} {urllib.parse.urlsplit(url).path} answered {e.code}: {said}") from None
    except OSError as e:
        raise Failed(f"{method} {urllib.parse.urlsplit(url).path} did not work: {e}") from None
    try:
        return json.loads(data), got
    except ValueError:
        return data, got


KEYS = {"Authorization", "X-ClientID"}
JSON = {"Content-Type": "application/json"}


def key(name: str) -> str:
    value = os.environ.get(name, "").strip()
    if not value:
        raise Failed(f"{name} is not set")
    return value


def until(what: str, look):
    """The first answer of `look` that is not None."""
    end = time.monotonic() + WAIT_S
    while (found := look()) is None:
        if time.monotonic() > end:
            raise Failed(f"{what} is taking long. Nothing is lost: run this job again later")
        time.sleep(PAUSE_S)
    return found


def b64(data: bytes) -> str:
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def jwt(head: dict, claims: dict, sign) -> str:
    text = ".".join(b64(json.dumps(part).encode()) for part in (head, claims))
    return f"{text}.{b64(sign(text.encode()))}"


def manifest(package: Path) -> dict:
    with zipfile.ZipFile(package) as z:
        return json.loads(z.read("manifest.json"))


# ------------------------------------------------------------------ Firefox
def mozilla() -> dict:
    """A key for one request: it lasts a minute."""
    now, secret = int(time.time()), key("AMO_API_SECRET").encode()
    claims = {"iss": key("AMO_API_KEY"), "jti": secrets.token_hex(16), "iat": now, "exp": now + 60}
    token = jwt({"alg": "HS256", "typ": "JWT"}, claims, lambda text: hmac.digest(secret, text, "sha256"))
    return {"Authorization": f"JWT {token}"}


def firefox(package: Path, out: Path, download: str) -> None:
    m = manifest(package)
    guid, version = m["browser_specific_settings"]["gecko"]["id"], m["version"]
    addon = f"{MOZILLA}/addon/{urllib.parse.quote(guid)}"
    page = f"{addon}/versions/v{version}/"
    if call("GET", page, mozilla(), ok404=True)[0] is None:
        edge = secrets.token_hex(16)
        body = (
            f'--{edge}\r\nContent-Disposition: form-data; name="channel"\r\n\r\nunlisted\r\n'
            f'--{edge}\r\nContent-Disposition: form-data; name="upload"; filename="{package.name}"\r\n'
            "Content-Type: application/zip\r\n\r\n"
        ).encode() + (package.read_bytes() + f"\r\n--{edge}--\r\n".encode())
        kind = {"Content-Type": f"multipart/form-data; boundary={edge}"}
        upload = call("POST", f"{MOZILLA}/upload/", mozilla() | kind, body)[0]["uuid"]

        def checked():
            u = call("GET", f"{MOZILLA}/upload/{upload}/", mozilla())[0]
            return u if u.get("processed") else None

        u = until("Mozilla's check", checked)
        if not u.get("valid"):
            raise Failed(f"Mozilla's check found errors: {json.dumps(u.get('validation'))[:4000]}")
        call("PUT", f"{addon}/", mozilla() | JSON, json.dumps({"version": {"upload": upload}}).encode())

    def signed():
        f = call("GET", page, mozilla())[0]["file"]
        if f["status"] == "disabled":
            raise Failed("Mozilla refused this version. The reason is in your account there")
        return f if f["status"] == "public" else None

    f = until("Mozilla's signature", signed)
    data = call("GET", f["url"], mozilla())[0]
    digest = hashlib.sha256(data).hexdigest()
    if f.get("hash") and f["hash"] != f"sha256:{digest}":
        raise Failed("the signed file did not arrive whole")
    out.mkdir(parents=True, exist_ok=True)
    (out / "falling-fast-firefox.xpi").write_bytes(data)
    update = {"version": version, "update_link": download, "update_hash": f"sha256:{digest}"}
    updates = {"addons": {guid: {"updates": [update]}}}
    (out / "firefox-updates.json").write_text(json.dumps(updates, indent=2) + "\n", encoding="utf-8")
    print(f"Firefox: {version} is signed")


# ------------------------------------------------------------------- Chrome
def google() -> dict:
    """The service account's key, changed for one that lasts an hour."""
    try:
        account = json.loads(key("CHROME_SERVICE_ACCOUNT"))
        name, private = account["client_email"], account["private_key"]
    except (ValueError, KeyError, TypeError):
        raise Failed("CHROME_SERVICE_ACCOUNT is not the key file (JSON) of a service account") from None

    def sign(text: bytes) -> bytes:
        with tempfile.NamedTemporaryFile() as f:  # what is signed; the key itself only goes through the pipe
            f.write(text)
            f.flush()
            command = ["openssl", "dgst", "-sha256", "-sign", "/dev/stdin", f.name]
            done = subprocess.run(command, input=private.encode(), capture_output=True)
        if done.returncode:
            raise Failed("openssl could not sign with the key in CHROME_SERVICE_ACCOUNT")
        return done.stdout

    now = int(time.time())
    scope = "https://www.googleapis.com/auth/chromewebstore"
    claims = {"iss": name, "scope": scope, "aud": TOKENS, "iat": now, "exp": now + 3600}
    assertion = jwt({"alg": "RS256", "typ": "JWT"}, claims, sign)
    form = {"grant_type": "urn:ietf:params:oauth:grant-type:jwt-bearer", "assertion": assertion}
    token = call("POST", TOKENS, {}, urllib.parse.urlencode(form).encode())[0]["access_token"]
    print(f"::add-mask::{token}")
    return {"Authorization": f"Bearer {token}"}


def chrome(package: Path) -> None:
    version = manifest(package)["version"]
    item = f"v2/publishers/{key('CHROME_PUBLISHER_ID')}/items/{key('CHROME_EXTENSION_ID')}"
    me = google()
    status = call("GET", f"{GOOGLE}/{item}:fetchStatus", me)[0]
    for name in ("submittedItemRevisionStatus", "publishedItemRevisionStatus"):
        there = status.get(name) or {}
        if there.get("state") in ("REJECTED", "CANCELLED"):
            continue
        if version in [c.get("crxVersion") for c in there.get("distributionChannels") or []]:
            print(f"Chrome: {version} is there already ({there.get('state')})")
            return
    sent = call(
        "POST", f"{GOOGLE}/upload/{item}:upload", me | {"Content-Type": "application/zip"}, package.read_bytes()
    )
    state = sent[0].get("uploadState")

    def taken():
        now = call("GET", f"{GOOGLE}/{item}:fetchStatus", me)[0].get("lastAsyncUploadState")
        return None if "IN_PROGRESS" in (now or "") else now or "unknown"

    if "IN_PROGRESS" in (state or ""):
        state = until("Chrome's check", taken)
    if state != "SUCCEEDED":
        raise Failed(f"Chrome did not take the file: {json.dumps(sent[0])[:2000]} {state}")
    done = call("POST", f"{GOOGLE}/{item}:publish", me | JSON, b"{}")[0]
    print(f"Chrome: {version} is handed in ({done.get('state')}). It is public after their review")


# --------------------------------------------------------------------- Edge
def edge(package: Path) -> None:
    version = manifest(package)["version"]
    me = {"Authorization": f"ApiKey {key('EDGE_API_KEY')}", "X-ClientID": key("EDGE_CLIENT_ID")}
    root = f"{EDGE}/{key('EDGE_PRODUCT_ID')}/submissions"

    def step(what: str, url: str, headers: dict, body: bytes) -> dict:
        where = call("POST", url, me | headers, body)[1].get("Location") or ""
        number = where.rstrip("/").rpartition("/")[2]
        if not number:
            raise Failed(f"Edge did not say how to follow {what}")

        def ended():
            r = call("GET", f"{url}/operations/{number}", me)[0]
            return None if r.get("status") == "InProgress" else r

        return until(f"Edge: {what}", ended)

    def well(what: str, r: dict) -> None:
        if r.get("status") != "Succeeded":
            raise Failed(f"Edge: {what} failed: {r.get('errorCode')} {r.get('message')} {json.dumps(r.get('errors'))}")

    zipped = {"Content-Type": "application/zip"}
    well("the upload", step("the upload", f"{root}/draft/package", zipped, package.read_bytes()))
    notes = {"notes": "How to try it is in the notes for certification of the first version."}
    r = step("handing it in", root, JSON, json.dumps(notes).encode())
    if r.get("errorCode") == "NoModulesUpdated":
        print(f"Edge: {version} is there already")
        return
    well("handing it in", r)
    print(f"Edge: {version} is handed in. It is public after their review")


def main(argv: list[str]) -> int:
    try:
        match argv[1:]:
            case ["firefox", package, out, download]:
                firefox(Path(package), Path(out), download)
            case ["chrome", package]:
                chrome(Path(package))
            case ["edge", package]:
                edge(Path(package))
            case _:
                print(__doc__, file=sys.stderr)
                return 2
    except Failed as e:
        print("::error::" + str(e).replace("\r", " ").replace("\n", " "))
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
