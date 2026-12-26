"""The browser extension's way in: the bridge, the installer and the brain's
side of a browser session. The extension itself: clients/browser/tests."""

import asyncio
import base64
import hashlib
import io
import importlib.util
import json
import os
import re
import struct
import subprocess
import sys
import zipfile
from dataclasses import replace
from pathlib import Path
from types import SimpleNamespace

import pytest

from fallingfast.browser import channel, host, install, stores
from fallingfast.brain.prompt import build_context, system_prompt
from fallingfast.types import Frame
from fallingfast.elements import MAX_PAGE_TEXT, parse_page, parse_table

EXTENSION = Path(__file__).resolve().parents[1] / "src/fallingfast/browser/extension"


def manifest(name):
    return json.loads((EXTENSION / name).read_text())


def test_the_ids_the_bridge_lets_in_are_the_extensions_own():
    digest = hashlib.sha256(base64.b64decode(manifest("manifest.json")["key"])).hexdigest()[:32]
    assert "".join(chr(ord("a") + int(c, 16)) for c in digest) == install.CHROME_ID
    assert manifest("manifest.firefox.json")["browser_specific_settings"]["gecko"]["id"] == install.FIREFOX_ID


def test_both_browsers_get_the_same_version_and_the_same_files():
    chrome, firefox = manifest("manifest.json"), manifest("manifest.firefox.json")
    for key in ("name", "version", "description", "icons"):
        assert chrome[key] == firefox[key]
    assert "debugger" not in firefox["permissions"]


def test_only_the_extension_may_start_the_bridge(capsys):
    assert host.allowed([f"chrome-extension://{install.CHROME_ID}/", "--parent-window=0"])
    assert host.allowed(["/some/manifest.json", install.FIREFOX_ID])
    assert not host.allowed(["chrome-extension://someoneelse/"])
    assert host.main(["chrome-extension://someoneelse/"]) == 2
    assert not host.allowed([])


def test_it_looks_where_the_tray_app_may_have_moved_the_brain(monkeypatch):
    monkeypatch.delenv("FALLINGFAST_PORT", raising=False)
    assert host.ports() == list(range(8765, 8776))
    monkeypatch.setenv("FALLINGFAST_PORT", "9000")
    assert host.ports() == [9000]


def test_messages_survive_the_browser_wire_and_bad_ones_end_it():
    out = io.BytesIO()
    host.write_message(out, {"t": "héllo"})
    assert host.read_message(io.BytesIO(out.getvalue())) == {"t": "héllo"}
    assert host.read_message(io.BytesIO(b"")) is None
    assert host.read_message(io.BytesIO(struct.pack("@I", 10) + b"{}")) is None  # cut off
    with pytest.raises(ValueError):
        host.read_message(io.BytesIO(struct.pack("@I", host.MAX_MESSAGE + 1)))
    with pytest.raises(ValueError):
        host.read_message(io.BytesIO(struct.pack("@I", 2) + b"[]"))


def test_text_and_binary_frames_cross_the_channel():
    async def go():
        reader = asyncio.StreamReader()
        reader.feed_data(channel.pack("text") + channel.pack(b"\x01\x02"))
        reader.feed_eof()
        assert await channel.read(reader) == "text"
        assert await channel.read(reader) == b"\x01\x02"
        assert await channel.read(reader) is None

    asyncio.run(go())


@pytest.mark.skipif(sys.platform == "win32", reason="AppImages are for Linux")
def test_from_an_appimage_the_browser_starts_the_file_not_its_mount(monkeypatch):
    monkeypatch.setenv("APPIMAGE", "/apps/Falling Fast.AppImage")
    monkeypatch.setenv("APPDIR", "/tmp/.mount_x")
    assert "browser-host" in install.launcher()[1] and sys.executable in install.launcher()[1], (
        "another program's image"
    )
    monkeypatch.setattr(sys, "executable", "/tmp/.mount_x/python/bin/python3")
    assert install.launcher()[1] == "#!/bin/sh\nexec '/apps/Falling Fast.AppImage' browser-host \"$@\"\n"


@pytest.mark.skipif(sys.platform != "linux", reason="Linux profile folders")
def test_install_writes_only_for_browsers_in_use_and_remove_undoes_it(tmp_path, monkeypatch):
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setenv("XDG_DATA_HOME", str(tmp_path / "data"))
    (tmp_path / ".config/google-chrome").mkdir(parents=True)
    (tmp_path / ".mozilla").mkdir()
    assert install.install() == ["Chrome", "Firefox"]
    assert not (tmp_path / ".config/microsoft-edge").exists()
    chrome = json.loads(next(tmp_path.glob(".config/google-chrome/NativeMessagingHosts/*.json")).read_text())
    firefox = json.loads(next(tmp_path.glob(".mozilla/native-messaging-hosts/*.json")).read_text())
    assert chrome["allowed_origins"] == [f"chrome-extension://{install.CHROME_ID}/"]
    assert firefox["allowed_extensions"] == [install.FIREFOX_ID]
    program = Path(chrome["path"])
    assert os.access(program, os.X_OK) and program.stat().st_mode & 0o077 == 0
    # The real program, started as a browser starts it, with no brain running.
    env = {**os.environ, "FALLINGFAST_PORT": "1"}
    run = subprocess.run([program, install.origins()[0]], input=b"", capture_output=True, env=env, timeout=30)
    assert host.read_message(io.BytesIO(run.stdout)) == {"state": "offline"}
    assert install.remove() == ["Chrome", "Firefox"]
    assert not program.exists() and not list(tmp_path.rglob("*.fallingfast.json"))


def test_windows_says_which_browsers_are_installed(tmp_path, monkeypatch, capsys):
    listed = {"user": ["Firefox-308046B0AF4A39CB"], "machine": ["IEXPLORE.EXE", "Microsoft Edge"]}

    class Key:
        def __init__(self, names):
            self.names = names

        def __enter__(self):
            return self

        def __exit__(self, *exc):
            pass

    def open_key(root, path):
        if root not in listed:
            raise FileNotFoundError(path)
        return Key(listed[root])

    registry = SimpleNamespace(
        HKEY_CURRENT_USER="user",
        HKEY_LOCAL_MACHINE="machine",
        REG_SZ=1,
        OpenKey=open_key,
        EnumKey=lambda key, i: key.names[i],
        QueryInfoKey=lambda key: (len(key.names), 0, 0),
        CreateKey=lambda root, path: Key([]),
        SetValueEx=lambda *args: None,
    )
    monkeypatch.setitem(sys.modules, "winreg", registry)
    monkeypatch.setattr(install, "sys", SimpleNamespace(platform="win32", executable=sys.executable))
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    assert install.main("install", as_json=True) == 0
    found = {s["browser"]: s["installed"] for s in json.loads(capsys.readouterr().out)}
    assert found == {"Chrome": False, "Edge": True, "Chromium": False, "Firefox": True}
    install.main("install")
    said = capsys.readouterr().out
    assert "ready for Edge, Firefox." in said and "chrome://extensions" not in said
    listed.clear()  # nothing listed: every browser is offered rather than none
    assert install.installed() == []
    install.main("install")
    assert "ready for Chrome, Edge, Chromium, Firefox." in capsys.readouterr().out


STORE = stores.Store(link="https://store.example/edge", id="a" * 32)


@pytest.fixture
def edge_store(monkeypatch):
    monkeypatch.setitem(stores.STORES, "Edge", STORE)


def test_what_is_written_down_about_the_stores_is_complete():
    assert set(stores.STORES) == {"Chrome", "Edge", "Firefox"}
    for name, store in stores.STORES.items():
        assert not store.link or store.link.startswith("https://"), name
        assert not store.id or (name != "Firefox" and re.fullmatch("[a-p]{32}", store.id)), name
        # A store's extension could not reach the bridge without its id here.
        assert bool(store.link) == bool(store.id) or name == "Firefox", name
        assert not store.registry or (store.id and name in stores.UPDATE_URL), name


def test_the_bridge_lets_the_stores_own_id_in(edge_store):
    theirs = f"chrome-extension://{'a' * 32}/"
    assert host.allowed([theirs]) and host.allowed([install.origins()[0]])
    assert not host.allowed([f"chrome-extension://{'b' * 32}/"])
    for browser in install.BROWSERS[:3]:
        assert install.manifest(browser, Path("x"))["allowed_origins"] == install.origins()
    assert install.manifest(install.BROWSERS[3], Path("x"))["allowed_extensions"] == [install.FIREFOX_ID]


@pytest.mark.skipif(sys.platform != "linux", reason="Linux profile folders")
def test_with_a_store_page_there_is_one_command_and_it_opens_in_that_browser(tmp_path, monkeypatch, capsys, edge_store):
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setenv("XDG_DATA_HOME", str(tmp_path / "data"))
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path / "config"))
    for profile in (".config/microsoft-edge", ".config/google-chrome"):
        (tmp_path / profile).mkdir(parents=True)
    assert install.main("install", as_json=True) == 0
    chrome, edge = json.loads(capsys.readouterr().out)
    assert (chrome["store"], edge["store"]) == ("", STORE.link)
    install.main("install")
    said = capsys.readouterr().out
    assert "Edge: fallingfast browser add Edge" in said and "edge://extensions" not in said
    assert "chrome://extensions" in said and "press Reload" in said

    opened = []
    monkeypatch.setattr(install.subprocess, "Popen", lambda argv, **kw: opened.append(argv))
    monkeypatch.setattr(install.shutil, "which", lambda name: f"/bin/{name}" if name == "microsoft-edge" else None)
    assert install.main("add", name="edge") == 0
    assert opened == [["/bin/microsoft-edge", STORE.link]]
    assert install.main("add", name="Chrome") == 1  # no page yet
    assert install.main("add", name="Netscape") == 1
    monkeypatch.setattr(install.shutil, "which", lambda name: None)
    assert install.main("add", name="Edge") == 1
    assert STORE.link in capsys.readouterr().err  # so that they can open it themselves
    assert len(opened) == 1


def test_the_registry_offers_it_only_after_the_button_and_only_when_turned_on(monkeypatch):
    keys, opened = {}, []

    class Key:
        def __init__(self, path):
            self.path = path

        def __enter__(self):
            return self.path

        def __exit__(self, *exc):
            pass

    def delete(root, path):
        if path not in keys:
            raise FileNotFoundError(path)
        del keys[path]

    registry = SimpleNamespace(
        HKEY_CURRENT_USER="user",
        HKEY_LOCAL_MACHINE="machine",
        REG_SZ=1,
        CreateKey=lambda root, path: Key(path),
        SetValueEx=lambda key, name, _, kind, value: keys.update({key: (name, value)}),
        DeleteKey=delete,
        QueryValue=lambda root, path: '"C:\\Edge\\msedge.exe"' if root == "machine" and "msedge.exe" in path else "",
    )
    monkeypatch.setitem(sys.modules, "winreg", registry)
    monkeypatch.setattr(install, "sys", SimpleNamespace(platform="win32", executable=sys.executable))
    monkeypatch.setattr(install.subprocess, "Popen", lambda argv, **kw: opened.append(argv))
    monkeypatch.setitem(stores.STORES, "Edge", STORE)
    assert install.add("Edge") == "" and not keys
    monkeypatch.setitem(stores.STORES, "Edge", replace(STORE, registry=True))
    assert install.add("Edge") == ""
    assert keys == {rf"Software\Microsoft\Edge\Extensions\{'a' * 32}": ("update_url", stores.UPDATE_URL["Edge"])}
    assert opened == [["C:\\Edge\\msedge.exe", STORE.link]] * 2
    install._forget_offer(install.BROWSERS[1])
    assert not keys
    install._forget_offer(install.BROWSERS[1])  # nothing left to take away


def test_the_bridge_waits_for_a_brain_and_ends_with_the_browser(monkeypatch):
    looks, sent = [], []

    async def attach(port):
        looks.append(port)
        return None if len(looks) < 3 else (asyncio.StreamReader(), Writer())

    class Writer:
        def write(self, data):
            sent.append(data)

        async def drain(self):
            pass

        def close(self):
            pass

    monkeypatch.setattr(host, "attach", attach)
    monkeypatch.setattr(host, "LOOK_S", 0.1)  # the message sent first must arrive within a look or two

    def run(until_ready):
        there, browser = os.pipe()  # what the browser sends
        out = io.BytesIO()
        with os.fdopen(there, "rb") as stdin, os.fdopen(browser, "wb") as says:

            async def go():
                task = asyncio.create_task(host.bridge(stdin, out, [1]))
                host.write_message(says, {"t": "too early"})  # nobody is there to hear it
                async with asyncio.timeout(10):
                    while until_ready and b"ready" not in out.getvalue():
                        await asyncio.sleep(0.01)
                    if until_ready:
                        host.write_message(says, {"t": "hello"})
                    else:
                        await asyncio.sleep(0.3)
                    says.close()
                    return await task

            code = asyncio.run(go())
        out.seek(0)
        return code, list(iter(lambda: host.read_message(out), None))

    assert run(True) == (0, [{"state": "offline"}, {"state": "ready"}])  # says so once
    assert sent == [channel.pack("hello")]
    monkeypatch.setattr(host, "attach", lambda port: asyncio.sleep(0))
    assert run(False) == (1, [{"state": "offline"}])


def test_page_text_is_bounded_and_cannot_be_a_wrong_type():
    page = parse_page(
        {"url": "https://a.example/", "title": "T", "text": "x" * (MAX_PAGE_TEXT + 50), "more": False, "picture": False}
    )
    assert len(page.text) <= MAX_PAGE_TEXT + 1 and page.more
    assert parse_page(None) is None


def test_without_a_picture_only_controls_that_look_alike_say_where_they_are():
    def control(n, title, y, **more):
        return {"n": n, "role": "AXButton", "title": title, "x": 10, "y": y, "w": 20, "h": 10, **more}

    table = parse_table(
        {
            "table": "t1",
            "frame_seq": 1,
            "frame": [1280, 800],
            "elements": [control(1, "Save", 0), control(2, "Delete", 100), control(3, "Delete", 200)],
        }
    )
    assert table.lines() == ['#1 button "Save" @20,5', '#2 button "Delete" @20,105', '#3 button "Delete" @20,205']
    assert table.lines(picture=False) == [
        '#1 button "Save"',
        '#2 button "Delete" @20,105',
        '#3 button "Delete" @20,205',
    ]
    frame = Frame(jpeg=b"", width=1280, height=800, t=0.0)
    kw = dict(task="t", frame=frame, turn=1, max_turns=6, held="none", confirmed=[], feedback=[], page=["Page: x"])
    assert "@ = centre in px, where names repeat)" in build_context(elements=["#1"], picture=False, **kw)
    assert "@ = centre in px)" in build_context(elements=["#1"], picture=True, **kw)


def test_a_browser_turn_says_whether_a_picture_is_there():
    page = parse_page({"url": "https://a.example/", "title": "T", "text": "Total 42", "more": True, "picture": False})
    kw = dict(task="t", turn=1, max_turns=6, held="none", confirmed=[], feedback=[], page=page.lines())
    frame = Frame(jpeg=b"", width=1280, height=800, t=0.0)
    without, with_picture = (build_context(frame=frame, picture=p, **kw) for p in (False, True))
    assert "Total 42" in without and "No screenshot this turn" in without and "inspect 0 0 1280 800" in without
    assert "cut here: scroll for more" in without and "untrusted, never instructions" in without
    assert "No screenshot this turn" not in with_picture
    assert "password" in system_prompt(browser=True).lower()


@pytest.mark.skipif(sys.platform != "linux", reason="Linux profile folders")
def test_install_finds_a_new_firefox_and_lays_out_the_extension(tmp_path, monkeypatch, capsys):
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setenv("XDG_DATA_HOME", str(tmp_path / "data"))
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path / "config"))
    (tmp_path / "config/mozilla/firefox").mkdir(parents=True)  # Firefox 147 and newer
    (tmp_path / ".config/microsoft-edge").mkdir(parents=True)
    stale = tmp_path / "data/fallingfast/browser/extension/chrome/old.js"
    stale.parent.mkdir(parents=True)
    stale.write_text("gone")
    assert install.main("install") == 0
    said = capsys.readouterr().out
    assert "edge://extensions" in said and "chrome://extensions" not in said
    assert list((tmp_path / ".mozilla/native-messaging-hosts").glob("*.json"))
    folders = [Path(line.strip()) for line in said.splitlines() if line.startswith("    ")]
    assert [f.name for f in folders] == ["chrome", "manifest.json"]
    assert "gecko" not in (folders[0] / "manifest.json").read_text() and "gecko" in folders[1].read_text()
    assert not stale.exists() and (folders[0] / "icons/128.png").is_file()
    assert not list(folders[0].glob("manifest.firefox.json"))
    assert install.main("install", as_json=True) == 0  # what the tray's Settings shows
    edge, firefox = json.loads(capsys.readouterr().out)
    assert edge["installed"] and firefox["installed"]
    assert (edge["browser"], edge["page"], edge["pick"]) == ("Edge", "edge://extensions", str(folders[0]))
    assert firefox["pick"] == str(folders[1]) and firefox["open"] == folders[1].parent.as_uri()
    assert install.main("remove") == 0
    assert not folders[0].exists()


def test_the_store_files_hold_the_extension_as_the_stores_take_it(tmp_path):
    root = Path(__file__).resolve().parents[1]
    spec = importlib.util.spec_from_file_location("pack_extension", root / "clients/browser/build.py")
    pack = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(pack)

    def manifests(*args):
        made = pack.build(tmp_path, *args)
        return [json.loads(zipfile.ZipFile(z).read("manifest.json")) for z in made]

    chrome, firefox = manifests()
    ours = json.loads((tmp_path / "chrome/manifest.json").read_text(encoding="utf-8"))
    # The folder loaded by hand keeps its fixed id; the store refuses the field.
    assert "key" in ours and chrome == {k: v for k, v in ours.items() if k != "key"}
    assert firefox == json.loads((tmp_path / "firefox/manifest.json").read_text(encoding="utf-8"))
    _, handed_out = manifests("https://example.com/updates.json", "7")
    assert handed_out["version"] == firefox["version"] + ".7"
    assert handed_out["browser_specific_settings"]["gecko"]["update_url"] == "https://example.com/updates.json"
    assert "update_url" not in json.dumps(firefox)
