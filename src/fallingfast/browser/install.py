"""`fallingfast browser install`: tell the browsers on this computer about the bridge.

Each browser reads a small file (Windows: a registry key naming it) that says
which program the extension may start and which extension may start it. All of
it is per user: no administrator rights, nothing outside the user's profile.
"""

from __future__ import annotations

import json
import os
import shlex
import shutil
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

from .stores import STORES, UPDATE_URL, Store

HOST_NAME = "io.github.ahinks.fallingfast"
# The ids the bridge talks to. The Chrome id follows from the public `key` in
# extension/manifest.json (tests check that they match).
CHROME_ID = "kmcmjoodjnkidbpgdehpelapdgfkgmff"
FIREFOX_ID = "{c0b88fe3-0dc1-4ce8-81df-15c9c6d3f976}"


def origins() -> list[str]:
    """What Chrome and Edge call our extension: loaded by hand first, then from a store."""
    ids = [CHROME_ID, *(s.id for name, s in STORES.items() if s.id and name != "Firefox")]
    return [f"chrome-extension://{i}/" for i in dict.fromkeys(ids)]


@dataclass(frozen=True)
class Browser:
    name: str
    linux: str  # its profile folder, under the home folder
    windows: str  # its registry key, under HKEY_CURRENT_USER
    menu: str  # how its entry in Windows' list of browsers starts
    exe: str  # its program on Windows
    commands: tuple[str, ...]  # its program on Linux
    firefox: bool = False

    @property
    def store(self) -> Store:
        return STORES["Chrome" if self.name == "Chromium" else self.name]


BROWSERS = (
    Browser(
        "Chrome",
        ".config/google-chrome",
        r"Software\Google\Chrome",
        "Google Chrome",
        "chrome.exe",
        ("google-chrome-stable", "google-chrome"),
    ),
    Browser(
        "Edge",
        ".config/microsoft-edge",
        r"Software\Microsoft\Edge",
        "Microsoft Edge",
        "msedge.exe",
        ("microsoft-edge-stable", "microsoft-edge"),
    ),
    Browser(
        "Chromium",
        ".config/chromium",
        r"Software\Chromium",
        "Chromium",
        "chromium.exe",
        ("chromium", "chromium-browser"),
    ),
    Browser("Firefox", ".mozilla", r"Software\Mozilla", "Firefox", "firefox.exe", ("firefox",), firefox=True),
)


def folder() -> Path:
    if sys.platform == "win32":
        return Path(os.environ.get("LOCALAPPDATA") or Path.home() / "AppData/Local") / "FallingFast" / "browser"
    return Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share") / "fallingfast" / "browser"


def unpack(out: Path) -> dict[str, Path]:
    """The extension as folders a browser can load: `chrome` (Edge and Chromium
    too) and `firefox`. What an older version left there goes."""
    made = {}
    for kind in ("chrome", "firefox"):
        to = made[kind] = out / kind
        shutil.rmtree(to, ignore_errors=True)
        shutil.copytree(Path(__file__).parent / "extension", to, dirs_exist_ok=True)
        firefox = to / "manifest.firefox.json"
        if kind == "firefox":
            os.replace(firefox, to / "manifest.json")
        else:
            firefox.unlink()
    return made


def _used(browser: Browser) -> bool:
    """This account has a profile of that browser (Linux). Firefox keeps new
    ones under ~/.config since version 147, but still reads ours in ~/.mozilla."""
    if (Path.home() / browser.linux).is_dir():
        return True
    config = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
    return browser.firefox and (config / "mozilla").is_dir()


def _start_menu() -> list[str]:
    """Windows' list of installed browsers, for this account and for everyone."""
    import winreg

    names = []
    for root in (winreg.HKEY_CURRENT_USER, winreg.HKEY_LOCAL_MACHINE):
        try:
            with winreg.OpenKey(root, r"Software\Clients\StartMenuInternet") as key:
                names += [winreg.EnumKey(key, i) for i in range(winreg.QueryInfoKey(key)[0])]
        except OSError:
            continue  # none listed there
    return names


def installed() -> list[str]:
    """The browsers found on this computer. On Windows the bridge is registered
    for the others too: one that keeps itself off the list still finds it."""
    if sys.platform == "win32":
        listed = _start_menu()
        return [b.name for b in BROWSERS if any(name.startswith(b.menu) for name in listed)]
    return [b.name for b in BROWSERS if _used(b)]


def launcher() -> tuple[str, str]:
    """(file name, contents) of the program the browser starts: this Python."""
    if sys.platform == "win32":
        return "browser-host.bat", f'@"{sys.executable}" -I -B -m fallingfast browser-host %*\r\n'
    # An AppImage is mounted anew at every start: its Python's path is gone
    # when the browser asks. The file itself stays.
    image, mount = os.environ.get("APPIMAGE"), os.environ.get("APPDIR")
    if image and mount and Path(sys.executable).is_relative_to(mount):
        return "browser-host", f'#!/bin/sh\nexec {shlex.quote(image)} browser-host "$@"\n'
    return "browser-host", f'#!/bin/sh\nexec {shlex.quote(sys.executable)} -I -B -m fallingfast browser-host "$@"\n'


def manifest(browser: Browser, program: Path) -> dict:
    who = {"allowed_extensions": [FIREFOX_ID]} if browser.firefox else {"allowed_origins": origins()}
    return {
        "name": HOST_NAME,
        "description": "Connects the Falling Fast extension to Falling Fast on this computer",
        "path": str(program),
        "type": "stdio",
        **who,
    }


def _write(path: Path, text: str, mode: int = 0o600) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name + ".new")
    tmp.write_text(text, encoding="utf-8", newline="")
    tmp.chmod(mode)
    os.replace(tmp, path)


def _linux_file(browser: Browser) -> Path:
    sub = "native-messaging-hosts" if browser.firefox else "NativeMessagingHosts"
    return Path.home() / browser.linux / sub / f"{HOST_NAME}.json"


def _registry_key(browser: Browser) -> str:
    return rf"{browser.windows}\NativeMessagingHosts\{HOST_NAME}"


def install() -> list[str]:
    """Register the bridge; the names of the browsers that can now find it."""
    name, text = launcher()
    program = folder() / name
    _write(program, text, 0o700)
    done = []
    for b in BROWSERS:
        body = json.dumps(manifest(b, program), indent=2) + "\n"
        if sys.platform == "win32":
            import winreg

            path = folder() / f"{b.name.lower()}.json"
            _write(path, body)
            with winreg.CreateKey(winreg.HKEY_CURRENT_USER, _registry_key(b)) as key:
                winreg.SetValueEx(key, "", 0, winreg.REG_SZ, str(path))
        elif _used(b):
            _write(_linux_file(b), body)
        else:
            continue  # not used on this account
        done.append(b.name)
    return done


def remove() -> list[str]:
    """Undo install()."""
    done = []
    for b in BROWSERS:
        if sys.platform == "win32":
            import winreg

            _forget_offer(b)
            try:
                winreg.DeleteKey(winreg.HKEY_CURRENT_USER, _registry_key(b))
            except FileNotFoundError:
                continue
            (folder() / f"{b.name.lower()}.json").unlink(missing_ok=True)
        else:
            path = _linux_file(b)
            if not path.exists():
                continue
            path.unlink()
        done.append(b.name)
    (folder() / launcher()[0]).unlink(missing_ok=True)
    shutil.rmtree(folder() / "extension", ignore_errors=True)
    return done


def _offer_key(browser: Browser) -> str:
    return rf"{browser.windows}\Extensions\{browser.store.id}"


def _offer(browser: Browser) -> None:
    """Name the store's extension in the registry (Windows). The browser gets it
    from its store and keeps it off until the person says yes there."""
    import winreg

    with winreg.CreateKey(winreg.HKEY_CURRENT_USER, _offer_key(browser)) as key:
        winreg.SetValueEx(key, "update_url", 0, winreg.REG_SZ, UPDATE_URL[browser.name])


def _forget_offer(browser: Browser) -> None:
    import winreg

    if browser.name in UPDATE_URL and browser.store.id:
        try:
            winreg.DeleteKey(winreg.HKEY_CURRENT_USER, _offer_key(browser))
        except FileNotFoundError:
            pass  # never offered that way


def _program(browser: Browser) -> str | None:
    """The browser itself: its store's page has to open there, not in the usual one."""
    if sys.platform != "win32":
        return next(filter(None, map(shutil.which, browser.commands)), None)
    import winreg

    for root in (winreg.HKEY_CURRENT_USER, winreg.HKEY_LOCAL_MACHINE):
        try:
            path = rf"Software\Microsoft\Windows\CurrentVersion\App Paths\{browser.exe}"
            found = winreg.QueryValue(root, path).strip('"')
        except OSError:
            continue  # not listed there
        if found:
            return found
    return None


def add(name: str) -> str:
    """The person pressed "Add to <browser>": open its store's page there. The
    browser asks them before it adds anything. Returns what went wrong, or ""."""
    browser = next((b for b in BROWSERS if b.name.lower() == name.lower()), None)
    if browser is None:
        return f"Falling Fast does not know the browser {name}."
    link = browser.store.link
    if not link:
        return f"The extension is not in the store for {browser.name} yet. Run: fallingfast browser install"
    if sys.platform == "win32" and browser.store.registry and browser.name in UPDATE_URL:
        _offer(browser)
    program = _program(browser)
    try:
        if not program:
            raise OSError
        quiet = subprocess.DEVNULL
        subprocess.Popen([program, link], stdin=quiet, stdout=quiet, stderr=quiet, start_new_session=True)
    except OSError:
        return f"{browser.name} did not open. Open this page in it: {link}"
    return ""


def steps(names: list[str]) -> list[dict]:
    """The step only the person can do in each browser, with the folder it needs.
    `store`: the page that adds it in one click, once the extension is there."""
    made, found = unpack(folder() / "extension"), installed()
    out = []
    for b in BROWSERS:
        if b.name not in names:
            continue
        if b.firefox:
            page, press = "about:debugging#/runtime/this-firefox", "press Load Temporary Add-on"
            pick = made["firefox"] / "manifest.json"
        else:
            page = f"{'edge' if b.name == 'Edge' else 'chrome'}://extensions"
            press, pick = "turn on Developer mode, press Load unpacked", made["chrome"]
        # `open`: the folder to look at, for a file manager.
        shown = (pick.parent if pick.is_file() else pick).as_uri()
        step = {"browser": b.name, "page": page, "press": press, "pick": str(pick), "open": shown}
        out.append({**step, "installed": b.name in found, "store": b.store.link})
    return out


def how_to_add(names: list[str]) -> list[str]:
    lines = []
    for s in steps(names):
        if s["store"]:
            lines.append(f"  {s['browser']}: fallingfast browser add {s['browser']}")
            continue
        lines += [f"  {s['browser']}: open {s['page']}, {s['press']} and pick", f"    {s['pick']}"]
    return lines


def main(action: str, as_json: bool = False, name: str = "") -> int:
    if sys.platform not in ("win32", "linux"):
        print("the browser extension works on Linux and Windows", file=sys.stderr)
        return 1
    if action == "add":
        if trouble := add(name):
            print(trouble, file=sys.stderr)
        return 1 if trouble else 0
    names = install() if action == "install" else remove()
    if action == "remove":
        print(f"removed from {', '.join(names)}" if names else "nothing to remove")
        return 0
    if as_json:  # the tray's Settings
        print(json.dumps(steps(names)))
        return 0
    if not names:
        print("no Chrome, Edge, Chromium or Firefox profile found: start the browser once, then run this again")
        return 1
    names = [n for n in names if n in installed()] or names
    print(f"ready for {', '.join(names)}. Now add the extension, once in each browser you want:")
    print("\n".join(how_to_add(names)))
    if any(not b.store.link for b in BROWSERS if b.name in names):
        print("After an update of Falling Fast: run this again, then press Reload on that page.")
    return 0
