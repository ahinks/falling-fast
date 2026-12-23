"""Windows: nothing is painted around the glass.

    python check_windows_glass.py fallingfast-tray.exe pictures/

The popover's and Settings' windows are larger than their glass, for the
shadow. Whatever Windows itself paints behind a window (a backdrop, a frame)
fills all of it: a box around the glass. This opens the real windows over a
magenta screen and looks at the screen: magenta at the window's edges, glass
in its middle. Needs pillow. The app runs on core's fake desktop.
"""

import ctypes
import os
import subprocess
import sys
import tempfile
import time
import tkinter
from ctypes import wintypes
from pathlib import Path

from PIL import ImageGrab

MAGENTA = (255, 0, 255)
user32, dwmapi = ctypes.windll.user32, ctypes.windll.dwmapi


def window_of(pid: int, title: str) -> int:
    found = []

    @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    def each(hwnd, _):
        owner, text = wintypes.DWORD(), ctypes.create_unicode_buffer(200)
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        user32.GetWindowTextW(hwnd, text, 200)
        if owner.value == pid and text.value == title and user32.IsWindowVisible(hwnd):
            found.append(hwnd)
        return True

    user32.EnumWindows(each, 0)
    return found[0] if found else 0


def near_magenta(color) -> bool:
    return all(abs(a - b) <= 40 for a, b in zip(color, MAGENTA, strict=True))


def look(hwnd: int, picture: Path) -> tuple[bool, bool]:
    """(the glass shows, its window's edges show the screen behind)."""
    r = wintypes.RECT()
    user32.GetWindowRect(hwnd, ctypes.byref(r))
    # A see-through window is a layered one, which a plain grab leaves out.
    image = ImageGrab.grab(include_layered_windows=True).convert("RGB")
    image.save(picture)
    xs, ys = (r.left + 3, (r.left + r.right) // 2, r.right - 4), (r.top + 3, (r.top + r.bottom) // 2, r.bottom - 4)
    points = {
        (i, j): image.getpixel((x, y))
        for i, x in enumerate(xs)
        for j, y in enumerate(ys)
        if 0 <= x < image.width and 0 <= y < image.height
    }
    glass = points.pop((1, 1))
    print(picture.name, (r.left, r.top, r.right, r.bottom), "glass", glass, "edges", points)
    return not near_magenta(glass), all(map(near_magenta, points.values()))


def acrylic(hwnd: int) -> bool:
    """Turn Windows' own backdrop on for the window."""
    kind, whole = ctypes.c_int(3), (ctypes.c_int * 4)(-1, -1, -1, -1)
    if dwmapi.DwmSetWindowAttribute(hwnd, 38, ctypes.byref(kind), 4):
        return False
    return dwmapi.DwmExtendFrameIntoClientArea(hwnd, whole) == 0


def main() -> int:
    exe, pictures = sys.argv[1], Path(sys.argv[2])
    pictures.mkdir(exist_ok=True)
    ctypes.windll.shcore.SetProcessDpiAwareness(2)
    screen = tkinter.Tk()
    screen.configure(background="#ff00ff")
    screen.attributes("-fullscreen", True)

    def wait(seconds: float) -> None:
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            screen.update()
            time.sleep(0.02)

    wait(1)
    failed = False
    # The Demo model needs no key. Without one, Settings opens by itself.
    for title, provider in (("Falling Fast", "Demo"), ("Falling Fast Settings", "OpenRouter")):
        name = title.split()[-1].lower()
        with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as data:
            settings = Path(data, "FallingFast")
            settings.mkdir()
            (settings / "tray.toml").write_text(f'provider = "{provider}"\n', "utf-8")
            app = subprocess.Popen(
                [exe, "--fake", "--bench"],
                stdin=subprocess.PIPE,
                stdout=subprocess.DEVNULL,
                env={**os.environ, "APPDATA": data, "LOCALAPPDATA": data},
            )
            try:
                wait(5)
                app.stdin.write(b"tap\n")
                app.stdin.flush()
                for _ in range(40):
                    wait(0.5)
                    if hwnd := window_of(app.pid, title):
                        break
                else:
                    print(title, "did not open")
                    failed = True
                    continue
                wait(2)
                glass, clear = look(hwnd, pictures / f"{name}.png")
                print("ok  " if glass and clear else "BAD ", title)
                failed |= not (glass and clear)
                # Not judged: what the backdrop does here.
                if acrylic(hwnd):
                    wait(1)
                    look(hwnd, pictures / f"{name}-acrylic.png")
                    r = wintypes.RECT()
                    user32.GetWindowRect(hwnd, ctypes.byref(r))
                    w, h = r.right - r.left, r.bottom - r.top
                    make = ctypes.windll.gdi32.CreateRoundRectRgn
                    make.restype = wintypes.HRGN
                    user32.SetWindowRgn.argtypes = [wintypes.HWND, wintypes.HRGN, wintypes.BOOL]
                    user32.SetWindowRgn(hwnd, make(68, 44, w - 68, h - 92, 52, 52), True)
                    wait(1)
                    look(hwnd, pictures / f"{name}-acrylic-cut.png")
            finally:
                app.kill()
                app.wait()
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
